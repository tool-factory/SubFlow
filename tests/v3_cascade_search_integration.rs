use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use subflow::git::cascade::{
    CascadeOptions, build_cascade_plan, collect_release_matrix,
    diff_submodule_pointers_between_refs, execute_bottom_up_cascade,
};
use subflow::git::fleet::{execute_fleet_pin_ref, execute_fleet_tag};
use subflow::git::search::{SearchOptions, search_across_targets};
use subflow::git::submodule::discover_repo;
use subflow::runner::ForeachTarget;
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

fn init_bare(path: &Path) {
    fs::create_dir_all(path).unwrap();
    git(path, &["init", "--bare", "-b", "main"]);
}

fn init_work_repo(path: &Path, remote_bare: &Path) {
    fs::create_dir_all(path).unwrap();
    git(path, &["init", "-b", "main"]);
    git(path, &["config", "user.name", "SubFlow E2E"]);
    git(path, &["config", "user.email", "e2e@subflow.local"]);
    git(path, &["config", "core.autocrlf", "false"]);
    git(path, &["config", "commit.gpgsign", "false"]);
    git(path, &["config", "protocol.file.allow", "always"]);
    let url = remote_bare.to_string_lossy().replace('\\', "/");
    git(path, &["remote", "add", "origin", &url]);
}

