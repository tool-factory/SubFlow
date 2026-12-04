use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use subflow::config::normalize_repo_key;
use subflow::git::InitState;
use subflow::git::branch::{
    BranchKind, checkout_remote_branch, delete_remote_branch, detect_repo_op_state,
    list_branches_detailed, rebase_branch, set_branch_upstream,
};
use subflow::git::health::{HealthIssueKind, apply_health_fix, audit_repo};
use subflow::git::submodule::discover_repo;
use subflow::git::worktree::{
    AddWorktreeOptions, WorktreeAddMode, add_worktree, list_worktrees, lock_worktree,
    move_worktree, remove_worktree, unlock_worktree,
};
use subflow::watcher::{RepoWatcher, resolve_linked_git_dirs};

/// Resolve symlinks / Windows 8.3 short names before normalizing, so equivalent paths compare equal.
fn canonical_repo_key(path: &Path) -> std::path::PathBuf {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    normalize_repo_key(&resolved)
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .expect("git command should spawn");
    assert!(
        out.status.success(),
        "git {:?} in {:?} failed:\nstdout: {}\nstderr: {}",
        args,
        dir,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn init_repo_with_commit(dir: &Path, file: &str, content: &str, msg: &str) {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-b", "main"]);
    git(dir, &["config", "user.name", "SubFlow Test"]);
    git(dir, &["config", "user.email", "test@subflow.local"]);
    std::fs::write(dir.join(file), content).unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-m", msg]);
}

#[test]
fn test_detailed_branches_remote_track_rebase_and_remote_delete() {
    let tmp = tempfile::tempdir().unwrap();
    let origin = tmp.path().join("origin.git");
    std::fs::create_dir_all(&origin).unwrap();
    git(&origin, &["init", "--bare", "-b", "main"]);

    let seed = tmp.path().join("seed");
    init_repo_with_commit(&seed, "README.md", "# app\n", "Initial commit");
    git(
        &seed,
        &["remote", "add", "origin", &origin.to_string_lossy()],
    );
    git(&seed, &["push", "-u", "origin", "main"]);

    // Push a feature branch from seed
    git(&seed, &["checkout", "-b", "feature/upstream"]);
    std::fs::write(seed.join("feat.txt"), "from remote\n").unwrap();
    git(&seed, &["add", "."]);
    git(&seed, &["commit", "-m", "Feature commit"]);
    git(&seed, &["push", "-u", "origin", "feature/upstream"]);

    // Advance main on origin
    git(&seed, &["checkout", "main"]);
    std::fs::write(seed.join("main.txt"), "main update\n").unwrap();
    git(&seed, &["add", "."]);
    git(&seed, &["commit", "-m", "Main update"]);
    git(&seed, &["push", "origin", "main"]);

    // Clone into working repo
    let work = tmp.path().join("work");
    git(
        tmp.path(),
        &["clone", &origin.to_string_lossy(), &work.to_string_lossy()],
    );
    git(&work, &["config", "user.name", "SubFlow Test"]);
    git(&work, &["config", "user.email", "test@subflow.local"]);

    // Add a local commit on main so it's ahead 1
    std::fs::write(work.join("local.txt"), "ahead\n").unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-m", "Local main commit"]);

    let branches = list_branches_detailed(&work).unwrap();
    // origin/HEAD symref must be skipped
    assert!(
        !branches.iter().any(|b| b.name.ends_with("/HEAD")),
        "symref origin/HEAD must be skipped: {branches:?}"
    );
    let main_br = branches
        .iter()
        .find(|b| b.kind == BranchKind::Local && b.name == "main")
        .expect("local main branch present");
    assert!(main_br.is_current);
    assert_eq!(main_br.upstream.as_deref(), Some("origin/main"));
    assert_eq!(main_br.track.ahead, 1);

    assert!(
        branches
            .iter()
            .any(|b| b.kind == BranchKind::Remote && b.name == "origin/feature/upstream"),
        "remote feature branch should be listed"
    );

    // Checkout remote branch with automatic tracking
    checkout_remote_branch(&work, "origin/feature/upstream", None).unwrap();
    let branches2 = list_branches_detailed(&work).unwrap();
    let feat_local = branches2
        .iter()
        .find(|b| b.kind == BranchKind::Local && b.name == "feature/upstream")
        .expect("local tracking branch created");
    assert!(feat_local.is_current);
    assert_eq!(
        feat_local.upstream.as_deref(),
        Some("origin/feature/upstream")
    );

    // Rebase feature/upstream cleanly onto main
    rebase_branch(&work, "main").unwrap();
    let op_state = detect_repo_op_state(&work);
    assert!(!op_state.rebase_in_progress);
    assert!(work.join("local.txt").is_file());
    assert!(work.join("feat.txt").is_file());

    // Unset and re-set upstream, then delete remote branch
    set_branch_upstream(&work, "feature/upstream", None).unwrap();
    let after_unset = list_branches_detailed(&work).unwrap();
    assert!(
        after_unset
            .iter()
            .find(|b| b.kind == BranchKind::Local && b.name == "feature/upstream")
            .unwrap()
            .upstream
            .is_none()
    );
    set_branch_upstream(&work, "feature/upstream", Some("origin/feature/upstream")).unwrap();
    delete_remote_branch(&work, "origin", "feature/upstream").unwrap();

    git(&work, &["fetch", "--prune"]);
    let after_del = list_branches_detailed(&work).unwrap();
    assert!(
        !after_del
            .iter()
            .any(|b| b.kind == BranchKind::Remote && b.name == "origin/feature/upstream"),
        "deleted remote branch must disappear after fetch --prune"
    );
}

#[test]
fn test_worktree_lifecycle_with_recursive_submodule_init() {
    let tmp = tempfile::tempdir().unwrap();

    // Create local submodule source repo
    let sub_origin = tmp.path().join("sub_origin");
    init_repo_with_commit(
        &sub_origin,
        "lib.rs",
        "pub fn ok() -> bool { true }\n",
        "Sub init",
    );

    // Create superproject with submodule
    let super_repo = tmp.path().join("super");
    init_repo_with_commit(&super_repo, "README.md", "# super\n", "Super init");
    git(
        &super_repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            &sub_origin.to_string_lossy(),
            "libs/core",
        ],
    );
    git(&super_repo, &["commit", "-m", "Add libs/core submodule"]);

    // Add linked worktree with recursive submodule initialization
    let wt_parent = tmp.path().join("worktrees");
    let add_res = add_worktree(
        &super_repo,
        &AddWorktreeOptions {
            parent_dir: wt_parent.clone(),
            folder_name: "super-feat".into(),
            mode: WorktreeAddMode::NewBranch {
                branch: "feature/wt-test".into(),
                start_point: Some("main".into()),
                track: false,
            },
            init_submodules: true,
            allow_file_protocol: true,
        },
    )
    .unwrap();
    assert!(add_res.submodules_initialized);
    assert!(add_res.warning.is_none());
    assert!(add_res.path.join("libs/core/lib.rs").is_file());

    // Discover repo inside the linked worktree and verify submodule is Clean (initialized)
    let wt_snap = discover_repo(&add_res.path).unwrap();
    assert_eq!(wt_snap.flat_submodules.len(), 1);
    assert_eq!(wt_snap.flat_submodules[0].state, InitState::Clean);

    // list_worktrees reports main + linked accurately
    let wts = list_worktrees(&super_repo).unwrap();
    assert_eq!(wts.len(), 2);
    assert!(wts[0].is_main && wts[0].is_current);
    assert!(!wts[1].is_main && !wts[1].is_current);
    assert_eq!(wts[1].branch.as_deref(), Some("feature/wt-test"));

    // list_branches_detailed reports worktree_path ownership for feature/wt-test
    let detailed = list_branches_detailed(&super_repo).unwrap();
    let wt_branch = detailed
        .iter()
        .find(|b| b.kind == BranchKind::Local && b.name == "feature/wt-test")
        .expect("worktree branch present");
    // Canonicalize both sides: Windows CI `%TEMP%` uses 8.3 short names (`RUNNER~1`) while git
    // reports long names (`runneradmin`); macOS resolves `/var` -> `/private/var`.
    assert_eq!(
        wt_branch.worktree_path.as_deref().map(canonical_repo_key),
        Some(canonical_repo_key(&add_res.path))
    );

    // Lock, verify single-force refuses locked worktree, unlock, move, then remove
    lock_worktree(&super_repo, &add_res.path, Some("keep safe")).unwrap();
    let wts_locked = list_worktrees(&super_repo).unwrap();
    assert!(wts_locked[1].locked);
    assert_eq!(wts_locked[1].lock_reason.as_deref(), Some("keep safe"));
    assert!(
        remove_worktree(&super_repo, &add_res.path, true, false).is_err(),
        "single --force must fail on locked worktree"
    );

    unlock_worktree(&super_repo, &add_res.path).unwrap();
    let moved_path =
        move_worktree(&super_repo, &add_res.path, &wt_parent, "super-feat-moved").unwrap();
    assert!(moved_path.join("libs/core/lib.rs").is_file());

    // Main/self removal refused
    assert!(remove_worktree(&super_repo, &super_repo, true, true).is_err());

    // Lock again and verify double-force (`force_locked = true`) removes cleanly
    lock_worktree(&super_repo, &moved_path, Some("locked again")).unwrap();
    remove_worktree(&super_repo, &moved_path, true, true).unwrap();
    let final_wts = list_worktrees(&super_repo).unwrap();
    assert_eq!(final_wts.len(), 1);
}

#[test]
fn test_linked_worktree_watcher_resolves_gitdir_and_detects_ref_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let main_repo = tmp.path().join("main");
    init_repo_with_commit(&main_repo, "a.txt", "hello\n", "init");

    let wt_res = add_worktree(
        &main_repo,
        &AddWorktreeOptions {
            parent_dir: tmp.path().to_path_buf(),
            folder_name: "linked".into(),
            mode: WorktreeAddMode::NewBranch {
                branch: "watch-branch".into(),
                start_point: None,
                track: false,
            },
            init_submodules: false,
            allow_file_protocol: false,
        },
    )
    .unwrap();

    let extra_dirs = resolve_linked_git_dirs(&wt_res.path);
    assert_eq!(
        extra_dirs.len(),
        2,
        "linked worktree must resolve worktree gitdir and commondir/refs"
    );

    let fired = Arc::new(AtomicBool::new(false));
    let fired_cb = Arc::clone(&fired);
    let watcher = RepoWatcher::start(wt_res.path.clone(), move || {
        fired_cb.store(true, Ordering::Release);
    })
    .expect("RepoWatcher should start on linked worktree");

    // Perform an external Git operation inside the linked worktree (writes linked gitdir HEAD/refs)
    git(&wt_res.path, &["config", "user.name", "SubFlow Test"]);
    git(
        &wt_res.path,
        &["config", "user.email", "test@subflow.local"],
    );
    git(
        &wt_res.path,
        &["commit", "--allow-empty", "-m", "Empty ref update"],
    );

    let deadline = Instant::now() + Duration::from_secs(5);
    while !fired.load(Ordering::Acquire) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(80));
    }
    assert!(
        fired.load(Ordering::Acquire),
        "RepoWatcher should observe external ref/HEAD updates in a linked worktree"
    );

    // Drop watcher cleanly and verify worktree can still be removed (no leaked Windows dir handle)
    drop(watcher);
    remove_worktree(&main_repo, &wt_res.path, true, false).unwrap();
}

