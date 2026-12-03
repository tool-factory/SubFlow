use std::fs;
use std::path::Path;
use std::process::Command;
use subflow::git::diff::{
    checkout_branch, discard_file, get_changes, get_file_diff, stage_file, unstage_all,
    unstage_file,
};
use subflow::git::history::{checkout_commit, get_commit_details, get_commit_history};
use subflow::git::submodule::discover_repo;
use subflow::git::{ChangeKind, InitState};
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
fn test_get_changes_diff_discard_utf8_arrows_nested_dir_large_and_conflicts() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("repo");
    init_repo(&repo);

    fs::write(repo.join("base.txt"), "base\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "init"]);

    // 1. Non-ASCII filename + filename with literal " -> "
    fs::write(repo.join("café.txt"), "bonjour\n").unwrap();
    let arrow_name = "a - b.txt";
    // Windows forbids `>` in filenames; test spaces + non-ASCII + untracked nested repo + large file
    fs::write(repo.join(arrow_name), "content\n").unwrap();
    #[cfg(not(windows))]
    fs::write(repo.join("a -> b.txt"), "arrow\n").unwrap();

    // 2. Untracked nested git repo directory
    let nested = repo.join("untracked_sub");
    init_repo(&nested);
    fs::write(nested.join("inside.txt"), "hi\n").unwrap();

    // 3. Large 1 MB untracked file (bounded preview read)
    let large_data = "x".repeat(1024 * 1024);
    fs::write(repo.join("big.log"), &large_data).unwrap();

    let changes = get_changes(&repo).unwrap();
    assert!(
        changes
            .iter()
            .any(|c| c.path == "café.txt" && c.is_untracked()),
        "café.txt missing from {changes:?}"
    );
    assert!(
        changes
            .iter()
            .any(|c| c.path == arrow_name && c.is_untracked()),
        "{arrow_name} missing from {changes:?}"
    );

    // Diff on untracked café.txt works
    let cafe_diff = get_file_diff(&repo, "café.txt", false, true).unwrap();
    assert!(cafe_diff.contains("+bonjour"));

    // Diff on untracked nested directory does not error
    let nested_entry = changes
        .iter()
        .find(|c| c.path.starts_with("untracked_sub"))
        .expect("untracked_sub should appear");
    let dir_diff = get_file_diff(&repo, &nested_entry.path, false, true).unwrap();
    assert!(!dir_diff.is_empty());

    // Diff on 1 MB untracked file truncates cleanly
    let big_diff = get_file_diff(&repo, "big.log", false, true).unwrap();
    assert!(big_diff.contains("truncated at 256 KB"));

    // Discard read-only untracked file succeeds on Windows
    let ro_path = repo.join("readonly_untracked.txt");
    fs::write(&ro_path, "locked\n").unwrap();
    let mut perms = fs::metadata(&ro_path).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&ro_path, perms).unwrap();
    discard_file(&repo, "readonly_untracked.txt", true).unwrap();
    assert!(!ro_path.exists());

    // Stage café.txt & verify probe_repo untracked parity
    stage_file(&repo, "café.txt").unwrap();
    let snap = discover_repo(&repo).unwrap();
    let fresh_changes = get_changes(&repo).unwrap();
    let untracked_in_changes = fresh_changes.iter().filter(|c| c.is_untracked()).count();
    assert_eq!(snap.untracked_count, untracked_in_changes);
    #[cfg(windows)]
    assert!(
        !snap.root_path.to_string_lossy().contains('/'),
        "root_path should use backslashes on Windows: {:?}",
        snap.root_path
    );

    // 4. Both-added (AA) and both-modified (UU) merge conflicts classified as Unmerged
    let conflict_repo = tmp.path().join("conflict_repo");
    init_repo(&conflict_repo);
    fs::write(conflict_repo.join("shared.txt"), "v0\n").unwrap();
    git(&conflict_repo, &["add", "."]);
    git(&conflict_repo, &["commit", "-m", "v0"]);
    git(&conflict_repo, &["checkout", "-b", "branch-a"]);
    fs::write(conflict_repo.join("shared.txt"), "branch-a\n").unwrap();
    fs::write(conflict_repo.join("both_added.txt"), "from-a\n").unwrap();
    git(&conflict_repo, &["add", "."]);
    git(&conflict_repo, &["commit", "-m", "branch-a"]);

    git(&conflict_repo, &["checkout", "main"]);
    fs::write(conflict_repo.join("shared.txt"), "main\n").unwrap();
    fs::write(conflict_repo.join("both_added.txt"), "from-main\n").unwrap();
    git(&conflict_repo, &["add", "."]);
    git(&conflict_repo, &["commit", "-m", "main"]);

    let merge_out = Command::new("git")
        .current_dir(&conflict_repo)
        .args(["merge", "branch-a"])
        .output()
        .unwrap();
    assert!(!merge_out.status.success());

    let conflict_changes = get_changes(&conflict_repo).unwrap();
    let shared = conflict_changes
        .iter()
        .find(|c| c.path == "shared.txt")
        .expect("shared.txt conflict");
    let both_added = conflict_changes
        .iter()
        .find(|c| c.path == "both_added.txt")
        .expect("both_added.txt conflict");
    assert_eq!(shared.worktree_status, Some(ChangeKind::Unmerged));
    assert_eq!(shared.index_status, None);
    assert_eq!(both_added.worktree_status, Some(ChangeKind::Unmerged));
    assert_eq!(both_added.index_status, None);
}

