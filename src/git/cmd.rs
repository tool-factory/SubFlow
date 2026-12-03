use crate::git::{GitError, LogLine, LogStream, ShellMode};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::Duration;

#[cfg(unix)]
use std::os::unix::process::CommandExt;
#[cfg(windows)]
use std::os::windows::process::CommandExt;

static GIT_EXECUTABLE: OnceLock<PathBuf> = OnceLock::new();
static GIT_BASH: OnceLock<PathBuf> = OnceLock::new();
static POWERSHELL: OnceLock<PathBuf> = OnceLock::new();

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;

#[derive(Debug, Clone)]
pub struct CmdOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
}

impl CmdOutput {
    pub fn success(&self) -> bool {
        self.exit_code == Some(0)
    }
}

/// Apply platform-specific flags so spawning git/shells from a GUI never flashes console windows.
pub fn configure_command(cmd: &mut Command) {
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    cmd.env("GCM_INTERACTIVE", "auto");
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
}

/// Resolve the `git` binary path, falling back to common Windows install locations if not on PATH.
/// Successful lookups are cached process-wide; failures are not cached so transient issues can recover.
pub fn find_git_executable() -> Result<PathBuf, GitError> {
    if let Some(cached) = GIT_EXECUTABLE.get() {
        return Ok(cached.clone());
    }
    let resolved = resolve_git_executable()?;
    let _ = GIT_EXECUTABLE.set(resolved.clone());
    Ok(resolved)
}

fn resolve_git_executable() -> Result<PathBuf, GitError> {
    // Try PATH first
    if let Ok(status) = {
        let mut c = Command::new("git");
        configure_command(&mut c);
        c.arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
    } && status.success()
    {
        return Ok(PathBuf::from("git"));
    }

    #[cfg(windows)]
    {
        let mut candidates = vec![
            PathBuf::from(r"C:\Program Files\Git\cmd\git.exe"),
            PathBuf::from(r"C:\Program Files (x86)\Git\cmd\git.exe"),
        ];
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let local_path = PathBuf::from(&local);
            candidates.push(local_path.join(r"Programs\Git\cmd\git.exe"));
            candidates.push(local_path.join(r"Microsoft\WinGet\Links\git.exe"));
            let winget_pkgs = local_path.join(r"Microsoft\WinGet\Packages");
            if let Ok(entries) = std::fs::read_dir(&winget_pkgs) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().to_lowercase();
                    if name.starts_with("git.") {
                        candidates.push(entry.path().join(r"cmd\git.exe"));
                    }
                }
            }
        }
        for path in candidates {
            if path.is_file() {
                return Ok(path);
            }
        }
    }

    Err(GitError::GitNotFound)
}

/// Locate a POSIX shell (`sh.exe` / `bash.exe` from Git for Windows, or `/bin/sh` on Unix).
pub fn find_git_bash() -> PathBuf {
    GIT_BASH.get_or_init(resolve_git_bash).clone()
}

fn resolve_git_bash() -> PathBuf {
    #[cfg(windows)]
    {
        // Ask git where its exec-path is, then walk up to find bin/sh.exe or usr/bin/sh.exe
        if let Ok(git_bin) = find_git_executable() {
            let mut c = Command::new(&git_bin);
            configure_command(&mut c);
            if let Ok(out) = c.arg("--exec-path").output()
                && out.status.success()
            {
                let exec_path = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
                for ancestor in exec_path.ancestors().take(5) {
                    let usr_sh = ancestor.join("usr").join("bin").join("sh.exe");
                    if usr_sh.is_file() {
                        return usr_sh;
                    }
                    let bin_sh = ancestor.join("bin").join("sh.exe");
                    if bin_sh.is_file() {
                        return bin_sh;
                    }
                }
            }
        }
        let fallbacks = [
            r"C:\Program Files\Git\usr\bin\sh.exe",
            r"C:\Program Files\Git\bin\sh.exe",
            r"C:\Program Files (x86)\Git\usr\bin\sh.exe",
        ];
        for f in fallbacks {
            let p = PathBuf::from(f);
            if p.is_file() {
                return p;
            }
        }
        PathBuf::from("sh")
    }
    #[cfg(not(windows))]
    {
        PathBuf::from("/bin/sh")
    }
}

/// Locate `pwsh` (PowerShell 7+) or fall back to Windows `powershell.exe`.
pub fn find_powershell() -> PathBuf {
    POWERSHELL.get_or_init(resolve_powershell).clone()
}

fn resolve_powershell() -> PathBuf {
    let mut probe = Command::new("pwsh");
    configure_command(&mut probe);
    if probe
        .arg("-Version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
    {
        return PathBuf::from("pwsh");
    }
    #[cfg(windows)]
    {
        PathBuf::from("powershell.exe")
    }
    #[cfg(not(windows))]
    {
        PathBuf::from("pwsh")
    }
}

/// Execute a git command synchronously and return its captured output.
pub fn run_git<I, S>(cwd: &Path, args: I) -> Result<CmdOutput, GitError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    run_git_inner(cwd, args, false)
}

/// Execute a read-only git command with `GIT_OPTIONAL_LOCKS=0` so background probes
/// (e.g. `git status`, `git diff`, `git log`) never touch `.git/index` or self-trigger watchers.
pub fn run_git_readonly<I, S>(cwd: &Path, args: I) -> Result<CmdOutput, GitError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    run_git_inner(cwd, args, true)
}

