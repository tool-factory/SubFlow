use notify::{Config, Event, RecommendedWatcher, RecursiveMode, Watcher};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

const DEBOUNCE_WINDOW: Duration = Duration::from_millis(600);

/// Filter out noisy build artifacts and transient internal git directories at any nesting depth
/// (including `.git/modules/...` and `.git/worktrees/...`) to avoid refresh storms.
pub fn should_ignore_path(path: &Path) -> bool {
    let mut inside_git_dir = false;
    let mut prev_lower: Option<String> = None;

    for comp in path.components() {
        let Component::Normal(os_str) = comp else {
            continue;
        };
        let lower = os_str.to_string_lossy().to_ascii_lowercase();

        if inside_git_dir {
            if matches!(
                lower.as_str(),
                "objects"
                    | "logs"
                    | "hooks"
                    | "info"
                    | "rr-cache"
                    | "lfs"
                    | "fsmonitor--daemon"
                    | "fetch_head"
                    | "orig_head"
                    | "auto_merge"
                    | "commit_editmsg"
            ) {
                return true;
            }
        } else {
            if matches!(
                lower.as_str(),
                "target" | "node_modules" | ".vs" | ".idea" | "obj" | "__pycache__"
            ) {
                return true;
            }
            // Do not ignore Rust `src/bin/` source directories; ignore build `bin/` folders elsewhere.
            if lower == "bin" && prev_lower.as_deref() != Some("src") {
                return true;
            }
            if lower == ".git" {
                inside_git_dir = true;
            }
        }

        prev_lower = Some(lower);
    }

    if let Some(name) = path.file_name().and_then(|n| n.to_str())
        && (name.ends_with(".lock") || name.ends_with(".tmp") || name.ends_with('~'))
    {
        return true;
    }

    false
}

/// Resolve linked-worktree gitdir and shared `refs/` directories when `<root>/.git` is a file
/// (`gitdir: <path>`), so Live Watch still observes external `HEAD`, `index`, and ref changes.
pub fn resolve_linked_git_dirs(root: &Path) -> Vec<PathBuf> {
    let dot_git = root.join(".git");
    if !dot_git.is_file() {
        return Vec::new();
    }
    let Ok(content) = std::fs::read_to_string(&dot_git) else {
        return Vec::new();
    };
    let Some(raw_dir) = content
        .lines()
        .find_map(|l| l.trim().strip_prefix("gitdir:"))
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Vec::new();
    };

    let parsed = Path::new(raw_dir);
    let wt_git_dir = if parsed.is_absolute() {
        parsed.to_path_buf()
    } else {
        root.join(parsed)
    };

    let mut dirs = Vec::new();
    if wt_git_dir.is_dir() {
        dirs.push(wt_git_dir.clone());
        let commondir_file = wt_git_dir.join("commondir");
        if let Ok(common_raw) = std::fs::read_to_string(&commondir_file) {
            let trimmed = common_raw.trim();
            if !trimmed.is_empty() {
                let common_p = Path::new(trimmed);
                let common_dir = if common_p.is_absolute() {
                    common_p.to_path_buf()
                } else {
                    wt_git_dir.join(common_p)
                };
                let refs_dir = common_dir.join("refs");
                if refs_dir.is_dir() {
                    dirs.push(refs_dir);
                }
            }
        }
    }
    dirs
}

/// Live recursive filesystem watcher with debouncing, clean pause/resume, and race-free Drop.
pub struct RepoWatcher {
    _watcher: Option<RecommendedWatcher>,
    debouncer_handle: Option<thread::JoinHandle<()>>,
    stop_flag: Arc<AtomicBool>,
    pause_flag: Arc<AtomicBool>,
    watched_root: PathBuf,
}

