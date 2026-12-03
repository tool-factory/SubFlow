use crate::config::normalize_repo_key;
use crate::git::cmd::{
    run_git_checked, run_git_readonly, validate_ref_arg, validate_relative_subpath,
};
use crate::git::stash::save_stash;
use crate::git::{BranchState, GitError, InitState, RepoSnapshot};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const FLEET_SNAPSHOT_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubmoduleSnapshotEntry {
    pub id: String,
    pub path: String,
    pub depth: usize,
    pub recorded_sha: String,
    pub head_sha: String,
    pub branch: Option<String>,
    pub dirty: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FleetSnapshot {
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    pub created_at: String,
    pub repo_key: String,
    pub root_sha: String,
    pub root_branch: Option<String>,
    pub root_dirty: bool,
    pub submodules: Vec<SubmoduleSnapshotEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapshotEntryDiffStatus {
    Matched,
    Drifted {
        ahead: usize,
        behind: usize,
    },
    BranchChanged {
        saved: Option<String>,
        live: Option<String>,
    },
    Added,
    Removed,
    Dirty,
    MissingObject,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotEntryDiff {
    pub id: String,
    pub path: String,
    pub saved_sha: Option<String>,
    pub live_sha: Option<String>,
    pub status: SnapshotEntryDiffStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FleetSnapshotDiff {
    pub snapshot_id: String,
    pub snapshot_name: String,
    pub root_saved_sha: String,
    pub root_live_sha: String,
    pub root_status: SnapshotEntryDiffStatus,
    pub entries: Vec<SnapshotEntryDiff>,
    pub drifted_count: usize,
    pub dirty_count: usize,
    pub missing_count: usize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RestoreSnapshotOptions {
    pub use_recorded_sha: bool,
    pub auto_stash: bool,
    pub fetch_missing: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RestoreSnapshotReport {
    pub restored: Vec<String>,
    pub stashed: Vec<String>,
    pub skipped: Vec<String>,
}

fn sanitize_snapshot_id(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "snapshot".to_string()
    } else {
        trimmed
    }
}

/// Capture an immutable in-memory snapshot of root + all submodules from `snapshot`.
pub fn capture_fleet_snapshot(snapshot: &RepoSnapshot, name: String) -> FleetSnapshot {
    let now = Utc::now();
    let display_name = if name.trim().is_empty() {
        format!("Snapshot {}", now.format("%Y-%m-%d %H:%M"))
    } else {
        name.trim().to_string()
    };
    let id = format!(
        "{}-{}",
        now.format("%Y%m%d%H%M%S%3f"),
        sanitize_snapshot_id(&display_name)
    );
    let repo_key = normalize_repo_key(&snapshot.root_path)
        .to_string_lossy()
        .into_owned();
    let root_branch = match &snapshot.branch {
        BranchState::Branch(b) => Some(b.clone()),
        _ => None,
    };
    let root_dirty =
        snapshot.staged_count > 0 || snapshot.unstaged_count > 0 || snapshot.untracked_count > 0;

    let mut submodules: Vec<SubmoduleSnapshotEntry> = snapshot
        .flat_submodules
        .iter()
        .map(|sm| SubmoduleSnapshotEntry {
            id: sm.id.clone(),
            path: sm.id.clone(),
            depth: sm.depth,
            recorded_sha: sm.recorded_sha.clone(),
            head_sha: sm
                .head_sha
                .clone()
                .unwrap_or_else(|| sm.recorded_sha.clone()),
            branch: match &sm.branch {
                BranchState::Branch(b) => Some(b.clone()),
                _ => None,
            },
            dirty: sm.is_dirty(),
        })
        .collect();
    submodules.sort_by(|a, b| a.depth.cmp(&b.depth).then_with(|| a.id.cmp(&b.id)));

    FleetSnapshot {
        schema_version: FLEET_SNAPSHOT_SCHEMA_VERSION,
        id,
        name: display_name,
        created_at: now.to_rfc3339(),
        repo_key,
        root_sha: snapshot.head_sha.clone(),
        root_branch,
        root_dirty,
        submodules,
    }
}

fn atomic_write_json(path: &Path, json: &str) -> Result<(), GitError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp_name = format!(
        "{}.tmp.{}.{}",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("snapshot.json"),
        std::process::id(),
        Utc::now().timestamp_nanos_opt().unwrap_or(0)
    );
    let tmp_path = path.with_file_name(tmp_name);
    let write_res = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp_path)?;
        f.write_all(json.as_bytes())?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(GitError::Io(e));
    }
    if let Err(err) = std::fs::rename(&tmp_path, path) {
        #[cfg(windows)]
        {
            if path.exists() {
                let _ = std::fs::remove_file(path);
                if std::fs::rename(&tmp_path, path).is_ok() {
                    return Ok(());
                }
            }
        }
        let _ = std::fs::remove_file(&tmp_path);
        return Err(GitError::Io(err));
    }
    Ok(())
}

/// Atomically persist a `FleetSnapshot` inside `dir` (user OS config dir — never in user repos, `INV-2`).
pub fn save_snapshot_to_dir(dir: &Path, snap: &FleetSnapshot) -> Result<PathBuf, GitError> {
    let file_name = format!("{}.json", sanitize_snapshot_id(&snap.id));
    let target = dir.join(file_name);
    let json = serde_json::to_string_pretty(snap)
        .map_err(|e| GitError::InvalidCommand(format!("Failed serializing snapshot: {e}")))?;
    atomic_write_json(&target, &json)?;
    Ok(target)
}

/// Load all persisted snapshots belonging to `repo_root` from `dir`, sorted newest-first.
pub fn load_snapshots_for_repo(dir: &Path, repo_root: &Path) -> Vec<FleetSnapshot> {
    let key = normalize_repo_key(repo_root).to_string_lossy().into_owned();
    let canon_key = std::fs::canonicalize(repo_root)
        .ok()
        .map(|p| normalize_repo_key(&p).to_string_lossy().into_owned());
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut snaps = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(snap) = serde_json::from_str::<FleetSnapshot>(&raw) else {
            continue;
        };
        if snap.repo_key == key || canon_key.as_deref() == Some(snap.repo_key.as_str()) {
            snaps.push(snap);
        }
    }
    snaps.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    snaps
}

pub fn delete_snapshot(dir: &Path, snapshot_id: &str) -> Result<(), GitError> {
    let target = dir.join(format!("{}.json", sanitize_snapshot_id(snapshot_id)));
    if target.exists() {
        std::fs::remove_file(target)?;
    }
    Ok(())
}

pub fn export_snapshot_json(path: &Path, snap: &FleetSnapshot) -> Result<(), GitError> {
    let json = serde_json::to_string_pretty(snap)
        .map_err(|e| GitError::InvalidCommand(format!("Failed serializing snapshot: {e}")))?;
    atomic_write_json(path, &json)
}

fn validate_snapshot_subpath(raw_path: &str, sub_id: &str) -> Result<String, GitError> {
    let trimmed = raw_path.trim();
    let label = format!("Submodule path for '{sub_id}'");
    if trimmed.is_empty() {
        return Err(GitError::InvalidCommand(format!("{label} cannot be empty")));
    }
    if trimmed.starts_with('/') || trimmed.starts_with('\\') {
        return Err(GitError::InvalidCommand(format!(
            "{label} must be a relative path inside the repository: '{raw_path}'"
        )));
    }
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(GitError::InvalidCommand(format!(
            "{label} cannot contain a Windows drive prefix: '{raw_path}'"
        )));
    }
    validate_relative_subpath(trimmed, &label)
}

