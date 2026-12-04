use crate::config::{WorktreeSetupHook, normalize_repo_key};
use crate::git::cmd::{
    normalize_windows_path, retry_fs_op, run_git_checked, run_git_readonly,
    run_git_readonly_checked, spawn_streaming, validate_ref_arg, validate_relative_subpath,
    validate_single_folder_name,
};
use crate::git::stash::{apply_stash, drop_stash, pop_stash, save_stash};
use crate::git::submodule::discover_repo;
use crate::git::{GitError, InitState, LogLine};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeInfo {
    pub path: PathBuf,
    pub head_sha: String,
    pub branch: Option<String>,
    pub is_main: bool,
    pub is_bare: bool,
    pub is_detached: bool,
    pub is_current: bool,
    pub locked: bool,
    pub lock_reason: Option<String>,
    pub prunable: bool,
    pub prunable_reason: Option<String>,
}

impl WorktreeInfo {
    pub fn folder_name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.path.display().to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorktreeAddMode {
    NewBranch {
        branch: String,
        start_point: Option<String>,
        track: bool,
    },
    ExistingBranch {
        branch: String,
    },
    DetachedHead {
        commit_ish: Option<String>,
    },
}

#[derive(Debug, Clone)]
pub struct AddWorktreeOptions {
    pub parent_dir: PathBuf,
    pub folder_name: String,
    pub mode: WorktreeAddMode,
    pub init_submodules: bool,
    pub allow_file_protocol: bool,
}

#[derive(Debug, Clone)]
pub struct AddWorktreeResult {
    pub path: PathBuf,
    pub submodules_initialized: bool,
    pub warning: Option<String>,
}

fn validate_branch_name<'a>(raw: &'a str, label: &str) -> Result<&'a str, GitError> {
    let b = validate_ref_arg(raw, label)?;
    if b == "." {
        return Err(GitError::InvalidCommand(format!("{label} cannot be '.'")));
    }
    Ok(b)
}

/// Sanitize a repository name + branch/ref into a safe single sibling folder name,
/// e.g. `("my-app", "feature/auth")` -> `"my-app-feature-auth"`.
pub fn derive_worktree_folder_name(repo_name: &str, branch_or_ref: &str) -> String {
    let sanitize = |s: &str| -> String {
        let mut out = String::new();
        let mut prev_dash = false;
        for ch in s.trim().chars() {
            let ok = ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' || ch == '.';
            if ok {
                out.push(ch);
                prev_dash = false;
            } else if !prev_dash && !out.is_empty() {
                out.push('-');
                prev_dash = true;
            }
        }
        out.trim_matches(|c| c == '-' || c == '.').to_string()
    };

    let base = sanitize(repo_name);
    let suffix = sanitize(branch_or_ref);
    match (base.is_empty(), suffix.is_empty()) {
        (true, true) => "worktree".into(),
        (false, true) => format!("{base}-wt"),
        (true, false) => suffix,
        (false, false) => format!("{base}-{suffix}"),
    }
}

/// Parse `git worktree list --porcelain` stanzas into structured `WorktreeInfo` records.
pub fn parse_worktree_porcelain(stdout: &str, current_repo_root: &Path) -> Vec<WorktreeInfo> {
    let current_key = normalize_repo_key(current_repo_root);
    let mut worktrees = Vec::new();
    let mut cur: Option<WorktreeInfo> = None;

    let finish = |slot: &mut Option<WorktreeInfo>, list: &mut Vec<WorktreeInfo>| {
        if let Some(mut wt) = slot.take() {
            wt.is_main = list.is_empty();
            wt.is_current = normalize_repo_key(&wt.path) == current_key;
            list.push(wt);
        }
    };

    for raw_line in stdout.lines() {
        let line = raw_line.trim_end_matches('\r');
        if line.trim().is_empty() {
            finish(&mut cur, &mut worktrees);
            continue;
        }

        if let Some(path_str) = line.strip_prefix("worktree ") {
            finish(&mut cur, &mut worktrees);
            cur = Some(WorktreeInfo {
                path: normalize_windows_path(Path::new(path_str.trim())),
                head_sha: String::new(),
                branch: None,
                is_main: false,
                is_bare: false,
                is_detached: false,
                is_current: false,
                locked: false,
                lock_reason: None,
                prunable: false,
                prunable_reason: None,
            });
            continue;
        }

        let Some(wt) = cur.as_mut() else {
            continue;
        };

        if let Some(sha) = line.strip_prefix("HEAD ") {
            wt.head_sha = sha.trim().to_string();
        } else if let Some(branch_ref) = line.strip_prefix("branch ") {
            let trimmed = branch_ref.trim();
            wt.branch = Some(
                trimmed
                    .strip_prefix("refs/heads/")
                    .unwrap_or(trimmed)
                    .to_string(),
            );
        } else if line == "bare" {
            wt.is_bare = true;
        } else if line == "detached" {
            wt.is_detached = true;
        } else if line == "locked" {
            wt.locked = true;
        } else if let Some(reason) = line.strip_prefix("locked ") {
            wt.locked = true;
            let r = reason.trim();
            if !r.is_empty() {
                wt.lock_reason = Some(r.to_string());
            }
        } else if line == "prunable" {
            wt.prunable = true;
        } else if let Some(reason) = line.strip_prefix("prunable ") {
            wt.prunable = true;
            let r = reason.trim();
            if !r.is_empty() {
                wt.prunable_reason = Some(r.to_string());
            }
        }
    }

    finish(&mut cur, &mut worktrees);
    worktrees
}

/// List all worktrees registered for `repo` (main + linked).
pub fn list_worktrees(repo: &Path) -> Result<Vec<WorktreeInfo>, GitError> {
    if !repo.join(".git").exists() {
        return Err(GitError::NotARepo(repo.to_path_buf()));
    }
    let toplevel = run_git_readonly_checked(repo, ["rev-parse", "--show-toplevel"])
        .map(|s| normalize_windows_path(Path::new(s.trim())))
        .unwrap_or_else(|_| normalize_windows_path(repo));
    let out = run_git_readonly_checked(repo, ["worktree", "list", "--porcelain"])?;
    Ok(parse_worktree_porcelain(&out, &toplevel))
}

/// Create a new linked worktree and optionally initialize its recursive submodules.
pub fn add_worktree(repo: &Path, opts: &AddWorktreeOptions) -> Result<AddWorktreeResult, GitError> {
    if !repo.join(".git").exists() {
        return Err(GitError::NotARepo(repo.to_path_buf()));
    }
    if opts.parent_dir.as_os_str().is_empty() {
        return Err(GitError::InvalidCommand(
            "Worktree parent directory cannot be empty".into(),
        ));
    }
    let folder = validate_single_folder_name(&opts.folder_name, "Worktree folder name")?;
    let target_path = normalize_windows_path(&opts.parent_dir.join(folder));
    if target_path.exists() {
        return Err(GitError::InvalidCommand(format!(
            "Target directory already exists: {}",
            target_path.display()
        )));
    }
    if let Some(parent) = target_path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let target_str = target_path.to_string_lossy().into_owned();
    let mut args: Vec<String> = vec!["worktree".into(), "add".into()];

    match &opts.mode {
        WorktreeAddMode::NewBranch {
            branch,
            start_point,
            track,
        } => {
            let b = validate_branch_name(branch, "Branch name")?;
            args.push("-b".into());
            args.push(b.into());
            if *track {
                args.push("--track".into());
            }
            args.push("--".into());
            args.push(target_str);
            if let Some(sp) = start_point
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let valid_sp = validate_ref_arg(sp, "Start point")?;
                args.push(valid_sp.into());
            }
        }
        WorktreeAddMode::ExistingBranch { branch } => {
            let b = validate_branch_name(branch, "Branch name")?;
            args.push("--".into());
            args.push(target_str);
            args.push(b.into());
        }
        WorktreeAddMode::DetachedHead { commit_ish } => {
            args.push("--detach".into());
            args.push("--".into());
            args.push(target_str);
            if let Some(c) = commit_ish
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let valid_c = validate_ref_arg(c, "Commit ref")?;
                args.push(valid_c.into());
            }
        }
    }

    run_git_checked(repo, &args)?;

    let mut submodules_initialized = false;
    let mut warning = None;

    if opts.init_submodules && target_path.join(".gitmodules").is_file() {
        let mut sm_args: Vec<&str> = Vec::new();
        if opts.allow_file_protocol {
            sm_args.push("-c");
            sm_args.push("protocol.file.allow=always");
        }
        sm_args.extend(["submodule", "update", "--init", "--recursive"]);
        match run_git_checked(&target_path, sm_args) {
            Ok(_) => submodules_initialized = true,
            Err(e) => {
                warning = Some(format!(
                    "Worktree created, but submodule initialization reported an error: {e}"
                ));
            }
        }
    }

    Ok(AddWorktreeResult {
        path: target_path,
        submodules_initialized,
        warning,
    })
}

