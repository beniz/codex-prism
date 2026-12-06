//! Project identity and filesystem boundary, independent of the desktop transport.
use crate::file_policy::Policy;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
    sync::Mutex,
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub root: PathBuf,
    pub name: String,
    #[serde(default)]
    pub legacy_branch: Option<String>,
    #[serde(default)]
    pub checkout_branch: Option<String>,
}
#[derive(Default)]
pub(crate) struct Projects(pub Mutex<()>);
pub(crate) fn data_dir(app: &crate::Backend) -> Result<PathBuf, String> {
    let dir = app.inner.config.data_dir.clone();
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}
pub(crate) fn atomic_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let temp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temp)
        .map_err(|e| e.to_string())?;
    file.write_all(bytes).map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())?;
    fs::rename(&temp, path).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    fs::File::open(path.parent().ok_or("Missing parent")?)
        .and_then(|d| d.sync_all())
        .map_err(|e| e.to_string())?;
    Ok(())
}
pub(crate) fn save_json(path: &Path, value: &impl Serialize) -> Result<(), String> {
    atomic_bytes(
        path,
        &serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?,
    )
}

pub(crate) fn registry(app: &crate::Backend) -> Result<Vec<Project>, String> {
    let p = data_dir(app)?.join("projects.json");
    if !p.exists() {
        return Ok(vec![]);
    }
    serde_json::from_slice(&fs::read(p).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}
pub(crate) fn get(app: &crate::Backend, id: &str) -> Result<Project, String> {
    registry(app)?
        .into_iter()
        .find(|p| p.id == id)
        .ok_or("Unknown project".into())
}
pub(crate) fn checkout_branch(root: &Path) -> Result<Option<String>, String> {
    let repo = match git2::Repository::discover(root) {
        Ok(repo) => repo,
        Err(e) if e.code() == git2::ErrorCode::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let head = repo.find_reference("HEAD").map_err(|e| e.to_string())?;
    Ok(Some(head.symbolic_target().unwrap_or("HEAD").to_owned()))
}

pub(crate) fn project_register(app: crate::Backend, root: String) -> Result<Project, String> {
    let state = &app.inner.projects;
    let _guard = state.0.lock().map_err(|e| e.to_string())?;
    let root = fs::canonicalize(root).map_err(|e| e.to_string())?;
    if !root.is_dir() {
        return Err("Project must be a directory".into());
    }
    let mut projects = registry(&app)?;
    let checkout_branch = checkout_branch(&root)?;
    if let Some(index) = projects.iter().position(|p| p.root == root) {
        crate::collaboration::recover_checkout(&app, &projects[index].id, &root)?;
        if projects[index].legacy_branch.is_none() && checkout_branch.is_some() {
            let recorded = crate::collaboration::legacy_branch(&root)?;
            if recorded.is_some() && recorded != checkout_branch {
                return Err(format!(
                    "Return to {} to migrate existing chats and proposals",
                    recorded.as_deref().unwrap_or_default()
                ));
            }
            projects[index].legacy_branch = checkout_branch.clone();
            save_json(&data_dir(&app)?.join("projects.json"), &projects)?;
        }
        let mut project = projects[index].clone();
        if project.legacy_branch.is_some() && checkout_branch != project.legacy_branch {
            let marker = resolve(&root, ".prism/branch-builds")?;
            fs::create_dir_all(marker).map_err(|e| e.to_string())?;
        }
        project.checkout_branch = checkout_branch;
        crate::accepted_cache::on_open(&project.root);
        return Ok(project);
    }
    let project = Project {
        legacy_branch: crate::collaboration::legacy_branch(&root)?
            .or_else(|| checkout_branch.clone()),
        checkout_branch,
        id: uuid::Uuid::new_v4().to_string(),
        name: root
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into(),
        root,
    };
    projects.push(project.clone());
    save_json(&data_dir(&app)?.join("projects.json"), &projects)?;
    crate::accepted_cache::on_open(&project.root);
    Ok(project)
}
pub(crate) fn project_relocate(
    app: crate::Backend,
    project_id: String,
    root: String,
) -> Result<Project, String> {
    let state = &app.inner.projects;
    let _guard = state.0.lock().map_err(|e| e.to_string())?;
    crate::codex::assert_unlocked(&app, &project_id)?;
    let root = fs::canonicalize(root).map_err(|e| e.to_string())?;
    if !root.is_dir() {
        return Err("Project must be a directory".into());
    }
    let mut all = registry(&app)?;
    if all.iter().any(|p| p.id != project_id && p.root == root) {
        return Err("Directory already registered".into());
    }
    let p = all
        .iter_mut()
        .find(|p| p.id == project_id)
        .ok_or("Unknown project")?;
    p.root = root;
    p.name = p
        .root
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into();
    let result = p.clone();
    save_json(&data_dir(&app)?.join("projects.json"), &all)?;
    Ok(result)
}
pub(crate) fn resolve(root: &Path, relative: &str) -> Result<PathBuf, String> {
    if relative.contains('\\')
        || relative.contains(':')
        || Path::new(relative)
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err("Expected a project-relative path".into());
    }
    // macOS exposes temporary directories through /var -> /private/var. Compare
    // canonical paths on both sides while still rejecting symlinks within a project.
    let root = fs::canonicalize(root).map_err(|e| e.to_string())?;
    let path = root.join(relative);
    let mut component_path = root.to_path_buf();
    for component in Path::new(relative).components() {
        component_path.push(component);
        if fs::symlink_metadata(&component_path)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        {
            return Err("Symlink operations are not supported".into());
        }
    }
    let mut ancestor = path.clone();
    while !ancestor.exists() {
        if !ancestor.pop() {
            return Err("Invalid path".into());
        }
    }
    let actual = fs::canonicalize(&ancestor).map_err(|e| e.to_string())?;
    if !actual.starts_with(&root) {
        return Err("Path escapes project directory".into());
    }
    // A dangling symlink must not become a write-through escape.
    if fs::symlink_metadata(&path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err("Symlink operations are not supported".into());
    }
    Ok(path)
}
pub(crate) fn revision(bytes: &[u8]) -> String {
    format!("{:x}", Sha1::digest(bytes))
}
pub(crate) fn project_read(
    app: crate::Backend,
    project_id: String,
    path: String,
) -> Result<serde_json::Value, String> {
    let p = get(&app, &project_id)?;
    let bytes = fs::read(resolve(&p.root, &path)?).map_err(|e| e.to_string())?;
    Ok(serde_json::json!({"revision":revision(&bytes),"bytes":bytes}))
}
fn ensure_write_branch(root: &Path, expected: Option<&str>) -> Result<(), String> {
    let active = checkout_branch(root)?;
    if expected.is_some() && active.as_deref() != expected {
        return Err("Return to the original branch before saving this edit".into());
    }
    if active.as_deref() == Some("HEAD") {
        return Err("Check out a branch before editing".into());
    }
    Ok(())
}
pub(crate) fn project_write(
    app: crate::Backend,
    project_id: String,
    path: String,
    bytes: Vec<u8>,
    expected_revision: Option<String>,
    expected_branch: Option<String>,
) -> Result<String, String> {
    let state = &app.inner.projects;
    let _guard = state.0.lock().map_err(|e| e.to_string())?;
    crate::codex::assert_unlocked(&app, &project_id)?;
    let p = get(&app, &project_id)?;
    ensure_write_branch(&p.root, expected_branch.as_deref())?;
    let target = resolve(&p.root, &path)?;
    write_checked(&target, &bytes, expected_revision.as_deref())
}
fn write_checked(
    target: &Path,
    bytes: &[u8],
    expected_revision: Option<&str>,
) -> Result<String, String> {
    let actual = match fs::read(target) {
        Ok(bytes) => Some(revision(&bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.to_string()),
    };
    if actual.as_deref() != expected_revision {
        return Err("File changed on disk. Reload before saving.".into());
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(target, bytes).map_err(|e| e.to_string())?;
    Ok(revision(bytes))
}
// Review captures source and assets, never build/environment/internal directories.
pub(crate) fn snapshot(root: &Path) -> Result<BTreeMap<String, Vec<u8>>, String> {
    snapshot_with_policy(root, false)
}
pub(crate) fn isolated_snapshot(root: &Path) -> Result<BTreeMap<String, Vec<u8>>, String> {
    snapshot_with_policy(root, true)
}
fn snapshot_with_policy(root: &Path, strict: bool) -> Result<BTreeMap<String, Vec<u8>>, String> {
    fn walk(
        root: &Path,
        dir: &Path,
        strict: bool,
        out: &mut BTreeMap<String, Vec<u8>>,
    ) -> Result<(), String> {
        for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            let ft = entry.file_type().map_err(|e| e.to_string())?;
            let policy = if strict {
                Policy::IsolatedSnapshot
            } else {
                Policy::LegacySnapshot
            };
            if policy.excludes_reserved_entry(&name) {
                continue;
            }
            if ft.is_symlink() {
                if strict {
                    return Err(format!("Cannot isolate symbolic link: {}", path.display()));
                }
                continue;
            }
            if ft.is_dir() {
                if policy.excludes_directory(&name) {
                    continue;
                }
                walk(root, &path, strict, out)?;
            } else if ft.is_file() {
                if strict {
                    let rel = path
                        .strip_prefix(root)
                        .map_err(|e| e.to_string())?
                        .to_str()
                        .ok_or("Non-UTF-8 workspace path")?
                        .replace('\\', "/");
                    resolve(root, &rel)?;
                    if path.extension().and_then(|e| e.to_str()) == Some("pdf")
                        && path.with_extension("tex").exists()
                    {
                        continue;
                    }
                }
                if policy.excludes_file(&name) {
                    continue;
                }
                let rel = path
                    .strip_prefix(root)
                    .map_err(|e| e.to_string())?
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(rel, fs::read(path).map_err(|e| e.to_string())?);
            } else if strict {
                return Err(format!("Unsupported workspace input: {}", path.display()));
            }
        }
        Ok(())
    }
    let mut out = BTreeMap::new();
    walk(root, root, strict, &mut out)?;
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn revisions_refuse_stale_saves_and_accidental_overwrites() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("main.tex");
        let original = write_checked(&file, b"original", None).unwrap();
        assert!(write_checked(&file, b"overwrite", None).is_err());
        fs::write(&file, b"external").unwrap();
        assert!(write_checked(&file, b"stale", Some(&original)).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"external");
        write_checked(&file, b"accepted", Some(&revision(b"external"))).unwrap();
    }
    #[cfg(unix)]
    #[test]
    fn dangling_parent_symlinks_are_rejected() {
        let d = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(d.path().join("missing"), d.path().join("link")).unwrap();
        assert!(resolve(d.path(), "link/new.tex").is_err());
    }
    #[test]
    fn paths_are_scoped() {
        let d = tempfile::tempdir().unwrap();
        assert!(resolve(d.path(), "../secret").is_err());
        assert!(resolve(d.path(), "/etc/passwd").is_err());
        assert!(resolve(d.path(), "a/b.tex").is_ok());
    }
    #[cfg(unix)]
    #[test]
    fn project_roots_under_an_aliased_parent_are_scoped_canonically() {
        let d = tempfile::tempdir().unwrap();
        let real = d.path().join("real");
        fs::create_dir_all(real.join("project")).unwrap();
        let alias = d.path().join("alias");
        std::os::unix::fs::symlink(&real, &alias).unwrap();
        let root = alias.join("project");
        assert_eq!(
            resolve(&root, "new.tex").unwrap(),
            fs::canonicalize(real.join("project"))
                .unwrap()
                .join("new.tex")
        );
        assert!(resolve(&root, "../outside.tex").is_err());
        std::os::unix::fs::symlink(d.path(), root.join("escape")).unwrap();
        assert!(resolve(&root, "escape/outside.tex").is_err());
    }
    #[cfg(unix)]
    #[test]
    fn symlink_escape() {
        let d = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink("/tmp", d.path().join("escape")).unwrap();
        assert!(resolve(d.path(), "escape/new").is_err());
    }
    #[test]
    fn snapshot_policies_keep_inputs_and_hidden_instructions_but_not_build_artifacts() {
        let d = tempfile::tempdir().unwrap();
        for name in [
            "main.tex",
            "refs.bib",
            "custom.bst",
            "figure.pdf",
            "data.csv",
            "native.so",
            "AGENTS.md",
            ".env.local",
        ] {
            fs::write(d.path().join(name), "input").unwrap();
        }
        for name in [
            "slides.nav",
            "slides.snm",
            "slides.vrb",
            "main.AUX",
            "main.SYNCTEX.GZ",
            "main.run.xml",
            "main.pdf",
        ] {
            fs::write(d.path().join(name), "output").unwrap();
        }
        for name in [
            ".agents/skills",
            ".prism/build",
            ".venv",
            "env",
            "node_modules",
            "target",
        ] {
            fs::create_dir_all(d.path().join(name)).unwrap();
            fs::write(d.path().join(name).join("instructions.md"), "nested").unwrap();
        }
        let isolated = isolated_snapshot(d.path()).unwrap();
        let legacy = snapshot(d.path()).unwrap();
        for name in [
            "main.tex",
            "refs.bib",
            "custom.bst",
            "figure.pdf",
            "data.csv",
            "native.so",
            "AGENTS.md",
        ] {
            assert!(isolated.contains_key(name), "{name}");
            assert!(legacy.contains_key(name), "{name}");
        }
        assert!(isolated.contains_key(".agents/skills/instructions.md"));
        assert!(!legacy.contains_key(".agents/skills/instructions.md"));
        assert!(!isolated.contains_key(".env.local"));
        assert!(legacy.contains_key(".env.local"));
        assert!(!isolated.contains_key("main.pdf"));
        assert!(legacy.contains_key("main.pdf")); // History applies its own PDF/figure policy.
        for map in [&isolated, &legacy] {
            for name in [
                "slides.nav",
                "slides.snm",
                "slides.vrb",
                "main.AUX",
                "main.SYNCTEX.GZ",
                "main.run.xml",
                ".prism/build/instructions.md",
                ".venv/instructions.md",
                "env/instructions.md",
                "node_modules/instructions.md",
                "target/instructions.md",
            ] {
                assert!(!map.contains_key(name), "{name}");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn isolation_still_rejects_source_symlinks_while_legacy_review_skips_them() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("main.tex"), "source").unwrap();
        std::os::unix::fs::symlink("main.tex", d.path().join("alias.tex")).unwrap();
        assert!(isolated_snapshot(d.path())
            .unwrap_err()
            .contains("symbolic link"));
        assert!(!snapshot(d.path()).unwrap().contains_key("alias.tex"));
    }

    #[test]
    fn snapshots_include_assets_not_environment() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("a.tex"), "x").unwrap();
        fs::create_dir(d.path().join(".venv")).unwrap();
        fs::write(d.path().join(".venv/x"), "x").unwrap();
        assert_eq!(snapshot(d.path()).unwrap().len(), 1);
    }
}

