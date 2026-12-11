//! Unix protocol fixtures use python3, not a real Codex installation or credentials.
#![cfg(unix)]
use prism_core::{Backend, BackendConfig, BackendEvent, RecordingEventSink};
use serde_json::{json, Value};
use std::{fs, os::unix::fs::PermissionsExt, sync::Arc, time::Duration};

async fn setup() -> (
    tempfile::TempDir,
    Backend,
    prism_core::projects::Project,
    Arc<RecordingEventSink>,
) {
    let dir = tempfile::tempdir().unwrap();
    let events = Arc::new(RecordingEventSink::default());
    let backend = Backend::new(
        BackendConfig {
            data_dir: dir.path().join("data"),
            home_dir: dir.path().join("home"),
            temp_dir: dir.path().join("tmp"),
        },
        events.clone(),
    )
    .unwrap();
    let script = dir.path().join("fake-codex");
    fs::write(&script, include_str!("fixtures/app_server.py")).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    backend
        .codex_set_path(script.to_string_lossy().into())
        .await
        .unwrap();
    let root = dir.path().join("project");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("main.tex"), "original").unwrap();
    let p = backend
        .project_register(root.to_string_lossy().into())
        .unwrap();
    (dir, backend, p, events)
}
async fn event(events: &RecordingEventSink, method: &str) -> Value {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            for event in events.take() {
                if let BackendEvent::Agent(v) = event {
                    if v["method"] == method {
                        return v;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap()
}
async fn send(backend: &Backend, id: &str, prompt: &str) -> Result<Value, String> {
    backend
        .codex_send(id.into(), None, prompt.into(), None, None, None)
        .await
}
#[tokio::test]
async fn plan_only_preset_asks_and_receives_a_structured_answer() {
    let (dir, backend, project, events) = setup().await;
    let turn = backend.codex_send_for_chat_mode(
        project.id, None, "plan-question".into(), None, None, None, None, None,
        Some("planning-chat".into()), Some("plan".into()),
    ).await.unwrap();
    let request = event(&events, "item/tool/requestUserInput").await;
    assert_eq!(request["params"]["threadId"], turn["threadId"]);
    assert_eq!(request["params"]["turnId"], turn["turn"]["id"]);
    let answer = json!({"answers":{"audience":{"answers":["Students"]}}});
    backend.codex_respond(request["id"].clone(), answer.clone()).await.unwrap();
    event(&events, "turn/completed").await;
    let log = fs::read_to_string(dir.path().join("requests.jsonl")).unwrap();
    assert!(log.lines().map(|line| serde_json::from_str::<Value>(line).unwrap())
        .any(|entry| entry["id"] == request["id"] && entry["result"] == answer));
    assert_eq!(fs::read(project.root.join("main.tex")).unwrap(), b"original");
    backend.shutdown().await;
}

#[tokio::test]
async fn agent_streams_approvals_and_persists_sessions_and_reviews() {
    let (dir, backend, p, events) = setup().await;
    assert!(
        !dir.path().join("server.pid").exists(),
        "startup must be lazy"
    );
    let status = backend.codex_status().await.unwrap();
    assert_eq!(status["version"], "prism-test-server 1");
    let turn = send(&backend, &p.id, "approval").await.unwrap();
    assert_eq!(turn["threadId"], "thread-1");
    let approval = event(&events, "item/commandExecution/requestApproval").await;
    assert_eq!(approval["id"], 900);
    assert!(backend
        .project_write(p.id.clone(), "new.tex".into(), vec![], None)
        .is_err());
    backend
        .codex_respond(json!(900), json!({"decision":"accept"}))
        .await
        .unwrap();
    event(&events, "turn/completed").await;
    let review = backend
        .project_service(p.id.clone(), "proposal_list".into(), json!({}))
        .await
        .unwrap()[0]
        .clone();
    assert_eq!(review["state"], "ready");
    assert_eq!(review["changes"][0]["newContent"], "approved edit");
    assert!(backend.codex_respond(json!(900), json!({})).await.is_err());
    backend
        .project_service(
            p.id.clone(),
            "proposal_discard".into(),
            json!({"proposalId":review["id"],"generation":review["generation"]}),
        )
        .await
        .unwrap();
    assert_eq!(
        fs::read_to_string(p.root.join("main.tex")).unwrap(),
        "original"
    );
    assert_eq!(
        backend.codex_sessions(p.id).await.unwrap()[0]["id"],
        "thread-1"
    );
    backend.shutdown().await;
    let requests = fs::read_to_string(dir.path().join("requests.jsonl")).unwrap();
    assert!(requests.contains("workspace-write"));
    assert!(requests.contains("on-request"));
    assert!(requests.contains("\"id\": 900, \"result\""));
}
#[tokio::test]
async fn resumed_chat_receives_the_updated_reviewer() {
    let (dir, backend, project, events) = setup().await;
    let first = send(&backend, &project.id, "edit").await.unwrap();
    let thread = first["threadId"].as_str().unwrap().to_owned();
    backend.codex_control(project.id.clone(), thread.clone(), "turn-1".into(), None)
        .await.unwrap();
    event(&events, "turn/completed").await;
    backend.codex_send_with_approval_review(
        project.id, Some(thread), "continue".into(), None, None, None,
        None, None, None, None, None, false,
    ).await.unwrap();
    backend.shutdown().await;
    let requests = fs::read_to_string(dir.path().join("requests.jsonl")).unwrap();
    let routing: Vec<_> = requests.lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|entry| matches!(entry["method"].as_str(), Some("thread/start" | "thread/resume" | "turn/start")))
        .map(|entry| json!([entry["method"], entry["params"]["approvalsReviewer"]]))
        .collect();
    assert_eq!(json!(routing), json!([
        ["thread/start", "auto_review"], ["turn/start", "auto_review"],
        ["thread/resume", "user"], ["turn/start", "user"]
    ]));
}

#[tokio::test]
async fn rejected_start_and_process_exit_release_the_review_lock() {
    let (_dir, backend, p, events) = setup().await;
    fs::write(p.root.join("fail-start"), "").unwrap();
    assert!(send(&backend, &p.id, "reject")
        .await
        .unwrap_err()
        .contains("fixture start rejected"));
    assert_eq!(
        backend.project_review(p.id.clone()).unwrap()["active"],
        false
    );
    fs::remove_file(p.root.join("fail-start")).unwrap();
    assert!(send(&backend, &p.id, "exit").await.is_err());
    event(&events, "connection/closed").await;
    assert_eq!(backend.project_review(p.id).unwrap()["active"], false);
    backend.shutdown().await;
}
#[tokio::test]
async fn shutdown_stops_active_turn_and_reaps_process() {
    let (dir, backend, p, events) = setup().await;
    send(&backend, &p.id, "running").await.unwrap();
    event(&events, "item/agentMessage/delta").await;
    let pid = fs::read_to_string(dir.path().join("server.pid")).unwrap();
    tokio::time::timeout(Duration::from_secs(5), backend.shutdown())
        .await
        .unwrap();
    backend.shutdown().await;
    assert!(!std::process::Command::new("/bin/kill")
        .args(["-0", &pid])
        .output()
        .unwrap()
        .status
        .success());
    let entries = fs::read_dir(dir.path().join("data/proposals")).unwrap();
    let reviews: Vec<Value> = entries
        .map(|e| {
            serde_json::from_slice(&fs::read(e.unwrap().path().join("state.json")).unwrap())
                .unwrap()
        })
        .collect();
    assert_eq!(reviews[0]["state"], "interrupted");
    assert!(backend.codex_status().await.is_err());
}
#[tokio::test]
async fn shutdown_cancels_an_unanswered_agent_request() {
    let (_dir, backend, p, _events) = setup().await;
    let running = backend.clone();
    let request = tokio::spawn(async move { send(&running, &p.id, "hang-request").await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    tokio::time::timeout(Duration::from_secs(5), backend.shutdown())
        .await
        .unwrap();
    assert!(request.await.unwrap().is_err());
}

#[tokio::test]
async fn full_prompt_option_preserves_prompt_subject_and_applies_to_future_turns() {
    for enabled in [false, true] {
        let (_dir, backend, p, events) = setup().await;
        backend
            .project_service(p.id.clone(), "history_init".into(), json!({}))
            .await
            .unwrap();
        let status = backend
            .project_service(p.id.clone(), "history_status".into(), json!({}))
            .await
            .unwrap();
        assert_eq!(status["includePrompt"], false);
        backend
            .project_service(
                p.id.clone(),
                "history_set_prompt".into(),
                json!({"enabled":enabled}),
            )
            .await
            .unwrap();
        backend
            .codex_send_with_history_prompt(
                p.id.clone(),
                None,
                "attachment body that must not enter a commit".into(),
                None,
                None,
                None,
                None,
                Some("Improve this passage".into()),
            )
            .await
            .unwrap();
        // Switching the option during a turn must not retroactively change it.
        backend
            .project_service(
                p.id.clone(),
                "history_set_prompt".into(),
                json!({"enabled":!enabled}),
            )
            .await
            .unwrap();
        backend
            .codex_control(
                p.id.clone(),
                "thread-1".into(),
                "turn-1".into(),
                Some("Keep it short".into()),
            )
            .await
            .unwrap();
        backend
            .codex_control(p.id.clone(), "thread-1".into(), "turn-1".into(), None)
            .await
            .unwrap();
        event(&events, "turn/completed").await;
        let review = backend
            .project_service(p.id.clone(), "proposal_list".into(), json!({}))
            .await
            .unwrap()[0]
            .clone();
        backend
            .project_service(
                p.id.clone(),
                "proposal_apply".into(),
                json!({"proposalId":review["id"],"generation":review["generation"]}),
            )
            .await
            .unwrap();
        let commits = backend
            .project_service(p.id.clone(), "history_list".into(), json!({}))
            .await
            .unwrap();
        let message = commits[0]["message"].as_str().unwrap();
        assert_eq!(
            message.lines().next(),
            Some("docs(agent): Improve this passage")
        );
        assert_eq!(message.contains("User prompts:"), enabled);
        assert_eq!(
            message.matches("Improve this passage").count(),
            if enabled { 2 } else { 1 }
        );
        assert_eq!(message.contains("Keep it short"), enabled);
        assert!(!message.contains("attachment body"));
        backend.shutdown().await;
    }
}

#[tokio::test]
async fn two_chats_run_independently_with_steering_and_cancellation() {
    let (dir, backend, p, events) = setup().await;
    let a = send(&backend, &p.id, "running a").await.unwrap();
    let b = send(&backend, &p.id, "running b").await.unwrap();
    assert_ne!(a["threadId"], b["threadId"]);
    assert_eq!(
        fs::read_to_string(p.root.join("main.tex")).unwrap(),
        "original"
    );
    let pending = backend
        .project_service(p.id.clone(), "proposal_list".into(), json!({}))
        .await
        .unwrap();
    assert_eq!(pending.as_array().unwrap().len(), 2);
    assert!(pending
        .as_array()
        .unwrap()
        .iter()
        .all(|v| v["state"] == "running"));
    backend
        .codex_control(
            p.id.clone(),
            a["threadId"].as_str().unwrap().into(),
            "turn-1".into(),
            Some("only a".into()),
        )
        .await
        .unwrap();
    backend
        .codex_control(
            p.id.clone(),
            a["threadId"].as_str().unwrap().into(),
            "turn-1".into(),
            None,
        )
        .await
        .unwrap();
    event(&events, "turn/completed").await;
    let pending = backend
        .project_service(p.id.clone(), "proposal_list".into(), json!({}))
        .await
        .unwrap();
    assert_eq!(
        pending
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["threadId"] == a["threadId"])
            .unwrap()["state"],
        "interrupted"
    );
    assert_eq!(
        pending
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["threadId"] == b["threadId"])
            .unwrap()["state"],
        "running"
    );
    backend.shutdown().await;
    let requests = fs::read_to_string(dir.path().join("requests.jsonl")).unwrap();
    let starts: Vec<Value> = requests
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["method"] == "thread/start")
        .collect();
    assert_ne!(starts[0]["params"]["cwd"], starts[1]["params"]["cwd"]);
    for start in starts {
        assert_ne!(start["params"]["cwd"], json!(p.root));
    }
}

#[tokio::test]
async fn setup_threads_are_private_cancellable_and_independent_of_document_turns() {
    use prism_core::project_setup::SetupRequest;
    let (dir, backend, project, events) = setup().await;
    let request = |turn: &str, first, message: &str| SetupRequest {
        session_id: "wizard".into(),
        turn_id: turn.into(),
        first,
        model: "fixture-model".into(),
        effort: "high".into(),
        template: json!({"source":"private"}),
        draft: json!({}),
        message: message.into(),
    };
    let reply = backend
        .project_setup_turn(request("one", true, "Set it up"))
        .await
        .unwrap();
    assert!(reply.reply.ends_with('?'));
    let reply = backend
        .project_setup_turn(request("two", false, "Use /data and British English"))
        .await
        .unwrap();
    assert_eq!(reply.add_sources.len(), 2);
    assert_eq!(reply.project_name.as_deref(), Some("WP2"));
    assert!(backend
        .project_setup_turn(request("three", false, "malformed"))
        .await
        .is_err());
    assert!(events.take().is_empty());
    assert_eq!(
        backend.codex_sessions(project.id.clone()).await.unwrap(),
        json!([])
    );
    let worker = backend.clone();
    let pending = tokio::spawn(async move {
        worker
            .project_setup_turn(request("four", true, "hang"))
            .await
    });
    tokio::time::timeout(Duration::from_secs(5), async {
        while !dir.path().join("setup-running").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    backend.close_project_setup("wizard");
    assert!(pending.await.unwrap().is_err());
    assert!(backend
        .project_setup_turn(request("stale", false, "continue"))
        .await
        .is_err());
    let log = fs::read_to_string(dir.path().join("requests.jsonl")).unwrap();
    let calls = log
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    let starts = calls
        .iter()
        .filter(|v| v["method"] == "thread/start")
        .collect::<Vec<_>>();
    assert_eq!(starts.len(), 2);
    for start in starts {
        let params = &start["params"];
        assert_eq!(params["ephemeral"], true);
        assert_eq!(params["sandbox"], "read-only");
        assert_eq!(params["approvalPolicy"], "never");
        assert!(params["developerInstructions"]
            .as_str()
            .unwrap()
            .contains("name: project-setup"));
        assert!(!std::path::Path::new(params["cwd"].as_str().unwrap()).exists());
    }
    let inputs = calls
        .iter()
        .filter(|v| v["method"] == "turn/start")
        .map(|v| v["params"]["input"][0]["text"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert!(inputs[0].starts_with("Use $project-setup."));
    assert!(!inputs[1].contains("$project-setup"));
    // The creation form saves reviewed settings before handing off its first task.
    let source = dir.path().join("WP2 data");
    fs::create_dir(&source).unwrap();
    let mut settings = backend
        .project_service(project.id.clone(), "settings_get".into(), json!({}))
        .await
        .unwrap();
    settings["instructions"] = json!(reply.instructions);
    settings["sources"] = json!([{"id": uuid::Uuid::new_v4().to_string(), "name":"WP2 data", "kind":"directory", "path":source}]);
    backend
        .project_service(project.id.clone(), "settings_set".into(), settings)
        .await
        .unwrap();
    for (chat, prompt) in [
        ("first", reply.first_task.as_deref().unwrap()),
        ("second", "Review the draft"),
    ] {
        backend
            .codex_send_for_chat(
                project.id.clone(),
                None,
                prompt.into(),
                None,
                None,
                None,
                None,
                None,
                Some(chat.into()),
            )
            .await
            .unwrap();
    }
    let log = fs::read_to_string(dir.path().join("requests.jsonl")).unwrap();
    let normal = log
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|v| v["method"] == "thread/start" && v["params"]["ephemeral"] != true)
        .collect::<Vec<_>>();
    assert_eq!(normal.len(), 2);
    for start in normal {
        let instructions = start["params"]["developerInstructions"].as_str().unwrap();
        assert!(instructions.contains("British English") && instructions.contains("WP2 data"));
        assert!(!instructions.contains("Which parent folder?"));
    }
    fs::remove_file(dir.path().join("fake-codex")).unwrap();
    assert!(backend
        .project_setup_turn(request("five", true, "retry"))
        .await
        .is_err());
    assert_eq!(
        fs::read(project.root.join("main.tex")).unwrap(),
        b"original"
    );
    backend.shutdown().await;
}
