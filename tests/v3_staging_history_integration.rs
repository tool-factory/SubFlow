use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::process::Command;
use subflow::git::diff::{
    PatchTarget, apply_patch, build_hunk_patch, build_line_selection_patch, commit_with_options,
    diff_between_refs, diff_files_between_refs, get_file_diff_bytes, head_commit_message,
    parse_unified_diff_bytes,
};
use subflow::git::history::{
    ResetMode, cherry_pick_commit, get_commit_graph_history, get_file_blame, get_file_history,
    get_reflog, reset_to_commit, revert_commit,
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

fn init_temp_repo() -> TempDir {
    let dir = TempDir::new().expect("tempdir");
    git(dir.path(), &["init", "-b", "main"]);
    git(dir.path(), &["config", "user.name", "SubFlow E2E"]);
    git(dir.path(), &["config", "user.email", "e2e@subflow.local"]);
    git(dir.path(), &["config", "core.autocrlf", "false"]);
    git(dir.path(), &["config", "commit.gpgsign", "false"]);
    dir
}

#[test]
fn test_crlf_and_lf_hunk_and_partial_line_stage_unstage_discard() {
    let tmp = init_temp_repo();
    let repo = tmp.path();

    // 1. Seed CRLF file with 2 widely separated regions so Git produces 2 hunks, plus an LF file
    let crlf_orig = "line1\r\nline2\r\nline3\r\nline4\r\nline5\r\nline6\r\nline7\r\nline8\r\nline9\r\nline10\r\nline11\r\nline12\r\n";
    let lf_orig = "alpha\nbeta\ngamma\n";
    fs::write(repo.join("win.txt"), crlf_orig).unwrap();
    fs::write(repo.join("unix.txt"), lf_orig).unwrap();
    git(repo, &["add", "."]);
    git(repo, &["commit", "-m", "initial crlf and lf files"]);

    // Modify both ends of win.txt (preserving CRLF) so we get 2 hunks,
    // and add 2 consecutive lines in hunk 0 so we can test partial-line staging/unstaging/discarding
    let crlf_mod = "line1\r\nline2-a\r\nline2-b\r\nline3\r\nline4\r\nline5\r\nline6\r\nline7\r\nline8\r\nline9\r\nline10\r\nline11-mod\r\nline12\r\n";
    fs::write(repo.join("win.txt"), crlf_mod).unwrap();

    // Verify 2 hunks parsed with CRLF bytes intact
    let raw_unstaged = get_file_diff_bytes(repo, "win.txt", false).expect("unstaged bytes");
    let parsed = parse_unified_diff_bytes(&raw_unstaged);
    assert_eq!(parsed.hunks.len(), 2, "expected 2 hunks in win.txt");
    assert!(!parsed.is_binary && !parsed.is_new_file && !parsed.is_deleted_file);

    // 2. Stage hunk 1 (bottom hunk) cleanly
    let hunk1_patch = build_hunk_patch(&parsed, 1).expect("build hunk 1 patch");
    apply_patch(repo, &hunk1_patch, PatchTarget::StageIndex).expect("stage hunk 1");

    // Verify staged blob preserves CRLF and has line11-mod but NOT line2-a/line2-b
    let staged_blob = Command::new("git")
        .current_dir(repo)
        .args(["show", ":win.txt"])
        .output()
        .unwrap()
        .stdout;
    let staged_str = String::from_utf8(staged_blob).unwrap();
    assert!(staged_str.contains("line11-mod\r\n"));
    assert!(staged_str.contains("line2\r\n"));
    assert!(!staged_str.contains("line2-a"));

    // 3. Partial-line stage: select ONLY the first added line (`line2-a`) from remaining hunk 0
    let raw_unstaged2 = get_file_diff_bytes(repo, "win.txt", false).expect("unstaged bytes 2");
    let parsed2 = parse_unified_diff_bytes(&raw_unstaged2);
    assert_eq!(parsed2.hunks.len(), 1);
    let add_a_idx = parsed2.hunks[0]
        .lines
        .iter()
        .position(|l| l.text.contains("line2-a"))
        .expect("find line2-a");
    let mut sel = HashSet::new();
    sel.insert(add_a_idx);
    let partial_stage_patch =
        build_line_selection_patch(&parsed2, 0, &sel, false).expect("partial stage patch");
    apply_patch(repo, &partial_stage_patch, PatchTarget::StageIndex).expect("apply partial stage");

    let staged_blob2 = Command::new("git")
        .current_dir(repo)
        .args(["show", ":win.txt"])
        .output()
        .unwrap()
        .stdout;
    let staged_str2 = String::from_utf8(staged_blob2).unwrap();
    assert!(staged_str2.contains("line2-a\r\n"));
    assert!(!staged_str2.contains("line2-b"));
    assert!(staged_str2.contains("line11-mod\r\n"));

    // 4. Partial-line unstage: unstage ONLY `line2-a` from index (keeping hunk 1 staged)
    let raw_staged = get_file_diff_bytes(repo, "win.txt", true).expect("staged bytes");
    let parsed_staged = parse_unified_diff_bytes(&raw_staged);
    assert_eq!(parsed_staged.hunks.len(), 2);
    let staged_a_idx = parsed_staged.hunks[0]
        .lines
        .iter()
        .position(|l| l.text.contains("line2-a"))
        .expect("find staged line2-a");
    let mut unsel = HashSet::new();
    unsel.insert(staged_a_idx);
    let partial_unstage_patch =
        build_line_selection_patch(&parsed_staged, 0, &unsel, true).expect("partial unstage patch");
    apply_patch(repo, &partial_unstage_patch, PatchTarget::UnstageIndex)
        .expect("apply partial unstage");

    let staged_blob3 = Command::new("git")
        .current_dir(repo)
        .args(["show", ":win.txt"])
        .output()
        .unwrap()
        .stdout;
    let staged_str3 = String::from_utf8(staged_blob3).unwrap();
    assert!(!staged_str3.contains("line2-a"));
    assert!(staged_str3.contains("line11-mod\r\n"));

    // 5. Partial-line discard in working tree: discard ONLY `line2-b` while keeping `line2-a`
    let raw_unstaged3 = get_file_diff_bytes(repo, "win.txt", false).expect("unstaged bytes 3");
    let parsed3 = parse_unified_diff_bytes(&raw_unstaged3);
    let add_b_idx = parsed3.hunks[0]
        .lines
        .iter()
        .position(|l| l.text.contains("line2-b"))
        .expect("find line2-b");
    let mut discard_sel = HashSet::new();
    discard_sel.insert(add_b_idx);
    let partial_discard_patch =
        build_line_selection_patch(&parsed3, 0, &discard_sel, true).expect("partial discard patch");
    apply_patch(repo, &partial_discard_patch, PatchTarget::DiscardWorktree)
        .expect("apply partial discard");

    let wt_bytes = fs::read(repo.join("win.txt")).unwrap();
    let wt_str = String::from_utf8(wt_bytes).unwrap();
    assert!(wt_str.contains("line2-a\r\n"));
    assert!(!wt_str.contains("line2-b"));
    assert!(wt_str.contains("line11-mod\r\n"));

    // 6. LF file hunk stage works identically
    fs::write(repo.join("unix.txt"), "alpha\nbeta-mod\ngamma\n").unwrap();
    let lf_bytes = get_file_diff_bytes(repo, "unix.txt", false).expect("lf diff");
    let lf_parsed = parse_unified_diff_bytes(&lf_bytes);
    let lf_patch = build_hunk_patch(&lf_parsed, 0).expect("lf hunk patch");
    apply_patch(repo, &lf_patch, PatchTarget::StageIndex).expect("stage lf hunk");
    let lf_staged = git(repo, &["show", ":unix.txt"]);
    assert!(lf_staged.contains("beta-mod"));

    // 7. Partial-line staging on a newly created staged file returns a clean error
    fs::write(repo.join("brand_new.txt"), "one\ntwo\n").unwrap();
    git(repo, &["add", "brand_new.txt"]);
    let new_bytes = get_file_diff_bytes(repo, "brand_new.txt", true).expect("new file diff");
    let new_parsed = parse_unified_diff_bytes(&new_bytes);
    assert!(new_parsed.is_new_file);
    let mut s = HashSet::new();
    s.insert(0);
    let err = build_line_selection_patch(&new_parsed, 0, &s, true)
        .expect_err("partial line patch on new file must error");
    assert!(err.to_string().to_lowercase().contains("new"));
}

#[test]
fn test_commit_amend_ref_compare_cherry_pick_merge_revert_reset_reflog_blame_and_file_history() {
    let tmp = init_temp_repo();
    let repo = tmp.path();

    // Base commit
    fs::write(repo.join("story.txt"), "chapter 1\nchapter 2\n").unwrap();
    git(repo, &["add", "."]);
    git(repo, &["commit", "-m", "base commit"]);
    let base_sha = git(repo, &["rev-parse", "HEAD"]);

    // Amend commit message (without new staged changes)
    commit_with_options(repo, "base commit (amended)", true).expect("amend commit");
    let amended_msg = head_commit_message(repo).expect("head msg");
    assert_eq!(amended_msg.trim(), "base commit (amended)");
    let amended_base = git(repo, &["rev-parse", "HEAD"]);
    assert_ne!(base_sha, amended_base);

    // Feature branch: rename story.txt -> tale.txt and add a commit for cherry-pick
    git(repo, &["checkout", "-b", "feature/story"]);
    git(repo, &["mv", "story.txt", "tale.txt"]);
    git(repo, &["commit", "-m", "rename story to tale"]);

    fs::write(repo.join("extra.txt"), "cherry content\n").unwrap();
    git(repo, &["add", "extra.txt"]);
    git(repo, &["commit", "-m", "add extra for cherry-pick"]);
    let cherry_sha = git(repo, &["rev-parse", "HEAD"]);

    // Back to main: create a diverging commit, then merge feature/story with --no-ff
    git(repo, &["checkout", "main"]);
    fs::write(repo.join("main_only.txt"), "main line\n").unwrap();
    git(repo, &["add", "main_only.txt"]);
    git(repo, &["commit", "-m", "main diverge"]);
    let main_before_merge = git(repo, &["rev-parse", "HEAD"]);

    // Compare refs: 3-dot and 2-dot (includes R100 rename)
    let cmp_files = diff_files_between_refs(repo, "main", "feature/story", true)
        .expect("diff_files_between_refs 3-dot");
    assert!(
        cmp_files
            .iter()
            .any(|e| e.status.starts_with('R') && e.path == "tale.txt"),
        "expected rename R* tale.txt, got: {cmp_files:?}"
    );
    let cmp_two_dot = diff_between_refs(repo, "main", "feature/story", false, None)
        .expect("diff_between_refs 2-dot");
    assert!(cmp_two_dot.contains("cherry content"));

    // Cherry-pick single commit onto a helper branch
    git(repo, &["checkout", "-b", "pick-test"]);
    cherry_pick_commit(repo, &cherry_sha).expect("cherry-pick");
    assert_eq!(
        fs::read_to_string(repo.join("extra.txt")).unwrap(),
        "cherry content\n"
    );

    // Return to main, create a merge commit, then revert the merge commit with is_merge = true
    git(repo, &["checkout", "main"]);
    git(
        repo,
        &[
            "merge",
            "--no-ff",
            "feature/story",
            "-m",
            "Merge feature/story",
        ],
    );
    let merge_sha = git(repo, &["rev-parse", "HEAD"]);

    // Verify commit graph detects merge commit with 2 parents
    let graph = get_commit_graph_history(repo, 20, "", true).expect("graph history");
    let merge_row = graph
        .iter()
        .find(|r| r.commit.sha == merge_sha)
        .expect("merge row in graph");
    assert_eq!(merge_row.parents.len(), 2);

    // Blame & --follow File History across the rename story.txt -> tale.txt
    let blame = get_file_blame(repo, "tale.txt", None, false).expect("blame tale.txt");
    assert_eq!(blame.len(), 2);
    assert_eq!(blame[0].content, "chapter 1");
    assert_eq!(blame[1].content, "chapter 2");

    let file_hist = get_file_history(repo, "tale.txt", 20).expect("file history --follow");
    assert!(
        file_hist.len() >= 2,
        "expected --follow history to include rename + original commit, got {}",
        file_hist.len()
    );

    // Revert merge commit (-m 1 non-interactive)
    revert_commit(repo, &merge_sha, true).expect("revert merge commit");
    assert!(
        !repo.join("extra.txt").exists(),
        "reverting merge commit must remove extra.txt"
    );
    let after_revert_sha = git(repo, &["rev-parse", "HEAD"]);

    // Reset Soft / Mixed / Hard
    reset_to_commit(repo, &main_before_merge, ResetMode::Soft).expect("reset soft");
    assert_eq!(git(repo, &["rev-parse", "HEAD"]), main_before_merge);

    reset_to_commit(repo, &after_revert_sha, ResetMode::Mixed).expect("reset mixed");
    assert_eq!(git(repo, &["rev-parse", "HEAD"]), after_revert_sha);

    reset_to_commit(repo, &main_before_merge, ResetMode::Hard).expect("reset hard");
    assert_eq!(git(repo, &["rev-parse", "HEAD"]), main_before_merge);

    // Reflog Time-Machine: verify HEAD@{n} selectors and recover after_revert_sha via immutable %H
    let reflog = get_reflog(repo, 25).expect("get_reflog");
    assert!(!reflog.is_empty());
    assert!(
        reflog[0].selector.starts_with("HEAD@{"),
        "expected HEAD@{{n}} selector, got {}",
        reflog[0].selector
    );
    let lost_entry = reflog
        .iter()
        .find(|e| e.sha == after_revert_sha)
        .expect("find pre-reset commit in reflog");
    reset_to_commit(repo, &lost_entry.sha, ResetMode::Hard).expect("recover via immutable sha");
    assert_eq!(git(repo, &["rev-parse", "HEAD"]), after_revert_sha);
}
