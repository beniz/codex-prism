//! Prism's copy of public activity from an ephemeral remote research turn.
use crate::{proposals::Proposal, Backend};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    fs::{self, File},
    io::{BufRead, BufReader, Write},
    path::PathBuf,
};

const OUTPUT_LIMIT: usize = 64 * 1024;

fn thread_directory(app: &Backend, project: &str, thread: &str) -> PathBuf {
    let digest = Sha256::digest(json!([project, thread]).to_string());
    app.inner
        .config
        .data_dir
        .join("remote-traces")
        .join(format!("{digest:x}"))
}

fn turn_directory(thread: &std::path::Path, turn: &str) -> PathBuf {
    thread.join(format!("{:x}", Sha256::digest(turn.as_bytes())))
}

fn call_key(args: &Value) -> String {
    format!(
        "{:x}",
        Sha256::digest(json!([args["sourceId"], args["prompt"]]).to_string())
    )
}

// The controller and the remote tool bridge observe the same call on separate
// connections. Scope the argument fingerprint to its owning turn for live grouping.
pub(crate) fn tag_call(params: &mut Value) {
    let turn = &params["turnId"];
    if let Some(key) = research_key(turn, &params["item"]) {
        params["item"]["researchKey"] = json!(key);
    }
}

fn research_key(turn: &Value, item: &Value) -> Option<String> {
    (item["type"] == "mcpToolCall"
        && item["tool"]
            .as_str()
            .is_some_and(|s| s.ends_with("remote_research")))
    .then(|| live_key(turn, &item["arguments"]))
}

fn live_key(turn: &Value, arguments: &Value) -> String {
    format!(
        "{}:{}",
        turn.as_str().unwrap_or_default(),
        call_key(arguments)
    )
}

fn tail(text: &str) -> &str {
    let mut start = text.len().saturating_sub(OUTPUT_LIMIT);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

pub(crate) struct Trace<'a> {
    app: &'a Backend,
    owner: Proposal,
    label: &'a str,
    prefix: String,
    research_key: String,
    journal: Option<File>,
    running: HashMap<String, Value>,
}

impl<'a> Trace<'a> {
    pub fn new(app: &'a Backend, owner: Proposal, label: &'a str, arguments: &Value) -> Self {
        let prefix = format!("remote-{}", uuid::Uuid::new_v4());
        let journal = owner
            .thread_id
            .as_deref()
            .zip(owner.turn_id.as_deref())
            .and_then(|(thread, turn)| {
                let path = turn_directory(&thread_directory(app, &owner.project_id, thread), turn);
                fs::create_dir_all(&path).ok()?;
                File::create_new(path.join(format!(
                    "{:020}-{}-{prefix}.jsonl",
                    chrono::Utc::now().timestamp_micros(),
                    call_key(arguments)
                )))
                .ok()
            });
        let research_key = live_key(&json!(owner.turn_id), arguments);
        Self {
            research_key,
            app,
            owner,
            label,
            prefix,
            journal,
            running: HashMap::new(),
        }
    }

    fn emit(&self, method: &str, mut params: Value) {
        params["threadId"] = json!(self.owner.thread_id);
        params["turnId"] = json!(self.owner.turn_id);
        params["projectId"] = json!(self.owner.project_id);
        params["proposalId"] = json!(self.owner.id);
        params["generation"] = json!(self.owner.generation);
        params["remoteSource"] = json!(self.label);
        let _ = self
            .app
            .emit_agent(json!({"method":method,"params":params}));
    }

    fn item(&mut self, method: &str, item: Value) {
        if let Some(file) = &mut self.journal {
            if writeln!(file, "{item}").is_err() {
                self.journal = None;
            }
        }
        self.emit(method, json!({"item":item}));
    }

    pub fn forward(&mut self, method: &str, params: &Value) {
        match method {
            "item/started" | "item/completed" => {
                let mut item = params["item"].clone();
                let Some(id) = item["id"]
                    .as_str()
                    .map(|id| format!("{}-{id}", self.prefix))
                else {
                    return;
                };
                match item["type"].as_str() {
                    Some("commandExecution") => {
                        let output = item["aggregatedOutput"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .or_else(|| self.running.get(&id)?.get("aggregatedOutput")?.as_str())
                            .unwrap_or("");
                        item["aggregatedOutput"] = json!(tail(output));
                    }
                    Some("agentMessage") => {
                        if item["text"].as_str().unwrap_or("").is_empty() {
                            if let Some(previous) = self.running.get(&id) {
                                item["text"] = previous["text"].clone();
                            }
                        }
                    }
                    Some(
                        "fileChange" | "mcpToolCall" | "dynamicToolCall" | "webSearch"
                        | "imageView" | "fileRead",
                    ) => {}
                    _ => return,
                }
                item["id"] = json!(id);
                item["remoteSource"] = json!(self.label);
                item["remoteRunId"] = json!(self.prefix);
                item["researchKey"] = json!(self.research_key);
                if method == "item/started" {
                    self.running.insert(id, item.clone());
                } else {
                    self.running.remove(&id);
                }
                self.item(method, item);
            }
            "item/commandExecution/outputDelta" | "item/agentMessage/delta" => {
                let (Some(raw), Some(delta)) =
                    (params["itemId"].as_str(), params["delta"].as_str())
                else {
                    return;
                };
                let id = format!("{}-{raw}", self.prefix);
                let Some(item) = self.running.get_mut(&id) else {
                    return;
                };
                let key = if method == "item/agentMessage/delta" {
                    "text"
                } else {
                    "aggregatedOutput"
                };
                let mut output = match item[key].take() {
                    Value::String(s) => s,
                    _ => String::new(),
                };
                output.push_str(tail(delta));
                let trim = output.len() - tail(&output).len();
                output.drain(..trim);
                item[key] = Value::String(output);
                self.emit(method, json!({"itemId":id,"delta":tail(delta)}));
            }
            _ => {}
        }
    }
}

impl Drop for Trace<'_> {
    fn drop(&mut self) {
        for (_, mut item) in std::mem::take(&mut self.running) {
            item["status"] = json!("interrupted");
            self.item("item/completed", item);
        }
    }
}

