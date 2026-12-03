use crate::git::GitError;
use crate::git::cmd::{
    normalize_windows_path, run_git_checked, run_git_readonly, run_git_readonly_checked,
    run_git_with_env_checked, validate_ref_arg,
};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BranchKind {
    Local,
    Remote,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TrackStatus {
    pub ahead: u32,
    pub behind: u32,
    pub gone: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchInfo {
    pub name: String,
    pub full_ref: String,
    pub kind: BranchKind,
    pub remote_name: Option<String>,
    pub is_current: bool,
    pub short_sha: String,
    pub upstream: Option<String>,
    pub track: TrackStatus,
    pub worktree_path: Option<PathBuf>,
    pub relative_date: String,
    pub subject: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RepoOpState {
    pub rebase_in_progress: bool,
    pub merge_in_progress: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActiveGitOp {
    #[default]
    None,
    Rebase,
    Am,
    Merge,
    CherryPick,
    Revert,
    Bisect,
}

impl ActiveGitOp {
    pub fn label(self) -> Option<&'static str> {
        match self {
            ActiveGitOp::None => None,
            ActiveGitOp::Rebase => Some("Rebase"),
            ActiveGitOp::Am => Some("Apply Mailbox (am)"),
            ActiveGitOp::Merge => Some("Merge"),
            ActiveGitOp::CherryPick => Some("Cherry-Pick"),
            ActiveGitOp::Revert => Some("Revert"),
            ActiveGitOp::Bisect => Some("Bisect"),
        }
    }
}

fn validate_branch_name<'a>(raw: &'a str, label: &str) -> Result<&'a str, GitError> {
    let b = validate_ref_arg(raw, label)?;
    if b == "." {
        return Err(GitError::InvalidCommand(format!("{label} cannot be '.'")));
    }
    Ok(b)
}

/// Parse Git `%(upstream:track)` tokens such as `[ahead 2]`, `[behind 3]`,
/// `[ahead 1, behind 4]`, `[gone]`, or `[ahead 2, gone]`.
pub fn parse_track_status(raw: &str) -> TrackStatus {
    let trimmed = raw.trim();
    let inner = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed);

    let mut status = TrackStatus::default();
    if inner.is_empty() {
        return status;
    }

    for part in inner.split(',') {
        let p = part.trim();
        if let Some(n) = p.strip_prefix("ahead ") {
            if let Ok(v) = n.trim().parse::<u32>() {
                status.ahead = v;
            }
        } else if let Some(n) = p.strip_prefix("behind ") {
            if let Ok(v) = n.trim().parse::<u32>() {
                status.behind = v;
            }
        } else if p == "gone" {
            status.gone = true;
        }
    }
    status
}

/// Parse `\x1f`-delimited `git for-each-ref` output for `refs/heads` and `refs/remotes`.
pub fn parse_for_each_ref_output(stdout: &str) -> Vec<BranchInfo> {
    let mut branches = Vec::new();
    for line in stdout.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let cols: Vec<&str> = line.split('\x1f').collect();
        if cols.len() < 10 {
            continue;
        }

        let head_marker = cols[0].trim();
        let full_ref = cols[1].trim();
        let short_name = cols[2].trim();
        let short_sha = cols[3].trim();
        let upstream_raw = cols[4].trim();
        let track_raw = cols[5].trim();
        let worktree_raw = cols[6].trim();
        let symref_raw = cols[7].trim();
        let rel_date = cols[8].trim();
        let subject = cols[9].trim();

        // Skip symbolic remote HEAD pointers (e.g. refs/remotes/origin/HEAD)
        if !symref_raw.is_empty() || short_name.is_empty() {
            continue;
        }

        let (kind, remote_name) = if full_ref.starts_with("refs/heads/") {
            (BranchKind::Local, None)
        } else if let Some(rest) = full_ref.strip_prefix("refs/remotes/") {
            let remote = rest.split('/').next().unwrap_or("").to_string();
            (
                BranchKind::Remote,
                if remote.is_empty() {
                    None
                } else {
                    Some(remote)
                },
            )
        } else {
            continue;
        };

        let worktree_path = if worktree_raw.is_empty() {
            None
        } else {
            Some(normalize_windows_path(Path::new(worktree_raw)))
        };

        branches.push(BranchInfo {
            name: short_name.to_string(),
            full_ref: full_ref.to_string(),
            kind,
            remote_name,
            is_current: head_marker == "*",
            short_sha: short_sha.to_string(),
            upstream: if upstream_raw.is_empty() {
                None
            } else {
                Some(upstream_raw.to_string())
            },
            track: parse_track_status(track_raw),
            worktree_path,
            relative_date: rel_date.to_string(),
            subject: subject.to_string(),
        });
    }
    branches
}

