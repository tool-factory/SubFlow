use crate::git::GitError;
use crate::git::cmd::{
    run_git_checked, run_git_readonly, run_git_readonly_checked, validate_ref_arg,
};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PullStrategy {
    FastForwardOnly,
    Rebase,
    Merge,
}

impl PullStrategy {
    pub fn label(self) -> &'static str {
        match self {
            PullStrategy::FastForwardOnly => "Fast-forward only",
            PullStrategy::Rebase => "Rebase",
            PullStrategy::Merge => "Merge (--no-rebase)",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteInfo {
    pub name: String,
    pub fetch_url: String,
    pub push_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagInfo {
    pub name: String,
    pub short_sha: String,
    pub subject: String,
}

pub fn fetch_repo(repo: &Path, prune: bool) -> Result<String, GitError> {
    let mut args = vec!["fetch", "--all"];
    if prune {
        args.push("--prune");
    }
    run_git_checked(repo, args)
}

pub fn pull_repo(repo: &Path, strategy: PullStrategy) -> Result<String, GitError> {
    let flag = match strategy {
        PullStrategy::FastForwardOnly => "--ff-only",
        PullStrategy::Rebase => "--rebase",
        PullStrategy::Merge => "--no-rebase",
    };
    run_git_checked(repo, ["pull", flag])
}

pub fn push_repo(
    repo: &Path,
    set_upstream_if_missing: bool,
    force_with_lease: bool,
) -> Result<String, GitError> {
    push_repo_checked_submodules(repo, set_upstream_if_missing, force_with_lease, false)
}

pub fn push_repo_checked_submodules(
    repo: &Path,
    set_upstream_if_missing: bool,
    force_with_lease: bool,
    check_submodules: bool,
) -> Result<String, GitError> {
    let has_upstream = run_git_readonly(
        repo,
        ["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
    )
    .is_ok_and(|o| o.success() && !o.stdout.trim().is_empty());

    if has_upstream || !set_upstream_if_missing {
        let mut args = vec!["push"];
        if force_with_lease {
            args.push("--force-with-lease");
        }
        if check_submodules {
            args.push("--recurse-submodules=check");
        }
        return run_git_checked(repo, args);
    }

    // No upstream configured: resolve current branch & remote cleanly
    let branch_out = run_git_readonly(repo, ["symbolic-ref", "--short", "HEAD"])?;
    if !branch_out.success() || branch_out.stdout.trim().is_empty() {
        return Err(GitError::InvalidCommand(
            "Cannot auto-set upstream on a detached HEAD. Checkout a branch first.".into(),
        ));
    }
    let branch = validate_ref_arg(branch_out.stdout.trim(), "Current branch")?.to_string();

    let remotes = list_remotes(repo)?;
    let remote = remotes
        .iter()
        .find(|r| r.name == "origin")
        .or_else(|| remotes.first())
        .map(|r| r.name.clone())
        .ok_or_else(|| {
            GitError::InvalidCommand("No Git remote configured in this repository.".into())
        })?;
    let valid_remote = validate_ref_arg(&remote, "Remote name")?.to_string();

    let mut args: Vec<String> = vec!["push".into(), "-u".into()];
    if force_with_lease {
        args.push("--force-with-lease".into());
    }
    if check_submodules {
        args.push("--recurse-submodules=check".into());
    }
    args.push("--".into());
    args.push(valid_remote);
    args.push(format!("refs/heads/{branch}"));
    run_git_checked(repo, &args)
}

pub fn create_branch(
    repo: &Path,
    name: &str,
    start_point: Option<&str>,
    checkout: bool,
) -> Result<String, GitError> {
    let b = validate_ref_arg(name, "Branch name")?;
    let mut args: Vec<&str> = if checkout {
        vec!["checkout", "-b", b]
    } else {
        vec!["branch", b]
    };
    if let Some(sp) = start_point.map(str::trim).filter(|s| !s.is_empty()) {
        let valid_sp = validate_ref_arg(sp, "Start point")?;
        args.push(valid_sp);
    }
    if checkout {
        args.push("--");
    }
    run_git_checked(repo, args)
}

pub fn rename_branch(repo: &Path, old_name: &str, new_name: &str) -> Result<String, GitError> {
    let old = validate_ref_arg(old_name, "Old branch name")?;
    let new = validate_ref_arg(new_name, "New branch name")?;
    run_git_checked(repo, ["branch", "-m", "--", old, new])
}

pub fn delete_branch(repo: &Path, name: &str, force: bool) -> Result<String, GitError> {
    let b = validate_ref_arg(name, "Branch name")?;
    let flag = if force { "-D" } else { "-d" };
    run_git_checked(repo, ["branch", flag, "--", b])
}

pub fn merge_branch(repo: &Path, source_branch: &str) -> Result<String, GitError> {
    let b = validate_ref_arg(source_branch, "Source branch")?;
    run_git_checked(repo, ["merge", "--", b])
}

/// Parse `git remote -v` safely (tab-separated so Windows paths containing spaces work reliably).
pub fn list_remotes(repo: &Path) -> Result<Vec<RemoteInfo>, GitError> {
    let out = run_git_readonly_checked(repo, ["remote", "-v"])?;
    let mut order: Vec<String> = Vec::new();
    let mut map: std::collections::HashMap<String, RemoteInfo> = std::collections::HashMap::new();

    for line in out.lines() {
        let Some((name_raw, rest)) = line.split_once('\t') else {
            continue;
        };
        let name = name_raw.trim().to_string();
        if name.is_empty() {
            continue;
        }
        let rest_trimmed = rest.trim();
        let entry = map.entry(name.clone()).or_insert_with(|| {
            order.push(name.clone());
            RemoteInfo {
                name,
                fetch_url: String::new(),
                push_url: String::new(),
            }
        });

        if let Some(url) = rest_trimmed.strip_suffix(" (fetch)") {
            entry.fetch_url = url.trim().to_string();
        } else if let Some(url) = rest_trimmed.strip_suffix(" (push)") {
            entry.push_url = url.trim().to_string();
        }
    }

    Ok(order.into_iter().filter_map(|k| map.remove(&k)).collect())
}

pub fn add_remote(repo: &Path, name: &str, url: &str) -> Result<(), GitError> {
    let n = validate_ref_arg(name, "Remote name")?;
    let u = url.trim();
    if u.is_empty() {
        return Err(GitError::InvalidCommand(
            "Remote URL cannot be empty".into(),
        ));
    }
    run_git_checked(repo, ["remote", "add", "--", n, u])?;
    Ok(())
}

pub fn set_remote_url(repo: &Path, name: &str, url: &str) -> Result<(), GitError> {
    let n = validate_ref_arg(name, "Remote name")?;
    let u = url.trim();
    if u.is_empty() {
        return Err(GitError::InvalidCommand(
            "Remote URL cannot be empty".into(),
        ));
    }
    run_git_checked(repo, ["remote", "set-url", "--", n, u])?;
    Ok(())
}

pub fn remove_remote(repo: &Path, name: &str) -> Result<(), GitError> {
    let n = validate_ref_arg(name, "Remote name")?;
    run_git_checked(repo, ["remote", "remove", "--", n])?;
    Ok(())
}

pub fn list_tags(repo: &Path) -> Result<Vec<TagInfo>, GitError> {
    let out = run_git_readonly(
        repo,
        [
            "tag",
            "--sort=-creatordate",
            "--format=%(refname:short)\t%(objectname:short)\t%(subject)",
        ],
    )?;
    if !out.success() {
        return Err(GitError::CommandFailed {
            code: out.exit_code,
            stderr: out.stderr,
        });
    }

    let mut tags = Vec::new();
    for line in out.stdout.lines() {
        let mut parts = line.splitn(3, '\t');
        let Some(name) = parts.next().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let short_sha = parts.next().map(str::trim).unwrap_or("").to_string();
        let subject = parts.next().map(str::trim).unwrap_or("").to_string();
        tags.push(TagInfo {
            name: name.to_string(),
            short_sha,
            subject,
        });
    }
    Ok(tags)
}

pub fn create_tag(
    repo: &Path,
    name: &str,
    message: Option<&str>,
    target_ref: Option<&str>,
) -> Result<String, GitError> {
    let n = validate_ref_arg(name, "Tag name")?;
    let mut args: Vec<&str> = vec!["tag"];
    if let Some(msg) = message.map(str::trim).filter(|m| !m.is_empty()) {
        args.push("-a");
        args.push("-m");
        args.push(msg);
    }
    args.push("--");
    args.push(n);
    if let Some(t) = target_ref.map(str::trim).filter(|s| !s.is_empty()) {
        let valid_t = validate_ref_arg(t, "Target ref")?;
        args.push(valid_t);
    }
    run_git_checked(repo, args)
}

pub fn delete_tag(repo: &Path, name: &str) -> Result<(), GitError> {
    let n = validate_ref_arg(name, "Tag name")?;
    run_git_checked(repo, ["tag", "-d", "--", n])?;
    Ok(())
}

pub fn push_tag(repo: &Path, remote: &str, name: &str) -> Result<String, GitError> {
    let r = validate_ref_arg(remote, "Remote name")?;
    let n = validate_ref_arg(name, "Tag name")?;
    let refspec = format!("refs/tags/{n}");
    run_git_checked(repo, ["push", "--", r, &refspec])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn init_local_repo(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        run_git_checked(dir, ["init", "-b", "main"]).unwrap();
        run_git_checked(dir, ["config", "user.name", "SubFlow Test"]).unwrap();
        run_git_checked(dir, ["config", "user.email", "test@subflow.local"]).unwrap();
        run_git_checked(dir, ["config", "commit.gpgsign", "false"]).unwrap();
    }

    #[test]
    fn test_pull_strategy_labels() {
        assert_eq!(PullStrategy::FastForwardOnly.label(), "Fast-forward only");
        assert_eq!(PullStrategy::Rebase.label(), "Rebase");
        assert_eq!(PullStrategy::Merge.label(), "Merge (--no-rebase)");
    }

    #[test]
    fn test_push_detached_head_auto_upstream_error() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("detached");
        init_local_repo(&repo);
        std::fs::write(repo.join("f.txt"), "hello\n").unwrap();
        run_git_checked(&repo, ["add", "-A"]).unwrap();
        run_git_checked(&repo, ["commit", "-m", "init"]).unwrap();
        run_git_checked(&repo, ["checkout", "--detach", "HEAD"]).unwrap();

        let err = push_repo_checked_submodules(&repo, true, false, false)
            .expect_err("detached HEAD auto-upstream must fail");
        match err {
            GitError::InvalidCommand(msg) => {
                assert!(
                    msg.contains("detached HEAD"),
                    "unexpected error message: {msg}"
                );
            }
            other => panic!("expected GitError::InvalidCommand, got {other:?}"),
        }
    }

    #[test]
    fn test_push_no_remote_error() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("no_remote");
        init_local_repo(&repo);
        std::fs::write(repo.join("f.txt"), "hello\n").unwrap();
        run_git_checked(&repo, ["add", "-A"]).unwrap();
        run_git_checked(&repo, ["commit", "-m", "init"]).unwrap();

        let err = push_repo_checked_submodules(&repo, true, false, false)
            .expect_err("push with no remote must fail");
        match err {
            GitError::InvalidCommand(msg) => {
                assert!(
                    msg.contains("No Git remote configured"),
                    "unexpected error message: {msg}"
                );
            }
            other => panic!("expected GitError::InvalidCommand, got {other:?}"),
        }
    }

    #[test]
    fn test_push_repo_checked_submodules_rejects_unpushed_submodule_commit() {
        let tmp = tempfile::tempdir().unwrap();
        let sub_remote = tmp.path().join("sub_remote.git");
        let parent_remote = tmp.path().join("parent_remote.git");
        std::fs::create_dir_all(&sub_remote).unwrap();
        std::fs::create_dir_all(&parent_remote).unwrap();
        run_git_checked(&sub_remote, ["init", "--bare", "-b", "main"]).unwrap();
        run_git_checked(&parent_remote, ["init", "--bare", "-b", "main"]).unwrap();

        // Seed submodule remote with initial commit
        let sub_seed = tmp.path().join("sub_seed");
        init_local_repo(&sub_seed);
        std::fs::write(sub_seed.join("lib.rs"), "pub fn v() -> u32 { 1 }\n").unwrap();
        run_git_checked(&sub_seed, ["add", "-A"]).unwrap();
        run_git_checked(&sub_seed, ["commit", "-m", "sub v1"]).unwrap();
        let sub_remote_url = sub_remote.to_string_lossy().replace('\\', "/");
        add_remote(&sub_seed, "origin", &sub_remote_url).unwrap();
        push_repo(&sub_seed, true, false).unwrap();

        // Create parent repo with submodule and push initial state
        let parent = tmp.path().join("parent");
        init_local_repo(&parent);
        let parent_remote_url = parent_remote.to_string_lossy().replace('\\', "/");
        add_remote(&parent, "origin", &parent_remote_url).unwrap();
        run_git_checked(
            &parent,
            [
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                "--",
                &sub_remote_url,
                "libs/sub",
            ],
        )
        .unwrap();
        run_git_checked(&parent, ["commit", "-m", "add submodule"]).unwrap();
        push_repo(&parent, true, false).unwrap();

        // Commit inside submodule without pushing it, then bump parent pointer
        let sub_in_parent = parent.join("libs/sub");
        run_git_checked(&sub_in_parent, ["config", "user.name", "SubFlow Test"]).unwrap();
        run_git_checked(
            &sub_in_parent,
            ["config", "user.email", "test@subflow.local"],
        )
        .unwrap();
        run_git_checked(&sub_in_parent, ["config", "commit.gpgsign", "false"]).unwrap();
        run_git_checked(&sub_in_parent, ["checkout", "main"]).unwrap();
        std::fs::write(sub_in_parent.join("lib.rs"), "pub fn v() -> u32 { 2 }\n").unwrap();
        run_git_checked(&sub_in_parent, ["add", "-A"]).unwrap();
        run_git_checked(&sub_in_parent, ["commit", "-m", "unpushed sub v2"]).unwrap();

        run_git_checked(&parent, ["add", "--", "libs/sub"]).unwrap();
        run_git_checked(&parent, ["commit", "-m", "bump libs/sub"]).unwrap();

        // check_submodules = true must fail while submodule commit is unpushed
        let err = push_repo_checked_submodules(&parent, true, false, true)
            .expect_err("push with --recurse-submodules=check must fail on unpushed submodule");
        match err {
            GitError::CommandFailed { stderr, .. } => {
                assert!(
                    stderr.contains("libs/sub")
                        && (stderr.contains("not be found on any remote")
                            || stderr.contains("submodule")),
                    "expected submodule check failure message, got: {stderr}"
                );
            }
            other => panic!("expected GitError::CommandFailed, got {other:?}"),
        }

        // Once the submodule commit is pushed, parent checked push succeeds
        push_repo(&sub_in_parent, true, false).unwrap();
        push_repo_checked_submodules(&parent, true, false, true)
            .expect("checked parent push should succeed after submodule is pushed");
    }
}
