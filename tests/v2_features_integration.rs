use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use subflow::config::{AppConfig, StepCondition, SubmoduleGroup, WorkflowPipeline, WorkflowStep};
use subflow::git::cmd::{configure_command, find_git_executable};
use subflow::git::fleet::{FleetBranchOp, execute_fleet_branch};
use subflow::git::health::{HealthIssueKind, apply_health_fix, audit_repo};
use subflow::git::history::{checkout_commit, get_commit_details, get_commit_history};
use subflow::git::submodule::discover_repo;
use subflow::git::{BranchState, InitState, ShellMode};
use subflow::runner::ForeachTarget;
use subflow::runner::pipeline::{PipelineRequest, StepStatus, run_pipeline_blocking};
use subflow::watcher::should_ignore_path;
use tempfile::TempDir;

fn git(cwd: &Path, args: &[&str]) -> String {
    let git_bin = find_git_executable().expect("git must be installed");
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

    let out = cmd.output().expect("failed to run git");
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

fn create_bare_origin(base: &Path, name: &str, file: &str, content: &str) -> PathBuf {
    let bare = base.join(format!("{name}.git"));
    let seed = base.join(format!("_seed-{name}"));
    fs::create_dir_all(&bare).unwrap();
    fs::create_dir_all(&seed).unwrap();

    git(&bare, &["init", "--bare", "-b", "main"]);
    git(&seed, &["init", "-b", "main"]);
    git(&seed, &["config", "user.name", "SubFlow Test"]);
    git(&seed, &["config", "user.email", "test@subflow.local"]);
    fs::write(seed.join(file), content).unwrap();
    git(&seed, &["add", "."]);
    git(
        &seed,
        &["commit", "-m", &format!("Initial commit in {name}")],
    );
    git(&seed, &["remote", "add", "origin", &bare.to_string_lossy()]);
    git(&seed, &["push", "-u", "origin", "main"]);
    fs::remove_dir_all(&seed).unwrap();
    bare
}

struct V2Fixture {
    _tmp: TempDir,
    root: PathBuf,
    alpha_origin: PathBuf,
    _beta_origin: PathBuf,
    _gamma_origin: PathBuf,
}

fn build_v2_fixture() -> V2Fixture {
    let tmp = TempDir::new().unwrap();
    let base = tmp.path();

    let alpha_origin = create_bare_origin(base, "alpha", "alpha.txt", "alpha v1\n");
    let beta_origin = create_bare_origin(base, "beta", "beta.txt", "beta v1\n");
    let gamma_origin = create_bare_origin(base, "gamma", "gamma.txt", "gamma v1\n");

    let root = base.join("root");
    fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "user.name", "SubFlow Test"]);
    git(&root, &["config", "user.email", "test@subflow.local"]);
    git(&root, &["config", "protocol.file.allow", "always"]);
    fs::write(root.join("README.md"), "# V2 Root\n").unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-m", "Root init"]);

    git(
        &root,
        &[
            "submodule",
            "add",
            "-b",
            "main",
            &alpha_origin.to_string_lossy(),
            "libs/alpha",
        ],
    );
    git(
        &root,
        &[
            "submodule",
            "add",
            "-b",
            "main",
            &beta_origin.to_string_lossy(),
            "libs/beta",
        ],
    );
    git(
        &root,
        &[
            "submodule",
            "add",
            "-b",
            "main",
            &gamma_origin.to_string_lossy(),
            "libs/gamma",
        ],
    );
    git(&root, &["submodule", "update", "--init", "--recursive"]);
    git(&root, &["commit", "-m", "Add alpha, beta, gamma"]);

    for sm in ["libs/alpha", "libs/beta", "libs/gamma"] {
        let dir = root.join(sm);
        git(&dir, &["config", "user.name", "SubFlow Test"]);
        git(&dir, &["config", "user.email", "test@subflow.local"]);
        git(&dir, &["config", "protocol.file.allow", "always"]);
    }

    V2Fixture {
        _tmp: tmp,
        root,
        alpha_origin,
        _beta_origin: beta_origin,
        _gamma_origin: gamma_origin,
    }
}