fn run_git_inner<I, S>(cwd: &Path, args: I, readonly: bool) -> Result<CmdOutput, GitError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    let git_bin = find_git_executable()?;
    let mut cmd = Command::new(git_bin);
    configure_command(&mut cmd);
    if readonly {
        cmd.env("GIT_OPTIONAL_LOCKS", "0");
    }
    cmd.current_dir(cwd).args(args);

    let output = cmd.output()?;
    Ok(CmdOutput {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        exit_code: output.status.code(),
    })
}

/// Execute a git command and convert non-zero exit status into `GitError::CommandFailed`.
pub fn run_git_checked<I, S>(cwd: &Path, args: I) -> Result<String, GitError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    check_cmd_output(run_git(cwd, args)?)
}

/// Execute a git command with extra environment overrides and return raw `std::process::Output`
/// without failing on non-zero exit status (useful for commands like `git rebase -i` stopping on
/// conflict/edit or `git config --get` returning exit code `1` when unset).
pub fn run_git_with_env_raw<I, S>(
    cwd: &Path,
    args: I,
    envs: &[(&str, &str)],
) -> Result<std::process::Output, GitError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    let git_bin = find_git_executable()?;
    let mut cmd = Command::new(git_bin);
    configure_command(&mut cmd);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.current_dir(cwd).args(args);
    Ok(cmd.output()?)
}

/// Execute a git command with extra environment overrides and convert non-zero exit into `GitError::CommandFailed`.
pub fn run_git_with_env_checked<I, S>(
    cwd: &Path,
    args: I,
    envs: &[(&str, &str)],
) -> Result<String, GitError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    let output = run_git_with_env_raw(cwd, args, envs)?;
    check_cmd_output(CmdOutput {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        exit_code: output.status.code(),
    })
}

/// Execute a read-only git command (`GIT_OPTIONAL_LOCKS=0`) and convert non-zero exit into `GitError::CommandFailed`.
pub fn run_git_readonly_checked<I, S>(cwd: &Path, args: I) -> Result<String, GitError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    check_cmd_output(run_git_readonly(cwd, args)?)
}

/// Execute a read-only git command (`GIT_OPTIONAL_LOCKS=0`) and return raw `stdout` bytes
/// verbatim (preserving CRLF and binary NUL bytes without lossy UTF-8 decoding).
pub fn run_git_readonly_bytes<I, S>(cwd: &Path, args: I) -> Result<Vec<u8>, GitError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    let git_bin = find_git_executable()?;
    let mut cmd = Command::new(git_bin);
    configure_command(&mut cmd);
    cmd.env("GIT_OPTIONAL_LOCKS", "0")
        .current_dir(cwd)
        .args(args);

    let output = cmd.output()?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let msg = if stderr.is_empty() {
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        } else {
            stderr
        };
        Err(GitError::CommandFailed {
            code: output.status.code(),
            stderr: msg,
        })
    }
}

/// Execute a git command while piping raw `stdin_bytes` on a dedicated writer thread so large
/// (>64 KB) patches never deadlock Windows pipe buffers.
pub fn run_git_with_stdin_bytes<I, S>(
    cwd: &Path,
    args: I,
    stdin_bytes: &[u8],
) -> Result<CmdOutput, GitError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    use std::io::Write;

    let git_bin = find_git_executable()?;
    let mut cmd = Command::new(git_bin);
    configure_command(&mut cmd);
    cmd.current_dir(cwd)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn()?;
    let payload = stdin_bytes.to_vec();
    let writer = child.stdin.take().map(|mut stdin| {
        thread::spawn(move || {
            let _ = stdin.write_all(&payload);
            let _ = stdin.flush();
            drop(stdin);
        })
    });

    let output = child.wait_with_output()?;
    if let Some(h) = writer {
        let _ = h.join();
    }

    Ok(CmdOutput {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        exit_code: output.status.code(),
    })
}

/// Execute a git command with raw `stdin_bytes` and convert non-zero exit into `GitError::CommandFailed`.
pub fn run_git_with_stdin_checked<I, S>(
    cwd: &Path,
    args: I,
    stdin_bytes: &[u8],
) -> Result<String, GitError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    check_cmd_output(run_git_with_stdin_bytes(cwd, args, stdin_bytes)?)
}

fn check_cmd_output(out: CmdOutput) -> Result<String, GitError> {
    if out.success() {
        Ok(out.stdout)
    } else {
        let msg = if out.stderr.trim().is_empty() {
            out.stdout.trim().to_string()
        } else {
            out.stderr.trim().to_string()
        };
        Err(GitError::CommandFailed {
            code: out.exit_code,
            stderr: msg,
        })
    }
}

/// Normalize path separators on Windows (`/` → `\`) for native OS APIs (`explorer.exe`, `wt.exe`, etc.).
pub fn normalize_windows_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let s = path.to_string_lossy().replace('/', "\\");
        PathBuf::from(s)
    }
    #[cfg(not(windows))]
    {
        path.to_path_buf()
    }
}

