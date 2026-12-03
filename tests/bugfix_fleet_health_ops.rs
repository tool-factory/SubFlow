use std::fs;
use std::path::Path;
use std::process::Command;
use subflow::git::GitError;
use subflow::git::fleet::{FleetBranchOp, FleetQuickOp, execute_fleet_branch};
use subflow::git::health::{HealthIssueKind, HealthSeverity, apply_health_fix, audit_repo};
use subflow::git::repo_ops::{
    add_remote, create_branch, create_tag, delete_branch, delete_tag, push_tag,
};
use subflow::git::submodule::discover_repo;
use subflow::runner::ForeachTarget;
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
fn test_flag_injection_rejected_and_ambiguous_tag_push_works() {
    let tmp = TempDir::new().unwrap();
    let origin = tmp.path().join("origin.git");
    git(
        tmp.path(),
        &["init", "--bare", "-b", "main", origin.to_str().unwrap()],
    );

    let repo = tmp.path().join("repo");
    init_repo(&repo);
    fs::write(repo.join("a.txt"), "hello\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "init"]);
    git(
        &repo,
        &["remote", "add", "origin", origin.to_str().unwrap()],
    );
    git(&repo, &["push", "-u", "origin", "main"]);

    // Flag injection must be rejected with InvalidCommand
    assert!(matches!(
        create_branch(&repo, "-D", Some("main"), false),
        Err(GitError::InvalidCommand(_))
    ));
    assert!(matches!(
        create_branch(&repo, "feat", Some("-f"), true),
        Err(GitError::InvalidCommand(_))
    ));
    assert!(matches!(
        delete_branch(&repo, "--all", false),
        Err(GitError::InvalidCommand(_))
    ));
    assert!(matches!(
        create_tag(&repo, "-d", None, Some("v1.0")),
        Err(GitError::InvalidCommand(_))
    ));
    assert!(matches!(
        delete_tag(&repo, "--list"),
        Err(GitError::InvalidCommand(_))
    ));
    assert!(matches!(
        add_remote(&repo, "--fetch", "https://example.com/a.git"),
        Err(GitError::InvalidCommand(_))
    ));

    // Verify `main` was NOT deleted
    let branches = git(&repo, &["branch", "--format=%(refname:short)"]);
    assert!(branches.lines().any(|b| b.trim() == "main"));

    // Ambiguous ref: branch `v1.0` and tag `v1.0` share the same name -> push_tag uses refs/tags/v1.0
    git(&repo, &["branch", "v1.0"]);
    create_tag(&repo, "v1.0", Some("Release 1.0"), None).unwrap();
    push_tag(&repo, "origin", "v1.0").unwrap();
    let remote_tags = git(&origin, &["tag"]);
    assert!(remote_tags.lines().any(|t| t.trim() == "v1.0"));
}

#[test]
fn test_fleet_uninitialized_guard_and_health_audit_edge_cases() {
    let tmp = TempDir::new().unwrap();
    let parent_origin = tmp.path().join("parent_origin.git");
    let sub_origin = tmp.path().join("sub_origin.git");
    let shallow_origin = tmp.path().join("shallow_origin.git");
    for bare in [&parent_origin, &sub_origin, &shallow_origin] {
        git(
            tmp.path(),
            &["init", "--bare", "-b", "main", bare.to_str().unwrap()],
        );
    }

    // Seed sub_origin
    let seed = tmp.path().join("seed_sub");
    init_repo(&seed);
    fs::write(seed.join("f.txt"), "v1\n").unwrap();
    git(&seed, &["add", "."]);
    git(&seed, &["commit", "-m", "v1"]);
    git(
        &seed,
        &["remote", "add", "origin", sub_origin.to_str().unwrap()],
    );
    git(&seed, &["push", "-u", "origin", "main"]);

    // Seed shallow_origin with 2 commits
    let seed_sh = tmp.path().join("seed_shallow");
    init_repo(&seed_sh);
    fs::write(seed_sh.join("s.txt"), "c1\n").unwrap();
    git(&seed_sh, &["add", "."]);
    git(&seed_sh, &["commit", "-m", "c1"]);
    fs::write(seed_sh.join("s.txt"), "c2\n").unwrap();
    git(&seed_sh, &["add", "."]);
    git(&seed_sh, &["commit", "-m", "c2"]);
    git(
        &seed_sh,
        &["remote", "add", "origin", shallow_origin.to_str().unwrap()],
    );
    git(&seed_sh, &["push", "-u", "origin", "main"]);

    // Build parent repo with relative URL submodule `../sub_origin.git` + uninit submodule + shallow submodule
    let root = tmp.path().join("parent");
    init_repo(&root);
    git(
        &root,
        &["remote", "add", "origin", parent_origin.to_str().unwrap()],
    );
    fs::write(root.join("README.md"), "# parent\n").unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-m", "init parent"]);

    // Add submodule using relative URL `../sub_origin.git` and configure `branch = .`
    git(
        &root,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "../sub_origin.git",
            "libs/relsub",
        ],
    );
    git(
        &root,
        &[
            "submodule",
            "set-branch",
            "--branch",
            ".",
            "--",
            "libs/relsub",
        ],
    );
    git(
        &root,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            sub_origin.to_str().unwrap(),
            "libs/uninit",
        ],
    );
    git(
        &root,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "--depth",
            "1",
            shallow_origin.to_str().unwrap(),
            "libs/shallow",
        ],
    );
    git(&root, &["commit", "-m", "add submodules"]);
    git(&root, &["submodule", "sync", "--recursive"]);

    // Deinit `libs/uninit` -> empty dir exists on disk without `.git`
    git(&root, &["submodule", "deinit", "-f", "--", "libs/uninit"]);
    assert!(root.join("libs/uninit").exists());
    assert!(!root.join("libs/uninit/.git").exists());

    let snap = discover_repo(&root).unwrap();
    let uninit_node = snap.find_submodule("libs/uninit").unwrap();
    let uninit_target = ForeachTarget::from_submodule(&snap.root_path, uninit_node);

    // 1. Fleet branch op on uninitialized submodule must fail cleanly and NOT touch parent branches!
    git(&root, &["branch", "parent-keep"]);
    let fleet_res = execute_fleet_branch(
        std::slice::from_ref(&uninit_target),
        &FleetBranchOp::DeleteLocal {
            branch: "parent-keep".into(),
            force: true,
        },
    );
    assert!(!fleet_res[0].success);
    let parent_branches = git(&root, &["branch", "--format=%(refname:short)"]);
    assert!(
        parent_branches.lines().any(|b| b.trim() == "parent-keep"),
        "parent branch was wrongly modified by uninitialized submodule target!"
    );

    // 2. Fleet branch flag injection rejected
    let flag_res = execute_fleet_branch(
        std::slice::from_ref(&uninit_target),
        &FleetBranchOp::DeleteLocal {
            branch: "-D".into(),
            force: false,
        },
    );
    assert!(!flag_res[0].success);

    // 3. FleetQuickOp excludes uninitialized targets
    let qreq = FleetQuickOp::FetchAll.build_request(1, vec![uninit_target], 2);
    assert!(qreq.targets.is_empty());

    // 4. Health audit checks:
    // (a) Relative URL after `submodule sync` produces ZERO UrlConfigMismatch
    // (b) `branch = .` on detached dirty `libs/relsub` NEVER proposes `git checkout .`
    let rel_dir = root.join("libs/relsub");
    git(&rel_dir, &["checkout", "--detach", "HEAD"]);
    fs::write(rel_dir.join("f.txt"), "dirty unstaged\n").unwrap();

    // (c) Shallow submodule cleanly pinned produces ZERO false UnpushedSubmoduleCommit
    let snap2 = discover_repo(&root).unwrap();
    let issues = audit_repo(&snap2);
    assert!(
        !issues.iter().any(|i| {
            i.submodule_id == "libs/relsub"
                && matches!(i.kind, HealthIssueKind::UrlConfigMismatch { .. })
        }),
        "relative URL should not false-alarm UrlConfigMismatch: {issues:?}"
    );
    let detached_issue = issues
        .iter()
        .find(|i| {
            i.submodule_id == "libs/relsub"
                && matches!(i.kind, HealthIssueKind::DetachedHead { .. })
        })
        .expect("should report detached HEAD");
    if let HealthIssueKind::DetachedHead { suggested_branch } = &detached_issue.kind {
        assert_ne!(suggested_branch, ".", "must never suggest `git checkout .`");
        assert_eq!(suggested_branch, "main");
    }
    assert!(
        !detached_issue.safe_for_batch_fix,
        "dirty detached submodule must not be safe_for_batch_fix"
    );
    assert!(
        !issues.iter().any(|i| {
            i.submodule_id == "libs/shallow"
                && matches!(i.kind, HealthIssueKind::UnpushedSubmoduleCommit)
        }),
        "shallow pinned submodule must not false-alarm UnpushedSubmoduleCommit: {issues:?}"
    );

    // (d) Non-origin remote `"upstream"` push fix via apply_health_fix
    git(&rel_dir, &["config", "user.name", "SubFlow Test"]);
    git(&rel_dir, &["config", "user.email", "test@subflow.local"]);
    git(&rel_dir, &["checkout", "--", "f.txt"]);
    git(&rel_dir, &["checkout", "main"]);
    git(&rel_dir, &["remote", "rename", "origin", "upstream"]);
    fs::write(rel_dir.join("f.txt"), "unpushed to upstream\n").unwrap();
    git(&rel_dir, &["add", "."]);
    git(&rel_dir, &["commit", "-m", "unpushed upstream"]);
    let snap3 = discover_repo(&root).unwrap();
    let issues3 = audit_repo(&snap3);
    let unpushed_issue = issues3
        .iter()
        .find(|i| {
            i.submodule_id == "libs/relsub"
                && matches!(i.kind, HealthIssueKind::UnpushedSubmoduleCommit)
        })
        .expect("should detect unpushed commit");
    apply_health_fix(unpushed_issue).expect("push fix should work with non-origin remote upstream");

    // (e) MergeConflict in submodule emits HealthSeverity::Error
    let mut conflict_snap = snap3.clone();
    if let Some(n) = conflict_snap
        .flat_submodules
        .iter_mut()
        .find(|n| n.id == "libs/relsub")
    {
        n.state = subflow::git::InitState::MergeConflict;
    }
    let issues4 = audit_repo(&conflict_snap);
    assert!(issues4.iter().any(|i| {
        i.submodule_id == "libs/relsub"
            && i.severity == HealthSeverity::Error
            && matches!(i.kind, HealthIssueKind::MergeConflict)
    }));
}
