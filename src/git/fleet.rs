use crate::git::ShellMode;
use crate::git::cmd::{run_git_checked, run_git_readonly, validate_ref_arg};
use crate::git::repo_ops::{create_tag, push_tag};
use crate::git::worktree::{
    AddWorktreeOptions, WorktreeAddMode, add_worktree, audit_worktree_submodule_safety,
    derive_worktree_folder_name, list_worktrees, remove_worktree,
};
use crate::runner::{ExecutionMode, ForeachRequest, ForeachTarget};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FleetBranchOp {
    CreateAndSwitch {
        branch: String,
        start_point: Option<String>,
        switch_if_exists: bool,
    },
    SwitchExisting {
        branch: String,
    },
    DeleteLocal {
        branch: String,
        force: bool,
    },
}

#[derive(Debug, Clone)]
pub struct FleetTargetResult {
    pub target_id: String,
    pub path: PathBuf,
    pub success: bool,
    pub message: String,
}

fn validate_fleet_branch_op(op: &FleetBranchOp) -> Result<(), String> {
    match op {
        FleetBranchOp::CreateAndSwitch {
            branch,
            start_point,
            ..
        } => {
            let b = validate_ref_arg(branch, "Branch name").map_err(|e| e.to_string())?;
            if b == "." {
                return Err("Branch name cannot be '.'".into());
            }
            if let Some(sp) = start_point
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                validate_ref_arg(sp, "Start point").map_err(|e| e.to_string())?;
            }
            Ok(())
        }
        FleetBranchOp::SwitchExisting { branch } => {
            let b = validate_ref_arg(branch, "Branch name").map_err(|e| e.to_string())?;
            if b == "." {
                return Err("Branch name cannot be '.'".into());
            }
            Ok(())
        }
        FleetBranchOp::DeleteLocal { branch, .. } => {
            let b = validate_ref_arg(branch, "Branch name").map_err(|e| e.to_string())?;
            if b == "." {
                return Err("Branch name cannot be '.'".into());
            }
            Ok(())
        }
    }
}

/// Execute a coordinated branch operation across a fleet of repositories/submodules.
pub fn execute_fleet_branch(
    targets: &[ForeachTarget],
    op: &FleetBranchOp,
) -> Vec<FleetTargetResult> {
    let mut results = Vec::with_capacity(targets.len());

    if let Err(err_msg) = validate_fleet_branch_op(op) {
        for target in targets {
            results.push(FleetTargetResult {
                target_id: target.id.clone(),
                path: target.abs_path.clone(),
                success: false,
                message: err_msg.clone(),
            });
        }
        return results;
    }

    for target in targets {
        // Check `.git` marker, not merely directory existence: Git creates an empty directory for
        // uninitialized submodules, and running Git inside it would traverse up to the parent repo!
        if !target.abs_path.join(".git").exists() {
            results.push(FleetTargetResult {
                target_id: target.id.clone(),
                path: target.abs_path.clone(),
                success: false,
                message: "Submodule is uninitialized (no .git marker)".into(),
            });
            continue;
        }

        let res = match op {
            FleetBranchOp::CreateAndSwitch {
                branch,
                start_point,
                switch_if_exists,
            } => {
                let b = branch.trim();
                let exists = run_git_readonly(
                    &target.abs_path,
                    [
                        "show-ref",
                        "--verify",
                        "--quiet",
                        &format!("refs/heads/{b}"),
                    ],
                )
                .is_ok_and(|o| o.success());

                if exists && *switch_if_exists {
                    run_git_checked(&target.abs_path, ["checkout", b, "--"])
                        .map(|_| format!("Switched to existing branch '{b}'"))
                } else {
                    let mut args = vec!["checkout", "-b", b];
                    if let Some(sp) = start_point
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        args.push(sp);
                    }
                    args.push("--");
                    run_git_checked(&target.abs_path, args)
                        .map(|_| format!("Created and switched to '{b}'"))
                }
            }
            FleetBranchOp::SwitchExisting { branch } => {
                let b = branch.trim();
                run_git_checked(&target.abs_path, ["checkout", b, "--"])
                    .map(|_| format!("Switched to '{b}'"))
            }
            FleetBranchOp::DeleteLocal { branch, force } => {
                let b = branch.trim();
                let flag = if *force { "-D" } else { "-d" };
                run_git_checked(&target.abs_path, ["branch", flag, "--", b])
                    .map(|_| format!("Deleted local branch '{b}'"))
            }
        };

        match res {
            Ok(msg) => results.push(FleetTargetResult {
                target_id: target.id.clone(),
                path: target.abs_path.clone(),
                success: true,
                message: msg,
            }),
            Err(e) => results.push(FleetTargetResult {
                target_id: target.id.clone(),
                path: target.abs_path.clone(),
                success: false,
                message: e.to_string(),
            }),
        }
    }

    results
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FleetQuickOp {
    FetchAll,
    PullFastForward,
    PushAll,
    StashPush,
    StashPop,
    ReattachDetached,
}