pub(crate) fn restore(app: &Backend, project: &str, thread: &str, history: &mut Value) {
    let Some(turns) = history["thread"]["turns"].as_array_mut() else {
        return;
    };
    let directory = thread_directory(app, project, thread);
    let has_journals = directory.is_dir();
    for turn in turns {
        let Some(id) = turn["id"].as_str() else {
            continue;
        };
        let dir = turn_directory(&directory, id);
        let turn_id = json!(id);
        if let Some(items) = turn["items"].as_array_mut() {
            for item in items {
                if let Some(key) = research_key(&turn_id, item) {
                    item["researchKey"] = json!(key);
                }
            }
        }
        if !has_journals {
            continue;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        let finished = matches!(
            turn["status"].as_str(),
            Some("completed" | "interrupted" | "failed")
        );
        let Some(items) = turn["items"].as_array_mut() else {
            continue;
        };
        let mut files = entries
            .flatten()
            .map(|entry| entry.path())
            .collect::<Vec<_>>();
        files.sort();
        let mut grouped: BTreeMap<String, VecDeque<Vec<Value>>> = BTreeMap::new();
        for path in files {
            let Some(key) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.split('-').nth(1))
            else {
                continue;
            };
            let Ok(file) = File::open(&path) else {
                continue;
            };
            let mut restored = Vec::new();
            let mut positions = HashMap::new();
            // Older journals also encode the unique run ID in their filename.
            let run_id = path
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| s.splitn(3, '-').nth(2));
            for line in BufReader::new(file).lines().map_while(Result::ok) {
                let Ok(mut item) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if let Some(id) = run_id {
                    item["remoteRunId"] = json!(id);
                }
                let Some(id) = item["id"].as_str() else {
                    continue;
                };
                let index = *positions.entry(id.to_owned()).or_insert(restored.len());
                if index == restored.len() {
                    restored.push(item);
                } else {
                    restored[index] = item;
                }
            }
            if finished {
                for item in &mut restored {
                    if item["status"] == "inProgress" || item["status"] == "running" {
                        item["status"] = json!("interrupted");
                    }
                }
            }
            grouped
                .entry(key.to_owned())
                .or_default()
                .push_back(restored);
        }
        let mut merged = Vec::with_capacity(items.len());
        for item in std::mem::take(items) {
            let key = (item["type"] == "mcpToolCall"
                && item["tool"]
                    .as_str()
                    .is_some_and(|s| s.ends_with("remote_research")))
            .then(|| call_key(&item["arguments"]));
            let parent = item["id"].clone();
            merged.push(item);
            if let Some(runs) = key.and_then(|key| grouped.get_mut(&key)) {
                if let Some(mut run) = runs.pop_front() {
                    for entry in &mut run {
                        entry["remoteParentId"] = parent.clone();
                    }
                    merged.extend(run);
                }
            }
        }
        // Some server versions omit arguments when hydrating old tool calls.
        merged.extend(grouped.into_values().flatten().flatten());
        *items = merged;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_journal_entries_gain_their_run_and_parent_when_reopened() {
        let (_temp, app) = crate::test_backend();
        let dir = turn_directory(&thread_directory(&app, "project", "thread"), "turn");
        fs::create_dir_all(&dir).unwrap();
        let args = json!({"sourceId":"cluster","prompt":"Run the benchmark"});
        let filename = format!("0001-{}-remote-run.jsonl", call_key(&args));
        fs::write(dir.join(filename), b"{\"id\":\"remote-run-note\",\"type\":\"agentMessage\",\"remoteSource\":\"Cluster\",\"text\":\"Progress\"}\n").unwrap();
        let mut history = json!({"thread":{"turns":[{"id":"turn","items":[{"id":"call","type":"mcpToolCall","tool":"remote_research","arguments":args}]}]}});
        restore(&app, "project", "thread", &mut history);
        let note = &history["thread"]["turns"][0]["items"][1];
        assert_eq!(note["remoteRunId"], "remote-run");
        assert_eq!(note["remoteParentId"], "call");
        assert_eq!(note["text"], "Progress");
    }
}