/// List all local and remote branches with tracking, commit, and worktree ownership metadata.
pub fn list_branches_detailed(repo: &Path) -> Result<Vec<BranchInfo>, GitError> {
    if !repo.join(".git").exists() {
        return Err(GitError::NotARepo(repo.to_path_buf()));
    }
    let fmt = "--format=%(HEAD)%1f%(refname)%1f%(refname:short)%1f%(objectname:short)%1f%(upstream:short)%1f%(upstream:track)%1f%(worktreepath)%1f%(symref)%1f%(committerdate:relative)%1f%(subject)";
    let out = run_git_readonly_checked(
        repo,
        [
            "for-each-ref",
            "--sort=-HEAD",
            "--sort=-committerdate",
            fmt,
            "refs/heads",
            "refs/remotes",
        ],
    )?;
    Ok(parse_for_each_ref_output(&out))
}

fn resolve_git_dir(repo: &Path) -> Option<PathBuf> {
    if !repo.join(".git").exists() {
        return None;
    }
    let out = run_git_readonly(repo, ["rev-parse", "--git-dir"]).ok()?;
    if !out.success() {
        return None;
    }
    let raw = out.stdout.trim();
    if raw.is_empty() {
        return None;
    }
    let git_dir_path = Path::new(raw);
    if git_dir_path.is_absolute() {
        Some(normalize_windows_path(git_dir_path))
    } else {
        Some(normalize_windows_path(&repo.join(git_dir_path)))
    }
}

/// Detect whether a rebase or merge is currently in progress in `repo` (supports linked worktrees).
pub fn detect_repo_op_state(repo: &Path) -> RepoOpState {
    let Some(git_dir) = resolve_git_dir(repo) else {
        return RepoOpState::default();
    };
    RepoOpState {
        rebase_in_progress: git_dir.join("rebase-merge").exists()
            || git_dir.join("rebase-apply").exists(),
        merge_in_progress: git_dir.join("MERGE_HEAD").exists(),
    }
}

/// Detect the active multi-step Git operation in `repo` (supports submodules and linked worktrees).
pub fn detect_active_git_op(repo: &Path) -> ActiveGitOp {
    let Some(git_dir) = resolve_git_dir(repo) else {
        return ActiveGitOp::None;
    };
    let rebase_apply = git_dir.join("rebase-apply");
    if git_dir.join("rebase-merge").exists() || rebase_apply.join("rebasing").exists() {
        ActiveGitOp::Rebase
    } else if rebase_apply.join("applying").exists() {
        ActiveGitOp::Am
    } else if rebase_apply.exists() {
        ActiveGitOp::Rebase
    } else if git_dir.join("MERGE_HEAD").exists() {
        ActiveGitOp::Merge
    } else if git_dir.join("CHERRY_PICK_HEAD").exists() {
        ActiveGitOp::CherryPick
    } else if git_dir.join("REVERT_HEAD").exists() {
        ActiveGitOp::Revert
    } else if git_dir.join("BISECT_LOG").exists() {
        ActiveGitOp::Bisect
    } else {
        ActiveGitOp::None
    }
}

