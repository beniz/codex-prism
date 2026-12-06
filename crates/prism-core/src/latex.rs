#[path = "latex_bibliography.rs"]
mod bibliography;
#[path = "latex_incremental.rs"]
mod incremental;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::{Mutex, Semaphore};

const MAX_CONCURRENT: usize = 3;

/// Windows CREATE_NO_WINDOW flag to prevent console windows from flashing
/// when spawning TeX Live child processes from the GUI app.
#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

struct BuildInfo {
    work_dir: PathBuf,
    main_file_name: String,
}

#[derive(Clone)]
pub(crate) struct LatexCompilerState {
    last_builds: Arc<Mutex<HashMap<String, BuildInfo>>>,
    /// Per-project locks to prevent concurrent compilations on the same build directory.
    project_locks: Arc<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
    semaphore: Arc<Semaphore>,
}

impl LatexCompilerState {
    async fn project_lock(&self, project: &str) -> Arc<Mutex<()>> {
        self.project_locks.lock().await.entry(project.to_owned()).or_default().clone()
    }
    pub(crate) async fn checkout_guard(&self, project:&Path)->Result<tokio::sync::OwnedMutexGuard<()>,String>{
        self.project_lock(&project.to_string_lossy()).await.try_lock_owned().map_err(|_|"Wait for the current document build before switching branches".into())
    }
}
impl Default for LatexCompilerState {
    fn default() -> Self {
        Self {
            last_builds: Arc::new(Mutex::new(HashMap::new())),
            project_locks: Arc::new(Mutex::new(HashMap::new())),
            semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT)),
        }
    }
}

#[derive(serde::Serialize)]
pub struct SynctexResult {
    pub file: String,
    pub line: u32,
    pub column: u32,
    #[serde(rename = "sourceRevision")]
    pub source_revision: String,
}

// --- Helpers ---

fn extract_error_lines(log: &str) -> String {
    if log.is_empty() {
        return String::new();
    }

    let lines: Vec<&str> = log.lines().collect();

    let mut blocks: Vec<String> = Vec::new();
    let mut i = 0;
    while i < lines.len() && blocks.len() < 5 {
        let line = lines[i];
        let is_error_start =
            line.starts_with('!') || line.contains("Error:") || line.contains("error:");

        if is_error_start {
            let end = (i + 14).min(lines.len());
            blocks.push(lines[i..end].join("\n"));
            i = end;
            continue;
        }

        i += 1;
    }

    if !blocks.is_empty() {
        let mut result = blocks.join("\n\n");
        result.push_str("\n\n---- Engine output ----\n");
        let tail_start = lines.len().saturating_sub(20);
        result.push_str(&lines[tail_start..].join("\n"));
        return result;
    }

    if lines.iter().any(|l| l.contains("No pages of output")) {
        return "No pages of output. Add visible content to the document body.".to_string();
    }

    // Fallback: return tail of log
    let mut start = log.len().saturating_sub(500);
    while !log.is_char_boundary(start) {
        start += 1;
    }
    log[start..].to_string()
}

/// Keep the compiler failure primary, even when the TeX log ends successfully.
fn compilation_failure(backend: &str, result: &Result<(), String>, log: &str) -> String {
    let reason = match result {
        Err(error) if !error.trim().is_empty() => error.trim(),
        Err(_) => "Compiler process failed without diagnostic output",
        Ok(()) => "No PDF generated",
    };
    let mut message = format!("Compilation failed ({backend})\n\n{reason}");
    let details = extract_error_lines(log);
    if !details.trim().is_empty() {
        message.push_str("\n\n---- LaTeX log context ----\n");
        message.push_str(&details);
    }
    message
}

fn subprocess_failure(output: &std::process::Output) -> String {
    let mut message = format!("Compiler subprocess failed ({})", output.status);
    for (label, bytes) in [("stderr", &output.stderr), ("stdout", &output.stdout)] {
        let text = String::from_utf8_lossy(bytes);
        if !text.trim().is_empty() {
            message.push_str(&format!("\n---- {label} ----\n{}", text.trim()));
        }
    }
    message
}

/// Check if the log contains real TeX errors (! lines or Error: messages).
fn has_real_errors(log: &str) -> bool {
    log.lines()
        .any(|l| l.starts_with('!') || l.contains("Error:"))
}

#[derive(Debug, PartialEq)]
pub(crate) enum TexEngine {
    Latex,
    XeLaTeX,
    LuaLaTeX,
}

/// Detect TeX engine from `% !TEX program = <engine>` magic comment in the first 20 lines.
pub(crate) fn detect_tex_engine(content: &str) -> Option<TexEngine> {
    for line in content.lines().take(20) {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix('%') {
            let rest = rest.trim();
            if let Some(rest) = rest.strip_prefix("!TEX") {
                let rest = rest.trim();
                if let Some(rest) = rest.strip_prefix("program") {
                    let rest = rest.trim();
                    if let Some(rest) = rest.strip_prefix('=') {
                        let engine = rest.trim().to_lowercase();
                        return match engine.as_str() {
                            "xelatex" => Some(TexEngine::XeLaTeX),
                            "lualatex" => Some(TexEngine::LuaLaTeX),
                            "pdflatex" | "latex" => Some(TexEngine::Latex),
                            _ => None,
                        };
                    }
                }
            }
        }
    }
    None
}

#[derive(Debug, PartialEq)]
enum BibTool {
    Biber,
    BibTeX,
    None,
}

/// The first engine pass resolves packages, includes, and backend options. Its
/// Biber control file or BibTeX auxiliary commands are more reliable than source scanning.
fn generated_bib_tool(work_dir: &Path, main_stem: &str) -> Result<BibTool, String> {
    let bcf = crate::projects::resolve(work_dir, &format!("{main_stem}.bcf"))?;
    if bcf.is_file() {
        return Ok(BibTool::Biber);
    }
    let mut pending = vec![format!("{main_stem}.aux")];
    let mut visited = HashSet::new();
    while let Some(relative) = pending.pop() {
        if !visited.insert(relative.clone()) {
            continue;
        }
        let path = crate::projects::resolve(work_dir, &relative)?;
        let aux = match std::fs::read_to_string(&path) {
            Ok(aux) => aux,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("Cannot read bibliography auxiliary file: {e}")),
        };
        for line in aux.lines() {
            let line = line.trim();
            if line.starts_with("\\bibdata{") {
                return Ok(BibTool::BibTeX);
            }
            if let Some(input) = line
                .strip_prefix("\\@input{")
                .and_then(|s| s.split('}').next())
            {
                if input.ends_with(".aux") {
                    pending.push(input.into());
                }
            }
        }
    }
    Ok(BibTool::None)
}

/// Resolve a TeXLive engine binary to its full path.
/// GUI apps on macOS lack the user's shell PATH, so we check standard
/// TeXLive installation locations and fall back to a login-shell query.
#[cfg(target_os = "windows")]
fn find_texlive_binary(name: &str) -> Result<PathBuf, String> {
    crate::windows_tools::find_tex(name).ok_or_else(|| format!("{name} is unavailable in the selected LaTeX installation. Complete that installation, or select an available engine using a % !TEX program comment. Rerun the Windows installer if no compiler is installed."))
}