#[test]
fn test_multistep_pipeline_conditions_and_halt_on_error() {
    let fx = build_v2_fixture();

    // Make libs/beta dirty while alpha and gamma stay clean
    fs::write(fx.root.join("libs/beta/beta.txt"), "beta modified\n").unwrap();

    let snap = discover_repo(&fx.root).unwrap();
    let targets: Vec<ForeachTarget> = snap
        .flat_submodules
        .iter()
        .map(|n| ForeachTarget::from_submodule(&snap.root_path, n))
        .collect();

    let pipeline = WorkflowPipeline {
        id: "test-wf".into(),
        name: "Conditional Pipeline".into(),
        description: "Test Always / CleanOnly / DirtyOnly / DetachedOnly".into(),
        steps: vec![
            WorkflowStep {
                name: "All targets".into(),
                command: "git rev-parse --short HEAD".into(),
                shell: ShellMode::DirectGit,
                parallel: true,
                stop_on_error: false,
                condition: StepCondition::Always,
                continue_on_step_failure: false,
            },
            WorkflowStep {
                name: "Clean only".into(),
                command: "git status -sb".into(),
                shell: ShellMode::DirectGit,
                parallel: true,
                stop_on_error: false,
                condition: StepCondition::CleanOnly,
                continue_on_step_failure: false,
            },
            WorkflowStep {
                name: "Dirty only".into(),
                command: "git status -sb".into(),
                shell: ShellMode::DirectGit,
                parallel: true,
                stop_on_error: false,
                condition: StepCondition::DirtyOnly,
                continue_on_step_failure: false,
            },
            WorkflowStep {
                name: "Detached only (none)".into(),
                command: "git status -sb".into(),
                shell: ShellMode::DirectGit,
                parallel: true,
                stop_on_error: false,
                condition: StepCondition::DetachedOnly,
                continue_on_step_failure: false,
            },
        ],
        builtin: false,
    };

    let state = run_pipeline_blocking(PipelineRequest {
        run_id: 10,
        pipeline,
        targets: targets.clone(),
        max_workers: 3,
        dry_run: false,
    });

    assert!(!state.is_running());
    assert_eq!(state.steps[0].status, StepStatus::Succeeded);
    assert_eq!(state.steps[0].foreach_state.targets.len(), 3);

    assert_eq!(state.steps[1].status, StepStatus::Succeeded);
    assert_eq!(state.steps[1].foreach_state.targets.len(), 2);

    assert_eq!(state.steps[2].status, StepStatus::Succeeded);
    assert_eq!(state.steps[2].foreach_state.targets.len(), 1);
    assert_eq!(
        state.steps[2].foreach_state.targets[0].target.id,
        "libs/beta"
    );

    assert_eq!(state.steps[3].status, StepStatus::Skipped);

    // Verify failure halts subsequent step when continue_on_step_failure = false
    let failing_pipe = WorkflowPipeline {
        id: "fail-wf".into(),
        name: "Halt Test".into(),
        description: "".into(),
        steps: vec![
            WorkflowStep {
                name: "Fail step".into(),
                command: "git rev-parse --verify nonexistent-ref-xyz".into(),
                shell: ShellMode::DirectGit,
                parallel: false,
                stop_on_error: true,
                condition: StepCondition::Always,
                continue_on_step_failure: false,
            },
            WorkflowStep {
                name: "Should be skipped".into(),
                command: "git status -sb".into(),
                shell: ShellMode::DirectGit,
                parallel: true,
                stop_on_error: false,
                condition: StepCondition::Always,
                continue_on_step_failure: false,
            },
        ],
        builtin: false,
    };
    let fail_state = run_pipeline_blocking(PipelineRequest {
        run_id: 11,
        pipeline: failing_pipe,
        targets,
        max_workers: 2,
        dry_run: false,
    });
    assert_eq!(fail_state.steps[0].status, StepStatus::Failed);
    assert_eq!(fail_state.steps[1].status, StepStatus::Skipped);
}

