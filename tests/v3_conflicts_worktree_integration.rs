use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process::Command;
use subflow::git::branch::{
    ActiveGitOp, abort_merge, abort_rebase, continue_merge, detect_active_git_op,
};
use subflow::git::conflict::{
    ConflictChoice, ConflictKind, ConflictSegment, list_unmerged_files, load_three_way_blobs,
    parse_conflict_markers, render_resolved_content, resolve_submodule_pointer_conflict,
    resolve_whole_file, write_resolved_file_and_stage,
};
use subflow::git::worktree::{
    AddWorktreeOptions, SpinOutOptions, WorktreeAddMode, copy_ignored_files_to_worktree,
    enrich_worktree_statuses, list_worktrees, spin_out_to_worktree,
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

fn git_allow_fail(repo: &Path, args: &[&str]) -> bool {
    let out = Command::new("git")
        .current_dir(repo)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .expect("spawn git");
    out.status.success()
}

fn init_temp_repo(path: &Path) {
    fs::create_dir_all(path).unwrap();
    git(path, &["init", "-b", "main"]);
    git(path, &["config", "user.name", "SubFlow E2E"]);
    git(path, &["config", "user.email", "e2e@subflow.local"]);
    git(path, &["config", "core.autocrlf", "false"]);
    git(path, &["config", "commit.gpgsign", "false"]);
    git(path, &["config", "protocol.file.allow", "always"]);
}

#[test]
fn test_text_diff3_delete_modify_and_submodule_pointer_conflicts() {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path().join("main-repo");
    let sub_origin = tmp.path().join("sub-origin");
    init_temp_repo(&repo);
    init_temp_repo(&sub_origin);

    // Seed submodule origin with 3 commits: base -> ours_tip, base -> theirs_tip
    fs::write(sub_origin.join("lib.rs"), "pub fn v() -> u32 { 1 }\n").unwrap();
    git(&sub_origin, &["add", "."]);
    git(&sub_origin, &["commit", "-m", "sub base"]);
    let sub_base = git(&sub_origin, &["rev-parse", "HEAD"]);

    git(&sub_origin, &["checkout", "-b", "sub-theirs"]);
    fs::write(sub_origin.join("lib.rs"), "pub fn v() -> u32 { 3 }\n").unwrap();
    git(&sub_origin, &["add", "."]);
    git(&sub_origin, &["commit", "-m", "sub theirs"]);
    let sub_theirs_sha = git(&sub_origin, &["rev-parse", "HEAD"]);

    git(&sub_origin, &["checkout", "main"]);
    fs::write(sub_origin.join("lib.rs"), "pub fn v() -> u32 { 2 }\n").unwrap();
    git(&sub_origin, &["add", "."]);
    git(&sub_origin, &["commit", "-m", "sub ours"]);
    let sub_ours_sha = git(&sub_origin, &["rev-parse", "HEAD"]);
    git(&sub_origin, &["checkout", &sub_base]);

    // Seed main repo with text file, delete-modify file, and submodule at sub_base
    fs::write(repo.join("shared.txt"), "top\nbase-line\nbottom\n").unwrap();
    fs::write(repo.join("delmod.txt"), "keep or delete\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "root base"]);

    let sub_url = sub_origin.to_string_lossy().replace('\\', "/");
    git(
        &repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            &sub_url,
            "libs/sub",
        ],
    );
    git(&repo, &["commit", "-m", "add submodule libs/sub"]);

    // Enable diff3 markers so merge emits 3-way conflict markers
    git(&repo, &["config", "merge.conflictStyle", "diff3"]);

    // Feature branch: modify shared.txt, delete delmod.txt, point libs/sub to sub_theirs_sha
    git(&repo, &["checkout", "-b", "feat"]);
    fs::write(repo.join("shared.txt"), "top\ntheirs-line\nbottom\n").unwrap();
    git(&repo, &["rm", "delmod.txt"]);
    let sub_dir = repo.join("libs/sub");
    git(&sub_dir, &["fetch", "origin"]);
    git(&sub_dir, &["checkout", &sub_theirs_sha]);
    git(&repo, &["add", "shared.txt", "libs/sub"]);
    git(&repo, &["commit", "-m", "feat changes"]);

    // Main branch: modify shared.txt, modify delmod.txt, point libs/sub to sub_ours_sha
    git(&repo, &["checkout", "main"]);
    fs::write(repo.join("shared.txt"), "top\nours-line\nbottom\n").unwrap();
    fs::write(repo.join("delmod.txt"), "modified on ours\n").unwrap();
    git(&sub_dir, &["checkout", &sub_ours_sha]);
    git(&repo, &["add", "shared.txt", "delmod.txt", "libs/sub"]);
    git(&repo, &["commit", "-m", "main changes"]);

    // 1. Trigger merge conflict and test abort_merge first
    assert!(!git_allow_fail(&repo, &["merge", "feat"]));
    assert_eq!(detect_active_git_op(&repo), ActiveGitOp::Merge);
    abort_merge(&repo).expect("abort merge");
    assert_eq!(detect_active_git_op(&repo), ActiveGitOp::None);

    // 2. Trigger merge conflict again and resolve all 3 conflict kinds!
    assert!(!git_allow_fail(&repo, &["merge", "feat"]));
    assert_eq!(detect_active_git_op(&repo), ActiveGitOp::Merge);

    let unmerged = list_unmerged_files(&repo).expect("list_unmerged_files");
    let shared_entry = unmerged
        .iter()
        .find(|u| u.path == "shared.txt")
        .expect("shared.txt unmerged");
    assert_eq!(shared_entry.kind, ConflictKind::BothModified);

    let delmod_entry = unmerged
        .iter()
        .find(|u| u.path == "delmod.txt")
        .expect("delmod.txt unmerged");
    assert_eq!(delmod_entry.kind, ConflictKind::DeletedByTheirs);

    let sub_entry = unmerged
        .iter()
        .find(|u| u.path == "libs/sub")
        .expect("libs/sub unmerged");
    assert_eq!(sub_entry.kind, ConflictKind::SubmodulePointer);
    assert!(sub_entry.is_submodule);

    // Inspect 3-way blobs and diff3 markers on shared.txt, resolve with BothOursFirst
    let blobs = load_three_way_blobs(&repo, shared_entry).expect("3-way blobs");
    assert!(blobs.base.as_deref().unwrap_or("").contains("base-line"));
    assert!(blobs.ours.as_deref().unwrap_or("").contains("ours-line"));
    assert!(
        blobs
            .theirs
            .as_deref()
            .unwrap_or("")
            .contains("theirs-line")
    );

    let raw_shared = fs::read_to_string(repo.join("shared.txt")).unwrap();
    let (segments, uses_crlf) = parse_conflict_markers(&raw_shared);
    let block_idx = segments
        .iter()
        .find_map(|s| match s {
            ConflictSegment::Conflict(b) => {
                assert!(b.base.as_deref().unwrap_or("").contains("base-line"));
                Some(b.index)
            }
            _ => None,
        })
        .expect("diff3 conflict block");
    let mut choices = HashMap::new();
    choices.insert(block_idx, ConflictChoice::BothOursFirst);
    let (resolved, unresolved) = render_resolved_content(&segments, &choices, uses_crlf);
    assert_eq!(unresolved, 0);
    write_resolved_file_and_stage(&repo, "shared.txt", &resolved, true)
        .expect("write & stage shared");

    // Resolve DeletedByTheirs by choosing theirs (`git rm`)
    resolve_whole_file(&repo, delmod_entry, false).expect("resolve delmod with git rm");
    assert!(!repo.join("delmod.txt").exists());

    // Resolve submodule 160000 pointer conflict to sub_theirs_sha
    resolve_submodule_pointer_conflict(&repo, sub_entry, &sub_theirs_sha)
        .expect("resolve submodule pointer conflict");
    assert_eq!(git(&sub_dir, &["rev-parse", "HEAD"]), sub_theirs_sha);

    // Verify uninit guard rejects missing submodule path
    let fake_uninit = subflow::git::conflict::UnmergedFile {
        path: "libs/not-init".into(),
        kind: ConflictKind::SubmodulePointer,
        base_sha: None,
        ours_sha: Some(sub_ours_sha.clone()),
        theirs_sha: Some(sub_theirs_sha.clone()),
        is_submodule: true,
    };
    let uninit_err = resolve_submodule_pointer_conflict(&repo, &fake_uninit, &sub_theirs_sha)
        .expect_err("uninit submodule must error");
    assert!(
        uninit_err
            .to_string()
            .to_lowercase()
            .contains("not initialized"),
        "unexpected error: {uninit_err}"
    );

    // All unmerged resolved -> continue_merge succeeds non-interactively
    assert!(list_unmerged_files(&repo).unwrap().is_empty());
    continue_merge(&repo).expect("continue_merge");
    assert_eq!(detect_active_git_op(&repo), ActiveGitOp::None);

    // 3. Rebase conflict detection (`ActiveGitOp::Rebase`) + abort_rebase
    git(&repo, &["checkout", "-b", "rebase-branch", "HEAD~1"]);
    fs::write(repo.join("shared.txt"), "top\nrebase-conflict\nbottom\n").unwrap();
    git(&repo, &["add", "shared.txt"]);
    git(&repo, &["commit", "-m", "rebase commit"]);
    assert!(!git_allow_fail(&repo, &["rebase", "main"]));
    assert_eq!(detect_active_git_op(&repo), ActiveGitOp::Rebase);
    abort_rebase(&repo).expect("abort rebase");
    assert_eq!(detect_active_git_op(&repo), ActiveGitOp::None);
}

#[test]
fn test_worktree_spin_out_stash_seeding_and_status_badges() {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path().join("app-repo");
    init_temp_repo(&repo);

    fs::write(repo.join(".gitignore"), ".env\nlocal.secret\ntarget/\n").unwrap();
    fs::write(repo.join("main.rs"), "fn main() {}\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "initial"]);

    // Create ignored files: .env (should copy), target/artifact.bin (denylisted), existing file test
    fs::write(repo.join(".env"), "API_KEY=secret123\n").unwrap();
    fs::create_dir_all(repo.join("target")).unwrap();
    fs::write(repo.join("target/artifact.bin"), "binary").unwrap();

    // 1. Pre-existing stash MUST stay untouched and clean spin-out must return a clean error without creating an orphan worktree!
    fs::write(
        repo.join("main.rs"),
        "fn main() { /* pre-existing stash */ }\n",
    )
    .unwrap();
    git(&repo, &["stash", "push", "-m", "keep-me"]);
    let before_stash_count = git(&repo, &["stash", "list"]).lines().count();
    assert_eq!(before_stash_count, 1);

    let wt_clean_path = tmp.path().join("wt-clean");
    let clean_err = spin_out_to_worktree(
        &repo,
        &SpinOutOptions {
            add_opts: AddWorktreeOptions {
                parent_dir: tmp.path().to_path_buf(),
                folder_name: "wt-clean".into(),
                mode: WorktreeAddMode::NewBranch {
                    branch: "feat/clean-spin".into(),
                    start_point: None,
                    track: false,
                },
                init_submodules: false,
                allow_file_protocol: true,
            },
            copy_patterns: vec![".env".into()],
            include_untracked: true,
            from_existing_stash: None,
        },
    )
    .expect_err("clean spin out must error rather than stealing pre-existing stash");
    assert!(
        clean_err
            .to_string()
            .to_lowercase()
            .contains("no stashable"),
        "unexpected error: {clean_err}"
    );
    assert!(
        !wt_clean_path.exists(),
        "failed clean spin-out must not leave an orphan worktree"
    );
    assert_eq!(
        git(&repo, &["stash", "list"]).lines().count(),
        1,
        "pre-existing stash must be protected when working tree was clean"
    );

    // 2. Dirty spin-out moves modified + untracked changes cleanly into new worktree, seeds `.env`, skips denylist/traversal, and keeps pre-existing stash
    fs::write(repo.join("main.rs"), "fn main() { println!(\"moved\"); }\n").unwrap();
    fs::write(repo.join("new_note.txt"), "untracked note\n").unwrap();

    let wt_dirty_path = tmp.path().join("wt-dirty");
    let (res_dirty, seed_dirty) = spin_out_to_worktree(
        &repo,
        &SpinOutOptions {
            add_opts: AddWorktreeOptions {
                parent_dir: tmp.path().to_path_buf(),
                folder_name: "wt-dirty".into(),
                mode: WorktreeAddMode::NewBranch {
                    branch: "feat/dirty-spin".into(),
                    start_point: None,
                    track: false,
                },
                init_submodules: false,
                allow_file_protocol: true,
            },
            copy_patterns: vec![
                ".env".into(),
                "target/artifact.bin".into(),
                "../escape.txt".into(),
            ],
            include_untracked: true,
            from_existing_stash: None,
        },
    )
    .expect("dirty spin out");
    assert_eq!(res_dirty.path, wt_dirty_path);
    assert_eq!(seed_dirty.copied, vec![".env".to_string()]);
    assert!(seed_dirty.skipped.len() >= 2);
    assert_eq!(
        fs::read_to_string(wt_dirty_path.join(".env")).unwrap(),
        "API_KEY=secret123\n"
    );
    assert!(!wt_dirty_path.join("target/artifact.bin").exists());

    // Verify no-clobber on copy_ignored_files_to_worktree when destination .env already exists
    fs::write(wt_dirty_path.join(".env"), "CUSTOM_ENV=1\n").unwrap();
    let reseed = copy_ignored_files_to_worktree(
        &repo,
        &wt_dirty_path,
        &[".env".into(), "target/artifact.bin".into(), "../bad".into()],
    );
    assert!(reseed.copied.is_empty());
    assert!(reseed.skipped.len() >= 3);
    assert_eq!(
        fs::read_to_string(wt_dirty_path.join(".env")).unwrap(),
        "CUSTOM_ENV=1\n"
    );

    // Source worktree is clean again, pre-existing stash still intact, changes landed in wt-dirty
    assert!(git(&repo, &["status", "--porcelain"]).is_empty());
    assert_eq!(git(&repo, &["stash", "list"]).lines().count(), 1);
    assert!(
        fs::read_to_string(wt_dirty_path.join("main.rs"))
            .unwrap()
            .contains("moved")
    );
    assert_eq!(
        fs::read_to_string(wt_dirty_path.join("new_note.txt")).unwrap(),
        "untracked note\n"
    );

    // 3. Enrich worktree statuses accurately detects dirty count on wt-dirty and clean on main
    let worktrees = list_worktrees(&repo).expect("list_worktrees");
    assert_eq!(worktrees.len(), 2);
    let badges = enrich_worktree_statuses(&worktrees);
    let dirty_wt = worktrees
        .iter()
        .find(|w| w.branch.as_deref() == Some("feat/dirty-spin"))
        .expect("find wt-dirty");
    let dirty_key = subflow::config::normalize_repo_key(&dirty_wt.path);
    let dirty_badge = badges.get(&dirty_key).expect("dirty badge");
    assert!(
        dirty_badge.dirty_count >= 2,
        "expected >= 2 dirty files on wt-dirty, got {:?}",
        dirty_badge
    );

    let main_wt = worktrees.iter().find(|w| w.is_main).expect("find main wt");
    let main_key = subflow::config::normalize_repo_key(&main_wt.path);
    let main_badge = badges.get(&main_key).expect("main badge");
    assert_eq!(main_badge.dirty_count, 0);
}