#[cfg(not(target_os = "windows"))]
fn find_texlive_binary(name: &str) -> Result<PathBuf, String> {
    // 1. Try PATH (works when launched from terminal)
    if let Ok(path) = which::which(name) {
        return Ok(path);
    }

    // 2. Check standard TeXLive locations
    #[cfg(not(target_os = "windows"))]
    {
        let standard_paths = [
            format!("/Library/TeX/texbin/{}", name),
            format!("/usr/local/texlive/2025/bin/universal-darwin/{}", name),
            format!("/usr/local/texlive/2024/bin/universal-darwin/{}", name),
            format!("/usr/local/texlive/2025/bin/x86_64-linux/{}", name),
            format!("/usr/local/texlive/2024/bin/x86_64-linux/{}", name),
            format!("/opt/homebrew/bin/{}", name),
            format!("/usr/bin/{}", name),
        ];
        for path_str in &standard_paths {
            let p = PathBuf::from(path_str);
            if p.exists() {
                return Ok(p);
            }
        }
    }

    // 3. macOS: ask login shell for PATH
    #[cfg(target_os = "macos")]
    {
        if let Ok(output) = std::process::Command::new("/bin/zsh")
            .args(["-l", "-c", &format!("which {}", name)])
            .output()
        {
            if output.status.success() {
                let resolved = String::from_utf8_lossy(&output.stdout).trim().to_string();
                let p = PathBuf::from(&resolved);
                if p.exists() {
                    return Ok(p);
                }
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    Err(format!(
        "{} not found. Install TeX Live and add its bin directory to PATH. On Ubuntu, install texlive-latex-extra texlive-xetex texlive-luatex texlive-bibtex-extra texlive-fonts-recommended texlive-publishers biber.",
        name
    ))
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    if !dst.exists() {
        std::fs::create_dir_all(dst)?;
    }
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if src_path.is_dir() {
            // Skip hidden directories (.git, .claudeprism, etc.)
            let name = entry.file_name();
            if name.to_string_lossy().starts_with('.') {
                continue;
            }
            copy_dir_recursive(&src_path, &dst_path)?;
        } else {
            std::fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

/// Sync only source files (.tex, .bib, .sty, .cls, .bst, images, .pdf figures) from project to build dir.
/// Skips build artifacts (.aux, .log, .toc, .synctex.gz, etc.) to preserve them.
/// Note: .pdf is NOT skipped — figure PDFs must be synced. The output PDF is managed by compile_latex.
fn sync_source_files(src: &Path, dst: &Path) -> std::io::Result<()> {
    if !dst.exists() {
        std::fs::create_dir_all(dst)?;
    }
    // Bibliography inputs must never survive deletion in the source tree.
    // Walk destination directories too, including directories deleted at source.
    fn remove_deleted_bibliography(src: &Path, dst: &Path) -> std::io::Result<()> {
        for entry in std::fs::read_dir(dst)? {
            let entry = entry?;
            let target = entry.path();
            let source = src.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                remove_deleted_bibliography(&source, &target)?;
            } else if matches!(target.extension().and_then(|e| e.to_str()), Some("bib" | "bst")) && !source.is_file() {
                std::fs::remove_file(target)?;
            }
        }
        Ok(())
    }
    remove_deleted_bibliography(src, dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let src_path = entry.path();
        let file_name = entry.file_name();
        let dst_path = dst.join(&file_name);
        if src_path.is_dir() {
            let name = file_name.to_string_lossy();
            if name.starts_with('.') || matches!(name.as_ref(), "node_modules" | "target" | "dist")
            {
                continue;
            }
            sync_source_files(&src_path, &dst_path)?;
        } else {
            let ext = src_path.extension().and_then(|e| e.to_str()).unwrap_or("");
            let is_artifact = matches!(
                ext,
                "aux"
                    | "log"
                    | "toc"
                    | "lof"
                    | "lot"
                    | "out"
                    | "nav"
                    | "snm"
                    | "vrb"
                    | "bbl"
                    | "blg"
                    | "fls"
                    | "fdb_latexmk"
                    | "synctex"
                    | "idx"
                    | "ind"
                    | "ilg"
                    | "glo"
                    | "gls"
                    | "glg"
                    | "fmt"
                    | "xdv"
            );
            let is_synctex = src_path.to_string_lossy().ends_with(".synctex.gz");
            if !is_artifact && !is_synctex {
                // Cloud storage (Dropbox/iCloud) may keep files as online-only
                // placeholders with 0 bytes. Reading the file forces a download.
                let metadata = std::fs::metadata(&src_path)?;

                if metadata.len() > 0 && std::fs::read(&dst_path).ok().as_deref() == Some(std::fs::read(&src_path)?.as_slice()) {
                    continue;
                }

                if metadata.len() == 0 {
                    // Attempt to materialize the file by reading it
                    let data = std::fs::read(&src_path)?;
                    if !data.is_empty() {
                        std::fs::write(&dst_path, &data)?;
                    } else {
                        std::fs::copy(&src_path, &dst_path)?;
                    }
                } else {
                    std::fs::copy(&src_path, &dst_path)?;
                }
            }
        }
    }
    Ok(())
}

/// Persistent build directory inside the project.
/// Stored in `<project>/.prism/build/` — hidden from file tree (dot-prefix is filtered).
fn persistent_build_dir(project_dir: &str) -> PathBuf {
    PathBuf::from(project_dir).join(build_relative(Path::new(project_dir)))
}
pub(crate) fn build_relative(root: &Path) -> String {
    if root.join(".prism/branch-builds").is_dir() {
        let branch = crate::projects::checkout_branch(root)
            .ok()
            .flatten()
            .unwrap_or_default();
        return format!(
            ".prism/branch-builds/{}/build",
            crate::projects::revision(branch.as_bytes())
        );
    }
    ".prism/build".into()
}
pub(crate) fn accepted_pointer(root: &Path, main: &str) -> String {
    let scope = build_relative(root);
    format!(
        "{}/accepted-{}.json",
        scope.trim_end_matches("/build"),
        crate::projects::revision(main.as_bytes())
    )
}

// --- Thread priority ---

/// Lower the current thread's scheduling priority so CPU-heavy compilation
/// does not starve the WebView's main thread (and thus the UI / typing).
fn lower_thread_priority() {
    #[cfg(target_os = "macos")]
    {
        // QOS_CLASS_UTILITY (0x11) — lower than default, appropriate for long-running work.
        extern "C" {
            fn pthread_set_qos_class_self_np(qos_class: u32, relative_priority: i32) -> i32;
        }
        unsafe { pthread_set_qos_class_self_np(0x11, 0) };
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        extern "C" {
            fn nice(inc: i32) -> i32;
        }
        unsafe { nice(10) };
    }
}

// --- TeX Live compilation ---

fn texlive_env_path(engine: &Path) -> String {
    let texbin = engine
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let current_path = std::env::var("PATH").unwrap_or_default();
    #[cfg(target_os = "windows")]
    { format!("{};{}", texbin, current_path) }
    #[cfg(not(target_os = "windows"))]
    if current_path.contains(&texbin) {
        current_path
    } else {
        {
            format!("{}:{}", texbin, current_path)
        }
    }
}

/// Keep intermediate pass diagnostics: stale auxiliary files can fail before BibTeX
/// refreshes them. Only the final engine pass determines compilation success.
fn run_texlive_pass(
    engine: &Path,
    args: &[&str],
    main_file: &Path,
    work_dir: &Path,
) -> Result<std::process::Output, String> {
    let mut cmd = std::process::Command::new(engine);
    cmd.args(args)
        .arg(main_file)
        .current_dir(work_dir)
        .env("PATH", texlive_env_path(engine))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let output = cmd
        .output()
        .map_err(|e| format!("Failed to launch {}: {}", engine.display(), e))?;

    Ok(output)
}

/// Run from the build directory with a relative job name. BibTeX rejects
/// absolute output paths under TeX Live's default openout_any=p policy.
#[cfg(test)]
fn run_bibliography_pass(
    executable: &Path,
    main_stem: &str,
    work_dir: &Path,
) -> Result<(), String> {
    let mut cmd = std::process::Command::new(executable);
    cmd.arg(main_stem)
        .current_dir(work_dir)
        .env("PATH", texlive_env_path(executable))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let output = cmd
        .output()
        .map_err(|e| format!("Failed to run {}: {}", executable.display(), e))?;
    if !output.status.success() {
        return Err(format!(
            "Bibliography tool {} failed: {}",
            executable.display(),
            subprocess_failure(&output)
        ));
    }
    Ok(())
}

#[cfg(test)]
fn compile_with_texlive(
    work_dir: &Path,
    main_file: &str,
    engine: Option<TexEngine>,
) -> Result<(), String> {
    compile_with_texlive_using(work_dir, main_file, engine, |program, args, dir| {
        let (main, flags) = args.split_last().ok_or("Missing compiler argument")?;
        run_texlive_pass(program, flags, Path::new(main), dir)
    })
}

fn compile_with_texlive_using(
    work_dir: &Path,
    main_file: &str,
    engine: Option<TexEngine>,
    run: impl FnMut(&Path, &[&str], &Path) -> Result<std::process::Output, String>,
) -> Result<(), String> {
    compile_with_texlive_policy(work_dir, main_file, engine, true, run)
}

fn compile_with_texlive_policy(
    work_dir: &Path, main_file: &str, engine: Option<TexEngine>, allow_incremental: bool,
    mut run: impl FnMut(&Path, &[&str], &Path) -> Result<std::process::Output, String>,
) -> Result<(), String> {
    let engine_name = match engine {
        Some(TexEngine::XeLaTeX) => "xelatex",
        Some(TexEngine::Latex) | None => "pdflatex",
        Some(TexEngine::LuaLaTeX) => "lualatex",
    };

    let engine_path = find_texlive_binary(engine_name)?;
    eprintln!(
        "[texlive] backend: {} ({})",
        engine_name,
        engine_path.display()
    );
    let main_stem = Path::new(main_file)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("document");
    let previous_bibliography = bibliography::take(work_dir, main_stem);
    let incremental = incremental::begin(work_dir, main_file, &engine_path).filter(|_| allow_incremental);
    // A persistent build may still contain a Biber control file from an earlier
    // bibliography configuration. Only a freshly generated file may select Biber.
    let bcf = crate::projects::resolve(work_dir, &format!("{main_stem}.bcf"))?;
    match std::fs::remove_file(bcf) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("Cannot remove stale Biber control file: {e}")),
    }

    // Use "." as output-directory since current_dir is already work_dir.
    // Absolute paths break when they contain ~ (e.g. iCloud's com~apple~CloudDocs)
    // because TeX interprets ~ as a home directory shortcut.
    let output_dir_arg = "-output-directory=.".to_string();
    // Intermediate passes may need to recover from stale bibliography/auxiliary files.
    let common_args: Vec<&str> = vec![
        "-synctex=1",
        "-recorder",
        "-interaction=nonstopmode",
        &output_dir_arg,
        main_file,
    ];

    // Pass 1
    let first_output = run(&engine_path, &common_args, work_dir)?;
    // Bib pass (if needed)
    let bib_tool = generated_bib_tool(work_dir, main_stem)?;
    let bibliography_program = match bib_tool {
        BibTool::Biber => Some("biber"),
        BibTool::BibTeX => Some("bibtex"),
        BibTool::None => None,
    };
    let bibliography_executable = bibliography_program.map(find_texlive_binary).transpose()?;
    let signature = bibliography_executable.as_ref().and_then(|tool| {
        bibliography_signature(work_dir, main_stem, tool, matches!(bib_tool, BibTool::Biber), &mut run)
    });
    let skip_bibliography = allow_incremental && first_output.status.success()
        && !has_real_errors(&std::fs::read_to_string(work_dir.join(format!("{main_stem}.log"))).unwrap_or_default())
        && incremental::settled(work_dir, main_stem)
        && signature.as_ref().is_some_and(|s| s.reusable()) && signature == previous_bibliography;
    let bibliography_valid = bibliography_program.is_none() || skip_bibliography;
    if bibliography_valid && first_output.status.success()
        && !has_real_errors(&std::fs::read_to_string(work_dir.join(format!("{main_stem}.log"))).unwrap_or_default())
        && incremental.as_ref().is_some_and(|c| c.can_finish(work_dir, main_stem))
    {
        incremental::save(work_dir, main_file, main_stem, &engine_path);
        eprintln!("[latex] incremental: stable auxiliary state; one pass");
        if let Some(sig) = &signature { bibliography::save(work_dir, main_stem, sig); }
        return Ok(());
    }
    eprintln!("[latex] full compilation: no proven stable incremental result");

    if let Some(executable) = bibliography_executable.as_ref().filter(|_| !skip_bibliography) {
        let output = run(&executable, &[main_stem], work_dir)?;
        if !output.status.success() {
            return Err(format!(
                "Bibliography tool {} failed: {}",
                executable.display(),
                subprocess_failure(&output)
            ));
        }
    }

    // Pass 2: resolve references / TOC
    let mut final_output = run(&engine_path, &common_args, work_dir)?;

    // Pass 3: stabilize citations (only if bib was used)
    if bibliography_program.is_some() && !skip_bibliography {
        final_output = run(&engine_path, &common_args, work_dir)?;
    }

    if !final_output.status.success() {
        return Err(subprocess_failure(&final_output));
    }
    let log =
        std::fs::read_to_string(work_dir.join(format!("{}.log", main_stem))).unwrap_or_default();
    if has_real_errors(&log) {
        return Err(extract_error_lines(&log));
    }
    incremental::save(work_dir, main_file, main_stem, &engine_path);
    if incremental::settled(work_dir, main_stem) {
        if let Some(tool) = &bibliography_executable {
            if let Some(sig) = bibliography_signature(work_dir, main_stem, tool, matches!(bib_tool, BibTool::Biber), &mut run) {
                if signature.as_ref().is_some_and(|before| before.same_inputs(&sig)) && sig.reusable() {
                    bibliography::save(work_dir, main_stem, &sig);
                }
            }
        }
    }
    eprintln!("[latex] bibliography skipped: {skip_bibliography}");
    Ok(())
}

fn bibliography_signature(
    work: &Path, stem: &str, tool: &Path, biber: bool,
    run: &mut impl FnMut(&Path, &[&str], &Path) -> Result<std::process::Output, String>,
) -> Option<bibliography::Signature> {
    let resolver = find_texlive_binary("kpsewhich").ok()?;
    bibliography::capture(work, stem, tool, biber, |name| {
        let output = run(&resolver, &[name], work).ok()?;
        if !output.status.success() { return None; }
        let text = std::str::from_utf8(&output.stdout).ok()?.trim();
        if text.is_empty() || text.lines().count() != 1 { return None; }
        let path = Path::new(text);
        Some(if path.is_absolute() { path.to_path_buf() } else { work.join(path) })
    })
}

async fn preview_cancelled(cancel: &mut tokio::sync::watch::Receiver<bool>) {
    if !*cancel.borrow() {
        let _ = cancel.changed().await;
    }
}

/// Owned preview subprocesses: timeout/cancellation kills and reaps the compiler.
pub(crate) async fn run_preview_program(
    program: &Path,
    args: &[&str],
    dir: &Path,
    mut cancel: tokio::sync::watch::Receiver<bool>,
    deadline: tokio::time::Instant,
) -> Result<std::process::Output, String> {
    use tokio::io::AsyncReadExt;
    if *cancel.borrow() {
        return Err("Backend is shutting down".into());
    }
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args)
        .current_dir(dir)
        .env("PATH", texlive_env_path(program))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Cannot start {}: {e}", program.display()))?;
    let mut stdout = child.stdout.take().ok_or("Missing compiler stdout")?;
    let mut stderr = child.stderr.take().ok_or("Missing compiler stderr")?;
    let mut out = tokio::spawn(async move {
        let mut bytes = vec![];
        stdout.read_to_end(&mut bytes).await.map(|_| bytes)
    });
    let mut err = tokio::spawn(async move {
        let mut bytes = vec![];
        stderr.read_to_end(&mut bytes).await.map(|_| bytes)
    });
    let result = tokio::select! {
        status = child.wait() => status.map_err(|e| e.to_string()),
        _ = tokio::time::sleep_until(deadline) => Err("Preview compilation timed out (60 seconds)".into()),
        _ = preview_cancelled(&mut cancel) => Err("Backend is shutting down".into()),
    };
    let status = match result {
        Ok(status) => status,
        Err(error) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            out.abort();
            err.abort();
            return Err(error);
        }
    };
    let output = tokio::select! {
        output = async {
            let stdout = (&mut out).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
            let stderr = (&mut err).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
            Ok(std::process::Output { status, stdout, stderr })
        } => output,
        _ = tokio::time::sleep_until(deadline) => Err("Preview compilation timed out (60 seconds)".into()),
        _ = preview_cancelled(&mut cancel) => Err("Backend is shutting down".into()),
    };
    if output.is_err() {
        out.abort();
        err.abort();
    }
    output
}

pub(crate) async fn preview_toolchain(
    content: &str,
    cancel: tokio::sync::watch::Receiver<bool>,
) -> Result<String, String> {
    let content = content.to_owned();
    let programs = tokio::task::spawn_blocking(move || {
        let engine = match detect_tex_engine(&content) {
            Some(TexEngine::XeLaTeX) => "xelatex",
            Some(TexEngine::LuaLaTeX) => "lualatex",
            _ => "pdflatex",
        };
        // The bibliography backend is resolved after the first engine pass, so
        // include both installed tools in cache identity without requiring either
        // until compilation actually needs it.
        let programs = vec![
            (engine, Some(find_texlive_binary(engine)?)),
            ("bibtex", find_texlive_binary("bibtex").ok()),
            ("biber", find_texlive_binary("biber").ok()),
        ];
        Ok::<_, String>(programs)
    })
    .await
    .map_err(|e| e.to_string())??;
    let mut identity = String::new();
    for (name, program) in programs {
        let Some(program) = program else {
            identity.push_str(&format!("{name}:unavailable;"));
            continue;
        };
        let output = run_preview_program(
            &program,
            &["--version"],
            &std::env::temp_dir(),
            cancel.clone(),
            tokio::time::Instant::now() + std::time::Duration::from_secs(5),
        )
        .await?;
        identity.push_str(&format!(
            "{}:{};",
            program.display(),
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .next()
                .unwrap_or_default()
        ));
    }
    Ok(identity)
}

