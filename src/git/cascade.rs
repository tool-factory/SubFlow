use crate::git::branch::{ActiveGitOp, detect_active_git_op};
use crate::git::cmd::{
    configure_command, run_git_checked, run_git_readonly, run_git_readonly_checked,
    validate_ref_arg,
};
use crate::git::diff::{commit, stage_all};
use crate::git::health::detect_diamond_skew;
use crate::git::manage::stage_and_commit_pointers;
use crate::git::repo_ops::{list_remotes, push_repo_checked_submodules};
use crate::git::{BranchState, GitError, InitState, RepoSnapshot, SubmoduleNode};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;

const MAX_MATRIX_WORKERS: usize = 8;

#[derive(Debug, Clone)]
pub struct CascadePlanItem {
    /// Target identifier: `"."` for root, or normalized submodule id (`"libs/core"`).
    pub id: String,
    /// Absolute repository path on disk.
    pub abs_path: PathBuf,
    /// Cascade depth: `0` for root, `1` for direct submodules (`node.depth + 1`), `2` for grandchildren, etc.
    pub depth: usize,
    /// Direct child submodules included in this cascade as `(child_id, rel_path_in_parent)` pairs.
    pub direct_children: Vec<(String, String)>,
    pub is_dirty: bool,
    pub is_drifted: bool,
    pub ahead: u32,
    pub is_detached: bool,
    pub active_op: ActiveGitOp,
    pub has_remote: bool,
    pub is_uninitialized: bool,
}

#[derive(Debug, Clone, Default)]
pub struct CascadePreflight {
    /// Plan items sorted strictly descending by `depth` (deepest leaves first, root `depth = 0` last).
    pub items: Vec<CascadePlanItem>,
    /// Unconditional preflight blockers (uninitialized targets, detached HEADs, active Git ops).
    pub blockers: Vec<String>,
}

impl CascadePreflight {
    /// Return all preflight blockers applicable to the requested push mode.
    /// When `push_each == true`, also includes missing-remote blockers for initialized targets.
    pub fn blockers_for(&self, push_each: bool) -> Vec<String> {
        let mut all = self.blockers.clone();
        if push_each {
            for item in &self.items {
                if !item.is_uninitialized && !item.has_remote {
                    all.push(format!(
                        "{}: no Git remote configured (required for Push)",
                        display_item_id(&item.id)
                    ));
                }
            }
        }
        all
    }
}

#[derive(Debug, Clone)]
pub struct CascadeOptions {
    pub auto_commit_dirty: bool,
    pub dirty_commit_message: String,
    pub commit_parent_pointers: bool,
    pub pointer_commit_message: Option<String>,
    pub push_each: bool,
    pub dry_run: bool,
}