#[test]
fn test_bottom_up_atomic_cascade_preflight_and_depth_ordered_push() {
    let tmp = TempDir::new().expect("tempdir");
    let leaf_bare = tmp.path().join("leaf.git");
    let mid_bare = tmp.path().join("mid.git");
    let root_bare = tmp.path().join("root.git");
    init_bare(&leaf_bare);
    init_bare(&mid_bare);
    init_bare(&root_bare);

    // 1. Seed leaf -> push to leaf_bare
    let leaf_seed = tmp.path().join("leaf-seed");
    init_work_repo(&leaf_seed, &leaf_bare);
    fs::write(leaf_seed.join("leaf.txt"), "leaf v1\n").unwrap();
    git(&leaf_seed, &["add", "."]);
    git(&leaf_seed, &["commit", "-m", "leaf v1"]);
    git(&leaf_seed, &["push", "-u", "origin", "main"]);

    // 2. Seed mid with submodule `leaf` -> push to mid_bare
    let mid_seed = tmp.path().join("mid-seed");
    init_work_repo(&mid_seed, &mid_bare);
    fs::write(mid_seed.join("mid.txt"), "mid v1\n").unwrap();
    git(&mid_seed, &["add", "."]);
    git(&mid_seed, &["commit", "-m", "mid v1"]);
    let leaf_url = leaf_bare.to_string_lossy().replace('\\', "/");
    git(
        &mid_seed,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-b",
            "main",
            &leaf_url,
            "leaf",
        ],
    );
    git(&mid_seed, &["commit", "-m", "add leaf submodule"]);
    git(&mid_seed, &["push", "-u", "origin", "main"]);

    // 3. Seed root with submodule `mid` -> push to root_bare
    let root_seed = tmp.path().join("root-seed");
    init_work_repo(&root_seed, &root_bare);
    fs::write(root_seed.join("root.txt"), "root v1\n").unwrap();
    git(&root_seed, &["add", "."]);
    git(&root_seed, &["commit", "-m", "root v1"]);
    let mid_url = mid_bare.to_string_lossy().replace('\\', "/");
    git(
        &root_seed,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-b",
            "main",
            &mid_url,
            "mid",
        ],
    );
    git(&root_seed, &["commit", "-m", "add mid submodule"]);
    git(&root_seed, &["push", "-u", "origin", "main"]);

    // 4. Fresh recursive clone of root_bare to work in (submodules start detached!)
    let work_root = tmp.path().join("work-root");
    let root_url = root_bare.to_string_lossy().replace('\\', "/");
    git(
        tmp.path(),
        &[
            "-c",
            "protocol.file.allow=always",
            "clone",
            "--recurse-submodules",
            &root_url,
            work_root.to_str().unwrap(),
        ],
    );
    for dir in [
        work_root.clone(),
        work_root.join("mid"),
        work_root.join("mid/leaf"),
    ] {
        git(&dir, &["config", "user.name", "SubFlow E2E"]);
        git(&dir, &["config", "user.email", "e2e@subflow.local"]);
        git(&dir, &["config", "core.autocrlf", "false"]);
        git(&dir, &["config", "commit.gpgsign", "false"]);
    }

    // Preflight MUST catch detached HEAD blockers on mid and mid/leaf
    let snap_detached = discover_repo(&work_root).expect("discover detached");
    let preflight_blocked = build_cascade_plan(&snap_detached, None);
    assert!(
        !preflight_blocked.blockers.is_empty(),
        "expected detached-HEAD blockers in fresh recursive clone"
    );
    assert_eq!(preflight_blocked.items.len(), 3);
    assert_eq!(preflight_blocked.items[0].depth, 2);
    assert_eq!(preflight_blocked.items[1].depth, 1);
    assert_eq!(preflight_blocked.items[2].depth, 0);

    // Attach branches on mid and mid/leaf, then edit mid/leaf!
    git(&work_root.join("mid"), &["checkout", "main"]);
    git(&work_root.join("mid/leaf"), &["checkout", "main"]);
    fs::write(
        work_root.join("mid/leaf/leaf.txt"),
        "leaf v2 from cascade\n",
    )
    .unwrap();

    let snap_ready = discover_repo(&work_root).expect("discover ready");
    let preflight = build_cascade_plan(&snap_ready, None);
    assert!(
        preflight.blockers_for(true).is_empty(),
        "expected zero blockers after attaching branches, got: {:?}",
        preflight.blockers_for(true)
    );

    // Execute Bottom-Up Atomic Cascade (`mid/leaf` -> `mid` -> `.`)
    let opts = CascadeOptions {
        auto_commit_dirty: true,
        dirty_commit_message: "feat: leaf v2".into(),
        commit_parent_pointers: true,
        pointer_commit_message: None,
        push_each: true,
        dry_run: false,
    };
    let cancel = AtomicBool::new(false);
    let mut visited_depths = Vec::new();
    let outcomes = execute_bottom_up_cascade(&preflight, &opts, &cancel, |step| {
        visited_depths.push((step.id.clone(), step.depth, step.success));
    });
    assert_eq!(outcomes.len(), 3);
    assert!(
        outcomes.iter().all(|o| o.success),
        "all cascade steps must succeed: {outcomes:?}"
    );
    assert_eq!(visited_depths[0].1, 2);
    assert_eq!(visited_depths[1].1, 1);
    assert_eq!(visited_depths[2].1, 0);

    let expected_leaf_sha = git(&work_root.join("mid/leaf"), &["rev-parse", "HEAD"]);

    // Verify a brand-new recursive clone from root_bare checks out the EXACT new leaf commit!
    let verify_clone = tmp.path().join("verify-clone");
    git(
        tmp.path(),
        &[
            "-c",
            "protocol.file.allow=always",
            "clone",
            "--recurse-submodules",
            &root_url,
            verify_clone.to_str().unwrap(),
        ],
    );
    let cloned_leaf_sha = git(&verify_clone.join("mid/leaf"), &["rev-parse", "HEAD"]);
    assert_eq!(cloned_leaf_sha, expected_leaf_sha);
    assert_eq!(
        fs::read_to_string(verify_clone.join("mid/leaf/leaf.txt"))
            .unwrap()
            .trim(),
        "leaf v2 from cascade"
    );
}