pub(crate) async fn compile_preview(
    state: &LatexCompilerState,
    work: &Path,
    main: &str,
    content: &str,
    cancel: tokio::sync::watch::Receiver<bool>,
) -> Result<Vec<u8>, String> {
    compile_preview_checked(state, work, main, content, cancel, &|| Ok(())).await
}
pub(crate) async fn compile_preview_checked(
    state: &LatexCompilerState,
    work: &Path,
    main: &str,
    content: &str,
    mut cancel: tokio::sync::watch::Receiver<bool>,
    check: &(dyn Fn() -> Result<(), String> + Sync),
) -> Result<Vec<u8>, String> {
    let permit = tokio::select! {
        permit = state.semaphore.clone().acquire_owned() => permit.map_err(|e| e.to_string())?,
        _ = preview_cancelled(&mut cancel) => return Err("Backend is shutting down".into()),
    };
    check()?;
    let work = work.to_path_buf();
    let main = main.to_owned();
    let content = content.to_owned();
    let runtime = tokio::runtime::Handle::current();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(60);
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        lower_thread_priority();
        let stem = Path::new(&main)
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or("Invalid main document")?;
        let pdf = work.join(format!("{stem}.pdf"));
        // Source PDFs are preserved as assets, but cannot masquerade as successful output.
        if pdf.exists() {
            std::fs::remove_file(&pdf).map_err(|e| e.to_string())?;
        }
        compile_with_texlive_using(
            &work,
            &main,
            detect_tex_engine(&content),
            |program, args, dir| {
                runtime.block_on(run_preview_program(
                    program,
                    args,
                    dir,
                    cancel.clone(),
                    deadline,
                ))
            },
        )?;
        let bytes = std::fs::read(pdf).map_err(|e| format!("No preview PDF generated: {e}"))?;
        if !bytes.starts_with(b"%PDF-") {
            return Err("Compiler generated an invalid preview PDF".into());
        }
        Ok(bytes)
    })
    .await
    .map_err(|e| e.to_string())?
}

// --- SyncTeX Native Parser ---

struct SynctexNode {
    tag: u32,
    line: u32,
    h: f64, // PDF points
    v: f64, // PDF points
}

/// Common preamble parsing. Keep input names verbatim here: forward navigation
/// resolves them against its immutable build, while reverse navigation returns
/// the original name for its caller to map back into the project.
struct SynctexHeader {
    inputs: HashMap<u32, String>,
    magnification: f64,
    unit: f64,
    x_offset: f64,
    y_offset: f64,
}
impl Default for SynctexHeader {
    fn default() -> Self {
        Self {
            inputs: HashMap::new(),
            magnification: 1000.0,
            unit: 1.0,
            x_offset: 0.0,
            y_offset: 0.0,
        }
    }
}
impl SynctexHeader {
    fn parse<'a>(lines: &mut impl Iterator<Item = &'a str>) -> Self {
        let mut header = Self::default();
        for line in lines.by_ref() {
            if line == "Content:" {
                break;
            }
            header.read_line(line);
        }
        header
    }

    /// Return the input tag when a filename is added. Forward navigation also
    /// accepts input records embedded in the content, as in the original parser.
    fn read_line(&mut self, line: &str) -> Option<u32> {
        if let Some(rest) = line.strip_prefix("Input:") {
            if let Some((tag, path)) = rest.split_once(':') {
                if let Ok(tag) = tag.parse::<u32>() {
                    self.inputs.insert(tag, path.to_owned());
                    return Some(tag);
                }
            }
        } else if let Some(value) = line.strip_prefix("Magnification:") {
            self.magnification = value.trim().parse().unwrap_or(1000.0);
        } else if let Some(value) = line.strip_prefix("Unit:") {
            self.unit = value.trim().parse().unwrap_or(1.0);
        } else if let Some(value) = line.strip_prefix("X Offset:") {
            self.x_offset = value.trim().parse().unwrap_or(0.0);
        } else if let Some(value) = line.strip_prefix("Y Offset:") {
            self.y_offset = value.trim().parse().unwrap_or(0.0);
        }
        None
    }

    fn factor(&self) -> f64 {
        // 1 TeX pt = 65536 sp; 1 inch = 72.27 TeX pt = 72 PDF bp.
        self.unit * self.magnification / (1000.0 * 65536.0) * 72.0 / 72.27
    }
}

/// Parse synctex data and find the source location closest to (target_x, target_y) on target_page.
#[cfg(test)]
fn parse_synctex_data(
    data: &str, target_page: u32, target_x: f64, target_y: f64,
) -> Option<(String, u32, u32)> {
    parse_synctex_source(data, target_page, target_x, target_y, |_| true)
}

fn parse_synctex_source(
    data: &str, target_page: u32, target_x: f64, target_y: f64,
    allowed: impl Fn(&str) -> bool,
) -> Option<(String, u32, u32)> {
    let mut lines = data.lines().map(str::trim);
    let mut header = SynctexHeader::parse(&mut lines);
    let factor = header.factor();
    let mut on_target_page = false;
    let mut nodes: Vec<SynctexNode> = Vec::new();

    for line in lines {
        // TeX can declare included files after the content section begins.
        if header.read_line(line).is_some() { continue; }
        if line.starts_with("Postamble:") {
            break;
        }

        let first_byte = match line.as_bytes().first() {
            Some(b) => *b,
            None => continue,
        };
        match first_byte {
            b'{' => {
                let page: u32 = line.get(1..).and_then(|s| s.parse().ok()).unwrap_or(0);
                on_target_page = page == target_page;
            }
            b'}' => {
                on_target_page = false;
            }
            // Box/node records: [, (, h, v, k, x, g, $
            b'[' | b'(' | b'h' | b'v' | b'k' | b'x' | b'g' | b'$' if on_target_page => {
                if let Some(node) = line
                    .get(1..)
                    .and_then(|s| parse_synctex_node(s, factor, header.x_offset * factor, header.y_offset * factor))
                {
                    nodes.push(node);
                }
            }
            _ => {}
        }
    }

    // Ignore generated auxiliaries and external TeX packages before choosing a
    // node, otherwise they can hide the nearest editable source location.
    let best = nodes.iter()
        .filter(|node| header.inputs.get(&node.tag).is_some_and(|path| allowed(path)))
        .min_by(|a, b| {
            let distance = |n: &SynctexNode| (n.h - target_x).powi(2) + (n.v - target_y).powi(2);
            distance(a).total_cmp(&distance(b))
        })?;

    let filename = header.inputs.get(&best.tag)?.clone();
    Some((filename, best.line, 0))
}

/// Parse a synctex node record (after stripping the type character).
/// Format: `<tag>,<line>,<column>:<h>,<v>[:<W>,<H>,<D>]`
fn parse_synctex_node(s: &str, factor: f64, x_offset: f64, y_offset: f64) -> Option<SynctexNode> {
    let colon_parts: Vec<&str> = s.splitn(4, ':').collect();
    if colon_parts.len() < 2 {
        return None;
    }

    // Parse tag and line (ignore column)
    let first_part = colon_parts.first()?;
    let tlc: Vec<&str> = first_part.splitn(3, ',').collect();
    if tlc.len() < 2 {
        return None;
    }
    let tag: u32 = tlc.first()?.parse().ok()?;
    let line: u32 = tlc.get(1)?.parse().ok()?;

    // Parse h, v coordinates
    let second_part = colon_parts.get(1)?;
    let hv: Vec<&str> = second_part.splitn(2, ',').collect();
    if hv.len() < 2 {
        return None;
    }
    let h_raw: i64 = hv.first()?.parse().ok()?;
    let v_raw: i64 = hv.get(1)?.parse().ok()?;

    let h = h_raw as f64 * factor + x_offset;
    let v = v_raw as f64 * factor + y_offset;

    Some(SynctexNode { tag, line, h, v })
}

// --- Services ---

#[derive(serde::Serialize)]
pub struct TexliveStatus {
    pub available: bool,
    pub engines: Vec<String>,
    pub version: Option<String>,
}

pub(crate) fn detect_texlive() -> TexliveStatus {
    let engines_to_check = ["pdflatex", "xelatex", "lualatex"];
    let mut found_engines = Vec::new();

    for name in &engines_to_check {
        if find_texlive_binary(name).is_ok() {
            found_engines.push(name.to_string());
        }
    }

    let version = find_texlive_binary("pdflatex").ok().and_then(|path| {
        let mut cmd = std::process::Command::new(&path);
        cmd.arg("--version")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        #[cfg(target_os = "windows")]
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd.output().ok().and_then(|o| {
            let stdout = String::from_utf8_lossy(&o.stdout);
            stdout.lines().next().map(|l| l.to_string())
        })
    });

    TexliveStatus {
        available: !found_engines.is_empty(),
        engines: found_engines,
        version,
    }
}

/// Load the most recent PDF for this TeX root without invoking a compiler.
pub(crate) async fn load_existing_pdf(
    state: &LatexCompilerState,
    project_dir: String,
    main_file: String,
) -> Result<Option<Vec<u8>>, String> {
    let root = PathBuf::from(&project_dir);
    let found = tokio::task::spawn_blocking(move || find_existing_pdf(&root, &main_file))
        .await
        .map_err(|e| e.to_string())??;
    if let Some((path, bytes)) = found {
        if let (Some(parent), Some(stem)) =
            (path.parent(), path.file_stem().and_then(|s| s.to_str()))
        {
            state.last_builds.lock().await.insert(
                project_dir,
                BuildInfo {
                    work_dir: parent.to_path_buf(),
                    main_file_name: stem.to_string(),
                },
            );
        }
        return Ok(Some(bytes));
    }
    Ok(None)
}

fn find_existing_pdf(root: &Path, main_file: &str) -> Result<Option<(PathBuf, Vec<u8>)>, String> {
    let _guard = crate::accepted_cache::read_guard(root)?;
    find_pdf_revision(root, main_file, None)
}