/// Validate a Git ref/branch/tag/remote/stash argument against empty values and CLI flag injection (`-`).
pub fn validate_ref_arg<'a>(val: &'a str, label: &str) -> Result<&'a str, GitError> {
    let trimmed = val.trim();
    if trimmed.is_empty() {
        return Err(GitError::InvalidCommand(format!("{label} cannot be empty")));
    }
    if trimmed.starts_with('-') {
        return Err(GitError::InvalidCommand(format!(
            "{label} cannot start with '-': '{trimmed}'"
        )));
    }
    if trimmed.contains('\0') || trimmed.contains('\r') || trimmed.contains('\n') {
        return Err(GitError::InvalidCommand(format!(
            "{label} contains invalid control characters"
        )));
    }
    Ok(trimmed)
}

/// Validate a single destination folder name (no `.`, `..`, path separators, or drive prefixes).
pub fn validate_single_folder_name<'a>(val: &'a str, label: &str) -> Result<&'a str, GitError> {
    let trimmed = val.trim();
    if trimmed.is_empty() {
        return Err(GitError::InvalidCommand(format!("{label} cannot be empty")));
    }
    if trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains('\0') {
        return Err(GitError::InvalidCommand(format!(
            "{label} must be a single folder name without path separators: '{trimmed}'"
        )));
    }
    let mut comps = Path::new(trimmed).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => Ok(trimmed),
        _ => Err(GitError::InvalidCommand(format!(
            "{label} must be a valid single folder name: '{trimmed}'"
        ))),
    }
}

/// Normalize and validate a repository-relative subpath (forward slashes, no leading `./`,
/// no trailing `/`, no absolute/drive prefix, and no `..` traversal components).
pub fn validate_relative_subpath(val: &str, label: &str) -> Result<String, GitError> {
    let replaced = val.trim().replace('\\', "/");
    if replaced.is_empty() {
        return Err(GitError::InvalidCommand(format!("{label} cannot be empty")));
    }
    if replaced.contains('\0') {
        return Err(GitError::InvalidCommand(format!(
            "{label} contains invalid NUL byte"
        )));
    }

    let mut parts: Vec<String> = Vec::new();
    for comp in Path::new(&replaced).components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_string_lossy();
                if !s.is_empty() {
                    parts.push(s.into_owned());
                }
            }
            Component::CurDir => {}
            Component::ParentDir => {
                return Err(GitError::InvalidCommand(format!(
                    "{label} cannot contain '..' path traversal: '{val}'"
                )));
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(GitError::InvalidCommand(format!(
                    "{label} must be a relative path inside the repository: '{val}'"
                )));
            }
        }
    }

    if parts.is_empty() {
        return Err(GitError::InvalidCommand(format!(
            "{label} cannot resolve to repository root: '{val}'"
        )));
    }
    Ok(parts.join("/"))
}

/// Force-remove a file, symlink (including dangling symlinks), or directory tree even when
/// Windows read-only attributes (e.g. `.git/objects` packfiles) are set.
pub fn remove_path_force(path: &Path) -> std::io::Result<()> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };

    if meta.file_type().is_symlink() {
        return retry_fs_op(|| match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => match std::fs::remove_dir(path) {
                Ok(()) => Ok(()),
                Err(e2) if e2.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e2) => Err(e2),
            },
        });
    }

    if meta.is_dir() {
        clear_readonly_attr(path);
        if let Ok(entries) = std::fs::read_dir(path) {
            for entry in entries.flatten() {
                remove_path_force(&entry.path())?;
            }
        }
        return retry_fs_op(|| {
            clear_readonly_attr(path);
            match std::fs::remove_dir(path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e),
            }
        });
    }

    retry_fs_op(|| {
        clear_readonly_attr(path);
        match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    })
}

fn clear_readonly_attr(path: &Path) {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        let mut perms = meta.permissions();
        if perms.readonly() {
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            let _ = std::fs::set_permissions(path, perms);
        }
    }
}

/// Retry transient Windows AV/indexer file-lock errors (`PermissionDenied`, OS 5/32/33) cleanly.
pub fn retry_fs_op<T, F>(mut op: F) -> std::io::Result<T>
where
    F: FnMut() -> std::io::Result<T>,
{
    let mut last_err = None;
    for attempt in 0..4 {
        match op() {
            Ok(val) => return Ok(val),
            Err(e) => {
                let retryable = e.kind() == std::io::ErrorKind::PermissionDenied
                    || matches!(e.raw_os_error(), Some(5) | Some(32) | Some(33));
                if !retryable || attempt == 3 {
                    return Err(e);
                }
                last_err = Some(e);
                thread::sleep(Duration::from_millis(50));
            }
        }
    }
    Err(last_err.unwrap_or_else(|| std::io::Error::other("filesystem operation failed")))
}