#[test]
fn test_health_audit_detects_and_prunes_missing_worktree() {
    let tmp = tempfile::tempdir().unwrap();
    let main_repo = tmp.path().join("main");
    init_repo_with_commit(&main_repo, "README.md", "# health\n", "init");

    let wt_res = add_worktree(
        &main_repo,
        &AddWorktreeOptions {
            parent_dir: tmp.path().to_path_buf(),
            folder_name: "vanished".into(),
            mode: WorktreeAddMode::NewBranch {
                branch: "stale-wt".into(),
                start_point: None,
                track: false,
            },
            init_submodules: false,
            allow_file_protocol: false,
        },
    )
    .unwrap();

    // Manually delete the linked worktree folder on disk without running `git worktree remove`
    std::fs::remove_dir_all(&wt_res.path).unwrap();

    let snap = discover_repo(&main_repo).unwrap();
    let issues = audit_repo(&snap);
    let prunable_issue = issues
        .iter()
        .find(|i| matches!(i.kind, HealthIssueKind::PrunableWorktree { .. }))
        .expect("audit_repo should detect prunable missing worktree");
    assert!(prunable_issue.safe_for_batch_fix);
    assert_eq!(prunable_issue.submodule_id, "(root)");

    apply_health_fix(prunable_issue).unwrap();

    let remaining_wts = list_worktrees(&main_repo).unwrap();
    assert_eq!(
        remaining_wts.len(),
        1,
        "stale worktree should be pruned after apply_health_fix"
    );
}
