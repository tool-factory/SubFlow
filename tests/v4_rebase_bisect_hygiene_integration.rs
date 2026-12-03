use std::fs;
use std::path::Path;
use std::process::Command;
use subflow::git::bisect::{
    BisectMark, bisect_mark, bisect_reset, bisect_start, detect_gitlink_culprit,
};
use subflow::git::composer::generate_pr_summary_markdown;
use subflow::git::large_repo::{
    am_patch_file, create_git_bundle, export_format_patch, fetch_git_bundle,
    get_sparse_checkout_status, list_bundle_heads, sparse_checkout_disable,
    sparse_checkout_set_cone, verify_git_bundle,
};
use subflow::git::rebase::{
    RebaseAction, RebaseExecOutcome, build_interactive_rebase_plan,
    execute_interactive_rebase_with_editor,
};
use subflow::git::security::{inspect_git_hooks, toggle_local_hook};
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

fn init_repo(path: &Path) {
    fs::create_dir_all(path).unwrap();
    git(path, &["init", "-b", "main"]);
    git(path, &["config", "user.name", "SubFlow V4 E2E"]);
    git(path, &["config", "user.email", "v4-e2e@subflow.local"]);
    git(path, &["config", "core.autocrlf", "false"]);
    git(path, &["config", "commit.gpgsign", "false"]);
    git(path, &["config", "protocol.file.allow", "always"]);
}