#[test]
fn test_unstage_on_unborn_and_committed_head_never_deletes_tracked_files() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("unborn");
    init_repo(&repo);

    // Unborn HEAD with 0 staged files should succeed cleanly
    unstage_all(&repo).unwrap();
    unstage_file(&repo, "nonexistent.txt").unwrap();

    // Unborn HEAD with staged file unstages without removing working-tree file
    fs::write(repo.join("draft.txt"), "draft\n").unwrap();
    stage_file(&repo, "draft.txt").unwrap();
    unstage_file(&repo, "draft.txt").unwrap();
    assert!(repo.join("draft.txt").exists());
    let changes = get_changes(&repo).unwrap();
    assert!(
        changes
            .iter()
            .any(|c| c.path == "draft.txt" && c.is_untracked())
    );

    // Committed HEAD: unstage_file on a nonexistent/failing path must NOT invoke `git rm --cached`
    stage_file(&repo, "draft.txt").unwrap();
    git(&repo, &["commit", "-m", "initial"]);
    fs::write(repo.join("draft.txt"), "edited\n").unwrap();
    stage_file(&repo, "draft.txt").unwrap();
    unstage_file(&repo, "draft.txt").unwrap();
    // File must remain tracked (modified in worktree, NOT deleted from index!)
    let after = get_changes(&repo).unwrap();
    let entry = after.iter().find(|c| c.path == "draft.txt").unwrap();
    assert_eq!(entry.index_status, None);
    assert_eq!(entry.worktree_status, Some(ChangeKind::Modified));

    // Reject flag injection in checkout_branch / checkout_commit
    assert!(checkout_branch(&repo, "-b").is_err());
    assert!(checkout_commit(&repo, "--force").is_err());
}

