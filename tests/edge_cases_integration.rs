use std::path::Path;
use std::process::Command;
use subflow::config::normalize_repo_key;
use subflow::git::branch::{
    abort_rebase, checkout_remote_branch, continue_rebase, detect_repo_op_state, rebase_branch,
};
use subflow::git::diff::{get_file_diff, stage_all};
use subflow::git::health::{HealthIssueKind, apply_health_fix, audit_repo};
use subflow::git::repo_ops::{PullStrategy, pull_repo, push_repo};
use subflow::git::submodule::discover_repo;
use subflow::git::worktree::{
    AddWorktreeOptions, WorktreeAddMode, add_worktree, list_worktrees, repair_worktrees,
};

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

fn init_repo(dir: &Path, file: &str, content: &str, msg: &str) {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-b", "main"]);
    git(dir, &["config", "user.name", "SubFlow Test"]);
    git(dir, &["config", "user.email", "test@subflow.local"]);
    std::fs::write(dir.join(file), content).unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-m", msg]);
}

#[test]
fn test_rebase_conflict_detect_abort_and_resolve_continue() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    init_repo(&repo, "shared.txt", "base line\n", "Initial");

    // Diverging branch editing the same line
    git(&repo, &["checkout", "-b", "feat"]);
    std::fs::write(repo.join("shared.txt"), "feat version\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "Feat edit"]);

    git(&repo, &["checkout", "main"]);
    std::fs::write(repo.join("shared.txt"), "main version\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "Main edit"]);

    git(&repo, &["checkout", "feat"]);

    // 1. Rebase hits conflict -> detect_repo_op_state sees rebase_in_progress -> abort recovers
    assert!(rebase_branch(&repo, "main").is_err());
    assert!(detect_repo_op_state(&repo).rebase_in_progress);
    abort_rebase(&repo).unwrap();
    assert!(!detect_repo_op_state(&repo).rebase_in_progress);

    // 2. Rebase hits conflict -> resolve & stage -> continue_rebase finishes cleanly
    assert!(rebase_branch(&repo, "main").is_err());
    assert!(detect_repo_op_state(&repo).rebase_in_progress);
    std::fs::write(repo.join("shared.txt"), "resolved combined version\n").unwrap();
    stage_all(&repo).unwrap();
    continue_rebase(&repo).unwrap();
    assert!(!detect_repo_op_state(&repo).rebase_in_progress);
    assert_eq!(
        std::fs::read_to_string(repo.join("shared.txt")).unwrap(),
        "resolved combined version\n"
    );
}

#[test]
fn test_worktree_existing_detached_manual_move_repair_and_submodule_prunable() {
    let tmp = tempfile::tempdir().unwrap();
    let main_repo = tmp.path().join("main");
    init_repo(&main_repo, "README.md", "# main\n", "Initial");
    git(&main_repo, &["branch", "existing-br"]);

    // 1. ExistingBranch mode
    let wt_existing = add_worktree(
        &main_repo,
        &AddWorktreeOptions {
            parent_dir: tmp.path().to_path_buf(),
            folder_name: "wt-existing".into(),
            mode: WorktreeAddMode::ExistingBranch {
                branch: "existing-br".into(),
            },
            init_submodules: false,
            allow_file_protocol: false,
        },
    )
    .unwrap();
    assert!(wt_existing.path.join("README.md").is_file());

    // 2. DetachedHead mode
    let wt_detached = add_worktree(
        &main_repo,
        &AddWorktreeOptions {
            parent_dir: tmp.path().to_path_buf(),
            folder_name: "wt-detached".into(),
            mode: WorktreeAddMode::DetachedHead {
                commit_ish: Some("HEAD".into()),
            },
            init_submodules: false,
            allow_file_protocol: false,
        },
    )
    .unwrap();
    let wts = list_worktrees(&main_repo).unwrap();
    let det_entry = wts
        .iter()
        .find(|w| normalize_repo_key(&w.path) == normalize_repo_key(&wt_detached.path))
        .expect("detached worktree listed");
    assert!(det_entry.is_detached && det_entry.branch.is_none());

    // 3. Manual directory rename + repair_worktrees inside the moved worktree
    let wt_renamed = tmp.path().join("wt-detached-moved");
    std::fs::rename(&wt_detached.path, &wt_renamed).unwrap();
    repair_worktrees(&wt_renamed).unwrap();
    let after_repair = list_worktrees(&main_repo).unwrap();
    let repaired = after_repair
        .iter()
        .find(|w| normalize_repo_key(&w.path) == normalize_repo_key(&wt_renamed))
        .expect("repaired worktree should point to moved path");
    assert!(!repaired.prunable);

    // 4. Prunable worktree inside a submodule detected & fixed by health audit
    let sub_origin = tmp.path().join("sub_origin");
    init_repo(&sub_origin, "sub.txt", "sub\n", "Sub init");
    git(
        &main_repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            &sub_origin.to_string_lossy(),
            "libs/core",
        ],
    );
    git(&main_repo, &["commit", "-m", "Add submodule"]);

    let sub_path = main_repo.join("libs").join("core");
    let sub_wt = add_worktree(
        &sub_path,
        &AddWorktreeOptions {
            parent_dir: tmp.path().to_path_buf(),
            folder_name: "sub-wt-vanish".into(),
            mode: WorktreeAddMode::NewBranch {
                branch: "sub-wt-br".into(),
                start_point: None,
                track: false,
            },
            init_submodules: false,
            allow_file_protocol: false,
        },
    )
    .unwrap();
    std::fs::remove_dir_all(&sub_wt.path).unwrap();

    let snap = discover_repo(&main_repo).unwrap();
    let issues = audit_repo(&snap);
    let sub_prunable = issues
        .iter()
        .find(|i| {
            i.submodule_id == "libs/core"
                && matches!(i.kind, HealthIssueKind::PrunableWorktree { .. })
        })
        .expect("health audit must detect prunable submodule worktree");
    assert!(sub_prunable.safe_for_batch_fix);
    apply_health_fix(sub_prunable).unwrap();
    assert_eq!(list_worktrees(&sub_path).unwrap().len(), 1);
}