/// Derive a default local branch name from a remote ref like `origin/feature/x` -> `feature/x`.
pub fn default_local_name_for_remote(remote_ref: &str) -> String {
    let trimmed = remote_ref.trim();
    if let Some((_, rest)) = trimmed.split_once('/')
        && !rest.is_empty()
    {
        return rest.to_string();
    }
    trimmed.to_string()
}

/// Checkout a remote branch into a new local tracking branch (`git checkout -b <local> --track <remote> --`).
pub fn checkout_remote_branch(
    repo: &Path,
    remote_ref: &str,
    local_name: Option<&str>,
) -> Result<String, GitError> {
    let remote = validate_branch_name(remote_ref, "Remote branch")?;
    let derived = default_local_name_for_remote(remote);
    let target_local = local_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&derived);
    let local = validate_branch_name(target_local, "Local branch name")?;

    // Check if local branch already exists so we return a clear, actionable message
    let exists = run_git_readonly(
        repo,
        [
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{local}"),
        ],
    )
    .is_ok_and(|o| o.success());
    if exists {
        return Err(GitError::InvalidCommand(format!(
            "Local branch '{local}' already exists. Switch to it directly or create a branch with a different name."
        )));
    }

    run_git_checked(repo, ["checkout", "-b", local, "--track", remote, "--"])
}

/// Rebase the current branch onto `onto`.
pub fn rebase_branch(repo: &Path, onto: &str) -> Result<String, GitError> {
    let target = validate_branch_name(onto, "Target branch")?;
    run_git_checked(repo, ["rebase", "--", target])
}

/// Abort an in-progress rebase and remove any persisted SubFlow rebase message queue.
pub fn abort_rebase(repo: &Path) -> Result<String, GitError> {
    let persisted_queue = crate::git::rebase::persisted_rebase_msg_queue_path(repo);
    let res = run_git_checked(repo, ["rebase", "--abort"]);
    if res.is_ok()
        && let Some(queue_path) = persisted_queue
    {
        let _ = std::fs::remove_file(&queue_path);
        let _ = std::fs::remove_file(queue_path.with_extension("tmp"));
    }
    res
}

