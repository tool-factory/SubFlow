use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use subflow::config::{AppConfig, CommandPreset};
use subflow::git::cmd::{configure_command, find_git_executable};
use subflow::git::diff::{
    checkout_branch, commit, commit_log_between, get_changes, get_file_diff, list_branches,
    stage_file, unstage_file,
};
use subflow::git::manage::{
    UpdateOptions, generate_pointer_commit_message, remove_submodule, stage_and_commit_pointers,
    stage_submodule_pointer, sync_submodules, update_submodules,
};
use subflow::git::submodule::discover_repo;
use subflow::git::{InitState, ShellMode};
use subflow::runner::{
    ExecutionMode, ForeachRequest, ForeachTarget, TargetStatus, run_foreach_blocking,
};
use tempfile::TempDir;

/// Helper to execute git with `protocol.file.allow=always` and deterministic author info.
fn git(cwd: &Path, args: &[&str]) -> String {
    let git_bin = find_git_executable().expect("git must be installed for integration tests");
    let mut cmd = Command::new(git_bin);
    configure_command(&mut cmd);
    cmd.current_dir(cwd)
        .env("GIT_AUTHOR_NAME", "SubFlow Test")
        .env("GIT_AUTHOR_EMAIL", "test@subflow.local")
        .env("GIT_COMMITTER_NAME", "SubFlow Test")
        .env("GIT_COMMITTER_EMAIL", "test@subflow.local")
        .arg("-c")
        .arg("protocol.file.allow=always")
        .args(args);

    let out = cmd.output().expect("failed to execute git");
    assert!(
        out.status.success(),
        "git {:?} failed in {}:\nstdout: {}\nstderr: {}",
        args,
        cwd.display(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn create_seed_repo(parent: &Path, name: &str, filename: &str, content: &str) -> PathBuf {
    let dir = parent.join(name);
    fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-b", "main"]);
    git(&dir, &["config", "user.name", "SubFlow Test"]);
    git(&dir, &["config", "user.email", "test@subflow.local"]);
    fs::write(dir.join(filename), content).unwrap();
    git(&dir, &["add", "."]);
    git(
        &dir,
        &["commit", "-m", &format!("Initial commit in {name}")],
    );
    dir
}

/// Build a test fixture with:
/// - `root/`
///   - `libs/core/` (submodule)
///     - `nested/leaf/` (nested submodule inside `libs/core`)
///   - `libs/utils/` (submodule)
struct Fixture {
    _tmp: TempDir,
    root: PathBuf,
    _leaf_origin: PathBuf,
    _core_origin: PathBuf,
    _utils_origin: PathBuf,
}

fn build_fixture() -> Fixture {
    let tmp = TempDir::new().unwrap();
    let base = tmp.path();

    let leaf_origin = create_seed_repo(base, "origin-leaf", "leaf.txt", "leaf v1\n");
    let core_origin = create_seed_repo(base, "origin-core", "core.txt", "core v1\n");
    let utils_origin = create_seed_repo(base, "origin-utils", "utils.txt", "utils v1\n");

    // Add leaf as a submodule inside core_origin
    git(
        &core_origin,
        &[
            "submodule",
            "add",
            "-b",
            "main",
            &leaf_origin.to_string_lossy(),
            "nested/leaf",
        ],
    );
    git(&core_origin, &["commit", "-m", "Add nested leaf submodule"]);

    // Create root repo and add core + utils submodules
    let root = create_seed_repo(base, "root", "README.md", "# Root Repo\n");
    git(
        &root,
        &[
            "submodule",
            "add",
            "-b",
            "main",
            &core_origin.to_string_lossy(),
            "libs/core",
        ],
    );
    git(
        &root,
        &[
            "submodule",
            "add",
            "-b",
            "main",
            &utils_origin.to_string_lossy(),
            "libs/utils",
        ],
    );
    git(&root, &["submodule", "update", "--init", "--recursive"]);
    git(&root, &["commit", "-m", "Add core and utils submodules"]);

    // Configure local author identity inside cloned submodules so tests are hermetic
    for sm in ["libs/core", "libs/utils", "libs/core/nested/leaf"] {
        let sm_dir = root.join(sm);
        git(&sm_dir, &["config", "user.name", "SubFlow Test"]);
        git(&sm_dir, &["config", "user.email", "test@subflow.local"]);
    }

    Fixture {
        _tmp: tmp,
        root,
        _leaf_origin: leaf_origin,
        _core_origin: core_origin,
        _utils_origin: utils_origin,
    }
}

#[test]
fn test_nested_submodule_discovery_and_tree() {
    let fx = build_fixture();
    let snap = discover_repo(&fx.root).expect("discover_repo should succeed");

    assert_eq!(snap.repo_name, "root");
    assert_eq!(snap.tree.len(), 2, "root should have 2 direct submodules");
    assert_eq!(
        snap.flat_submodules.len(),
        3,
        "flat list should include core, nested leaf, and utils"
    );

    let core = snap.find_submodule("libs/core").expect("libs/core missing");
    assert_eq!(core.depth, 0);
    assert_eq!(core.parent_id, None);
    assert_eq!(core.tracked_branch.as_deref(), Some("main"));
    assert_eq!(core.state, InitState::Clean);
    assert_eq!(core.children.len(), 1);

    let leaf = snap
        .find_submodule("libs/core/nested/leaf")
        .expect("nested leaf missing");
    assert_eq!(leaf.depth, 1);
    assert_eq!(leaf.parent_id.as_deref(), Some("libs/core"));
    assert_eq!(leaf.state, InitState::Clean);

    let utils = snap
        .find_submodule("libs/utils")
        .expect("libs/utils missing");
    assert_eq!(utils.depth, 0);
    assert_eq!(utils.state, InitState::Clean);
}

#[test]
fn test_dirty_diff_quick_commit_and_pointer_sync() {
    let fx = build_fixture();
    let utils_dir = fx.root.join("libs/utils");

    // Modify a tracked file and create an untracked file inside libs/utils
    fs::write(utils_dir.join("utils.txt"), "utils v1\nutils v2\n").unwrap();
    fs::write(utils_dir.join("new_helper.txt"), "hello helper\n").unwrap();

    // Verify dirty detection in snapshot
    let snap = discover_repo(&fx.root).unwrap();
    let utils = snap.find_submodule("libs/utils").unwrap();
    assert!(utils.is_dirty());
    assert_eq!(utils.unstaged_count, 1);
    assert_eq!(utils.untracked_count, 1);

    // Verify git::diff change listing & unified diff output
    let changes = get_changes(&utils_dir).unwrap();
    assert_eq!(changes.len(), 2);

    let mod_diff = get_file_diff(&utils_dir, "utils.txt", false, false).unwrap();
    assert!(mod_diff.contains("+utils v2"));

    let untracked_diff = get_file_diff(&utils_dir, "new_helper.txt", false, true).unwrap();
    assert!(untracked_diff.contains("+hello helper"));

    // Stage, unstage, re-stage, and commit inside submodule
    stage_file(&utils_dir, "utils.txt").unwrap();
    unstage_file(&utils_dir, "utils.txt").unwrap();
    stage_file(&utils_dir, "utils.txt").unwrap();
    stage_file(&utils_dir, "new_helper.txt").unwrap();
    commit(&utils_dir, "Add helper and bump utils").unwrap();

    // Submodule should now be clean internally, but drifted relative to root
    let snap2 = discover_repo(&fx.root).unwrap();
    let utils2 = snap2.find_submodule("libs/utils").unwrap();
    assert!(!utils2.is_dirty());
    assert!(utils2.is_drifted());
    assert!(!utils2.pointer_staged_in_parent);
    assert_ne!(utils2.short_recorded_sha(), utils2.short_head_sha());

    // Commit log between recorded and HEAD should contain our new commit
    let logs = commit_log_between(
        &utils_dir,
        &utils2.recorded_sha,
        utils2.head_sha.as_deref().unwrap(),
    )
    .unwrap();
    assert!(
        logs.iter().any(|l| l.contains("Add helper and bump utils")),
        "expected commit log to include new commit, got: {logs:?}"
    );

    // Stage pointer in parent and verify pointer_staged_in_parent
    stage_submodule_pointer(&fx.root, "libs/utils").unwrap();
    let snap3 = discover_repo(&fx.root).unwrap();
    assert!(
        snap3
            .find_submodule("libs/utils")
            .unwrap()
            .pointer_staged_in_parent
    );

    // Commit pointer via Pointer Sync helper
    let drifted = snap3.drifted_direct_submodules();
    assert_eq!(drifted.len(), 1);
    let msg = generate_pointer_commit_message(&drifted);
    assert!(msg.contains("libs/utils"));

    stage_and_commit_pointers(&fx.root, &["libs/utils".into()], &msg).unwrap();

    // After committing pointer, repo should have zero drifted submodules
    let snap4 = discover_repo(&fx.root).unwrap();
    assert_eq!(snap4.drifted_count(), 0);
    assert_eq!(
        snap4.find_submodule("libs/utils").unwrap().state,
        InitState::Clean
    );
}

#[test]
fn test_foreach_parallel_sequential_stop_on_error_and_dry_run() {
    let fx = build_fixture();
    let snap = discover_repo(&fx.root).unwrap();

    let targets: Vec<ForeachTarget> = snap
        .flat_submodules
        .iter()
        .map(|n| ForeachTarget::from_submodule(&snap.root_path, n))
        .collect();
    assert_eq!(targets.len(), 3);

    // 1. Parallel DirectGit foreach
    let parallel_state = run_foreach_blocking(ForeachRequest {
        run_id: 1,
        command: "git rev-parse --short HEAD".into(),
        shell: ShellMode::DirectGit,
        targets: targets.clone(),
        mode: ExecutionMode::Parallel { max_workers: 3 },
        dry_run: false,
    });
    assert!(!parallel_state.is_running());
    let counts = parallel_state.counts();
    assert_eq!(counts.passed, 3);
    assert_eq!(counts.failed, 0);
    for tr in &parallel_state.targets {
        assert_eq!(tr.status, TargetStatus::Succeeded);
        assert!(
            !tr.lines.is_empty(),
            "expected git rev-parse output for {}",
            tr.target.id
        );
    }

    // 2. Dry Run with template expansion
    let dry_state = run_foreach_blocking(ForeachRequest {
        run_id: 2,
        command: "git checkout {tracked_branch} && echo {sm_path}".into(),
        shell: ShellMode::PowerShell,
        targets: targets.clone(),
        mode: ExecutionMode::Sequential {
            stop_on_error: false,
        },
        dry_run: true,
    });
    assert_eq!(dry_state.counts().passed, 3);
    assert!(
        dry_state.targets[0]
            .lines
            .iter()
            .any(|l| l.text.contains("libs/core") && l.text.contains("main")),
        "expected dry run to expand {{tracked_branch}} and {{sm_path}}"
    );

    // 3. Sequential with stop_on_error when first target fails
    let fail_state = run_foreach_blocking(ForeachRequest {
        run_id: 3,
        command: "git rev-parse --verify definitely-does-not-exist-ref".into(),
        shell: ShellMode::DirectGit,
        targets,
        mode: ExecutionMode::Sequential {
            stop_on_error: true,
        },
        dry_run: false,
    });
    assert!(fail_state.targets[0].status.is_failed());
    assert_eq!(fail_state.targets[1].status, TargetStatus::Skipped);
    assert_eq!(fail_state.targets[2].status, TargetStatus::Skipped);
    assert_eq!(fail_state.failed_targets().len(), 1);
}

#[test]
fn test_branches_sync_update_and_remove_submodule() {
    let fx = build_fixture();
    let utils_dir = fx.root.join("libs/utils");

    // Branch listing and checkout
    let branches = list_branches(&utils_dir).unwrap();
    assert!(branches.iter().any(|b| b == "main"));
    checkout_branch(&utils_dir, "main").unwrap();

    // Sync & update
    sync_submodules(&fx.root, true, &[]).unwrap();
    update_submodules(
        &fx.root,
        &UpdateOptions {
            init: true,
            recursive: true,
            ..Default::default()
        },
    )
    .unwrap();

    // Remove libs/utils completely including .git/modules cache
    remove_submodule(&fx.root, "libs/utils", "libs/utils", true).unwrap();
    let snap = discover_repo(&fx.root).unwrap();
    assert!(snap.find_submodule("libs/utils").is_none());
    assert!(!fx.root.join(".git/modules/libs/utils").exists());
}

#[test]
fn test_config_persistence_presets_and_history() {
    let tmp = TempDir::new().unwrap();
    let cfg_path = tmp.path().join("config.json");

    let mut cfg = AppConfig::default();
    assert!(!cfg.presets.is_empty(), "should ship with default presets");

    cfg.upsert_preset(CommandPreset {
        id: "my-custom".into(),
        name: "My Custom".into(),
        description: "Test preset".into(),
        command: "git status".into(),
        shell: ShellMode::DirectGit,
        parallel: true,
        stop_on_error: false,
        requires_confirmation: false,
        builtin: false,
    });
    cfg.save_to(&cfg_path).unwrap();

    let reloaded = AppConfig::load_from(&cfg_path);
    assert!(reloaded.presets.iter().any(|p| p.id == "my-custom"));
}
