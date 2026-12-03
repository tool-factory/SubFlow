use crate::git::GitError;
use crate::git::cmd::{
    run_git_checked, run_git_readonly, run_git_readonly_checked, run_git_with_env_raw,
    validate_ref_arg, validate_relative_subpath,
};
use std::path::Path;

// ── Sparse-Checkout (Cone Mode) ───────────────────────────────────────────────

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SparseCheckoutStatus {
    pub enabled: bool,
    pub cone_mode: bool,
    pub patterns: Vec<String>,
}

pub fn get_sparse_checkout_status(repo: &Path) -> Result<SparseCheckoutStatus, GitError> {
    let enabled = run_git_with_env_raw(
        repo,
        ["config", "--bool", "--get", "core.sparseCheckout"],
        &[("GIT_OPTIONAL_LOCKS", "0")],
    )?
    .stdout;
    let enabled = String::from_utf8_lossy(&enabled).trim() == "true";

    let cone_out = run_git_with_env_raw(
        repo,
        ["config", "--bool", "--get", "core.sparseCheckoutCone"],
        &[("GIT_OPTIONAL_LOCKS", "0")],
    )?;
    let cone_mode = String::from_utf8_lossy(&cone_out.stdout).trim() == "true";

    let patterns = if enabled {
        run_git_readonly(repo, ["sparse-checkout", "list"])
            .ok()
            .filter(|o| o.success())
            .map(|o| {
                o.stdout
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(ToOwned::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    Ok(SparseCheckoutStatus {
        enabled,
        cone_mode,
        patterns,
    })
}

/// List immediate child directories under `prefix` (empty for root) in `HEAD` using `git ls-tree -d -z`.
pub fn list_tree_directories(repo: &Path, prefix: Option<&str>) -> Result<Vec<String>, GitError> {
    let mut args: Vec<String> = vec![
        "ls-tree".into(),
        "-d".into(),
        "--name-only".into(),
        "-z".into(),
        "HEAD".into(),
    ];
    if let Some(p) = prefix.map(str::trim).filter(|s| !s.is_empty()) {
        let clean = validate_relative_subpath(p, "Tree prefix")?;
        args.push("--".into());
        args.push(format!("{clean}/"));
    }
    let out = run_git_readonly_checked(repo, args)?;
    let mut dirs: Vec<String> = out
        .split('\0')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    dirs.sort();
    Ok(dirs)
}

pub fn sparse_checkout_set_cone(repo: &Path, dirs: &[String]) -> Result<String, GitError> {
    let mut clean_dirs = Vec::with_capacity(dirs.len());
    for d in dirs {
        let trimmed = d.trim();
        if !trimmed.is_empty() {
            clean_dirs.push(validate_relative_subpath(trimmed, "Sparse directory")?);
        }
    }
    let mut args: Vec<String> = vec![
        "sparse-checkout".into(),
        "set".into(),
        "--cone".into(),
        "--".into(),
    ];
    args.extend(clean_dirs);
    run_git_checked(repo, args)
}

pub fn sparse_checkout_add(repo: &Path, dir: &str) -> Result<String, GitError> {
    let clean = validate_relative_subpath(dir, "Sparse directory")?;
    run_git_checked(repo, ["sparse-checkout", "add", "--", &clean])
}

pub fn sparse_checkout_disable(repo: &Path) -> Result<String, GitError> {
    run_git_checked(repo, ["sparse-checkout", "disable"])
}

// ── Partial Clone Detection ───────────────────────────────────────────────────

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PartialCloneInfo {
    pub is_partial_clone: bool,
    pub filter: Option<String>,
}

pub fn get_partial_clone_info(repo: &Path) -> Result<PartialCloneInfo, GitError> {
    let promisor_out = run_git_with_env_raw(
        repo,
        ["config", "--bool", "--get", "remote.origin.promisor"],
        &[("GIT_OPTIONAL_LOCKS", "0")],
    )?;
    let is_promisor = promisor_out.status.success()
        && String::from_utf8_lossy(&promisor_out.stdout).trim() == "true";

    let filter_out = run_git_with_env_raw(
        repo,
        ["config", "--get", "remote.origin.partialclonefilter"],
        &[("GIT_OPTIONAL_LOCKS", "0")],
    )?;
    let filter = if filter_out.status.success() {
        let val = String::from_utf8_lossy(&filter_out.stdout)
            .trim()
            .to_string();
        if val.is_empty() { None } else { Some(val) }
    } else {
        None
    };

    Ok(PartialCloneInfo {
        is_partial_clone: is_promisor || filter.is_some(),
        filter,
    })
}

// ── Optional Git LFS ──────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitLfsInfo {
    pub binary_installed: bool,
    pub version: Option<String>,
    pub uses_lfs_attributes: bool,
    pub tracked_files: Vec<String>,
}

pub fn detect_git_lfs(repo: &Path) -> GitLfsInfo {
    let uses_lfs_attributes = std::fs::read_to_string(repo.join(".gitattributes"))
        .map(|s| s.contains("filter=lfs"))
        .unwrap_or(false);

    let (binary_installed, version) = match run_git_readonly(repo, ["lfs", "version"]) {
        Ok(out) if out.success() => {
            let v = out
                .stdout
                .lines()
                .next()
                .unwrap_or_default()
                .trim()
                .to_string();
            (true, if v.is_empty() { None } else { Some(v) })
        }
        _ => (false, None),
    };

    let tracked_files = if binary_installed && uses_lfs_attributes {
        run_git_readonly(repo, ["lfs", "ls-files", "--name-only"])
            .ok()
            .filter(|o| o.success())
            .map(|o| {
                o.stdout
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(ToOwned::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    GitLfsInfo {
        binary_installed,
        version,
        uses_lfs_attributes,
        tracked_files,
    }
}

pub fn run_git_lfs_pull(repo: &Path) -> Result<String, GitError> {
    run_git_checked(repo, ["lfs", "pull"])
}

pub fn run_git_lfs_prune(repo: &Path) -> Result<String, GitError> {
    run_git_checked(repo, ["lfs", "prune"])
}

// ── Patch (.patch) & Git Bundle (.bundle) Workflows ───────────────────────────

/// Export a single commit (`-1`) or revision range (`a..b`) via `git format-patch --stdout` into `out_file`.
pub fn export_format_patch(
    repo: &Path,
    range_or_sha: &str,
    out_file: &Path,
) -> Result<(), GitError> {
    let trimmed = range_or_sha.trim();
    if trimmed.is_empty() {
        return Err(GitError::InvalidCommand(
            "Commit or range cannot be empty.".into(),
        ));
    }
    let valid = validate_ref_arg(trimmed, "Patch target ref/range")?;
    let mut args: Vec<&str> = vec!["format-patch", "--stdout"];
    if !valid.contains("..") {
        args.push("-1");
    }
    args.push(valid);

    let patch_text = run_git_readonly_checked(repo, args)?;
    if patch_text.trim().is_empty() {
        return Err(GitError::InvalidCommand(
            "Selected commit or range produced an empty patch.".into(),
        ));
    }
    if let Some(parent) = out_file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(out_file, patch_text.as_bytes())?;
    Ok(())
}

pub fn apply_patch_file(
    repo: &Path,
    patch_path: &Path,
    three_way: bool,
    check_only: bool,
) -> Result<String, GitError> {
    let mut args: Vec<String> = vec!["apply".into()];
    if three_way {
        args.push("--3way".into());
    }
    if check_only {
        args.push("--check".into());
    }
    args.push("--".into());
    args.push(patch_path.to_string_lossy().into_owned());
    run_git_checked(repo, args)
}

pub fn am_patch_file(repo: &Path, patch_path: &Path, three_way: bool) -> Result<String, GitError> {
    let mut args: Vec<String> = vec!["am".into()];
    if three_way {
        args.push("--3way".into());
    }
    args.push("--".into());
    args.push(patch_path.to_string_lossy().into_owned());
    run_git_checked(repo, args)
}

pub fn am_continue(repo: &Path) -> Result<String, GitError> {
    run_git_checked(repo, ["am", "--continue"])
}

pub fn am_abort(repo: &Path) -> Result<String, GitError> {
    run_git_checked(repo, ["am", "--abort"])
}

pub fn am_skip(repo: &Path) -> Result<String, GitError> {
    run_git_checked(repo, ["am", "--skip"])
}

/// Create an offline Git bundle for `rev_range`, guarding against empty revision ranges first.
pub fn create_git_bundle(
    repo: &Path,
    rev_range: &str,
    out_file: &Path,
) -> Result<String, GitError> {
    let valid = validate_ref_arg(rev_range, "Bundle revision range")?;
    let count_out = run_git_readonly_checked(repo, ["rev-list", "--count", valid])?;
    if count_out.trim().parse::<usize>().unwrap_or(0) == 0 {
        return Err(GitError::InvalidCommand(format!(
            "Revision range '{valid}' contains zero commits; refusing to create empty bundle."
        )));
    }
    if let Some(parent) = out_file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    run_git_checked(
        repo,
        ["bundle", "create", &out_file.to_string_lossy(), valid],
    )
}

pub fn list_bundle_heads(
    repo: &Path,
    bundle_file: &Path,
) -> Result<Vec<(String, String)>, GitError> {
    let out = run_git_readonly_checked(
        repo,
        ["bundle", "list-heads", &bundle_file.to_string_lossy()],
    )?;
    let mut heads = Vec::new();
    for line in out.lines() {
        let mut parts = line.split_whitespace();
        if let (Some(sha), Some(refname)) = (parts.next(), parts.next()) {
            heads.push((sha.to_string(), refname.to_string()));
        }
    }
    Ok(heads)
}

pub fn verify_git_bundle(repo: &Path, bundle_file: &Path) -> Result<String, GitError> {
    run_git_readonly_checked(repo, ["bundle", "verify", &bundle_file.to_string_lossy()])
}

pub fn fetch_git_bundle(
    repo: &Path,
    bundle_file: &Path,
    refspec: &str,
) -> Result<String, GitError> {
    let valid_refspec = validate_ref_arg(refspec, "Bundle fetch refspec")?;
    run_git_checked(
        repo,
        ["fetch", &bundle_file.to_string_lossy(), valid_refspec],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn init_repo_with_commits(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        run_git_checked(dir, ["init", "-b", "main"]).unwrap();
        run_git_checked(dir, ["config", "user.name", "SubFlow"]).unwrap();
        run_git_checked(dir, ["config", "user.email", "t@subflow.local"]).unwrap();
        run_git_checked(dir, ["config", "commit.gpgsign", "false"]).unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::create_dir_all(dir.join("docs")).unwrap();
        std::fs::write(dir.join("src").join("lib.rs"), "pub fn one() {}\n").unwrap();
        std::fs::write(dir.join("docs").join("guide.md"), "# Guide\n").unwrap();
        run_git_checked(dir, ["add", "."]).unwrap();
        run_git_checked(dir, ["commit", "-m", "feat: initial"]).unwrap();
    }

    #[test]
    fn test_sparse_checkout_cone_and_list_tree_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        init_repo_with_commits(&repo);

        let dirs = list_tree_directories(&repo, None).unwrap();
        assert_eq!(dirs, vec!["docs".to_string(), "src".to_string()]);

        sparse_checkout_set_cone(&repo, &["src".to_string()]).unwrap();
        let status = get_sparse_checkout_status(&repo).unwrap();
        assert!(status.enabled);
        assert!(status.cone_mode);
        assert!(repo.join("src").join("lib.rs").exists());
        assert!(!repo.join("docs").join("guide.md").exists());

        sparse_checkout_disable(&repo).unwrap();
        let status2 = get_sparse_checkout_status(&repo).unwrap();
        assert!(!status2.enabled);
        assert!(repo.join("docs").join("guide.md").exists());

        let partial = get_partial_clone_info(&repo).unwrap();
        assert!(!partial.is_partial_clone);
    }

    #[test]
    fn test_format_patch_am_and_bundle_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let src_repo = tmp.path().join("src_repo");
        let dst_repo = tmp.path().join("dst_repo");
        init_repo_with_commits(&src_repo);

        // Initialize dst_repo at identical commit 1 via bundle (avoids MSYS2 sh.exe in `git clone` inside sandbox)
        let init_bundle = tmp.path().join("init.bundle");
        create_git_bundle(&src_repo, "HEAD", &init_bundle).unwrap();
        std::fs::create_dir_all(&dst_repo).unwrap();
        run_git_checked(&dst_repo, ["init", "-b", "main"]).unwrap();
        run_git_checked(&dst_repo, ["config", "user.name", "SubFlow"]).unwrap();
        run_git_checked(&dst_repo, ["config", "user.email", "t@subflow.local"]).unwrap();
        run_git_checked(&dst_repo, ["config", "commit.gpgsign", "false"]).unwrap();
        fetch_git_bundle(&dst_repo, &init_bundle, "HEAD:refs/heads/imported").unwrap();
        run_git_checked(&dst_repo, ["checkout", "-B", "main", "refs/heads/imported"]).unwrap();

        // Add commit 2 in src_repo
        std::fs::write(src_repo.join("src").join("lib.rs"), "pub fn two() {}\n").unwrap();
        run_git_checked(&src_repo, ["add", "."]).unwrap();
        run_git_checked(&src_repo, ["commit", "-m", "feat: two"]).unwrap();
        let head2 = run_git_readonly_checked(&src_repo, ["rev-parse", "HEAD"])
            .unwrap()
            .trim()
            .to_string();

        // Single-SHA export_format_patch + am_patch_file
        let patch_file = tmp.path().join("two.patch");
        export_format_patch(&src_repo, &head2, &patch_file).unwrap();
        assert!(patch_file.exists());
        am_patch_file(&dst_repo, &patch_file, true).unwrap();
        assert_eq!(
            std::fs::read_to_string(dst_repo.join("src").join("lib.rs"))
                .unwrap()
                .trim(),
            "pub fn two() {}"
        );

        // Git bundle create + list_heads + verify + fetch
        let bundle_file = tmp.path().join("repo.bundle");
        create_git_bundle(&src_repo, "HEAD", &bundle_file).unwrap();
        let heads = list_bundle_heads(&dst_repo, &bundle_file).unwrap();
        assert!(!heads.is_empty());
        verify_git_bundle(&dst_repo, &bundle_file).unwrap();
        fetch_git_bundle(&dst_repo, &bundle_file, "HEAD:refs/heads/from-bundle").unwrap();
        let fetched_sha =
            run_git_readonly_checked(&dst_repo, ["rev-parse", "refs/heads/from-bundle"])
                .unwrap()
                .trim()
                .to_string();
        assert_eq!(fetched_sha, head2);
    }
}
