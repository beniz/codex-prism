//! Wizard-only app-server processes. Their threads never enter the document session registry.
use crate::Backend;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, VecDeque},
    path::Path,
    process::Stdio,
    sync::Mutex,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::oneshot,
};

pub fn validate_parent(path: &Path) -> Result<(), String> {
    if !path.is_absolute() {
        return Err("Choose an absolute parent directory".into());
    }
    std::fs::read_dir(path).map_err(|e| format!("Cannot read parent directory: {e}"))?;
    tempfile::Builder::new()
        .prefix(".prism-write-test-")
        .tempfile_in(path)
        .and_then(|file| file.close())
        .map_err(|e| format!("Cannot write in parent directory: {e}"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupRequest {
    pub session_id: String,
    pub turn_id: String,
    pub first: bool,
    pub model: String,
    pub effort: String,
    pub template: Value,
    pub draft: Value,
    pub message: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetupReply {
    pub reply: String,
    pub project_name: Option<String>,
    pub parent_directory: Option<String>,
    pub first_task: Option<String>,
    pub instructions: Option<String>,
    pub add_sources: Vec<Location>,
    pub remove_source_ids: Vec<String>,
    pub remove_files: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Location {
    #[serde(rename = "replacesId")]
    pub replaces_id: Option<String>,
    pub kind: String,
    pub path: String,
    pub name: String,
    pub host: Option<String>,
}

impl SetupReply {
    fn parse(text: &str) -> Result<Self, String> {
        let reply: Self =
            serde_json::from_str(text).map_err(|e| format!("Invalid setup reply: {e}"))?;
        if reply.reply.trim().is_empty() {
            return Err("Empty setup reply".into());
        }
        for source in &reply.add_sources {
            match source.kind.as_str() {
                "file" | "directory" if Path::new(&source.path).is_absolute() => {}
                "http" | "serviceApi" => {
                    crate::url_sources::base(&source.kind, &source.path)?;
                }
                "remoteDirectory" if crate::remote_sources::unix_path(&source.path) => {
                    let host = source.host.as_deref().unwrap_or_default();
                    crate::remote_sources::validate_host(host)?;
                }
                _ => return Err(format!("Invalid {} location: {}", source.kind, source.path)),
            }
        }
        Ok(reply)
    }
}

fn schema() -> Value {
    let optional = json!({"type":["string","null"]});
    let strings = json!({"type":"array","items":{"type":"string"}});
    json!({"type":"object","additionalProperties":false,
        "required":["reply","projectName","parentDirectory","firstTask","instructions","addSources","removeSourceIds","removeFiles"],
        "properties":{"reply":{"type":"string"},"projectName":optional,"parentDirectory":optional,"firstTask":optional,"instructions":optional,
        "removeSourceIds":strings,"removeFiles":strings,"addSources":{"type":"array","items":{"type":"object","additionalProperties":false,
        "required":["kind","path","name","host","replacesId"],"properties":{"replacesId":optional,"kind":{"type":"string","enum":["file","directory","remoteDirectory","http","serviceApi"]},"name":{"type":"string"},"path":{"type":"string"},"host":optional}}}}})
}

struct Server {
    _child: Child,
    input: ChildStdin,
    output: Lines<BufReader<ChildStdout>>,
    scratch: tempfile::TempDir,
    thread: String,
    seq: u64,
    early_events: VecDeque<Value>,
}

impl Server {
    async fn start(app: &Backend, request: &SetupRequest) -> Result<Self, String> {
        let scratch =
            tempfile::tempdir_in(&app.inner.config.temp_dir).map_err(|e| e.to_string())?;
        let mut cmd = Command::new(crate::codex::executable(app)?);
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        let mut child = cmd
            .args([
                "app-server",
                "--listen",
                "stdio://",
                "-c",
                "mcp_servers={}",
                "--disable",
                "plugins",
                "--disable",
                "apps",
            ])
            .current_dir(scratch.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("Cannot start Codex: {e}"))?;
        let input = child.stdin.take().ok_or("Missing Codex stdin")?;
        let output = BufReader::new(child.stdout.take().ok_or("Missing Codex stdout")?).lines();
        let mut server = Self {
            _child: child,
            input,
            output,
            scratch,
            thread: String::new(),
            seq: 0,
            early_events: VecDeque::new(),
        };
        server.call("initialize",json!({"clientInfo":{"name":"prism_setup","version":"1"},"capabilities":{"experimentalApi":true}})).await?;
        server.write(json!({"method":"initialized"})).await?;
        let mut params = json!({
            "cwd": server.scratch.path(),
            "ephemeral": true,
            "sandbox": "read-only",
            "approvalPolicy": "never",
            "environments": [],
            "config": {"web_search": "disabled", "features.shell_tool": false},
            "developerInstructions": include_str!("../skills/project-setup/SKILL.md"),
        });
        if !request.model.is_empty() {
            params["model"] = json!(request.model);
        }
        let result = server.call("thread/start", params).await?;
        server.thread = result["thread"]["id"]
            .as_str()
            .ok_or("Missing setup thread")?
            .into();
        Ok(server)
    }

    async fn write(&mut self, value: Value) -> Result<(), String> {
        let mut line = value.to_string().into_bytes();
        line.push(b'\n');
        self.input.write_all(&line).await.map_err(|e| e.to_string())
    }

    async fn next(&mut self) -> Result<Value, String> {
        loop {
            let line = self
                .output
                .next_line()
                .await
                .map_err(|e| e.to_string())?
                .ok_or("Setup Codex process exited")?;
            let value: Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
            if value.get("method").is_some() && value.get("id").is_some() {
                self.write(json!({"id":value["id"],"error":{"code":-32601,"message":"Setup interactions are disabled"}})).await?;
            } else {
                return Ok(value);
            }
        }
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.seq += 1;
        self.write(json!({"id":self.seq,"method":method,"params":params}))
            .await?;
        loop {
            let v = self.next().await?;
            if v["id"].as_u64() == Some(self.seq) {
                if let Some(e) = v.get("error") {
                    return Err(e.to_string());
                }
                return Ok(v["result"].clone());
            }
            // Notifications and RPC replies share stdout. A fast turn may emit
            // its final item before the turn/start response supplies its ID.
            if method == "turn/start"
                && v["params"]["threadId"] == self.thread
                && matches!(
                    v["method"].as_str(),
                    Some("item/completed" | "turn/completed")
                )
            {
                self.early_events.push_back(v);
            }
        }
    }

    async fn turn(&mut self, req: &SetupRequest) -> Result<SetupReply, String> {
        let context =
            json!({"template":req.template,"currentDraft":req.draft,"message":req.message});
        let prompt = if req.first {
            format!("Use $project-setup.\n{context}")
        } else {
            context.to_string()
        };
        let mut params = json!({"threadId":self.thread,"input":[{"type":"text","text":prompt}],"outputSchema":schema()});
        if !req.effort.is_empty() {
            params["effort"] = json!(req.effort);
        }
        self.early_events.clear();
        let result = self.call("turn/start", params).await?;
        let id = result["turn"]["id"].as_str().ok_or("Missing setup turn")?;
        let mut answer = None;
        loop {
            let v = match self.early_events.pop_front() {
                Some(event) => event,
                None => self.next().await?,
            };
            let p = &v["params"];
            if p["threadId"] != self.thread {
                continue;
            }
            match v["method"].as_str() {
                Some("item/completed")
                    if p["turnId"] == id && p["item"]["type"] == "agentMessage" =>
                {
                    answer = p["item"]["text"].as_str().map(String::from)
                }
                Some("turn/completed") if p["turn"]["id"] == id => {
                    if p["turn"]["status"] != "completed" {
                        return Err(p["turn"]["error"]["message"]
                            .as_str()
                            .unwrap_or("Setup turn did not complete")
                            .into());
                    }
                    return SetupReply::parse(&answer.ok_or("Missing setup reply")?);
                }
                _ => {}
            }
        }
    }
}

enum Session {
    Idle(Server),
    Running {
        turn: String,
        _cancel_on_drop: oneshot::Sender<()>,
    },
}
#[derive(Default)]
pub(crate) struct Sessions(Mutex<HashMap<String, Session>>);
impl Sessions {
    pub(crate) fn clear(&self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

impl Backend {
    pub fn close_project_setup(&self, id: &str) {
        self.inner
            .setup
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
    }
    pub async fn project_setup_turn(&self, req: SetupRequest) -> Result<SetupReply, String> {
        let _operation = self.enter()?;
        let mut shutdown = self.inner.cancel.subscribe();
        let (stop, cancel) = oneshot::channel();
        let sessions = &self.inner.setup.0;
        let mut server = {
            let mut all = sessions.lock().map_err(|e| e.to_string())?;
            match (all.get(&req.session_id), req.first) {
                (None, true) | (Some(Session::Idle(_)), false) => {}
                _ => return Err("Setup session is busy or closed".into()),
            }
            match all.insert(
                req.session_id.clone(),
                Session::Running {
                    turn: req.turn_id.clone(),
                    _cancel_on_drop: stop,
                },
            ) {
                Some(Session::Idle(s)) => Some(s),
                _ => None,
            }
        };
        let run = async {
            if server.is_none() {
                server = Some(Server::start(self, &req).await?);
            }
            server
                .as_mut()
                .ok_or("Setup session unavailable")?
                .turn(&req)
                .await
        };
        let result = tokio::select! {
            _ = cancel => Err("Setup cancelled".into()),
            _ = async { if !*shutdown.borrow_and_update() { let _ = shutdown.changed().await; } } => Err("Setup closed".into()),
            result=tokio::time::timeout(Duration::from_secs(180),run)=>result.unwrap_or_else(|_|Err("Setup timed out".into())),
        };
        let mut all = sessions.lock().map_err(|e| e.to_string())?;
        if !matches!(all.get(&req.session_id),Some(Session::Running { turn, .. }) if turn==&req.turn_id)
        {
            return Err("Setup closed".into());
        }
        all.remove(&req.session_id);
        if result.is_ok() {
            if let Some(server) = server {
                all.insert(req.session_id, Session::Idle(server));
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parent_probe_checks_access_and_removes_file() {
        let tmp = tempfile::tempdir().unwrap();
        let parent = tmp.path().join("folder with spaces");
        assert!(validate_parent(&parent).is_err());
        assert!(!parent.exists());
        std::fs::create_dir(&parent).unwrap();
        validate_parent(&parent).unwrap();
        assert_eq!(std::fs::read_dir(&parent).unwrap().count(), 0);
        std::fs::write(parent.join("occupied"), "keep").unwrap();
        assert!(validate_parent(&parent.join("occupied")).is_err());
        assert!(validate_parent(Path::new("relative")).is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o555)).unwrap();
            let result = validate_parent(&parent);
            std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o755)).unwrap();
            // The root user can legitimately create a file in a 0555 directory.
            if std::process::Command::new("id")
                .arg("-u")
                .output()
                .unwrap()
                .stdout
                != b"0\n"
            {
                assert!(result.is_err());
            }
        }
        assert_eq!(std::fs::read_dir(&parent).unwrap().count(), 1);
    }
}