/// Canonicalize an existing path (resolving symlinks and Windows 8.3 short names like `RUNNER~1`)
/// before normalizing, falling back cleanly for non-existent/prunable paths.
fn canonical_worktree_key(path: &Path) -> PathBuf {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    normalize_repo_key(&resolved)
}

/// Remove a linked worktree. Refuses removing the main worktree or the currently active `repo`.
/// Passes double `--force` (`-f -f`) when `force_locked` is true (required by Git for locked worktrees).
/// Automatically handles Git's submodule limitation (`working trees containing submodules cannot be
/// moved or removed`) by running `git submodule deinit --all` (with `-f` if forced) before retrying.
pub fn remove_worktree(
    repo: &Path,
    worktree_path: &Path,
    force: bool,
    force_locked: bool,
) -> Result<String, GitError> {
    if !repo.join(".git").exists() {
        return Err(GitError::NotARepo(repo.to_path_buf()));
    }
    let target_key = canonical_worktree_key(worktree_path);
    if target_key == canonical_worktree_key(repo) {
        return Err(GitError::InvalidCommand(
            "Cannot remove the currently active worktree. Switch to another worktree first.".into(),
        ));
    }
    let mut is_locked = false;
    if let Ok(list) = list_worktrees(repo)
        && let Some(found) = list
            .iter()
            .find(|w| canonical_worktree_key(&w.path) == target_key)
    {
        if found.is_main {
            return Err(GitError::InvalidCommand(
                "Cannot remove the main repository worktree.".into(),
            ));
        }
        is_locked = found.locked;
    }

    if is_locked && !force_locked {
        return Err(GitError::InvalidCommand(
            "Cannot remove a locked worktree without force-locked (-f -f) or unlocking it first."
                .into(),
        ));
    }

    let norm_wt = normalize_windows_path(worktree_path);
    let path_str = norm_wt.to_string_lossy().into_owned();
    let mut args: Vec<String> = vec!["worktree".into(), "remove".into()];
    if force_locked {
        args.push("--force".into());
        args.push("--force".into());
    } else if force {
        args.push("--force".into());
    }
    args.push("--".into());
    args.push(path_str);

    match run_git_checked(repo, &args) {
        Ok(out) => Ok(out),
        Err(GitError::CommandFailed { stderr, .. })
            if stderr.contains("working trees containing submodules") && norm_wt.is_dir() =>
        {
            // Deinitialize submodules inside the worktree so Git permits removing it cleanly.
            let mut deinit_args = vec!["submodule", "deinit", "--all"];
            if force || force_locked {
                deinit_args.push("--force");
            }
            run_git_checked(&norm_wt, deinit_args)?;
            run_git_checked(repo, &args)
        }
        Err(other) => Err(other),
    }
}

/// Lock a linked worktree to prevent pruning or accidental removal.
pub fn lock_worktree(
    repo: &Path,
    worktree_path: &Path,
    reason: Option<&str>,
) -> Result<String, GitError> {
    let path_str = normalize_windows_path(worktree_path)
        .to_string_lossy()
        .into_owned();
    let mut args: Vec<String> = vec!["worktree".into(), "lock".into()];
    if let Some(r) = reason.map(str::trim).filter(|s| !s.is_empty()) {
        args.push("--reason".into());
        args.push(r.into());
    }
    args.push("--".into());
    args.push(path_str);
    run_git_checked(repo, &args)
}

/// Unlock a locked linked worktree.
pub fn unlock_worktree(repo: &Path, worktree_path: &Path) -> Result<String, GitError> {
    let path_str = normalize_windows_path(worktree_path)
        .to_string_lossy()
        .into_owned();
    run_git_checked(repo, ["worktree", "unlock", "--", &path_str])
}

/// Move a linked worktree to a new sibling/target directory.
pub fn move_worktree(
    repo: &Path,
    worktree_path: &Path,
    new_parent: &Path,
    new_folder_name: &str,
) -> Result<PathBuf, GitError> {
    if !repo.join(".git").exists() {
        return Err(GitError::NotARepo(repo.to_path_buf()));
    }
    let folder = validate_single_folder_name(new_folder_name, "New folder name")?;
    let target_key = canonical_worktree_key(worktree_path);
    if let Ok(list) = list_worktrees(repo)
        && let Some(found) = list
            .iter()
            .find(|w| canonical_worktree_key(&w.path) == target_key)
    {
        if found.is_main {
            return Err(GitError::InvalidCommand(
                "Cannot move the main repository worktree.".into(),
            ));
        }
        if found.locked {
            return Err(GitError::InvalidCommand(
                "Cannot move a locked worktree. Unlock it first.".into(),
            ));
        }
    }

    let dest = normalize_windows_path(&new_parent.join(folder));
    if dest.exists() {
        return Err(GitError::InvalidCommand(format!(
            "Destination directory already exists: {}",
            dest.display()
        )));
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let src = normalize_windows_path(worktree_path);
    let src_str = src.to_string_lossy().into_owned();
    let dst_str = dest.to_string_lossy().into_owned();
    match run_git_checked(repo, ["worktree", "move", "--", &src_str, &dst_str]) {
        Ok(_) => Ok(dest),
        Err(GitError::CommandFailed { stderr, .. })
            if stderr.contains("working trees containing submodules") =>
        {
            // Git refuses `worktree move` whenever `.gitmodules` is present; move the directory
            // and invoke `git worktree repair` + `submodule absorbgitdirs` so gitdir links stay valid.
            std::fs::rename(&src, &dest)?;
            if let Err(e) = run_git_checked(repo, ["worktree", "repair", "--", &dst_str]) {
                // Best-effort rollback if repair fails
                let _ = std::fs::rename(&dest, &src);
                return Err(e);
            }
            if dest.join(".gitmodules").is_file() {
                let _ = run_git_checked(&dest, ["submodule", "absorbgitdirs"]);
            }
            Ok(dest)
        }
        Err(other) => Err(other),
    }
}

/// Prune stale/missing worktree administrative files (`git worktree prune`).
pub fn prune_worktrees(repo: &Path) -> Result<String, GitError> {
    run_git_checked(repo, ["worktree", "prune"])
}

/// Repair worktree administrative files after manual directory moves (`git worktree repair`).
pub fn repair_worktrees(repo: &Path) -> Result<String, GitError> {
    run_git_checked(repo, ["worktree", "repair"])
}

/// Live status summary badge for a worktree (dirty entries, ahead/behind upstream, drifted submodules).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorktreeStatusBadge {
    pub path: PathBuf,
    pub dirty_count: usize,
    pub ahead: u32,
    pub behind: u32,
    pub drifted_submodules: usize,
}

fn count_porcelain_v1_z_records(stdout: &str) -> usize {
    let mut count = 0usize;
    let mut tokens = stdout.split('\0');
    while let Some(record) = tokens.next() {
        if record.len() < 4 {
            continue;
        }
        let mut chars = record.chars();
        let x = chars.next().unwrap_or(' ');
        let y = chars.next().unwrap_or(' ');
        // With `-z`, rename/copy records emit a second NUL-delimited `orig_path` entry.
        if x == 'R' || x == 'C' || y == 'R' || y == 'C' {
            let _ = tokens.next();
        }
        count += 1;
    }
    count
}

fn parse_ahead_behind(stdout: &str) -> (u32, u32) {
    let mut parts = stdout.split_whitespace();
    let ahead = parts
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    let behind = parts
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    (ahead, behind)
}

fn probe_worktree_status_badge(wt: &WorktreeInfo) -> WorktreeStatusBadge {
    let dirty_count = run_git_readonly(&wt.path, ["status", "--porcelain=v1", "-z"])
        .ok()
        .filter(|out| out.success())
        .map(|out| count_porcelain_v1_z_records(&out.stdout))
        .unwrap_or(0);

    let (ahead, behind) = run_git_readonly(
        &wt.path,
        ["rev-list", "--left-right", "--count", "HEAD...@{u}"],
    )
    .ok()
    .filter(|out| out.success())
    .map(|out| parse_ahead_behind(&out.stdout))
    .unwrap_or((0, 0));

    let drifted_submodules = run_git_readonly(&wt.path, ["submodule", "status"])
        .ok()
        .filter(|out| out.success())
        .map(|out| {
            out.stdout
                .lines()
                .filter(|line| line.starts_with('+'))
                .count()
        })
        .unwrap_or(0);

    WorktreeStatusBadge {
        path: wt.path.clone(),
        dirty_count,
        ahead,
        behind,
        drifted_submodules,
    }
}

