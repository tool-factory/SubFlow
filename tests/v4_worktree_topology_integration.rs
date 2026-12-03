use std::fs;
use std::path::Path;
use std::process::Command;
use subflow::git::health::{align_diamond_skew, detect_diamond_skew};
use subflow::git::snapshot::{
    RestoreSnapshotOptions, SnapshotEntryDiffStatus, capture_fleet_snapshot, diff_fleet_snapshot,
    restore_fleet_snapshot,
};
use subflow::git::submodule::discover_repo;
use subflow::git::worktree::{
    AddWorktreeOptions, SubmoduleBranchPolicy, WorktreeAddMode, add_worktree,
    apply_worktree_submodule_branch_policy, audit_worktree_submodule_safety, list_worktrees,
    lock_worktree, recycle_worktree,
};
use tempfile::TempDir;

fn git(repo: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(repo)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {:?} failed in {}:\nstdout: {}\nstderr: {}",
        args,
        repo.display(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn init_bare(path: &Path) {
    fs::create_dir_all(path).unwrap();
    git(path, &["init", "--bare", "-b", "main"]);
}

fn init_work_repo(path: &Path, remote_bare: &Path) {
    fs::create_dir_all(path).unwrap();
    git(path, &["init", "-b", "main"]);
    git(path, &["config", "user.name", "SubFlow V4 E2E"]);
    git(path, &["config", "user.email", "v4-e2e@subflow.local"]);
    git(path, &["config", "core.autocrlf", "false"]);
    git(path, &["config", "commit.gpgsign", "false"]);
    git(path, &["config", "protocol.file.allow", "always"]);
    let url = remote_bare.to_string_lossy().replace('\\', "/");
    git(path, &["remote", "add", "origin", &url]);
}

#[test]
fn test_v4_worktree_auto_branch_unpushed_safety_and_recycle() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();

    let sub_a_bare = root.join("sub_a.git");
    let sub_b_bare = root.join("sub_b.git");
    let main_bare = root.join("main.git");
    init_bare(&sub_a_bare);
    init_bare(&sub_b_bare);
    init_bare(&main_bare);

    // Seed sub_a and sub_b
    let sub_a_seed = root.join("sub_a_seed");
    init_work_repo(&sub_a_seed, &sub_a_bare);
    fs::write(sub_a_seed.join("a.txt"), "a v1\n").unwrap();
    git(&sub_a_seed, &["add", "."]);
    git(&sub_a_seed, &["commit", "-m", "init sub_a"]);
    git(&sub_a_seed, &["push", "-u", "origin", "main"]);

    let sub_b_seed = root.join("sub_b_seed");
    init_work_repo(&sub_b_seed, &sub_b_bare);
    fs::write(sub_b_seed.join("b.txt"), "b v1\n").unwrap();
    git(&sub_b_seed, &["add", "."]);
    git(&sub_b_seed, &["commit", "-m", "init sub_b"]);
    git(&sub_b_seed, &["push", "-u", "origin", "main"]);

    // Main repo with sub_a (initialized) and sub_b (will be left uninitialized in worktree)
    let repo = root.join("repo");
    init_work_repo(&repo, &main_bare);
    fs::write(repo.join(".gitignore"), "target/\n").unwrap();
    fs::write(repo.join("README.md"), "root\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "init root"]);
    git(
        &repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-b",
            "main",
            &sub_a_bare.to_string_lossy().replace('\\', "/"),
            "libs/sub_a",
        ],
    );
    git(
        &repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-b",
            "main",
            &sub_b_bare.to_string_lossy().replace('\\', "/"),
            "libs/sub_b",
        ],
    );
    git(&repo, &["commit", "-m", "add submodules"]);
    git(&repo, &["push", "-u", "origin", "main"]);

    // Create linked worktree without initializing sub_b, then initialize ONLY libs/sub_a
    let wt1 = root.join("wt-agent-1");
    add_worktree(
        &repo,
        &AddWorktreeOptions {
            parent_dir: root.to_path_buf(),
            folder_name: "wt-agent-1".into(),
            mode: WorktreeAddMode::NewBranch {
                branch: "feat/agent-1".into(),
                start_point: Some("HEAD".into()),
                track: false,
            },
            init_submodules: false,
            allow_file_protocol: true,
        },
    )
    .expect("add_worktree wt1");
    git(
        &wt1,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "update",
            "--init",
            "libs/sub_a",
        ],
    );

    // 1a. CreateMatchingBranch on initialized libs/sub_a, skipping uninitialized libs/sub_b
    let logs = apply_worktree_submodule_branch_policy(
        &wt1,
        &SubmoduleBranchPolicy::CreateMatchingBranch {
            branch: "feat/agent-1".into(),
            switch_if_exists: true,
            only_ids: None,
        },
    )
    .expect("apply CreateMatchingBranch");
    assert!(
        logs.iter()
            .any(|l| l.id == "libs/sub_a" && l.ok && l.message.contains("feat/agent-1")),
        "expected libs/sub_a branched, got: {logs:?}"
    );
    assert_eq!(
        git(
            &wt1.join("libs/sub_a"),
            &["symbolic-ref", "--short", "HEAD"]
        ),
        "feat/agent-1"
    );

    // 1b. AttachTrackedBranch reattaches initialized libs/sub_a to tracked branch `main`
    let attach_logs =
        apply_worktree_submodule_branch_policy(&wt1, &SubmoduleBranchPolicy::AttachTrackedBranch)
            .expect("apply AttachTrackedBranch");
    assert!(
        attach_logs.iter().any(|l| l.id == "libs/sub_a" && l.ok),
        "expected libs/sub_a attached, got: {attach_logs:?}"
    );
    assert_eq!(
        git(
            &wt1.join("libs/sub_a"),
            &["symbolic-ref", "--short", "HEAD"]
        ),
        "main"
    );

    // 2a. Unpushed submodule safety guard — named branch unpushed commit
    git(&wt1.join("libs/sub_a"), &["checkout", "feat/agent-1"]);
    git(
        &wt1.join("libs/sub_a"),
        &["config", "user.name", "SubFlow V4 E2E"],
    );
    git(
        &wt1.join("libs/sub_a"),
        &["config", "user.email", "v4-e2e@subflow.local"],
    );
    git(
        &wt1.join("libs/sub_a"),
        &["config", "commit.gpgsign", "false"],
    );
    fs::write(wt1.join("libs/sub_a/a.txt"), "unpushed on branch\n").unwrap();
    git(&wt1.join("libs/sub_a"), &["add", "."]);
    git(
        &wt1.join("libs/sub_a"),
        &["commit", "-m", "unpushed branch commit"],
    );

    let report_named = audit_worktree_submodule_safety(&wt1);
    assert!(
        report_named.has_risk(),
        "expected unpushed branch risk in {report_named:?}"
    );
    assert!(
        report_named
            .unpushed_submodules
            .iter()
            .any(|(id, count)| id == "libs/sub_a" && *count >= 1),
        "expected libs/sub_a unpushed count >= 1, got: {report_named:?}"
    );

    // 2b. Unpushed submodule safety guard — detached HEAD unpushed commit
    let wt2 = root.join("wt-detached-guard");
    add_worktree(
        &repo,
        &AddWorktreeOptions {
            parent_dir: root.to_path_buf(),
            folder_name: "wt-detached-guard".into(),
            mode: WorktreeAddMode::NewBranch {
                branch: "feat/detached-check".into(),
                start_point: Some("HEAD".into()),
                track: false,
            },
            init_submodules: false,
            allow_file_protocol: true,
        },
    )
    .expect("add_worktree wt2");
    git(
        &wt2,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "update",
            "--init",
            "libs/sub_a",
        ],
    );
    // libs/sub_a is detached HEAD after `submodule update --init`
    let wt2_sub = wt2.join("libs/sub_a");
    git(&wt2_sub, &["config", "user.name", "SubFlow V4 E2E"]);
    git(&wt2_sub, &["config", "user.email", "v4-e2e@subflow.local"]);
    git(&wt2_sub, &["config", "commit.gpgsign", "false"]);
    fs::write(wt2_sub.join("a.txt"), "unpushed on detached HEAD\n").unwrap();
    git(&wt2_sub, &["add", "."]);
    git(&wt2_sub, &["commit", "-m", "detached unpushed commit"]);

    let report_detached = audit_worktree_submodule_safety(&wt2);
    assert!(
        report_detached.has_risk(),
        "expected detached HEAD unpushed risk in {report_detached:?}"
    );
    assert!(
        report_detached
            .unpushed_submodules
            .iter()
            .any(|(id, count)| id == "libs/sub_a" && *count >= 1),
        "expected detached HEAD commit detected in libs/sub_a, got: {report_detached:?}"
    );

    // 3. recycle_worktree preserves ignored `target/` marker and guards locked/main/active worktrees
    let wt_recycle = root.join("wt-recycle");
    add_worktree(
        &repo,
        &AddWorktreeOptions {
            parent_dir: root.to_path_buf(),
            folder_name: "wt-recycle".into(),
            mode: WorktreeAddMode::NewBranch {
                branch: "feat/old-task".into(),
                start_point: Some("HEAD".into()),
                track: false,
            },
            init_submodules: false,
            allow_file_protocol: true,
        },
    )
    .expect("add wt_recycle");

    let cache_marker = wt_recycle.join("target").join("build-cache.marker");
    fs::create_dir_all(cache_marker.parent().unwrap()).unwrap();
    fs::write(&cache_marker, "warm-cache-ok\n").unwrap();

    // Guard: refusing to recycle main worktree
    assert!(recycle_worktree(&repo, &repo, "feat/nope", Some("HEAD"), None).is_err());

    // Guard: refusing to recycle active worktree
    assert!(
        recycle_worktree(
            &repo,
            &wt_recycle,
            "feat/nope",
            Some("HEAD"),
            Some(&wt_recycle)
        )
        .is_err()
    );

    // Guard: refusing to recycle locked worktree
    lock_worktree(&repo, &wt_recycle, Some("in use")).unwrap();
    assert!(recycle_worktree(&repo, &wt_recycle, "feat/new-task", Some("HEAD"), None).is_err());
    subflow::git::worktree::unlock_worktree(&repo, &wt_recycle).unwrap();

    // Recycle succeeds and preserves ignored target/ cache
    recycle_worktree(&repo, &wt_recycle, "feat/new-task", Some("HEAD"), None)
        .expect("recycle_worktree");
    assert_eq!(
        git(&wt_recycle, &["symbolic-ref", "--short", "HEAD"]),
        "feat/new-task"
    );
    assert_eq!(
        fs::read_to_string(&cache_marker).unwrap(),
        "warm-cache-ok\n",
        "recycle_worktree must preserve ignored build caches"
    );
    assert!(
        list_worktrees(&repo)
            .unwrap()
            .iter()
            .any(|w| w.branch.as_deref() == Some("feat/new-task"))
    );
}