/// Continue an in-progress rebase non-interactively (never hangs waiting on an editor,
/// even when the user's environment defines `GIT_EDITOR`).
///
/// If a persisted SubFlow interactive-rebase message queue exists in
/// `<git_dir>/rebase-merge/subflow-msg-queue.json`, wires `GIT_EDITOR` to SubFlow's
/// `--internal-rebase-msg` helper so queued `reword`/`squash` messages after an `edit` or
/// conflict pause are applied automatically.
pub fn continue_rebase(repo: &Path) -> Result<String, GitError> {
    let persisted_queue =
        crate::git::rebase::persisted_rebase_msg_queue_path(repo).filter(|p| p.is_file());

    let res = if let Some(queue_path) = persisted_queue.as_ref()
        && let Ok(exe) = std::env::current_exe()
    {
        let editor_cmd =
            crate::cli::format_sh_editor_command(&exe, crate::cli::FLAG_INTERNAL_REBASE_MSG);
        let queue_path_str = queue_path.to_string_lossy().into_owned();
        run_git_with_env_checked(
            repo,
            ["-c", "core.editor=true", "rebase", "--continue"],
            &[
                ("GIT_EDITOR", editor_cmd.as_str()),
                (
                    crate::cli::ENV_REBASE_MSG_QUEUE_PATH,
                    queue_path_str.as_str(),
                ),
            ],
        )
    } else {
        run_git_with_env_checked(
            repo,
            ["-c", "core.editor=true", "rebase", "--continue"],
            &[("GIT_EDITOR", "true")],
        )
    };

    if let Some(queue_path) = persisted_queue.as_ref() {
        let rebase_still_active = detect_repo_op_state(repo).rebase_in_progress;
        let queue_empty = std::fs::read_to_string(queue_path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
            .is_some_and(|q| q.is_empty());
        if !rebase_still_active || queue_empty {
            let _ = std::fs::remove_file(queue_path);
            let _ = std::fs::remove_file(queue_path.with_extension("tmp"));
        }
    }

    res
}

/// Abort an in-progress merge (`git merge --abort`).
pub fn abort_merge(repo: &Path) -> Result<String, GitError> {
    run_git_checked(repo, ["merge", "--abort"])
}

/// Complete an in-progress merge non-interactively once all conflicts are resolved.
/// Verifies `MERGE_HEAD` exists in the repository's git directory before committing
/// via `git commit --no-edit` (blocks cleanly if unmerged index entries remain).
pub fn continue_merge(repo: &Path) -> Result<String, GitError> {
    let git_dir = resolve_git_dir(repo).ok_or_else(|| GitError::NotARepo(repo.to_path_buf()))?;
    if !git_dir.join("MERGE_HEAD").exists() {
        return Err(GitError::InvalidCommand(
            "No merge is currently in progress (MERGE_HEAD not found).".into(),
        ));
    }
    run_git_checked(repo, ["commit", "--no-edit"])
}

/// Configure or unset a local branch's upstream tracking ref.
pub fn set_branch_upstream(
    repo: &Path,
    branch: &str,
    upstream: Option<&str>,
) -> Result<String, GitError> {
    let b = validate_branch_name(branch, "Branch name")?;
    match upstream.map(str::trim).filter(|s| !s.is_empty()) {
        Some(u) => {
            let valid_u = validate_branch_name(u, "Upstream branch")?;
            let flag = format!("--set-upstream-to={valid_u}");
            run_git_checked(repo, ["branch", &flag, "--", b])
        }
        None => run_git_checked(repo, ["branch", "--unset-upstream", "--", b]),
    }
}

/// Delete a branch on a remote repository via `git push -- <remote> :refs/heads/<branch>`.
pub fn delete_remote_branch(
    repo: &Path,
    remote: &str,
    branch_on_remote: &str,
) -> Result<String, GitError> {
    let r = validate_ref_arg(remote, "Remote name")?;
    let b = validate_branch_name(branch_on_remote, "Remote branch name")?;
    let refspec = format!(":refs/heads/{b}");
    run_git_checked(repo, ["push", "--", r, &refspec])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_track_status_variants() {
        assert_eq!(parse_track_status(""), TrackStatus::default());
        assert_eq!(
            parse_track_status("[ahead 2]"),
            TrackStatus {
                ahead: 2,
                behind: 0,
                gone: false,
            }
        );
        assert_eq!(
            parse_track_status("[behind 5]"),
            TrackStatus {
                ahead: 0,
                behind: 5,
                gone: false,
            }
        );
        assert_eq!(
            parse_track_status("[ahead 3, behind 7]"),
            TrackStatus {
                ahead: 3,
                behind: 7,
                gone: false,
            }
        );
        assert_eq!(
            parse_track_status("[gone]"),
            TrackStatus {
                ahead: 0,
                behind: 0,
                gone: true,
            }
        );
        assert_eq!(
            parse_track_status("[ahead 1, gone]"),
            TrackStatus {
                ahead: 1,
                behind: 0,
                gone: true,
            }
        );
    }

    #[test]
    fn test_parse_for_each_ref_output_skips_symref_and_parses_worktree_path() {
        let sample = concat!(
            "*\x1frefs/heads/main\x1fmain\x1fa1b2c3d\x1forigin/main\x1f[ahead 1, behind 2]\x1fC:/repos/app\x1f\x1f5 minutes ago\x1fInitial commit\n",
            " \x1frefs/heads/feat/wt\x1ffeat/wt\x1f9988776\x1f\x1f\x1fC:/repos/app-wt\x1f\x1f1 hour ago\x1fWorktree feature\n",
            " \x1frefs/remotes/origin/HEAD\x1forigin/HEAD\x1fa1b2c3d\x1f\x1f\x1f\x1frefs/remotes/origin/main\x1f5 minutes ago\x1fInitial commit\n",
            " \x1frefs/remotes/origin/release/v2\x1forigin/release/v2\x1f5544332\x1f\x1f\x1f\x1f\x1f2 days ago\x1fRelease v2\n",
        );

        let parsed = parse_for_each_ref_output(sample);
        assert_eq!(parsed.len(), 3, "origin/HEAD symref must be skipped");

        assert_eq!(parsed[0].name, "main");
        assert_eq!(parsed[0].kind, BranchKind::Local);
        assert!(parsed[0].is_current);
        assert_eq!(parsed[0].upstream.as_deref(), Some("origin/main"));
        assert_eq!(parsed[0].track.ahead, 1);
        assert_eq!(parsed[0].track.behind, 2);
        assert!(parsed[0].worktree_path.is_some());

        assert_eq!(parsed[1].name, "feat/wt");
        assert!(!parsed[1].is_current);
        assert!(parsed[1].worktree_path.is_some());

        assert_eq!(parsed[2].name, "origin/release/v2");
        assert_eq!(parsed[2].kind, BranchKind::Remote);
        assert_eq!(parsed[2].remote_name.as_deref(), Some("origin"));
    }

    #[test]
    fn test_branch_validators_reject_dot_and_leading_dash() {
        assert!(validate_branch_name(".", "Branch").is_err());
        assert!(validate_branch_name("--force", "Branch").is_err());
        assert!(validate_branch_name("   ", "Branch").is_err());
        assert_eq!(
            validate_branch_name("feature/auth", "Branch").unwrap(),
            "feature/auth"
        );
        assert_eq!(
            default_local_name_for_remote("origin/feature/auth"),
            "feature/auth"
        );
    }

    #[test]
    fn test_active_git_op_labels() {
        assert_eq!(ActiveGitOp::None.label(), None);
        assert_eq!(ActiveGitOp::Rebase.label(), Some("Rebase"));
        assert_eq!(ActiveGitOp::Am.label(), Some("Apply Mailbox (am)"));
        assert_eq!(ActiveGitOp::Merge.label(), Some("Merge"));
        assert_eq!(ActiveGitOp::CherryPick.label(), Some("Cherry-Pick"));
        assert_eq!(ActiveGitOp::Revert.label(), Some("Revert"));
        assert_eq!(ActiveGitOp::Bisect.label(), Some("Bisect"));
    }

    #[test]
    fn test_detect_active_git_op_and_merge_abort_continue() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path();

        // Non-repo returns None and rejects continue_merge cleanly
        assert_eq!(detect_active_git_op(repo), ActiveGitOp::None);
        assert!(matches!(continue_merge(repo), Err(GitError::NotARepo(_))));

        run_git_checked(repo, ["init", "-b", "main"]).unwrap();
        run_git_checked(repo, ["config", "user.name", "SubFlow Test"]).unwrap();
        run_git_checked(repo, ["config", "user.email", "test@subflow.local"]).unwrap();
        run_git_checked(repo, ["config", "commit.gpgsign", "false"]).unwrap();
        run_git_checked(repo, ["config", "core.autocrlf", "false"]).unwrap();

        std::fs::write(repo.join("conflict.txt"), "base\n").unwrap();
        run_git_checked(repo, ["add", "--", "conflict.txt"]).unwrap();
        run_git_checked(repo, ["commit", "-m", "base commit"]).unwrap();

        // Clean repo has no active op and continue_merge requires MERGE_HEAD
        assert_eq!(detect_active_git_op(repo), ActiveGitOp::None);
        assert!(matches!(
            continue_merge(repo),
            Err(GitError::InvalidCommand(_))
        ));

        // Verify marker-based detection for Bisect, Revert, CherryPick, Rebase
        let git_dir = repo.join(".git");
        std::fs::write(git_dir.join("BISECT_LOG"), "git bisect start\n").unwrap();
        assert_eq!(detect_active_git_op(repo), ActiveGitOp::Bisect);
        std::fs::remove_file(git_dir.join("BISECT_LOG")).unwrap();

        std::fs::write(git_dir.join("REVERT_HEAD"), "0000\n").unwrap();
        assert_eq!(detect_active_git_op(repo), ActiveGitOp::Revert);
        std::fs::remove_file(git_dir.join("REVERT_HEAD")).unwrap();

        std::fs::write(git_dir.join("CHERRY_PICK_HEAD"), "0000\n").unwrap();
        assert_eq!(detect_active_git_op(repo), ActiveGitOp::CherryPick);
        std::fs::remove_file(git_dir.join("CHERRY_PICK_HEAD")).unwrap();

        std::fs::create_dir(git_dir.join("rebase-merge")).unwrap();
        assert_eq!(detect_active_git_op(repo), ActiveGitOp::Rebase);
        std::fs::remove_dir(git_dir.join("rebase-merge")).unwrap();

        std::fs::create_dir(git_dir.join("rebase-apply")).unwrap();
        assert_eq!(detect_active_git_op(repo), ActiveGitOp::Rebase);
        std::fs::write(git_dir.join("rebase-apply").join("applying"), "").unwrap();
        assert_eq!(detect_active_git_op(repo), ActiveGitOp::Am);
        std::fs::remove_dir_all(git_dir.join("rebase-apply")).unwrap();

        // Build a real merge conflict between main and feature
        run_git_checked(repo, ["checkout", "-b", "feature"]).unwrap();
        std::fs::write(repo.join("conflict.txt"), "theirs\n").unwrap();
        run_git_checked(repo, ["add", "--", "conflict.txt"]).unwrap();
        run_git_checked(repo, ["commit", "-m", "feature edit"]).unwrap();

        run_git_checked(repo, ["checkout", "main", "--"]).unwrap();
        std::fs::write(repo.join("conflict.txt"), "ours\n").unwrap();
        run_git_checked(repo, ["add", "--", "conflict.txt"]).unwrap();
        run_git_checked(repo, ["commit", "-m", "main edit"]).unwrap();

        let merge_out = crate::git::cmd::run_git(repo, ["merge", "--no-ff", "feature"]).unwrap();
        assert!(!merge_out.success(), "merge should conflict");
        assert_eq!(detect_active_git_op(repo), ActiveGitOp::Merge);
        assert!(detect_repo_op_state(repo).merge_in_progress);

        // continue_merge must fail while unmerged entries remain
        assert!(matches!(
            continue_merge(repo),
            Err(GitError::CommandFailed { .. })
        ));

        // abort_merge restores clean state
        abort_merge(repo).expect("abort_merge should succeed");
        assert_eq!(detect_active_git_op(repo), ActiveGitOp::None);
        assert_eq!(
            std::fs::read_to_string(repo.join("conflict.txt")).unwrap(),
            "ours\n"
        );

        // Trigger conflict again, resolve, stage, and complete via continue_merge
        let merge_out2 = crate::git::cmd::run_git(repo, ["merge", "--no-ff", "feature"]).unwrap();
        assert!(!merge_out2.success());
        assert_eq!(detect_active_git_op(repo), ActiveGitOp::Merge);

        std::fs::write(repo.join("conflict.txt"), "ours\ntheirs\n").unwrap();
        run_git_checked(repo, ["add", "--", "conflict.txt"]).unwrap();

        continue_merge(repo)
            .expect("continue_merge should commit resolved merge non-interactively");
        assert_eq!(detect_active_git_op(repo), ActiveGitOp::None);

        let parents_line =
            run_git_readonly_checked(repo, ["rev-list", "--parents", "-n", "1", "HEAD"]).unwrap();
        assert_eq!(
            parents_line.split_whitespace().count(),
            3,
            "merge commit should have HEAD + 2 parents: {parents_line}"
        );
    }
}