/// Collect live read-only status badges for every non-bare, non-prunable, existing worktree,
/// keyed by `normalize_repo_key(&wt.path)`.
pub fn enrich_worktree_statuses(
    worktrees: &[WorktreeInfo],
) -> HashMap<PathBuf, WorktreeStatusBadge> {
    let eligible: Vec<&WorktreeInfo> = worktrees
        .iter()
        .filter(|wt| !wt.is_bare && !wt.prunable && wt.path.is_dir())
        .collect();
    if eligible.is_empty() {
        return HashMap::new();
    }

    let max_workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, 6);
    let worker_count = max_workers.min(eligible.len());

    let next_idx = std::sync::Mutex::new(0usize);
    let badges = std::sync::Mutex::new(HashMap::with_capacity(eligible.len()));

    std::thread::scope(|s| {
        for _ in 0..worker_count {
            s.spawn(|| {
                loop {
                    let idx = {
                        let mut guard = next_idx.lock().unwrap_or_else(|e| e.into_inner());
                        let current = *guard;
                        if current >= eligible.len() {
                            break;
                        }
                        *guard += 1;
                        current
                    };
                    let wt = eligible[idx];
                    let badge = probe_worktree_status_badge(wt);
                    let key = normalize_repo_key(&wt.path);
                    badges
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(key, badge);
                }
            });
        }
    });

    badges.into_inner().unwrap_or_else(|e| e.into_inner())
}

const MAX_SEED_FILE_BYTES: u64 = 25 * 1024 * 1024;
const MAX_SEED_TOTAL_BYTES: u64 = 100 * 1024 * 1024;

const SEED_DENYLIST_COMPONENTS: &[&str] = &[
    "node_modules",
    "target",
    "bin",
    "obj",
    ".venv",
    "dist",
    "build",
    ".git",
];

fn is_denylisted_component(comp: &str) -> bool {
    SEED_DENYLIST_COMPONENTS
        .iter()
        .any(|blocked| comp.eq_ignore_ascii_case(blocked))
}

fn is_symlink_or_junction(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        meta.file_type().is_symlink()
            || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

/// Summary of ignored/local config files copied or skipped when seeding a new worktree.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SeedIgnoredReport {
    pub copied: Vec<String>,
    pub skipped: Vec<(String, String)>,
}

struct SeedCopyCtx {
    total_bytes: u64,
    seen: HashSet<String>,
    report: SeedIgnoredReport,
}

impl SeedCopyCtx {
    fn new() -> Self {
        Self {
            total_bytes: 0,
            seen: HashSet::new(),
            report: SeedIgnoredReport::default(),
        }
    }

    fn copy_file(&mut self, rel_path: &str, src: &Path, dst: &Path, file_len: u64) {
        if file_len > MAX_SEED_FILE_BYTES {
            self.report.skipped.push((
                rel_path.to_string(),
                format!("Exceeds 25 MB per-file cap ({file_len} bytes)"),
            ));
            return;
        }
        if self.total_bytes.saturating_add(file_len) > MAX_SEED_TOTAL_BYTES {
            self.report.skipped.push((
                rel_path.to_string(),
                "Exceeds 100 MB total seeding cap".into(),
            ));
            return;
        }
        if dst.exists() || std::fs::symlink_metadata(dst).is_ok() {
            self.report.skipped.push((
                rel_path.to_string(),
                "Already exists in destination worktree".into(),
            ));
            return;
        }
        if let Some(parent) = dst.parent()
            && let Err(e) = std::fs::create_dir_all(parent)
        {
            self.report.skipped.push((
                rel_path.to_string(),
                format!("Failed to create destination directory: {e}"),
            ));
            return;
        }
        match retry_fs_op(|| std::fs::copy(src, dst)) {
            Ok(_) => {
                self.total_bytes = self.total_bytes.saturating_add(file_len);
                self.report.copied.push(rel_path.to_string());
            }
            Err(e) => {
                self.report
                    .skipped
                    .push((rel_path.to_string(), format!("Copy failed: {e}")));
            }
        }
    }

    fn copy_dir(&mut self, rel_dir: &str, src_dir: &Path, dst_dir: &Path) {
        let entries = match std::fs::read_dir(src_dir) {
            Ok(rd) => rd,
            Err(e) => {
                self.report.skipped.push((
                    rel_dir.to_string(),
                    format!("Failed to read source directory: {e}"),
                ));
                return;
            }
        };

        let mut children: Vec<(String, PathBuf)> = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            children.push((name, entry.path()));
        }
        children.sort_by(|a, b| a.0.cmp(&b.0));

        for (name, child_src) in children {
            let child_rel = format!("{rel_dir}/{name}");
            if is_denylisted_component(&name) {
                self.report.skipped.push((
                    child_rel,
                    format!("Blocked by directory denylist ('{name}')"),
                ));
                continue;
            }
            let child_meta = match std::fs::symlink_metadata(&child_src) {
                Ok(m) => m,
                Err(e) => {
                    self.report
                        .skipped
                        .push((child_rel, format!("Cannot inspect source path: {e}")));
                    continue;
                }
            };
            if is_symlink_or_junction(&child_meta) {
                self.report
                    .skipped
                    .push((child_rel, "Skipped symlink or junction".into()));
                continue;
            }
            let child_dst = dst_dir.join(&name);
            if let Ok(dmeta) = std::fs::symlink_metadata(&child_dst)
                && is_symlink_or_junction(&dmeta)
            {
                self.report
                    .skipped
                    .push((child_rel, "Destination contains symlink or junction".into()));
                continue;
            }

            if child_meta.is_dir() {
                self.copy_dir(&child_rel, &child_src, &child_dst);
            } else if child_meta.is_file() {
                if self.seen.insert(child_rel.clone()) {
                    self.copy_file(&child_rel, &child_src, &child_dst, child_meta.len());
                }
            } else {
                self.report
                    .skipped
                    .push((child_rel, "Unsupported file type".into()));
            }
        }
    }
}

/// Safely seed ignored/local config files from `source_repo` into `dest_worktree`.
/// Enforces relative path validation, directory denylist, 25 MB per-file / 100 MB total caps,
/// symlink & Windows NTFS junction exclusion, no-clobber semantics, and transient lock retries.
pub fn copy_ignored_files_to_worktree(
    source_repo: &Path,
    dest_worktree: &Path,
    patterns: &[String],
) -> SeedIgnoredReport {
    let mut ctx = SeedCopyCtx::new();

    for raw in patterns {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }

        let rel_path = match validate_relative_subpath(trimmed, "Copy pattern") {
            Ok(p) => p,
            Err(e) => {
                ctx.report
                    .skipped
                    .push((trimmed.to_string(), format!("Invalid path: {e}")));
                continue;
            }
        };

        if let Some(blocked) = rel_path.split('/').find(|c| is_denylisted_component(c)) {
            let reason = format!("Blocked by directory denylist ('{blocked}')");
            ctx.report.skipped.push((rel_path, reason));
            continue;
        }

        let mut cur_src = source_repo.to_path_buf();
        let mut src_meta: Option<std::fs::Metadata> = None;
        let mut skip_reason: Option<String> = None;
        for comp in rel_path.split('/') {
            cur_src.push(comp);
            match std::fs::symlink_metadata(&cur_src) {
                Ok(meta) => {
                    if is_symlink_or_junction(&meta) {
                        skip_reason = Some("Skipped symlink or junction".into());
                        break;
                    }
                    src_meta = Some(meta);
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    skip_reason = Some("Not found in source repository".into());
                    break;
                }
                Err(e) => {
                    skip_reason = Some(format!("Cannot inspect source path: {e}"));
                    break;
                }
            }
        }
        if let Some(reason) = skip_reason {
            ctx.report.skipped.push((rel_path, reason));
            continue;
        }
        let Some(meta) = src_meta else {
            continue;
        };

        let mut cur_dst = dest_worktree.to_path_buf();
        let mut dst_symlink_blocked = false;
        for comp in rel_path.split('/') {
            cur_dst.push(comp);
            if let Ok(dmeta) = std::fs::symlink_metadata(&cur_dst)
                && is_symlink_or_junction(&dmeta)
            {
                dst_symlink_blocked = true;
                break;
            }
        }
        if dst_symlink_blocked {
            ctx.report
                .skipped
                .push((rel_path, "Destination contains symlink or junction".into()));
            continue;
        }

        if meta.is_dir() {
            ctx.copy_dir(&rel_path, &cur_src, &cur_dst);
        } else if meta.is_file() {
            if ctx.seen.insert(rel_path.clone()) {
                ctx.copy_file(&rel_path, &cur_src, &cur_dst, meta.len());
            }
        } else {
            ctx.report
                .skipped
                .push((rel_path, "Unsupported file type".into()));
        }
    }

    ctx.report
}

