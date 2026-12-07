//! Lifetime management for accepted PDF/SyncTeX bundles inside a project.
use crate::projects;
use std::{
    collections::{BTreeSet, HashMap},
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    sync::{mpsc, Mutex, OnceLock},
};
use uuid::Uuid;

const MARKER: &str = ".prism-accepted-bundle";
const SIGNATURE: &[u8] = b"codex-prism accepted PDF v1\n";

pub(crate) fn mark(dir: &Path) -> io::Result<()> {
    fs::write(safe(dir, MARKER)?, SIGNATURE)
}

fn marked(dir: &Path) -> bool {
    let path = dir.join(MARKER);
    path.symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() == SIGNATURE.len() as u64)
        && fs::read(path).is_ok_and(|bytes| bytes == SIGNATURE)
}

fn safe(root: &Path, path: &str) -> io::Result<PathBuf> {
    projects::resolve(root, path).map_err(io::Error::other)
}

fn gate_file(root: &Path) -> io::Result<File> {
    let path = safe(root, ".prism/accepted.lock")?;
    fs::create_dir_all(path.parent().unwrap())?;
    File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
}

pub(crate) fn gate(root: &Path) -> io::Result<File> {
    let file = gate_file(root)?;
    file.lock()?;
    Ok(file)
}

struct ViewLease {
    _lock: File,
    root: PathBuf,
    main: String,
    pdf: PathBuf,
}

pub(crate) fn viewed_pdfs(root: &Path, main: &str) -> Vec<PathBuf> {
    VIEWS
        .get()
        .map(|views| {
            views
                .lock()
                .unwrap()
                .values()
                .filter(|view| view.root == root && view.main == main)
                .map(|view| view.pdf.clone())
                .collect()
        })
        .unwrap_or_default()
}

static VIEWS: OnceLock<Mutex<HashMap<String, ViewLease>>> = OnceLock::new();

pub(crate) fn pin_view(root: &Path, main: &str) -> io::Result<Option<String>> {
    if !root.join(".prism/accepted").is_dir() {
        return Ok(None);
    }
    let _guard = gate(root)?;
    let pointer = safe(root, &crate::latex::accepted_pointer(root, main))?;
    if !pointer.try_exists()? {
        return Ok(None);
    }
    let (dir, pdf) = read_pointer(root, &pointer)?;
    let lease = lease(&dir)?;
    lease.lock_shared()?;
    let id = Uuid::new_v4().to_string();
    VIEWS.get_or_init(Default::default).lock().unwrap().insert(
        id.clone(),
        ViewLease {
            _lock: lease,
            root: root.to_owned(),
            main: main.to_owned(),
            pdf,
        },
    );
    Ok(Some(id))
}
pub(crate) fn release(id: &str) {
    if let Some(views) = VIEWS.get() {
        if let Some(view) = views.lock().unwrap().remove(id) {
            drop(view._lock);
            schedule(&view.root);
        }
    }
}
fn lease(dir: &Path) -> io::Result<File> {
    File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(safe(dir, ".prism-view-lock")?)
}
fn read_pointer(root: &Path, path: &Path) -> io::Result<(PathBuf, PathBuf)> {
    if !path.symlink_metadata()?.is_file() {
        return Err(io::Error::other("invalid pointer"));
    }
    let value: String = serde_json::from_slice(&fs::read(path)?)?;
    let pdf = safe(root, &value)?;
    let dir = pdf
        .parent()
        .ok_or_else(|| io::Error::other("invalid pointer"))?;
    if dir.parent() != Some(root.join(".prism/accepted").as_path())
        || !pdf.is_file()
        || pdf.extension().is_none_or(|x| x != "pdf")
    {
        return Err(io::Error::other("unknown accepted PDF"));
    }
    Ok((dir.to_owned(), pdf))
}

pub(crate) fn on_open(root: &Path) {
    // Registration is also used to look up IDs for ordinary editor operations.
    static OPENED: OnceLock<Mutex<BTreeSet<PathBuf>>> = OnceLock::new();
    if OPENED
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .insert(root.to_owned())
    {
        schedule(root);
    }
}