pub fn import_snapshot_json(path: &Path) -> Result<FleetSnapshot, GitError> {
    let raw = std::fs::read_to_string(path)?;
    let snap: FleetSnapshot = serde_json::from_str(&raw)
        .map_err(|e| GitError::InvalidCommand(format!("Invalid fleet snapshot JSON: {e}")))?;
    for sub in &snap.submodules {
        validate_snapshot_subpath(&sub.path, &sub.id)?;
    }
    Ok(snap)
}

fn commit_exists(repo: &Path, sha: &str) -> bool {
    if sha.is_empty() || validate_ref_arg(sha, "Commit SHA").is_err() {
        return false;
    }
    run_git_readonly(repo, ["cat-file", "-e", &format!("{sha}^{{commit}}")])
        .map(|o| o.success())
        .unwrap_or(false)
}

fn rev_list_ahead_behind(repo: &Path, saved_sha: &str, live_sha: &str) -> (usize, usize) {
    if validate_ref_arg(saved_sha, "Saved SHA").is_err()
        || validate_ref_arg(live_sha, "Live SHA").is_err()
    {
        return (0, 0);
    }
    let range = format!("{saved_sha}...{live_sha}");
    let Ok(out) = run_git_readonly(repo, ["rev-list", "--left-right", "--count", &range]) else {
        return (0, 0);
    };
    if !out.success() {
        return (0, 0);
    }
    let mut parts = out.stdout.split_whitespace();
    let behind = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let ahead = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    (ahead, behind)
}