impl FleetQuickOp {
    pub fn label(self) -> &'static str {
        match self {
            FleetQuickOp::FetchAll => "Fetch All (--prune)",
            FleetQuickOp::PullFastForward => "Pull (--ff-only)",
            FleetQuickOp::PushAll => "Push",
            FleetQuickOp::StashPush => "Stash Changes",
            FleetQuickOp::StashPop => "Pop Stash",
            FleetQuickOp::ReattachDetached => "Re-attach Detached HEADs",
        }
    }

    pub fn build_request(
        self,
        run_id: u64,
        targets: Vec<ForeachTarget>,
        max_workers: usize,
    ) -> ForeachRequest {
        // Never run fleet operations against uninitialized submodule directories (empty dir without .git).
        let initialized_targets: Vec<ForeachTarget> = targets
            .into_iter()
            .filter(|t| t.abs_path.join(".git").exists())
            .collect();

        let (command, filtered_targets) = match self {
            FleetQuickOp::FetchAll => ("git fetch --all --prune".into(), initialized_targets),
            FleetQuickOp::PullFastForward => ("git pull --ff-only".into(), initialized_targets),
            FleetQuickOp::PushAll => ("git push".into(), initialized_targets),
            FleetQuickOp::StashPush => {
                let dirty: Vec<_> = initialized_targets
                    .into_iter()
                    .filter(|t| t.is_dirty)
                    .collect();
                ("git stash push -u -m subflow-fleet-stash".into(), dirty)
            }
            FleetQuickOp::StashPop => ("git stash pop".into(), initialized_targets),
            FleetQuickOp::ReattachDetached => {
                // Exclude targets whose tracked_branch is `.` or starts with `-` so we never
                // accidentally execute `git checkout .` (which discards unstaged work!).
                let detached: Vec<_> = initialized_targets
                    .into_iter()
                    .filter(|t| {
                        if !t.is_detached {
                            return false;
                        }
                        match t.tracked_branch.as_deref().map(str::trim) {
                            Some(".") => false,
                            Some(b) if b.starts_with('-') => false,
                            _ => true,
                        }
                    })
                    .collect();
                ("git checkout {tracked_branch} --".into(), detached)
            }
        };

        ForeachRequest {
            run_id,
            command,
            shell: ShellMode::DirectGit,
            targets: filtered_targets,
            mode: ExecutionMode::Parallel {
                max_workers: max_workers.max(1),
            },
            dry_run: false,
        }
    }
}