/// Options for spinning uncommitted changes or an existing stash out into a new worktree.
#[derive(Debug, Clone)]
pub struct SpinOutOptions {
    pub add_opts: AddWorktreeOptions,
    pub copy_patterns: Vec<String>,
    pub include_untracked: bool,
    pub from_existing_stash: Option<String>,
}

fn read_top_stash_sha(repo: &Path) -> Result<Option<String>, GitError> {
    let out = run_git_readonly(repo, ["rev-parse", "--verify", "--quiet", "stash@{0}"])?;
    if !out.success() {
        return Ok(None);
    }
    let sha = out.stdout.trim();
    if sha.is_empty() {
        Ok(None)
    } else {
        Ok(Some(sha.to_string()))
    }
}

fn parse_stash_selector_for_sha(stdout: &str, target_sha: &str) -> Option<String> {
    for line in stdout.lines() {
        let line = line.trim_end_matches('\r');
        let Some((selector, sha)) = line.split_once('\x1f') else {
            continue;
        };
        if sha.trim() == target_sha {
            let sel = selector.trim();
            if !sel.is_empty() {
                return Some(sel.to_string());
            }
        }
    }
    None
}

fn find_stash_selector_by_sha(repo: &Path, target_sha: &str) -> Result<Option<String>, GitError> {
    let out = run_git_readonly(repo, ["stash", "list", "--format=%gd%x1f%H"])?;
    if !out.success() {
        return Ok(None);
    }
    Ok(parse_stash_selector_for_sha(&out.stdout, target_sha))
}

fn append_warning(slot: &mut Option<String>, msg: String) {
    match slot {
        Some(existing) => {
            existing.push('\n');
            existing.push_str(&msg);
        }
        None => *slot = Some(msg),
    }
}

/// Spin out either an existing stash or the current uncommitted changes into a new worktree,
/// optionally seeding local ignored config files via `copy_ignored_files_to_worktree`.
pub fn spin_out_to_worktree(
    source_repo: &Path,
    opts: &SpinOutOptions,
) -> Result<(AddWorktreeResult, SeedIgnoredReport), GitError> {
    if !source_repo.join(".git").exists() {
        return Err(GitError::NotARepo(source_repo.to_path_buf()));
    }

    if let Some(ref_name) = opts.from_existing_stash.as_deref() {
        let valid_ref = validate_ref_arg(ref_name, "Stash reference")?;
        let mut result = add_worktree(source_repo, &opts.add_opts)?;
        let seed_report =
            copy_ignored_files_to_worktree(source_repo, &result.path, &opts.copy_patterns);
        if let Err(e) = apply_stash(&result.path, valid_ref) {
            append_warning(
                &mut result.warning,
                format!(
                    "Worktree created, but applying stash '{valid_ref}' reported an error: {e}"
                ),
            );
        }
        return Ok((result, seed_report));
    }

    // Spin out uncommitted changes safely: compare `stash@{0}` SHA before and after `save_stash`.
    let before_sha = read_top_stash_sha(source_repo)?;
    save_stash(
        source_repo,
        Some("subflow: spin-out to worktree"),
        opts.include_untracked,
    )?;
    let after_sha = read_top_stash_sha(source_repo)?;

    let Some(created_sha) = after_sha.filter(|sha| before_sha.as_deref() != Some(sha.as_str()))
    else {
        return Err(GitError::InvalidCommand(
            "No stashable changes were saved (enable 'Include untracked' if only untracked files exist)."
                .into(),
        ));
    };

    let mut result = match add_worktree(source_repo, &opts.add_opts) {
        Ok(res) => res,
        Err(add_err) => {
            let selector = find_stash_selector_by_sha(source_repo, &created_sha)
                .ok()
                .flatten();
            if let Some(sel) = selector {
                match pop_stash(source_repo, &sel) {
                    Ok(_) => return Err(add_err),
                    Err(pop_err) => {
                        return Err(GitError::InvalidCommand(format!(
                            "Failed to create worktree ({add_err}). Your changes remain preserved in {sel} (rollback pop failed: {pop_err})."
                        )));
                    }
                }
            }
            return Err(GitError::InvalidCommand(format!(
                "Failed to create worktree ({add_err}). Your changes were saved in stash commit {created_sha}."
            )));
        }
    };

    let seed_report =
        copy_ignored_files_to_worktree(source_repo, &result.path, &opts.copy_patterns);

    match apply_stash(&result.path, &created_sha) {
        Ok(_) => {
            if let Ok(Some(selector)) = find_stash_selector_by_sha(source_repo, &created_sha)
                && let Err(e) = drop_stash(source_repo, &selector)
            {
                append_warning(
                    &mut result.warning,
                    format!(
                        "Changes were applied to the new worktree, but dropping temporary stash '{selector}' failed: {e}"
                    ),
                );
            }
        }
        Err(e) => {
            let ref_label = find_stash_selector_by_sha(source_repo, &created_sha)
                .ok()
                .flatten()
                .unwrap_or_else(|| created_sha.clone());
            append_warning(
                &mut result.warning,
                format!(
                    "Worktree created, but applying stashed changes failed ({e}). Your changes are safely preserved in {ref_label}."
                ),
            );
        }
    }

    Ok((result, seed_report))
}