impl Default for CascadeOptions {
    fn default() -> Self {
        Self {
            auto_commit_dirty: false,
            dirty_commit_message: "chore: cascade changes".into(),
            commit_parent_pointers: true,
            pointer_commit_message: None,
            push_each: true,
            dry_run: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CascadeStepOutcome {
    pub id: String,
    pub depth: usize,
    pub success: bool,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmoduleReleaseRow {
    pub id: String,
    pub depth: usize,
    pub head_short: String,
    pub nearest_tag: Option<String>,
    pub tracked_branch: Option<String>,
    pub current_branch: String,
    pub ahead: u32,
    pub behind: u32,
    pub dirty: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PointerRefDiff {
    pub submodule_path: String,
    pub old_sha: String,
    pub new_sha: String,
    pub is_rewind: bool,
    pub commits_missing: bool,
    pub commits: Vec<String>,
}

fn normalize_rel(s: &str) -> String {
    s.trim()
        .replace('\\', "/")
        .split('/')
        .filter(|seg| !seg.is_empty() && *seg != ".")
        .collect::<Vec<_>>()
        .join("/")
}

fn display_item_id(id: &str) -> &str {
    if id == "." { ". (root)" } else { id }
}

fn rel_path_in_parent(parent_id: Option<&str>, child_id: &str) -> String {
    let norm_child = normalize_rel(child_id);
    if let Some(pid) = parent_id {
        let norm_parent = normalize_rel(pid);
        let prefix = format!("{norm_parent}/");
        if let Some(stripped) = norm_child.strip_prefix(&prefix) {
            return stripped.to_string();
        }
    }
    norm_child
}

/// Build a depth-ordered bottom-up cascade plan from `snapshot`.
///
/// Depth convention:
/// - Root repository has `depth = 0` (`id = "."`)
/// - Direct submodules of root have `depth = node.depth + 1` (`1`)
/// - Nested grandchildren have `depth = 2`, etc.
///
/// Items are sorted strictly descending by `depth`, tie-broken lexicographically by `id`.
/// When `selected_ids` is `Some`, all ancestor parent submodules up to root are automatically
/// included so pointer updates propagate cleanly.
pub fn build_cascade_plan(
    snapshot: &RepoSnapshot,
    selected_ids: Option<&HashSet<String>>,
) -> CascadePreflight {
    let by_id: HashMap<&str, &SubmoduleNode> = snapshot
        .flat_submodules
        .iter()
        .map(|n| (n.id.as_str(), n))
        .collect();

    let mut included_submodules: HashSet<String> = HashSet::new();
    let include_root = match selected_ids {
        None => {
            for node in &snapshot.flat_submodules {
                included_submodules.insert(node.id.clone());
            }
            true
        }
        Some(sel) => {
            if sel.is_empty() {
                return CascadePreflight::default();
            }
            let mut matched_any = sel.contains(".");
            for id in sel {
                if by_id.contains_key(id.as_str()) {
                    matched_any = true;
                    let mut cur_id = Some(id.as_str());
                    while let Some(cid) = cur_id {
                        if !included_submodules.insert(cid.to_string()) {
                            break;
                        }
                        cur_id = by_id.get(cid).and_then(|n| n.parent_id.as_deref());
                    }
                }
            }
            matched_any
        }
    };

    if !include_root {
        return CascadePreflight::default();
    }

    // Group included direct children by immediate parent (`None` => root `"."`).
    let mut children_by_parent: HashMap<String, Vec<(String, String)>> = HashMap::new();
    for node in &snapshot.flat_submodules {
        if !included_submodules.contains(&node.id) {
            continue;
        }
        let parent_key = node.parent_id.clone().unwrap_or_else(|| ".".to_string());
        let rel = rel_path_in_parent(node.parent_id.as_deref(), &node.id);
        children_by_parent
            .entry(parent_key)
            .or_default()
            .push((node.id.clone(), rel));
    }
    for children in children_by_parent.values_mut() {
        children.sort_by(|a, b| a.0.cmp(&b.0));
    }

    let mut items: Vec<CascadePlanItem> = Vec::with_capacity(included_submodules.len() + 1);
    let mut merge_conflict_ids: HashSet<String> = HashSet::new();

    // Add included submodules (depth = node.depth + 1)
    for node in &snapshot.flat_submodules {
        if !included_submodules.contains(&node.id) {
            continue;
        }
        let is_uninitialized = node.state == InitState::Uninitialized;
        if node.state == InitState::MergeConflict {
            merge_conflict_ids.insert(node.id.clone());
        }
        let (active_op, has_remote) = if !is_uninitialized && node.abs_path.join(".git").exists() {
            (
                detect_active_git_op(&node.abs_path),
                list_remotes(&node.abs_path).is_ok_and(|r| !r.is_empty()),
            )
        } else {
            (ActiveGitOp::None, false)
        };

        items.push(CascadePlanItem {
            id: node.id.clone(),
            abs_path: node.abs_path.clone(),
            depth: node.depth + 1,
            direct_children: children_by_parent.remove(&node.id).unwrap_or_default(),
            is_dirty: node.is_dirty(),
            is_drifted: node.is_drifted(),
            ahead: node.ahead,
            is_detached: node.branch.is_detached(),
            active_op,
            has_remote,
            is_uninitialized,
        });
    }

    // Add root repository (depth = 0)
    let root_has_git = snapshot.root_path.join(".git").exists();
    let root_active_op = if root_has_git {
        detect_active_git_op(&snapshot.root_path)
    } else {
        ActiveGitOp::None
    };
    let root_has_remote = if root_has_git {
        list_remotes(&snapshot.root_path).is_ok_and(|r| !r.is_empty())
    } else {
        false
    };
    let root_dirty =
        snapshot.staged_count > 0 || snapshot.unstaged_count > 0 || snapshot.untracked_count > 0;

    items.push(CascadePlanItem {
        id: ".".into(),
        abs_path: snapshot.root_path.clone(),
        depth: 0,
        direct_children: children_by_parent.remove(".").unwrap_or_default(),
        is_dirty: root_dirty,
        is_drifted: false,
        ahead: snapshot.ahead,
        is_detached: snapshot.branch.is_detached(),
        active_op: root_active_op,
        has_remote: root_has_remote,
        is_uninitialized: false,
    });

    // Sort strictly descending by depth, tie-broken lexicographically by id.
    items.sort_by(|a, b| b.depth.cmp(&a.depth).then_with(|| a.id.cmp(&b.id)));

    // Collect unconditional preflight blockers in execution order.
    let mut blockers = Vec::new();
    for item in &items {
        let label = display_item_id(&item.id);
        if item.is_uninitialized {
            blockers.push(format!("{label}: submodule is uninitialized"));
            continue;
        }
        if item.is_detached {
            blockers.push(format!(
                "{label}: detached HEAD (attach a branch before cascading)"
            ));
        }
        if let Some(op_label) = item.active_op.label() {
            blockers.push(format!("{label}: {op_label} operation in progress"));
        } else if merge_conflict_ids.contains(&item.id) {
            blockers.push(format!("{label}: merge conflict must be resolved first"));
        }
    }

    CascadePreflight { items, blockers }
}

/// Collect normalized relative paths of all submodule gitlinks (mode `160000`) known at `repo_path`,
/// unioned with any direct children in the cascade plan.
fn list_submodule_gitlink_paths(
    repo_path: &Path,
    direct_children: &[(String, String)],
) -> Result<Vec<String>, GitError> {
    let mut paths: HashSet<String> = direct_children
        .iter()
        .map(|(_, rel)| normalize_rel(rel))
        .filter(|p| !p.is_empty())
        .collect();

    let stage_out = run_git_readonly_checked(repo_path, ["ls-files", "--stage", "-z"])?;
    for record in stage_out.split('\0') {
        if let Some(rest) = record.strip_prefix("160000 ")
            && let Some((_meta, path)) = rest.split_once('\t')
        {
            let norm = normalize_rel(path);
            if !norm.is_empty() {
                paths.insert(norm);
            }
        }
    }

    let mut sorted: Vec<String> = paths.into_iter().collect();
    sorted.sort();
    Ok(sorted)
}

/// Return `true` if `repo_path` has any staged, unstaged, or untracked non-submodule changes.
fn has_non_submodule_dirty_changes(repo_path: &Path) -> Result<bool, GitError> {
    let out = run_git_readonly_checked(
        repo_path,
        [
            "status",
            "--porcelain=v1",
            "-uall",
            "-z",
            "--ignore-submodules=all",
        ],
    )?;
    Ok(!out.is_empty())
}

/// Stage and commit only non-submodule dirty changes at `repo_path`, excluding every child
/// submodule gitlink so unselected or drifted pointers are never swept into `dirty_commit_message`.
fn stage_and_commit_non_submodule_dirty(
    repo_path: &Path,
    submodule_paths: &[String],
    message: &str,
) -> Result<(), GitError> {
    if submodule_paths.is_empty() {
        stage_all(repo_path)?;
        commit(repo_path, message)?;
        return Ok(());
    }

    let mut pathspecs: Vec<String> = Vec::with_capacity(submodule_paths.len() + 1);
    pathspecs.push(".".into());
    for sub in submodule_paths {
        pathspecs.push(format!(":(exclude,literal){sub}"));
    }

    let mut add_args: Vec<String> = vec!["add".into(), "-A".into(), "--".into()];
    add_args.extend(pathspecs.iter().cloned());
    run_git_checked(repo_path, &add_args)?;

    let mut commit_args: Vec<String> =
        vec!["commit".into(), "-m".into(), message.into(), "--".into()];
    commit_args.extend(pathspecs);
    run_git_checked(repo_path, &commit_args)?;
    Ok(())
}

/// Detect drifted direct child submodule paths using `git submodule status`, falling back to
/// pure native Git builtins (`ls-tree` + child `rev-parse HEAD`) if `sh.exe` is restricted.
fn detect_drifted_child_paths(
    parent_repo: &Path,
    direct_children: &[(String, String)],
) -> Result<Vec<String>, GitError> {
    let allowed: HashSet<&str> = direct_children
        .iter()
        .map(|(_, rel)| rel.as_str())
        .collect();
    if let Ok(out) = run_git_readonly(parent_repo, ["submodule", "status"])
        && out.success()
    {
        return Ok(parse_drifted_submodule_paths(&out.stdout, &allowed));
    }

    let ls_out = run_git_readonly_checked(parent_repo, ["ls-tree", "-r", "-z", "HEAD"])?;
    let mut recorded: HashMap<String, String> = HashMap::new();
    for record in ls_out.split('\0') {
        if let Some(rest) = record.strip_prefix("160000 commit ")
            && let Some((sha, path)) = rest.split_once('\t')
        {
            recorded.insert(normalize_rel(path), sha.trim().to_string());
        }
    }

    let mut drifted = Vec::new();
    for (_, rel) in direct_children {
        let norm = normalize_rel(rel);
        let child_dir = parent_repo.join(&norm);
        if !child_dir.join(".git").exists() {
            continue;
        }
        let head_out = run_git_readonly(&child_dir, ["rev-parse", "--verify", "HEAD"])?;
        if !head_out.success() {
            continue;
        }
        let live_sha = head_out.stdout.trim();
        let rec_sha = recorded.get(&norm).map(String::as_str).unwrap_or("");
        if !live_sha.is_empty() && live_sha != rec_sha {
            drifted.push(norm);
        }
    }
    drifted.sort();
    drifted.dedup();
    Ok(drifted)
}

/// Parse non-recursive `git submodule status` stdout and return normalized relative paths
/// of direct child submodules with `+` pointer drift that belong to `allowed_rel_paths`.
fn parse_drifted_submodule_paths(
    status_stdout: &str,
    allowed_rel_paths: &HashSet<&str>,
) -> Vec<String> {
    let mut drifted = Vec::new();
    let mut seen = HashSet::new();

    for line in status_stdout.lines() {
        let Some(rest) = line.strip_prefix('+') else {
            continue;
        };
        let rest = rest.trim();
        let Some((_sha, path_and_desc)) = rest.split_once(' ') else {
            continue;
        };
        let path_and_desc = path_and_desc.trim();
        let exact = normalize_rel(path_and_desc);

        let matched = if allowed_rel_paths.contains(exact.as_str()) {
            Some(exact)
        } else if let Some(&found) = allowed_rel_paths.iter().find(|&&rel| {
            path_and_desc
                .strip_prefix(rel)
                .is_some_and(|tail| tail.starts_with(" (") && tail.ends_with(')'))
        }) {
            Some(found.to_string())
        } else if path_and_desc.ends_with(')')
            && let Some((path_part, _)) = path_and_desc.rsplit_once(" (")
        {
            let norm = normalize_rel(path_part);
            if allowed_rel_paths.contains(norm.as_str()) {
                Some(norm)
            } else {
                None
            }
        } else {
            None
        };

        if let Some(path) = matched
            && seen.insert(path.clone())
        {
            drifted.push(path);
        }
    }

    drifted.sort();
    drifted
}

/// Execute a bottom-up atomic commit & push cascade from deepest submodules up to root.
///
/// Halts immediately on any error or cancellation before ascending to shallower parent
/// repositories, ensuring broken or unpushed child pointers are never committed or pushed.
pub fn execute_bottom_up_cascade<F>(
    plan: &CascadePreflight,
    opts: &CascadeOptions,
    cancel: &AtomicBool,
    mut on_step: F,
) -> Vec<CascadeStepOutcome>
where
    F: FnMut(&CascadeStepOutcome),
{
    let mut outcomes = Vec::new();

    if !opts.dry_run {
        let blockers = plan.blockers_for(opts.push_each);
        if !blockers.is_empty() {
            let outcome = CascadeStepOutcome {
                id: "preflight".into(),
                depth: 0,
                success: false,
                summary: format!(
                    "Cascade blocked by {} preflight issue(s): {}",
                    blockers.len(),
                    blockers.join("; ")
                ),
            };
            on_step(&outcome);
            outcomes.push(outcome);
            return outcomes;
        }
    }

    for item in &plan.items {
        if cancel.load(Ordering::Relaxed) {
            break;
        }

        if opts.dry_run {
            let mut planned = Vec::new();
            if opts.auto_commit_dirty && item.is_dirty {
                planned.push("auto-commit dirty changes".to_string());
            }
            if opts.commit_parent_pointers && !item.direct_children.is_empty() {
                planned.push(format!(
                    "check & commit drifted pointers for {} child(ren)",
                    item.direct_children.len()
                ));
            }
            if opts.push_each {
                if !item.direct_children.is_empty() {
                    planned.push("push (--recurse-submodules=check)".to_string());
                } else {
                    planned.push("push".to_string());
                }
            }
            let mut summary = if planned.is_empty() {
                "[DRY RUN] no-op".to_string()
            } else {
                format!("[DRY RUN] {}", planned.join(" -> "))
            };
            if item.is_uninitialized {
                summary.push_str(" [BLOCKED: uninitialized]");
            } else if item.is_detached {
                summary.push_str(" [BLOCKED: detached HEAD]");
            } else if let Some(op) = item.active_op.label() {
                summary.push_str(&format!(" [BLOCKED: {op} in progress]"));
            } else if opts.push_each && !item.has_remote {
                summary.push_str(" [BLOCKED: no remote]");
            }

            let outcome = CascadeStepOutcome {
                id: item.id.clone(),
                depth: item.depth,
                success: true,
                summary,
            };
            on_step(&outcome);
            outcomes.push(outcome);
            continue;
        }

        if !item.abs_path.join(".git").exists() {
            let outcome = CascadeStepOutcome {
                id: item.id.clone(),
                depth: item.depth,
                success: false,
                summary: "Repository is uninitialized (missing .git marker)".into(),
            };
            on_step(&outcome);
            outcomes.push(outcome);
            break;
        }

        let mut actions_taken: Vec<String> = Vec::new();
        let mut committed = false;

        // Step 1: Auto-commit dirty non-submodule changes if enabled.
        if opts.auto_commit_dirty {
            match has_non_submodule_dirty_changes(&item.abs_path) {
                Ok(has_dirty_to_commit) => {
                    if has_dirty_to_commit {
                        let msg = opts.dirty_commit_message.trim();
                        if msg.is_empty() {
                            let outcome = CascadeStepOutcome {
                                id: item.id.clone(),
                                depth: item.depth,
                                success: false,
                                summary:
                                    "Dirty commit message cannot be empty when auto-commit is enabled"
                                        .into(),
                            };
                            on_step(&outcome);
                            outcomes.push(outcome);
                            break;
                        }

                        let commit_res =
                            list_submodule_gitlink_paths(&item.abs_path, &item.direct_children)
                                .and_then(|sub_paths| {
                                    stage_and_commit_non_submodule_dirty(
                                        &item.abs_path,
                                        &sub_paths,
                                        msg,
                                    )
                                });
                        if let Err(err) = commit_res {
                            let outcome = CascadeStepOutcome {
                                id: item.id.clone(),
                                depth: item.depth,
                                success: false,
                                summary: format!("Failed to commit dirty changes: {err}"),
                            };
                            on_step(&outcome);
                            outcomes.push(outcome);
                            break;
                        }
                        committed = true;
                        actions_taken.push("committed dirty changes".into());
                    }
                }
                Err(err) => {
                    let outcome = CascadeStepOutcome {
                        id: item.id.clone(),
                        depth: item.depth,
                        success: false,
                        summary: format!("Failed to inspect working tree: {err}"),
                    };
                    on_step(&outcome);
                    outcomes.push(outcome);
                    break;
                }
            }
        }

        // Step 2: Re-check live submodule pointer drift and commit all drifted
        // direct child pointers together in ONE call to `stage_and_commit_pointers`.
        if opts.commit_parent_pointers && !item.direct_children.is_empty() {
            match detect_drifted_child_paths(&item.abs_path, &item.direct_children) {
                Ok(drifted) => {
                    if !drifted.is_empty() {
                        let pointer_msg = opts
                            .pointer_commit_message
                            .as_deref()
                            .map(str::trim)
                            .filter(|m| !m.is_empty())
                            .map(ToOwned::to_owned)
                            .unwrap_or_else(|| {
                                if drifted.len() == 1 {
                                    format!("Update submodule {}", drifted[0])
                                } else {
                                    format!(
                                        "Update {} submodules ({})",
                                        drifted.len(),
                                        drifted.join(", ")
                                    )
                                }
                            });

                        if let Err(err) =
                            stage_and_commit_pointers(&item.abs_path, &drifted, &pointer_msg)
                        {
                            let outcome = CascadeStepOutcome {
                                id: item.id.clone(),
                                depth: item.depth,
                                success: false,
                                summary: format!("Failed to commit submodule pointers: {err}"),
                            };
                            on_step(&outcome);
                            outcomes.push(outcome);
                            break;
                        }
                        committed = true;
                        actions_taken.push(format!(
                            "updated {} child pointer(s): {}",
                            drifted.len(),
                            drifted.join(", ")
                        ));
                    }
                }
                Err(err) => {
                    let outcome = CascadeStepOutcome {
                        id: item.id.clone(),
                        depth: item.depth,
                        success: false,
                        summary: format!("Failed to inspect submodule status: {err}"),
                    };
                    on_step(&outcome);
                    outcomes.push(outcome);
                    break;
                }
            }
        }

        // Step 3: Push if requested and either we committed or the repo is already ahead.
        if opts.push_each && (committed || item.ahead > 0) {
            if cancel.load(Ordering::Relaxed) {
                let outcome = CascadeStepOutcome {
                    id: item.id.clone(),
                    depth: item.depth,
                    success: false,
                    summary: "Cancelled before push".into(),
                };
                on_step(&outcome);
                outcomes.push(outcome);
                break;
            }

            let check_submodules = !item.direct_children.is_empty();
            if let Err(err) =
                push_repo_checked_submodules(&item.abs_path, true, false, check_submodules)
            {
                let outcome = CascadeStepOutcome {
                    id: item.id.clone(),
                    depth: item.depth,
                    success: false,
                    summary: format!("Push failed: {err}"),
                };
                on_step(&outcome);
                outcomes.push(outcome);
                break;
            }
            if check_submodules {
                actions_taken.push("pushed (verified child submodules)".into());
            } else {
                actions_taken.push("pushed".into());
            }
        }

        let summary = if actions_taken.is_empty() {
            "Up to date (no changes needed)".into()
        } else {
            actions_taken.join("; ")
        };
        let outcome = CascadeStepOutcome {
            id: item.id.clone(),
            depth: item.depth,
            success: true,
            summary,
        };
        on_step(&outcome);
        outcomes.push(outcome);
    }

    outcomes
}

/// Collect release/tag metadata across all submodules in parallel (read-only).
pub fn collect_release_matrix(snapshot: &RepoSnapshot) -> Vec<SubmoduleReleaseRow> {
    let nodes = &snapshot.flat_submodules;
    if nodes.is_empty() {
        return Vec::new();
    }

    let worker_count = nodes.len().clamp(1, MAX_MATRIX_WORKERS);
    let next_idx = AtomicUsize::new(0);
    let rows: Mutex<Vec<(usize, SubmoduleReleaseRow)>> =
        Mutex::new(Vec::with_capacity(nodes.len()));

    thread::scope(|s| {
        for _ in 0..worker_count {
            let next_ref = &next_idx;
            let rows_ref = &rows;
            s.spawn(move || {
                loop {
                    let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                    let Some(node) = nodes.get(idx) else {
                        break;
                    };

                    let nearest_tag = if node.state != InitState::Uninitialized
                        && node.abs_path.join(".git").exists()
                    {
                        run_git_readonly(&node.abs_path, ["describe", "--tags", "--abbrev=0"])
                            .ok()
                            .filter(|o| o.success())
                            .map(|o| o.stdout.trim().to_string())
                            .filter(|t| !t.is_empty())
                    } else {
                        None
                    };

                    let row = SubmoduleReleaseRow {
                        id: node.id.clone(),
                        depth: node.depth,
                        head_short: node.short_head_sha().to_string(),
                        nearest_tag,
                        tracked_branch: node.tracked_branch.clone(),
                        current_branch: node.branch.display().to_string(),
                        ahead: node.ahead,
                        behind: node.behind,
                        dirty: node.is_dirty(),
                    };

                    let mut guard = rows_ref.lock().unwrap_or_else(|e| e.into_inner());
                    guard.push((idx, row));
                }
            });
        }
    });

    let mut collected = rows.into_inner().unwrap_or_else(|e| e.into_inner());
    collected.sort_by_key(|(idx, _)| *idx);
    collected.into_iter().map(|(_, row)| row).collect()
}

fn looks_like_hex_sha(s: &str) -> bool {
    s.len() >= 4 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Parse `git diff --no-color --submodule=log` output into structured `PointerRefDiff` entries.
///
/// Handles fast-forward (`old..new:`), diverged (`old...new:`), `(rewind)`, and
/// `(commits not present)` / `(not initialized)` headers while ignoring unrelated file diffs.
pub fn parse_submodule_pointer_diff(stdout: &str) -> Vec<PointerRefDiff> {
    let mut entries: Vec<PointerRefDiff> = Vec::new();
    let mut active_idx: Option<usize> = None;

    for raw_line in stdout.lines() {
        let line = raw_line.trim_end_matches('\r');

        if let Some(rest) = line.strip_prefix("Submodule ") {
            active_idx = None;
            let header = rest.trim_end_matches(':').trim_end();
            let (before_note, note) = if header.ends_with(')')
                && let Some((left, right)) = header.rsplit_once(" (")
            {
                (left.trim_end(), Some(right.trim_end_matches(')')))
            } else {
                (header, None)
            };

            let Some((path_part, range_part)) = before_note.rsplit_once(' ') else {
                continue;
            };

            // Check `...` before `..` so diverged ranges never leave a leading dot on `new_sha`.
            let Some((old_sha, new_sha)) = range_part
                .split_once("...")
                .or_else(|| range_part.split_once(".."))
            else {
                continue;
            };

            if path_part.trim().is_empty()
                || !looks_like_hex_sha(old_sha)
                || !looks_like_hex_sha(new_sha)
            {
                continue;
            }

            let is_rewind = note.is_some_and(|n| n.contains("rewind"));
            let commits_missing = note.is_some_and(|n| {
                n.contains("commits not present") || n.contains("not initialized")
            });

            entries.push(PointerRefDiff {
                submodule_path: path_part.trim().to_string(),
                old_sha: old_sha.to_string(),
                new_sha: new_sha.to_string(),
                is_rewind,
                commits_missing,
                commits: Vec::new(),
            });
            active_idx = Some(entries.len() - 1);
            continue;
        }

        if let Some(idx) = active_idx {
            if let Some(indented) = line.strip_prefix("  ") {
                if !indented.is_empty() {
                    entries[idx].commits.push(indented.to_string());
                }
            } else {
                active_idx = None;
            }
        }
    }

    entries
}

/// Compare submodule pointer changes between two superproject refs via
/// `git diff --no-color --no-ext-diff --submodule=log <base>..<head>`.
pub fn diff_submodule_pointers_between_refs(
    root: &Path,
    base_ref: &str,
    head_ref: &str,
) -> Result<Vec<PointerRefDiff>, GitError> {
    let base = validate_ref_arg(base_ref, "Base ref")?;
    let head = validate_ref_arg(head_ref, "Head ref")?;
    let range = format!("{base}..{head}");
    let out = run_git_readonly_checked(
        root,
        [
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--submodule=log",
            &range,
        ],
    )?;
    Ok(parse_submodule_pointer_diff(&out))
}

// ── v4.0 Pre-Flight Release Readiness Gate ────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CiBadge {
    Passing,
    Failing,
    Pending,
    Unknown,
}

impl CiBadge {
    pub fn label(self) -> &'static str {
        match self {
            CiBadge::Passing => "CI Passing",
            CiBadge::Failing => "CI Failing",
            CiBadge::Pending => "CI Pending",
            CiBadge::Unknown => "CI Unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreFlightGateRow {
    pub id: String,
    pub depth: usize,
    pub clean: bool,
    pub branch_ok: bool,
    pub remote_synced: bool,
    pub diamond_ok: bool,
    pub sig_status: Option<String>,
    pub ci_status: Option<CiBadge>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PreFlightGateReport {
    pub rows: Vec<PreFlightGateRow>,
    pub all_green: bool,
    pub blockers: Vec<String>,
}

fn probe_cli_ci_badge(repo_path: &Path) -> Option<CiBadge> {
    // Best-effort optional probe of `gh pr view --json statusCheckRollup`; fails gracefully if absent/offline.
    let mut cmd = Command::new("gh");
    configure_command(&mut cmd);
    cmd.current_dir(repo_path)
        .args(["pr", "view", "--json", "statusCheckRollup"]);
    let Ok(out) = cmd.output() else {
        return None;
    };
    if !out.status.success() {
        return None;
    }
    let body = String::from_utf8_lossy(&out.stdout);
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&body) else {
        return Some(CiBadge::Unknown);
    };
    let Some(checks) = val.get("statusCheckRollup").and_then(|v| v.as_array()) else {
        return Some(CiBadge::Unknown);
    };
    if checks.is_empty() {
        return Some(CiBadge::Unknown);
    }
    let mut any_pending = false;
    for c in checks {
        let conclusion = c
            .get("conclusion")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let state = c.get("state").and_then(|v| v.as_str()).unwrap_or_default();
        let status = c.get("status").and_then(|v| v.as_str()).unwrap_or_default();
        if matches!(
            conclusion,
            "FAILURE" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED"
        ) || matches!(state, "FAILURE" | "ERROR")
        {
            return Some(CiBadge::Failing);
        }
        if matches!(status, "IN_PROGRESS" | "QUEUED" | "PENDING") || state == "PENDING" {
            any_pending = true;
        }
    }
    if any_pending {
        Some(CiBadge::Pending)
    } else {
        Some(CiBadge::Passing)
    }
}

/// Evaluate submodule-aware Pre-Flight Release Readiness across root and every submodule.
pub fn evaluate_preflight_release_gate(
    snapshot: &RepoSnapshot,
    include_cli_ci: bool,
) -> PreFlightGateReport {
    let diamond_groups = detect_diamond_skew(snapshot);
    let skewed_ids: HashSet<&str> = diamond_groups
        .iter()
        .flat_map(|g| g.pins.iter().map(|p| p.submodule_id.as_str()))
        .collect();

    let mut rows = Vec::with_capacity(snapshot.flat_submodules.len() + 1);
    let mut blockers = Vec::new();

    let root_clean =
        snapshot.staged_count == 0 && snapshot.unstaged_count == 0 && snapshot.untracked_count == 0;
    let root_branch_ok = matches!(snapshot.branch, BranchState::Branch(_));
    let root_synced = snapshot.ahead == 0 && snapshot.behind == 0;
    let root_diamond_ok = diamond_groups.is_empty();
    let root_ci = if include_cli_ci && snapshot.root_path.join(".git").exists() {
        probe_cli_ci_badge(&snapshot.root_path)
    } else {
        None
    };

    if !root_clean {
        blockers.push("(root): working tree has uncommitted changes".into());
    }
    if !root_branch_ok {
        blockers.push("(root): detached HEAD".into());
    }
    if !root_diamond_ok {
        blockers.push(format!(
            "(root): {} diamond dependency skew group(s) unresolved",
            diamond_groups.len()
        ));
    }
    if root_ci == Some(CiBadge::Failing) {
        blockers.push("(root): PR CI checks are failing".into());
    }

    rows.push(PreFlightGateRow {
        id: ".".into(),
        depth: 0,
        clean: root_clean,
        branch_ok: root_branch_ok,
        remote_synced: root_synced,
        diamond_ok: root_diamond_ok,
        sig_status: None,
        ci_status: root_ci,
    });

    for sm in &snapshot.flat_submodules {
        let initialized = sm.state != InitState::Uninitialized;
        let clean = initialized && !sm.is_dirty() && sm.state != InitState::MergeConflict;
        let branch_ok = initialized && matches!(sm.branch, BranchState::Branch(_));
        let remote_synced = initialized && sm.ahead == 0 && sm.behind == 0 && !sm.is_drifted();
        let diamond_ok = !skewed_ids.contains(sm.id.as_str());
        let ci_status = if include_cli_ci && initialized && sm.abs_path.join(".git").exists() {
            probe_cli_ci_badge(&sm.abs_path)
        } else {
            None
        };

        if !initialized {
            blockers.push(format!("{}: uninitialized submodule", sm.id));
        } else {
            if !clean {
                blockers.push(format!("{}: dirty or conflicted working tree", sm.id));
            }
            if !branch_ok {
                blockers.push(format!("{}: detached HEAD", sm.id));
            }
            if !diamond_ok {
                blockers.push(format!("{}: diamond version skew", sm.id));
            }
            if ci_status == Some(CiBadge::Failing) {
                blockers.push(format!("{}: PR CI checks failing", sm.id));
            }
        }

        rows.push(PreFlightGateRow {
            id: sm.id.clone(),
            depth: sm.depth + 1,
            clean,
            branch_ok,
            remote_synced,
            diamond_ok,
            sig_status: None,
            ci_status,
        });
    }

    let all_green = blockers.is_empty();
    PreFlightGateReport {
        rows,
        all_green,
        blockers,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::BranchState;
    use crate::git::diff::get_changes;

    fn sample_sub(
        id: &str,
        parent_id: Option<&str>,
        depth: usize,
        abs_path: PathBuf,
        state: InitState,
        branch: BranchState,
    ) -> SubmoduleNode {
        SubmoduleNode {
            id: id.into(),
            name: id.into(),
            rel_path: PathBuf::from(id),
            abs_path,
            parent_id: parent_id.map(ToOwned::to_owned),
            depth,
            url: "https://example.com/sub.git".into(),
            tracked_branch: Some("main".into()),
            state,
            recorded_sha: "1111111aaaa".into(),
            head_sha: Some("2222222bbbb".into()),
            head_subject: Some("commit".into()),
            branch,
            ahead: 0,
            behind: 0,
            staged_count: 0,
            unstaged_count: 0,
            untracked_count: 0,
            pointer_staged_in_parent: false,
            children: Vec::new(),
        }
    }

    fn sample_snapshot(
        root_path: PathBuf,
        branch: BranchState,
        subs: Vec<SubmoduleNode>,
    ) -> RepoSnapshot {
        RepoSnapshot {
            root_path,
            repo_name: "root".into(),
            branch,
            head_sha: "deadbeef1234".into(),
            head_subject: "root init".into(),
            ahead: 0,
            behind: 0,
            staged_count: 0,
            unstaged_count: 0,
            untracked_count: 0,
            tree: Vec::new(),
            flat_submodules: subs,
        }
    }

    #[test]
    fn test_build_cascade_plan_depth_ordering_and_ancestor_inclusion() {
        let root = PathBuf::from("/virtual/root");
        let mid_b = sample_sub(
            "libs/mid_b",
            None,
            0,
            root.join("libs/mid_b"),
            InitState::Clean,
            BranchState::Branch("main".into()),
        );
        let mid_a = sample_sub(
            "libs/mid_a",
            None,
            0,
            root.join("libs/mid_a"),
            InitState::Clean,
            BranchState::Branch("main".into()),
        );
        let leaf_z = sample_sub(
            "libs/mid_a/leaf_z",
            Some("libs/mid_a"),
            1,
            root.join("libs/mid_a/leaf_z"),
            InitState::PointerDrift,
            BranchState::Branch("main".into()),
        );
        let leaf_a = sample_sub(
            "libs/mid_a/leaf_a",
            Some("libs/mid_a"),
            1,
            root.join("libs/mid_a/leaf_a"),
            InitState::Clean,
            BranchState::Branch("main".into()),
        );

        let snap = sample_snapshot(
            root,
            BranchState::Branch("main".into()),
            vec![mid_b, mid_a, leaf_z, leaf_a],
        );

        // Full plan: strictly descending depth (2 -> 1 -> 0), tie-broken by id, no root/direct collision
        let full = build_cascade_plan(&snap, None);
        let ordered: Vec<(&str, usize)> = full
            .items
            .iter()
            .map(|i| (i.id.as_str(), i.depth))
            .collect();
        assert_eq!(
            ordered,
            vec![
                ("libs/mid_a/leaf_a", 2),
                ("libs/mid_a/leaf_z", 2),
                ("libs/mid_a", 1),
                ("libs/mid_b", 1),
                (".", 0),
            ]
        );

        let root_item = full.items.last().unwrap();
        assert_eq!(root_item.id, ".");
        assert_eq!(root_item.depth, 0);
        assert_eq!(
            root_item.direct_children,
            vec![
                ("libs/mid_a".to_string(), "libs/mid_a".to_string()),
                ("libs/mid_b".to_string(), "libs/mid_b".to_string()),
            ]
        );

        let mid_a_item = full.items.iter().find(|i| i.id == "libs/mid_a").unwrap();
        assert_eq!(
            mid_a_item.direct_children,
            vec![
                ("libs/mid_a/leaf_a".to_string(), "leaf_a".to_string()),
                ("libs/mid_a/leaf_z".to_string(), "leaf_z".to_string()),
            ]
        );

        // Selecting only a grandchild automatically pulls in its parent + root (and excludes siblings)
        let mut selected = HashSet::new();
        selected.insert("libs/mid_a/leaf_z".to_string());
        let subset = build_cascade_plan(&snap, Some(&selected));
        let subset_ordered: Vec<(&str, usize)> = subset
            .items
            .iter()
            .map(|i| (i.id.as_str(), i.depth))
            .collect();
        assert_eq!(
            subset_ordered,
            vec![("libs/mid_a/leaf_z", 2), ("libs/mid_a", 1), (".", 0),]
        );
    }

    #[test]
    fn test_build_cascade_plan_blockers_and_dry_run_and_cancel() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        std::fs::create_dir_all(&root).unwrap();
        run_git_checked(&root, ["init", "-b", "main"]).unwrap();
        // Simulate an active rebase marker in root
        std::fs::create_dir(root.join(".git").join("rebase-merge")).unwrap();

        let uninit = sample_sub(
            "libs/uninit",
            None,
            0,
            root.join("libs/uninit"),
            InitState::Uninitialized,
            BranchState::Unknown,
        );
        let detached = sample_sub(
            "libs/detached",
            None,
            0,
            root.join("libs/detached"),
            InitState::Clean,
            BranchState::Detached,
        );

        let snap = sample_snapshot(
            root.clone(),
            BranchState::Branch("main".into()),
            vec![uninit, detached],
        );
        let preflight = build_cascade_plan(&snap, None);

        assert!(
            preflight
                .blockers
                .iter()
                .any(|b| b.contains("libs/uninit") && b.contains("uninitialized"))
        );
        assert!(
            preflight
                .blockers
                .iter()
                .any(|b| b.contains("libs/detached") && b.contains("detached HEAD"))
        );
        assert!(
            preflight
                .blockers
                .iter()
                .any(|b| b.contains("root") && b.contains("Rebase"))
        );
        // Push mode additionally reports missing remotes
        let push_blockers = preflight.blockers_for(true);
        assert!(push_blockers.iter().any(|b| b.contains("no Git remote")));

        // Non-dry-run refuses to start when blockers exist
        let cancel = AtomicBool::new(false);
        let mut live_seen = Vec::new();
        let live_res = execute_bottom_up_cascade(
            &preflight,
            &CascadeOptions {
                push_each: false,
                dry_run: false,
                ..Default::default()
            },
            &cancel,
            |s| live_seen.push(s.clone()),
        );
        assert_eq!(live_res.len(), 1);
        assert!(!live_res[0].success);
        assert_eq!(live_res[0].id, "preflight");
        assert_eq!(live_seen.len(), 1);

        // Dry run succeeds and walks items deepest-first even with blockers
        let dry_res = execute_bottom_up_cascade(
            &preflight,
            &CascadeOptions {
                push_each: true,
                dry_run: true,
                ..Default::default()
            },
            &cancel,
            |_| {},
        );
        assert_eq!(dry_res.len(), 3);
        assert!(dry_res.iter().all(|r| r.success));
        assert_eq!(dry_res[2].id, ".");

        // Pre-cancelled flag stops immediately
        let cancelled = AtomicBool::new(true);
        let cancel_res = execute_bottom_up_cascade(
            &preflight,
            &CascadeOptions {
                dry_run: true,
                ..Default::default()
            },
            &cancelled,
            |_| {},
        );
        assert!(cancel_res.is_empty());
    }

    #[test]
    fn test_execute_bottom_up_cascade_local_auto_commit_dirty() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("local_repo");
        std::fs::create_dir_all(&root).unwrap();
        run_git_checked(&root, ["init", "-b", "main"]).unwrap();
        run_git_checked(&root, ["config", "user.name", "SubFlow Test"]).unwrap();
        run_git_checked(&root, ["config", "user.email", "test@subflow.local"]).unwrap();
        run_git_checked(&root, ["config", "commit.gpgsign", "false"]).unwrap();
        std::fs::write(root.join("file.txt"), "base\n").unwrap();
        run_git_checked(&root, ["add", "--", "file.txt"]).unwrap();
        run_git_checked(&root, ["commit", "-m", "init"]).unwrap();

        // Make repo dirty
        std::fs::write(root.join("file.txt"), "modified\n").unwrap();

        let mut snap =
            sample_snapshot(root.clone(), BranchState::Branch("main".into()), Vec::new());
        snap.unstaged_count = 1;
        let preflight = build_cascade_plan(&snap, None);
        assert!(preflight.blockers.is_empty());

        let cancel = AtomicBool::new(false);
        let outcomes = execute_bottom_up_cascade(
            &preflight,
            &CascadeOptions {
                auto_commit_dirty: true,
                dirty_commit_message: "chore: auto commit".into(),
                commit_parent_pointers: true,
                pointer_commit_message: None,
                push_each: false,
                dry_run: false,
            },
            &cancel,
            |_| {},
        );
        assert_eq!(outcomes.len(), 1);
        assert!(
            outcomes[0].success,
            "unexpected error: {}",
            outcomes[0].summary
        );
        assert!(outcomes[0].summary.contains("committed dirty changes"));
        assert!(get_changes(&root).unwrap().is_empty());
    }

    #[test]
    fn test_parse_drifted_submodule_paths() {
        let sample = "\
+a1b2c3d4e5f6789012345678901234567890abcd libs/core (v1.0-1-ga1b2c3d)
 1111111111111111111111111111111111111111 libs/clean (v1.0)
-0000000000000000000000000000000000000000 libs/uninit
+2222222222222222222222222222222222222222 libs/unselected (heads/main)
+3333333333333333333333333333333333333333 libs/no desc
";
        let allowed: HashSet<&str> = ["libs/core", "libs/clean", "libs/no desc"]
            .into_iter()
            .collect();
        let drifted = parse_drifted_submodule_paths(sample, &allowed);
        assert_eq!(
            drifted,
            vec!["libs/core".to_string(), "libs/no desc".to_string()]
        );
    }

    #[test]
    fn test_parse_submodule_pointer_diff_variants() {
        let sample = "\
Submodule libs/ff 1a2b3c4..5d6e7f8:
  > Add parser support
  > Fix edge case
Submodule libs/diverged 1111111...2222222:
  > New head commit
  < Old base commit
Submodule libs/my mod 9999999..aaaaaaa (rewind):
  < Reverted commit A
Submodule libs/missing deadbee..cafebab (commits not present)
diff --git a/README.md b/README.md
index 1234567..89abcdef 100644
--- a/README.md
+++ b/README.md
@@ -1 +1 @@
  > Not a submodule commit line
";
        let parsed = parse_submodule_pointer_diff(sample);
        assert_eq!(parsed.len(), 4);

        assert_eq!(parsed[0].submodule_path, "libs/ff");
        assert_eq!(parsed[0].old_sha, "1a2b3c4");
        assert_eq!(parsed[0].new_sha, "5d6e7f8");
        assert!(!parsed[0].is_rewind);
        assert!(!parsed[0].commits_missing);
        assert_eq!(
            parsed[0].commits,
            vec!["> Add parser support", "> Fix edge case"]
        );

        assert_eq!(parsed[1].submodule_path, "libs/diverged");
        assert_eq!(parsed[1].old_sha, "1111111");
        assert_eq!(parsed[1].new_sha, "2222222");
        assert!(!parsed[1].is_rewind);
        assert!(!parsed[1].commits_missing);
        assert_eq!(
            parsed[1].commits,
            vec!["> New head commit", "< Old base commit"]
        );

        assert_eq!(parsed[2].submodule_path, "libs/my mod");
        assert_eq!(parsed[2].old_sha, "9999999");
        assert_eq!(parsed[2].new_sha, "aaaaaaa");
        assert!(parsed[2].is_rewind);
        assert!(!parsed[2].commits_missing);
        assert_eq!(parsed[2].commits, vec!["< Reverted commit A"]);

        assert_eq!(parsed[3].submodule_path, "libs/missing");
        assert_eq!(parsed[3].old_sha, "deadbee");
        assert_eq!(parsed[3].new_sha, "cafebab");
        assert!(!parsed[3].is_rewind);
        assert!(parsed[3].commits_missing);
        assert!(parsed[3].commits.is_empty());
    }

    #[test]
    fn test_collect_release_matrix_reads_nearest_tag_and_skips_uninit() {
        let tmp = tempfile::tempdir().unwrap();
        let sub_init = tmp.path().join("sub_init");
        let sub_uninit = tmp.path().join("sub_uninit");
        std::fs::create_dir_all(&sub_init).unwrap();
        std::fs::create_dir_all(&sub_uninit).unwrap();

        run_git_checked(&sub_init, ["init", "-b", "main"]).unwrap();
        run_git_checked(&sub_init, ["config", "user.name", "SubFlow Test"]).unwrap();
        run_git_checked(&sub_init, ["config", "user.email", "test@subflow.local"]).unwrap();
        run_git_checked(&sub_init, ["config", "commit.gpgsign", "false"]).unwrap();
        std::fs::write(sub_init.join("lib.rs"), "pub fn v() {}\n").unwrap();
        run_git_checked(&sub_init, ["add", "--", "lib.rs"]).unwrap();
        run_git_checked(&sub_init, ["commit", "-m", "initial"]).unwrap();
        run_git_checked(&sub_init, ["tag", "v2.1.0"]).unwrap();

        let n1 = sample_sub(
            "libs/init",
            None,
            0,
            sub_init,
            InitState::Clean,
            BranchState::Branch("main".into()),
        );
        let mut n2 = sample_sub(
            "libs/uninit",
            None,
            0,
            sub_uninit,
            InitState::Uninitialized,
            BranchState::Unknown,
        );
        n2.head_sha = None;

        let snap = sample_snapshot(
            tmp.path().to_path_buf(),
            BranchState::Branch("main".into()),
            vec![n1, n2],
        );

        let rows = collect_release_matrix(&snap);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, "libs/init");
        assert_eq!(rows[0].nearest_tag.as_deref(), Some("v2.1.0"));
        assert_eq!(rows[0].current_branch, "main");
        assert_eq!(rows[1].id, "libs/uninit");
        assert_eq!(rows[1].nearest_tag, None);
        assert_eq!(rows[1].head_short, "—");
    }

    #[test]
    fn test_evaluate_preflight_release_gate_detects_dirty_detached_and_diamond_skew() {
        let root = PathBuf::from("/virtual/root");
        let mut s1 = sample_sub(
            "libs/a",
            None,
            0,
            root.join("libs/a"),
            InitState::Clean,
            BranchState::Branch("main".into()),
        );
        s1.url = "https://example.com/shared.git".into();
        s1.recorded_sha = "1111111".into();
        s1.head_sha = Some("1111111".into());

        let mut s2 = sample_sub(
            "libs/b",
            None,
            0,
            root.join("libs/b"),
            InitState::Clean,
            BranchState::Detached,
        );
        s2.url = "https://example.com/shared.git".into();
        s2.recorded_sha = "2222222".into();
        s2.head_sha = Some("2222222".into());
        s2.unstaged_count = 1;

        let snap = sample_snapshot(root, BranchState::Branch("main".into()), vec![s1, s2]);
        let gate = evaluate_preflight_release_gate(&snap, false);
        assert!(!gate.all_green);
        assert_eq!(gate.rows.len(), 3);
        assert!(!gate.rows[0].diamond_ok);
        assert!(!gate.rows[2].clean);
        assert!(!gate.rows[2].branch_ok);
        assert!(!gate.blockers.is_empty());
    }

    #[test]
    fn test_cascade_auto_commit_dirty_excludes_submodule_gitlinks_and_unselected_siblings() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("parent");
        let sel_dir = root.join("libs/selected");
        let unsel_dir = root.join("libs/unselected");
        for dir in [&root, &sel_dir, &unsel_dir] {
            std::fs::create_dir_all(dir).unwrap();
            run_git_checked(dir, ["init", "-b", "main"]).unwrap();
            run_git_checked(dir, ["config", "user.name", "SubFlow Test"]).unwrap();
            run_git_checked(dir, ["config", "user.email", "test@subflow.local"]).unwrap();
            run_git_checked(dir, ["config", "commit.gpgsign", "false"]).unwrap();
        }

        std::fs::write(sel_dir.join("a.txt"), "a1\n").unwrap();
        run_git_checked(&sel_dir, ["add", "-A"]).unwrap();
        run_git_checked(&sel_dir, ["commit", "-m", "a1"]).unwrap();

        std::fs::write(unsel_dir.join("b.txt"), "b1\n").unwrap();
        run_git_checked(&unsel_dir, ["add", "-A"]).unwrap();
        run_git_checked(&unsel_dir, ["commit", "-m", "b1"]).unwrap();

        std::fs::write(root.join("app.txt"), "v1\n").unwrap();
        std::fs::write(
            root.join(".gitmodules"),
            "[submodule \"libs/selected\"]\n\tpath = libs/selected\n\turl = https://example.com/selected.git\n\
             [submodule \"libs/unselected\"]\n\tpath = libs/unselected\n\turl = https://example.com/unselected.git\n",
        )
        .unwrap();
        run_git_checked(
            &root,
            [
                "add",
                "--",
                "app.txt",
                ".gitmodules",
                "libs/selected",
                "libs/unselected",
            ],
        )
        .unwrap();
        run_git_checked(&root, ["commit", "-m", "root init with submodules"]).unwrap();

        // Advance both submodules locally so both pointers drift in parent
        for (dir, file, body) in [(&sel_dir, "a.txt", "a2\n"), (&unsel_dir, "b.txt", "b2\n")] {
            std::fs::write(dir.join(file), body).unwrap();
            run_git_checked(dir, ["add", "-A"]).unwrap();
            run_git_checked(dir, ["commit", "-m", "advance sub"]).unwrap();
        }

        // Also dirty a normal tracked file and add a new untracked file in parent
        std::fs::write(root.join("app.txt"), "v2\n").unwrap();
        std::fs::write(root.join("new_note.txt"), "hello\n").unwrap();

        let sel_node = sample_sub(
            "libs/selected",
            None,
            0,
            sel_dir,
            InitState::PointerDrift,
            BranchState::Branch("main".into()),
        );
        let unsel_node = sample_sub(
            "libs/unselected",
            None,
            0,
            unsel_dir,
            InitState::PointerDrift,
            BranchState::Branch("main".into()),
        );
        let mut snap = sample_snapshot(
            root.clone(),
            BranchState::Branch("main".into()),
            vec![sel_node, unsel_node],
        );
        snap.unstaged_count = 2;
        snap.untracked_count = 1;

        // Select ONLY libs/selected (plus root automatically)
        let selected_set: HashSet<String> = ["libs/selected".to_string()].into_iter().collect();
        let plan = build_cascade_plan(&snap, Some(&selected_set));
        assert!(plan.blockers.is_empty(), "blockers: {:?}", plan.blockers);

        let cancel = AtomicBool::new(false);
        let outcomes = execute_bottom_up_cascade(
            &plan,
            &CascadeOptions {
                auto_commit_dirty: true,
                dirty_commit_message: "chore: normal dirty files".into(),
                commit_parent_pointers: true,
                pointer_commit_message: Some("chore: bump selected pointer".into()),
                push_each: false,
                dry_run: false,
            },
            &cancel,
            |_| {},
        );
        assert!(
            outcomes.iter().all(|o| o.success),
            "expected cascade success, got: {outcomes:?}"
        );

        // Verify HEAD commit is the pointer commit and ONLY touches libs/selected
        let head_msg = run_git_readonly_checked(&root, ["log", "-1", "--format=%s"]).unwrap();
        assert_eq!(head_msg.trim(), "chore: bump selected pointer");
        let head_files = run_git_readonly_checked(
            &root,
            ["diff-tree", "--no-commit-id", "--name-only", "-r", "HEAD"],
        )
        .unwrap();
        let head_list: Vec<&str> = head_files.lines().collect();
        assert_eq!(head_list, vec!["libs/selected"]);

        // Verify HEAD~1 is the dirty commit and ONLY touches normal files (no submodule pointers!)
        let dirty_msg =
            run_git_readonly_checked(&root, ["log", "-1", "--format=%s", "HEAD~1"]).unwrap();
        assert_eq!(dirty_msg.trim(), "chore: normal dirty files");
        let dirty_files = run_git_readonly_checked(
            &root,
            ["diff-tree", "--no-commit-id", "--name-only", "-r", "HEAD~1"],
        )
        .unwrap();
        let mut dirty_list: Vec<&str> = dirty_files.lines().collect();
        dirty_list.sort();
        assert_eq!(dirty_list, vec!["app.txt", "new_note.txt"]);

        // Verify libs/unselected remained drifted and was NOT committed
        let remaining = get_changes(&root).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].path, "libs/unselected");
    }
}