#[test]
fn test_pull_strategies_diverged_ff_failure_rebase_merge_and_force_with_lease() {
    let tmp = tempfile::tempdir().unwrap();
    let origin = tmp.path().join("origin.git");
    std::fs::create_dir_all(&origin).unwrap();
    git(&origin, &["init", "--bare", "-b", "main"]);

    let clone_a = tmp.path().join("a");
    init_repo(&clone_a, "base.txt", "base\n", "Base");
    git(
        &clone_a,
        &["remote", "add", "origin", &origin.to_string_lossy()],
    );
    git(&clone_a, &["push", "-u", "origin", "main"]);

    let clone_b = tmp.path().join("b");
    git(
        tmp.path(),
        &[
            "clone",
            &origin.to_string_lossy(),
            &clone_b.to_string_lossy(),
        ],
    );
    git(&clone_b, &["config", "user.name", "SubFlow Test"]);
    git(&clone_b, &["config", "user.email", "test@subflow.local"]);

    // Diverge non-conflicting files
    std::fs::write(clone_a.join("a.txt"), "from a\n").unwrap();
    git(&clone_a, &["add", "."]);
    git(&clone_a, &["commit", "-m", "Commit A"]);
    git(&clone_a, &["push", "origin", "main"]);

    std::fs::write(clone_b.join("b.txt"), "from b\n").unwrap();
    git(&clone_b, &["add", "."]);
    git(&clone_b, &["commit", "-m", "Commit B"]);

    // FastForwardOnly must fail on diverged history
    assert!(pull_repo(&clone_b, PullStrategy::FastForwardOnly).is_err());

    // Rebase succeeds cleanly
    pull_repo(&clone_b, PullStrategy::Rebase).unwrap();
    assert!(clone_b.join("a.txt").is_file() && clone_b.join("b.txt").is_file());
    push_repo(&clone_b, false, false).unwrap();

    // Diverge again and test Merge strategy
    std::fs::write(clone_a.join("a2.txt"), "from a2\n").unwrap();
    git(&clone_a, &["add", "."]);
    git(&clone_a, &["commit", "-m", "Commit A2"]);
    pull_repo(&clone_a, PullStrategy::Merge).unwrap();
    assert!(clone_a.join("b.txt").is_file());
    push_repo(&clone_a, false, false).unwrap();

    // Amend latest commit and force-with-lease push
    std::fs::write(clone_a.join("a2.txt"), "from a2 amended\n").unwrap();
    git(&clone_a, &["add", "."]);
    git(&clone_a, &["commit", "--amend", "-m", "Amended merge/edit"]);
    push_repo(&clone_a, false, true).unwrap();
}

#[test]
fn test_untracked_binary_large_preview_and_remote_checkout_duplicate_guard() {
    let tmp = tempfile::tempdir().unwrap();
    let origin = tmp.path().join("origin.git");
    std::fs::create_dir_all(&origin).unwrap();
    git(&origin, &["init", "--bare", "-b", "main"]);

    let repo = tmp.path().join("repo");
    init_repo(&repo, "README.md", "# hi\n", "Init");
    git(
        &repo,
        &["remote", "add", "origin", &origin.to_string_lossy()],
    );
    git(&repo, &["push", "-u", "origin", "main"]);

    // 1. Binary untracked file preview
    std::fs::write(repo.join("blob.bin"), [0u8, 1, 2, 0, 255, 128]).unwrap();
    let bin_preview = get_file_diff(&repo, "blob.bin", false, true).unwrap();
    assert!(
        bin_preview.contains("Binary untracked file"),
        "unexpected binary preview: {bin_preview}"
    );

    // 2. Large (>256KB) untracked text file preview is truncated safely
    let large_text = "hello world line\n".repeat(20_000); // ~340KB
    std::fs::write(repo.join("huge.txt"), &large_text).unwrap();
    let large_preview = get_file_diff(&repo, "huge.txt", false, true).unwrap();
    assert!(
        large_preview.len() < large_text.len(),
        "large untracked preview must be truncated"
    );

    // 3. checkout_remote_branch rejects duplicate existing local branch with clear error
    let err = checkout_remote_branch(&repo, "origin/main", Some("main")).unwrap_err();
    assert!(
        err.to_string().contains("already exists"),
        "unexpected error: {err}"
    );
}