pub(crate) fn project_mutate(
    app: crate::Backend,
    project_id: String,
    path: String,
    action: String,
    destination: Option<String>,
    expected_branch: Option<String>,
) -> Result<(), String> {
    let state = &app.inner.projects;
    let _guard = state.0.lock().map_err(|e| e.to_string())?;
    crate::codex::assert_unlocked(&app, &project_id)?;
    let p = get(&app, &project_id)?;
    ensure_write_branch(&p.root, expected_branch.as_deref())?;
    let target = resolve(&p.root, &path)?;
    if path.is_empty() {
        return Err("Cannot mutate project root through file operations".into());
    }
    match action.as_str() {
        "mkdir" => fs::create_dir_all(target).map_err(|e| e.to_string()),
        "delete" => {
            if target.is_dir() {
                fs::remove_dir_all(target).map_err(|e| e.to_string())
            } else {
                fs::remove_file(target).map_err(|e| e.to_string())
            }
        }
        "rename" => {
            let dest = resolve(&p.root, &destination.ok_or("Missing destination")?)?;
            if dest.exists() {
                return Err("Destination exists".into());
            }
            fs::rename(target, dest).map_err(|e| e.to_string())
        }
        _ => Err("Unknown file operation".into()),
    }
}
pub(crate) fn project_list(
    app: crate::Backend,
    project_id: String,
) -> Result<serde_json::Value, String> {
    let p = get(&app, &project_id)?;
    fn walk(
        root: &Path,
        dir: &Path,
        files: &mut Vec<serde_json::Value>,
        folders: &mut Vec<String>,
    ) -> Result<(), String> {
        for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
            let e = entry.map_err(|e| e.to_string())?;
            let ft = e.file_type().map_err(|e| e.to_string())?;
            if ft.is_symlink() {
                continue;
            }
            let name = e.file_name().to_string_lossy().to_string();
            let path = e.path();
            let rel = path
                .strip_prefix(root)
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .replace('\\', "/");
            if ft.is_dir() {
                if Policy::Navigator.excludes_directory(&name) {
                    continue;
                }
                folders.push(rel);
                walk(root, &path, files, folders)?
            } else if ft.is_file() {
                let metadata = e.metadata().map_err(|e| e.to_string())?;
                let modified = metadata.modified().map_err(|e| e.to_string())?;
                let token = format!("{}:{modified:?}", metadata.len());
                #[cfg(unix)]
                let token = {
                    use std::os::unix::fs::MetadataExt;
                    format!(
                        "{token}:{}:{}:{}",
                        metadata.ino(),
                        metadata.ctime(),
                        metadata.ctime_nsec()
                    )
                };
                files.push(
                    serde_json::json!({"path":rel,"size":metadata.len(),"changeToken":token}),
                );
            }
        }
        Ok(())
    }
    let mut files = vec![];
    let mut folders = vec![];
    walk(&p.root, &p.root, &mut files, &mut folders)?;
    Ok(serde_json::json!({"files":files,"folders":folders}))
}
pub(crate) fn project_rename(
    app: crate::Backend,
    project_id: String,
    name: String,
) -> Result<Project, String> {
    let state = &app.inner.projects;
    let _guard = state.0.lock().map_err(|e| e.to_string())?;
    crate::codex::assert_unlocked(&app, &project_id)?;
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', ':']) {
        return Err("Invalid directory name".into());
    }
    let mut all = registry(&app)?;
    let p = all
        .iter_mut()
        .find(|p| p.id == project_id)
        .ok_or("Unknown project")?;
    let old = p.root.clone();
    let target = old
        .parent()
        .ok_or("Cannot rename filesystem root")?
        .join(&name);
    if target.exists() {
        return Err("Destination exists".into());
    }
    fs::rename(&old, &target).map_err(|e| e.to_string())?;
    p.root = target.clone();
    p.name = name;
    let result = p.clone();
    if let Err(e) = save_json(&data_dir(&app)?.join("projects.json"), &all) {
        let _ = fs::rename(target, old);
        return Err(e);
    }
    Ok(result)
}