#[test]
fn test_fleet_branch_create_switch_and_delete() {
    let fx = build_v2_fixture();
    let snap = discover_repo(&fx.root).unwrap();

    let mut targets = vec![ForeachTarget::from_root(
        &snap.root_path,
        &snap.repo_name,
        &snap.head_sha,
    )];
    targets.extend(
        snap.flat_submodules
            .iter()
            .map(|n| ForeachTarget::from_submodule(&snap.root_path, n)),
    );

    // 1. Create & switch across entire fleet (root + 3 submodules)
    let res = execute_fleet_branch(
        &targets,
        &FleetBranchOp::CreateAndSwitch {
            branch: "feature/v2-fleet".into(),
            start_point: None,
            switch_if_exists: true,
        },
    );
    assert!(
        res.iter().all(|r| r.success),
        "expected all fleet create/switch to succeed: {res:?}"
    );

    let snap2 = discover_repo(&fx.root).unwrap();
    assert_eq!(snap2.branch, BranchState::Branch("feature/v2-fleet".into()));
    for sm in &snap2.flat_submodules {
        assert_eq!(sm.branch, BranchState::Branch("feature/v2-fleet".into()));
    }

    // 2. Switch back to main
    let res2 = execute_fleet_branch(
        &targets,
        &FleetBranchOp::SwitchExisting {
            branch: "main".into(),
        },
    );
    assert!(res2.iter().all(|r| r.success));

    // 3. Delete feature/v2-fleet across fleet
    let res3 = execute_fleet_branch(
        &targets,
        &FleetBranchOp::DeleteLocal {
            branch: "feature/v2-fleet".into(),
            force: false,
        },
    );
    assert!(res3.iter().all(|r| r.success));
}

#[test]
fn test_health_audit_and_autofixes() {
    let fx = build_v2_fixture();

    // 1. Create an unpushed commit in libs/alpha
    let alpha_dir = fx.root.join("libs/alpha");
    fs::write(alpha_dir.join("alpha.txt"), "alpha v2 unpushed\n").unwrap();
    git(&alpha_dir, &["add", "."]);
    git(&alpha_dir, &["commit", "-m", "Unpushed local alpha commit"]);

    // 2. Detach HEAD in libs/beta and introduce a .gitmodules URL mismatch
    let beta_dir = fx.root.join("libs/beta");
    git(&beta_dir, &["checkout", "--detach", "HEAD"]);
    git(
        &fx.root,
        &[
            "config",
            "submodule.libs/beta.url",
            &fx.alpha_origin.to_string_lossy(),
        ],
    );

    // 3. Deinit libs/gamma
    git(&fx.root, &["submodule", "deinit", "-f", "--", "libs/gamma"]);

    // Audit and assert all 4 hazards are detected
    let snap = discover_repo(&fx.root).unwrap();
    let issues = audit_repo(&snap);

    let unpushed = issues
        .iter()
        .find(|i| {
            i.submodule_id == "libs/alpha"
                && matches!(i.kind, HealthIssueKind::UnpushedSubmoduleCommit)
        })
        .expect("should detect unpushed submodule commit in libs/alpha")
        .clone();

    let url_mismatch = issues
        .iter()
        .find(|i| {
            i.submodule_id == "libs/beta"
                && matches!(i.kind, HealthIssueKind::UrlConfigMismatch { .. })
        })
        .expect("should detect .gitmodules URL mismatch in libs/beta")
        .clone();

    let detached = issues
        .iter()
        .find(|i| {
            i.submodule_id == "libs/beta" && matches!(i.kind, HealthIssueKind::DetachedHead { .. })
        })
        .expect("should detect detached HEAD in libs/beta")
        .clone();

    let uninit = issues
        .iter()
        .find(|i| {
            i.submodule_id == "libs/gamma"
                && matches!(i.kind, HealthIssueKind::UninitializedSubmodule)
        })
        .expect("should detect uninitialized libs/gamma")
        .clone();

    // Apply automated fixes
    apply_health_fix(&unpushed).expect("push fix should succeed");
    apply_health_fix(&url_mismatch).expect("sync URL fix should succeed");
    apply_health_fix(&detached).expect("checkout tracked branch fix should succeed");
    apply_health_fix(&uninit).expect("init submodule fix should succeed");

    // Re-audit and verify all 4 issues resolved
    let snap_after = discover_repo(&fx.root).unwrap();
    assert_eq!(
        snap_after.find_submodule("libs/gamma").unwrap().state,
        InitState::Clean
    );
    assert_eq!(
        snap_after.find_submodule("libs/beta").unwrap().branch,
        BranchState::Branch("main".into())
    );

    let issues_after = audit_repo(&snap_after);
    assert!(
        !issues_after
            .iter()
            .any(|i| matches!(i.kind, HealthIssueKind::UnpushedSubmoduleCommit))
    );
    assert!(
        !issues_after
            .iter()
            .any(|i| matches!(i.kind, HealthIssueKind::UrlConfigMismatch { .. }))
    );
    assert!(!issues_after.iter().any(|i| {
        i.submodule_id == "libs/beta" && matches!(i.kind, HealthIssueKind::DetachedHead { .. })
    }));
    assert!(
        !issues_after
            .iter()
            .any(|i| matches!(i.kind, HealthIssueKind::UninitializedSubmodule))
    );
}