#[test]
fn test_history_unborn_fixed_strings_and_merge_commit_utf8_details() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("hist");
    init_repo(&repo);

    // Unborn repo returns empty history cleanly
    let empty = get_commit_history(&repo, 50, "").unwrap();
    assert!(empty.is_empty());

    fs::write(repo.join("readme.txt"), "hello\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "[WIP] fix(ui initial"]);

    // Regex metacharacters in search query work literally via --fixed-strings
    let found_wip = get_commit_history(&repo, 50, "[WIP]").unwrap();
    assert_eq!(found_wip.len(), 1);
    let found_paren = get_commit_history(&repo, 50, "fix(ui").unwrap();
    assert_eq!(found_paren.len(), 1);

    // Create a non-FF merge commit touching a non-ASCII file
    git(&repo, &["checkout", "-b", "feature"]);
    fs::write(repo.join("café.txt"), "espresso\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "add cafe"]);

    git(&repo, &["checkout", "main"]);
    fs::write(repo.join("main.txt"), "main\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "main work"]);

    git(
        &repo,
        &["merge", "--no-ff", "feature", "-m", "Merge feature"],
    );
    let merge_sha = git(&repo, &["rev-parse", "HEAD"]).trim().to_string();

    let (files, patch) = get_commit_details(&repo, &merge_sha, None).unwrap();
    assert!(
        files.iter().any(|f| f.path == "café.txt"),
        "merge commit details should list café.txt, got: {files:?}"
    );
    assert!(patch.contains("espresso"));

    let (_, filtered_patch) = get_commit_details(&repo, &merge_sha, Some("café.txt")).unwrap();
    assert!(filtered_patch.contains("espresso"));
}

#[test]
fn test_submodule_discovery_utf8_parens_dotslash_and_merge_conflict() {
    let tmp = TempDir::new().unwrap();
    let sub_origin = tmp.path().join("sub_origin.git");
    git(
        tmp.path(),
        &["init", "--bare", "-b", "main", sub_origin.to_str().unwrap()],
    );

    let seed = tmp.path().join("seed");
    init_repo(&seed);
    fs::write(seed.join("lib.txt"), "v1\n").unwrap();
    git(&seed, &["add", "."]);
    git(&seed, &["commit", "-m", "v1"]);
    git(
        &seed,
        &["remote", "add", "origin", sub_origin.to_str().unwrap()],
    );
    git(&seed, &["push", "-u", "origin", "main"]);

    let root = tmp.path().join("super");
    init_repo(&root);
    git(
        &root,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            sub_origin.to_str().unwrap(),
            "libs/café",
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
            "libs/sdk (v2)",
        ],
    );
    // Write `./libs/café` into .gitmodules to test normalize_rel stripping leading `./`
    git(
        &root,
        &[
            "config",
            "--file",
            ".gitmodules",
            "submodule.libs/café.path",
            "./libs/café",
        ],
    );
    git(&root, &["add", "."]);
    git(&root, &["commit", "-m", "add submodules"]);

    // Deinit `libs/sdk (v2)` so `git submodule status` outputs `-<sha> libs/sdk (v2)` without describe suffix
    git(&root, &["submodule", "deinit", "-f", "--", "libs/sdk (v2)"]);

    let snap = discover_repo(&root).unwrap();
    let cafe = snap
        .find_submodule("libs/café")
        .expect("libs/café should be discovered");
    assert_eq!(cafe.state, InitState::Clean);
    let sdk = snap
        .find_submodule("libs/sdk (v2)")
        .expect("libs/sdk (v2) path should not be truncated at ' ('");
    assert_eq!(sdk.state, InitState::Uninitialized);

    // Now create a submodule gitlink merge conflict in parent
    git(&root, &["checkout", "-b", "side"]);
    let cafe_dir = root.join("libs/café");
    git(&cafe_dir, &["config", "user.name", "SubFlow Test"]);
    git(&cafe_dir, &["config", "user.email", "test@subflow.local"]);
    fs::write(cafe_dir.join("lib.txt"), "side\n").unwrap();
    git(&cafe_dir, &["add", "."]);
    git(&cafe_dir, &["commit", "-m", "side commit"]);
    let side_sha = git(&cafe_dir, &["rev-parse", "HEAD"]).trim().to_string();
    git(&root, &["add", "libs/café"]);
    git(&root, &["commit", "-m", "bump cafe on side"]);

    git(&root, &["checkout", "main"]);
    git(&cafe_dir, &["checkout", "HEAD~1"]);
    fs::write(cafe_dir.join("lib.txt"), "main2\n").unwrap();
    git(&cafe_dir, &["add", "."]);
    git(&cafe_dir, &["commit", "-m", "main2 commit"]);
    git(&root, &["add", "libs/café"]);
    git(&root, &["commit", "-m", "bump cafe on main"]);
    let _ = side_sha;

    let merge = Command::new("git")
        .current_dir(&root)
        .args(["merge", "side"])
        .output()
        .unwrap();
    assert!(!merge.status.success());

    let conflict_snap = discover_repo(&root).unwrap();
    let conflicted_cafe = conflict_snap.find_submodule("libs/café").unwrap();
    assert_eq!(conflicted_cafe.state, InitState::MergeConflict);
    assert!(
        !conflicted_cafe.pointer_staged_in_parent,
        "conflicted submodule must not be reported as pointer_staged_in_parent"
    );
}
