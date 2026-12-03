use std::fs;
use std::path::Path;
use std::process::Command;
use subflow::git::cmd::{configure_command, find_git_executable};
use subflow::git::diff::{checkout_branch, list_branches};
use subflow::git::repo_ops::{
    PullStrategy, add_remote, create_branch, create_tag, delete_branch, delete_tag, fetch_repo,
    list_remotes, list_tags, merge_branch, pull_repo, push_repo, push_tag, remove_remote,
    rename_branch, set_remote_url,
};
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

#[test]
fn test_sync_remotes_branches_and_tags_lifecycle() {
    let tmp = TempDir::new().unwrap();
    // Deliberately include a space in the bare remote path to verify tab-based remote parsing
    let bare = tmp.path().join("my remote origin.git");
    let repo_a = tmp.path().join("repo-a");
    let repo_b = tmp.path().join("repo-b");

    fs::create_dir_all(&bare).unwrap();
    fs::create_dir_all(&repo_a).unwrap();
    git(&bare, &["init", "--bare", "-b", "main"]);
    git(&repo_a, &["init", "-b", "main"]);
    git(&repo_a, &["config", "user.name", "SubFlow Test"]);
    git(&repo_a, &["config", "user.email", "test@subflow.local"]);
    fs::write(repo_a.join("app.txt"), "v1\n").unwrap();
    git(&repo_a, &["add", "."]);
    git(&repo_a, &["commit", "-m", "Initial commit"]);

    // 1. Remotes CRUD (including path with space)
    add_remote(&repo_a, "origin", &bare.to_string_lossy()).unwrap();
    add_remote(&repo_a, "backup", "https://example.invalid/backup.git").unwrap();
    set_remote_url(&repo_a, "backup", "https://example.invalid/backup-v2.git").unwrap();

    let remotes = list_remotes(&repo_a).unwrap();
    assert_eq!(remotes.len(), 2);
    let origin = remotes
        .iter()
        .find(|r| r.name == "origin")
        .expect("origin remote missing");
    let backup = remotes
        .iter()
        .find(|r| r.name == "backup")
        .expect("backup remote missing");
    assert_eq!(origin.fetch_url, bare.to_string_lossy());
    assert_eq!(backup.fetch_url, "https://example.invalid/backup-v2.git");

    remove_remote(&repo_a, "backup").unwrap();
    assert_eq!(list_remotes(&repo_a).unwrap().len(), 1);

    // 2. Push without upstream -> auto `-u origin main`
    push_repo(&repo_a, true, false).expect("auto-upstream push should succeed");

    // Clone second working copy to test fetch & pull strategies
    git(
        tmp.path(),
        &["clone", &bare.to_string_lossy(), &repo_b.to_string_lossy()],
    );
    git(&repo_b, &["config", "user.name", "SubFlow Test"]);
    git(&repo_b, &["config", "user.email", "test@subflow.local"]);

    // Commit & push from repo_a, then fetch + ff-only pull in repo_b
    fs::write(repo_a.join("app.txt"), "v1\nv2\n").unwrap();
    git(&repo_a, &["add", "."]);
    git(&repo_a, &["commit", "-m", "Commit v2"]);
    push_repo(&repo_a, false, false).unwrap();

    fetch_repo(&repo_b, true).unwrap();
    pull_repo(&repo_b, PullStrategy::FastForwardOnly).unwrap();
    assert!(
        fs::read_to_string(repo_b.join("app.txt"))
            .unwrap()
            .contains("v2")
    );

    // Diverge repo_a and repo_b on distinct files -> test PullStrategy::Merge (--no-rebase)
    fs::write(repo_a.join("from_a.txt"), "a\n").unwrap();
    git(&repo_a, &["add", "."]);
    git(&repo_a, &["commit", "-m", "Add from_a"]);
    push_repo(&repo_a, false, false).unwrap();

    fs::write(repo_b.join("from_b.txt"), "b\n").unwrap();
    git(&repo_b, &["add", "."]);
    git(&repo_b, &["commit", "-m", "Add from_b"]);
    pull_repo(&repo_b, PullStrategy::Merge).expect("merge pull (--no-rebase) should succeed");
    assert!(repo_b.join("from_a.txt").exists());
    assert!(repo_b.join("from_b.txt").exists());

    // Push again and verify Rebase strategy on clean ahead commit
    push_repo(&repo_b, false, false).unwrap();
    fs::write(repo_a.join("from_a2.txt"), "a2\n").unwrap();
    git(&repo_a, &["add", "."]);
    git(&repo_a, &["commit", "-m", "Add from_a2"]);
    pull_repo(&repo_a, PullStrategy::Rebase).expect("rebase pull should succeed");
    assert!(repo_a.join("from_b.txt").exists());

    // 3. Branch create, rename, merge, delete
    create_branch(&repo_a, "feat/raw", None, true).unwrap();
    rename_branch(&repo_a, "feat/raw", "feat/clean").unwrap();
    fs::write(repo_a.join("feature.txt"), "feat\n").unwrap();
    git(&repo_a, &["add", "."]);
    git(&repo_a, &["commit", "-m", "Feature work"]);

    checkout_branch(&repo_a, "main").unwrap();
    merge_branch(&repo_a, "feat/clean").unwrap();
    assert!(repo_a.join("feature.txt").exists());
    delete_branch(&repo_a, "feat/clean", false).unwrap();
    assert!(
        !list_branches(&repo_a)
            .unwrap()
            .iter()
            .any(|b| b == "feat/clean")
    );

    // 4. Tags (lightweight + annotated + push + delete)
    create_tag(&repo_a, "v0.1.0", None, None).unwrap();
    create_tag(&repo_a, "v0.2.0", Some("Release 0.2.0"), None).unwrap();
    let tags = list_tags(&repo_a).unwrap();
    assert_eq!(tags.len(), 2);
    assert!(tags.iter().any(|t| t.name == "v0.2.0"));

    push_tag(&repo_a, "origin", "v0.2.0").unwrap();
    delete_tag(&repo_a, "v0.1.0").unwrap();
    assert_eq!(list_tags(&repo_a).unwrap().len(), 1);
}
