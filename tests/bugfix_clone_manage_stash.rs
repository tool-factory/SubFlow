use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use subflow::git::GitError;
use subflow::git::clone::{
    CloneOptions, clone_repository_streaming, derive_repo_folder_name, extract_cloning_into_target,
    is_local_path_url,
};
use subflow::git::manage::{move_submodule, remove_submodule, stage_submodule_pointer};
use subflow::git::stash::{apply_stash, drop_stash, pop_stash, show_stash_diff};
use tempfile::TempDir;

fn git(cwd: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(cwd)
        .args(args)
        .output()
        .expect("failed to execute git");
    assert!(
        out.status.success(),
        "git {args:?} failed in {}:\nstdout: {}\nstderr: {}",
        cwd.display(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn init_repo(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-b", "main"]);
    git(dir, &["config", "user.name", "SubFlow Test"]);
    git(dir, &["config", "user.email", "test@subflow.local"]);
}

#[test]
fn test_clone_url_parsing_and_folder_traversal_guards() {
    assert!(!is_local_path_url("g:org/repo.git"));
    assert!(!is_local_path_url("https://github.com/org/repo.git"));
    assert!(is_local_path_url(r"\\server\share\repo.git"));
    assert!(is_local_path_url("FILE:///C:/repos/app"));
    assert!(is_local_path_url("file:///tmp/repo"));
    assert!(is_local_path_url(r"C:\dev\repo"));
    assert!(is_local_path_url("C:/dev/repo"));
    assert!(is_local_path_url("./local-repo"));
    assert!(is_local_path_url("../local-repo"));

    assert_eq!(
        derive_repo_folder_name("https://example.com/org/app.Git?token=123#main"),
        "app"
    );
    assert_eq!(
        extract_cloning_into_target("Cloning into 'O'Brien/sub'..."),
        Some("O'Brien/sub".to_string())
    );

    let tmp = TempDir::new().unwrap();
    for bad in ["../escape", ".", "..", r"C:\abs", "a/b"] {
        let opts = CloneOptions {
            url: "https://example.com/a/b.git".into(),
            parent_dir: tmp.path().to_path_buf(),
            folder_name: bad.into(),
            recurse_submodules: false,
            shallow_clone: false,
            shallow_submodules: false,
            branch: None,
            jobs: 1,
            allow_file_protocol: false,
        };
        let err = clone_repository_streaming(&opts, Arc::new(AtomicBool::new(false)), |_| {})
            .expect_err(&format!("folder_name '{bad}' must be rejected"));
        assert!(matches!(err, GitError::InvalidCommand(_)));
    }
}

#[test]
fn test_remove_submodule_guards_readonly_purge_move_escape_and_stash_flags() {
    let tmp = TempDir::new().unwrap();
    let origin = tmp.path().join("origin.git");
    git(
        tmp.path(),
        &["init", "--bare", "-b", "main", origin.to_str().unwrap()],
    );

    let seed = tmp.path().join("seed");
    init_repo(&seed);
    fs::write(seed.join("core.txt"), "v1\n").unwrap();
    git(&seed, &["add", "."]);
    git(&seed, &["commit", "-m", "v1"]);
    git(
        &seed,
        &["remote", "add", "origin", origin.to_str().unwrap()],
    );
    git(&seed, &["push", "-u", "origin", "main"]);

    let root = tmp.path().join("app");
    init_repo(&root);
    git(
        &root,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            origin.to_str().unwrap(),
            "libs/core",
        ],
    );
    git(&root, &["commit", "-m", "add core"]);

    // 1. Refuse empty or path-traversal sm_name before touching .git/modules
    assert!(matches!(
        remove_submodule(&root, "libs/core", "", true),
        Err(GitError::InvalidCommand(_))
    ));
    assert!(matches!(
        remove_submodule(&root, "libs/core", "../..", true),
        Err(GitError::InvalidCommand(_))
    ));
    assert!(root.join(".git/modules/libs/core").exists());

    // 2. Refuse escaped move_submodule without creating escaped parent dirs
    assert!(matches!(
        move_submodule(&root, "libs/core", "../escaped_dir/core"),
        Err(GitError::InvalidCommand(_))
    ));
    assert!(!tmp.path().join("escaped_dir").exists());

    // 3. Normalized path works for stage_submodule_pointer with backslashes & trailing slash
    let core_dir = root.join("libs/core");
    git(&core_dir, &["config", "user.name", "SubFlow Test"]);
    git(&core_dir, &["config", "user.email", "test@subflow.local"]);
    fs::write(core_dir.join("core.txt"), "v2\n").unwrap();
    git(&core_dir, &["add", "."]);
    git(&core_dir, &["commit", "-m", "v2"]);
    stage_submodule_pointer(&root, r"libs\core\").unwrap();
    git(&root, &["commit", "-m", "bump core"]);

    // 4. `git gc` produces read-only packfiles inside .git/modules/libs/core; purge must delete them all
    git(&core_dir, &["gc", "--aggressive"]);
    let log = remove_submodule(&root, "libs/core", "libs/core", true).unwrap();
    assert!(log.contains("Purged"), "expected Purged log, got: {log}");
    assert!(
        !root.join(".git/modules/libs/core").exists(),
        ".git/modules/libs/core must be completely deleted even with read-only packfiles"
    );

    // 5. Stash flag injection rejected
    for bad in ["", "--index", "-q"] {
        assert!(matches!(
            show_stash_diff(&root, bad),
            Err(GitError::InvalidCommand(_))
        ));
        assert!(matches!(
            apply_stash(&root, bad),
            Err(GitError::InvalidCommand(_))
        ));
        assert!(matches!(
            pop_stash(&root, bad),
            Err(GitError::InvalidCommand(_))
        ));
        assert!(matches!(
            drop_stash(&root, bad),
            Err(GitError::InvalidCommand(_))
        ));
    }
}
