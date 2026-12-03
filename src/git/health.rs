use crate::git::cmd::{run_git_checked, run_git_readonly, validate_ref_arg};
use crate::git::manage::{UpdateOptions, sync_submodules, update_submodules};
use crate::git::repo_ops::{list_remotes, push_repo};
use crate::git::worktree::{list_worktrees, prune_worktrees};
use crate::git::{BranchState, GitError, InitState, RepoSnapshot, SubmoduleNode, short_sha};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

fn bounded_worker_count(task_count: usize) -> usize {
    let max_workers = thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, 8);
    task_count.min(max_workers)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum HealthSeverity {
    Error,
    Warning,
    Info,
}

impl HealthSeverity {
    pub fn label(self) -> &'static str {
        match self {
            HealthSeverity::Error => "Error",
            HealthSeverity::Warning => "Warning",
            HealthSeverity::Info => "Info",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HealthIssueKind {
    MergeConflict,
    UnpushedSubmoduleCommit,
    UrlConfigMismatch {
        gitmodules_url: String,
        config_url: String,
    },
    UninitializedSubmodule,
    DetachedHead {
        suggested_branch: String,
    },
    DirtySubmodule {
        change_count: usize,
    },
    DriftedPointer {
        recorded_sha: String,
        head_sha: String,
    },
    PrunableWorktree {
        worktree_path: PathBuf,
    },
    DiamondVersionSkew {
        canonical_url: String,
        divergent_count: usize,
    },
    MissingGitLfsBinary {
        submodule_id: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiamondPin {
    pub submodule_id: String,
    pub path: String,
    pub parent_repo_rel: String,
    pub rel_path_in_parent: String,
    pub recorded_sha: String,
    pub head_sha: String,
    pub branch: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiamondSkewGroup {
    pub canonical_url: String,
    pub pins: Vec<DiamondPin>,
}

fn canonicalize_submodule_url_for_diamond(node: &SubmoduleNode, parent_repo_path: &Path) -> String {
    let raw = node.url.trim();
    if raw.is_empty() {
        return String::new();
    }
    let resolved = if is_relative_submodule_url(raw) {
        resolve_parent_remote_url(parent_repo_path)
            .and_then(|parent_u| resolve_relative_url(&parent_u, raw))
            .unwrap_or_else(|| raw.to_string())
    } else {
        raw.to_string()
    };
    let mut norm = normalize_url(&resolved);
    if let Some(stripped) = norm.strip_suffix(".git") {
        norm = stripped.to_string();
    }
    norm
}

/// Detect diamond submodule version skew: multiple submodule instances across the hierarchy
/// pointing to the same canonical remote URL at >= 2 distinct recorded or HEAD SHAs.
pub fn detect_diamond_skew(snapshot: &RepoSnapshot) -> Vec<DiamondSkewGroup> {
    let root = &snapshot.root_path;
    let mut by_url: BTreeMap<String, Vec<DiamondPin>> = BTreeMap::new();

    for node in &snapshot.flat_submodules {
        let (parent_repo_path, parent_repo_rel) = match &node.parent_id {
            Some(pid) => snapshot
                .find_submodule(pid)
                .map(|p| (p.abs_path.clone(), p.id.clone()))
                .unwrap_or_else(|| (root.clone(), String::new())),
            None => (root.clone(), String::new()),
        };

        let canonical = canonicalize_submodule_url_for_diamond(node, &parent_repo_path);
        if canonical.is_empty() {
            continue;
        }

        let rel_path_in_parent = node
            .abs_path
            .strip_prefix(&parent_repo_path)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| node.id.clone());

        let branch = match &node.branch {
            BranchState::Branch(b) => Some(b.clone()),
            _ => None,
        };

        by_url.entry(canonical).or_default().push(DiamondPin {
            submodule_id: node.id.clone(),
            path: node.id.clone(),
            parent_repo_rel,
            rel_path_in_parent,
            recorded_sha: node.recorded_sha.clone(),
            head_sha: node.head_sha.clone().unwrap_or_default(),
            branch,
        });
    }

    let mut groups = Vec::new();
    for (canonical_url, pins) in by_url {
        if pins.len() < 2 {
            continue;
        }
        let mut distinct_shas: BTreeSet<&str> = BTreeSet::new();
        for p in &pins {
            if !p.recorded_sha.is_empty() {
                distinct_shas.insert(p.recorded_sha.as_str());
            }
            if !p.head_sha.is_empty() {
                distinct_shas.insert(p.head_sha.as_str());
            }
        }
        if distinct_shas.len() >= 2 {
            groups.push(DiamondSkewGroup {
                canonical_url,
                pins,
            });
        }
    }
    groups
}

/// Align every divergent initialized instance in `group` to `target_sha`, guarding dirty working
/// trees first, then staging each updated gitlink in its immediate parent repository.
pub fn align_diamond_skew(
    repo_root: &Path,
    group: &DiamondSkewGroup,
    target_sha: &str,
) -> Result<Vec<String>, GitError> {
    let valid_sha = validate_ref_arg(target_sha, "Target commit SHA")?;
    if valid_sha == "." {
        return Err(GitError::InvalidCommand(
            "Target commit SHA cannot be '.'".into(),
        ));
    }

    // Preflight: verify no initialized divergent submodule has uncommitted edits before mutating.
    for pin in &group.pins {
        let sub_abs = repo_root.join(&pin.path);
        if !sub_abs.join(".git").exists() {
            continue;
        }
        let status = run_git_readonly(&sub_abs, ["status", "--porcelain=v1", "-z"])?;
        if status.success() && !status.stdout.is_empty() {
            return Err(GitError::InvalidCommand(format!(
                "Cannot align diamond skew: submodule '{}' has uncommitted changes.",
                pin.submodule_id
            )));
        }
    }

    let mut updated = Vec::new();
    for pin in &group.pins {
        let sub_abs = repo_root.join(&pin.path);
        if !sub_abs.join(".git").exists() {
            continue;
        }
        run_git_checked(&sub_abs, ["checkout", valid_sha, "--"])?;

        let parent_abs = if pin.parent_repo_rel.is_empty() {
            repo_root.to_path_buf()
        } else {
            repo_root.join(&pin.parent_repo_rel)
        };
        if parent_abs.join(".git").exists() {
            run_git_checked(&parent_abs, ["add", "--", &pin.rel_path_in_parent])?;
        }
        updated.push(format!("{} -> {}", pin.submodule_id, short_sha(valid_sha)));
    }

    Ok(updated)
}

fn repo_uses_git_lfs(repo_path: &Path) -> bool {
    let attrs = repo_path.join(".gitattributes");
    std::fs::read_to_string(attrs)
        .map(|content| content.contains("filter=lfs"))
        .unwrap_or(false)
}

fn is_git_lfs_available(cwd: &Path) -> bool {
    run_git_readonly(cwd, ["lfs", "version"])
        .map(|o| o.success())
        .unwrap_or(false)
}

#[derive(Debug, Clone)]
pub struct HealthIssue {
    pub id: String,
    pub submodule_id: String,
    pub submodule_path: PathBuf,
    pub parent_repo_path: PathBuf,
    pub rel_path_in_parent: String,
    pub severity: HealthSeverity,
    pub title: String,
    pub detail: String,
    pub fix_label: Option<String>,
    pub safe_for_batch_fix: bool,
    pub kind: HealthIssueKind,
}

fn normalize_url(u: &str) -> String {
    let mut s = u.trim().replace('\\', "/");
    while s.ends_with('/') {
        s.pop();
    }
    #[cfg(windows)]
    {
        // Case-insensitive comparison for Windows drive paths (C:/... vs c:/...)
        let bytes = s.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            s = s.to_ascii_lowercase();
        }
    }
    s
}

fn is_relative_submodule_url(url: &str) -> bool {
    let u = url.trim();
    u.starts_with("./") || u.starts_with("../") || u.starts_with(r".\") || u.starts_with(r"..\")
}

/// Resolve a relative `.gitmodules` URL (`../sub.git`, `./sub.git`) against a parent remote URL
/// (matching Git's `submodule sync` URL resolution semantics).
fn resolve_relative_url(parent_remote_url: &str, rel_url: &str) -> Option<String> {
    let base = parent_remote_url.trim().replace('\\', "/");
    let rel = rel_url.trim().replace('\\', "/");

    // Split scheme/host prefix if present (e.g. `https://host/org/app.git` or `file:///C:/a/b`)
    let (prefix, path_part) = if let Some(idx) = base.find("://") {
        let after_scheme = &base[idx + 3..];
        if base[..idx].eq_ignore_ascii_case("file") {
            (&base[..idx + 3], after_scheme)
        } else {
            let slash = after_scheme.find('/')?;
            (&base[..idx + 3 + slash], &after_scheme[slash..])
        }
    } else if let Some((host, path)) = base.split_once(':')
        && !host.contains('/')
        && host.len() > 1
    {
        // SCP-like SSH `git@github.com:org/repo.git`
        (&base[..host.len() + 1], path)
    } else {
        ("", base.as_str())
    };

    let leading_slash = path_part.starts_with('/');
    let mut segments: Vec<&str> = path_part
        .trim_end_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();

    for seg in rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            other => segments.push(other),
        }
    }

    let joined = if leading_slash {
        format!("/{}", segments.join("/"))
    } else {
        segments.join("/")
    };
    Some(format!("{prefix}{joined}"))
}

fn resolve_parent_remote_url(parent_repo_path: &Path) -> Option<String> {
    let remotes = list_remotes(parent_repo_path).ok()?;
    remotes
        .iter()
        .find(|r| r.name == "origin")
        .or_else(|| remotes.first())
        .map(|r| r.fetch_url.clone())
        .filter(|u| !u.is_empty())
}

fn resolve_detached_suggested_branch(
    node: &SubmoduleNode,
    parent_branch: &BranchState,
) -> Option<String> {
    let candidate = match node.tracked_branch.as_deref().map(str::trim) {
        Some(".") => match parent_branch {
            BranchState::Branch(b) => Some(b.clone()),
            _ => None,
        },
        Some(b) if !b.is_empty() => Some(b.to_string()),
        _ => {
            // Try local branches currently pointing at HEAD first
            let at_head = run_git_readonly(
                &node.abs_path,
                ["branch", "--points-at", "HEAD", "--format=%(refname:short)"],
            )
            .ok()
            .filter(|o| o.success())
            .and_then(|o| {
                o.stdout
                    .lines()
                    .map(str::trim)
                    .find(|l| !l.is_empty() && !l.starts_with('('))
                    .map(ToOwned::to_owned)
            });

            at_head.or_else(|| {
                // Next try origin/HEAD default branch
                run_git_readonly(
                    &node.abs_path,
                    ["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
                )
                .ok()
                .filter(|o| o.success())
                .and_then(|o| {
                    o.stdout
                        .trim()
                        .strip_prefix("origin/")
                        .map(ToOwned::to_owned)
                })
                .or_else(|| Some("main".to_string()))
            })
        }
    }?;

    if candidate == "." {
        return None;
    }
    validate_ref_arg(&candidate, "Suggested branch")
        .ok()
        .map(ToOwned::to_owned)
}

/// Run a parallel health audit across all submodules in `snapshot`.
pub fn audit_repo(snapshot: &RepoSnapshot) -> Vec<HealthIssue> {
    let root = &snapshot.root_path;
    let nodes = &snapshot.flat_submodules;

    let mut all_issues: Vec<HealthIssue> = if nodes.is_empty() {
        Vec::new()
    } else {
        let worker_count = bounded_worker_count(nodes.len());
        let next_idx = AtomicUsize::new(0);
        let collected: Mutex<Vec<HealthIssue>> = Mutex::new(Vec::new());

        thread::scope(|s| {
            for _ in 0..worker_count {
                let next_ref = &next_idx;
                let collected_ref = &collected;
                s.spawn(move || {
                    loop {
                        let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                        let Some(node) = nodes.get(idx) else {
                            break;
                        };
                        let (parent_repo_path, parent_branch) = match &node.parent_id {
                            Some(pid) => snapshot
                                .find_submodule(pid)
                                .map(|p| (p.abs_path.clone(), p.branch.clone()))
                                .unwrap_or_else(|| (root.clone(), snapshot.branch.clone())),
                            None => (root.clone(), snapshot.branch.clone()),
                        };
                        let rel_path_in_parent = node
                            .abs_path
                            .strip_prefix(&parent_repo_path)
                            .map(|p| p.to_string_lossy().replace('\\', "/"))
                            .unwrap_or_else(|_| node.id.clone());

                        let issues = audit_single_submodule(
                            node,
                            &parent_repo_path,
                            &parent_branch,
                            &rel_path_in_parent,
                        );
                        if !issues.is_empty() {
                            let mut guard = collected_ref.lock().unwrap_or_else(|e| e.into_inner());
                            guard.extend(issues);
                        }
                    }
                });
            }
        });

        collected.into_inner().unwrap_or_else(|e| e.into_inner())
    };

    // Check root repository for stale/prunable worktrees
    if let Ok(wts) = list_worktrees(root) {
        for wt in wts.into_iter().filter(|w| w.prunable) {
            all_issues.push(HealthIssue {
                id: format!("prunable-wt:root:{}", wt.path.display()),
                submodule_id: "(root)".into(),
                submodule_path: root.clone(),
                parent_repo_path: root.clone(),
                rel_path_in_parent: String::new(),
                severity: HealthSeverity::Warning,
                title: "Prunable stale worktree".into(),
                detail: format!(
                    "Worktree '{}' is missing on disk ({}). Prune stale metadata to free its branch.",
                    wt.path.display(),
                    wt.prunable_reason
                        .as_deref()
                        .unwrap_or("directory not found")
                ),
                fix_label: Some("Prune Worktrees".into()),
                safe_for_batch_fix: true,
                kind: HealthIssueKind::PrunableWorktree {
                    worktree_path: wt.path,
                },
            });
        }
    }

    // Check diamond submodule version skew across hierarchy
    for group in detect_diamond_skew(snapshot) {
        let count = group.pins.len();
        let sub_list = group
            .pins
            .iter()
            .map(|p| format!("{} ({})", p.submodule_id, short_sha(&p.recorded_sha)))
            .collect::<Vec<_>>()
            .join(", ");
        all_issues.push(HealthIssue {
            id: format!("diamond-skew:{}", group.canonical_url),
            submodule_id: "(fleet)".into(),
            submodule_path: root.clone(),
            parent_repo_path: root.clone(),
            rel_path_in_parent: String::new(),
            severity: HealthSeverity::Warning,
            title: format!("Diamond dependency version skew ({count} instances)"),
            detail: format!(
                "Canonical URL '{}' is pinned at multiple commits: {sub_list}. Open Sync -> Topology to align.",
                group.canonical_url
            ),
            fix_label: Some("Open Topology".into()),
            safe_for_batch_fix: false,
            kind: HealthIssueKind::DiamondVersionSkew {
                canonical_url: group.canonical_url,
                divergent_count: count,
            },
        });
    }

    // Check `.gitattributes` `filter=lfs` without `git-lfs` binary available
    let lfs_missing = !is_git_lfs_available(root);
    if lfs_missing {
        if repo_uses_git_lfs(root) {
            all_issues.push(HealthIssue {
                id: "missing-git-lfs:root".into(),
                submodule_id: "(root)".into(),
                submodule_path: root.clone(),
                parent_repo_path: root.clone(),
                rel_path_in_parent: String::new(),
                severity: HealthSeverity::Warning,
                title: "Missing git-lfs binary".into(),
                detail: ".gitattributes tracks files with `filter=lfs`, but `git lfs` is not installed in PATH.".into(),
                fix_label: None,
                safe_for_batch_fix: false,
                kind: HealthIssueKind::MissingGitLfsBinary { submodule_id: None },
            });
        }
        for node in &snapshot.flat_submodules {
            if node.state != InitState::Uninitialized && repo_uses_git_lfs(&node.abs_path) {
                all_issues.push(HealthIssue {
                    id: format!("missing-git-lfs:{}", node.id),
                    submodule_id: node.id.clone(),
                    submodule_path: node.abs_path.clone(),
                    parent_repo_path: root.clone(),
                    rel_path_in_parent: node.id.clone(),
                    severity: HealthSeverity::Warning,
                    title: "Missing git-lfs binary".into(),
                    detail: format!(
                        "Submodule '{}' uses `filter=lfs` in .gitattributes, but `git lfs` is not installed.",
                        node.id
                    ),
                    fix_label: None,
                    safe_for_batch_fix: false,
                    kind: HealthIssueKind::MissingGitLfsBinary {
                        submodule_id: Some(node.id.clone()),
                    },
                });
            }
        }
    }

    all_issues.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then_with(|| a.submodule_id.cmp(&b.submodule_id))
    });
    all_issues
}

fn audit_single_submodule(
    node: &SubmoduleNode,
    parent_repo_path: &Path,
    parent_branch: &BranchState,
    rel_path_in_parent: &str,
) -> Vec<HealthIssue> {
    let mut issues = Vec::new();

    // 0. Gitlink merge conflict
    if node.state == InitState::MergeConflict {
        issues.push(HealthIssue {
            id: format!("conflict:{}", node.id),
            submodule_id: node.id.clone(),
            submodule_path: node.abs_path.clone(),
            parent_repo_path: parent_repo_path.to_path_buf(),
            rel_path_in_parent: rel_path_in_parent.to_string(),
            severity: HealthSeverity::Error,
            title: "Submodule merge conflict".into(),
            detail: "Parent index has unmerged gitlink stages for this submodule. Resolve the conflict and stage the desired commit pointer.".into(),
            fix_label: None,
            safe_for_batch_fix: false,
            kind: HealthIssueKind::MergeConflict,
        });
    }

    // 1. Uninitialized submodule
    if node.state == InitState::Uninitialized {
        issues.push(HealthIssue {
            id: format!("uninit:{}", node.id),
            submodule_id: node.id.clone(),
            submodule_path: node.abs_path.clone(),
            parent_repo_path: parent_repo_path.to_path_buf(),
            rel_path_in_parent: rel_path_in_parent.to_string(),
            severity: HealthSeverity::Warning,
            title: "Uninitialized submodule".into(),
            detail: "Submodule is registered in .gitmodules but not checked out on disk.".into(),
            fix_label: Some("Init & Update".into()),
            safe_for_batch_fix: true,
            kind: HealthIssueKind::UninitializedSubmodule,
        });
        return issues;
    }

    // 2. .gitmodules vs .git/config URL mismatch (handling relative URLs properly)
    if !node.url.trim().is_empty()
        && let Ok(out) = run_git_readonly(
            parent_repo_path,
            [
                "config",
                "--local",
                "--get",
                &format!("submodule.{}.url", node.name),
            ],
        )
        && out.success()
    {
        let cfg_url = out.stdout.trim();
        if !cfg_url.is_empty() {
            let expected_url = if is_relative_submodule_url(&node.url) {
                resolve_parent_remote_url(parent_repo_path)
                    .and_then(|parent_u| resolve_relative_url(&parent_u, &node.url))
                    .unwrap_or_else(|| node.url.clone())
            } else {
                node.url.clone()
            };

            if normalize_url(cfg_url) != normalize_url(&expected_url)
                && normalize_url(cfg_url) != normalize_url(&node.url)
            {
                issues.push(HealthIssue {
                    id: format!("url-mismatch:{}", node.id),
                    submodule_id: node.id.clone(),
                    submodule_path: node.abs_path.clone(),
                    parent_repo_path: parent_repo_path.to_path_buf(),
                    rel_path_in_parent: rel_path_in_parent.to_string(),
                    severity: HealthSeverity::Warning,
                    title: "URL mismatch between .gitmodules and .git/config".into(),
                    detail: format!(
                        ".gitmodules points to '{}' while .git/config points to '{}'.",
                        node.url, cfg_url
                    ),
                    fix_label: Some("Sync URL".into()),
                    safe_for_batch_fix: true,
                    kind: HealthIssueKind::UrlConfigMismatch {
                        gitmodules_url: node.url.clone(),
                        config_url: cfg_url.to_string(),
                    },
                });
            }
        }
    }

    // 3. Unpushed commit check (only if submodule has at least one remote, and not shallowly pinned)
    if let Some(head_sha) = node.head_sha.as_deref()
        && validate_ref_arg(head_sha, "HEAD SHA").is_ok()
        && let Ok(rem_out) = run_git_readonly(&node.abs_path, ["remote"])
        && rem_out.success()
        && !rem_out.stdout.trim().is_empty()
    {
        let is_shallow_pinned = !node.is_drifted()
            && run_git_readonly(&node.abs_path, ["rev-parse", "--is-shallow-repository"])
                .is_ok_and(|o| o.success() && o.stdout.trim() == "true");

        if !is_shallow_pinned
            && let Ok(cnt_out) = run_git_readonly(
                &node.abs_path,
                [
                    "rev-list",
                    "--count",
                    head_sha,
                    "--not",
                    "--remotes",
                    "--tags",
                ],
            )
            && cnt_out.success()
            && cnt_out.stdout.trim().parse::<u64>().unwrap_or(0) > 0
        {
            issues.push(HealthIssue {
                id: format!("unpushed:{}", node.id),
                submodule_id: node.id.clone(),
                submodule_path: node.abs_path.clone(),
                parent_repo_path: parent_repo_path.to_path_buf(),
                rel_path_in_parent: rel_path_in_parent.to_string(),
                severity: HealthSeverity::Error,
                title: "Unpushed submodule commit".into(),
                detail: format!(
                    "Commit {} does not exist on any remote-tracking branch or tag. Pushing a parent pointer to this commit will break clones & CI.",
                    node.short_head_sha()
                ),
                fix_label: if matches!(node.branch, BranchState::Branch(_)) {
                    Some("Push branch".into())
                } else {
                    None
                },
                safe_for_batch_fix: false,
                kind: HealthIssueKind::UnpushedSubmoduleCommit,
            });
        }
    }

    // 4. Detached HEAD (resolving `branch = .`, guarding against unintended commit jump)
    if node.branch.is_detached() {
        let suggested_opt = resolve_detached_suggested_branch(node, parent_branch);
        let safe_batch = if !node.is_dirty()
            && let Some(ref b) = suggested_opt
            && let Some(ref head_sha) = node.head_sha
        {
            run_git_readonly(
                &node.abs_path,
                [
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("refs/heads/{b}"),
                ],
            )
            .is_ok_and(|o| o.success() && o.stdout.trim() == head_sha.as_str())
        } else {
            false
        };

        let (fix_label, suggested_branch) = match suggested_opt {
            Some(b) => (Some(format!("Checkout {b}")), b),
            None => (None, String::new()),
        };

        issues.push(HealthIssue {
            id: format!("detached:{}", node.id),
            submodule_id: node.id.clone(),
            submodule_path: node.abs_path.clone(),
            parent_repo_path: parent_repo_path.to_path_buf(),
            rel_path_in_parent: rel_path_in_parent.to_string(),
            severity: HealthSeverity::Warning,
            title: "Detached HEAD".into(),
            detail: format!(
                "Checked out at {} without an active local branch. New commits risk being orphaned.",
                node.short_head_sha()
            ),
            fix_label,
            safe_for_batch_fix: safe_batch,
            kind: HealthIssueKind::DetachedHead { suggested_branch },
        });
    }

    // 5. Dirty working tree
    if node.is_dirty() {
        issues.push(HealthIssue {
            id: format!("dirty:{}", node.id),
            submodule_id: node.id.clone(),
            submodule_path: node.abs_path.clone(),
            parent_repo_path: parent_repo_path.to_path_buf(),
            rel_path_in_parent: rel_path_in_parent.to_string(),
            severity: HealthSeverity::Info,
            title: format!("{} uncommitted change(s)", node.total_changes()),
            detail:
                "Uncommitted edits inside this submodule can block parent checkouts or updates."
                    .into(),
            fix_label: Some("Stash changes".into()),
            safe_for_batch_fix: false,
            kind: HealthIssueKind::DirtySubmodule {
                change_count: node.total_changes(),
            },
        });
    }

    // 6. Drifted parent pointer
    if node.is_drifted() {
        issues.push(HealthIssue {
            id: format!("drift:{}", node.id),
            submodule_id: node.id.clone(),
            submodule_path: node.abs_path.clone(),
            parent_repo_path: parent_repo_path.to_path_buf(),
            rel_path_in_parent: rel_path_in_parent.to_string(),
            severity: HealthSeverity::Info,
            title: "Parent pointer drift".into(),
            detail: format!(
                "Parent records {} while submodule HEAD is {}.",
                node.short_recorded_sha(),
                node.short_head_sha()
            ),
            fix_label: Some("Open Pointer Sync".into()),
            safe_for_batch_fix: false,
            kind: HealthIssueKind::DriftedPointer {
                recorded_sha: node.recorded_sha.clone(),
                head_sha: node.head_sha.clone().unwrap_or_default(),
            },
        });
    }

    // 7. Prunable stale worktrees inside initialized submodule
    if let Ok(wts) = list_worktrees(&node.abs_path) {
        for wt in wts.into_iter().filter(|w| w.prunable) {
            issues.push(HealthIssue {
                id: format!("prunable-wt:{}:{}", node.id, wt.path.display()),
                submodule_id: node.id.clone(),
                submodule_path: node.abs_path.clone(),
                parent_repo_path: parent_repo_path.to_path_buf(),
                rel_path_in_parent: rel_path_in_parent.to_string(),
                severity: HealthSeverity::Warning,
                title: "Prunable stale worktree".into(),
                detail: format!(
                    "Submodule worktree '{}' is missing on disk ({}). Prune stale metadata to free its branch.",
                    wt.path.display(),
                    wt.prunable_reason
                        .as_deref()
                        .unwrap_or("directory not found")
                ),
                fix_label: Some("Prune Worktrees".into()),
                safe_for_batch_fix: true,
                kind: HealthIssueKind::PrunableWorktree {
                    worktree_path: wt.path,
                },
            });
        }
    }

    issues
}

/// Apply the automated fix for a single health issue.
pub fn apply_health_fix(issue: &HealthIssue) -> Result<String, GitError> {
    match &issue.kind {
        HealthIssueKind::MergeConflict => Ok(
            "Resolve the submodule merge conflict manually in the parent repository before continuing."
                .into(),
        ),
        HealthIssueKind::UninitializedSubmodule => {
            update_submodules(
                &issue.parent_repo_path,
                &UpdateOptions {
                    init: true,
                    recursive: true,
                    paths: vec![issue.rel_path_in_parent.clone()],
                    ..Default::default()
                },
            )?;
            Ok(format!("Initialized {}", issue.submodule_id))
        }
        HealthIssueKind::UrlConfigMismatch { .. } => {
            sync_submodules(
                &issue.parent_repo_path,
                true,
                std::slice::from_ref(&issue.rel_path_in_parent),
            )?;
            Ok(format!("Synced URL for {}", issue.submodule_id))
        }
        HealthIssueKind::DetachedHead { suggested_branch } => {
            let b = validate_ref_arg(suggested_branch, "Suggested branch")?;
            if b == "." {
                return Err(GitError::InvalidCommand(
                    "Refusing to run `git checkout .` on a submodule".into(),
                ));
            }
            run_git_checked(&issue.submodule_path, ["checkout", b, "--"])?;
            Ok(format!("Checked out '{b}' in {}", issue.submodule_id))
        }
        HealthIssueKind::UnpushedSubmoduleCommit => {
            push_repo(&issue.submodule_path, true, false)?;
            Ok(format!("Pushed {}", issue.submodule_id))
        }
        HealthIssueKind::DirtySubmodule { .. } => {
            run_git_checked(
                &issue.submodule_path,
                ["stash", "push", "-u", "-m", "subflow-health-stash"],
            )?;
            Ok(format!("Stashed changes in {}", issue.submodule_id))
        }
        HealthIssueKind::DriftedPointer { .. } => Ok(
            "Open the Pointer Sync tab to commit updated submodule pointers.".into(),
        ),
        HealthIssueKind::PrunableWorktree { .. } => {
            prune_worktrees(&issue.submodule_path)?;
            Ok(format!("Pruned stale worktrees in {}", issue.submodule_id))
        }
        HealthIssueKind::DiamondVersionSkew { canonical_url, .. } => Ok(format!(
            "Open Sync -> Topology to choose a target commit and align '{canonical_url}'."
        )),
        HealthIssueKind::MissingGitLfsBinary { .. } => Ok(
            "Install git-lfs (https://git-lfs.com) and run `git lfs install` to fetch tracked LFS objects.".into(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_health_severity_ordering_and_labels() {
        assert!(HealthSeverity::Error < HealthSeverity::Warning);
        assert!(HealthSeverity::Warning < HealthSeverity::Info);
        assert_eq!(HealthSeverity::Error.label(), "Error");
        assert_eq!(HealthSeverity::Warning.label(), "Warning");
        assert_eq!(HealthSeverity::Info.label(), "Info");
    }

    #[test]
    fn test_url_normalization_and_relative_url_resolution() {
        assert_eq!(
            normalize_url("https://github.com/org/repo///"),
            "https://github.com/org/repo"
        );
        #[cfg(windows)]
        assert_eq!(normalize_url(r"C:\Repos\App\"), "c:/repos/app");

        assert!(is_relative_submodule_url("../lib.git"));
        assert!(is_relative_submodule_url("./nested/lib.git"));
        assert!(is_relative_submodule_url(r"..\lib.git"));
        assert!(!is_relative_submodule_url("https://github.com/org/lib.git"));
        assert!(!is_relative_submodule_url("git@github.com:org/lib.git"));

        assert_eq!(
            resolve_relative_url("https://github.com/org/app.git", "../lib.git").as_deref(),
            Some("https://github.com/org/lib.git")
        );
        assert_eq!(
            resolve_relative_url("git@github.com:org/app.git", "../lib.git").as_deref(),
            Some("git@github.com:org/lib.git")
        );
        assert_eq!(
            resolve_relative_url("file:///C:/repos/app", "../lib").as_deref(),
            Some("file:///C:/repos/lib")
        );
    }

    #[test]
    fn test_detect_diamond_skew_including_nested_parents() {
        let root = PathBuf::from("/virtual/root");
        let make_node =
            |id: &str, parent: Option<&str>, url: &str, rec: &str, head: &str| SubmoduleNode {
                id: id.into(),
                name: id.into(),
                rel_path: PathBuf::from(id),
                abs_path: root.join(id),
                parent_id: parent.map(ToOwned::to_owned),
                depth: if parent.is_some() { 1 } else { 0 },
                url: url.into(),
                tracked_branch: Some("main".into()),
                state: InitState::Clean,
                recorded_sha: rec.into(),
                head_sha: Some(head.into()),
                head_subject: None,
                branch: BranchState::Branch("main".into()),
                ahead: 0,
                behind: 0,
                staged_count: 0,
                unstaged_count: 0,
                untracked_count: 0,
                pointer_staged_in_parent: false,
                children: Vec::new(),
            };

        let parent_a = make_node(
            "libs/a",
            None,
            "https://example.com/a.git",
            "1111111",
            "1111111",
        );
        let nested_common = make_node(
            "libs/a/common",
            Some("libs/a"),
            "https://example.com/common.git",
            "aaaaaaa",
            "aaaaaaa",
        );
        let direct_common = make_node(
            "libs/common",
            None,
            "https://example.com/common",
            "bbbbbbb",
            "bbbbbbb",
        );
        let snap = RepoSnapshot {
            root_path: root,
            repo_name: "root".into(),
            branch: BranchState::Branch("main".into()),
            head_sha: "0000000".into(),
            head_subject: "init".into(),
            ahead: 0,
            behind: 0,
            staged_count: 0,
            unstaged_count: 0,
            untracked_count: 0,
            tree: Vec::new(),
            flat_submodules: vec![parent_a, nested_common, direct_common],
        };

        let groups = detect_diamond_skew(&snap);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].canonical_url, "https://example.com/common");
        assert_eq!(groups[0].pins.len(), 2);
        let nested_pin = groups[0]
            .pins
            .iter()
            .find(|p| p.submodule_id == "libs/a/common")
            .unwrap();
        assert_eq!(nested_pin.parent_repo_rel, "libs/a");
        assert_eq!(nested_pin.rel_path_in_parent, "common");
    }
}