/// Build a `Command` for a given `ShellMode` and command string.
pub fn build_shell_command(
    cwd: &Path,
    shell_mode: ShellMode,
    command_str: &str,
    env_vars: &HashMap<String, String>,
) -> Result<(Command, String), GitError> {
    let trimmed = command_str.trim();
    if trimmed.is_empty() {
        return Err(GitError::InvalidCommand("Command cannot be empty".into()));
    }

    let (mut cmd, preview) = match shell_mode {
        ShellMode::DirectGit => {
            let mut tokens = shlex::split(trimmed).ok_or_else(|| {
                GitError::InvalidCommand(
                    "Unclosed quote in command. Switch to PowerShell/Git Bash or fix quotes."
                        .into(),
                )
            })?;
            if tokens.is_empty() {
                return Err(GitError::InvalidCommand("Command cannot be empty".into()));
            }
            if tokens[0].eq_ignore_ascii_case("git") {
                tokens.remove(0);
            }
            if tokens.is_empty() {
                return Err(GitError::InvalidCommand(
                    "Expected git subcommand after `git`".into(),
                ));
            }
            let git_bin = find_git_executable()?;
            let preview = format!("git {}", tokens.join(" "));
            let mut c = Command::new(git_bin);
            c.args(&tokens);
            (c, preview)
        }
        ShellMode::PowerShell => {
            let ps = find_powershell();
            let preview = format!("{} -NoProfile -Command \"{}\"", ps.display(), trimmed);
            let mut c = Command::new(ps);
            c.args(["-NoProfile", "-NonInteractive", "-Command", trimmed]);
            (c, preview)
        }
        ShellMode::GitBash => {
            let sh = find_git_bash();
            let preview = format!("{} -c \"{}\"", sh.display(), trimmed);
            let mut c = Command::new(sh);
            c.args(["-c", trimmed]);
            (c, preview)
        }
        ShellMode::Cmd => {
            #[cfg(windows)]
            let c = {
                if trimmed.contains('\r') || trimmed.contains('\n') {
                    return Err(GitError::InvalidCommand(
                        "CMD mode does not support multi-line commands; use PowerShell or Git Bash."
                            .into(),
                    ));
                }
                let mut c = Command::new("cmd.exe");
                c.raw_arg("/S")
                    .raw_arg("/C")
                    .raw_arg(format!("\"{trimmed}\""));
                c
            };
            #[cfg(not(windows))]
            let c = {
                let mut c = Command::new("/bin/sh");
                c.args(["-c", trimmed]);
                c
            };
            let preview = format!("cmd /C {}", trimmed);
            (c, preview)
        }
    };

    configure_command(&mut cmd);
    cmd.current_dir(cwd);
    for (k, v) in env_vars {
        cmd.env(k, v);
    }

    Ok((cmd, preview))
}

fn stream_command_process<F>(
    mut cmd: Command,
    cancel_flag: Arc<AtomicBool>,
    on_line: F,
) -> Result<Option<i32>, GitError>
where
    F: Fn(LogLine) + Send + Sync + 'static,
{
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        cmd.process_group(0);
    }

    let mut child = cmd.spawn()?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let cb = Arc::new(on_line);

    let out_handle = stdout.map(|out| {
        let cb = Arc::clone(&cb);
        thread::spawn(move || {
            read_cr_lf_stream(out, |text| {
                cb(LogLine {
                    stream: LogStream::Stdout,
                    text,
                });
            });
        })
    });

    let err_handle = stderr.map(|err| {
        let cb = Arc::clone(&cb);
        thread::spawn(move || {
            read_cr_lf_stream(err, |text| {
                cb(LogLine {
                    stream: LogStream::Stderr,
                    text,
                });
            });
        })
    });

    // Poll child exit while watching cancellation flag
    let mut was_cancelled = false;
    let exit_code = loop {
        if cancel_flag.load(Ordering::Relaxed) {
            was_cancelled = true;
            kill_process_tree(&mut child);
            break None;
        }
        match child.try_wait()? {
            Some(status) => break status.code(),
            None => thread::sleep(Duration::from_millis(30)),
        }
    };

    // Only block on reader joins during normal completion; on cancellation, detach after tree kill
    // so an orphaned handle can never deadlock the caller.
    if !was_cancelled {
        if let Some(h) = out_handle {
            let _ = h.join();
        }
        if let Some(h) = err_handle {
            let _ = h.join();
        }
    }

    Ok(exit_code)
}

/// Spawn a command and stream stdout & stderr lines live, honoring `cancel_flag`.
pub fn spawn_streaming<F>(
    cwd: &Path,
    shell_mode: ShellMode,
    command_str: &str,
    env_vars: &HashMap<String, String>,
    cancel_flag: Arc<AtomicBool>,
    on_line: F,
) -> Result<Option<i32>, GitError>
where
    F: Fn(LogLine) + Send + Sync + 'static,
{
    let (cmd, _preview) = build_shell_command(cwd, shell_mode, command_str, env_vars)?;
    stream_command_process(cmd, cancel_flag, on_line)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgressUpdate {
    pub stage: String,
    pub percent: Option<u8>,
    pub raw_line: String,
}

/// Read a byte stream splitting on both `\n` and `\r` (deduplicating `\r\n`) so Git `--progress`
/// updates stream smoothly in real time without waiting for newlines.
pub fn read_cr_lf_stream<R: Read, F: FnMut(String)>(mut reader: R, mut on_line: F) {
    let mut chunk = [0u8; 4096];
    let mut buf: Vec<u8> = Vec::new();
    let mut prev_was_cr = false;

    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                for &b in &chunk[..n] {
                    if b == b'\r' {
                        let text = String::from_utf8_lossy(&buf).into_owned();
                        buf.clear();
                        on_line(text);
                        prev_was_cr = true;
                    } else if b == b'\n' {
                        if prev_was_cr {
                            prev_was_cr = false;
                            continue;
                        }
                        let text = String::from_utf8_lossy(&buf).into_owned();
                        buf.clear();
                        on_line(text);
                    } else {
                        prev_was_cr = false;
                        buf.push(b);
                    }
                }
            }
            Err(_) => break,
        }
    }

    if !buf.is_empty() {
        let text = String::from_utf8_lossy(&buf).into_owned();
        on_line(text);
    }
}

