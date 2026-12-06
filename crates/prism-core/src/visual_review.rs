//! Immutable, project-scoped build artifacts for pending agent reviews.
use crate::{codex, latex, projects, review_storage, Backend};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    sync::{Arc, Weak},
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VisualReview {
    pub generation: String,
    pub main: String,
    pub state: String,
    pub before: Option<String>,
    pub after: Option<String>,
    pub error: Option<String>,
}
#[derive(Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    project: String,
    main: String,
    inputs: BTreeMap<String, String>,
    engine: String,
    options: String,
}
fn directory(app: &Backend, id: &str) -> Result<PathBuf, String> {
    uuid::Uuid::parse_str(id).map_err(|e| e.to_string())?;
    Ok(projects::data_dir(app)?.join("visual-reviews").join(id))
}
fn artifact(app: &Backend, project: &str, id: &str) -> Result<PathBuf, String> {
    if id.len() != 40 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Invalid artifact identifier".into());
    }
    Ok(directory(app, project)?.join(id))
}
// Collaboration records travel with proposals but are never compiler inputs.
fn build_inputs(files: &BTreeMap<String, Vec<u8>>) -> impl Iterator<Item = (&String, &Vec<u8>)> {
    files.iter().filter(|(path, _)| !path.starts_with(".prism-collab/"))
}

pub(crate) fn input_hashes(files: &BTreeMap<String, Vec<u8>>) -> BTreeMap<String, String> {
    build_inputs(files).map(|(path, bytes)| (path.clone(), projects::revision(bytes))).collect()
}

pub(crate) fn capture(
    app: &Backend,
    id: &str,
    main: &str,
    inputs: &BTreeMap<String, Vec<u8>>,
) -> Result<String, String> {
    capture_variant(app, id, main, inputs, "v1:synctex=1;interaction=nonstopmode;existing-bibliography-passes")
}
fn capture_variant(
    app: &Backend,
    id: &str,
    main: &str,
    inputs: &BTreeMap<String, Vec<u8>>,
    options: &str,
) -> Result<String, String> {
    let content = inputs
        .get(main)
        .ok_or("Main document missing from captured inputs")?;
    let manifest = Manifest {
        project: id.into(),
        main: main.into(),
        inputs: input_hashes(inputs),
        engine: match latex::detect_tex_engine(&String::from_utf8_lossy(content)) {
            Some(latex::TexEngine::XeLaTeX) => "xelatex",
            Some(latex::TexEngine::LuaLaTeX) => "lualatex",
            _ => "pdflatex",
        }
        .into(),
        options: options.into(),
    };
    let bytes = serde_json::to_vec(&manifest).map_err(|e| e.to_string())?;
    let key = projects::revision(&bytes);
    let dir = artifact(app, id, &key)?;
    let _pin = pin_workspace(app, id)?;
    let capture_lock = capture_lock(dir.clone())?;
    let _capture = capture_lock.lock().map_err(|e| e.to_string())?;
    if dir.join("manifest.json").exists() {
        return Ok(key);
    }
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let work = dir.join("inputs");
    fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    for (path, bytes) in build_inputs(inputs) {
        let dest = projects::resolve(&work, path)?;
        fs::create_dir_all(dest.parent().ok_or("Invalid input path")?)
            .map_err(|e| e.to_string())?;
        fs::write(dest, bytes).map_err(|e| e.to_string())?;
    }
    projects::save_json(&dir.join("manifest.json"), &manifest)?;
    Ok(key)
}
// Capturing identical inputs must not truncate files another builder is reading.
// Other artifacts, including cached reads, never wait for this copy operation.
static CAPTURE_LOCKS: std::sync::Mutex<BTreeMap<PathBuf, Weak<std::sync::Mutex<()>>>> =
    std::sync::Mutex::new(BTreeMap::new());
fn capture_lock(path: PathBuf) -> Result<Arc<std::sync::Mutex<()>>, String> {
    let mut locks = CAPTURE_LOCKS.lock().map_err(|e| e.to_string())?;
    locks.retain(|_, lock| lock.strong_count() > 0);
    if let Some(lock) = locks.get(&path).and_then(Weak::upgrade) {
        return Ok(lock);
    }
    let lock = Arc::new(std::sync::Mutex::new(()));
    locks.insert(path, Arc::downgrade(&lock));
    Ok(lock)
}
static ACTIVE_BUILDS: std::sync::Mutex<BTreeMap<PathBuf, usize>> =
    std::sync::Mutex::new(BTreeMap::new());
// Register retries while holding ACTIVE_BUILDS so the last release cannot be missed.
static RETRY_CLEANUP: std::sync::Mutex<BTreeMap<PathBuf, std::sync::mpsc::Sender<String>>> =
    std::sync::Mutex::new(BTreeMap::new());

pub(crate) fn detach_cache(app: &Backend, workspace: &std::path::Path, trash: &std::path::Path) -> std::io::Result<bool> {
    let pins = ACTIVE_BUILDS.lock().map_err(|_| std::io::Error::other("Build lock poisoned"))?;
    if pins.keys().any(|key| key.starts_with(workspace)) {
        RETRY_CLEANUP.lock().map_err(|_| std::io::Error::other("Retry lock poisoned"))?
            .insert(workspace.to_owned(), app.inner.cache_cleanup.clone());
        return Ok(false);
    }
    fs::rename(workspace, trash)?;
    Ok(true)
}