#[test]
fn test_commit_history_search_and_patch_diff() {
    let fx = build_v2_fixture();
    let alpha_dir = fx.root.join("libs/alpha");

    fs::write(alpha_dir.join("alpha.txt"), "alpha v1\nalpha feature\n").unwrap();
    fs::write(alpha_dir.join("extra.txt"), "extra file\n").unwrap();
    git(&alpha_dir, &["add", "."]);
    git(&alpha_dir, &["commit", "-m", "Implement alpha feature"]);

    let all = get_commit_history(&alpha_dir, 20, "").unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].subject, "Implement alpha feature");

    let filtered = get_commit_history(&alpha_dir, 20, "feature").unwrap();
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].sha, all[0].sha);

    let (files, patch) = get_commit_details(&alpha_dir, &all[0].sha, None).unwrap();
    assert_eq!(files.len(), 2);
    assert!(patch.contains("+alpha feature"));
    assert!(patch.contains("+extra file"));

    let (_, single_patch) = get_commit_details(&alpha_dir, &all[0].sha, Some("alpha.txt")).unwrap();
    assert!(single_patch.contains("+alpha feature"));
    assert!(!single_patch.contains("+extra file"));

    // Checkout earlier commit SHA
    checkout_commit(&alpha_dir, &all[1].sha).unwrap();
    let snap = discover_repo(&fx.root).unwrap();
    assert!(
        snap.find_submodule("libs/alpha")
            .unwrap()
            .branch
            .is_detached()
    );
}

#[test]
fn test_watcher_ignore_rules_and_v2_config_persistence() {
    // Watcher ignore checks
    assert!(should_ignore_path(Path::new("repo/target/debug/app.exe")));
    assert!(should_ignore_path(Path::new(
        "repo/node_modules/pkg/index.js"
    )));
    assert!(should_ignore_path(Path::new("repo/.git/objects/pack/abc")));
    assert!(should_ignore_path(Path::new("repo/.git/index.lock")));
    assert!(!should_ignore_path(Path::new("repo/src/main.rs")));
    assert!(!should_ignore_path(Path::new("repo/.git/HEAD")));
    assert!(!should_ignore_path(Path::new("repo/.git/index")));

    // Config workflows & local per-repo groups persistence
    let tmp = TempDir::new().unwrap();
    let cfg_path = tmp.path().join("config.json");
    let repo_root = PathBuf::from(r"C:\dev\demo-app");

    let mut cfg = AppConfig::default();
    assert!(cfg.workflows.len() >= 3);
    assert!(cfg.live_watch_enabled);

    cfg.upsert_group(
        &repo_root,
        SubmoduleGroup {
            name: "core".into(),
            member_ids: vec!["libs/alpha".into(), "libs/beta".into()],
        },
    );
    cfg.upsert_workflow(WorkflowPipeline {
        id: "wf-custom-test".into(),
        name: "Custom Test Pipe".into(),
        description: "Test".into(),
        steps: vec![WorkflowStep {
            name: "Status".into(),
            command: "git status -sb".into(),
            shell: ShellMode::DirectGit,
            parallel: true,
            stop_on_error: false,
            condition: StepCondition::Always,
            continue_on_step_failure: false,
        }],
        builtin: false,
    });
    cfg.save_to(&cfg_path).unwrap();

    let reloaded = AppConfig::load_from(&cfg_path);
    assert!(reloaded.workflows.iter().any(|w| w.id == "wf-custom-test"));
    let groups = reloaded.groups_for_repo(&repo_root);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].name, "core");
    assert_eq!(groups[0].member_ids.len(), 2);
}