fn find_pdf_revision(
    root: &Path,
    main_file: &str,
    revision: Option<&str>,
) -> Result<Option<(PathBuf, Vec<u8>)>, String> {
    crate::projects::resolve(root, main_file)?;
    let main = Path::new(main_file);
    let stem = main
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or("Invalid TeX filename")?;
    let beside_source = main.with_extension("pdf").to_string_lossy().to_string();
    let mut candidates = Vec::new();
    let scope = build_relative(root);
    let mut paths = vec![format!("{scope}/{stem}.pdf")];
    if scope == ".prism/build" {
        paths.push(beside_source);
    }
    let pointer = crate::projects::resolve(root, &accepted_pointer(root, main_file))?;
    if let Ok(bytes) = std::fs::read(pointer) {
        if let Ok(relative) = serde_json::from_slice::<String>(&bytes) {
            if relative.starts_with(".prism/accepted/") { paths.push(relative); }
        }
    }
    for relative in paths {
        let path = crate::projects::resolve(root, &relative)?;
        match std::fs::metadata(&path) {
            Ok(meta) if meta.is_file() => candidates.push((
                meta.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH),
                path,
            )),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    if revision.is_some() {
        for path in crate::accepted_cache::viewed_pdfs(root, main_file) {
            candidates.push((std::time::SystemTime::UNIX_EPOCH, path));
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    let mut inputs = None;
    for (_, path) in candidates {
        if scope != ".prism/build" && revision.is_none() {
            let Ok(manifest) = std::fs::read(path.with_extension("prism-inputs.json")) else {
                continue;
            };
            let Ok(saved) =
                serde_json::from_slice::<std::collections::BTreeMap<String, String>>(&manifest)
            else {
                continue;
            };
            if inputs.is_none() {
                inputs = Some(crate::visual_review::input_hashes(
                    &crate::projects::isolated_snapshot(root)?,
                ));
            }
            if inputs.as_ref() != Some(&saved) {
                continue;
            }
        }
        let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
        // Ignore empty/obviously invalid artifacts from interrupted builds.
        if bytes.starts_with(b"%PDF-")
            && revision.is_none_or(|expected| crate::projects::revision(&bytes) == expected)
        {
            return Ok(Some((path, bytes)));
        }
    }
    Ok(None)
}

#[cfg(test)]
pub(crate) async fn compile_latex(
    state: &LatexCompilerState,
    project_dir: String,
    main_file: String,
) -> Result<Vec<u8>, String> {
    compile_latex_policy(state, project_dir, main_file, false).await
}

pub(crate) async fn compile_latex_policy(
    state: &LatexCompilerState, project_dir: String, main_file: String, incremental: bool,
) -> Result<Vec<u8>, String> {
    // Acquire per-project lock to prevent concurrent compilations on the same build dir.
    let expected_branch=crate::projects::checkout_branch(Path::new(&project_dir))?;
    let project_lock = state.project_lock(&project_dir).await;
    let _project_guard = project_lock.lock_owned().await;
    if crate::projects::checkout_branch(Path::new(&project_dir))? != expected_branch {return Err("The branch changed while this build was queued".into());}
    let permit = state
        .semaphore
        .clone()
        .acquire_owned()
        .await
        .map_err(|e| e.to_string())?;

    let t0 = std::time::Instant::now();

    let main_file_name = Path::new(&main_file)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("document")
        .to_string();

    // Set up build directory (offload blocking I/O to avoid starving the async runtime)
    let work_dir = persistent_build_dir(&project_dir);
    let is_reuse = work_dir.exists();

    {
        let work_dir = work_dir.clone();
        let project_dir = project_dir.clone();
        tokio::task::spawn_blocking(move || {
            if is_reuse {
                sync_source_files(Path::new(&project_dir), &work_dir)
                    .map_err(|e| format!("Failed to sync project: {}", e))
            } else {
                std::fs::create_dir_all(&work_dir)
                    .map_err(|e| format!("Failed to create build dir: {}", e))?;
                copy_dir_recursive(Path::new(&project_dir), &work_dir)
                    .map_err(|e| format!("Failed to copy project: {}", e))
            }
        })
        .await
        .map_err(|e| format!("File sync task panicked: {}", e))??;
    }

    eprintln!(
        "[latex] +{:.0}ms {} ({}, backend={})",
        t0.elapsed().as_millis(),
        if is_reuse {
            "sync source files"
        } else {
            "full copy"
        },
        if is_reuse { "reuse" } else { "first build" },
        "texlive"
    );

    // Remove stale PDF so a failed compile doesn't return the previous result.
    let pdf_path = work_dir.join(format!("{}.pdf", main_file_name));
    let _ = std::fs::remove_file(&pdf_path);

    // Verify the main TeX file exists before attempting compilation
    let main_tex_path = work_dir.join(&main_file);
    if !main_tex_path.exists() {
        return Err(format!(
            "Compilation failed\n\nNo .tex file found: \"{}\". Create a document.tex or main.tex file to compile.",
            main_file
        ));
    }

    // Detect TeX engine from magic comment
    let main_tex_content = std::fs::read_to_string(&main_tex_path).unwrap_or_default();
    let engine = detect_tex_engine(&main_tex_content);

    // Save engine name before `engine` is moved into the spawn_blocking closure
    let engine_name_for_label = match &engine {
        Some(TexEngine::XeLaTeX) => "xelatex",
        Some(TexEngine::Latex) | None => "pdflatex",
        Some(TexEngine::LuaLaTeX) => "lualatex",
    };
    let backend_label = format!("TeX Live/{}", engine_name_for_label);
    let work_dir_clone = work_dir.clone();
    let main_file_clone = main_file.clone();
    let managed_root = PathBuf::from(&project_dir);
    let compile_result = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        lower_thread_priority();
        let mut manifest = None;
        if managed_root.join(".prism/branch-builds").is_dir() {
            let marker = work_dir_clone.join(format!(
                "{}.prism-inputs.json",
                Path::new(&main_file_clone)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .ok_or("Invalid main filename")?
            ));
            let _ = std::fs::remove_file(&marker);
            // Record the bytes actually supplied to TeX, including untracked figure assets.
            if let Ok(inputs) = crate::projects::isolated_snapshot(&managed_root) {
                let hashes = crate::visual_review::input_hashes(&inputs);
                let matches = hashes.iter().all(|(name, hash)| {
                    std::fs::read(work_dir_clone.join(name))
                        .is_ok_and(|bytes| crate::projects::revision(&bytes) == *hash)
                });
                if matches {
                    manifest = Some((marker, hashes));
                }
            }
        }
        compile_with_texlive_policy(
            &work_dir_clone,
            &main_file_clone,
            engine,
            incremental,
            |program, args, dir| {
                let (main, flags) = args.split_last().ok_or("Missing compiler argument")?;
                run_texlive_pass(program, flags, Path::new(main), dir)
            },
        )?;
        if let Some((marker, hashes)) = manifest {
            crate::projects::save_json(&marker, &hashes)?;
        }
        Ok::<(), String>(())
    })
    .await
    .map_err(|e| format!("Compilation task panicked: {}", e))?;
    let log_path = work_dir.join(format!("{}.log", main_file_name));

    if crate::projects::checkout_branch(Path::new(&project_dir))? != expected_branch {
        return Err("Branch changed during compilation".into());
    }
    // Store build info
    {
        let mut builds = state.last_builds.lock().await;
        builds.insert(
            project_dir.clone(),
            BuildInfo {
                work_dir: work_dir.clone(),
                main_file_name: main_file_name.clone(),
            },
        );
    }

    if compile_result.is_ok() && pdf_path.exists() {
        let pdf_path_clone = pdf_path.clone();
        let pdf_bytes = tokio::task::spawn_blocking(move || std::fs::read(&pdf_path_clone))
            .await
            .map_err(|e| format!("PDF read task panicked: {}", e))?
            .map_err(|e| format!("Failed to read PDF: {}", e))?;
        eprintln!(
            "[latex] +{:.0}ms total (reuse={}, backend={}) pdf_size={}KB",
            t0.elapsed().as_millis(),
            is_reuse,
            backend_label,
            pdf_bytes.len() / 1024
        );
        Ok(pdf_bytes)
    } else {
        // Do not let startup PDF loading pick up a partial failed output.
        let _ = std::fs::remove_file(&pdf_path);
        let log_content = std::fs::read_to_string(&log_path).unwrap_or_default();
        Err(compilation_failure(
            &backend_label,
            &compile_result,
            &log_content,
        ))
    }
}

/// Resolve an outline link only against the PDF currently displayed by the client.
#[cfg(test)]
pub(crate) fn synctex_view(project_dir: &str, main_file: &str, file: &str, line: u32, source_line: &str, pdf_revision: &str) -> Result<Option<SourceBox>, String> {
    synctex_view_source(project_dir, main_file, file, line, source_line, pdf_revision, None)
}

pub(crate) fn synctex_view_source(
    project_dir: &str,
    main_file: &str,
    file: &str,
    line: u32,
    source_line: &str,
    pdf_revision: &str,
    source_content: Option<&str>,
) -> Result<Option<SourceBox>, String> {
    // resolve() returns canonical paths (including Windows verbatim prefixes).
    // Compare like-for-like so builds use their captured source, not live files.
    let canonical_root = std::fs::canonicalize(project_dir).map_err(|e| e.to_string())?;
    let root = canonical_root.as_path();
    let _guard = crate::accepted_cache::read_guard(root)?;
    let Some((pdf, _)) = find_pdf_revision(root, main_file, Some(pdf_revision))? else {
        return Ok(None);
    };
    let work = pdf.parent().ok_or("Invalid PDF directory")?;
    let gz = pdf.with_extension("synctex.gz");
    let plain = pdf.with_extension("synctex");
    let data = if gz.exists() {
        let compressed = std::fs::read(gz).map_err(|e| e.to_string())?;
        let mut data = String::new();
        flate2::read::GzDecoder::new(&compressed[..])
            .read_to_string(&mut data)
            .map_err(|e| e.to_string())?;
        data
    } else if plain.exists() {
        std::fs::read_to_string(plain).map_err(|e| e.to_string())?
    } else {
        return Ok(None);
    };
    // Builds use a copied source tree. Check the requested heading against it
    // so unsaved line insertions cannot send the PDF to unrelated text.
    let source_root = if work.starts_with(root.join(build_relative(&root)))
        || work.starts_with(root.join(".prism/accepted"))
    {
        work
    } else {
        root
    };
    let source = crate::projects::resolve(source_root, file)?;
    let Ok(text) = std::fs::read_to_string(source) else {
        return Ok(None);
    };
    // The editor may have gained or lost lines since this PDF was built.
    // Resolve an unchanged heading in the compiled source rather than silently
    // dropping the click. Refuse ambiguous matches instead of guessing a section.
    let line = if let Some(current) = source_content {
        let Some(mapped) = match_source_line(current, &text, line) else { return Ok(None); };
        mapped
    } else { line };
    let line = if text
        .lines()
        .nth(line.saturating_sub(1) as usize)
        .map(str::trim)
        == Some(source_line.trim())
    {
        line
    } else {
        let mut matches = text
            .lines()
            .enumerate()
            .filter(|(_, value)| value.trim() == source_line.trim());
        match (matches.next(), matches.next()) {
            (Some((index, _)), None) => index as u32 + 1,
            _ => return Ok(None),
        }
    };
    let mut boxes = forward_synctex(&data, work);
    // PDFs built beside their source can record project-relative absolute inputs.
    if work != root {
        boxes.extend(forward_synctex(&data, root));
    }
    Ok(boxes
        .into_iter()
        .filter(|b| {
            b.file == file && (source_content.is_some() || (b.line >= line.saturating_sub(1) && b.line <= line.saturating_add(2)))
        })
        .min_by(|a, b| {
            a.line
                .abs_diff(line)
                .cmp(&b.line.abs_diff(line))
                .then(a.page.cmp(&b.page))
                .then(a.y.total_cmp(&b.y))
        }))
}

pub(crate) async fn synctex_edit(
    state: &LatexCompilerState,
    project_dir: String,
    main_file: String,
    pdf_revision: String,
    page: u32,
    x: f64,
    y: f64,
) -> Result<Option<SynctexResult>, String> {
    // Source synchronization mutates the persistent build before TeX rewrites
    // its output. Never read a half-updated PDF/source/SyncTeX combination.
    let lock = state.project_locks.lock().await.entry(project_dir.clone())
        .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))).clone();
    let Ok(guard) = lock.try_lock_owned() else { return Ok(None); };
    let cached = state.last_builds.lock().await.get(&project_dir).and_then(|build| {
        (Path::new(&main_file).file_stem().and_then(|s| s.to_str()) == Some(build.main_file_name.as_str()))
            .then(|| build.work_dir.join(format!("{}.pdf", build.main_file_name)))
    });
    tokio::task::spawn_blocking(move || {
        let _guard = guard;
        synctex_edit_source(&project_dir, &main_file, &pdf_revision, page, x, y, cached.as_deref())
    }).await.map_err(|e| e.to_string())?
}

fn synctex_edit_source(
    project_dir: &str, main_file: &str, pdf_revision: &str,
    page: u32, x: f64, y: f64, cached: Option<&Path>,
) -> Result<Option<SynctexResult>, String> {
    if page == 0 || !x.is_finite() || !y.is_finite() { return Ok(None); }
    let root = std::fs::canonicalize(project_dir).map_err(|e| e.to_string())?;
    let _guard = crate::accepted_cache::read_guard(&root)?;
    let found = find_pdf_revision(&root, main_file, Some(pdf_revision))?;
    // A previous accepted PDF may still be displayed while its replacement loads.
    // Cached build paths are usable only after verifying the exact PDF bytes too.
    let pdf = found.map(|(path, _)| path).or_else(|| {
        let path = cached?.canonicalize().ok()?;
        if !path.starts_with(&root) { return None; }
        let bytes = std::fs::read(&path).ok()?;
        (bytes.starts_with(b"%PDF-") && crate::projects::revision(&bytes) == pdf_revision).then_some(path)
    });
    let Some(pdf) = pdf else { return Ok(None); };
    let work = pdf.parent().ok_or("Invalid PDF directory")?;
    let gz = pdf.with_extension("synctex.gz");
    let plain = pdf.with_extension("synctex");
    let data = if gz.exists() {
        let mut data = String::new();
        flate2::read::GzDecoder::new(std::fs::File::open(gz).map_err(|e| e.to_string())?)
            .read_to_string(&mut data).map_err(|e| e.to_string())?;
        data
    } else if plain.exists() {
        std::fs::read_to_string(plain).map_err(|e| e.to_string())?
    } else {
        return Ok(None);
    };
    let source_root = if work.starts_with(root.join(build_relative(&root)))
        || work.starts_with(root.join(".prism/accepted"))
    {
        work
    } else {
        root.as_path()
    };
    let resolve = |name: &str| -> Option<(PathBuf, String)> {
        let source = work.join(name).canonicalize().ok()?;
        if !matches!(source.extension().and_then(|s| s.to_str()), Some("tex" | "bib" | "sty" | "cls")) { return None; }
        let relative = source.strip_prefix(source_root).ok()?.to_string_lossy().replace('\\', "/");
        Some((source, relative))
    };
    let Some((name, line, column)) = parse_synctex_source(&data, page, x, y, |name| resolve(name).is_some()) else { return Ok(None); };
    let Some((source, file)) = resolve(&name) else { return Ok(None); };
    let captured = std::fs::read(source).map_err(|e| e.to_string())?;
    Ok(Some(SynctexResult { file, line, column, source_revision: crate::projects::revision(&captured) }))
}