#[test]
fn test_release_matrix_bulk_tag_pin_pointer_diff_and_fleet_git_grep() {
    let tmp = TempDir::new().expect("tempdir");
    let sub_origin = tmp.path().join("core-origin");
    let uninit_origin = tmp.path().join("uninit-origin");
    let root = tmp.path().join("fleet-root");
    for p in [&sub_origin, &uninit_origin, &root] {
        fs::create_dir_all(p).unwrap();
        git(p, &["init", "-b", "main"]);
        git(p, &["config", "user.name", "SubFlow E2E"]);
        git(p, &["config", "user.email", "e2e@subflow.local"]);
        git(p, &["config", "core.autocrlf", "false"]);
        git(p, &["config", "commit.gpgsign", "false"]);
        git(p, &["config", "protocol.file.allow", "always"]);
    }

    fs::write(
        sub_origin.join("engine.rs"),
        "pub const FLAG: &str = \"--magic-flag\";\n",
    )
    .unwrap();
    git(&sub_origin, &["add", "."]);
    git(&sub_origin, &["commit", "-m", "core c1"]);
    let core_c1 = git(&sub_origin, &["rev-parse", "HEAD"]);
    git(&sub_origin, &["tag", "v1.0.0"]);

    fs::write(
        sub_origin.join("engine.rs"),
        "pub const FLAG: &str = \"--magic-flag\";\npub fn v2() {}\n",
    )
    .unwrap();
    git(&sub_origin, &["add", "."]);
    git(&sub_origin, &["commit", "-m", "core c2"]);
    let core_c2 = git(&sub_origin, &["rev-parse", "HEAD"]);

    // Create a diverged branch commit on core-origin for `...` pointer diff
    git(&sub_origin, &["checkout", "-b", "alt", &core_c1]);
    fs::write(sub_origin.join("alt.rs"), "pub fn alt() {}\n").unwrap();
    git(&sub_origin, &["add", "."]);
    git(&sub_origin, &["commit", "-m", "core alt diverged"]);
    let core_alt = git(&sub_origin, &["rev-parse", "HEAD"]);
    git(&sub_origin, &["checkout", "main"]);

    fs::write(uninit_origin.join("secret.txt"), "--magic-flag\n").unwrap();
    git(&uninit_origin, &["add", "."]);
    git(&uninit_origin, &["commit", "-m", "uninit c1"]);

    fs::write(root.join("README.md"), "Look for --magic-flag here.\n").unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-m", "root init"]);

    let core_url = sub_origin.to_string_lossy().replace('\\', "/");
    let uninit_url = uninit_origin.to_string_lossy().replace('\\', "/");
    git(
        &root,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            &core_url,
            "libs/core",
        ],
    );
    git(
        &root,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            &uninit_url,
            "libs/uninit",
        ],
    );
    let core_dir = root.join("libs/core");
    git(&core_dir, &["checkout", &core_c1]);
    git(&root, &["add", "libs/core", "libs/uninit"]);
    git(&root, &["commit", "-m", "pin core at c1"]);
    let root_at_c1 = git(&root, &["rev-parse", "HEAD"]);

    // Fast-forward pointer to core_c2 -> commit
    git(&core_dir, &["checkout", &core_c2]);
    git(&root, &["add", "libs/core"]);
    git(&root, &["commit", "-m", "bump core to c2"]);
    let root_at_c2 = git(&root, &["rev-parse", "HEAD"]);

    // Diverged pointer to core_alt -> commit
    git(&core_dir, &["fetch", "origin", "alt"]);
    git(&core_dir, &["checkout", &core_alt]);
    git(&root, &["add", "libs/core"]);
    git(&root, &["commit", "-m", "switch core to alt"]);
    let root_at_alt = git(&root, &["rev-parse", "HEAD"]);

    // Deinit libs/uninit so we verify uninit submodule skipping in matrix & grep
    git(&root, &["submodule", "deinit", "-f", "libs/uninit"]);
    // Put core back on main (core_c2)
    git(&core_dir, &["checkout", "main"]);

    // 1. Release Matrix (reads nearest tag for initialized submodules, skips describe on uninitialized)
    let snap = discover_repo(&root).expect("discover fleet-root");
    let matrix = collect_release_matrix(&snap);
    assert_eq!(matrix.len(), 2);
    let core_row = matrix
        .iter()
        .find(|r| r.id == "libs/core")
        .expect("core row");
    assert!(
        core_row
            .nearest_tag
            .as_deref()
            .unwrap_or("")
            .starts_with("v1.0.0")
    );
    let uninit_row = matrix
        .iter()
        .find(|r| r.id == "libs/uninit")
        .expect("uninit row");
    assert!(uninit_row.nearest_tag.is_none());

    // 2. Bulk Fleet Tag & Bulk Fleet Pin
    let sub_targets: Vec<ForeachTarget> = snap
        .flat_submodules
        .iter()
        .filter(|n| n.id == "libs/core")
        .map(|n| ForeachTarget::from_submodule(&snap.root_path, n))
        .collect();
    let tag_results = execute_fleet_tag(&sub_targets, "v2.0.0", Some("Release 2.0"), None);
    assert_eq!(tag_results.len(), 1);
    assert!(tag_results[0].success, "tag failed: {:?}", tag_results);

    let pin_results = execute_fleet_pin_ref(&sub_targets, "v1.0.0");
    assert_eq!(pin_results.len(), 1);
    assert!(pin_results[0].success, "pin failed: {:?}", pin_results);
    assert_eq!(git(&core_dir, &["rev-parse", "HEAD"]), core_c1);

    // 3. Pointer Diff between refs: FF (`..`) and diverged (`...`)
    let ff_diffs = diff_submodule_pointers_between_refs(&root, &root_at_c1, &root_at_c2)
        .expect("ff pointer diff");
    assert_eq!(ff_diffs.len(), 1);
    assert_eq!(ff_diffs[0].submodule_path, "libs/core");
    assert!(!ff_diffs[0].is_rewind);
    assert!(!ff_diffs[0].commits.is_empty());

    let div_diffs = diff_submodule_pointers_between_refs(&root, &root_at_c2, &root_at_alt)
        .expect("diverged pointer diff");
    assert_eq!(div_diffs.len(), 1);
    assert_eq!(div_diffs[0].submodule_path, "libs/core");
    assert!(!div_diffs[0].commits.is_empty());

    // 4. Fleet git grep: leading-dash pattern (`-e`), 3-NUL parsing, uninit skip, exit-1 no-match, cancel
    let mut all_targets = vec![ForeachTarget::from_root(
        &snap.root_path,
        &snap.repo_name,
        &snap.head_sha,
    )];
    for node in &snap.flat_submodules {
        all_targets.push(ForeachTarget::from_submodule(&snap.root_path, node));
    }

    let res = search_across_targets(
        &all_targets,
        &SearchOptions {
            query: "--magic-flag".into(),
            case_insensitive: false,
            regex: false,
            max_matches_per_repo: 50,
        },
        Arc::new(AtomicBool::new(false)),
    );
    assert!(
        res.errors.is_empty(),
        "unexpected search errors: {:?}",
        res.errors
    );
    assert!(
        res.hits
            .iter()
            .any(|h| h.target_id == "." && h.file_path == "README.md")
    );
    assert!(
        res.hits
            .iter()
            .any(|h| h.target_id == "libs/core" && h.file_path == "engine.rs")
    );
    assert!(
        !res.hits.iter().any(|h| h.target_id == "libs/uninit"),
        "uninitialized submodule must be skipped"
    );

    // Exit-code 1 (no matches) must NOT report an error
    let empty_res = search_across_targets(
        &all_targets,
        &SearchOptions {
            query: "DEFINITELY_NOT_FOUND_XYZ_987".into(),
            case_insensitive: false,
            regex: false,
            max_matches_per_repo: 50,
        },
        Arc::new(AtomicBool::new(false)),
    );
    assert!(empty_res.hits.is_empty());
    assert!(empty_res.errors.is_empty());

    // Pre-cancelled search returns cancelled=true with 0 hits
    let cancel_res = search_across_targets(
        &all_targets,
        &SearchOptions {
            query: "--magic-flag".into(),
            ..Default::default()
        },
        Arc::new(AtomicBool::new(true)),
    );
    assert!(cancel_res.cancelled);
    assert!(cancel_res.hits.is_empty());
}