#[test]
fn test_v4_non_tty_interactive_rebase_reorder_squash_reword_and_update_refs() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("rebase-repo");
    init_repo(&repo);

    // Base commit on main
    fs::write(repo.join("base.txt"), "base\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "chore: base"]);
    let base_sha = git(&repo, &["rev-parse", "HEAD"]);

    // Stacked branch stack-1 on commit 1
    git(&repo, &["checkout", "-b", "stack-1"]);
    fs::write(repo.join("a.txt"), "alpha\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "feat: alpha"]);

    // Stacked branch stack-2 on commits 2 & 3 (commit 3 will be squashed into commit 2, and commit 4 reordered)
    git(&repo, &["checkout", "-b", "stack-2"]);
    fs::write(repo.join("b.txt"), "beta-1\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "feat: beta part 1"]);

    fs::write(repo.join("b.txt"), "beta-1\nbeta-2\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "feat: beta part 2"]);

    fs::write(repo.join("c.txt"), "gamma\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "feat: gamma"]);

    let old_stack1_sha = git(&repo, &["rev-parse", "stack-1"]);

    let mut plan = build_interactive_rebase_plan(&repo, Some(&base_sha))
        .expect("build_interactive_rebase_plan");
    assert_eq!(plan.items.len(), 4);
    assert!(
        plan.stacked_branches.iter().any(|b| b.name == "stack-1"),
        "expected stack-1 in stacked_branches: {:?}",
        plan.stacked_branches
    );

    // Reword commit 0 (`feat: alpha` -> `feat(core): alpha reworded`)
    plan.items[0].action = RebaseAction::Reword;
    plan.items[0].edited_message = Some("feat(core): alpha reworded".into());

    // Squash commit 2 (`beta part 2`) into commit 1 (`beta part 1`) with custom message
    plan.items[2].action = RebaseAction::Squash;
    plan.items[2].edited_message = Some("feat(core): beta combined".into());

    // Reorder commit 3 (`gamma`) before commit 1 (`beta part 1`) -> order: [alpha, gamma, beta1, squash(beta2)]
    let gamma = plan.items.remove(3);
    plan.items.insert(1, gamma);

    plan.update_refs = true;
    plan.autostash = false;

    let bin_path = Path::new(env!("CARGO_BIN_EXE_subflow"));
    let outcome = execute_interactive_rebase_with_editor(&repo, &plan, Some(bin_path))
        .expect("execute_interactive_rebase_with_editor");
    assert_eq!(outcome, RebaseExecOutcome::Completed);

    // Verify commit history: base -> alpha reworded -> gamma -> beta combined
    let subjects: Vec<String> = git(
        &repo,
        &[
            "log",
            "--reverse",
            "--format=%s",
            &format!("{base_sha}..HEAD"),
        ],
    )
    .lines()
    .map(ToOwned::to_owned)
    .collect();
    assert_eq!(
        subjects,
        vec![
            "feat(core): alpha reworded",
            "feat: gamma",
            "feat(core): beta combined",
        ]
    );

    // Verify `--update-refs` moved `stack-1` to the newly rewritten `alpha reworded` SHA!
    let new_stack1_sha = git(&repo, &["rev-parse", "stack-1"]);
    assert_ne!(
        new_stack1_sha, old_stack1_sha,
        "stack-1 must be rewritten by --update-refs"
    );
    assert_eq!(
        git(&repo, &["log", "-1", "--format=%s", "stack-1"]),
        "feat(core): alpha reworded"
    );
}

#[test]
fn test_v4_bisect_with_gitlink_culprit_detection() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();

    let sub_bare = root.join("sub.git");
    fs::create_dir_all(&sub_bare).unwrap();
    git(&sub_bare, &["init", "--bare", "-b", "main"]);

    let sub_seed = root.join("sub_seed");
    init_repo(&sub_seed);
    let url = sub_bare.to_string_lossy().replace('\\', "/");
    git(&sub_seed, &["remote", "add", "origin", &url]);

    fs::write(sub_seed.join("ver.txt"), "good\n").unwrap();
    git(&sub_seed, &["add", "."]);
    git(&sub_seed, &["commit", "-m", "sub good"]);
    let sub_good_sha = git(&sub_seed, &["rev-parse", "HEAD"]);
    git(&sub_seed, &["push", "-u", "origin", "main"]);

    fs::write(sub_seed.join("ver.txt"), "bad\n").unwrap();
    git(&sub_seed, &["add", "."]);
    git(&sub_seed, &["commit", "-m", "sub bad"]);
    let sub_bad_sha = git(&sub_seed, &["rev-parse", "HEAD"]);
    git(&sub_seed, &["push", "origin", "main"]);

    let repo = root.join("super");
    init_repo(&repo);
    git(
        &repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            &url,
            "libs/sub",
        ],
    );
    git(&repo.join("libs/sub"), &["checkout", &sub_good_sha]);
    git(&repo, &["add", "libs/sub"]);
    git(&repo, &["commit", "-m", "good baseline"]);
    let good_root_sha = git(&repo, &["rev-parse", "HEAD"]);

    // Commit 2: harmless root change (still good)
    fs::write(repo.join("note.txt"), "ok\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "docs: add note"]);

    // Commit 3: bump submodule pointer to sub_bad_sha (THE CULPRIT!)
    git(&repo.join("libs/sub"), &["checkout", &sub_bad_sha]);
    git(&repo, &["add", "libs/sub"]);
    git(&repo, &["commit", "-m", "chore: bump libs/sub"]);
    let culprit_root_sha = git(&repo, &["rev-parse", "HEAD"]);

    // Commit 4: another root commit after regression (still bad)
    fs::write(repo.join("note.txt"), "ok 2\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "docs: update note"]);
    let bad_root_sha = git(&repo, &["rev-parse", "HEAD"]);

    // Drive bisect step-by-step
    let mut status =
        bisect_start(&repo, &bad_root_sha, &good_root_sha, false).expect("bisect_start");
    assert!(status.active);

    let mut steps = 0;
    while status.culprit_sha.is_none() && steps < 8 {
        steps += 1;
        let cur_gitlink = git(&repo, &["rev-parse", "HEAD:libs/sub"]);
        let mark = if cur_gitlink == sub_bad_sha {
            BisectMark::Bad
        } else {
            BisectMark::Good
        };
        status = bisect_mark(&repo, mark, false).expect("bisect_mark");
    }

    assert_eq!(
        status.culprit_sha.as_deref(),
        Some(culprit_root_sha.as_str())
    );
    let bump = status
        .culprit_submodule_bump
        .clone()
        .or_else(|| detect_gitlink_culprit(&repo, &culprit_root_sha));
    assert_eq!(
        bump,
        Some(("libs/sub".into(), sub_good_sha, sub_bad_sha)),
        "expected gitlink culprit bump detection"
    );

    bisect_reset(&repo).expect("bisect_reset");
    assert_eq!(git(&repo, &["symbolic-ref", "--short", "HEAD"]), "main");
}

#[test]
fn test_v4_sparse_cone_patch_am_bundle_hooks_and_pr_summary() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();

    let repo = root.join("src-repo");
    init_repo(&repo);
    fs::create_dir_all(repo.join("app")).unwrap();
    fs::create_dir_all(repo.join("docs")).unwrap();
    fs::write(repo.join("app/main.rs"), "fn main() {}\n").unwrap();
    fs::write(repo.join("docs/guide.md"), "# Guide\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "chore: initial"]);
    let base_sha = git(&repo, &["rev-parse", "HEAD"]);

    fs::write(
        repo.join("app/main.rs"),
        "fn main() { println!(\"hi\"); }\n",
    )
    .unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "feat(app): greet user"]);
    let feat_sha = git(&repo, &["rev-parse", "HEAD"]);

    fs::write(repo.join("docs/guide.md"), "# Guide\n\nUpdated.\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "fix(docs): clarify guide"]);

    // 1. Sparse-checkout cone mode & disable
    sparse_checkout_set_cone(&repo, &["app".into()]).expect("sparse set cone");
    let sp = get_sparse_checkout_status(&repo).expect("sparse status");
    assert!(sp.enabled && sp.cone_mode);
    assert!(repo.join("app/main.rs").exists());
    assert!(!repo.join("docs/guide.md").exists());

    sparse_checkout_disable(&repo).expect("sparse disable");
    let sp_off = get_sparse_checkout_status(&repo).expect("sparse status off");
    assert!(!sp_off.enabled);
    assert!(repo.join("docs/guide.md").exists());

    // 2. format-patch (single SHA + range) -> am_patch_file on second repo
    let single_patch = root.join("single.patch");
    export_format_patch(&repo, &feat_sha, &single_patch).expect("export single patch");
    assert!(
        fs::read_to_string(&single_patch)
            .unwrap()
            .contains("feat(app): greet user")
    );

    let range_patch = root.join("range.patch");
    export_format_patch(&repo, &format!("{base_sha}..HEAD"), &range_patch)
        .expect("export range patch");

    // 3. Git bundle create -> list_heads -> verify -> fetch into clean repo
    let bundle_path = root.join("export.bundle");
    create_git_bundle(&repo, "main", &bundle_path).expect("create_git_bundle");

    let receiver = root.join("receiver");
    init_repo(&receiver);
    let heads = list_bundle_heads(&receiver, &bundle_path).expect("list_bundle_heads");
    assert!(!heads.is_empty());
    verify_git_bundle(&receiver, &bundle_path).expect("verify_git_bundle");
    fetch_git_bundle(
        &receiver,
        &bundle_path,
        "refs/heads/main:refs/heads/imported",
    )
    .expect("fetch_git_bundle");
    git(&receiver, &["checkout", "-B", "base-branch", &base_sha]);

    // Apply range patch cleanly via `git am --3way`
    am_patch_file(&receiver, &range_patch, true).expect("am_patch_file");
    assert_eq!(
        git(&receiver, &["log", "-1", "--format=%s"]),
        "fix(docs): clarify guide"
    );

    // 4. Hooks inspector & local toggle
    let hooks_dir = repo.join(".git/hooks");
    fs::create_dir_all(&hooks_dir).unwrap();
    fs::write(hooks_dir.join("pre-commit"), "#!/bin/sh\nexit 0\n").unwrap();
    let inv = inspect_git_hooks(&repo).expect("inspect_git_hooks");
    let pre = inv
        .entries
        .iter()
        .find(|e| e.name == "pre-commit")
        .expect("pre-commit hook found");
    assert!(pre.enabled);
    toggle_local_hook(pre, false).expect("disable hook");
    let inv2 = inspect_git_hooks(&repo).expect("inspect_git_hooks 2");
    assert!(
        !inv2
            .entries
            .iter()
            .find(|e| e.name == "pre-commit")
            .unwrap()
            .enabled
    );

    // 5. Deterministic PR summary Markdown
    let md = generate_pr_summary_markdown(&repo, &base_sha, "HEAD")
        .expect("generate_pr_summary_markdown");
    assert!(md.contains("### Features"));
    assert!(md.contains("feat(app): greet user"));
    assert!(md.contains("### Bug Fixes"));
    assert!(md.contains("fix(docs): clarify guide"));
}