/// Clear in-memory build state on app exit.
/// Persistent build directories are intentionally kept for fast restart.
pub(crate) async fn cleanup_all_builds(state: &LatexCompilerState) {
    let mut builds = state.last_builds.lock().await;
    builds.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_removes_deleted_bibliography_in_deleted_directories() {
        let source = tempfile::tempdir().unwrap();
        let build = tempfile::tempdir().unwrap();
        std::fs::create_dir(build.path().join("old")).unwrap();
        std::fs::write(build.path().join("old/refs.bib"), "stale").unwrap();
        std::fs::write(build.path().join("plain.bst"), "stale").unwrap();
        std::fs::write(build.path().join("main.bbl"), "generated").unwrap();
        sync_source_files(source.path(), build.path()).unwrap();
        assert!(!build.path().join("old/refs.bib").exists());
        assert!(!build.path().join("plain.bst").exists());
        assert!(build.path().join("main.bbl").exists());
    }

    #[test]
    #[ignore = "requires local pdfLaTeX, BibTeX and Biber"]
    fn real_incremental_bibliography_invocations() {
        for biber in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let work = dir.path();
            let source = if biber {
                r"\documentclass{article}\usepackage[backend=biber]{biblatex}\addbibresource{refs.bib}\begin{document}Old wording \cite{one}.\printbibliography\end{document}"
            } else {
                r"\documentclass{article}\begin{document}Old wording \cite{one}.\bibliographystyle{plain}\bibliography{refs}\end{document}"
            };
            std::fs::write(work.join("main.tex"), source).unwrap();
            std::fs::write(work.join("refs.bib"), "@book{one,title={First},author={Author, A},year={2020}}\n@book{two,title={Second},author={Writer, B},year={2021}}\n").unwrap();
            let build = |incremental| {
                let mut calls = Vec::new();
                compile_with_texlive_policy(work, "main.tex", None, incremental, |program, args, dir| {
                    calls.push(program.file_stem().unwrap().to_string_lossy().to_string());
                    let (last, flags) = args.split_last().unwrap();
                    run_texlive_pass(program, flags, Path::new(last), dir)
                }).unwrap();
                calls
            };
            let tool = if biber { "biber" } else { "bibtex" };
            assert!(build(true).iter().any(|p| p == tool));
            // Warm once more if the initial final aux state still changed.
            build(true);
            std::fs::write(work.join("main.tex"), source.replace("Old wording", "New wording")).unwrap();
            let calls = build(true);
            assert!(!calls.iter().any(|p| p == tool), "{tool}: {calls:?}");
            assert_eq!(calls.iter().filter(|p| *p == "pdflatex").count(), 1);
            assert!(build(false).iter().any(|p| p == tool));
            std::fs::write(work.join("main.tex"), source.replace("cite{one}", "cite{two}")).unwrap();
            assert!(build(true).iter().any(|p| p == tool));
            std::fs::write(work.join("refs.bib"), "@book{two,title={Changed},author={Writer, B},year={2022}}\n").unwrap();
            assert!(build(true).iter().any(|p| p == tool));
            std::fs::remove_file(work.join("main.bbl")).unwrap();
            assert!(build(true).iter().any(|p| p == tool));
        }
    }
    #[cfg(unix)]
    #[test]
    fn bibliography_pass_uses_relative_job_and_build_directory() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let executable = dir.path().join("bibtex-test");
        std::fs::write(
            &executable,
            "#!/bin/sh\n[ \"$1\" = paper ] && [ -f paper.aux ]\n",
        )
        .unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(dir.path().join("paper.aux"), "").unwrap();
        run_bibliography_pass(&executable, "paper", dir.path()).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn bibliography_pass_reports_failure_instead_of_reusing_stale_output() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let executable = dir.path().join("bibtex-test");
        std::fs::write(
            &executable,
            "#!/bin/sh\necho 'missing bibliography database'\necho 'write denied' >&2\nexit 1\n",
        )
        .unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(dir.path().join("paper.bbl"), "stale bibliography").unwrap();
        let error = run_bibliography_pass(&executable, "paper", dir.path()).unwrap_err();
        assert!(error.contains("Bibliography tool"));
        assert!(error.contains("exit status: 1"));
        assert!(error.contains("missing bibliography database"));
        assert!(error.contains("write denied"));
    }

    #[test]
    #[ignore = "requires system TeX Live engines and BibTeX"]
    fn texlive_integration_engines_errors_and_bibliography() {
        let dir = tempfile::tempdir().unwrap();
        let simple = "\\documentclass{article}\n\\begin{document}Test\\end{document}\n";
        for engine in [None, Some(TexEngine::XeLaTeX), Some(TexEngine::LuaLaTeX)] {
            std::fs::write(dir.path().join("main.tex"), simple).unwrap();
            compile_with_texlive(dir.path(), "main.tex", engine).unwrap();
            assert!(std::fs::read(dir.path().join("main.pdf"))
                .unwrap()
                .starts_with(b"%PDF-"));
        }
        let invalid =
            "\\documentclass{article}\n\\begin{document}\\undefinedPrismCommand\\end{document}";
        std::fs::write(dir.path().join("main.tex"), invalid).unwrap();
        let error = compile_with_texlive(dir.path(), "main.tex", None).unwrap_err();
        assert!(error.contains("Undefined control sequence"));
        // A stale bibliography must be replaced before the final engine pass.
        let bib = "\\documentclass{article}\n\\begin{document}\\cite{known}\\bibliographystyle{plain}\\bibliography{refs}\\end{document}";
        std::fs::write(dir.path().join("main.tex"), bib).unwrap();
        std::fs::write(dir.path().join("main.bbl"), "\\obsoleteBibliographyCommand").unwrap();
        std::fs::write(dir.path().join("refs.bib"), "@article{known,author={A. Writer},title={Verified Entry},journal={Journal},year={2026}}").unwrap();
        compile_with_texlive(dir.path(), "main.tex", None).unwrap();
        let log = std::fs::read_to_string(dir.path().join("main.log")).unwrap();
        assert!(!log.contains("undefined"));
        assert!(std::fs::read_to_string(dir.path().join("main.bbl"))
            .unwrap()
            .contains("Verified"));
        std::fs::remove_file(dir.path().join("refs.bib")).unwrap();
        assert!(compile_with_texlive(dir.path(), "main.tex", None)
            .unwrap_err()
            .contains("Bibliography tool"));
    }

    #[tokio::test]
    #[ignore = "requires system pdfLaTeX"]
    async fn texlive_integration_failed_pdf_is_not_reused() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_string_lossy().to_string();
        let state = LatexCompilerState::default();
        std::fs::write(
            dir.path().join("main.tex"),
            "\\documentclass{article}\n\\begin{document}\\undefinedPrismCommand\\end{document}",
        )
        .unwrap();
        assert!(compile_latex(&state, root.clone(), "main.tex".into())
            .await
            .is_err());
        assert!(load_existing_pdf(&state, root.clone(), "main.tex".into())
            .await
            .unwrap()
            .is_none());
        std::fs::write(
            dir.path().join("main.tex"),
            "\\documentclass{article}\n\\begin{document}Recovered\\end{document}",
        )
        .unwrap();
        let pdf = compile_latex(&state, root, "main.tex".into())
            .await
            .unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
    }

    #[test]
    fn missing_texlive_tool_names_the_tool_and_installation_action() {
        let error = find_texlive_binary("prism-nonexistent-tex-tool").unwrap_err();
        assert!(error.contains("prism-nonexistent-tex-tool"));
        #[cfg(not(target_os = "windows"))]
        assert!(error.contains("Install TeX Live"));
        #[cfg(target_os = "windows")]
        assert!(error.contains("Rerun the Windows installer"));
    }

    #[tokio::test]
    #[ignore = "requires PRISM_TEST_PROJECT, compiles only a temporary copy"]
    async fn texlive_integration_project_copy() {
        let project = std::env::var("PRISM_TEST_PROJECT").unwrap();
        let main = std::env::var("PRISM_TEST_MAIN").unwrap();
        let output = std::env::var("PRISM_TEST_OUTPUT").unwrap();
        let dir = tempfile::tempdir().unwrap();
        copy_dir_recursive(Path::new(&project), dir.path()).unwrap();
        let content = std::fs::read_to_string(dir.path().join(&main)).unwrap();
        compile_with_texlive(dir.path(), &main, detect_tex_engine(&content)).unwrap();
        // Exercise the isolated-preview runner as well as normal project compilation.
        let (_send, cancel) = tokio::sync::watch::channel(false);
        preview_toolchain(&content, cancel.clone()).await.unwrap();
        let bytes = compile_preview(
            &LatexCompilerState::default(),
            dir.path(),
            &main,
            &content,
            cancel,
        )
        .await
        .unwrap();
        assert!(bytes.starts_with(b"%PDF-"));
        std::fs::write(output, bytes).unwrap();
    }

    #[test]
    fn generated_biber_control_file_takes_precedence_over_auxiliary_commands() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("slides.bcf"), "<bcf:controlfile/>").unwrap();
        std::fs::write(dir.path().join("slides.aux"), "\\bibdata{refs}").unwrap();
        assert_eq!(
            generated_bib_tool(dir.path(), "slides").unwrap(),
            BibTool::Biber
        );
    }

    #[test]
    fn generated_bibtex_commands_can_come_from_nested_auxiliary_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("sections")).unwrap();
        std::fs::write(
            dir.path().join("paper.aux"),
            "\\@input{sections/references.aux}",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("sections/references.aux"),
            "\\@input{paper.aux}\n\\bibdata{refs}\n\\bibstyle{plain}",
        )
        .unwrap();
        assert_eq!(
            generated_bib_tool(dir.path(), "paper").unwrap(),
            BibTool::BibTeX
        );
    }

    #[test]
    fn generated_auxiliary_files_without_bibliography_data_do_not_run_bibtex() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            generated_bib_tool(dir.path(), "slides").unwrap(),
            BibTool::None
        );
        std::fs::write(dir.path().join("slides.aux"), "% \\bibdata{commented}\n\\relax\n\\@input{missing.aux}\n\\@input{slides.aux}\n\\citation{example}").unwrap();
        assert_eq!(
            generated_bib_tool(dir.path(), "slides").unwrap(),
            BibTool::None
        );
    }

    #[test]
    fn generated_auxiliary_inputs_cannot_escape_the_build_directory() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("paper.aux"), "\\@input{../outside.aux}").unwrap();
        assert!(generated_bib_tool(dir.path(), "paper").is_err());
    }

    #[test]
    #[ignore = "requires system pdfLaTeX, Biber, BibTeX and biblatex"]
    fn texlive_integration_hidden_biblatex_backend_and_backend_changes() {
        let dir = tempfile::tempdir().unwrap();
        let package = dir.path().join("localbib.sty");
        let main = dir.path().join("slides.tex");
        std::fs::write(
            &package,
            "\\RequirePackage[backend=biber,style=numeric]{biblatex}",
        )
        .unwrap();
        std::fs::write(dir.path().join("refs.bib"), "@article{known,author={A. Writer},title={Verified Entry},journal={Journal},year={2026}}").unwrap();
        // Empty starters are valid; biblatex is loaded indirectly, as in custom themes.
        let preamble =
            "\\documentclass{article}\n\\usepackage{localbib}\n\\addbibresource{refs.bib}\n";
        std::fs::write(
            &main,
            format!("{preamble}\\begin{{document}}Empty starter\\end{{document}}"),
        )
        .unwrap();
        compile_with_texlive(dir.path(), "slides.tex", None).unwrap();
        assert!(dir.path().join("slides.bcf").is_file());
        assert!(std::fs::read_to_string(dir.path().join("slides.blg"))
            .unwrap()
            .contains("Biber"));

        std::fs::write(
            &main,
            format!(
                "{preamble}\\begin{{document}}\\cite{{known}}\\printbibliography\\end{{document}}"
            ),
        )
        .unwrap();
        compile_with_texlive(dir.path(), "slides.tex", None).unwrap();
        assert!(std::fs::read_to_string(dir.path().join("slides.bbl"))
            .unwrap()
            .contains("Verified"));
        let log = std::fs::read_to_string(dir.path().join("slides.log")).unwrap();
        assert!(!log.contains("Citation 'known'"));

        // A stale .bcf must not override biblatex's explicit BibTeX backend.
        std::fs::write(
            &package,
            "\\RequirePackage[backend=bibtex,style=numeric]{biblatex}",
        )
        .unwrap();
        compile_with_texlive(dir.path(), "slides.tex", None).unwrap();
        assert!(!dir.path().join("slides.bcf").exists());
        assert!(std::fs::read_to_string(dir.path().join("slides.blg"))
            .unwrap()
            .contains("BibTeX"));
        assert!(std::fs::read_to_string(dir.path().join("slides.bbl"))
            .unwrap()
            .contains("Verified"));

        std::fs::write(
            &main,
            "\\documentclass{article}\n\\begin{document}No bibliography\\end{document}",
        )
        .unwrap();
        compile_with_texlive(dir.path(), "slides.tex", None).unwrap();
        assert_eq!(
            generated_bib_tool(dir.path(), "slides").unwrap(),
            BibTool::None
        );
    }

    // --- extract_error_lines ---

    #[test]
    fn test_compilation_failure_preserves_pdf_conversion_error() {
        let result = Err("xdvipdfmx: failed to load image".to_string());
        let log = "Output written on main.xdv (6 pages, 54328 bytes).";
        let message = compilation_failure("TeX Live/xelatex", &result, log);
        assert!(message.starts_with(
            "Compilation failed (TeX Live/xelatex)\n\nxdvipdfmx: failed to load image"
        ));
        assert!(message.contains("---- LaTeX log context ----\nOutput written"));
    }

    #[test]
    fn test_compilation_failure_missing_pdf_and_empty_diagnostics() {
        assert!(compilation_failure("TeX Live/xelatex", &Ok(()), "").ends_with("No PDF generated"));
        assert!(
            compilation_failure("TeX Live/xelatex", &Err(String::new()), "")
                .ends_with("Compiler process failed without diagnostic output")
        );
        let message = compilation_failure(
            "TeX Live/xelatex",
            &Err("engine failed".into()),
            "! Undefined control sequence.",
        );
        assert!(message.contains("engine failed"));
        assert!(message.contains("! Undefined control sequence."));
    }

    #[cfg(unix)]
    #[test]
    fn test_subprocess_failure_reports_status_and_both_streams() {
        use std::os::unix::process::ExitStatusExt;
        let mut output = std::process::Output {
            status: std::process::ExitStatus::from_raw(1 << 8),
            stdout: b"converter detail".to_vec(),
            stderr: b"font error".to_vec(),
        };
        let message = subprocess_failure(&output);
        assert!(message.contains("exit status: 1"));
        assert!(message.contains("font error"));
        assert!(message.contains("converter detail"));
        output.status = std::process::ExitStatus::from_raw(6);
        output.stdout.clear();
        output.stderr.clear();
        assert!(subprocess_failure(&output).contains("signal: 6"));
    }

    #[test]
    fn test_extract_error_lines_unicode_tail() {
        let log = format!("a{}", "界".repeat(200));
        let result = extract_error_lines(&log);
        assert!(log.ends_with(&result));
        assert!(result.len() <= 500);
        assert!(!result.is_empty());
    }

    #[test]
    fn test_extract_error_lines_empty_log() {
        assert_eq!(extract_error_lines(""), "");
    }

    #[test]
    fn test_extract_error_lines_no_pages() {
        let log = "Some preamble\nNo pages of output.\nSome trailing";
        let result = extract_error_lines(log);
        assert_eq!(
            result,
            "No pages of output. Add visible content to the document body."
        );
    }

    #[test]
    fn test_extract_error_lines_with_errors() {
        let log = "line 1\n! Undefined control sequence.\nline 3\n! Missing $ inserted.\nline 5";
        let result = extract_error_lines(log);
        assert!(result.contains("Undefined control sequence"));
        assert!(result.contains("Missing $ inserted"));
    }

    #[test]
    fn test_extract_error_lines_error_colon() {
        let log = "stuff\nLatex Error: Bad math environment\nmore stuff";
        let result = extract_error_lines(log);
        assert!(result.contains("Error:"));
    }

    #[test]
    fn test_extract_error_lines_no_errors_returns_tail() {
        let log = "a".repeat(1000);
        let result = extract_error_lines(&log);
        // Should return last 500 chars
        assert_eq!(result.len(), 500);
    }

    #[test]
    fn test_extract_error_lines_limits_to_10() {
        let mut log = String::new();
        for i in 0..20 {
            log.push_str(&format!("! Error number {}\n", i));
        }
        let result = extract_error_lines(&log);
        assert!(result.contains("---- Engine output ----"));
        let count = result.lines().count();
        assert!(count <= 120);
    }

    // --- persistent_build_dir ---

    #[test]
    fn test_persistent_build_dir() {
        let dir = persistent_build_dir("/Users/dev/my-project");
        assert_eq!(dir, PathBuf::from("/Users/dev/my-project/.prism/build"));
    }

    // --- parse_synctex_node ---

    #[test]
    fn test_parse_synctex_node_basic() {
        // Format: tag,line,column:h,v
        let node = parse_synctex_node("1,42,0:1000,2000", 1.0, 0.0, 0.0);
        assert!(node.is_some());
        let node = node.unwrap();
        assert_eq!(node.tag, 1);
        assert_eq!(node.line, 42);
        assert_eq!(node.h, 1000.0);
        assert_eq!(node.v, 2000.0);
    }

    #[test]
    fn test_parse_synctex_node_with_dimensions() {
        // Format: tag,line,column:h,v:W,H,D
        let node = parse_synctex_node("3,10,0:500,600:100,20,5", 1.0, 0.0, 0.0);
        assert!(node.is_some());
        let node = node.unwrap();
        assert_eq!(node.tag, 3);
        assert_eq!(node.line, 10);
    }

    #[test]
    fn test_parse_synctex_node_with_offset() {
        let node = parse_synctex_node("1,1,0:0,0", 1.0, 10.0, 20.0);
        let node = node.unwrap();
        assert_eq!(node.h, 10.0); // 0 * 1.0 + 10.0
        assert_eq!(node.v, 20.0); // 0 * 1.0 + 20.0
    }

    #[test]
    fn test_parse_synctex_node_invalid_missing_colon() {
        assert!(parse_synctex_node("1,1,0", 1.0, 0.0, 0.0).is_none());
    }

    #[test]
    fn test_parse_synctex_node_invalid_missing_comma() {
        assert!(parse_synctex_node("1:100,200", 1.0, 0.0, 0.0).is_none());
    }

    // --- parse_synctex_data ---

    #[test]
    fn synctex_header_preserves_input_paths_and_defaults_invalid_fields() {
        let mut lines = "Input:1:C:\\Research notes\\chapter.tex\nInput:2:./chapters/résultats.tex\nInput:bad:ignored.tex\nMagnification:2000\nUnit:65536\nX Offset:12\nY Offset:-8\nContent:\n{3".lines();
        let header = SynctexHeader::parse(&mut lines);
        assert_eq!(header.inputs[&1], r"C:\Research notes\chapter.tex");
        assert_eq!(header.inputs[&2], "./chapters/résultats.tex");
        assert_eq!(header.inputs.len(), 2);
        assert!((header.factor() - 2.0 * 72.0 / 72.27).abs() < 1e-12);
        assert_eq!((header.x_offset, header.y_offset), (12.0, -8.0));
        assert_eq!(lines.next(), Some("{3"));

        let mut lines = "Magnification:bad\nUnit:bad\nX Offset:bad\nY Offset:bad\nContent:".lines();
        let header = SynctexHeader::parse(&mut lines);
        assert_eq!((header.magnification, header.unit), (1000.0, 1.0));
        assert_eq!((header.x_offset, header.y_offset), (0.0, 0.0));
        assert!(header.inputs.is_empty());
    }

    #[test]
    fn synctex_navigation_preserves_scaling_offsets_and_input_scope() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("build with spaces");
        std::fs::create_dir_all(root.join("chapters")).unwrap();
        std::fs::write(root.join("chapters/results.tex"), "source").unwrap();
        let outside = dir.path().join("outside.tex");
        std::fs::write(&outside, "external source").unwrap();
        let data = format!("Input:1:./chapters/results.tex\nInput:2:{}\nInput:3:missing.tex\nMagnification:2000\nUnit:65536\nX Offset:200\nY Offset:-10\nContent:\n{{2\nh1,10:0,50:40,10,2\nh1,20:100,100:40,10,2\nh2,30:500,500:40,10,2\nh3,40:600,600:40,10,2\n}}2\nPostamble:\n", outside.display());
        let factor = 2.0 * 72.0 / 72.27;
        let boxes = forward_synctex(&data, &root);
        assert_eq!(boxes.len(), 2); // Missing/external inputs never enter the forward index.
        assert!(boxes
            .iter()
            .all(|b| b.file == "chapters/results.tex" && b.page == 2));
        assert_eq!(boxes[0].line, 10);
        assert!((boxes[0].x - 200.0 * factor).abs() < 1e-10);
        assert!((boxes[0].y - 30.0 * factor).abs() < 1e-10);
        assert!((boxes[0].w - 40.0 * factor).abs() < 1e-10);
        assert!((boxes[0].h - 12.0 * factor).abs() < 1e-10);
        // Reverse lookup uses the same scaled offsets as forward navigation.
        assert_eq!(
            parse_synctex_data(&data, 2, 200.0 * factor, 40.0 * factor),
            Some(("./chapters/results.tex".into(), 10, 0))
        );
        assert!(parse_synctex_data(&data, 1, 200.0, 50.0).is_none());
        // Absolute paths inside the build are accepted too, and normalized only
        // in the forward index (including canonical Windows path prefixes).
        let absolute = root.join("chapters/results.tex").canonicalize().unwrap();
        let data = data.replace("./chapters/results.tex", &absolute.to_string_lossy());
        assert_eq!(
            forward_synctex(&data, &root)[0].file,
            "chapters/results.tex"
        );
    }

    #[test]
    fn forward_synctex_retains_inputs_declared_inside_content() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("included.tex"), "source").unwrap();
        let data = "Magnification:1000\nUnit:65536\nContent:\n{1\nInput:2:./included.tex\nh2,15:50,100:40,10,2\n}1\nPostamble:\n";
        assert_eq!(parse_synctex_data(data, 1, 50.0, 100.0), Some(("./included.tex".into(), 15, 0)));
        let boxes = forward_synctex(data, dir.path());
        assert_eq!(boxes.len(), 1);
        assert_eq!(
            (boxes[0].file.as_str(), boxes[0].line),
            ("included.tex", 15)
        );
    }

    #[test]
    fn test_parse_synctex_data_basic() {
        let data = "\
SyncTeX Version:1
Input:1:./main.tex
Magnification:1000
Unit:1
X Offset:0
Y Offset:0
Content:
{1
h1,5,0:1000,2000:500,100,0
}1
Postamble:
";
        let result = parse_synctex_data(data, 1, 50.0, 50.0);
        assert!(result.is_some());
        let (file, line, _col) = result.unwrap();
        assert_eq!(file, "./main.tex");
        assert_eq!(line, 5);
    }

    #[test]
    fn test_parse_synctex_data_wrong_page() {
        let data = "\
Input:1:./main.tex
Magnification:1000
Unit:1
X Offset:0
Y Offset:0
Content:
{1
h1,5,0:1000,2000
}1
Postamble:
";
        // Looking for page 2 but data only has page 1
        let result = parse_synctex_data(data, 2, 50.0, 50.0);
        assert!(result.is_none());
    }

    #[test]
    fn test_parse_synctex_data_closest_node() {
        let data = "\
Input:1:./main.tex
Magnification:1000
Unit:1
X Offset:0
Y Offset:0
Content:
{1
h1,10,0:0,0
h1,20,0:100000000,100000000
}1
Postamble:
";
        // (0, 0) is closer to the first node
        let result = parse_synctex_data(data, 1, 0.0, 0.0);
        assert!(result.is_some());
        let (_, line, _) = result.unwrap();
        assert_eq!(line, 10);
    }

    #[test]
    fn test_parse_synctex_data_empty() {
        let result = parse_synctex_data("", 1, 0.0, 0.0);
        assert!(result.is_none());
    }

    // --- extract_error_lines additional edge cases ---

    #[test]
    fn test_extract_error_lines_mixed_error_formats() {
        let log = "preamble\n! LaTeX Error: File not found.\nl.42 \\input{missing}\nerror: compilation stopped";
        let result = extract_error_lines(log);
        assert!(result.contains("LaTeX Error"));
        assert!(result.contains("error: compilation stopped"));
    }

    #[test]
    fn test_extract_error_lines_short_log_no_errors() {
        let log = "This is a short log without errors";
        let result = extract_error_lines(log);
        // Short log (< 500 chars) returned as tail
        assert_eq!(result, log);
    }

    // --- parse_synctex_node additional edge cases ---

    #[test]
    fn test_parse_synctex_node_negative_coordinates() {
        let node = parse_synctex_node("1,1,0:-500,300", 1.0, 0.0, 0.0);
        assert!(node.is_some());
        let n = node.unwrap();
        assert_eq!(n.h, -500.0);
        assert_eq!(n.v, 300.0);
    }

    #[test]
    fn test_parse_synctex_node_factor_scaling() {
        // factor=2.0 should double the coordinates
        let node = parse_synctex_node("1,1,0:100,200", 2.0, 0.0, 0.0);
        let n = node.unwrap();
        assert_eq!(n.h, 200.0);
        assert_eq!(n.v, 400.0);
    }

    #[test]
    fn test_parse_synctex_node_zero_tag_and_line() {
        let node = parse_synctex_node("0,0,0:0,0", 1.0, 0.0, 0.0);
        let n = node.unwrap();
        assert_eq!(n.tag, 0);
        assert_eq!(n.line, 0);
    }

    // --- parse_synctex_data additional edge cases ---

    #[test]
    fn test_parse_synctex_data_multiple_inputs() {
        let data = "\
Input:1:./main.tex
Input:2:./chapter1.tex
Magnification:1000
Unit:1
X Offset:0
Y Offset:0
Content:
{1
h2,15,0:500,500
}1
Postamble:
";
        let result = parse_synctex_data(data, 1, 0.0, 0.0);
        assert!(result.is_some());
        let (file, line, _) = result.unwrap();
        assert_eq!(file, "./chapter1.tex");
        assert_eq!(line, 15);
    }

    #[test]
    fn test_parse_synctex_data_multiple_pages() {
        let data = "\
Input:1:./main.tex
Magnification:1000
Unit:1
X Offset:0
Y Offset:0
Content:
{1
h1,5,0:100,100
}1
{2
h1,25,0:200,200
}2
Postamble:
";
        let result = parse_synctex_data(data, 2, 200.0, 200.0);
        assert!(result.is_some());
        let (_, line, _) = result.unwrap();
        assert_eq!(line, 25);
    }

    // --- extract_error_lines: real errors take priority over "No pages of output" ---

    #[test]
    fn test_extract_error_lines_real_errors_over_no_pages() {
        let log = "Some preamble\n! LaTeX Error: File `missing.sty' not found.\nNo pages of output.\nMore stuff";
        let result = extract_error_lines(log);
        assert!(
            result.contains("LaTeX Error"),
            "real error should be shown, got: {}",
            result
        );
        assert!(
            !result.contains("Add visible content"),
            "No pages fallback should NOT appear"
        );
    }

    // --- has_real_errors ---

    #[test]
    fn test_has_real_errors_with_bang() {
        assert!(has_real_errors("ok\n! Undefined control sequence.\nmore"));
    }

    #[test]
    fn test_has_real_errors_with_error_colon() {
        assert!(has_real_errors("LaTeX Error: Bad math\nstuff"));
    }

    #[test]
    fn test_has_real_errors_none() {
        assert!(!has_real_errors("This is pdfTeX\nNo pages of output.\n"));
    }

    // --- detect_tex_engine ---

    #[test]
    fn test_detect_tex_engine_xelatex() {
        let content = "% !TEX program = xelatex\n\\documentclass{article}\n";
        assert_eq!(detect_tex_engine(content), Some(TexEngine::XeLaTeX));
    }

    #[test]
    fn test_detect_tex_engine_pdflatex() {
        let content = "% !TEX program = pdflatex\n\\documentclass{article}\n";
        assert_eq!(detect_tex_engine(content), Some(TexEngine::Latex));
    }

    #[test]
    fn test_detect_tex_engine_lualatex() {
        let content = "% !TEX program = lualatex\n\\documentclass{article}\n";
        assert_eq!(detect_tex_engine(content), Some(TexEngine::LuaLaTeX));
    }

    #[test]
    fn test_detect_tex_engine_none() {
        let content = "\\documentclass{article}\n\\begin{document}\nHello\n\\end{document}\n";
        assert_eq!(detect_tex_engine(content), None);
    }

    #[test]
    fn test_detect_tex_engine_case_insensitive() {
        let content = "% !TEX program = XeLaTeX\n";
        assert_eq!(detect_tex_engine(content), Some(TexEngine::XeLaTeX));
    }

    #[test]
    fn test_detect_tex_engine_no_spaces() {
        let content = "%!TEX program=xelatex\n";
        assert_eq!(detect_tex_engine(content), Some(TexEngine::XeLaTeX));
    }

    // --- persistent_build_dir edge case ---

    #[test]
    fn test_persistent_build_dir_trailing_slash() {
        let dir = persistent_build_dir("/project/");
        assert_eq!(dir, PathBuf::from("/project/.prism/build"));
    }

    // --- copy_dir_recursive integration tests ---

    #[test]
    fn test_copy_dir_recursive_nested() {
        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();

        // Create nested structure
        std::fs::create_dir_all(src.path().join("sub").join("deep")).unwrap();
        std::fs::write(src.path().join("top.tex"), "top").unwrap();
        std::fs::write(src.path().join("sub").join("mid.tex"), "mid").unwrap();
        std::fs::write(
            src.path().join("sub").join("deep").join("bottom.tex"),
            "bottom",
        )
        .unwrap();

        copy_dir_recursive(src.path(), dst.path()).unwrap();

        assert_eq!(
            std::fs::read_to_string(dst.path().join("top.tex")).unwrap(),
            "top"
        );
        assert_eq!(
            std::fs::read_to_string(dst.path().join("sub").join("mid.tex")).unwrap(),
            "mid"
        );
        assert_eq!(
            std::fs::read_to_string(dst.path().join("sub").join("deep").join("bottom.tex"))
                .unwrap(),
            "bottom"
        );
    }

    #[test]
    fn test_copy_dir_recursive_skips_hidden_dirs() {
        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();

        std::fs::create_dir_all(src.path().join(".git")).unwrap();
        std::fs::write(src.path().join(".git").join("config"), "secret").unwrap();
        std::fs::write(src.path().join("main.tex"), "doc").unwrap();

        copy_dir_recursive(src.path(), dst.path()).unwrap();

        assert!(dst.path().join("main.tex").exists());
        assert!(!dst.path().join(".git").exists(), ".git should be skipped");
    }

    #[test]
    fn test_copy_dir_recursive_empty_subdir() {
        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();

        std::fs::create_dir_all(src.path().join("empty_sub")).unwrap();
        std::fs::write(src.path().join("a.tex"), "a").unwrap();

        copy_dir_recursive(src.path(), dst.path()).unwrap();

        assert!(dst.path().join("empty_sub").exists());
        assert!(dst.path().join("empty_sub").is_dir());
    }

    // --- sync_source_files integration tests ---

    #[test]
    fn test_sync_source_files_copies_sources() {
        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();

        std::fs::write(src.path().join("main.tex"), "doc").unwrap();
        std::fs::write(src.path().join("refs.bib"), "bib").unwrap();
        std::fs::write(src.path().join("style.sty"), "sty").unwrap();

        sync_source_files(src.path(), dst.path()).unwrap();

        assert_eq!(
            std::fs::read_to_string(dst.path().join("main.tex")).unwrap(),
            "doc"
        );
        assert_eq!(
            std::fs::read_to_string(dst.path().join("refs.bib")).unwrap(),
            "bib"
        );
        assert_eq!(
            std::fs::read_to_string(dst.path().join("style.sty")).unwrap(),
            "sty"
        );
    }

    #[test]
    fn test_sync_source_files_skips_artifacts() {
        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();

        std::fs::write(src.path().join("main.tex"), "doc").unwrap();
        std::fs::write(src.path().join("main.aux"), "aux").unwrap();
        std::fs::write(src.path().join("main.log"), "log").unwrap();
        std::fs::write(src.path().join("main.synctex.gz"), "sync").unwrap();

        sync_source_files(src.path(), dst.path()).unwrap();

        assert!(dst.path().join("main.tex").exists());
        assert!(!dst.path().join("main.aux").exists());
        assert!(!dst.path().join("main.log").exists());
        assert!(!dst.path().join("main.synctex.gz").exists());
    }

    #[test]
    fn test_sync_source_files_recursive_and_skips_hidden() {
        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();

        std::fs::create_dir_all(src.path().join("chapters")).unwrap();
        std::fs::create_dir_all(src.path().join(".claudeprism")).unwrap();
        std::fs::write(src.path().join("chapters").join("ch1.tex"), "ch1").unwrap();
        std::fs::write(src.path().join("chapters").join("ch1.aux"), "aux").unwrap();
        std::fs::write(src.path().join(".claudeprism").join("data"), "data").unwrap();

        sync_source_files(src.path(), dst.path()).unwrap();

        assert_eq!(
            std::fs::read_to_string(dst.path().join("chapters").join("ch1.tex")).unwrap(),
            "ch1"
        );
        assert!(!dst.path().join("chapters").join("ch1.aux").exists());
        assert!(!dst.path().join(".claudeprism").exists());
    }

    // --- sync_source_files copies figure PDFs ---

    #[test]
    fn test_sync_source_files_copies_figure_pdfs() {
        // .pdf files (e.g. figures) must be synced — they are NOT artifacts.
        // The output PDF is managed by compile_latex (explicit remove_file).
        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();

        std::fs::create_dir_all(src.path().join("figures")).unwrap();
        std::fs::write(src.path().join("main.tex"), "doc").unwrap();
        std::fs::write(src.path().join("figures").join("chart.pdf"), "pdf figure").unwrap();

        sync_source_files(src.path(), dst.path()).unwrap();

        assert!(dst.path().join("main.tex").exists());
        assert_eq!(
            std::fs::read_to_string(dst.path().join("figures").join("chart.pdf")).unwrap(),
            "pdf figure"
        );
    }

    #[test]
    fn test_sync_source_files_overwrites_changed_tex_content() {
        // Regression: when a user empties a file, sync must overwrite
        // the old content in the build dir with the empty content.
        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();

        // Old content in build dir
        std::fs::write(dst.path().join("main.tex"), "old content").unwrap();
        // User emptied the file
        std::fs::write(src.path().join("main.tex"), "").unwrap();

        sync_source_files(src.path(), dst.path()).unwrap();

        assert_eq!(
            std::fs::read_to_string(dst.path().join("main.tex")).unwrap(),
            ""
        );
    }

    // --- persistent_build_dir ---

    #[test]
    fn test_stale_pdf_removal_pattern() {
        // Simulates the pattern used in compile_latex: remove stale PDF
        // before compilation so a failed compile doesn't return old results.
        let build_dir = tempfile::tempdir().unwrap();
        let pdf_path = build_dir.path().join("document.pdf");

        // Simulate previous successful build left a PDF
        std::fs::write(&pdf_path, "old pdf data").unwrap();
        assert!(pdf_path.exists());

        // This is what compile_latex does before running the compiler
        let _ = std::fs::remove_file(&pdf_path);
        assert!(!pdf_path.exists());

        // If compilation fails, pdf_path.exists() is false → error returned
    }

    #[test]
    fn test_stale_pdf_removal_no_existing_file() {
        // remove_file on a non-existent path should not panic (we use let _ =)
        let build_dir = tempfile::tempdir().unwrap();
        let pdf_path = build_dir.path().join("document.pdf");

        assert!(!pdf_path.exists());
        let result = std::fs::remove_file(&pdf_path);
        // It's an error but we ignore it with let _ =
        assert!(result.is_err());
    }
}