// Application metadata, deliberately outside document snapshots and history.
pub(crate) fn instructions(app: &crate::Backend, id: &str, update: Option<&str>) -> Result<String, String> {
    let mut settings = crate::data_sources::settings(app, id, None)?;
    if let Some(text) = update {
        settings.instructions = text.into();
        settings = crate::data_sources::settings(app, id, Some(settings))?;
    }
    Ok(settings.instructions)
}

#[cfg(test)]
mod instruction_tests {
    use super::*;
    #[test]
    fn instructions_are_persistent_isolated_and_clearable() {
        let temp = tempfile::tempdir().unwrap();
        let config = crate::BackendConfig {
            data_dir: temp.path().join("data"),
            home_dir: temp.path().join("home"),
            temp_dir: temp.path().join("tmp"),
        };
        let app = crate::Backend::new(config.clone(), std::sync::Arc::new(crate::NoopEventSink)).unwrap();
        let one = temp.path().join("one");
        let two = temp.path().join("two");
        fs::create_dir(&one).unwrap(); fs::create_dir(&two).unwrap();
        let a = project_register(app.clone(), one.to_string_lossy().into()).unwrap();
        let b = project_register(app.clone(), two.to_string_lossy().into()).unwrap();
        assert_eq!(instructions(&app, &a.id, None).unwrap(), "");
        instructions(&app, &a.id, Some("Use the draft paper")).unwrap();
        assert_eq!(instructions(&app, &b.id, None).unwrap(), "");
        let reopened = crate::Backend::new(config, std::sync::Arc::new(crate::NoopEventSink)).unwrap();
        assert_eq!(instructions(&reopened, &a.id, None).unwrap(), "Use the draft paper");
        instructions(&reopened, &a.id, Some("")).unwrap();
        assert_eq!(instructions(&reopened, &a.id, None).unwrap(), "");
        assert!(!one.join("AGENTS.md").exists());
        assert!(instructions(&app, "unknown", Some("no")).is_err());
    }
}