// ── v4.0 Coordinated Fleet Worktrees, Unpushed Guard, Disk, Recycle & Setup Hook ──

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SubmoduleBranchPolicy {
    #[default]
    LeaveDetached,
    AttachTrackedBranch,
    CreateMatchingBranch {
        branch: String,
        switch_if_exists: bool,
        only_ids: Option<Vec<String>>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmoduleBranchOutcome {
    pub id: String,
    pub ok: bool,
    pub message: String,
}

/// Apply a branch attachment/creation policy to initialized submodules inside `worktree_root`.
/// Uninitialized submodules are skipped cleanly without failing the operation.
pub fn apply_worktree_submodule_branch_policy(
    worktree_root: &Path,
    policy: &SubmoduleBranchPolicy,
) -> Result<Vec<SubmoduleBranchOutcome>, GitError> {
    if matches!(policy, SubmoduleBranchPolicy::LeaveDetached) {
        return Ok(Vec::new());
    }
    if let SubmoduleBranchPolicy::CreateMatchingBranch { branch, .. } = policy {
        let valid = validate_ref_arg(branch, "Submodule branch")?;
        if valid == "." {
            return Err(GitError::InvalidCommand(
                "Submodule branch cannot be '.'".into(),
            ));
        }
    }

    let snapshot = discover_repo(worktree_root)?;
    let mut outcomes = Vec::new();

    for sm in &snapshot.flat_submodules {
        if sm.state == InitState::Uninitialized || !sm.abs_path.join(".git").exists() {
            continue;
        }
        match policy {
            SubmoduleBranchPolicy::LeaveDetached => {}
            SubmoduleBranchPolicy::AttachTrackedBranch => {
                let tracked = sm
                    .tracked_branch
                    .as_deref()
                    .map(str::trim)
                    .filter(|b| !b.is_empty() && *b != "." && !b.starts_with('-'));
                let Some(branch) = tracked else {
                    outcomes.push(SubmoduleBranchOutcome {
                        id: sm.id.clone(),
                        ok: true,
                        message: "Skipped (no tracked branch configured in .gitmodules)".into(),
                    });
                    continue;
                };
                match run_git_checked(&sm.abs_path, ["checkout", branch, "--"]) {
                    Ok(_) => outcomes.push(SubmoduleBranchOutcome {
                        id: sm.id.clone(),
                        ok: true,
                        message: format!("Attached tracked branch '{branch}'"),
                    }),
                    Err(e) => outcomes.push(SubmoduleBranchOutcome {
                        id: sm.id.clone(),
                        ok: false,
                        message: e.to_string(),
                    }),
                }
            }
            SubmoduleBranchPolicy::CreateMatchingBranch {
                branch,
                switch_if_exists,
                only_ids,
            } => {
                if let Some(allowed) = only_ids
                    && !allowed.iter().any(|id| id == &sm.id)
                {
                    continue;
                }
                let valid = validate_ref_arg(branch, "Submodule branch")?;
                let exists = run_git_readonly(
                    &sm.abs_path,
                    [
                        "show-ref",
                        "--verify",
                        "--quiet",
                        &format!("refs/heads/{valid}"),
                    ],
                )
                .map(|o| o.success())
                .unwrap_or(false);

                let res = if exists {
                    if *switch_if_exists {
                        run_git_checked(&sm.abs_path, ["checkout", valid, "--"])
                    } else {
                        Err(GitError::InvalidCommand(format!(
                            "Branch '{valid}' already exists"
                        )))
                    }
                } else {
                    run_git_checked(&sm.abs_path, ["checkout", "-b", valid])
                };

                match res {
                    Ok(_) => outcomes.push(SubmoduleBranchOutcome {
                        id: sm.id.clone(),
                        ok: true,
                        message: if exists {
                            format!("Switched to existing branch '{valid}'")
                        } else {
                            format!("Created branch '{valid}'")
                        },
                    }),
                    Err(e) => outcomes.push(SubmoduleBranchOutcome {
                        id: sm.id.clone(),
                        ok: false,
                        message: e.to_string(),
                    }),
                }
            }
        }
    }

    Ok(outcomes)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorktreeSafetyReport {
    pub dirty_submodules: Vec<(String, usize)>,
    pub unpushed_submodules: Vec<(String, usize)>,
    pub total_unpushed_commits: usize,
}

impl WorktreeSafetyReport {
    pub fn has_risk(&self) -> bool {
        !self.dirty_submodules.is_empty() || self.total_unpushed_commits > 0
    }
}

fn count_unpushed_commits_in_repo(repo_path: &Path) -> usize {
    let branch_count = run_git_readonly(
        repo_path,
        ["rev-list", "--branches", "--not", "--remotes", "--count"],
    )
    .ok()
    .filter(|o| o.success())
    .and_then(|o| o.stdout.trim().parse::<usize>().ok())
    .unwrap_or(0);

    // Also catch unpushed commits made directly on a detached HEAD (very common in submodules).
    let detached_count = run_git_readonly(
        repo_path,
        [
            "rev-list",
            "HEAD",
            "--not",
            "--remotes",
            "--tags",
            "--count",
        ],
    )
    .ok()
    .filter(|o| o.success())
    .and_then(|o| o.stdout.trim().parse::<usize>().ok())
    .unwrap_or(0);

    branch_count.max(detached_count)
}

/// Inspect initialized submodules inside `worktree_root` for dirty files and unpushed commits
/// (covering both local branches and detached HEAD) before deleting per-worktree `.git/worktrees/<wt>/modules/`.
pub fn audit_worktree_submodule_safety(worktree_root: &Path) -> WorktreeSafetyReport {
    let mut report = WorktreeSafetyReport::default();
    let Ok(snapshot) = discover_repo(worktree_root) else {
        return report;
    };

    for sm in &snapshot.flat_submodules {
        if sm.state == InitState::Uninitialized || !sm.abs_path.join(".git").exists() {
            continue;
        }
        let dirty = run_git_readonly(&sm.abs_path, ["status", "--porcelain=v1", "-z"])
            .ok()
            .filter(|o| o.success())
            .map(|o| count_porcelain_v1_z_records(&o.stdout))
            .unwrap_or(0);
        if dirty > 0 {
            report.dirty_submodules.push((sm.id.clone(), dirty));
        }

        let unpushed = count_unpushed_commits_in_repo(&sm.abs_path);
        if unpushed > 0 {
            report.total_unpushed_commits = report.total_unpushed_commits.saturating_add(unpushed);
            report.unpushed_submodules.push((sm.id.clone(), unpushed));
        }
    }

    report
}

const DISK_WALK_MAX_DEPTH: usize = 16;
const DISK_WALK_MAX_ENTRIES: usize = 200_000;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorktreeDiskReport {
    pub total_bytes: u64,
    pub heavy_dirs: Vec<(String, u64)>,
    pub truncated: bool,
}

fn walk_dir_bytes(
    dir: &Path,
    depth: usize,
    entries_visited: &mut usize,
    truncated: &mut bool,
) -> u64 {
    if depth > DISK_WALK_MAX_DEPTH || *entries_visited >= DISK_WALK_MAX_ENTRIES {
        *truncated = true;
        return 0;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in rd.flatten() {
        *entries_visited += 1;
        if *entries_visited >= DISK_WALK_MAX_ENTRIES {
            *truncated = true;
            break;
        }
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if is_symlink_or_junction(&meta) {
            continue;
        }
        if meta.is_file() {
            total = total.saturating_add(meta.len());
        } else if meta.is_dir() {
            total =
                total.saturating_add(walk_dir_bytes(&path, depth + 1, entries_visited, truncated));
        }
    }
    total
}

/// Measure approximate disk usage of `worktree_root` safely (skipping symlinks/junctions with
/// depth and entry caps) and identify the heaviest top-level directories (`target/`, `node_modules/`, etc.).
pub fn measure_worktree_disk_bytes(worktree_root: &Path) -> WorktreeDiskReport {
    let mut report = WorktreeDiskReport::default();
    let Ok(rd) = std::fs::read_dir(worktree_root) else {
        return report;
    };
    let mut entries_visited = 0usize;
    let mut top_dirs: Vec<(String, u64)> = Vec::new();

    for entry in rd.flatten() {
        entries_visited += 1;
        if entries_visited >= DISK_WALK_MAX_ENTRIES {
            report.truncated = true;
            break;
        }
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if is_symlink_or_junction(&meta) {
            continue;
        }
        if meta.is_file() {
            report.total_bytes = report.total_bytes.saturating_add(meta.len());
        } else if meta.is_dir() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let dir_bytes = walk_dir_bytes(&path, 1, &mut entries_visited, &mut report.truncated);
            report.total_bytes = report.total_bytes.saturating_add(dir_bytes);
            if dir_bytes > 0 {
                top_dirs.push((name, dir_bytes));
            }
        }
    }

    top_dirs.sort_by_key(|a| std::cmp::Reverse(a.1));
    top_dirs.truncate(5);
    report.heavy_dirs = top_dirs;
    report
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorktreeBranchHealth {
    Active,
    MergedIntoDefault,
    UpstreamGone,
}

/// Resolve the repository's default branch ref by checking `refs/remotes/origin/HEAD` first,
/// followed by `refs/heads/main`, `refs/heads/master`, `refs/remotes/origin/main`, and
/// `refs/remotes/origin/master`. Returns `None` if no conventional default branch ref exists
/// (never silently falling back to `"HEAD"`).
pub fn resolve_default_branch_ref(repo_root: &Path) -> Option<String> {
    if let Ok(out) = run_git_readonly(
        repo_root,
        ["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"],
    ) && out.success()
    {
        let symref = out.stdout.trim();
        if !symref.is_empty()
            && run_git_readonly(
                repo_root,
                [
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("{symref}^{{commit}}"),
                ],
            )
            .is_ok_and(|o| o.success() && !o.stdout.trim().is_empty())
        {
            return Some(symref.to_string());
        }
    }

    const CANDIDATES: &[&str] = &[
        "refs/heads/main",
        "refs/heads/master",
        "refs/remotes/origin/main",
        "refs/remotes/origin/master",
    ];
    for candidate in CANDIDATES {
        if run_git_readonly(
            repo_root,
            [
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{candidate}^{{commit}}"),
            ],
        )
        .is_ok_and(|o| o.success() && !o.stdout.trim().is_empty())
        {
            return Some((*candidate).to_string());
        }
    }

    None
}

/// Detect whether `branch` has an upstream marked `: gone]` or is strictly merged into `default_ref`.
/// A fresh branch sitting at the exact same commit OID as `default_ref` is treated as `Active`
/// so newly created worktrees are never swept as merged.
pub fn detect_merged_or_gone_branch(
    repo: &Path,
    branch: &str,
    default_ref: &str,
) -> WorktreeBranchHealth {
    let Ok(valid_branch) = validate_ref_arg(branch, "Branch") else {
        return WorktreeBranchHealth::Active;
    };
    let branch_ref = format!("refs/heads/{valid_branch}");
    if let Ok(out) = run_git_readonly(
        repo,
        ["for-each-ref", "--format=%(upstream:track)", &branch_ref],
    ) && out.success()
        && out.stdout.contains("[gone]")
    {
        return WorktreeBranchHealth::UpstreamGone;
    }

    if let Ok(valid_default) = validate_ref_arg(default_ref, "Default ref")
        && valid_branch != valid_default
        && branch_ref != valid_default
        && let Ok(branch_rev) = run_git_readonly(
            repo,
            [
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{branch_ref}^{{commit}}"),
            ],
        )
        && branch_rev.success()
        && let Ok(default_rev) = run_git_readonly(
            repo,
            [
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{valid_default}^{{commit}}"),
            ],
        )
        && default_rev.success()
    {
        let branch_oid = branch_rev.stdout.trim();
        let default_oid = default_rev.stdout.trim();
        if !branch_oid.is_empty()
            && !default_oid.is_empty()
            && branch_oid != default_oid
            && let Ok(out) = run_git_readonly(
                repo,
                ["merge-base", "--is-ancestor", &branch_ref, valid_default],
            )
            && out.success()
        {
            return WorktreeBranchHealth::MergedIntoDefault;
        }
    }

    WorktreeBranchHealth::Active
}

/// Recycle a clean linked worktree onto `new_branch` (preserving warm ignored build caches like
/// `target/` or `node_modules/`). Rejects main worktree, locked worktrees, active repo root,
/// dirty working trees, and worktrees with unpushed submodule commits.
pub fn recycle_worktree(
    main_repo: &Path,
    worktree_root: &Path,
    new_branch: &str,
    start_point: Option<&str>,
    active_repo_root: Option<&Path>,
) -> Result<(), GitError> {
    let valid_branch = validate_ref_arg(new_branch, "New branch")?;
    if valid_branch == "." {
        return Err(GitError::InvalidCommand(
            "New branch name cannot be '.'".into(),
        ));
    }
    let valid_start = match start_point.map(str::trim).filter(|s| !s.is_empty()) {
        Some(sp) => {
            let s = validate_ref_arg(sp, "Start point")?;
            if s == "." {
                return Err(GitError::InvalidCommand("Start point cannot be '.'".into()));
            }
            Some(s)
        }
        None => None,
    };

    let target_key = canonical_worktree_key(worktree_root);
    if canonical_worktree_key(main_repo) == target_key {
        return Err(GitError::InvalidCommand(
            "Cannot recycle the main worktree; only linked worktrees can be recycled.".into(),
        ));
    }
    if let Some(active) = active_repo_root
        && canonical_worktree_key(active) == target_key
    {
        return Err(GitError::InvalidCommand(
            "Cannot recycle the currently active repository worktree.".into(),
        ));
    }

    if let Ok(worktrees) = list_worktrees(main_repo)
        && let Some(wt) = worktrees
            .iter()
            .find(|w| canonical_worktree_key(&w.path) == target_key)
    {
        if wt.is_main {
            return Err(GitError::InvalidCommand(
                "Cannot recycle the main worktree.".into(),
            ));
        }
        if wt.locked {
            return Err(GitError::InvalidCommand(
                "Cannot recycle a locked worktree. Unlock it first.".into(),
            ));
        }
    }

    let status_out = run_git_readonly_checked(worktree_root, ["status", "--porcelain=v1", "-z"])?;
    let dirty_count = count_porcelain_v1_z_records(&status_out);
    if dirty_count > 0 {
        return Err(GitError::InvalidCommand(format!(
            "Worktree has {dirty_count} uncommitted change(s). Commit, stash, or discard before recycling."
        )));
    }

    let safety = audit_worktree_submodule_safety(worktree_root);
    if safety.has_risk() {
        return Err(GitError::InvalidCommand(format!(
            "Worktree submodules have {} dirty repo(s) and {} unpushed commit(s). Push or clean before recycling.",
            safety.dirty_submodules.len(),
            safety.total_unpushed_commits
        )));
    }

    let branch_exists = run_git_readonly(
        worktree_root,
        [
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{valid_branch}"),
        ],
    )
    .map(|o| o.success())
    .unwrap_or(false);

    if branch_exists {
        run_git_checked(worktree_root, ["checkout", valid_branch, "--"])?;
    } else if let Some(sp) = valid_start {
        run_git_checked(worktree_root, ["checkout", "-b", valid_branch, sp])?;
    } else {
        run_git_checked(worktree_root, ["checkout", "-b", valid_branch])?;
    }

    Ok(())
}

/// Execute a configured per-repo post-create setup hook command inside `worktree_root` via
/// `cmd::spawn_streaming`, injecting `SUBFLOW_WORKTREE_PATH`, `SUBFLOW_MAIN_REPO_PATH`, and `SUBFLOW_BRANCH`.
pub fn run_worktree_setup_hook<F>(
    worktree_root: &Path,
    main_repo: &Path,
    branch: &str,
    hook: &WorktreeSetupHook,
    cancel_flag: Arc<AtomicBool>,
    on_line: F,
) -> Result<Option<i32>, GitError>
where
    F: Fn(LogLine) + Send + Sync + 'static,
{
    let cmd = hook.command.trim();
    if cmd.is_empty() {
        return Ok(Some(0));
    }
    let mut env_vars = HashMap::new();
    env_vars.insert(
        "SUBFLOW_WORKTREE_PATH".to_string(),
        worktree_root.to_string_lossy().into_owned(),
    );
    env_vars.insert(
        "SUBFLOW_MAIN_REPO_PATH".to_string(),
        main_repo.to_string_lossy().into_owned(),
    );
    env_vars.insert("SUBFLOW_BRANCH".to_string(), branch.to_string());

    spawn_streaming(
        worktree_root,
        hook.shell,
        cmd,
        &env_vars,
        cancel_flag,
        on_line,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_worktree_porcelain_full_stanzas() {
        let porcelain = "\
worktree C:/repos/my-app\r\n\
HEAD 1111111111111111111111111111111111111111\r\n\
branch refs/heads/main\r\n\
\r\n\
worktree C:/repos/my-app-feat\r\n\
HEAD 2222222222222222222222222222222222222222\r\n\
branch refs/heads/feature/auth\r\n\
locked on removable drive\r\n\
\r\n\
worktree C:/repos/my-app-detached\r\n\
HEAD 3333333333333333333333333333333333333333\r\n\
detached\r\n\
prunable gitdir file points to non-existent location\r\n\
\r\n\
worktree C:/repos/my-app-bare\r\n\
bare\r\n";

        let list = parse_worktree_porcelain(porcelain, Path::new(r"C:\repos\my-app-feat"));
        assert_eq!(list.len(), 4);

        assert!(list[0].is_main);
        assert!(!list[0].is_current);
        assert_eq!(list[0].branch.as_deref(), Some("main"));

        assert!(!list[1].is_main);
        assert!(list[1].is_current);
        assert_eq!(list[1].branch.as_deref(), Some("feature/auth"));
        assert!(list[1].locked);
        assert_eq!(list[1].lock_reason.as_deref(), Some("on removable drive"));

        assert!(list[2].is_detached);
        assert!(list[2].branch.is_none());
        assert!(list[2].prunable);
        assert!(list[2].prunable_reason.is_some());

        assert!(list[3].is_bare);
    }

    #[test]
    fn test_derive_worktree_folder_name_sanitizes_slashes_and_edge_cases() {
        assert_eq!(
            derive_worktree_folder_name("my-app", "feature/auth-v2"),
            "my-app-feature-auth-v2"
        );
        assert_eq!(derive_worktree_folder_name("my-app", "   "), "my-app-wt");
        assert_eq!(
            derive_worktree_folder_name("app", "bugfix/weird name!@#"),
            "app-bugfix-weird-name"
        );
    }

    #[test]
    fn test_worktree_validators_block_traversal_and_self_remove() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();

        // Path traversal rejected
        let bad_opts = AddWorktreeOptions {
            parent_dir: dir.path().to_path_buf(),
            folder_name: "../escape".into(),
            mode: WorktreeAddMode::DetachedHead { commit_ish: None },
            init_submodules: false,
            allow_file_protocol: false,
        };
        assert!(add_worktree(dir.path(), &bad_opts).is_err());

        // Self-remove rejected before invoking git
        let err = remove_worktree(dir.path(), dir.path(), true, true).unwrap_err();
        assert!(err.to_string().contains("currently active worktree"));
    }

    #[test]
    fn test_worktree_status_helpers_porcelain_z_and_ahead_behind_and_stash_selector() {
        assert_eq!(count_porcelain_v1_z_records(""), 0);
        // Modified + Untracked + Renamed (consumes orig_path) + Copied (consumes orig_path)
        let porcelain =
            " M src/main.rs\0?? notes.txt\0R  new_name.rs\0old_name.rs\0C  copy.rs\0orig.rs\0";
        assert_eq!(count_porcelain_v1_z_records(porcelain), 4);

        assert_eq!(parse_ahead_behind("3\t5\n"), (3, 5));
        assert_eq!(parse_ahead_behind("0\t0\r\n"), (0, 0));
        assert_eq!(parse_ahead_behind(""), (0, 0));

        let stash_list = "stash@{0}\x1faaaa1111\nstash@{1}\x1fbbbb2222\r\nstash@{2}\x1fcccc3333\n";
        assert_eq!(
            parse_stash_selector_for_sha(stash_list, "bbbb2222").as_deref(),
            Some("stash@{1}")
        );
        assert_eq!(parse_stash_selector_for_sha(stash_list, "dddd4444"), None);
    }

    #[test]
    fn test_copy_ignored_files_to_worktree_security_caps_and_optional_symlink() {
        let src_dir = tempfile::tempdir().unwrap();
        let dst_dir = tempfile::tempdir().unwrap();

        std::fs::write(src_dir.path().join(".env"), "SECRET=1").unwrap();
        std::fs::create_dir_all(src_dir.path().join(".vscode")).unwrap();
        std::fs::write(
            src_dir.path().join(".vscode").join("settings.json"),
            r#"{"editor.tabSize":4}"#,
        )
        .unwrap();
        std::fs::write(src_dir.path().join("existing.env"), "FROM_SOURCE").unwrap();
        std::fs::write(dst_dir.path().join("existing.env"), "KEEP_EXISTING").unwrap();

        std::fs::create_dir_all(src_dir.path().join("target").join("debug")).unwrap();
        std::fs::write(
            src_dir.path().join("target").join("debug").join("app.bin"),
            b"bin",
        )
        .unwrap();
        std::fs::create_dir_all(
            src_dir
                .path()
                .join("nested")
                .join("node_modules")
                .join("pkg"),
        )
        .unwrap();
        std::fs::write(
            src_dir
                .path()
                .join("nested")
                .join("node_modules")
                .join("pkg")
                .join("index.js"),
            "module.exports = {};",
        )
        .unwrap();

        // 26 MB sparse/zero-extended file (> 25 MB per-file cap)
        let huge_path = src_dir.path().join("huge.bin");
        let huge_file = std::fs::File::create(&huge_path).unwrap();
        huge_file.set_len(26 * 1024 * 1024).unwrap();
        drop(huge_file);

        // Best-effort symlink check (Windows requires Developer Mode or Admin privileges)
        let sym_path = src_dir.path().join("sym.env");
        #[cfg(windows)]
        let sym_res = std::os::windows::fs::symlink_file(src_dir.path().join(".env"), &sym_path);
        #[cfg(unix)]
        let sym_res = std::os::unix::fs::symlink(src_dir.path().join(".env"), &sym_path);

        let mut symlink_created = false;
        match sym_res {
            Ok(()) => symlink_created = true,
            Err(e)
                if e.kind() == std::io::ErrorKind::PermissionDenied
                    || e.raw_os_error() == Some(1314) =>
            {
                // Unprivileged Windows account without Developer Mode — skip symlink subcheck.
            }
            Err(e) => panic!("unexpected symlink error: {e}"),
        }

        let mut patterns: Vec<String> = vec![
            ".env".into(),
            ".vscode/settings.json".into(),
            "../escape.env".into(),
            "/abs/path.env".into(),
            "target/debug/app.bin".into(),
            "nested/node_modules/pkg/index.js".into(),
            "huge.bin".into(),
            "existing.env".into(),
            "missing.env".into(),
        ];
        if symlink_created {
            patterns.push("sym.env".into());
        }

        let report = copy_ignored_files_to_worktree(src_dir.path(), dst_dir.path(), &patterns);

        assert_eq!(
            report.copied,
            vec![".env".to_string(), ".vscode/settings.json".to_string()]
        );
        assert_eq!(
            std::fs::read_to_string(dst_dir.path().join(".env")).unwrap(),
            "SECRET=1"
        );
        assert_eq!(
            std::fs::read_to_string(dst_dir.path().join(".vscode").join("settings.json")).unwrap(),
            r#"{"editor.tabSize":4}"#
        );
        assert_eq!(
            std::fs::read_to_string(dst_dir.path().join("existing.env")).unwrap(),
            "KEEP_EXISTING"
        );
        assert!(!dst_dir.path().join("target").exists());
        assert!(!dst_dir.path().join("nested").exists());
        assert!(!dst_dir.path().join("huge.bin").exists());

        assert!(report.skipped.iter().any(|(p, _)| p == "../escape.env"));
        assert!(report.skipped.iter().any(|(p, _)| p == "/abs/path.env"));
        assert!(
            report
                .skipped
                .iter()
                .any(|(p, _)| p == "target/debug/app.bin")
        );
        assert!(
            report
                .skipped
                .iter()
                .any(|(p, _)| p == "nested/node_modules/pkg/index.js")
        );
        assert!(report.skipped.iter().any(|(p, _)| p == "huge.bin"));
        assert!(report.skipped.iter().any(|(p, _)| p == "existing.env"));
        assert!(report.skipped.iter().any(|(p, _)| p == "missing.env"));

        if symlink_created {
            assert!(std::fs::symlink_metadata(dst_dir.path().join("sym.env")).is_err());
            assert!(
                report
                    .skipped
                    .iter()
                    .any(|(p, reason)| p == "sym.env" && reason.to_lowercase().contains("symlink"))
            );
        }
    }

    #[test]
    fn test_spin_out_to_worktree_protects_preexisting_stash_and_moves_changes_and_badges() {
        let tmp = tempfile::tempdir().unwrap();
        let parent = tmp.path();
        let repo = parent.join("main-repo");
        std::fs::create_dir_all(&repo).unwrap();

        run_git_checked(&repo, ["init"]).unwrap();
        run_git_checked(&repo, ["config", "user.name", "SubFlow Test"]).unwrap();
        run_git_checked(&repo, ["config", "user.email", "test@subflow.local"]).unwrap();
        run_git_checked(&repo, ["config", "commit.gpgsign", "false"]).unwrap();

        std::fs::write(repo.join(".gitignore"), ".env\n").unwrap();
        std::fs::write(repo.join("README.md"), "initial").unwrap();
        run_git_checked(&repo, ["add", ".gitignore", "README.md"]).unwrap();
        run_git_checked(&repo, ["commit", "-m", "initial commit"]).unwrap();

        // Create a pre-existing unrelated stash that MUST NOT be touched when nothing new is saved.
        std::fs::write(repo.join("README.md"), "unrelated-stash-content").unwrap();
        save_stash(&repo, Some("pre-existing unrelated stash"), false).unwrap();
        let preexisting_sha = read_top_stash_sha(&repo).unwrap().unwrap();

        // Only an untracked file exists and `include_untracked == false`: spin-out must refuse.
        std::fs::write(repo.join("only_untracked.txt"), "hello untracked").unwrap();
        let blocked_opts = SpinOutOptions {
            add_opts: AddWorktreeOptions {
                parent_dir: parent.to_path_buf(),
                folder_name: "spin-untracked-fail".into(),
                mode: WorktreeAddMode::NewBranch {
                    branch: "spin-untracked-fail".into(),
                    start_point: None,
                    track: false,
                },
                init_submodules: false,
                allow_file_protocol: false,
            },
            copy_patterns: vec![".env".into()],
            include_untracked: false,
            from_existing_stash: None,
        };
        let err = spin_out_to_worktree(&repo, &blocked_opts).unwrap_err();
        assert!(err.to_string().contains("No stashable changes were saved"));
        assert_eq!(
            read_top_stash_sha(&repo).unwrap().as_deref(),
            Some(preexisting_sha.as_str())
        );
        assert!(!parent.join("spin-untracked-fail").exists());

        // Now create an ignored `.env`, modify tracked `README.md`, and spin out with untracked included.
        std::fs::write(repo.join(".env"), "LOCAL=1").unwrap();
        std::fs::write(repo.join("README.md"), "modified-for-spinout").unwrap();

        let spin_opts = SpinOutOptions {
            add_opts: AddWorktreeOptions {
                parent_dir: parent.to_path_buf(),
                folder_name: "spin-feat-wt".into(),
                mode: WorktreeAddMode::NewBranch {
                    branch: "spin-feat".into(),
                    start_point: None,
                    track: false,
                },
                init_submodules: false,
                allow_file_protocol: false,
            },
            copy_patterns: vec![".env".into()],
            include_untracked: true,
            from_existing_stash: None,
        };
        let (res, seed_report) = spin_out_to_worktree(&repo, &spin_opts).unwrap();
        assert!(res.warning.is_none());
        assert_eq!(seed_report.copied, vec![".env".to_string()]);
        assert_eq!(
            std::fs::read_to_string(res.path.join(".env")).unwrap(),
            "LOCAL=1"
        );
        assert_eq!(
            std::fs::read_to_string(res.path.join("README.md")).unwrap(),
            "modified-for-spinout"
        );
        assert_eq!(
            std::fs::read_to_string(res.path.join("only_untracked.txt")).unwrap(),
            "hello untracked"
        );
        // Source repo is clean again and pre-existing stash is still intact at the top!
        assert_eq!(
            std::fs::read_to_string(repo.join("README.md")).unwrap(),
            "initial"
        );
        assert!(!repo.join("only_untracked.txt").exists());
        assert_eq!(
            read_top_stash_sha(&repo).unwrap().as_deref(),
            Some(preexisting_sha.as_str())
        );

        // Verify live status badges for main and linked worktrees.
        let worktrees = list_worktrees(&repo).unwrap();
        let badges = enrich_worktree_statuses(&worktrees);
        let main_wt = worktrees.iter().find(|w| w.is_main).unwrap();
        let feat_wt = worktrees
            .iter()
            .find(|w| w.branch.as_deref() == Some("spin-feat"))
            .unwrap();
        let main_badge = badges.get(&normalize_repo_key(&main_wt.path)).unwrap();
        assert_eq!(main_badge.dirty_count, 0);
        assert_eq!(main_badge.ahead, 0);
        assert_eq!(main_badge.behind, 0);
        assert_eq!(main_badge.drifted_submodules, 0);

        let feat_badge = badges.get(&normalize_repo_key(&feat_wt.path)).unwrap();
        assert_eq!(feat_badge.dirty_count, 2);

        // Spin out from existing stash (`stash@{0}`) without dropping it.
        let from_stash_opts = SpinOutOptions {
            add_opts: AddWorktreeOptions {
                parent_dir: parent.to_path_buf(),
                folder_name: "from-stash-wt".into(),
                mode: WorktreeAddMode::NewBranch {
                    branch: "from-stash-branch".into(),
                    start_point: None,
                    track: false,
                },
                init_submodules: false,
                allow_file_protocol: false,
            },
            copy_patterns: vec![],
            include_untracked: false,
            from_existing_stash: Some("stash@{0}".into()),
        };
        let (res2, _) = spin_out_to_worktree(&repo, &from_stash_opts).unwrap();
        assert!(res2.warning.is_none());
        assert_eq!(
            std::fs::read_to_string(res2.path.join("README.md")).unwrap(),
            "unrelated-stash-content"
        );
        assert_eq!(
            read_top_stash_sha(&repo).unwrap().as_deref(),
            Some(preexisting_sha.as_str())
        );
    }

    #[test]
    fn test_v4_worktree_disk_branch_health_recycle_and_setup_hook() {
        let tmp = tempfile::tempdir().unwrap();
        let parent = tmp.path();
        let repo = parent.join("main-repo");
        std::fs::create_dir_all(&repo).unwrap();
        run_git_checked(&repo, ["init", "-b", "main"]).unwrap();
        run_git_checked(&repo, ["config", "user.name", "SubFlow"]).unwrap();
        run_git_checked(&repo, ["config", "user.email", "t@subflow.local"]).unwrap();
        run_git_checked(&repo, ["config", "commit.gpgsign", "false"]).unwrap();
        std::fs::write(repo.join(".gitignore"), "target/\n").unwrap();
        std::fs::write(repo.join("lib.rs"), "pub fn a() {}\n").unwrap();
        run_git_checked(&repo, ["add", "--", ".gitignore", "lib.rs"]).unwrap();
        run_git_checked(&repo, ["commit", "-m", "init"]).unwrap();

        // Create linked worktree
        let wt_res = add_worktree(
            &repo,
            &AddWorktreeOptions {
                parent_dir: parent.to_path_buf(),
                folder_name: "wt-feat".into(),
                mode: WorktreeAddMode::NewBranch {
                    branch: "feat-old".into(),
                    start_point: None,
                    track: false,
                },
                init_submodules: false,
                allow_file_protocol: false,
            },
        )
        .unwrap();

        // Write ignored build cache file and measure disk usage
        std::fs::create_dir_all(wt_res.path.join("target")).unwrap();
        std::fs::write(
            wt_res.path.join("target").join("cache.bin"),
            vec![1u8; 4096],
        )
        .unwrap();
        let disk = measure_worktree_disk_bytes(&wt_res.path);
        assert!(disk.total_bytes >= 4096);
        assert!(disk.heavy_dirs.iter().any(|(d, _)| d == "target"));

        // Branch health: fresh branch sitting at main (same OID) must remain Active
        assert_eq!(
            detect_merged_or_gone_branch(&repo, "feat-old", "main"),
            WorktreeBranchHealth::Active
        );

        // Guard: cannot recycle main worktree or active repo root
        assert!(recycle_worktree(&repo, &repo, "feat-new", None, None).is_err());
        assert!(
            recycle_worktree(&repo, &wt_res.path, "feat-new", None, Some(&wt_res.path)).is_err()
        );

        // Recycle succeeds and preserves ignored target/cache.bin
        recycle_worktree(&repo, &wt_res.path, "feat-new", None, Some(&repo)).unwrap();
        assert!(wt_res.path.join("target").join("cache.bin").exists());
        let branch =
            run_git_readonly_checked(&wt_res.path, ["symbolic-ref", "--short", "HEAD"]).unwrap();
        assert_eq!(branch.trim(), "feat-new");

        // Post-create setup hook runs with SUBFLOW_BRANCH env var
        let hook = WorktreeSetupHook {
            command: "git status -s".into(),
            shell: crate::git::ShellMode::DirectGit,
            enabled: true,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let exit = run_worktree_setup_hook(&wt_res.path, &repo, "feat-new", &hook, cancel, |_| {})
            .unwrap();
        assert_eq!(exit, Some(0));

        // Safety report on repo without submodules is clean
        let safety = audit_worktree_submodule_safety(&wt_res.path);
        assert!(!safety.has_risk());
    }

    #[test]
    fn test_detect_merged_or_gone_branch_and_resolve_default_branch_ref() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();

        run_git_checked(&repo, ["init", "-b", "trunk"]).unwrap();
        run_git_checked(&repo, ["config", "user.name", "SubFlow"]).unwrap();
        run_git_checked(&repo, ["config", "user.email", "t@subflow.local"]).unwrap();
        run_git_checked(&repo, ["config", "commit.gpgsign", "false"]).unwrap();
        std::fs::write(repo.join("f.txt"), "c1\n").unwrap();
        run_git_checked(&repo, ["add", "--", "f.txt"]).unwrap();
        run_git_checked(&repo, ["commit", "-m", "c1"]).unwrap();

        // No origin/HEAD, main, or master -> returns None (never falls back to "HEAD")
        assert_eq!(resolve_default_branch_ref(&repo), None);

        // Create `main` branch -> resolves `refs/heads/main`
        run_git_checked(&repo, ["checkout", "-b", "main"]).unwrap();
        assert_eq!(
            resolve_default_branch_ref(&repo),
            Some("refs/heads/main".to_string())
        );

        // Fresh branch sitting right at `main` (0 unique commits, equal OID) -> Active, NOT MergedIntoDefault
        run_git_checked(&repo, ["branch", "feat-fresh", "main"]).unwrap();
        assert_eq!(
            detect_merged_or_gone_branch(&repo, "feat-fresh", "refs/heads/main"),
            WorktreeBranchHealth::Active
        );
        assert_eq!(
            detect_merged_or_gone_branch(&repo, "main", "refs/heads/main"),
            WorktreeBranchHealth::Active
        );

        // Feature branch with unique commit, then merged into `main` via `--no-ff`
        run_git_checked(&repo, ["checkout", "-b", "feat-merged", "main"]).unwrap();
        std::fs::write(repo.join("feat.txt"), "feature\n").unwrap();
        run_git_checked(&repo, ["add", "--", "feat.txt"]).unwrap();
        run_git_checked(&repo, ["commit", "-m", "feat work"]).unwrap();
        // Before merge -> Active
        assert_eq!(
            detect_merged_or_gone_branch(&repo, "feat-merged", "refs/heads/main"),
            WorktreeBranchHealth::Active
        );

        run_git_checked(&repo, ["checkout", "main"]).unwrap();
        run_git_checked(
            &repo,
            ["merge", "--no-ff", "feat-merged", "-m", "merge feat-merged"],
        )
        .unwrap();

        // After `main` advances / merges: both `feat-merged` and strictly-behind `feat-fresh` are MergedIntoDefault
        assert_eq!(
            detect_merged_or_gone_branch(&repo, "feat-merged", "refs/heads/main"),
            WorktreeBranchHealth::MergedIntoDefault
        );
        assert_eq!(
            detect_merged_or_gone_branch(&repo, "feat-fresh", "refs/heads/main"),
            WorktreeBranchHealth::MergedIntoDefault
        );

        // Setting `refs/remotes/origin/HEAD` takes highest precedence
        run_git_checked(&repo, ["update-ref", "refs/remotes/origin/trunk", "trunk"]).unwrap();
        run_git_checked(
            &repo,
            [
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/trunk",
            ],
        )
        .unwrap();
        assert_eq!(
            resolve_default_branch_ref(&repo),
            Some("refs/remotes/origin/trunk".to_string())
        );
    }
}