impl RepoWatcher {
    pub fn start<F>(root: PathBuf, on_change: F) -> Result<Self, notify::Error>
    where
        F: Fn() + Send + 'static,
    {
        let (tx, rx) = mpsc::channel::<()>();
        let stop_flag = Arc::new(AtomicBool::new(false));
        let pause_flag = Arc::new(AtomicBool::new(false));

        let stop_cb = Arc::clone(&stop_flag);
        let pause_cb = Arc::clone(&pause_flag);

        let mut watcher = RecommendedWatcher::new(
            move |res: Result<Event, notify::Error>| {
                if stop_cb.load(Ordering::Acquire) || pause_cb.load(Ordering::Acquire) {
                    return;
                }
                if let Ok(event) = res {
                    // Ignore pure metadata/access events
                    if matches!(event.kind, notify::EventKind::Access(_)) {
                        return;
                    }
                    let relevant = event.paths.iter().any(|p| !should_ignore_path(p));
                    if relevant {
                        let _ = tx.send(());
                    }
                }
            },
            Config::default(),
        )?;

        watcher.watch(&root, RecursiveMode::Recursive)?;
        for extra in resolve_linked_git_dirs(&root) {
            let _ = watcher.watch(&extra, RecursiveMode::Recursive);
        }

        let stop_debouncer = Arc::clone(&stop_flag);
        let pause_debouncer = Arc::clone(&pause_flag);
        let debouncer_handle = thread::spawn(move || {
            let mut pending_since: Option<Instant> = None;
            loop {
                if stop_debouncer.load(Ordering::Acquire) {
                    break;
                }
                if pause_debouncer.load(Ordering::Acquire) {
                    pending_since = None;
                    while rx.try_recv().is_ok() {}
                }
                match rx.recv_timeout(Duration::from_millis(120)) {
                    Ok(()) => {
                        if !pause_debouncer.load(Ordering::Acquire)
                            && !stop_debouncer.load(Ordering::Acquire)
                        {
                            pending_since = Some(Instant::now());
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        if pause_debouncer.load(Ordering::Acquire) {
                            pending_since = None;
                            continue;
                        }
                        if let Some(since) = pending_since
                            && since.elapsed() >= DEBOUNCE_WINDOW
                        {
                            pending_since = None;
                            if !stop_debouncer.load(Ordering::Acquire)
                                && !pause_debouncer.load(Ordering::Acquire)
                            {
                                on_change();
                            }
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        });

        Ok(Self {
            _watcher: Some(watcher),
            debouncer_handle: Some(debouncer_handle),
            stop_flag,
            pause_flag,
            watched_root: root,
        })
    }

    pub fn set_paused(&self, paused: bool) {
        self.pause_flag.store(paused, Ordering::Release);
    }

    pub fn watched_root(&self) -> &Path {
        &self.watched_root
    }
}

impl Drop for RepoWatcher {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        // Drop the notify watcher first so `tx` closes and unblocks `rx` promptly.
        self._watcher.take();
        if let Some(h) = self.debouncer_handle.take() {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_resolve_linked_git_dirs_handles_relative_and_absolute_gitdir() {
        let dir = tempfile::tempdir().unwrap();
        let main_git = dir.path().join("main").join(".git");
        let wt_git = main_git.join("worktrees").join("wt1");
        let refs_dir = main_git.join("refs");
        std::fs::create_dir_all(&wt_git).unwrap();
        std::fs::create_dir_all(&refs_dir).unwrap();
        std::fs::write(wt_git.join("commondir"), "../..\n").unwrap();

        // 1. Absolute gitdir
        let wt_abs = dir.path().join("wt_abs");
        std::fs::create_dir_all(&wt_abs).unwrap();
        std::fs::write(
            wt_abs.join(".git"),
            format!("gitdir: {}\n", wt_git.display()),
        )
        .unwrap();
        let resolved_abs = resolve_linked_git_dirs(&wt_abs);
        assert_eq!(resolved_abs.len(), 2);
        assert_eq!(resolved_abs[0], wt_git);
        assert!(resolved_abs[1].ends_with("refs"));

        // 2. Relative gitdir
        let wt_rel = dir.path().join("wt_rel");
        std::fs::create_dir_all(&wt_rel).unwrap();
        std::fs::write(wt_rel.join(".git"), "gitdir: ../main/.git/worktrees/wt1\n").unwrap();
        let resolved_rel = resolve_linked_git_dirs(&wt_rel);
        assert_eq!(resolved_rel.len(), 2);
        assert!(resolved_rel[0].is_dir());
        assert!(resolved_rel[1].is_dir());

        // 3. Regular directory `.git` returns empty
        let main_root = dir.path().join("main");
        assert!(resolve_linked_git_dirs(&main_root).is_empty());
    }

    #[test]
    fn test_should_ignore_path_filters_linked_worktree_gitdir_noise() {
        let p = |parts: &[&str]| parts.iter().collect::<PathBuf>();
        assert!(should_ignore_path(&p(&[
            "repo",
            ".git",
            "worktrees",
            "wt1",
            "logs",
            "HEAD",
        ])));
        assert!(should_ignore_path(&p(&[
            "repo",
            ".git",
            "worktrees",
            "wt1",
            "index.lock",
        ])));
        assert!(should_ignore_path(&p(&[
            "repo",
            ".git",
            "worktrees",
            "wt1",
            "COMMIT_EDITMSG",
        ])));
        assert!(!should_ignore_path(&p(&[
            "repo",
            ".git",
            "worktrees",
            "wt1",
            "HEAD",
        ])));
        assert!(!should_ignore_path(&p(&[
            "repo", ".git", "refs", "heads", "main",
        ])));
    }
}