#[test]
fn test_v4_nested_diamond_skew_align_and_fleet_snapshot_roundtrip() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();

    let shared_bare = root.join("shared.git");
    let pkg_a_bare = root.join("pkg_a.git");
    let pkg_b_bare = root.join("pkg_b.git");
    let super_bare = root.join("super.git");
    init_bare(&shared_bare);
    init_bare(&pkg_a_bare);
    init_bare(&pkg_b_bare);
    init_bare(&super_bare);

    // shared_lib has two commits: v1 and v2
    let shared_seed = root.join("shared_seed");
    init_work_repo(&shared_seed, &shared_bare);
    fs::write(shared_seed.join("lib.rs"), "pub const V: u32 = 1;\n").unwrap();
    git(&shared_seed, &["add", "."]);
    git(&shared_seed, &["commit", "-m", "shared v1"]);
    let sha_v1 = git(&shared_seed, &["rev-parse", "HEAD"]);
    git(&shared_seed, &["push", "-u", "origin", "main"]);

    fs::write(shared_seed.join("lib.rs"), "pub const V: u32 = 2;\n").unwrap();
    git(&shared_seed, &["add", "."]);
    git(&shared_seed, &["commit", "-m", "shared v2"]);
    let sha_v2 = git(&shared_seed, &["rev-parse", "HEAD"]);
    git(&shared_seed, &["push", "origin", "main"]);

    let shared_url = shared_bare.to_string_lossy().replace('\\', "/");

    // pkg_a pins shared_lib at v1
    let pkg_a_seed = root.join("pkg_a_seed");
    init_work_repo(&pkg_a_seed, &pkg_a_bare);
    git(
        &pkg_a_seed,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            &shared_url,
            "vendor/shared",
        ],
    );
    git(&pkg_a_seed.join("vendor/shared"), &["checkout", &sha_v1]);
    git(&pkg_a_seed, &["add", "vendor/shared"]);
    git(&pkg_a_seed, &["commit", "-m", "pkg_a pin shared v1"]);
    git(&pkg_a_seed, &["push", "-u", "origin", "main"]);

    // pkg_b pins shared_lib at v2
    let pkg_b_seed = root.join("pkg_b_seed");
    init_work_repo(&pkg_b_seed, &pkg_b_bare);
    git(
        &pkg_b_seed,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            &shared_url,
            "vendor/shared",
        ],
    );
    git(&pkg_b_seed.join("vendor/shared"), &["checkout", &sha_v2]);
    git(&pkg_b_seed, &["add", "vendor/shared"]);
    git(&pkg_b_seed, &["commit", "-m", "pkg_b pin shared v2"]);
    git(&pkg_b_seed, &["push", "-u", "origin", "main"]);

    // Superproject adds pkg_a and pkg_b recursively
    let repo = root.join("super");
    init_work_repo(&repo, &super_bare);
    fs::write(repo.join("README.md"), "diamond super\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "init super"]);
    git(
        &repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            &pkg_a_bare.to_string_lossy().replace('\\', "/"),
            "pkgs/pkg_a",
        ],
    );
    git(
        &repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            &pkg_b_bare.to_string_lossy().replace('\\', "/"),
            "pkgs/pkg_b",
        ],
    );
    git(
        &repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "update",
            "--init",
            "--recursive",
        ],
    );
    git(&repo, &["commit", "-m", "add pkg_a and pkg_b"]);

    // 4. Detect nested diamond version skew and align all nested pins to sha_v2
    let snap_before = discover_repo(&repo).expect("discover_repo");
    let skew_groups = detect_diamond_skew(&snap_before);
    assert_eq!(
        skew_groups.len(),
        1,
        "expected 1 diamond skew group for shared.git, got: {skew_groups:?}"
    );
    assert_eq!(skew_groups[0].pins.len(), 2);

    let align_logs =
        align_diamond_skew(&repo, &skew_groups[0], &sha_v2).expect("align_diamond_skew");
    assert!(
        align_logs.iter().any(|l| l.contains("pkg_a")),
        "expected pkg_a nested pin aligned, got: {align_logs:?}"
    );
    // Verify pkg_a's nested vendor/shared is now at sha_v2 AND staged inside immediate parent pkgs/pkg_a!
    assert_eq!(
        git(
            &repo.join("pkgs/pkg_a/vendor/shared"),
            &["rev-parse", "HEAD"]
        ),
        sha_v2
    );
    let pkg_a_staged = git(
        &repo.join("pkgs/pkg_a"),
        &["diff", "--cached", "--name-only"],
    );
    assert!(
        pkg_a_staged.contains("vendor/shared"),
        "expected vendor/shared staged in immediate parent pkgs/pkg_a, got: {pkg_a_staged}"
    );

    // Commit alignment so working tree is clean for snapshot roundtrip
    git(
        &repo.join("pkgs/pkg_a"),
        &["config", "user.name", "SubFlow V4 E2E"],
    );
    git(
        &repo.join("pkgs/pkg_a"),
        &["config", "user.email", "v4-e2e@subflow.local"],
    );
    git(
        &repo.join("pkgs/pkg_a"),
        &["config", "commit.gpgsign", "false"],
    );
    git(
        &repo.join("pkgs/pkg_a"),
        &["commit", "-m", "align shared to v2"],
    );
    git(&repo, &["add", "pkgs/pkg_a"]);
    git(&repo, &["commit", "-m", "bump pkg_a pointer"]);

    // 5. Fleet Snapshot capture -> mutate submodule -> diff -> restore roundtrip
    let snap_clean = discover_repo(&repo).unwrap();
    let frozen = capture_fleet_snapshot(&snap_clean, "release-baseline".into());
    assert!(frozen.submodules.len() >= 4);

    // Mutate nested pkg_b/vendor/shared back to sha_v1
    git(
        &repo.join("pkgs/pkg_b/vendor/shared"),
        &["checkout", &sha_v1],
    );
    let snap_mutated = discover_repo(&repo).unwrap();
    let diff = diff_fleet_snapshot(&frozen, &snap_mutated);
    assert!(
        diff.entries.iter().any(|c| {
            c.id.contains("pkg_b")
                && c.id.contains("shared")
                && matches!(c.status, SnapshotEntryDiffStatus::Drifted { .. })
        }),
        "expected mutated nested shared submodule in snapshot diff, got: {diff:?}"
    );

    let restore_report = restore_fleet_snapshot(
        &repo,
        &frozen,
        RestoreSnapshotOptions {
            use_recorded_sha: false,
            auto_stash: false,
            fetch_missing: false,
        },
    )
    .expect("restore_fleet_snapshot");
    assert!(!restore_report.restored.is_empty());
    assert_eq!(
        git(
            &repo.join("pkgs/pkg_b/vendor/shared"),
            &["rev-parse", "HEAD"]
        ),
        sha_v2,
        "restore_fleet_snapshot must restore nested submodule back to frozen SHA"
    );
}