#[cfg(test)]
mod existing_pdf_tests {
    use super::*;
    #[test]
    fn loads_persistent_build_without_compiling() {
        let d = tempfile::tempdir().unwrap();
        let build = d.path().join(".prism/build");
        std::fs::create_dir_all(&build).unwrap();
        std::fs::write(build.join("main.pdf"), b"%PDF-1.7 cached").unwrap();
        let (_, bytes) = find_existing_pdf(d.path(), "main.tex").unwrap().unwrap();
        assert_eq!(bytes, b"%PDF-1.7 cached");
    }
    #[test]
    fn loads_pdf_beside_nested_source_and_ignores_unrelated_pdfs() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("paper")).unwrap();
        std::fs::write(d.path().join("paper/article.pdf"), b"%PDF-1.7 external").unwrap();
        assert!(find_existing_pdf(d.path(), "main.tex").unwrap().is_none());
        assert!(find_existing_pdf(d.path(), "paper/article.tex")
            .unwrap()
            .is_some());
    }
    #[test]
    fn prefers_the_newer_matching_pdf() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join(".prism/build")).unwrap();
        let cached = d.path().join(".prism/build/main.pdf");
        std::fs::write(&cached, b"%PDF-1.7 older").unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&cached)
            .unwrap()
            .set_modified(std::time::SystemTime::UNIX_EPOCH)
            .unwrap();
        std::fs::write(d.path().join("main.pdf"), b"%PDF-1.7 newer").unwrap();
        assert_eq!(
            find_existing_pdf(d.path(), "main.tex").unwrap().unwrap().1,
            b"%PDF-1.7 newer"
        );
    }
    #[test]
    fn skips_invalid_cached_pdf_and_falls_back_to_project_pdf() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join(".prism/build")).unwrap();
        std::fs::write(d.path().join(".prism/build/main.pdf"), b"").unwrap();
        assert!(find_existing_pdf(d.path(), "main.tex").unwrap().is_none());
        std::fs::write(d.path().join("main.pdf"), b"%PDF-1.7 valid").unwrap();
        assert!(find_existing_pdf(d.path(), "main.tex").unwrap().is_some());
    }
}