/// Create a Git tag (and optionally push it to `push_remote`) across all initialized fleet targets.
pub fn execute_fleet_tag(
    targets: &[ForeachTarget],
    tag_name: &str,
    message: Option<&str>,
    push_remote: Option<&str>,
) -> Vec<FleetTargetResult> {
    let mut results = Vec::with_capacity(targets.len());

    let valid_tag = match validate_ref_arg(tag_name, "Tag name") {
        Ok(t) if t != "." => t,
        Ok(_) => {
            for target in targets {
                results.push(FleetTargetResult {
                    target_id: target.id.clone(),
                    path: target.abs_path.clone(),
                    success: false,
                    message: "Tag name cannot be '.'".into(),
                });
            }
            return results;
        }
        Err(e) => {
            let err_msg = e.to_string();
            for target in targets {
                results.push(FleetTargetResult {
                    target_id: target.id.clone(),
                    path: target.abs_path.clone(),
                    success: false,
                    message: err_msg.clone(),
                });
            }
            return results;
        }
    };

    let valid_remote = match push_remote.map(str::trim).filter(|r| !r.is_empty()) {
        Some(r) => match validate_ref_arg(r, "Remote name") {
            Ok(valid) if valid != "." => Some(valid),
            Ok(_) => {
                for target in targets {
                    results.push(FleetTargetResult {
                        target_id: target.id.clone(),
                        path: target.abs_path.clone(),
                        success: false,
                        message: "Remote name cannot be '.'".into(),
                    });
                }
                return results;
            }
            Err(e) => {
                let err_msg = e.to_string();
                for target in targets {
                    results.push(FleetTargetResult {
                        target_id: target.id.clone(),
                        path: target.abs_path.clone(),
                        success: false,
                        message: err_msg.clone(),
                    });
                }
                return results;
            }
        },
        None => None,
    };

    for target in targets {
        if !target.abs_path.join(".git").exists() {
            results.push(FleetTargetResult {
                target_id: target.id.clone(),
                path: target.abs_path.clone(),
                success: false,
                message: "Submodule is uninitialized (no .git marker)".into(),
            });
            continue;
        }

        match create_tag(&target.abs_path, valid_tag, message, None) {
            Ok(_) => {
                if let Some(remote) = valid_remote {
                    match push_tag(&target.abs_path, remote, valid_tag) {
                        Ok(_) => results.push(FleetTargetResult {
                            target_id: target.id.clone(),
                            path: target.abs_path.clone(),
                            success: true,
                            message: format!("Created and pushed tag '{valid_tag}' to '{remote}'"),
                        }),
                        Err(e) => results.push(FleetTargetResult {
                            target_id: target.id.clone(),
                            path: target.abs_path.clone(),
                            success: false,
                            message: format!(
                                "Created local tag '{valid_tag}', but push to '{remote}' failed: {e}"
                            ),
                        }),
                    }
                } else {
                    results.push(FleetTargetResult {
                        target_id: target.id.clone(),
                        path: target.abs_path.clone(),
                        success: true,
                        message: format!("Created tag '{valid_tag}'"),
                    });
                }
            }
            Err(e) => results.push(FleetTargetResult {
                target_id: target.id.clone(),
                path: target.abs_path.clone(),
                success: false,
                message: e.to_string(),
            }),
        }
    }

    results
}

/// Checkout a specific Git ref (tag, branch, or commit SHA) across all initialized fleet targets.
pub fn execute_fleet_pin_ref(targets: &[ForeachTarget], git_ref: &str) -> Vec<FleetTargetResult> {
    let mut results = Vec::with_capacity(targets.len());

    let valid_ref = match validate_ref_arg(git_ref, "Target ref") {
        Ok(r) if r != "." => r,
        Ok(_) => {
            for target in targets {
                results.push(FleetTargetResult {
                    target_id: target.id.clone(),
                    path: target.abs_path.clone(),
                    success: false,
                    message: "Target ref cannot be '.'".into(),
                });
            }
            return results;
        }
        Err(e) => {
            let err_msg = e.to_string();
            for target in targets {
                results.push(FleetTargetResult {
                    target_id: target.id.clone(),
                    path: target.abs_path.clone(),
                    success: false,
                    message: err_msg.clone(),
                });
            }
            return results;
        }
    };

    for target in targets {
        if !target.abs_path.join(".git").exists() {
            results.push(FleetTargetResult {
                target_id: target.id.clone(),
                path: target.abs_path.clone(),
                success: false,
                message: "Submodule is uninitialized (no .git marker)".into(),
            });
            continue;
        }

        match run_git_checked(&target.abs_path, ["checkout", valid_ref, "--"]) {
            Ok(_) => results.push(FleetTargetResult {
                target_id: target.id.clone(),
                path: target.abs_path.clone(),
                success: true,
                message: format!("Checked out '{valid_ref}'"),
            }),
            Err(e) => results.push(FleetTargetResult {
                target_id: target.id.clone(),
                path: target.abs_path.clone(),
                success: false,
                message: e.to_string(),
            }),
        }
    }

    results
}