/// Diff a saved `FleetSnapshot` against a live `RepoSnapshot`.
pub fn diff_fleet_snapshot(saved: &FleetSnapshot, live: &RepoSnapshot) -> FleetSnapshotDiff {
    let live_root_dirty =
        live.staged_count > 0 || live.unstaged_count > 0 || live.untracked_count > 0;
    let live_root_branch = match &live.branch {
        BranchState::Branch(b) => Some(b.clone()),
        _ => None,
    };

    let root_status = if live_root_dirty {
        SnapshotEntryDiffStatus::Dirty
    } else if saved.root_sha != live.head_sha {
        if live.root_path.join(".git").exists() && !commit_exists(&live.root_path, &saved.root_sha)
        {
            SnapshotEntryDiffStatus::MissingObject
        } else {
            let (ahead, behind) = if live.root_path.join(".git").exists() {
                rev_list_ahead_behind(&live.root_path, &saved.root_sha, &live.head_sha)
            } else {
                (0, 0)
            };
            SnapshotEntryDiffStatus::Drifted { ahead, behind }
        }
    } else if saved.root_branch != live_root_branch {
        SnapshotEntryDiffStatus::BranchChanged {
            saved: saved.root_branch.clone(),
            live: live_root_branch,
        }
    } else {
        SnapshotEntryDiffStatus::Matched
    };

    let live_map: HashMap<&str, &crate::git::SubmoduleNode> = live
        .flat_submodules
        .iter()
        .map(|s| (s.id.as_str(), s))
        .collect();
    let mut seen_ids: HashSet<&str> = HashSet::new();
    let mut entries = Vec::new();
    let mut drifted_count = 0usize;
    let mut dirty_count = usize::from(matches!(root_status, SnapshotEntryDiffStatus::Dirty));
    let mut missing_count = usize::from(matches!(
        root_status,
        SnapshotEntryDiffStatus::MissingObject
    ));
    if matches!(root_status, SnapshotEntryDiffStatus::Drifted { .. }) {
        drifted_count += 1;
    }

    for entry in &saved.submodules {
        seen_ids.insert(entry.id.as_str());
        let Some(live_sm) = live_map.get(entry.id.as_str()) else {
            drifted_count += 1;
            entries.push(SnapshotEntryDiff {
                id: entry.id.clone(),
                path: entry.path.clone(),
                saved_sha: Some(entry.head_sha.clone()),
                live_sha: None,
                status: SnapshotEntryDiffStatus::Removed,
            });
            continue;
        };

        let live_sha = live_sm
            .head_sha
            .clone()
            .unwrap_or_else(|| live_sm.recorded_sha.clone());
        let live_branch = match &live_sm.branch {
            BranchState::Branch(b) => Some(b.clone()),
            _ => None,
        };

        let status = if live_sm.is_dirty() {
            dirty_count += 1;
            SnapshotEntryDiffStatus::Dirty
        } else if live_sha != entry.head_sha {
            let initialized =
                live_sm.state != InitState::Uninitialized && live_sm.abs_path.join(".git").exists();
            if initialized && !commit_exists(&live_sm.abs_path, &entry.head_sha) {
                missing_count += 1;
                SnapshotEntryDiffStatus::MissingObject
            } else {
                drifted_count += 1;
                let (ahead, behind) = if initialized {
                    rev_list_ahead_behind(&live_sm.abs_path, &entry.head_sha, &live_sha)
                } else {
                    (0, 0)
                };
                SnapshotEntryDiffStatus::Drifted { ahead, behind }
            }
        } else if entry.branch != live_branch {
            SnapshotEntryDiffStatus::BranchChanged {
                saved: entry.branch.clone(),
                live: live_branch,
            }
        } else {
            SnapshotEntryDiffStatus::Matched
        };

        entries.push(SnapshotEntryDiff {
            id: entry.id.clone(),
            path: entry.path.clone(),
            saved_sha: Some(entry.head_sha.clone()),
            live_sha: Some(live_sha),
            status,
        });
    }

    for live_sm in &live.flat_submodules {
        if !seen_ids.contains(live_sm.id.as_str()) {
            drifted_count += 1;
            entries.push(SnapshotEntryDiff {
                id: live_sm.id.clone(),
                path: live_sm.id.clone(),
                saved_sha: None,
                live_sha: live_sm.head_sha.clone(),
                status: SnapshotEntryDiffStatus::Added,
            });
        }
    }

    FleetSnapshotDiff {
        snapshot_id: saved.id.clone(),
        snapshot_name: saved.name.clone(),
        root_saved_sha: saved.root_sha.clone(),
        root_live_sha: live.head_sha.clone(),
        root_status,
        entries,
        drifted_count,
        dirty_count,
        missing_count,
    }
}