#[cfg(all(test, unix))]
mod preview_process_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    fn sleeper(dir: &Path) -> PathBuf {
        let program = dir.join("compiler");
        std::fs::write(
            &program,
            "#!/bin/sh\necho $$ > compiler.pid\nexec sleep 30\n",
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        program
    }
    fn assert_reaped(dir: &Path) {
        let pid = std::fs::read_to_string(dir.join("compiler.pid")).unwrap();
        assert!(!std::process::Command::new("kill")
            .args(["-0", pid.trim()])
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap()
            .success());
    }
    #[tokio::test]
    async fn preview_timeout_kills_and_reaps_the_compiler() {
        let dir = tempfile::tempdir().unwrap();
        let program = sleeper(dir.path());
        let (_send, cancel) = tokio::sync::watch::channel(false);
        let result = run_preview_program(
            &program,
            &[],
            dir.path(),
            cancel,
            tokio::time::Instant::now() + std::time::Duration::from_millis(100),
        )
        .await;
        assert!(result.unwrap_err().contains("timed out"));
        assert_reaped(dir.path());
    }
    #[tokio::test]
    async fn preview_shutdown_kills_and_reaps_the_compiler() {
        let dir = tempfile::tempdir().unwrap();
        let program = sleeper(dir.path());
        let (send, cancel) = tokio::sync::watch::channel(false);
        let path = dir.path().to_path_buf();
        let task = tokio::spawn(async move {
            run_preview_program(
                &program,
                &[],
                &path,
                cancel,
                tokio::time::Instant::now() + std::time::Duration::from_secs(60),
            )
            .await
        });
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            while !dir.path().join("compiler.pid").exists() {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        send.send_replace(true);
        let result = tokio::time::timeout(std::time::Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap();
        assert!(result.unwrap_err().contains("shutting down"));
        assert_reaped(dir.path());
    }
}

/// Forward source index, in PDF points. Only horizontal boxes are candidates:
/// enclosing vertical/page boxes would misleadingly highlight entire pages.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct SourceBox {
    pub file: String,
    pub line: u32,
    pub page: u32,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}
pub(crate) fn forward_synctex(data: &str, root: &Path) -> Vec<SourceBox> {
    let mut header = SynctexHeader::default();
    let mut inputs = HashMap::new();
    // Canonicalize while the immutable build directory still exists.
    let root = root.canonicalize().ok();
    let mut page = 0;
    let mut boxes = Vec::new();
    let mut seen = HashSet::new();
    let mut horizontal: Vec<Option<SourceBox>> = Vec::new();
    for line in data.lines().map(str::trim) {
        if let Some(tag) = header.read_line(line) {
            if let (Some(root), Some(path)) = (&root, header.inputs.get(&tag)) {
                // Path::join handles absolute inputs, including Windows prefixes.
                if let Ok(absolute) = root.join(path).canonicalize() {
                    if let Ok(relative) = absolute.strip_prefix(root) {
                        inputs.insert(tag, relative.to_string_lossy().replace('\\', "/"));
                    }
                }
            }
        } else if let Some(v) = line.strip_prefix('{') {
            page = v.parse().unwrap_or(0);
        } else if line.starts_with('}') || line.starts_with("Postamble:") {
            page = 0;
        } else if line.starts_with(')') {
            horizontal.pop();
        } else if page > 0 && line.starts_with(['x', 'g', 'k', '$']) {
            let factor = header.factor();
            if let Some(n) = parse_synctex_node(
                &line[1..],
                factor,
                header.x_offset * factor,
                header.y_offset * factor,
            ) {
                if let (Some(file), Some(Some(parent))) = (inputs.get(&n.tag), horizontal.last()) {
                    let mut region = parent.clone();
                    region.file = file.clone();
                    region.line = n.line;
                    if seen.insert((
                        region.file.clone(),
                        region.line,
                        region.page,
                        region.x.to_bits(),
                        region.y.to_bits(),
                    )) {
                        boxes.push(region);
                    }
                }
            }
        } else if page > 0 && (line.starts_with('(') || line.starts_with('h')) {
            if line.starts_with('(') {
                horizontal.push(None);
            }
            let factor = header.factor();
            if let Some(n) = parse_synctex_node(
                &line[1..],
                factor,
                header.x_offset * factor,
                header.y_offset * factor,
            ) {
                let dimensions: Vec<f64> = line
                    .split(':')
                    .nth(2)
                    .unwrap_or("")
                    .split(',')
                    .filter_map(|v| v.parse::<f64>().ok())
                    .map(|v| v * factor)
                    .collect();
                if let (Some(file), [w, h, d]) = (inputs.get(&n.tag), dimensions.as_slice()) {
                    if *w > 0.0 && h + d > 0.0 {
                        let region = SourceBox {
                            file: file.clone(),
                            line: n.line,
                            page,
                            x: n.h,
                            y: n.v - h,
                            w: *w,
                            h: h + d,
                        };
                        if line.starts_with('(') {
                            if let Some(parent) = horizontal.last_mut() {
                                *parent = Some(region.clone());
                            }
                        }
                        seen.insert((
                            region.file.clone(),
                            region.line,
                            region.page,
                            region.x.to_bits(),
                            region.y.to_bits(),
                        ));
                        boxes.push(region);
                    }
                }
            }
        }
    }
    boxes
}

#[cfg(test)]
mod outline_navigation_tests {
    use super::*;
    #[tokio::test]
    #[ignore = "requires local TeX Live"]
    async fn real_compiled_section_in_included_file() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("main.tex"), "\\documentclass{article}\n\\begin{document}\n\\section{First}\nFirst page.\n\\newpage\n\\input{chapter}\n\\end{document}\n").unwrap();
        std::fs::write(
            root.join("chapter.tex"),
            "\\section{Results}\nSecond page.\n",
        )
        .unwrap();
        let bytes = compile_latex(
            &LatexCompilerState::default(),
            root.to_str().unwrap().into(),
            "main.tex".into(),
        )
        .await
        .unwrap();
        let found = synctex_view(
            root.to_str().unwrap(),
            "main.tex",
            "chapter.tex",
            1,
            "\\section{Results}",
            &crate::projects::revision(&bytes),
        )
        .unwrap()
        .unwrap();
        assert_eq!(found.page, 2);
        assert!(found.y > 0.0 && found.y < 400.0);
        let reverse = synctex_edit_source(root.to_str().unwrap(), "main.tex", &crate::projects::revision(&bytes), found.page, found.x + found.w / 2.0, found.y + found.h / 2.0, None).unwrap().unwrap();
        assert_eq!(reverse.file, "chapter.tex");
        assert_eq!(reverse.source_revision, crate::projects::revision(&std::fs::read(root.join("chapter.tex")).unwrap()));
    }
    #[test]
    fn locates_included_heading_and_rejects_stale_pdf_or_source() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let work = root.join(".prism/build");
        std::fs::create_dir_all(work.join("chapters")).unwrap();
        std::fs::create_dir_all(root.join("chapters")).unwrap();
        std::fs::write(root.join("main.tex"), "\\input{chapters/results}").unwrap();
        for path in [
            root.join("chapters/results.tex"),
            work.join("chapters/results.tex"),
        ] {
            std::fs::write(path, "\\section{Results}\nContent").unwrap();
        }
        let bytes = b"%PDF-test";
        std::fs::write(work.join("main.pdf"), bytes).unwrap();
        std::fs::write(work.join("main.synctex"), "Input:1:./chapters/results.tex\nMagnification:1000\nUnit:65536\nContent:\n{3\n(1,1:50,120:100,12,0\n)\n}3\n").unwrap();
        let revision = crate::projects::revision(bytes);
        let locate = |heading: &str, hash: &str| {
            synctex_view(
                root.to_str().unwrap(),
                "main.tex",
                "chapters/results.tex",
                1,
                heading,
                hash,
            )
            .unwrap()
        };
        let found = locate("\\section{Results}", &revision).unwrap();
        assert_eq!(found.page, 3);
        assert!(found.y > 100.0);
        assert!(locate("\\section{Other}", &revision).is_none());
        assert!(locate("\\section{Results}", "old-pdf").is_none());
        // Unsaved insertions in the editor must not invalidate the compiled heading.
        let moved = synctex_view(
            root.to_str().unwrap(),
            "main.tex",
            "chapters/results.tex",
            20,
            "\\section{Results}",
            &revision,
        )
        .unwrap()
        .unwrap();
        assert_eq!(moved.page, 3);
        // An unrelated newer PDF beside the source must not mask the displayed build.
        std::fs::write(root.join("main.pdf"), b"%PDF-newer-external").unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(root.join("main.pdf"))
            .unwrap()
            .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(60))
            .unwrap();
        assert_eq!(locate("\\section{Results}", &revision).unwrap().page, 3);
        std::fs::write(
            work.join("chapters/results.tex"),
            "% comment\n\\section{Results}\nContent",
        )
        .unwrap();
        let nearby = synctex_view(
            root.to_str().unwrap(),
            "main.tex",
            "chapters/results.tex",
            2,
            "\\section{Results}",
            &revision,
        )
        .unwrap()
        .unwrap();
        assert_eq!(nearby.page, 3);

        std::fs::write(
            work.join("chapters/results.tex"),
            "% comment\n\\section{Results}\n\\section{Results}\n",
        )
        .unwrap();
        assert!(synctex_view(
            root.to_str().unwrap(),
            "main.tex",
            "chapters/results.tex",
            20,
            "\\section{Results}",
            &revision
        )
        .unwrap()
        .is_none());
        #[cfg(unix)]
        {
            // Exercise the canonical/noncanonical root mismatch on Unix too.
            let alias = root.join("project-alias");
            std::os::unix::fs::symlink(root, &alias).unwrap();
            assert!(synctex_view(alias.to_str().unwrap(), "main.tex",
                "chapters/results.tex", 20, "\\section{Results}", &revision).unwrap().is_none());
        }
        std::fs::remove_file(work.join("main.synctex")).unwrap();
        assert!(locate("\\section{Results}", &revision).is_none());
    }
}