#[derive(Debug, Clone)]
pub struct FleetWorktreeRequest {
    pub targets: Vec<ForeachTarget>,
    pub parent_dir: PathBuf,
    pub folder_prefix: String,
    pub branch: String,
    pub start_point: Option<String>,
    pub create_new_branch: bool,
}

/// Batch-create independent worktrees across checked fleet targets in parallel.
/// Pre-checks `list_worktrees` per target to report clear branch-lock conflicts cleanly.
pub fn execute_fleet_worktree_add(
    req: &FleetWorktreeRequest,
    max_workers: usize,
) -> Vec<FleetTargetResult> {
    let mut results = Vec::with_capacity(req.targets.len());

    let valid_branch = match validate_ref_arg(&req.branch, "Branch name") {
        Ok(b) if b != "." => b.to_string(),
        Ok(_) => {
            for target in &req.targets {
                results.push(FleetTargetResult {
                    target_id: target.id.clone(),
                    path: target.abs_path.clone(),
                    success: false,
                    message: "Branch name cannot be '.'".into(),
                });
            }
            return results;
        }
        Err(e) => {
            let msg = e.to_string();
            for target in &req.targets {
                results.push(FleetTargetResult {
                    target_id: target.id.clone(),
                    path: target.abs_path.clone(),
                    success: false,
                    message: msg.clone(),
                });
            }
            return results;
        }
    };

    let valid_start = match req
        .start_point
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(sp) => match validate_ref_arg(sp, "Start point") {
            Ok(v) if v != "." => Some(v.to_string()),
            Ok(_) => {
                for target in &req.targets {
                    results.push(FleetTargetResult {
                        target_id: target.id.clone(),
                        path: target.abs_path.clone(),
                        success: false,
                        message: "Start point cannot be '.'".into(),
                    });
                }
                return results;
            }
            Err(e) => {
                let msg = e.to_string();
                for target in &req.targets {
                    results.push(FleetTargetResult {
                        target_id: target.id.clone(),
                        path: target.abs_path.clone(),
                        success: false,
                        message: msg.clone(),
                    });
                }
                return results;
            }
        },
        None => None,
    };

    let workers = max_workers.clamp(1, 8).min(req.targets.len().max(1));
    let queue: Arc<Mutex<Vec<(usize, ForeachTarget)>>> = Arc::new(Mutex::new(
        req.targets.iter().cloned().enumerate().collect(),
    ));
    let out: Arc<Mutex<Vec<(usize, FleetTargetResult)>>> =
        Arc::new(Mutex::new(Vec::with_capacity(req.targets.len())));

    let mut handles = Vec::with_capacity(workers);
    for _ in 0..workers {
        let queue = Arc::clone(&queue);
        let out = Arc::clone(&out);
        let parent_dir = req.parent_dir.clone();
        let folder_prefix = req.folder_prefix.clone();
        let branch = valid_branch.clone();
        let start_point = valid_start.clone();
        let create_new_branch = req.create_new_branch;

        handles.push(thread::spawn(move || {
            loop {
                let item = {
                    let mut guard = queue.lock().unwrap_or_else(|e| e.into_inner());
                    if guard.is_empty() {
                        None
                    } else {
                        Some(guard.remove(0))
                    }
                };
                let Some((idx, target)) = item else {
                    break;
                };

                let res = if !target.abs_path.join(".git").exists() {
                    FleetTargetResult {
                        target_id: target.id.clone(),
                        path: target.abs_path.clone(),
                        success: false,
                        message: "Submodule is uninitialized (no .git marker)".into(),
                    }
                } else if let Ok(wts) = list_worktrees(&target.abs_path)
                    && let Some(conflict) = wts
                        .iter()
                        .find(|w| w.branch.as_deref() == Some(branch.as_str()))
                {
                    FleetTargetResult {
                        target_id: target.id.clone(),
                        path: target.abs_path.clone(),
                        success: false,
                        message: format!(
                            "Branch '{branch}' is already checked out in worktree '{}'",
                            conflict.path.display()
                        ),
                    }
                } else {
                    let prefix_base = if folder_prefix.trim().is_empty() {
                        target.name.clone()
                    } else {
                        format!("{}-{}", folder_prefix.trim(), target.name)
                    };
                    let folder_name = derive_worktree_folder_name(&prefix_base, &branch);
                    let opts = AddWorktreeOptions {
                        parent_dir: parent_dir.clone(),
                        folder_name,
                        mode: if create_new_branch {
                            WorktreeAddMode::NewBranch {
                                branch: branch.clone(),
                                start_point: start_point.clone(),
                                track: false,
                            }
                        } else {
                            WorktreeAddMode::ExistingBranch {
                                branch: branch.clone(),
                            }
                        },
                        init_submodules: false,
                        allow_file_protocol: false,
                    };
                    match add_worktree(&target.abs_path, &opts) {
                        Ok(added) => FleetTargetResult {
                            target_id: target.id.clone(),
                            path: added.path.clone(),
                            success: true,
                            message: format!("Created worktree at {}", added.path.display()),
                        },
                        Err(e) => FleetTargetResult {
                            target_id: target.id.clone(),
                            path: target.abs_path.clone(),
                            success: false,
                            message: e.to_string(),
                        },
                    }
                };

                out.lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push((idx, res));
            }
        }));
    }

    for h in handles {
        let _ = h.join();
    }

    let mut collected = out.lock().unwrap_or_else(|e| e.into_inner()).clone();
    collected.sort_by_key(|(idx, _)| *idx);
    collected.into_iter().map(|(_, r)| r).collect()
}