pub(crate) struct BuildPin(PathBuf);
impl BuildPin {
    fn new(path: PathBuf) -> Result<Self, String> {
        *ACTIVE_BUILDS
            .lock()
            .map_err(|e| e.to_string())?
            .entry(path.clone())
            .or_default() += 1;
        Ok(Self(path))
    }
}
impl Drop for BuildPin {
    fn drop(&mut self) {
        if let Ok(mut active) = ACTIVE_BUILDS.lock() {
            if let Some(count) = active.get_mut(&self.0) {
                *count -= 1;
                if *count == 0 {
                    active.remove(&self.0);
                    if let Ok(mut retries) = RETRY_CLEANUP.lock() {
                        for path in self.0.ancestors().take(2) {
                            if retries.contains_key(path) && !active.keys().any(|key| key.starts_with(path)) {
                                if let Some(tx) = retries.remove(path) {
                                    if let Some(id) = path.file_name().and_then(|s| s.to_str()) {
                                        let _ = tx.send(id.to_owned());
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
// Weak entries avoid retaining a lock for every historical artifact forever.
static BUILD_LOCKS: std::sync::Mutex<BTreeMap<PathBuf, Weak<tokio::sync::Mutex<()>>>> =
    std::sync::Mutex::new(BTreeMap::new());
fn build_lock(path: PathBuf) -> Result<Arc<tokio::sync::Mutex<()>>, String> {
    let mut locks = BUILD_LOCKS.lock().map_err(|e| e.to_string())?;
    locks.retain(|_, lock| lock.strong_count() > 0);
    if let Some(lock) = locks.get(&path).and_then(Weak::upgrade) {
        return Ok(lock);
    }
    let lock = Arc::new(tokio::sync::Mutex::new(()));
    locks.insert(path, Arc::downgrade(&lock));
    Ok(lock)
}
pub(crate) fn pin_workspace(app: &Backend, workspace: &str) -> Result<BuildPin, String> {
    BuildPin::new(directory(app, workspace)?)
}

struct BuildDirectory(PathBuf);
impl BuildDirectory {
    fn path(&self) -> &std::path::Path {
        &self.0
    }
}
impl Drop for BuildDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

async fn build(app: &Backend, project: &str, key: &str) -> Result<(), String> {
    build_checked(app, project, key, &|| Ok(())).await
}
async fn build_checked(
    app: &Backend,
    project: &str,
    key: &str,
    check: &(dyn Fn() -> Result<(), String> + Sync),
) -> Result<(), String> {
    let _pin = BuildPin::new(artifact(app, project, key)?)?;
    let mut cancel = app.inner.cancel.subscribe();
    if *cancel.borrow() {
        return Err("Backend is shutting down".into());
    }
    let lock = build_lock(artifact(app, project, key)?)?;
    let _build_guard = tokio::select! {
        guard=lock.lock()=>guard,
        _=cancel.changed()=>return Err("Backend is shutting down".into()),
    };
    check()?;
    let started = std::time::Instant::now();
    let dir = artifact(app, project, key)?;
    // Only this artifact is locked; unrelated builds and cache reads proceed.
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with("build-") {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
    if dir.join("output.pdf").exists() {
        projects::save_json(&directory(app, project)?.join("latest.json"), &key)?;
        return Ok(());
    }
    let manifest: Manifest =
        serde_json::from_slice(&fs::read(dir.join("manifest.json")).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    // Each attempt has its own work directory; failed/interrupted output is never reused.
    let work = BuildDirectory(dir.join(format!("build-{}", uuid::Uuid::new_v4())));
    fs::create_dir(&work.0).map_err(|e| e.to_string())?;
    for (path, hash) in &manifest.inputs {
        let bytes =
            fs::read(projects::resolve(&dir.join("inputs"), path)?).map_err(|e| e.to_string())?;
        if projects::revision(&bytes) != *hash {
            return Err("Captured build input is corrupt".into());
        }
        let dest = projects::resolve(work.path(), path)?;
        fs::create_dir_all(dest.parent().ok_or("Invalid input path")?)
            .map_err(|e| e.to_string())?;
        fs::write(dest, bytes).map_err(|e| e.to_string())?;
    }
    let content =
        fs::read_to_string(work.path().join(&manifest.main)).map_err(|e| e.to_string())?;
    let pdf = latex::compile_preview_checked(
        &app.inner.latex,
        work.path(),
        &manifest.main,
        &content,
        app.inner.cancel.subscribe(),
        check,
    )
    .await?;
    let stem = std::path::Path::new(&manifest.main)
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or("Invalid root")?;
    let sync = work.path().join(format!("{stem}.synctex.gz"));
    let mapping_started = std::time::Instant::now();
    let locations = if sync.exists() {
        use std::io::Read;
        let mut text = String::new();
        flate2::read::GzDecoder::new(fs::File::open(&sync).map_err(|e| e.to_string())?)
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        fs::copy(&sync, dir.join("output.synctex.gz")).map_err(|e| e.to_string())?;
        latex::forward_synctex(&text, work.path())
    } else {
        let _ = fs::remove_file(dir.join("output.synctex.gz"));
        vec![]
    };
    eprintln!(
        "visual-review mapping: {}ms, {} locations",
        mapping_started.elapsed().as_millis(),
        locations.len()
    );
    projects::save_json(&dir.join("locations.json"), &locations)?;
    fs::write(dir.join("build-root.txt"), work.path().to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
    fs::write(dir.join("output.tmp"), pdf).map_err(|e| e.to_string())?;
    fs::rename(dir.join("output.tmp"), dir.join("output.pdf")).map_err(|e| e.to_string())?;
    projects::save_json(&directory(app, project)?.join("latest.json"), &key)?;
    eprintln!(
        "visual-review build: {}ms, {} locations",
        started.elapsed().as_millis(),
        locations.len()
    );
    Ok(())
}
#[cfg(test)]
pub(crate) async fn prepare(app: &Backend, id: &str, main: &str) {
    let prepare = || -> Result<(String, String), String> {
        let _guard = app.inner.projects.0.lock().map_err(|e| e.to_string())?;
        let path = codex::review_path(app, id)?;
        let mut r = review_storage::load(&path)?;
        let captured = capture(app, id, main, &r.before);
        let key = captured.as_ref().ok().cloned();
        let generation = uuid::Uuid::new_v4().to_string();
        r.visual = Some(VisualReview {
            generation: generation.clone(),
            main: main.into(),
            state: if key.is_some() {
                "preparing"
            } else {
                "unavailable"
            }
            .into(),
            before: key.clone(),
            after: None,
            error: captured.as_ref().err().cloned(),
        });
        review_storage::save(&path, &r)?;
        Ok((generation, captured?))
    };
    if let Ok((generation, key)) = prepare() {
        if let Err(error) = build(app, id, &key).await {
            let _ = update(app, id, &generation, |v| {
                v.before = None;
                v.state = "unavailable".into();
                v.error = Some(error);
            });
        }
    }
    let _ = cleanup(app, id).await;
}
fn update(
    app: &Backend,
    id: &str,
    generation: &str,
    edit: impl FnOnce(&mut VisualReview),
) -> Result<(), String> {
    let _guard = app.inner.projects.0.lock().map_err(|e| e.to_string())?;
    let path = codex::review_path(app, id)?;
    let mut value: Value = serde_json::from_slice(&fs::read(&path).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    if let Some(mut visual) =
        serde_json::from_value::<Option<VisualReview>>(value["visual"].clone())
            .map_err(|e| e.to_string())?
    {
        if visual.generation == generation {
            edit(&mut visual);
            let encoded = json!(visual);
            if value["visual"] != encoded {
                value["visual"] = encoded;
                projects::save_json(&path, &value)?;
            }
        }
    }
    Ok(())
}
fn load_header(path: &std::path::Path) -> Result<codex::Review, String> {
    let value: Value = serde_json::from_slice(&fs::read(path).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    Ok(codex::Review {
        active: value["active"].as_bool().unwrap_or(false),
        visual: serde_json::from_value(value["visual"].clone()).map_err(|e| e.to_string())?,
        ..Default::default()
    })
}
pub(crate) async fn service(
    app: &Backend,
    id: &str,
    operation: &str,
    args: Value,
) -> Result<Value, String> {
    let _pin = pin_workspace(app, id)?;
    let (r, stale) = {
        let _guard = app.inner.projects.0.lock().map_err(|e| e.to_string())?;
        let path = codex::review_path(app, id)?;
        if !path.exists() {
            return if operation == "visual_report" {
                Ok(json!({"state":"unavailable"}))
            } else {
                Err("Review is no longer pending".into())
            };
        }
        let r = load_header(&path)?;
        let current = if operation == "visual_report" {
            Some(projects::snapshot(&projects::get(app, id)?.root)?)
        } else {
            None
        };
        let stale = if let (Some(key), Some(current)) =
            (r.visual.as_ref().and_then(|v| v.after.as_ref()), current)
        {
            let m: Manifest = serde_json::from_slice(
                &fs::read(artifact(app, id, key)?.join("manifest.json"))
                    .map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
            m.inputs
                != current
                    .iter()
                    .map(|(p, b)| (p.clone(), projects::revision(b)))
                    .collect()
        } else {
            false
        };
        (r, stale)
    };
    let Some(mut v) = r.visual else {
        return if operation == "visual_report" {
            Ok(json!({"state":"unavailable","error":"This review has no captured baseline."}))
        } else {
            Err("This review has no captured baseline".into())
        };
    };
    if r.active {
        return if operation == "visual_report" {
            Ok(json!({"state":"preparing"}))
        } else {
            Err("Review is still active".into())
        };
    }
    if stale {
        return Ok(json!({"state":"stale","error":"Project files changed outside this review."}));
    }
    if operation == "visual_report" {
        if let Some(after) = &v.after {
            let result = build(app, id, after).await;
            v.state = if result.is_ok() && v.before.is_some() {
                "ready"
            } else {
                "unavailable"
            }
            .into();
            if let Err(error) = result {
                v.error = Some(error);
            } else if v.before.is_some() {
                v.error = None;
            }
            let after_key = v.after.clone();
            update(app, id, &v.generation, |stored| {
                if stored.after == after_key {
                    stored.state = v.state.clone();
                    stored.error = v.error.clone();
                }
            })?;
        } else {
            v.state = "unavailable".into();
        }
        // Re-check generation and revision after asynchronous compilation.
        let path = codex::review_path(app, id)?;
        let _guard = app.inner.projects.0.lock().map_err(|e| e.to_string())?;
        let current = load_header(&path)?;
        if current.active
            || current
                .visual
                .as_ref()
                .is_none_or(|c| c.generation != v.generation || c.after != v.after)
        {
            return Ok(json!({"state":"stale"}));
        }
        if let Some(key) = &v.after {
            let m: Manifest = serde_json::from_slice(
                &fs::read(artifact(app, id, key)?.join("manifest.json"))
                    .map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
            let now = projects::snapshot(&projects::get(app, id)?.root)?;
            if m.inputs
                != now
                    .iter()
                    .map(|(p, b)| (p.clone(), projects::revision(b)))
                    .collect()
            {
                return Ok(
                    json!({"state":"stale","error":"Project files changed outside this review."}),
                );
            }
        }
        return Ok(json!(v));
    }
    let key = args["artifactId"].as_str().ok_or("Missing artifactId")?;
    if ![v.before.as_deref(), v.after.as_deref()].contains(&Some(key)) {
        return Err("Artifact does not belong to this review".into());
    }
    let dir = artifact(app, id, key)?;
    match operation {
        "visual_pdf" => Ok(json!(
            fs::read(dir.join("output.pdf")).map_err(|e| e.to_string())?
        )),
        "visual_locations" => {
            let locations: Vec<latex::SourceBox> = serde_json::from_slice(
                &fs::read(dir.join("locations.json")).map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
            let path = args["path"].as_str().ok_or("Missing path")?;
            let start = args["start"].as_u64().ok_or("Missing start")?;
            let end = args["end"].as_u64().ok_or("Missing end")?;
            Ok(json!(locations
                .into_iter()
                .filter(|b| b.file == path && b.line as u64 >= start && b.line as u64 <= end)
                .collect::<Vec<_>>()))
        }
        _ => Err("Unknown visual operation".into()),
    }
}

/// Serialize with builders and snapshot capture so nothing referenced by a job or
/// a rollback review is collected. Keep one successful baseline after resolution.
pub(crate) async fn cleanup(app: &Backend, id: &str) -> Result<(), String> {
    let _project = app.inner.projects.0.lock().map_err(|e| e.to_string())?;
    let dir = directory(app, id)?;
    // Hold this guard through deletion so pin registration/capture cannot race it.
    let active = ACTIVE_BUILDS.lock().map_err(|e| e.to_string())?;
    if active.contains_key(&dir) {
        return Ok(());
    }
    let mut used = std::collections::HashSet::<String>::new();
    fn collect(r: &codex::Review, used: &mut std::collections::HashSet<String>) {
        if let Some(v) = &r.visual {
            used.extend(v.before.iter().chain(v.after.iter()).cloned());
        }
        if let Some(previous) = &r.previous {
            collect(previous, used);
        }
    }
    let path = codex::review_path(app, id)?;
    if path.exists() {
        collect(&review_storage::load(&path)?, &mut used);
    }
    if let Ok(bytes) = fs::read(dir.join("latest.json")) {
        if let Ok(key) = serde_json::from_slice::<String>(&bytes) {
            used.insert(key);
        }
    }
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with("result-") {
                if let Ok(bytes) = fs::read(entry.path()) {
                    if let Ok(Some(key)) = serde_json::from_slice::<Option<String>>(&bytes) {
                        used.insert(key);
                    }
                }
            }
        }
    }
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let pinned = active.contains_key(&entry.path());
            if entry.path().is_dir() && !used.contains(&name) && !pinned {
                let _ = fs::remove_dir_all(entry.path());
            } else if entry.path().is_dir() && !pinned {
                if let Ok(children) = fs::read_dir(entry.path()) {
                    for child in children.flatten() {
                        if child.file_name().to_string_lossy().starts_with("build-") {
                            let _ = fs::remove_dir_all(child.path());
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(app: &Backend, root: &std::path::Path, text: &str) -> String {
        fs::create_dir_all(root).unwrap();
        fs::write(root.join("main.tex"), text).unwrap();
        app.project_register(root.to_string_lossy().into())
            .unwrap()
            .id
    }
    const BEFORE: &str = "\\documentclass{article}\n\\begin{document}\nOriginal passage for visual review.\n\\end{document}\n";
    #[tokio::test]
    async fn immutable_artifacts_reuse_invalidate_and_survive_restart_and_undo() {
        let (tmp, app) = crate::test_backend();
        let root = tmp.path().join("project");
        let id = fixture(&app, &root, BEFORE);
        let inputs = projects::snapshot(&root).unwrap();
        let key = capture(&app, &id, "main.tex", &inputs).unwrap();
        assert_eq!(key, capture(&app, &id, "main.tex", &inputs).unwrap());
        let mut changed = inputs.clone();
        changed.insert("figure.bin".into(), vec![0, 255]);
        assert_ne!(key, capture(&app, &id, "main.tex", &changed).unwrap());
        if which::which("pdflatex").is_err() {
            return;
        }
        let path = codex::review_path(&app, &id).unwrap();
        let mut review = codex::Review {
            project_id: id.clone(),
            active: true,
            before: inputs,
            ..Default::default()
        };
        review_storage::save(&path, &review).unwrap();
        prepare(&app, &id, "main.tex").await;
        review = review_storage::load(&path).unwrap();
        assert!(review.visual.as_ref().unwrap().before.is_some());
        fs::write(root.join("main.tex"), BEFORE.replace("Original", "Updated")).unwrap();
        review.after = projects::snapshot(&root).unwrap();
        review.active = false;
        review.visual.as_mut().unwrap().after =
            Some(capture(&app, &id, "main.tex", &review.after).unwrap());
        review_storage::save(&path, &review).unwrap();
        let report = service(&app, &id, "visual_report", json!({}))
            .await
            .unwrap();
        assert_eq!(report["state"], "ready");
        let before = report["before"].as_str().unwrap();
        let after = report["after"].as_str().unwrap();
        assert_ne!(before, after);
        let geometry = service(
            &app,
            &id,
            "visual_locations",
            json!({"artifactId":after,"path":"main.tex","start":3,"end":3}),
        )
        .await
        .unwrap();
        assert!(!geometry.as_array().unwrap().is_empty());
        let rebuilt = fs::metadata(artifact(&app, &id, after).unwrap().join("output.pdf"))
            .unwrap()
            .modified()
            .unwrap();
        service(&app, &id, "visual_report", json!({}))
            .await
            .unwrap();
        assert_eq!(
            rebuilt,
            fs::metadata(artifact(&app, &id, after).unwrap().join("output.pdf"))
                .unwrap()
                .modified()
                .unwrap()
        );
        assert!(service(
            &app,
            &id,
            "visual_pdf",
            json!({"artifactId":"../output.pdf"})
        )
        .await
        .is_err());
        let persisted = review_storage::load(&path).unwrap();
        assert_eq!(persisted.visual.unwrap().state, "ready");
        fs::write(root.join("main.tex"), "external change").unwrap();
        assert_eq!(
            service(&app, &id, "visual_report", json!({}))
                .await
                .unwrap()["state"],
            "stale"
        );
        fs::write(root.join("main.tex"), BEFORE.replace("Original", "Updated")).unwrap();
        app.project_resolve_review(id.clone(), "main.tex".into(), true)
            .unwrap();
        assert_eq!(fs::read_to_string(root.join("main.tex")).unwrap(), BEFORE);
        cleanup(&app, &id).await.unwrap();
        assert!(artifact(&app, &id, after).unwrap().exists()); // latest reusable baseline
    }
    #[tokio::test]
    async fn included_files_partial_decisions_and_after_failure_are_revision_safe() {
        if which::which("pdflatex").is_err() {
            return;
        }
        let (tmp, app) = crate::test_backend();
        let root = tmp.path().join("project");
        let main="\\documentclass[twocolumn]{article}\n\\begin{document}\n\\input{part}\n\\[ E=mc^2 \\]\n\\begin{tabular}{cc} A & B \\\\ C & D \\end{tabular}\n\\end{document}";
        let id = fixture(&app, &root, main);
        fs::write(
            root.join("part.tex"),
            "Included original passage.\n\nSecond paragraph.",
        )
        .unwrap();
        fs::write(root.join("notes.txt"), "original notes").unwrap();
        fs::write(root.join("second.txt"), "original second file").unwrap();
        let path = codex::review_path(&app, &id).unwrap();
        review_storage::save(
            &path,
            &codex::Review {
                project_id: id.clone(),
                active: true,
                before: projects::snapshot(&root).unwrap(),
                ..Default::default()
            },
        )
        .unwrap();
        prepare(&app, &id, "main.tex").await;
        let mut r = review_storage::load(&path).unwrap();
        let baseline = r.visual.as_ref().unwrap().before.clone().unwrap();
        fs::write(
            root.join("part.tex"),
            "Included revised passage.\n\nSecond paragraph.",
        )
        .unwrap();
        fs::write(root.join("notes.txt"), "revised notes").unwrap();
        fs::write(root.join("second.txt"), "revised second file").unwrap();
        r.active = false;
        r.after = projects::snapshot(&root).unwrap();
        r.visual.as_mut().unwrap().after = Some(capture(&app, &id, "main.tex", &r.after).unwrap());
        review_storage::save(&path, &r).unwrap();
        let report = service(&app, &id, "visual_report", json!({}))
            .await
            .unwrap();
        assert_eq!(report["state"], "ready");
        let locations = service(
            &app,
            &id,
            "visual_locations",
            json!({"artifactId":report["after"],"path":"part.tex","start":1,"end":1}),
        )
        .await
        .unwrap();
        assert!(!locations.as_array().unwrap().is_empty());
        app.project_resolve_review(id.clone(), "part.tex".into(), true)
            .unwrap();
        let remaining = service(&app, &id, "visual_report", json!({}))
            .await
            .unwrap();
        assert_eq!(remaining["state"], "ready");
        assert_eq!(remaining["before"], baseline);
        assert_ne!(remaining["after"], report["after"]);
        // Keep does not change the after artifact or touch the retained baseline.
        app.project_resolve_review(id.clone(), "notes.txt".into(), false)
            .unwrap();
        let kept = review_storage::load(&path).unwrap();
        assert_eq!(
            kept.visual.as_ref().unwrap().after.as_deref(),
            remaining["after"].as_str()
        );
        // A failed after artifact can never stand in for the last successful PDF.
        let mut failed = kept;
        let mut inputs = projects::snapshot(&root).unwrap();
        inputs.insert(
            "main.tex".into(),
            b"\\documentclass{missing-visual-class}".to_vec(),
        );
        fs::write(root.join("main.tex"), &inputs["main.tex"]).unwrap();
        failed.visual.as_mut().unwrap().after =
            Some(capture(&app, &id, "main.tex", &inputs).unwrap());
        review_storage::save(&path, &failed).unwrap();
        assert_eq!(
            service(&app, &id, "visual_report", json!({}))
                .await
                .unwrap()["state"],
            "unavailable"
        );
        assert!(!artifact(
            &app,
            &id,
            failed.visual.as_ref().unwrap().after.as_ref().unwrap()
        )
        .unwrap()
        .join("output.pdf")
        .exists());
        // An obsolete asynchronous result cannot alter a newer generation.
        let mut newer = failed;
        newer.visual.as_mut().unwrap().generation = "new-generation".into();
        newer.visual.as_mut().unwrap().state = "preparing".into();
        review_storage::save(&path, &newer).unwrap();
        update(&app, &id, report["generation"].as_str().unwrap(), |v| {
            v.state = "ready".into()
        })
        .unwrap();
        assert_ne!(
            review_storage::load(&path).unwrap().visual.unwrap().state,
            "ready"
        );
    }

    #[tokio::test]
    #[ignore = "requires PRISM_TEST_PROJECT and PRISM_TEST_MAIN; immutable copies only"]
    async fn retained_large_document_builds_are_bounded_and_reusable() {
        let (tmp, app) = crate::test_backend();
        let source = PathBuf::from(std::env::var("PRISM_TEST_PROJECT").unwrap());
        let main = std::env::var("PRISM_TEST_MAIN").unwrap();
        let inputs = projects::snapshot(&source).unwrap();
        let root = tmp.path().join("project");
        fs::create_dir_all(&root).unwrap();
        let id = app
            .project_register(root.to_string_lossy().into())
            .unwrap()
            .id;
        let key = capture(&app, &id, &main, &inputs).unwrap();
        build(&app, &id, &key).await.unwrap();
        let start = std::time::Instant::now();
        for _ in 0..5 {
            assert_eq!(capture(&app, &id, &main, &inputs).unwrap(), key);
            build(&app, &id, &key).await.unwrap();
        }
        let pdf = fs::read(artifact(&app, &id, &key).unwrap().join("output.pdf")).unwrap();
        eprintln!(
            "visual-review large fixture: {} bytes, five retained builds {}ms",
            pdf.len(),
            start.elapsed().as_millis()
        );
        if let Ok(output) = std::env::var("PRISM_TEST_OUTPUT") {
            fs::write(output, pdf).unwrap();
        }
    }

    #[tokio::test]
    async fn failed_baseline_does_not_block_turn_and_old_pdf_is_not_a_build() {
        let (tmp, app) = crate::test_backend();
        let root = tmp.path().join("project");
        let id = fixture(
            &app,
            &root,
            "\\documentclass{missing-class-for-visual-test}\n\\begin{document}bad\\end{document}",
        );
        fs::write(root.join("main.pdf"), b"%PDF-old output").unwrap();
        let path = codex::review_path(&app, &id).unwrap();
        review_storage::save(
            &path,
            &codex::Review {
                project_id: id.clone(),
                active: true,
                before: projects::snapshot(&root).unwrap(),
                ..Default::default()
            },
        )
        .unwrap();
        prepare(&app, &id, "main.tex").await;
        let r = review_storage::load(&path).unwrap();
        assert!(r.active);
        assert!(r.visual.as_ref().unwrap().before.is_none());
        assert_eq!(r.visual.unwrap().state, "unavailable");
        assert_eq!(fs::read(root.join("main.pdf")).unwrap(), b"%PDF-old output");
    }
}

/// Proposal artifacts are addressed by immutable inputs and owned by a workspace.
/// They never consult or overwrite the legacy project review.
static RESULT_INDEX_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn result_index(
    app: &Backend,
    workspace: &str,
    main: &str,
    files: &BTreeMap<String, Vec<u8>>,
) -> Result<PathBuf, String> {
    result_index_from_hashes(app, workspace, main, &input_hashes(files))
}

fn result_index_from_hashes(
    app: &Backend, workspace: &str, main: &str, hashes: &BTreeMap<String, String>,
) -> Result<PathBuf, String> {
    let fingerprint =
        projects::revision(&serde_json::to_vec(&(main, hashes)).map_err(|e| e.to_string())?);
    Ok(directory(app, workspace)?.join(format!("result-{fingerprint}.json")))
}
pub(crate) fn read_build(app: &Backend, workspace: &str, key: &str) -> Result<crate::ProjectPdf, String> {
    let dir = artifact(app, workspace, key)?;
    // output.pdf is the commit marker, written after all navigation metadata.
    let bytes = fs::read(dir.join("output.pdf")).map_err(|e| e.to_string())?;
    if !bytes.starts_with(b"%PDF-") {
        return Err("Invalid preview PDF".into());
    }
    let locations: Vec<latex::SourceBox> =
        serde_json::from_slice(&fs::read(dir.join("locations.json")).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    Ok(crate::ProjectPdf { bytes, metadata: json!({"artifactId":key,"locations":locations}) })
}
/// Read-only with respect to compilation: even full-build mode can reuse a PDF on navigation.
pub(crate) fn load_proposal_pdf(
    app: &Backend,
    workspace: &str,
    main: &str,
    files: &BTreeMap<String, Vec<u8>>,
) -> Result<Option<crate::ProjectPdf>, String> {
    let _pin = pin_workspace(app, workspace)?;
    let index = result_index(app, workspace, main, files)?;
    let _index = RESULT_INDEX_LOCK.lock().map_err(|e| e.to_string())?;
    if let Ok(bytes) = fs::read(&index) {
        if let Ok(key) = serde_json::from_slice::<Option<String>>(&bytes) {
            return Ok(key
                .and_then(|key| read_build(app, workspace, &key).ok()));
        }
    }
    // Upgrade older caches once per immutable input set, including full-build artifacts.
    let hashes = input_hashes(files);
    let mut found = None;
    if let Ok(entries) = fs::read_dir(directory(app, workspace)?) {
        for entry in entries.flatten() {
            let Ok(bytes) = fs::read(entry.path().join("manifest.json")) else {
                continue;
            };
            let Ok(manifest) = serde_json::from_slice::<Manifest>(&bytes) else {
                continue;
            };
            if manifest.project == workspace && manifest.main == main && manifest.inputs == hashes {
                let key = entry.file_name().to_string_lossy().to_string();
                if let Ok(build) = read_build(app, workspace, &key) {
                    found = Some((key, build));
                    break;
                }
            }
        }
    }
    fs::create_dir_all(index.parent().ok_or("Invalid build index")?).map_err(|e| e.to_string())?;
    projects::save_json(&index, &found.as_ref().map(|(key, _)| key))?;
    Ok(found.map(|(_, build)| build))
}
pub(crate) async fn proposal_pdf_policy(
    app: &Backend,
    workspace: &str,
    main: &str,
    files: &BTreeMap<String, Vec<u8>>,
    incremental: bool,
    check: &(dyn Fn() -> Result<(), String> + Sync),
) -> Result<crate::ProjectPdf, String> {
    let _pin = pin_workspace(app, workspace)?;
    // Deduplicate full-build requests too, without reusing an artifact on an explicit rebuild.
    let index = result_index(app, workspace, main, files)?;
    let previous = fs::read(&index).ok();
    let request_lock = build_lock(index.clone())?;
    let mut cancel = app.inner.cancel.subscribe();
    if *cancel.borrow() {
        return Err("Backend is shutting down".into());
    }
    let _guard = tokio::select! {
        guard = request_lock.lock() => guard,
        _ = cancel.changed() => return Err("Backend is shutting down".into()),
    };
    check()?;
    if fs::read(&index).ok() != previous {
        if let Some(cached) = load_proposal_pdf(app, workspace, main, files)? {
            return Ok(cached);
        }
    }
    let key = if incremental { capture(app, workspace, main, files)? } else { capture_variant(app, workspace, main, files, &format!("full:{}", uuid::Uuid::new_v4()))? };
    build_checked(app, workspace, &key, check).await?;
    check()?;
    let _index = RESULT_INDEX_LOCK.lock().map_err(|e| e.to_string())?;
    projects::save_json(&index, &Some(&key))?;
    read_build(app, workspace, &key)
}

/// Rebase only SyncTeX input records, using native path joins. In particular,
/// Windows verbatim paths must not acquire forward slashes from TeX output.
fn rebase_synctex(data: &str, original: &str, destination: &std::path::Path) -> String {
    let normalize = |path: &str| {
        let path = path.replace('\\', "/");
        path.strip_prefix("//?/").unwrap_or(&path).trim_end_matches('/').to_string()
    };
    let prefix = format!("{}/", normalize(original));
    let mut result = String::new();
    for line in data.lines() {
        let rewritten = line.strip_prefix("Input:")
            .and_then(|rest| rest.split_once(':'))
            .and_then(|(tag, path)| {
                let path = normalize(path);
                let relative = path.strip_prefix(&prefix)?;
                let mut target = destination.to_path_buf();
                for part in relative.split('/') { target.push(part); }
                Some(format!("Input:{tag}:{}", target.display()))
            });
        result.push_str(rewritten.as_deref().unwrap_or(line));
        result.push('\n');
    }
    result
}

// If a local mapping is ambiguous, preserve the old full-copy behavior.
fn accepted_sources(sync: &str, original: &str, files: &BTreeMap<String, Vec<u8>>, main: &str)
    -> Option<std::collections::BTreeSet<String>> {
    let normalize = |s: &str| s.replace('\\', "/").trim_start_matches("//?/").to_owned();
    let prefix = format!("{}/", normalize(original).trim_end_matches('/'));
    let mut paths = std::collections::BTreeSet::new();
    for line in sync.lines().filter_map(|line| line.strip_prefix("Input:")) {
        let (_, path) = line.split_once(':')?;
        let path = normalize(path);
        if let Some(local) = path.strip_prefix(&prefix) {
            let local = local.trim_start_matches("./");
            if local.split('/').any(|p| p == ".." || p == ".") { return None; }
            if !files.contains_key(local) {
                // TeX also records intermediate files absent from the source snapshot.
                if matches!(std::path::Path::new(local).extension().and_then(|e| e.to_str()),
                    Some("aux" | "bbl" | "toc" | "lof" | "lot" | "out" | "nav" | "snm" | "vrb")) {
                    continue;
                }
                return None;
            }
            paths.insert(local.to_owned());
        } else if !path.starts_with('/') && path.as_bytes().get(1) != Some(&b':') {
            return None;
        }
    }
    if paths.is_empty() { return None; }
    paths.insert(main.to_owned());
    Some(paths)
}

/// Promote only complete immutable builds whose entire input set matches acceptance.
/// Failure is an optimization miss: the caller will compile normally.
pub(crate) fn promote_proposal_builds(app: &Backend, workspace: &str, root: &std::path::Path, files: &BTreeMap<String, Vec<u8>>) -> BTreeMap<String, String> {
    let mut promoted = BTreeMap::new();
    let Ok(_pin) = pin_workspace(app, workspace) else {
        return promoted;
    };
    let Ok(base) = directory(app, workspace) else {
        return promoted;
    };
    let Ok(entries) = fs::read_dir(base) else {
        return promoted;
    };
    let hashes = input_hashes(files);
    for entry in entries.flatten() {
        let attempt = || -> Result<(String, String), String> {
            let dir = entry.path();
            let manifest: Manifest = serde_json::from_slice(&fs::read(dir.join("manifest.json")).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            if manifest.inputs != hashes || manifest.project != workspace { return Err("Different inputs".into()); }
            let key = entry.file_name().to_string_lossy().into_owned();
            // Full builds can produce several artifacts for the same inputs. Prefer
            // the result actually returned to the chat over an older matching PDF.
            let index = result_index_from_hashes(app, workspace, &manifest.main, &hashes)?;
            if let Ok(bytes) = fs::read(index) {
                if serde_json::from_slice::<Option<String>>(&bytes).ok().flatten().is_some_and(|selected| selected != key) {
                    return Err("Superseded build".into());
                }
            }
            let pdf = fs::read(dir.join("output.pdf")).map_err(|e| e.to_string())?;
            if !pdf.starts_with(b"%PDF-") { return Err("Invalid PDF".into()); }
            let original = fs::read_to_string(dir.join("build-root.txt")).map_err(|e| e.to_string())?;
            if original.is_empty() { return Err("Missing build origin".into()); }
            use std::io::Read;
            let mut sync = String::new();
            flate2::read::GzDecoder::new(fs::File::open(dir.join("output.synctex.gz")).map_err(|e|e.to_string())?).read_to_string(&mut sync).map_err(|e|e.to_string())?;
            let _guard = crate::accepted_cache::gate(root).map_err(|e| e.to_string())?;
            let relative = format!(".prism/accepted/{}", uuid::Uuid::new_v4());
            let dest = projects::resolve(root, &relative)?;
            fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
            let dest = fs::canonicalize(dest).map_err(|e| e.to_string())?;
            let mapped = accepted_sources(&sync, &original, files, &manifest.main);
            // A failed/interrupted publication can be recognized by the collector.
            crate::accepted_cache::mark(&dest).map_err(|e| e.to_string())?;
            for (name, bytes) in build_inputs(files) {
                if mapped.as_ref().is_some_and(|paths| !paths.contains(name.as_str())) { continue; }
                let path = projects::resolve(&dest, name)?;
                fs::create_dir_all(path.parent().ok_or("Invalid source")?).map_err(|e|e.to_string())?;
                fs::write(path, bytes).map_err(|e|e.to_string())?;
            }
            let stem = std::path::Path::new(&manifest.main).file_stem().and_then(|s|s.to_str()).ok_or("Invalid main")?;
            fs::write(dest.join(format!("{stem}.synctex")), rebase_synctex(&sync, &original, &dest)).map_err(|e|e.to_string())?;
            fs::write(dest.join(format!("{stem}.pdf")), pdf).map_err(|e|e.to_string())?;
            projects::save_json(&dest.join(format!("{stem}.prism-inputs.json")), &manifest.inputs)?;
            let pointer =
                projects::resolve(root, &crate::latex::accepted_pointer(root, &manifest.main))?;
            fs::create_dir_all(pointer.parent().ok_or("Invalid pointer")?)
                .map_err(|e| e.to_string())?;
            projects::save_json(&pointer, &format!("{relative}/{stem}.pdf"))?;
            Ok((manifest.main, key))
        };
        if let Ok((main, key)) = attempt() { promoted.insert(main, key); }
    }
    if !promoted.is_empty() { crate::accepted_cache::schedule(root); }
    promoted
}

#[cfg(test)]
mod promotion_tests {
    use super::*;
    #[test]
    fn rebases_windows_and_unix_inputs_without_rewriting_other_records() {
        let dest = PathBuf::from("accepted");
        for (original, input) in [
            (r"C:\old\build", "C:/old/build/chapter/main.tex"),
            (r"\\?\C:\old\build", "C:/old/build/chapter/main.tex"),
            (r"\\?\C:\old\build", r"\\?\C:\old\build\chapter\main.tex"),
            ("/old/build", "/old/build/chapter/main.tex"),
        ] {
            let data = format!("Input:12:{input}\nInput:2:/external/style.sty\nOutput:pdf\n");
            let rebased = rebase_synctex(&data, original, &dest);
            assert_eq!(rebased, format!("Input:12:{}\nInput:2:/external/style.sty\nOutput:pdf\n", dest.join("chapter").join("main.tex").display()));
        }
        assert_eq!(rebase_synctex("Input:1:/old/build-other/main.tex\n", "/old/build", &dest), "Input:1:/old/build-other/main.tex\n");
    }
    #[test]
    fn compact_capture_handles_custom_inputs_and_generated_files() {
        let files = ["main.tex", "chapters/results.part", "figures/data.png", "archive.zip"]
            .map(|name| (name.to_owned(), vec![])).into_iter().collect();
        let map = "Input:1:C:/work/./main.tex\nInput:2:C:/work/chapters/results.part\nInput:3:C:/work/main.aux\nInput:4:/texlive/latex.sty";
        assert_eq!(accepted_sources(map, r"C:\work", &files, "main.tex").unwrap(),
            ["main.tex".to_owned(), "chapters/results.part".to_owned()].into_iter().collect());
        for ambiguous in ["", "Input:1:chapters/results.part", "Input:1:C:/work/../data"] {
            assert!(accepted_sources(ambiguous, r"C:\work", &files, "main.tex").is_none());
        }
    }

    #[tokio::test]
    async fn accepted_build_requires_identical_inputs_and_preserves_navigation() {
        let (tmp, app) = crate::test_backend();
        let root = tmp.path().join("document");
        fs::create_dir(&root).unwrap();
        let workspace = uuid::Uuid::new_v4().to_string();
        let mut files = BTreeMap::from([("main.tex".into(), b"\\section{Title}\n".to_vec()), ("image.png".into(), vec![1,2,3])]);
        let key = capture(&app, &workspace, "main.tex", &files).unwrap();
        files.insert(".prism-collab/checkpoint.json".into(), b"metadata".to_vec());
        let dir = artifact(&app, &workspace, &key).unwrap();
        assert!(promote_proposal_builds(&app, &workspace, &root, &files).is_empty());
        fs::write(dir.join("output.pdf"), b"%PDF-1.4 reviewed").unwrap();
        fs::write(dir.join("build-root.txt"), "/old/build").unwrap();
        use std::io::Write;
        let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gzip.write_all(b"Input:1:/old/build/main.tex\n").unwrap();
        fs::write(dir.join("output.synctex.gz"), gzip.finish().unwrap()).unwrap();
        let mut merged = files.clone();
        merged.insert("image.png".into(), vec![4]);
        assert!(promote_proposal_builds(&app, &workspace, &root, &merged).is_empty());
        assert_eq!(promote_proposal_builds(&app, &workspace, &root, &files), BTreeMap::from([("main.tex".into(), key.clone())]));
        let pdf = latex::load_existing_pdf(&app.inner.latex, root.to_string_lossy().into(), "main.tex".into()).await.unwrap().unwrap();
        assert_eq!(pdf, b"%PDF-1.4 reviewed");
        let pointer: String = serde_json::from_slice(&fs::read(root.join(format!(".prism/accepted-{}.json", projects::revision(b"main.tex")))).unwrap()).unwrap();
        let accepted = root.join(pointer);
        let work = accepted.parent().unwrap();
        assert_eq!(fs::read(work.join("main.tex")).unwrap(), files["main.tex"]);
        assert!(!work.join("image.png").exists());
        let sync = fs::read_to_string(accepted.with_extension("synctex")).unwrap();
        let source = sync.lines().find_map(|line| line.strip_prefix("Input:1:")).unwrap();
        assert_eq!(fs::canonicalize(source).unwrap(), fs::canonicalize(work.join("main.tex")).unwrap());
        assert!(!sync.contains("/old/build"));
        fs::remove_file(dir.join("output.pdf")).unwrap();
        assert!(promote_proposal_builds(&app, &workspace, &root, &files).is_empty());
    }
}

#[cfg(test)]
mod concurrent_build_tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Condvar, Mutex,
    };
    use std::time::Duration;

    fn files(text: &str) -> BTreeMap<String, Vec<u8>> {
        BTreeMap::from([(
            "main.tex".into(),
            format!("\\documentclass{{article}}\n\\begin{{document}}{text}\\end{{document}}")
                .into_bytes(),
        )])
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 8)]
    async fn independent_artifacts_overlap_with_three_slots_and_cleanup_cannot_remove_active_work()
    {
        let (_tmp, app) = crate::test_backend();
        let workspace = uuid::Uuid::new_v4().to_string();
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let (entered, received) = std::sync::mpsc::channel();
        let mut tasks = vec![];
        let mut keys = vec![];
        for n in 0..4 {
            let key = capture(&app, &workspace, "main.tex", &files(&format!("Chat {n}"))).unwrap();
            keys.push(key.clone());
            let (app, workspace, gate, entered) = (
                app.clone(),
                workspace.clone(),
                gate.clone(),
                entered.clone(),
            );
            tasks.push(tokio::spawn(async move {
                let checks = AtomicUsize::new(0);
                let check = || {
                    if checks.fetch_add(1, Ordering::SeqCst) == 0 {
                        return Ok(());
                    }
                    // Runs after admission, before spawning TeX. Deterministic, no external executable needed.
                    entered.send(n).unwrap();
                    let (lock, wake) = &*gate;
                    let mut released = lock.lock().unwrap();
                    while !*released {
                        released = wake.wait(released).unwrap();
                    }
                    Err("Test compiler stopped".to_owned())
                };
                build_checked(&app, &workspace, &key, &check).await
            }));
        }
        // Always release the gates before asserting, including on a failed admission check.
        let (received, count, fourth) = tokio::task::spawn_blocking(move || {
            let count = (0..3)
                .filter(|_| received.recv_timeout(Duration::from_secs(5)).is_ok())
                .count();
            let fourth = received.recv_timeout(Duration::from_millis(150)).ok();
            (received, count, fourth)
        })
        .await
        .unwrap();
        let cached_files = files("Cached result");
        let cached_key = capture(&app, &workspace, "main.tex", &cached_files).unwrap();
        let dir = artifact(&app, &workspace, &cached_key).unwrap();
        fs::write(dir.join("output.pdf"), b"%PDF-cached").unwrap();
        fs::write(dir.join("locations.json"), b"[]").unwrap();
        let cached = load_proposal_pdf(&app, &workspace, "main.tex", &cached_files).unwrap();
        cleanup(&app, &workspace).await.unwrap();
        let work_survived = keys.iter().all(|key| {
            fs::read_dir(artifact(&app, &workspace, key).unwrap())
                .unwrap()
                .flatten()
                .any(|entry| entry.file_name().to_string_lossy().starts_with("build-"))
        });
        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
        for task in tasks {
            assert_eq!(task.await.unwrap().unwrap_err(), "Test compiler stopped");
        }
        assert_eq!(
            count, 3,
            "Independent artifacts must enter compilation concurrently"
        );
        assert!(
            fourth.is_none(),
            "A fourth compilation must wait for capacity"
        );
        assert!(received.recv_timeout(Duration::from_secs(1)).is_ok());
        assert!(work_survived, "Cleanup deleted active attempt directories");
        assert_eq!(cached.unwrap().metadata["artifactId"], cached_key);
        assert_eq!(
            load_proposal_pdf(&app, &workspace, "main.tex", &cached_files).unwrap().unwrap().metadata["artifactId"],
            cached_key
        );
    }

    #[tokio::test]
    async fn full_build_duplicates_share_output_and_persist_for_navigation() {
        if which::which("pdflatex").is_err() {
            return;
        }
        let (tmp, app) = crate::test_backend();
        let workspace = uuid::Uuid::new_v4().to_string();
        let input = files("Full-build proposal");
        assert!(load_proposal_pdf(&app, &workspace, "main.tex", &input)
            .unwrap()
            .is_none());
        let check = || Ok(());
        let (a, b) = tokio::join!(
            proposal_pdf_policy(&app, &workspace, "main.tex", &input, false, &check),
            proposal_pdf_policy(&app, &workspace, "main.tex", &input, false, &check),
        );
        let a = a.unwrap();
        assert_eq!(a.metadata["artifactId"], b.unwrap().metadata["artifactId"]);
        let cached = load_proposal_pdf(&app, &workspace, "main.tex", &input).unwrap();
        assert_eq!(cached.unwrap(), a);
        let rebuilt = proposal_pdf_policy(&app, &workspace, "main.tex", &input, false, &check)
            .await
            .unwrap();
        assert_ne!(
            rebuilt.metadata["artifactId"], a.metadata["artifactId"],
            "An explicit later full rebuild must run again"
        );
        let main = tmp.path().join("accepted-project");
        fs::create_dir(&main).unwrap();
        let promoted = promote_proposal_builds(&app, &workspace, &main, &input);
        assert_eq!(promoted["main.tex"], rebuilt.metadata["artifactId"].as_str().unwrap());
        let accepted = latex::load_existing_pdf(&app.inner.latex, main.to_string_lossy().into(), "main.tex".into())
            .await.unwrap().unwrap();
        assert_eq!(accepted, rebuilt.bytes);
        let pin = pin_workspace(&app, &workspace).unwrap();
        cleanup(&app, &workspace).await.unwrap();
        assert_eq!(
            load_proposal_pdf(&app, &workspace, "main.tex", &input).unwrap().unwrap(),
            rebuilt
        );
        drop(pin);
    }

    #[tokio::test]
    async fn obsolete_queued_build_does_not_publish_a_result() {
        let (_tmp, app) = crate::test_backend();
        let workspace = uuid::Uuid::new_v4().to_string();
        let input = files("Obsolete");
        let checks = AtomicUsize::new(0);
        let check = || {
            if checks.fetch_add(1, Ordering::SeqCst) < 2 {
                Ok(())
            } else {
                Err("Stale proposal build".into())
            }
        };
        let result = proposal_pdf_policy(&app, &workspace, "main.tex", &input, true, &check).await;
        assert_eq!(result.unwrap_err(), "Stale proposal build");
        assert!(load_proposal_pdf(&app, &workspace, "main.tex", &input)
            .unwrap()
            .is_none());
    }
}