fn match_source_line(current: &str, captured: &str, line: u32) -> Option<u32> {
    let lines: Vec<_> = current.lines().collect();
    let index = line.checked_sub(1)? as usize;
    lines.get(index)?;
    if current == captured { return Some(line); }
    if lines[index].trim().is_empty() { return None; }
    let start = index.saturating_sub(2);
    let end = (index + 3).min(lines.len());
    let expected = &lines[start..end];
    let built: Vec<_> = captured.lines().collect();
    let mut matches = built.windows(expected.len()).enumerate().filter(|(_, chunk)| *chunk == expected);
    match (matches.next(), matches.next()) {
        (Some((at, _)), None) => Some((at + index - start + 1) as u32),
        _ => None,
    }
}

#[cfg(test)]
mod editor_source_matching_tests {
    use super::match_source_line;
    #[test]
    fn matches_only_unchanged_unique_neighborhoods() {
        let text = "a\nb\nc\nd\ne";
        assert_eq!(match_source_line(text, text, 3), Some(3));
        assert_eq!(match_source_line(text, &format!("intro\n{text}"), 3), Some(4));
        assert_eq!(match_source_line(text, &format!("{text}\n{text}"), 3), None);
        assert_eq!(match_source_line(text, "a\nb\nchanged\nd\ne", 3), None);
        assert_eq!(match_source_line("\n", "\n", 1), Some(1));
    }
}

#[cfg(test)]
mod compilation_admission_tests {
    use super::*;
    #[tokio::test]
    async fn main_build_waits_for_capacity_instead_of_reporting_server_busy() {
        let state = LatexCompilerState::default();
        let occupied = state
            .semaphore
            .clone()
            .acquire_many_owned(MAX_CONCURRENT as u32)
            .await
            .unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp
            .path()
            .join("missing-project")
            .to_string_lossy()
            .into_owned();
        let mut task = tokio::spawn(async move {
            compile_latex_policy(&state, project, "main.tex".into(), true).await
        });
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(50), &mut task)
                .await
                .is_err()
        );
        drop(occupied);
        let error = task.await.unwrap().unwrap_err();
        assert!(
            error.contains("No .tex file found"),
            "Unexpected result after admission: {error}"
        );
    }
    #[tokio::test]
    async fn shutdown_releases_queued_preview_without_spawning_tex() {
        let state = LatexCompilerState::default();
        let _occupied = state
            .semaphore
            .clone()
            .acquire_many_owned(MAX_CONCURRENT as u32)
            .await
            .unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let (send, cancel) = tokio::sync::watch::channel(false);
        let work = tmp.path().to_owned();
        let task =
            tokio::spawn(
                async move { compile_preview(&state, &work, "main.tex", "", cancel).await },
            );
        send.send_replace(true);
        let error = tokio::time::timeout(std::time::Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err();
        assert!(error.contains("shutting down"));
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 0);
    }
}

#[cfg(test)]
mod inverse_navigation_tests {
    use super::*;
    #[test]
    fn inverse_uses_displayed_pdf_and_its_captured_source() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let work = root.join(".prism/accepted/fixture");
        std::fs::create_dir_all(work.join("chapters")).unwrap();
        std::fs::create_dir_all(root.join(".prism/build")).unwrap();
        let pdf = b"%PDF-displayed";
        std::fs::write(work.join("slides.pdf"), pdf).unwrap();
        let captured = b"first\nsecond\nthird";
        std::fs::write(work.join("chapters/included.tex"), captured).unwrap();
        let outside = dir.path().join("external.sty");
        std::fs::write(&outside, "external").unwrap();
        let input = work.join("chapters/included.tex");
        std::fs::write(work.join("slides.synctex"), format!("Input:2:{}\nUnit:65536\nContent:\n{{2\nInput:3:{}\nh2,999:50,100:60,10,0\nh3,3:52,100:60,10,0\n}}2\n", outside.display(), input.display())).unwrap();
        let relative = ".prism/accepted/fixture/slides.pdf";
        crate::projects::save_json(&root.join(format!(".prism/accepted-{}.json", crate::projects::revision(b"slides.tex"))), &relative).unwrap();
        // Another compilation/root is newer, but its mapping must never be used.
        let cached = root.join(".prism/build/other.pdf");
        std::fs::write(&cached, b"%PDF-other").unwrap();
        let revision = crate::projects::revision(pdf);
        let locate = |hash: &str| synctex_edit_source(root.to_str().unwrap(), "slides.tex", hash, 2, 50.0, 100.0, Some(&cached)).unwrap();
        let result = locate(&revision).unwrap();
        assert_eq!(result.file, "chapters/included.tex");
        assert_eq!(result.line, 3);
        assert_eq!(result.source_revision, crate::projects::revision(captured));
        assert!(locate("missing-revision").is_none());
        assert!(synctex_edit_source(root.to_str().unwrap(), "other.tex", &revision, 2, 50.0, 100.0, None).unwrap().is_none());
        // Capture hashes remain tied to the build, even when live source changes.
        std::fs::create_dir_all(root.join("chapters")).unwrap();
        std::fs::write(root.join("chapters/included.tex"), "changed source").unwrap();
        assert_eq!(locate(&revision).unwrap().source_revision, crate::projects::revision(captured));
    }
}