/// Parse standard Git `--progress` stderr lines (e.g. `Receiving objects:  45% (12/26)`) or
/// `Cloning into '...'` / `Submodule path '...'` status lines.
pub fn parse_git_progress_line(line: &str) -> Option<ProgressUpdate> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }

    if trimmed.starts_with("Cloning into '")
        || trimmed.starts_with("Submodule path '")
        || trimmed.starts_with("Submodule '")
    {
        return Some(ProgressUpdate {
            stage: trimmed.to_string(),
            percent: None,
            raw_line: trimmed.to_string(),
        });
    }

    // Strip optional `remote: ` prefix emitted by Git servers
    let normalized = trimmed
        .strip_prefix("remote:")
        .map(str::trim)
        .unwrap_or(trimmed);

    const STAGES: &[&str] = &[
        "Enumerating objects",
        "Counting objects",
        "Compressing objects",
        "Receiving objects",
        "Resolving deltas",
        "Updating files",
        "Filtering content",
        "Checking out files",
    ];

    for &stage in STAGES {
        if let Some(rest) = normalized.strip_prefix(stage) {
            let percent = extract_percent(rest);
            return Some(ProgressUpdate {
                stage: stage.to_string(),
                percent,
                raw_line: trimmed.to_string(),
            });
        }
    }

    None
}

fn extract_percent(s: &str) -> Option<u8> {
    let pct_idx = s.find('%')?;
    let before = s[..pct_idx].trim_end();
    let digits: String = before
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    if digits.is_empty() {
        return None;
    }
    digits.parse::<u16>().ok().map(|v| v.min(100) as u8)
}

