use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use subflow::git::InitState;
use subflow::git::cmd::{configure_command, find_git_executable};
use subflow::git::health::{HealthIssueKind, audit_repo};
use subflow::git::manage::{
    UpdateOptions, absorb_git_dirs, deinit_submodule, move_submodule, set_submodule_branch,
    set_submodule_url, update_submodules,
};
use subflow::git::submodule::discover_repo;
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

fn create_bare(base: &Path, name: &str, file: &str) -> PathBuf {
    let bare = base.join(format!("{name}.git"));
    let seed = base.join(format!("_seed-{name}"));
    fs::create_dir_all(&bare).unwrap();
    fs::create_dir_all(&seed).unwrap();
    git(&bare, &["init", "--bare", "-b", "main"]);
    git(&seed, &["init", "-b", "main"]);
    fs::write(seed.join(file), format!("{name} v1\n")).unwrap();
    git(&seed, &["add", "."]);
    git(&seed, &["commit", "-m", &format!("Init {name}")]);
    git(&seed, &["remote", "add", "origin", &bare.to_string_lossy()]);
    git(&seed, &["push", "-u", "origin", "main"]);
    fs::remove_dir_all(&seed).unwrap();
    bare
}

#[test]
fn test_deinit_shallow_update_set_branch_set_url_move_and_absorb() {
    let tmp = TempDir::new().unwrap();
    let base = tmp.path();

    let alpha_v1 = create_bare(base, "alpha-v1", "a.txt");
    let alpha_v2 = create_bare(base, "alpha-v2", "a.txt");

    let root = base.join("root");
    fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "user.name", "SubFlow Test"]);
    git(&root, &["config", "user.email", "test@subflow.local"]);
    // Required so `update_submodules(init: true)` after `deinit` works offline with local bare origins
    git(&root, &["config", "protocol.file.allow", "always"]);
    fs::write(root.join("README.md"), "# Root\n").unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-m", "Root init"]);

    git(
        &root,
        &[
            "submodule",
            "add",
            "-b",
            "main",
            &alpha_v1.to_string_lossy(),
            "libs/alpha",
        ],
    );
    git(&root, &["commit", "-m", "Add alpha"]);

    // 1. Deinit without removing + re-init with shallow `depth: Some(1)`
    deinit_submodule(&root, "libs/alpha", false).unwrap();
    let snap_deinit = discover_repo(&root).unwrap();
    assert_eq!(
        snap_deinit.find_submodule("libs/alpha").unwrap().state,
        InitState::Uninitialized
    );

    update_submodules(
        &root,
        &UpdateOptions {
            init: true,
            recursive: true,
            depth: Some(1),
            paths: vec!["libs/alpha".into()],
            ..Default::default()
        },
    )
    .unwrap();
    let snap_reinit = discover_repo(&root).unwrap();
    assert_eq!(
        snap_reinit.find_submodule("libs/alpha").unwrap().state,
        InitState::Clean
    );

    // 2. set_submodule_branch (change to develop, then clear via empty string)
    set_submodule_branch(&root, "libs/alpha", Some("develop")).unwrap();
    let snap_b1 = discover_repo(&root).unwrap();
    assert_eq!(
        snap_b1
            .find_submodule("libs/alpha")
            .unwrap()
            .tracked_branch
            .as_deref(),
        Some("develop")
    );

    set_submodule_branch(&root, "libs/alpha", Some("   ")).unwrap();
    let snap_b2 = discover_repo(&root).unwrap();
    assert_eq!(
        snap_b2.find_submodule("libs/alpha").unwrap().tracked_branch,
        None
    );

    // 3. set_submodule_url updates `.gitmodules` and `.git/config` in sync
    set_submodule_url(&root, "libs/alpha", &alpha_v2.to_string_lossy()).unwrap();
    let snap_url = discover_repo(&root).unwrap();
    assert_eq!(
        snap_url.find_submodule("libs/alpha").unwrap().url,
        alpha_v2.to_string_lossy()
    );
    let issues = audit_repo(&snap_url);
    assert!(
        !issues
            .iter()
            .any(|i| matches!(i.kind, HealthIssueKind::UrlConfigMismatch { .. })),
        "set_submodule_url should keep .gitmodules and .git/config in sync"
    );

    // Commit .gitmodules changes before moving submodule
    git(&root, &["add", ".gitmodules"]);
    git(&root, &["commit", "-m", "Update submodule config"]);

    // 4. move_submodule (`git mv libs/alpha packages/alpha`)
    move_submodule(&root, "libs/alpha", "packages/alpha").unwrap();
    let snap_moved = discover_repo(&root).unwrap();
    assert!(snap_moved.find_submodule("libs/alpha").is_none());
    assert!(snap_moved.find_submodule("packages/alpha").is_some());

    // 5. absorb_git_dirs succeeds cleanly
    absorb_git_dirs(&root).unwrap();
}
