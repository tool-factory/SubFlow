use std::fs;
use std::path::Path;
use std::process::Command;
use subflow::git::cmd::{configure_command, find_git_executable};
use subflow::git::diff::get_changes;
use subflow::git::stash::{
    apply_stash, drop_stash, list_stashes, pop_stash, save_stash, show_stash_diff,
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
fn test_interactive_stash_lifecycle() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("stash-repo");
    fs::create_dir_all(&repo).unwrap();

    git(&repo, &["init", "-b", "main"]);
    git(&repo, &["config", "user.name", "SubFlow Test"]);
    git(&repo, &["config", "user.email", "test@subflow.local"]);
    fs::write(repo.join("file.txt"), "line 1\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "Initial commit"]);

    // 1. Saving on clean repo reports "No local changes to save"
    let clean_msg = save_stash(&repo, Some("empty"), true).unwrap();
    assert!(clean_msg.contains("No local changes to save"));
    assert!(list_stashes(&repo).unwrap().is_empty());

    // 2. Modify tracked file + add untracked file -> save stash with `-u`
    fs::write(repo.join("file.txt"), "line 1\nline 2 stashed\n").unwrap();
    fs::write(repo.join("notes.txt"), "untracked note\n").unwrap();

    save_stash(&repo, Some("wip-feature"), true).unwrap();
    assert!(get_changes(&repo).unwrap().is_empty());

    let stashes = list_stashes(&repo).unwrap();
    assert_eq!(stashes.len(), 1);
    assert_eq!(stashes[0].reference, "stash@{0}");
    assert_eq!(stashes[0].index, 0);
    assert!(stashes[0].message.contains("wip-feature"));

    // 3. Inspect stash diff
    let diff = show_stash_diff(&repo, "stash@{0}").unwrap();
    assert!(diff.contains("+line 2 stashed"));
    assert!(diff.contains("+untracked note"));

    // 4. Apply keeps entry; Drop removes entry
    apply_stash(&repo, "stash@{0}").unwrap();
    assert!(
        fs::read_to_string(repo.join("file.txt"))
            .unwrap()
            .contains("line 2 stashed")
    );
    assert!(repo.join("notes.txt").exists());
    assert_eq!(list_stashes(&repo).unwrap().len(), 1);

    drop_stash(&repo, "stash@{0}").unwrap();
    assert!(list_stashes(&repo).unwrap().is_empty());

    // 5. Save again and Pop restores + removes in one step
    save_stash(&repo, Some("pop-me"), true).unwrap();
    assert_eq!(list_stashes(&repo).unwrap().len(), 1);
    pop_stash(&repo, "stash@{0}").unwrap();
    assert!(list_stashes(&repo).unwrap().is_empty());
    assert!(repo.join("notes.txt").exists());
}