/// Batch-remove worktrees `(target_id, main_repo_path, worktree_path)` with unpushed-submodule guard
/// unless `force == true`.
pub fn execute_fleet_worktree_remove(
    targets: Vec<(String, PathBuf, PathBuf)>,
    force: bool,
) -> Vec<FleetTargetResult> {
    let mut results = Vec::with_capacity(targets.len());
    for (target_id, repo_path, wt_path) in targets {
        if !force {
            let safety = audit_worktree_submodule_safety(&wt_path);
            if safety.has_risk() {
                results.push(FleetTargetResult {
                    target_id,
                    path: wt_path,
                    success: false,
                    message: format!(
                        "Blocked removal: {} dirty submodule(s), {} unpushed submodule commit(s). Re-run with Force to override.",
                        safety.dirty_submodules.len(),
                        safety.total_unpushed_commits
                    ),
                });
                continue;
            }
        }
        match remove_worktree(&repo_path, &wt_path, force, force) {
            Ok(_) => results.push(FleetTargetResult {
                target_id,
                path: wt_path,
                success: true,
                message: "Removed worktree".into(),
            }),
            Err(e) => results.push(FleetTargetResult {
                target_id,
                path: wt_path,
                success: false,
                message: e.to_string(),
            }),
        }
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(
        id: &str,
        dir: &std::path::Path,
        is_dirty: bool,
        is_detached: bool,
        tracked: Option<&str>,
    ) -> ForeachTarget {
        ForeachTarget {
            id: id.into(),
            name: id.into(),
            sm_path: id.into(),
            abs_path: dir.to_path_buf(),
            sha1: "aaaaaaa".into(),
            toplevel: dir.to_path_buf(),
            tracked_branch: tracked.map(ToOwned::to_owned),
            is_dirty,
            is_detached,
        }
    }

    #[test]
    fn test_validate_fleet_branch_op_rejects_bad_refs() {
        assert!(
            validate_fleet_branch_op(&FleetBranchOp::CreateAndSwitch {
                branch: ".".into(),
                start_point: None,
                switch_if_exists: true,
            })
            .is_err()
        );
        assert!(
            validate_fleet_branch_op(&FleetBranchOp::CreateAndSwitch {
                branch: "ok".into(),
                start_point: Some("--bad".into()),
                switch_if_exists: true,
            })
            .is_err()
        );
        assert!(
            validate_fleet_branch_op(&FleetBranchOp::SwitchExisting {
                branch: "-f".into(),
            })
            .is_err()
        );
        assert!(
            validate_fleet_branch_op(&FleetBranchOp::DeleteLocal {
                branch: ".".into(),
                force: true,
            })
            .is_err()
        );
        assert!(
            validate_fleet_branch_op(&FleetBranchOp::CreateAndSwitch {
                branch: "feature/fleet".into(),
                start_point: Some("main".into()),
                switch_if_exists: false,
            })
            .is_ok()
        );
    }

    #[test]
    fn test_fleet_quick_op_build_request_filters_targets_and_clamps_workers() {
        let tmp = tempfile::tempdir().unwrap();
        let init_dirty = tmp.path().join("init_dirty");
        let init_detached_ok = tmp.path().join("init_det_ok");
        let init_detached_dot = tmp.path().join("init_det_dot");
        let init_detached_dash = tmp.path().join("init_det_dash");
        let uninit = tmp.path().join("uninit");
        for d in [
            &init_dirty,
            &init_detached_ok,
            &init_detached_dot,
            &init_detached_dash,
        ] {
            std::fs::create_dir_all(d.join(".git")).unwrap();
        }
        std::fs::create_dir_all(&uninit).unwrap();

        let targets = vec![
            target("dirty", &init_dirty, true, false, Some("main")),
            target("det_ok", &init_detached_ok, false, true, Some("develop")),
            target("det_dot", &init_detached_dot, false, true, Some(".")),
            target("det_dash", &init_detached_dash, false, true, Some("-evil")),
            target("uninit", &uninit, true, true, Some("main")),
        ];

        // FetchAll drops uninitialized and clamps max_workers 0 -> 1
        let fetch_req = FleetQuickOp::FetchAll.build_request(1, targets.clone(), 0);
        assert_eq!(fetch_req.targets.len(), 4);
        assert_eq!(fetch_req.mode, ExecutionMode::Parallel { max_workers: 1 });

        // StashPush selects only initialized dirty targets
        let stash_req = FleetQuickOp::StashPush.build_request(2, targets.clone(), 4);
        assert_eq!(stash_req.targets.len(), 1);
        assert_eq!(stash_req.targets[0].id, "dirty");

        // ReattachDetached selects only detached initialized targets with safe tracked_branch
        let reattach_req = FleetQuickOp::ReattachDetached.build_request(3, targets, 4);
        assert_eq!(reattach_req.targets.len(), 1);
        assert_eq!(reattach_req.targets[0].id, "det_ok");
    }

    #[test]
    fn test_execute_fleet_tag_and_pin_validation_and_local_repo() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        let uninit = tmp.path().join("uninit");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&uninit).unwrap();

        run_git_checked(&repo, ["init", "-b", "main"]).unwrap();
        run_git_checked(&repo, ["config", "user.name", "SubFlow Test"]).unwrap();
        run_git_checked(&repo, ["config", "user.email", "test@subflow.local"]).unwrap();
        run_git_checked(&repo, ["config", "commit.gpgsign", "false"]).unwrap();
        std::fs::write(repo.join("a.txt"), "v1\n").unwrap();
        run_git_checked(&repo, ["add", "--", "a.txt"]).unwrap();
        run_git_checked(&repo, ["commit", "-m", "initial"]).unwrap();

        let targets = vec![
            target("repo", &repo, false, false, Some("main")),
            target("uninit", &uninit, false, false, Some("main")),
        ];

        // Validation rejects `.` and leading `-` for tag name, remote name, and pin ref
        for bad in [".", "-evil", "   "] {
            let tag_res = execute_fleet_tag(&targets, bad, None, None);
            assert_eq!(tag_res.len(), 2);
            assert!(tag_res.iter().all(|r| !r.success));

            let pin_res = execute_fleet_pin_ref(&targets, bad);
            assert_eq!(pin_res.len(), 2);
            assert!(pin_res.iter().all(|r| !r.success));
        }

        let bad_remote_res = execute_fleet_tag(&targets, "v1.0.0", None, Some("--evil"));
        assert!(bad_remote_res.iter().all(|r| !r.success));

        // Valid tag succeeds on initialized repo and skips uninitialized target
        let tag_ok = execute_fleet_tag(&targets, "v1.0.0", Some("Release 1.0"), None);
        assert_eq!(tag_ok.len(), 2);
        assert!(
            tag_ok[0].success,
            "expected tag success: {}",
            tag_ok[0].message
        );
        assert!(!tag_ok[1].success);
        assert!(tag_ok[1].message.contains("uninitialized"));

        // Make a second commit, then pin back to v1.0.0
        std::fs::write(repo.join("a.txt"), "v2\n").unwrap();
        run_git_checked(&repo, ["add", "--", "a.txt"]).unwrap();
        run_git_checked(&repo, ["commit", "-m", "second"]).unwrap();

        let pin_ok = execute_fleet_pin_ref(&targets, "v1.0.0");
        assert_eq!(pin_ok.len(), 2);
        assert!(
            pin_ok[0].success,
            "expected pin success: {}",
            pin_ok[0].message
        );
        assert!(!pin_ok[1].success);
        assert!(pin_ok[1].message.contains("uninitialized"));
        assert_eq!(
            std::fs::read_to_string(repo.join("a.txt")).unwrap().trim(),
            "v1"
        );
    }

    #[test]
    fn test_execute_fleet_worktree_add_validates_and_detects_branch_lock() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("sub_a");
        let wt_parent = tmp.path().join("wts");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&wt_parent).unwrap();

        run_git_checked(&repo, ["init", "-b", "main"]).unwrap();
        run_git_checked(&repo, ["config", "user.name", "SubFlow"]).unwrap();
        run_git_checked(&repo, ["config", "user.email", "t@subflow.local"]).unwrap();
        run_git_checked(&repo, ["config", "commit.gpgsign", "false"]).unwrap();
        std::fs::write(repo.join("a.txt"), "hi\n").unwrap();
        run_git_checked(&repo, ["add", "--", "a.txt"]).unwrap();
        run_git_checked(&repo, ["commit", "-m", "init"]).unwrap();

        let t = vec![target("sub_a", &repo, false, false, Some("main"))];

        // Bad branch name rejected
        let bad = execute_fleet_worktree_add(
            &FleetWorktreeRequest {
                targets: t.clone(),
                parent_dir: wt_parent.clone(),
                folder_prefix: "pfx".into(),
                branch: "--evil".into(),
                start_point: None,
                create_new_branch: true,
            },
            2,
        );
        assert!(!bad[0].success);

        // Already checked-out branch `main` reports clear branch-lock conflict
        let locked = execute_fleet_worktree_add(
            &FleetWorktreeRequest {
                targets: t.clone(),
                parent_dir: wt_parent.clone(),
                folder_prefix: "pfx".into(),
                branch: "main".into(),
                start_point: None,
                create_new_branch: false,
            },
            2,
        );
        assert!(!locked[0].success);
        assert!(locked[0].message.contains("already checked out"));

        // Creating a new branch worktree succeeds, then remove succeeds
        let ok = execute_fleet_worktree_add(
            &FleetWorktreeRequest {
                targets: t,
                parent_dir: wt_parent,
                folder_prefix: "pfx".into(),
                branch: "feat/batch".into(),
                start_point: None,
                create_new_branch: true,
            },
            2,
        );
        assert!(ok[0].success, "expected success: {}", ok[0].message);
        let rm = execute_fleet_worktree_remove(
            vec![("sub_a".into(), repo.clone(), ok[0].path.clone())],
            false,
        );
        assert!(rm[0].success, "expected remove success: {}", rm[0].message);
    }

    #[test]
    fn test_execute_fleet_worktree_remove_non_force_protects_dirty_and_locked() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        let wt_parent = tmp.path().join("wts");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&wt_parent).unwrap();

        run_git_checked(&repo, ["init", "-b", "main"]).unwrap();
        run_git_checked(&repo, ["config", "user.name", "SubFlow"]).unwrap();
        run_git_checked(&repo, ["config", "user.email", "t@subflow.local"]).unwrap();
        run_git_checked(&repo, ["config", "commit.gpgsign", "false"]).unwrap();
        std::fs::write(repo.join("a.txt"), "v1\n").unwrap();
        run_git_checked(&repo, ["add", "--", "a.txt"]).unwrap();
        run_git_checked(&repo, ["commit", "-m", "init"]).unwrap();

        let t = vec![target("repo", &repo, false, false, Some("main"))];
        let added = execute_fleet_worktree_add(
            &FleetWorktreeRequest {
                targets: t,
                parent_dir: wt_parent,
                folder_prefix: "wt".into(),
                branch: "feat/keep".into(),
                start_point: None,
                create_new_branch: true,
            },
            1,
        );
        assert!(added[0].success, "add failed: {}", added[0].message);
        let wt_path = added[0].path.clone();

        // Dirty worktree MUST NOT be removed when force == false
        std::fs::write(wt_path.join("a.txt"), "unsaved-work\n").unwrap();
        let rm_dirty = execute_fleet_worktree_remove(
            vec![("repo".into(), repo.clone(), wt_path.clone())],
            false,
        );
        assert!(
            !rm_dirty[0].success,
            "dirty worktree must not be removed without force"
        );
        assert!(wt_path.exists());
        assert_eq!(
            std::fs::read_to_string(wt_path.join("a.txt")).unwrap(),
            "unsaved-work\n"
        );

        // Clean worktree that is LOCKED MUST NOT be removed when force == false
        crate::git::cmd::run_git_checked(&wt_path, ["checkout", "--", "a.txt"]).unwrap();
        crate::git::worktree::lock_worktree(&repo, &wt_path, Some("pinned")).unwrap();
        let rm_locked = execute_fleet_worktree_remove(
            vec![("repo".into(), repo.clone(), wt_path.clone())],
            false,
        );
        assert!(
            !rm_locked[0].success,
            "locked worktree must not be removed without force"
        );
        assert!(wt_path.exists());

        // Unlocking lets non-force removal succeed cleanly
        crate::git::worktree::unlock_worktree(&repo, &wt_path).unwrap();
        let rm_ok = execute_fleet_worktree_remove(
            vec![("repo".into(), repo.clone(), wt_path.clone())],
            false,
        );
        assert!(
            rm_ok[0].success,
            "expected clean unlocked remove to succeed: {}",
            rm_ok[0].message
        );
    }
}