pub(crate) fn read_guard(root: &Path) -> Result<Option<File>, String> {
    if !root.join(".prism/accepted").is_dir() {
        return Ok(None);
    }
    let file = gate_file(root).or_else(|_| File::open(safe(root, ".prism/accepted.lock")?));
    match file {
        Ok(file) => {
            file.lock_shared().map_err(|e| e.to_string())?;
            Ok(Some(file))
        }
        // A read-only legacy project cannot create the collector lock either.
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

pub(crate) fn schedule(root: &Path) {
    static JOBS: OnceLock<mpsc::Sender<PathBuf>> = OnceLock::new();
    let tx = JOBS.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<PathBuf>();
        std::thread::spawn(move || {
            while let Ok(root) = rx.recv() {
                for root in std::iter::once(root)
                    .chain(rx.try_iter())
                    .collect::<BTreeSet<_>>()
                {
                    if let Err(e) = sweep(&root) {
                        eprintln!("Accepted PDF cleanup deferred: {e}");
                    }
                }
            }
        });
        tx
    });
    let _ = tx.send(root.to_owned());
}

fn sweep(root: &Path) -> io::Result<()> {
    let base = safe(root, ".prism/accepted")?;
    if !base.is_dir() {
        return Ok(());
    }
    let guard = gate(root)?;
    let mut scopes = vec![safe(root, ".prism")?];
    let branches = safe(root, ".prism/branch-builds")?;
    if branches.try_exists()? {
        for entry in fs::read_dir(branches)? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                return Err(io::Error::other("unknown branch cache"));
            }
            scopes.push(entry.path());
        }
    }
    let mut keep = BTreeSet::new();
    for scope in scopes {
        for entry in fs::read_dir(scope)? {
            let e = entry?;
            let n = e.file_name();
            let n = n.to_string_lossy();
            if n.starts_with("accepted-") && n.ends_with(".json") {
                keep.insert(read_pointer(root, &e.path())?.0);
            }
        }
    }
    let trash = safe(root, ".prism/accepted/.retired")?;
    let mut retired = Vec::new();
    if trash.try_exists()? {
        for entry in fs::read_dir(&trash)? {
            let e = entry?;
            if e.file_type()?.is_dir() && Uuid::parse_str(&e.file_name().to_string_lossy()).is_ok()
            {
                if marked(&e.path()) {
                    retired.push(e.path());
                }
            }
        }
    }
    for entry in fs::read_dir(base)? {
        let entry = entry?;
        let dir = entry.path();
        if !entry.file_type()?.is_dir()
            || Uuid::parse_str(&entry.file_name().to_string_lossy()).is_err()
            || keep.contains(&dir)
        {
            continue;
        }
        // Old bundles have no ownership marker. Recognize their colocated PDF
        // and SyncTeX pair with an input rebased to this exact directory.
        let mut owned = marked(&dir);
        for child in fs::read_dir(&dir)? {
            if owned {
                break;
            }
            let child = child?;
            let path = child.path();
            if child.file_type()?.is_file()
                && path.extension().is_some_and(|x| x == "synctex")
                && path
                    .with_extension("pdf")
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_file())
                && fs::read_to_string(path)?.lines().any(|line| {
                    line.strip_prefix("Input:")
                        .and_then(|v| v.split_once(':'))
                        .is_some_and(|(_, p)| Path::new(p).starts_with(&dir))
                })
            {
                owned = true;
                break;
            }
        }
        if !owned {
            continue;
        }
        let lock = lease(&dir)?;
        if lock.try_lock().is_err() {
            continue;
        }
        // All new acquisitions are serialized by the project gate.
        drop(lock);
        fs::create_dir_all(&trash)?;
        let dest = trash.join(Uuid::new_v4().to_string());
        if !marked(&dir) {
            mark(&dir)?;
        }
        fs::rename(dir, &dest)?;
        retired.push(dest);
    }
    drop(guard);
    for path in retired {
        if let Err(e) = fs::remove_dir_all(path) {
            if e.kind() != io::ErrorKind::NotFound {
                return Err(e);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn bundle(root: &Path) -> PathBuf {
        let dir = root
            .join(".prism/accepted")
            .join(Uuid::new_v4().to_string());
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("paper.pdf"), b"%PDF-").unwrap();
        fs::write(
            dir.join("paper.synctex"),
            format!("Input:1:{}\n", dir.join("source.tex").display()),
        )
        .unwrap();
        dir
    }
    fn point(root: &Path, pointer: &Path, dir: &Path) {
        fs::create_dir_all(pointer.parent().unwrap()).unwrap();
        projects::save_json(
            pointer,
            &dir.join("paper.pdf")
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/"),
        )
        .unwrap();
    }
    #[test]
    fn sweeps_only_superseded_bundles_across_all_roots_and_branches() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let old = bundle(&root);
        let paper = bundle(&root);
        let supplement = bundle(&root);
        let unknown = root
            .join(".prism/accepted")
            .join(Uuid::new_v4().to_string());
        fs::create_dir(&unknown).unwrap();
        let pointer = root.join(".prism/accepted-test.json");
        point(&root, &pointer, &paper);
        let other = root.join(".prism/branch-builds/other/accepted-supplement.json");
        point(&root, &other, &supplement);
        let held = lease(&old).unwrap();
        held.lock_shared().unwrap();
        sweep(&root).unwrap();
        assert!(old.exists());
        drop(held);
        fs::write(&other, "incomplete").unwrap();
        assert!(sweep(&root).is_err());
        assert!(old.exists());
        point(&root, &other, &supplement);
        sweep(&root).unwrap();
        assert!(!old.exists());
        assert!(paper.exists() && supplement.exists() && unknown.exists());
        sweep(&root).unwrap();
    }
    #[test]
    fn superseded_pdf_can_still_be_located_until_view_closes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let old = bundle(&root);
        let new = bundle(&root);
        let pointer = root.join(crate::latex::accepted_pointer(&root, "paper.tex"));
        point(&root, &pointer, &old);
        let id = pin_view(&root, "paper.tex").unwrap().unwrap();
        point(&root, &pointer, &new);
        sweep(&root).unwrap();
        assert_eq!(viewed_pdfs(&root, "paper.tex"), vec![old.join("paper.pdf")]);
        assert!(old.is_dir());
        release(&id);
        sweep(&root).unwrap();
        assert!(!old.exists() && new.is_dir());
    }

    #[test]
    fn another_process_can_detect_a_displayed_bundle() {
        const CHILD: &str = "PRISM_ACCEPTED_TEST_LEASE";
        if let Some(path) = std::env::var_os(CHILD) {
            let file = File::options().read(true).write(true).open(path).unwrap();
            assert!(matches!(
                file.try_lock(),
                Err(std::fs::TryLockError::WouldBlock)
            ));
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let lease = lease(temp.path()).unwrap();
        lease.lock_shared().unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "accepted_cache::tests::another_process_can_detect_a_displayed_bundle",
            ])
            .env(CHILD, temp.path().join(".prism-view-lock"))
            .status()
            .unwrap();
        assert!(child.success());
    }
    #[cfg(unix)]
    #[test]
    fn leaves_links_and_unrecognized_trash_entries_alone() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let outside = root.join("originals");
        fs::create_dir(&outside).unwrap();
        let base = root.join(".prism/accepted");
        fs::create_dir_all(&base).unwrap();
        let link = base.join(Uuid::new_v4().to_string());
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        let foreign = base.join(".retired").join(Uuid::new_v4().to_string());
        fs::create_dir_all(&foreign).unwrap();
        let interrupted = base.join(".retired").join(Uuid::new_v4().to_string());
        fs::create_dir_all(&interrupted).unwrap();
        mark(&interrupted).unwrap();
        sweep(&root).unwrap();
        assert!(link.is_symlink() && outside.is_dir() && foreign.is_dir());
        assert!(!interrupted.exists());
    }
}
