use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use subflow::git::clone::{
    CloneEvent, CloneOptions, InitRepoOptions, clone_repository_streaming, derive_repo_folder_name,
    init_repository,
};
use subflow::git::cmd::{configure_command, find_git_executable};
use subflow::git::submodule::discover_repo;
use subflow::git::{BranchState, InitState};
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

fn create_bare(base: &Path, name: &str, file: &str, content: &str) -> PathBuf {
    let bare = base.join(format!("{name}.git"));
    let seed = base.join(format!("_seed-{name}"));
    fs::create_dir_all(&bare).unwrap();
    fs::create_dir_all(&seed).unwrap();
    git(&bare, &["init", "--bare", "-b", "main"]);
    git(&seed, &["init", "-b", "main"]);
    fs::write(seed.join(file), content).unwrap();
    git(&seed, &["add", "."]);
    git(&seed, &["commit", "-m", &format!("Init {name}")]);
    git(&seed, &["remote", "add", "origin", &bare.to_string_lossy()]);
    git(&seed, &["push", "-u", "origin", "main"]);
    fs::remove_dir_all(&seed).unwrap();
    bare
}

#[test]
fn test_derive_repo_folder_name_variants() {
    assert_eq!(
        derive_repo_folder_name("https://github.com/org/my-app.git"),
        "my-app"
    );
    assert_eq!(
        derive_repo_folder_name("https://github.com/org/my-app/"),
        "my-app"
    );
    assert_eq!(
        derive_repo_folder_name("git@github.com:org/subflow.git"),
        "subflow"
    );
    assert_eq!(
        derive_repo_folder_name(r"C:\repos\demo-app.git\"),
        "demo-app"
    );
    assert_eq!(derive_repo_folder_name("   "), "");
}

#[test]
fn test_recursive_and_non_recursive_clone_with_nested_submodules() {
    let tmp = TempDir::new().unwrap();
    let base = tmp.path();

    let leaf_bare = create_bare(base, "leaf", "leaf.txt", "leaf\n");
    let core_bare = create_bare(base, "core", "core.txt", "core\n");
    let app_bare = create_bare(base, "app", "README.md", "# App\n");

    // Add leaf submodule into core_bare
    let core_work = base.join("_work-core");
    git(
        base,
        &[
            "clone",
            &core_bare.to_string_lossy(),
            &core_work.to_string_lossy(),
        ],
    );
    git(
        &core_work,
        &[
            "submodule",
            "add",
            "-b",
            "main",
            &leaf_bare.to_string_lossy(),
            "vendor/leaf",
        ],
    );
    git(&core_work, &["commit", "-m", "Add nested leaf"]);
    git(&core_work, &["push", "origin", "main"]);
    fs::remove_dir_all(&core_work).unwrap();

    // Add core submodule into app_bare
    let app_work = base.join("_work-app");
    git(
        base,
        &[
            "clone",
            &app_bare.to_string_lossy(),
            &app_work.to_string_lossy(),
        ],
    );
    git(
        &app_work,
        &[
            "submodule",
            "add",
            "-b",
            "main",
            &core_bare.to_string_lossy(),
            "libs/core",
        ],
    );
    git(&app_work, &["commit", "-m", "Add core submodule"]);
    git(&app_work, &["push", "origin", "main"]);
    fs::remove_dir_all(&app_work).unwrap();

    // 1. Recursive clone with live streaming events
    let clones_dir = base.join("clones");
    let events: Arc<Mutex<Vec<CloneEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let ev_cb = Arc::clone(&events);

    let cloned_path = clone_repository_streaming(
        &CloneOptions {
            url: app_bare.to_string_lossy().into_owned(),
            parent_dir: clones_dir.clone(),
            folder_name: "app-recursive".into(),
            recurse_submodules: true,
            shallow_clone: false,
            shallow_submodules: false,
            branch: Some("main".into()),
            jobs: 2,
            allow_file_protocol: true,
        },
        Arc::new(AtomicBool::new(false)),
        move |ev| {
            ev_cb.lock().unwrap().push(ev);
        },
    )
    .expect("recursive clone should succeed");

    let snap = discover_repo(&cloned_path).expect("discover cloned repo");
    assert_eq!(snap.flat_submodules.len(), 2);
    assert_eq!(
        snap.find_submodule("libs/core").unwrap().state,
        InitState::Clean
    );
    assert_eq!(
        snap.find_submodule("libs/core/vendor/leaf").unwrap().state,
        InitState::Clean
    );

    let recorded = events.lock().unwrap();
    assert!(
        recorded.iter().any(|e| matches!(e, CloneEvent::Log(_))),
        "expected streaming Log events"
    );
    assert!(
        recorded
            .iter()
            .any(|e| matches!(e, CloneEvent::Progress { .. })),
        "expected streaming Progress events"
    );

    // 2. Non-recursive clone leaves submodules uninitialized
    let plain_path = clone_repository_streaming(
        &CloneOptions {
            url: app_bare.to_string_lossy().into_owned(),
            parent_dir: clones_dir,
            folder_name: "app-plain".into(),
            recurse_submodules: false,
            shallow_clone: false,
            shallow_submodules: false,
            branch: None,
            jobs: 1,
            allow_file_protocol: true,
        },
        Arc::new(AtomicBool::new(false)),
        |_| {},
    )
    .expect("non-recursive clone should succeed");

    let plain_snap = discover_repo(&plain_path).expect("discover plain repo");
    assert_eq!(
        plain_snap.find_submodule("libs/core").unwrap().state,
        InitState::Uninitialized
    );
}

#[test]
fn test_init_repository_with_initial_commit() {
    let tmp = TempDir::new().unwrap();
    let target = tmp.path().join("fresh-project");

    let initialized = init_repository(&InitRepoOptions {
        target_dir: target.clone(),
        default_branch: "main".into(),
        create_initial_commit: true,
        readme_title: Some("Fresh Project".into()),
        author_override: Some(("SubFlow Test".into(), "test@subflow.local".into())),
    })
    .expect("init_repository should succeed");

    assert_eq!(initialized, target);
    assert!(target.join("README.md").is_file());

    let snap = discover_repo(&target).expect("discover newly initialized repo");
    assert_eq!(snap.branch, BranchState::Branch("main".into()));
    assert_eq!(snap.head_subject, "Initial commit");
    assert_eq!(
        snap.staged_count + snap.unstaged_count + snap.untracked_count,
        0
    );
}