/// Terminate a child process and all of its descendants cleanly so grandchild processes
/// (e.g. `git-remote-https`, `sh`, nested `git`) do not hold open pipes or lock cloned files.
fn kill_process_tree(child: &mut Child) {
    #[cfg(windows)]
    {
        let pid = child.id().to_string();
        let mut tk = Command::new("taskkill");
        configure_command(&mut tk);
        let _ = tk
            .args(["/PID", &pid, "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(unix)]
    {
        let pgid = child.id();
        if pgid > 0 {
            let neg_pgid = format!("-{pgid}");
            let killed_group = Command::new("kill")
                .args(["-KILL", "--", &neg_pgid])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            if !killed_group {
                let _ = Command::new("kill")
                    .args(["-9", &neg_pgid])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Spawn `git` with exact arguments and stream stdout & stderr chunks (supporting `\r` progress
/// updates) while honoring `cancel_flag` without deadlocking on grandchild pipe handles.
pub fn run_git_streaming<I, S, F>(
    cwd: &Path,
    args: I,
    cancel_flag: Arc<AtomicBool>,
    on_line: F,
) -> Result<Option<i32>, GitError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
    F: Fn(LogLine) + Send + Sync + 'static,
{
    let git_bin = find_git_executable()?;
    let mut cmd = Command::new(git_bin);
    configure_command(&mut cmd);
    cmd.current_dir(cwd).args(args);
    stream_command_process(cmd, cancel_flag, on_line)
}

/// Open a directory in the OS file explorer.
pub fn open_in_file_explorer(path: &Path) {
    #[cfg(windows)]
    {
        let norm = normalize_windows_path(path);
        let _ = Command::new("explorer.exe").arg(&norm).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open").arg(path).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = Command::new("xdg-open").arg(path).spawn();
    }
}

/// Open an interactive terminal window at the given directory.
pub fn open_in_terminal(path: &Path) {
    #[cfg(windows)]
    {
        let norm = normalize_windows_path(path);
        // Try Windows Terminal (`wt`) first, fall back to PowerShell spawned directly with
        // `.current_dir(&norm)` and `CREATE_NEW_CONSOLE` (zero shell string interpolation).
        if Command::new("wt.exe").arg("-d").arg(&norm).spawn().is_err() {
            let _ = Command::new("powershell.exe")
                .current_dir(&norm)
                .arg("-NoExit")
                .creation_flags(CREATE_NEW_CONSOLE)
                .spawn();
        }
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open")
            .args(["-a", "Terminal"])
            .arg(path)
            .spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = Command::new("x-terminal-emulator")
            .current_dir(path)
            .spawn();
    }
}

/// Split an external editor command template into argv tokens.
/// On Windows, preserves literal backslashes in paths (`C:\Program Files\...`) outside `\"` escapes;
/// on Unix, delegates to `shlex::split`.
pub fn split_editor_command(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    #[cfg(windows)]
    {
        let mut tokens = Vec::new();
        let mut cur = String::new();
        let mut in_quotes = false;
        let mut chars = trimmed.chars().peekable();

        while let Some(ch) = chars.next() {
            match ch {
                '"' => {
                    in_quotes = !in_quotes;
                }
                '\\' if in_quotes && chars.peek() == Some(&'"') => {
                    cur.push(chars.next().unwrap());
                }
                c if c.is_whitespace() && !in_quotes => {
                    if !cur.is_empty() {
                        tokens.push(std::mem::take(&mut cur));
                    }
                }
                other => cur.push(other),
            }
        }
        if !cur.is_empty() {
            tokens.push(cur);
        }
        tokens
    }

    #[cfg(not(windows))]
    {
        shlex::split(trimmed)
            .unwrap_or_else(|| trimmed.split_whitespace().map(ToOwned::to_owned).collect())
    }
}

/// Expand `{file}` and `{line}` placeholders across pre-tokenized editor argv tokens.
pub fn expand_editor_tokens(
    editor_cmd: &str,
    file_path: &Path,
    line: Option<usize>,
) -> Result<(String, Vec<String>), GitError> {
    let raw_tokens = split_editor_command(editor_cmd);
    if raw_tokens.is_empty() {
        return Err(GitError::InvalidCommand(
            "External editor command is not configured (set it in Settings).".into(),
        ));
    }

    let file_str = normalize_windows_path(file_path).display().to_string();
    let line_str = line.unwrap_or(1).max(1).to_string();
    let mut had_file_placeholder = false;

    let mut expanded: Vec<String> = raw_tokens
        .into_iter()
        .map(|tok| {
            if tok.contains("{file}") {
                had_file_placeholder = true;
            }
            tok.replace("{file}", &file_str)
                .replace("{line}", &line_str)
        })
        .collect();

    if !had_file_placeholder {
        expanded.push(file_str);
    }

    let program = expanded.remove(0);
    Ok((program, expanded))
}

#[cfg(windows)]
fn resolve_windows_executable(program: &str) -> PathBuf {
    let p = Path::new(program);
    if p.is_file() {
        return p.to_path_buf();
    }
    let has_ext = p.extension().is_some();
    let pathext: Vec<String> = std::env::var("PATHEXT")
        .unwrap_or_else(|_| ".EXE;.CMD;.BAT".into())
        .split(';')
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase())
        .collect();

    if p.components().count() > 1 {
        if !has_ext {
            for ext in &pathext {
                let candidate = PathBuf::from(format!("{program}{ext}"));
                if candidate.is_file() {
                    return candidate;
                }
            }
        }
        return p.to_path_buf();
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            if has_ext {
                let candidate = dir.join(program);
                if candidate.is_file() {
                    return candidate;
                }
            } else {
                for ext in &pathext {
                    let candidate = dir.join(format!("{program}{ext}"));
                    if candidate.is_file() {
                        return candidate;
                    }
                }
            }
        }
    }

    p.to_path_buf()
}

/// Open `file_path` (at optional 1-based `line`) in the user-configured external editor.
pub fn open_in_external_editor(
    editor_cmd: &str,
    file_path: &Path,
    line: Option<usize>,
) -> Result<(), GitError> {
    let (program, args) = expand_editor_tokens(editor_cmd, file_path, line)?;

    #[cfg(windows)]
    {
        let resolved = resolve_windows_executable(&program);
        let mut cmd = Command::new(&resolved);
        configure_command(&mut cmd);
        cmd.args(&args).spawn()?;
    }

    #[cfg(not(windows))]
    {
        Command::new(&program).args(&args).spawn()?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    use std::sync::Mutex;
    use std::time::Instant;

    #[test]
    fn test_read_cr_lf_stream_splits_cr_lf_and_dedups_crlf() {
        let input = b"line1\r\nprogress 10%\rprogress 50%\rprogress 100%\nfinal\xfftail";
        let mut lines = Vec::new();
        read_cr_lf_stream(&input[..], |l| lines.push(l));

        assert_eq!(lines.len(), 5);
        assert_eq!(lines[0], "line1");
        assert_eq!(lines[1], "progress 10%");
        assert_eq!(lines[2], "progress 50%");
        assert_eq!(lines[3], "progress 100%");
        assert!(lines[4].starts_with("final"));
        assert!(lines[4].ends_with("tail"));
    }

    #[test]
    fn test_parse_git_progress_line_stages_and_percentages() {
        let p1 = parse_git_progress_line("Receiving objects:  45% (120/266), 1.20 MiB | 4.5 MiB/s")
            .expect("should parse receiving objects");
        assert_eq!(p1.stage, "Receiving objects");
        assert_eq!(p1.percent, Some(45));

        let p2 = parse_git_progress_line("remote: Compressing objects: 100% (12/12), done.")
            .expect("should parse remote compressing objects");
        assert_eq!(p2.stage, "Compressing objects");
        assert_eq!(p2.percent, Some(100));

        let p3 = parse_git_progress_line("Cloning into 'libs/core'...")
            .expect("should parse cloning into");
        assert_eq!(p3.stage, "Cloning into 'libs/core'...");
        assert_eq!(p3.percent, None);

        assert!(parse_git_progress_line("just some ordinary log message").is_none());
        assert!(parse_git_progress_line("   ").is_none());
    }

    #[test]
    fn test_validators() {
        assert_eq!(validate_ref_arg(" main ", "Branch").unwrap(), "main");
        assert!(validate_ref_arg("", "Branch").is_err());
        assert!(validate_ref_arg("-D", "Branch").is_err());
        assert!(validate_ref_arg("--force", "Ref").is_err());

        assert_eq!(
            validate_single_folder_name("my-repo", "Folder").unwrap(),
            "my-repo"
        );
        assert!(validate_single_folder_name("", "Folder").is_err());
        assert!(validate_single_folder_name(".", "Folder").is_err());
        assert!(validate_single_folder_name("..", "Folder").is_err());
        assert!(validate_single_folder_name("../escape", "Folder").is_err());
        assert!(validate_single_folder_name("a/b", "Folder").is_err());
        assert!(validate_single_folder_name(r"a\b", "Folder").is_err());
        assert!(validate_single_folder_name(r"C:\abs", "Folder").is_err());

        assert_eq!(
            validate_relative_subpath(r"./libs\core/", "Submodule").unwrap(),
            "libs/core"
        );
        assert!(validate_relative_subpath("", "Submodule").is_err());
        assert!(validate_relative_subpath(".", "Submodule").is_err());
        assert!(validate_relative_subpath("../escape", "Submodule").is_err());
        assert!(validate_relative_subpath("libs/../escape", "Submodule").is_err());
        assert!(validate_relative_subpath("/abs/path", "Submodule").is_err());
        #[cfg(windows)]
        assert!(validate_relative_subpath(r"C:\abs\path", "Submodule").is_err());
    }

    #[test]
    fn test_remove_path_force_readonly_and_optional_dangling_symlink() {
        let base_tmp = tempfile::TempDir::new().unwrap();
        let base = base_tmp.path().join("target");
        let nested = base.join("ro_dir");
        std::fs::create_dir_all(&nested).unwrap();
        let ro_file = nested.join("pack.idx");
        std::fs::write(&ro_file, b"readonly-data").unwrap();

        let mut fperms = std::fs::metadata(&ro_file).unwrap().permissions();
        fperms.set_readonly(true);
        std::fs::set_permissions(&ro_file, fperms).unwrap();

        let mut dperms = std::fs::metadata(&nested).unwrap().permissions();
        dperms.set_readonly(true);
        std::fs::set_permissions(&nested, dperms).unwrap();

        remove_path_force(&base).expect("remove_path_force should delete readonly file & dir");
        assert!(!base.exists());

        // Best-effort dangling symlink test (Windows requires Developer Mode or Admin)
        let sym_tmp = tempfile::TempDir::new().unwrap();
        let sym_dir = sym_tmp.path();
        let link = sym_dir.join("dangling");
        let missing = sym_dir.join("does_not_exist");
        #[cfg(windows)]
        let sym_res = std::os::windows::fs::symlink_file(&missing, &link);
        #[cfg(unix)]
        let sym_res = std::os::unix::fs::symlink(&missing, &link);

        match sym_res {
            Ok(()) => {
                assert!(std::fs::symlink_metadata(&link).is_ok());
                remove_path_force(&link).expect("should remove dangling symlink");
                assert!(std::fs::symlink_metadata(&link).is_err());
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::PermissionDenied
                    || e.raw_os_error() == Some(1314) =>
            {
                // Unprivileged Windows account without Developer Mode — skip symlink subcheck.
            }
            Err(e) => panic!("unexpected symlink error: {e}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn test_unix_spawn_streaming_cancels_process_group_mid_run() {
        let cwd = std::env::temp_dir();
        let env = HashMap::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_trigger = Arc::clone(&cancel);
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(200));
            cancel_trigger.store(true, Ordering::Relaxed);
        });
        let started = Instant::now();
        let code = spawn_streaming(
            &cwd,
            ShellMode::GitBash,
            "sh -c 'sleep 15' & sleep 15",
            &env,
            cancel,
            |_| {},
        )
        .expect("unix cancel test should spawn");
        assert_eq!(code, None);
        assert!(
            started.elapsed() < Duration::from_secs(4),
            "cancel took too long: {:?}",
            started.elapsed()
        );
    }

    #[cfg(windows)]
    #[test]
    fn test_cmd_shell_mode_preserves_quotes_and_non_utf8_and_cancel() {
        let cwd = std::env::temp_dir();
        let env = HashMap::new();

        // 1. Quoted string preserved without MSVC `\"` corruption
        let lines = Arc::new(Mutex::new(Vec::<String>::new()));
        let lines_cb = Arc::clone(&lines);
        let code = spawn_streaming(
            &cwd,
            ShellMode::Cmd,
            r#"echo "hello world""#,
            &env,
            Arc::new(AtomicBool::new(false)),
            move |l| lines_cb.lock().unwrap().push(l.text),
        )
        .expect("cmd echo should spawn");
        assert_eq!(code, Some(0));
        let joined = lines.lock().unwrap().join("\n");
        assert!(
            joined.contains("\"hello world\"") && !joined.contains(r#"\""#),
            "unexpected CMD output: {joined:?}"
        );

        // 2. Non-UTF-8 output stream does not abort or drop subsequent lines
        let bin_lines = Arc::new(Mutex::new(Vec::<String>::new()));
        let bin_cb = Arc::clone(&bin_lines);
        let ps_cmd = "[Console]::OpenStandardOutput().Write([byte[]]@(98,101,102,111,114,101,10,255,254,10,97,102,116,101,114,10),0,16)";
        let code2 = spawn_streaming(
            &cwd,
            ShellMode::PowerShell,
            ps_cmd,
            &env,
            Arc::new(AtomicBool::new(false)),
            move |l| bin_cb.lock().unwrap().push(l.text),
        )
        .expect("powershell binary stdout should spawn");
        assert_eq!(code2, Some(0));
        let collected = bin_lines.lock().unwrap().clone();
        assert!(
            collected.iter().any(|l| l.contains("before"))
                && collected.iter().any(|l| l.contains("after")),
            "non-UTF-8 bytes should not truncate subsequent output: {collected:?}"
        );

        // 3. Cancelling a child with a sleeping grandchild returns quickly without deadlock
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_trigger = Arc::clone(&cancel);
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(250));
            cancel_trigger.store(true, Ordering::Relaxed);
        });
        let started = Instant::now();
        let code3 = spawn_streaming(
            &cwd,
            ShellMode::Cmd,
            "powershell.exe -NoProfile -Command \"Start-Sleep -Seconds 15\"",
            &env,
            cancel,
            |_| {},
        )
        .expect("cmd cancel test should spawn");
        assert_eq!(code3, None);
        assert!(
            started.elapsed() < Duration::from_secs(4),
            "cancel took too long: {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn test_normalize_windows_path_and_direct_git_parsing() {
        #[cfg(windows)]
        {
            let p1 = normalize_windows_path(Path::new("C:/repos/subflow/libs/core"));
            assert_eq!(p1, PathBuf::from(r"C:\repos\subflow\libs\core"));
            let p2 = normalize_windows_path(Path::new(r"C:\normal\path"));
            assert_eq!(p2, PathBuf::from(r"C:\normal\path"));
        }

        // DirectGit rejects empty and unclosed-quote invocations, accepts valid git commands
        let cwd = std::env::temp_dir();
        let env = HashMap::new();
        assert!(build_shell_command(&cwd, ShellMode::DirectGit, "   ", &env).is_err());
        assert!(
            build_shell_command(
                &cwd,
                ShellMode::DirectGit,
                r#"git commit -m "unclosed"#,
                &env
            )
            .is_err()
        );
        assert!(
            build_shell_command(
                &cwd,
                ShellMode::DirectGit,
                r#"git commit -m "hello world""#,
                &env
            )
            .is_ok()
        );
    }

    #[test]
    fn test_parse_git_progress_line_all_stages_and_non_progress() {
        assert!(parse_git_progress_line("plain log line").is_none());
        let p1 = parse_git_progress_line("Counting objects:  50% (10/20)").unwrap();
        assert_eq!(p1.percent, Some(50));
        let p2 = parse_git_progress_line("Compressing objects: 100% (12/12), done.").unwrap();
        assert_eq!(p2.percent, Some(100));
        let p3 = parse_git_progress_line("Updating files:  25% (5/20)").unwrap();
        assert_eq!(p3.percent, Some(25));
        let p4 = parse_git_progress_line("Cloning into 'libs/core'...").unwrap();
        assert!(p4.stage.contains("Cloning"));
        assert!(p4.raw_line.contains("libs/core"));
    }

    #[test]
    fn test_run_git_bytes_crlf_and_large_stdin_pipe() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path();
        run_git_checked(repo, ["init"]).unwrap();

        // >128 KB payload with CRLF and NUL bytes piped via stdin (must not deadlock pipe buffer)
        let mut payload = Vec::with_capacity(180_000);
        for i in 0..15_000 {
            payload.extend_from_slice(format!("line-{i:05}\r\n").as_bytes());
        }
        payload.extend_from_slice(b"binary\0tail\r\n");
        assert!(payload.len() > 128 * 1024);

        let sha = run_git_with_stdin_checked(repo, ["hash-object", "-w", "--stdin"], &payload)
            .expect("git hash-object should accept >128KB stdin without deadlock")
            .trim()
            .to_string();
        assert_eq!(sha.len(), 40);

        let read_back = run_git_readonly_bytes(repo, ["cat-file", "blob", &sha])
            .expect("run_git_readonly_bytes should read blob verbatim");
        assert_eq!(read_back, payload);
    }

    #[test]
    fn test_split_and_expand_editor_command_windows_paths() {
        let (prog, args) = expand_editor_tokens(
            r#""C:\Program Files\VS Code\code.cmd" --goto "{file}:{line}""#,
            Path::new("C:/my repo/src/main.rs"),
            Some(42),
        )
        .unwrap();
        #[cfg(windows)]
        {
            assert_eq!(prog, r"C:\Program Files\VS Code\code.cmd");
            assert_eq!(args, vec!["--goto", r"C:\my repo\src\main.rs:42"]);
        }
        #[cfg(not(windows))]
        {
            assert!(!prog.is_empty());
            assert_eq!(args.len(), 2);
        }

        // Without {file} placeholder, file path is appended automatically
        let (prog2, args2) =
            expand_editor_tokens("notepad", Path::new("C:/tmp/a b.txt"), None).unwrap();
        assert_eq!(prog2, "notepad");
        assert_eq!(args2.len(), 1);
        assert!(args2[0].ends_with("a b.txt"));

        // Empty command fails cleanly
        assert!(expand_editor_tokens("   ", Path::new("a.rs"), None).is_err());
    }
}