fn is_repo_dirty(repo_path: &Path) -> Result<bool, GitError> {
    // Ignore submodule drift/dirty markers on parent repos because each submodule is checked
    // and restored individually.
    let status = run_git_readonly(
        repo_path,
        ["status", "--porcelain=v1", "--ignore-submodules=all", "-z"],
    )?;
    Ok(status.success() && !status.stdout.is_empty())
}

fn stash_if_dirty(
    repo_path: &Path,
    label: &str,
    report: &mut RestoreSnapshotReport,
) -> Result<(), GitError> {
    if is_repo_dirty(repo_path)? {
        save_stash(
            repo_path,
            Some(&format!("subflow-snapshot-restore:{label}")),
            true,
        )?;
        report.stashed.push(label.to_string());
    }
    Ok(())
}

fn ensure_commit_available(
    repo_path: &Path,
    sha: &str,
    label: &str,
    fetch_missing: bool,
) -> Result<(), GitError> {
    validate_ref_arg(sha, "Snapshot commit SHA")?;
    if commit_exists(repo_path, sha) {
        return Ok(());
    }
    if fetch_missing {
        let _ = run_git_checked(repo_path, ["fetch", "--all", "--tags"]);
        if commit_exists(repo_path, sha) {
            return Ok(());
        }
    }
    Err(GitError::InvalidCommand(format!(
        "Snapshot commit '{sha}' is missing in '{label}'. Fetch remotes or enable 'Fetch missing'."
    )))
}

struct SubmoduleRestorePlan<'a> {
    sub: &'a SubmoduleSnapshotEntry,
    abs_path: PathBuf,
    initialized: bool,
    target_sha: &'a str,
}

/// Restore `repo_root` and its submodules top-down by depth to the exact commits captured in `snap`.
pub fn restore_fleet_snapshot(
    repo_root: &Path,
    snap: &FleetSnapshot,
    opts: RestoreSnapshotOptions,
) -> Result<RestoreSnapshotReport, GitError> {
    if !repo_root.join(".git").exists() {
        return Err(GitError::NotARepo(repo_root.to_path_buf()));
    }

    let mut sorted_subs = snap.submodules.clone();
    sorted_subs.sort_by(|a, b| a.depth.cmp(&b.depth).then_with(|| a.id.cmp(&b.id)));

    // Phase 1 (strictly read-only preflight): validate every submodule path and target SHA,
    // verify cleanliness across root + initialized submodules when `!opts.auto_stash`, and
    // verify commit availability when `!opts.fetch_missing`. Abort with zero mutations on any error.
    validate_ref_arg(&snap.root_sha, "Snapshot commit SHA")?;
    let mut plans = Vec::with_capacity(sorted_subs.len());
    for sub in &sorted_subs {
        let safe_rel = validate_snapshot_subpath(&sub.path, &sub.id)?;
        let abs_path = repo_root.join(&safe_rel);
        let initialized = abs_path.join(".git").exists();
        let target_sha = if opts.use_recorded_sha {
            sub.recorded_sha.as_str()
        } else {
            sub.head_sha.as_str()
        };
        if initialized && !target_sha.is_empty() {
            validate_ref_arg(target_sha, "Snapshot commit SHA")?;
        }
        plans.push(SubmoduleRestorePlan {
            sub,
            abs_path,
            initialized,
            target_sha,
        });
    }

    if !opts.auto_stash {
        if is_repo_dirty(repo_root)? {
            return Err(GitError::InvalidCommand(
                "Cannot restore snapshot: '(root)' has uncommitted changes. Enable Auto-stash dirty or commit first.".into(),
            ));
        }
        for plan in &plans {
            if plan.initialized && is_repo_dirty(&plan.abs_path)? {
                return Err(GitError::InvalidCommand(format!(
                    "Cannot restore snapshot: '{}' has uncommitted changes. Enable Auto-stash dirty or commit first.",
                    plan.sub.id
                )));
            }
        }
    }

    if !opts.fetch_missing {
        ensure_commit_available(repo_root, &snap.root_sha, "(root)", false)?;
        for plan in &plans {
            if plan.initialized && !plan.target_sha.is_empty() {
                ensure_commit_available(&plan.abs_path, plan.target_sha, &plan.sub.id, false)?;
            }
        }
    }

    // Phase 2: fetch missing commits (if enabled) and verify every target SHA exists BEFORE stashing any repo.
    if opts.fetch_missing {
        ensure_commit_available(repo_root, &snap.root_sha, "(root)", true)?;
        for plan in &plans {
            if plan.initialized && !plan.target_sha.is_empty() {
                ensure_commit_available(&plan.abs_path, plan.target_sha, &plan.sub.id, true)?;
            }
        }
    }

    // Phase 3: stash dirty repos (when `opts.auto_stash`), then checkout root and submodules top-down.
    let mut report = RestoreSnapshotReport::default();
    if opts.auto_stash {
        stash_if_dirty(repo_root, "(root)", &mut report)?;
        for plan in &plans {
            if plan.initialized {
                stash_if_dirty(&plan.abs_path, &plan.sub.id, &mut report)?;
            }
        }
    }

    run_git_checked(repo_root, ["checkout", &snap.root_sha, "--"])?;
    report.restored.push(format!("(root) -> {}", snap.root_sha));

    for plan in &plans {
        if !plan.initialized {
            report
                .skipped
                .push(format!("{} (uninitialized)", plan.sub.id));
            continue;
        }
        if plan.target_sha.is_empty() {
            report.skipped.push(format!("{} (empty SHA)", plan.sub.id));
            continue;
        }
        run_git_checked(&plan.abs_path, ["checkout", plan.target_sha, "--"])?;
        report
            .restored
            .push(format!("{} -> {}", plan.sub.id, plan.target_sha));
    }

    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::submodule::discover_repo;

    #[test]
    fn test_fleet_snapshot_capture_save_load_export_diff_and_restore() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        let snap_dir = tmp.path().join("snapshots");
        std::fs::create_dir_all(&repo).unwrap();

        run_git_checked(&repo, ["init", "-b", "main"]).unwrap();
        run_git_checked(&repo, ["config", "user.name", "SubFlow"]).unwrap();
        run_git_checked(&repo, ["config", "user.email", "t@subflow.local"]).unwrap();
        run_git_checked(&repo, ["config", "commit.gpgsign", "false"]).unwrap();
        std::fs::write(repo.join("a.txt"), "v1\n").unwrap();
        run_git_checked(&repo, ["add", "--", "a.txt"]).unwrap();
        run_git_checked(&repo, ["commit", "-m", "v1"]).unwrap();

        let snap1_live = discover_repo(&repo).unwrap();
        let frozen = capture_fleet_snapshot(&snap1_live, "Release Base".into());
        assert_eq!(frozen.name, "Release Base");
        assert_eq!(frozen.root_sha, snap1_live.head_sha);

        // Save, load, export, import roundtrip
        let saved_path = save_snapshot_to_dir(&snap_dir, &frozen).unwrap();
        assert!(saved_path.exists());
        let loaded = load_snapshots_for_repo(&snap_dir, &repo);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].id, frozen.id);

        let exported = tmp.path().join("export.json");
        export_snapshot_json(&exported, &frozen).unwrap();
        let imported = import_snapshot_json(&exported).unwrap();
        assert_eq!(imported, frozen);

        // Advance repo to v2 -> diff detects drift
        std::fs::write(repo.join("a.txt"), "v2\n").unwrap();
        run_git_checked(&repo, ["add", "--", "a.txt"]).unwrap();
        run_git_checked(&repo, ["commit", "-m", "v2"]).unwrap();
        let snap2_live = discover_repo(&repo).unwrap();
        let diff = diff_fleet_snapshot(&frozen, &snap2_live);
        assert_eq!(diff.root_saved_sha, snap1_live.head_sha);
        assert_eq!(diff.root_live_sha, snap2_live.head_sha);
        assert_eq!(
            diff.root_status,
            SnapshotEntryDiffStatus::Drifted {
                ahead: 1,
                behind: 0
            }
        );
        assert_eq!(diff.drifted_count, 1);

        // Restore back to v1
        let report =
            restore_fleet_snapshot(&repo, &frozen, RestoreSnapshotOptions::default()).unwrap();
        assert_eq!(report.restored.len(), 1);
        assert_eq!(
            std::fs::read_to_string(repo.join("a.txt")).unwrap().trim(),
            "v1"
        );

        delete_snapshot(&snap_dir, &frozen.id).unwrap();
        assert!(load_snapshots_for_repo(&snap_dir, &repo).is_empty());
    }

    fn init_test_repo(dir: &Path, file: &str, content: &str, msg: &str) -> String {
        std::fs::create_dir_all(dir).unwrap();
        run_git_checked(dir, ["init", "-b", "main"]).unwrap();
        run_git_checked(dir, ["config", "user.name", "SubFlow"]).unwrap();
        run_git_checked(dir, ["config", "user.email", "t@subflow.local"]).unwrap();
        run_git_checked(dir, ["config", "commit.gpgsign", "false"]).unwrap();
        std::fs::write(dir.join(file), content).unwrap();
        run_git_checked(dir, ["add", "--", file]).unwrap();
        run_git_checked(dir, ["commit", "-m", msg]).unwrap();
        run_git_readonly(dir, ["rev-parse", "HEAD"])
            .unwrap()
            .stdout
            .trim()
            .to_string()
    }

    #[test]
    fn test_snapshot_rejects_path_traversal_on_import_and_restore() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        let root_sha = init_test_repo(&repo, "a.txt", "v1\n", "v1");

        let bad_paths = [
            "../escape",
            "libs/../../escape",
            "/etc/passwd",
            "/leading/slash",
            r"\windows\leading",
            r"C:\Windows\Temp",
            "D:/drive/path",
            "",
            "   ",
        ];

        for bad in bad_paths {
            let snap = FleetSnapshot {
                schema_version: FLEET_SNAPSHOT_SCHEMA_VERSION,
                id: "malicious".into(),
                name: "Malicious".into(),
                created_at: "2026-01-01T00:00:00Z".into(),
                repo_key: normalize_repo_key(&repo).to_string_lossy().into_owned(),
                root_sha: root_sha.clone(),
                root_branch: Some("main".into()),
                root_dirty: false,
                submodules: vec![SubmoduleSnapshotEntry {
                    id: "evil".into(),
                    path: bad.into(),
                    depth: 0,
                    recorded_sha: root_sha.clone(),
                    head_sha: root_sha.clone(),
                    branch: Some("main".into()),
                    dirty: false,
                }],
            };

            let json_path = tmp.path().join("bad_snap.json");
            export_snapshot_json(&json_path, &snap).unwrap();

            assert!(
                import_snapshot_json(&json_path).is_err(),
                "import_snapshot_json must reject unsafe path '{bad}'"
            );
            assert!(
                restore_fleet_snapshot(&repo, &snap, RestoreSnapshotOptions::default()).is_err(),
                "restore_fleet_snapshot must reject unsafe path '{bad}'"
            );
        }
    }

    #[test]
    fn test_restore_preflight_aborts_with_zero_mutations() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        let root_v1 = init_test_repo(&repo, "root.txt", "v1\n", "root v1");

        // Advance root to v2
        std::fs::write(repo.join("root.txt"), "v2\n").unwrap();
        run_git_checked(&repo, ["add", "--", "root.txt"]).unwrap();
        run_git_checked(&repo, ["commit", "-m", "root v2"]).unwrap();
        let root_v2 = run_git_readonly(&repo, ["rev-parse", "HEAD"])
            .unwrap()
            .stdout
            .trim()
            .to_string();

        // Create an initialized git repo at `libs/sub` inside `repo`
        let sub_dir = repo.join("libs").join("sub");
        let sub_v1 = init_test_repo(&sub_dir, "sub.txt", "s1\n", "sub v1");

        // Case 1: Root is dirty with `auto_stash = true`, but submodule target SHA is missing.
        // Preflight MUST abort BEFORE stashing root or checking out root!
        std::fs::write(repo.join("root.txt"), "dirty-root-work\n").unwrap();
        let missing_sha_snap = FleetSnapshot {
            schema_version: FLEET_SNAPSHOT_SCHEMA_VERSION,
            id: "missing-sub-sha".into(),
            name: "Missing SHA".into(),
            created_at: "2026-01-01T00:00:00Z".into(),
            repo_key: normalize_repo_key(&repo).to_string_lossy().into_owned(),
            root_sha: root_v1.clone(),
            root_branch: Some("main".into()),
            root_dirty: false,
            submodules: vec![SubmoduleSnapshotEntry {
                id: "libs/sub".into(),
                path: "libs/sub".into(),
                depth: 0,
                recorded_sha: "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef".into(),
                head_sha: "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef".into(),
                branch: Some("main".into()),
                dirty: false,
            }],
        };

        let err = restore_fleet_snapshot(
            &repo,
            &missing_sha_snap,
            RestoreSnapshotOptions {
                use_recorded_sha: false,
                auto_stash: true,
                fetch_missing: false,
            },
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("is missing"),
            "unexpected error: {err}"
        );

        // Verify ZERO mutations in root: no stash created, HEAD unchanged, dirty file untouched
        let stashes = run_git_readonly(&repo, ["stash", "list"]).unwrap().stdout;
        assert!(
            stashes.trim().is_empty(),
            "root must not be stashed on preflight failure, got: {stashes}"
        );
        let current_head = run_git_readonly(&repo, ["rev-parse", "HEAD"])
            .unwrap()
            .stdout
            .trim()
            .to_string();
        assert_eq!(current_head, root_v2);
        assert_eq!(
            std::fs::read_to_string(repo.join("root.txt")).unwrap(),
            "dirty-root-work\n"
        );

        // Case 2: Root is clean, submodule is dirty, `auto_stash = false`, valid SHAs.
        // Preflight MUST abort BEFORE checking out root or modifying anything!
        std::fs::write(repo.join("root.txt"), "v2\n").unwrap();
        std::fs::write(sub_dir.join("sub.txt"), "dirty-sub-work\n").unwrap();
        let valid_sha_snap = FleetSnapshot {
            schema_version: FLEET_SNAPSHOT_SCHEMA_VERSION,
            id: "dirty-sub".into(),
            name: "Dirty Sub".into(),
            created_at: "2026-01-01T00:00:00Z".into(),
            repo_key: normalize_repo_key(&repo).to_string_lossy().into_owned(),
            root_sha: root_v1,
            root_branch: Some("main".into()),
            root_dirty: false,
            submodules: vec![SubmoduleSnapshotEntry {
                id: "libs/sub".into(),
                path: "libs/sub".into(),
                depth: 0,
                recorded_sha: sub_v1.clone(),
                head_sha: sub_v1,
                branch: Some("main".into()),
                dirty: false,
            }],
        };

        let err2 = restore_fleet_snapshot(
            &repo,
            &valid_sha_snap,
            RestoreSnapshotOptions {
                use_recorded_sha: false,
                auto_stash: false,
                fetch_missing: false,
            },
        )
        .unwrap_err();
        assert!(
            err2.to_string().contains("uncommitted changes"),
            "unexpected error: {err2}"
        );

        // Verify ZERO mutations: root still at v2, no stashes anywhere, sub dirty file intact
        let current_head2 = run_git_readonly(&repo, ["rev-parse", "HEAD"])
            .unwrap()
            .stdout
            .trim()
            .to_string();
        assert_eq!(current_head2, root_v2);
        assert!(
            run_git_readonly(&repo, ["stash", "list"])
                .unwrap()
                .stdout
                .trim()
                .is_empty()
        );
        assert!(
            run_git_readonly(&sub_dir, ["stash", "list"])
                .unwrap()
                .stdout
                .trim()
                .is_empty()
        );
        assert_eq!(
            std::fs::read_to_string(sub_dir.join("sub.txt")).unwrap(),
            "dirty-sub-work\n"
        );
    }
}
