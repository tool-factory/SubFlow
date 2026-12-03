use crate::git::cmd::{
    normalize_windows_path, run_git_checked, run_git_readonly, run_git_readonly_checked,
    spawn_streaming, validate_ref_arg,
};
use crate::git::{GitError, LogLine, LogStream, ShellMode, short_sha};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const MAX_AUTOMATED_BISECT_STEPS: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BisectMark {
    Good,
    Bad,
    Skip,
}

impl BisectMark {
    pub fn git_arg(self) -> &'static str {
        match self {
            BisectMark::Good => "good",
            BisectMark::Bad => "bad",
            BisectMark::Skip => "skip",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            BisectMark::Good => "Good",
            BisectMark::Bad => "Bad",
            BisectMark::Skip => "Skip",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BisectStatus {
    pub active: bool,
    pub start_ref: Option<String>,
    pub current_sha: Option<String>,
    pub remaining_commits: Option<usize>,
    pub estimated_steps: Option<usize>,
    pub good_refs: Vec<String>,
    pub bad_ref: Option<String>,
    pub log_lines: Vec<String>,
    pub culprit_sha: Option<String>,
    pub culprit_submodule_bump: Option<(String, String, String)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BisectVars {
    pub bisect_rev: Option<String>,
    pub bisect_nr: Option<usize>,
    pub bisect_good: Option<usize>,
    pub bisect_bad: Option<usize>,
    pub bisect_all: Option<usize>,
    pub bisect_steps: Option<usize>,
}

fn resolve_git_path(repo: &Path, rel: &str) -> Result<PathBuf, GitError> {
    let out = run_git_readonly_checked(repo, ["rev-parse", "--git-path", rel])?;
    let trimmed = out.trim();
    let p = Path::new(trimmed);
    if p.is_absolute() {
        Ok(normalize_windows_path(p))
    } else {
        Ok(normalize_windows_path(&repo.join(p)))
    }
}

fn unquote_shell_val(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('\'') && trimmed.ends_with('\''))
            || (trimmed.starts_with('"') && trimmed.ends_with('"')))
    {
        trimmed[1..trimmed.len() - 1].to_string()
    } else {
        trimmed.to_string()
    }
}

/// Parse locale-independent `git rev-list --bisect-vars` output into structured fields.
pub fn parse_bisect_vars(stdout: &str) -> BisectVars {
    let mut vars = BisectVars::default();
    for line in stdout.lines() {
        let trimmed = line.trim();
        let Some((key, val)) = trimmed.split_once('=') else {
            continue;
        };
        let unquoted = unquote_shell_val(val);
        match key.trim() {
            "bisect_rev" if !unquoted.is_empty() => vars.bisect_rev = Some(unquoted),
            "bisect_nr" => vars.bisect_nr = unquoted.parse::<usize>().ok(),
            "bisect_good" => vars.bisect_good = unquoted.parse::<usize>().ok(),
            "bisect_bad" => vars.bisect_bad = unquoted.parse::<usize>().ok(),
            "bisect_all" => vars.bisect_all = unquoted.parse::<usize>().ok(),
            "bisect_steps" => vars.bisect_steps = unquoted.parse::<usize>().ok(),
            _ => {}
        }
    }
    vars
}

fn extract_culprit_from_log(log_lines: &[String]) -> Option<String> {
    for line in log_lines.iter().rev() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("# first bad commit:") {
            let rest = rest.trim();
            if let Some(after_open) = rest.strip_prefix('[')
                && let Some((sha, _)) = after_open.split_once(']')
            {
                let sha = sha.trim();
                if sha.len() >= 7 && sha.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Some(sha.to_string());
                }
            }
        }
    }
    None
}

fn is_zero_sha(sha: &str) -> bool {
    !sha.is_empty() && sha.bytes().all(|b| b == b'0')
}

/// Parse `git diff-tree --no-commit-id --raw -r -z --abbrev=40` output to detect a modified
/// submodule gitlink (`160000` -> `160000`) and return `(submodule_path, old_sha, new_sha)`.
pub fn parse_gitlink_diff_tree_z(stdout: &str) -> Option<(String, String, String)> {
    let mut tokens = stdout.split('\0');
    while let Some(meta) = tokens.next() {
        let meta = meta.trim();
        if meta.is_empty() {
            continue;
        }
        let Some(rest) = meta.strip_prefix(':') else {
            continue;
        };
        let fields: Vec<&str> = rest.split_whitespace().collect();
        if fields.len() < 5 {
            continue;
        }
        let old_mode = fields[0];
        let new_mode = fields[1];
        let old_sha = fields[2];
        let new_sha = fields[3];
        let status = fields[4];

        let path = if status.starts_with('R') || status.starts_with('C') {
            let _old_path = tokens.next()?;
            tokens.next()?
        } else {
            tokens.next()?
        };

        if old_mode == "160000"
            && new_mode == "160000"
            && old_sha != new_sha
            && !is_zero_sha(old_sha)
            && !is_zero_sha(new_sha)
        {
            return Some((path.to_string(), old_sha.to_string(), new_sha.to_string()));
        }
    }
    None
}

/// Inspect `culprit_sha` to check if it bumped a submodule gitlink pointer (`160000` -> `160000`),
/// returning `Some((submodule_path, old_sha, new_sha))` to power 1-click Submodule Bisect drill-down.
pub fn detect_gitlink_culprit(repo: &Path, culprit_sha: &str) -> Option<(String, String, String)> {
    let valid_sha = validate_ref_arg(culprit_sha, "Commit SHA").ok()?;
    let out = run_git_readonly(
        repo,
        [
            "diff-tree",
            "--no-commit-id",
            "--raw",
            "-r",
            "-z",
            "--abbrev=40",
            "-m",
            "--first-parent",
            valid_sha,
        ],
    )
    .ok()?;
    if !out.success() {
        return None;
    }
    parse_gitlink_diff_tree_z(&out.stdout)
}

fn sync_submodules_inner(repo: &Path, allow_file_protocol: bool) -> Result<(), GitError> {
    if allow_file_protocol {
        run_git_checked(
            repo,
            [
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "--init",
                "--recursive",
            ],
        )?;
    } else {
        run_git_checked(repo, ["submodule", "update", "--init", "--recursive"])?;
    }
    Ok(())
}

/// Query the live `git bisect` state of `repo` using worktree-safe `--git-path` and
/// locale-independent `git rev-list --bisect-vars`.
pub fn get_bisect_status(repo: &Path) -> Result<BisectStatus, GitError> {
    let start_path = resolve_git_path(repo, "BISECT_START")?;
    let log_path = resolve_git_path(repo, "BISECT_LOG")?;

    if !start_path.exists() && !log_path.exists() {
        return Ok(BisectStatus::default());
    }

    let start_ref = std::fs::read_to_string(&start_path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let log_lines: Vec<String> = std::fs::read_to_string(&log_path)
        .map(|raw| raw.lines().map(ToOwned::to_owned).collect())
        .unwrap_or_default();

    let current_sha = run_git_readonly(repo, ["rev-parse", "HEAD"])
        .ok()
        .filter(|o| o.success())
        .map(|o| o.stdout.trim().to_string())
        .filter(|s| !s.is_empty());

    let mut bad_ref: Option<String> = None;
    let mut good_refs: Vec<String> = Vec::new();
    let mut skip_refs: Vec<String> = Vec::new();

    if let Ok(refs_out) = run_git_readonly(
        repo,
        [
            "for-each-ref",
            "--format=%(refname)%09%(objectname)",
            "refs/bisect",
        ],
    ) && refs_out.success()
    {
        for line in refs_out.stdout.lines() {
            let Some((refname, sha)) = line.split_once('\t') else {
                continue;
            };
            let refname = refname.trim();
            let sha = sha.trim();
            if sha.is_empty() {
                continue;
            }
            if refname == "refs/bisect/bad" {
                bad_ref = Some(sha.to_string());
            } else if refname.starts_with("refs/bisect/good-") {
                good_refs.push(sha.to_string());
            } else if refname.starts_with("refs/bisect/skip-") {
                skip_refs.push(sha.to_string());
            }
        }
    }

    let mut culprit_sha = extract_culprit_from_log(&log_lines);
    let mut remaining_commits = None;
    let mut estimated_steps = None;

    if let Some(ref bad) = bad_ref
        && !good_refs.is_empty()
    {
        let mut args: Vec<String> = vec!["rev-list".into(), "--bisect-vars".into(), bad.clone()];
        args.push("--not".into());
        for g in &good_refs {
            args.push(g.clone());
        }
        if let Ok(vars_out) = run_git_readonly(repo, &args)
            && vars_out.success()
        {
            let vars = parse_bisect_vars(&vars_out.stdout);
            remaining_commits = vars
                .bisect_all
                .map(|all| all.saturating_sub(1))
                .or(vars.bisect_nr);
            estimated_steps = vars.bisect_steps;
            if culprit_sha.is_none()
                && vars.bisect_all == Some(1)
                && skip_refs.is_empty()
                && let Some(rev) = vars.bisect_rev
            {
                culprit_sha = Some(rev);
            }
        }
    }

    let culprit_submodule_bump = culprit_sha
        .as_deref()
        .and_then(|sha| detect_gitlink_culprit(repo, sha));

    Ok(BisectStatus {
        active: true,
        start_ref,
        current_sha,
        remaining_commits,
        estimated_steps,
        good_refs,
        bad_ref,
        log_lines,
        culprit_sha,
        culprit_submodule_bump,
    })
}

/// Start a `git bisect` session between `bad` and `good`, optionally syncing submodules after
/// checkout.
pub fn bisect_start(
    repo: &Path,
    bad: &str,
    good: &str,
    sync_submodules: bool,
) -> Result<BisectStatus, GitError> {
    bisect_start_with_file_protocol(repo, bad, good, sync_submodules, false)
}

/// Start a `git bisect` session with explicit `protocol.file.allow=always` control for hermetic
/// local submodule tests.
pub fn bisect_start_with_file_protocol(
    repo: &Path,
    bad: &str,
    good: &str,
    sync_submodules: bool,
    allow_file_protocol: bool,
) -> Result<BisectStatus, GitError> {
    let valid_bad = validate_ref_arg(bad, "Bad ref")?;
    let valid_good = validate_ref_arg(good, "Good ref")?;

    run_git_checked(repo, ["bisect", "start", valid_bad, valid_good, "--"])?;
    if sync_submodules {
        sync_submodules_inner(repo, allow_file_protocol)?;
    }
    get_bisect_status(repo)
}

/// Mark the currently checked-out bisect commit as `Good`, `Bad`, or `Skip`, optionally syncing
/// submodules after advancing.
pub fn bisect_mark(
    repo: &Path,
    mark: BisectMark,
    sync_submodules: bool,
) -> Result<BisectStatus, GitError> {
    bisect_mark_with_file_protocol(repo, mark, sync_submodules, false)
}

/// Mark the current bisect commit with explicit `protocol.file.allow=always` control.
pub fn bisect_mark_with_file_protocol(
    repo: &Path,
    mark: BisectMark,
    sync_submodules: bool,
    allow_file_protocol: bool,
) -> Result<BisectStatus, GitError> {
    run_git_checked(repo, ["bisect", mark.git_arg()])?;
    if sync_submodules {
        sync_submodules_inner(repo, allow_file_protocol)?;
    }
    get_bisect_status(repo)
}

/// End the active `git bisect` session and restore `HEAD` to the original ref.
pub fn bisect_reset(repo: &Path) -> Result<(), GitError> {
    run_git_checked(repo, ["bisect", "reset"])?;
    Ok(())
}

/// Drive an active `git bisect` session automatically by running `cmd_str` on each step via
/// `cmd::spawn_streaming`: exit `0` -> `Good`, `125` -> `Skip`, `1..=127` -> `Bad`, any other
/// non-zero code aborts the automated run.
pub fn bisect_run_automated<F>(
    repo: &Path,
    cmd_str: &str,
    shell: ShellMode,
    sync_submodules: bool,
    cancel_flag: Arc<AtomicBool>,
    on_line: F,
) -> Result<BisectStatus, GitError>
where
    F: Fn(LogLine) + Send + Sync + 'static,
{
    bisect_run_automated_with_file_protocol(
        repo,
        cmd_str,
        shell,
        sync_submodules,
        false,
        cancel_flag,
        on_line,
    )
}

/// Automated bisect runner with explicit `protocol.file.allow=always` control for hermetic tests.
pub fn bisect_run_automated_with_file_protocol<F>(
    repo: &Path,
    cmd_str: &str,
    shell: ShellMode,
    sync_submodules: bool,
    allow_file_protocol: bool,
    cancel_flag: Arc<AtomicBool>,
    on_line: F,
) -> Result<BisectStatus, GitError>
where
    F: Fn(LogLine) + Send + Sync + 'static,
{
    let cb = Arc::new(on_line);
    let emit_sys = |text: String| {
        cb(LogLine {
            stream: LogStream::System,
            text,
        });
    };

    let env_vars: HashMap<String, String> = HashMap::new();

    for _step in 0..MAX_AUTOMATED_BISECT_STEPS {
        if cancel_flag.load(Ordering::Relaxed) {
            emit_sys("[bisect] Automated run cancelled.".into());
            return get_bisect_status(repo);
        }

        let status = get_bisect_status(repo)?;
        if !status.active {
            return Err(GitError::InvalidCommand(
                "No active git bisect session. Start bisect before running automated test.".into(),
            ));
        }
        if let Some(ref culprit) = status.culprit_sha {
            emit_sys(format!(
                "[bisect] Culprit commit identified: {}",
                short_sha(culprit)
            ));
            return Ok(status);
        }

        if sync_submodules {
            sync_submodules_inner(repo, allow_file_protocol)?;
        }

        let current_label = status
            .current_sha
            .as_deref()
            .map(short_sha)
            .unwrap_or("HEAD")
            .to_string();
        emit_sys(format!("[bisect] Testing {current_label}: {cmd_str}"));

        let forward_cb = Arc::clone(&cb);
        let exit_code = spawn_streaming(
            repo,
            shell,
            cmd_str,
            &env_vars,
            Arc::clone(&cancel_flag),
            move |line| {
                forward_cb(line);
            },
        )?;

        if cancel_flag.load(Ordering::Relaxed) {
            emit_sys("[bisect] Automated run cancelled.".into());
            return get_bisect_status(repo);
        }

        let mark = match exit_code {
            Some(0) => BisectMark::Good,
            Some(125) => BisectMark::Skip,
            Some(1..=127) => BisectMark::Bad,
            Some(code) => {
                emit_sys(format!(
                    "[bisect] Test command exited with {code}; aborting automated run."
                ));
                return Err(GitError::CommandFailed {
                    code: Some(code),
                    stderr: format!("Bisect test command aborted with exit code {code}"),
                });
            }
            None => return get_bisect_status(repo),
        };

        emit_sys(format!(
            "[bisect] Marking {current_label} as {}",
            mark.label()
        ));

        let next =
            bisect_mark_with_file_protocol(repo, mark, sync_submodules, allow_file_protocol)?;
        if let Some(ref culprit) = next.culprit_sha {
            emit_sys(format!(
                "[bisect] Culprit commit identified: {}",
                short_sha(culprit)
            ));
            return Ok(next);
        }

        if mark == BisectMark::Skip && next.current_sha == status.current_sha {
            emit_sys("[bisect] Remaining commits are all skipped; stopping automated run.".into());
            return Ok(next);
        }
    }

    get_bisect_status(repo)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn init_temp_repo() -> TempDir {
        let dir = TempDir::new().expect("tempdir");
        let root = dir.path();
        run_git_checked(root, ["init", "-b", "main"]).expect("git init");
        run_git_checked(root, ["config", "user.name", "Bisect Tester"]).expect("user.name");
        run_git_checked(root, ["config", "user.email", "bisect@example.com"]).expect("user.email");
        run_git_checked(root, ["config", "commit.gpgsign", "false"]).expect("gpgsign");
        dir
    }

    fn commit_file(repo: &Path, name: &str, content: &str, msg: &str) -> String {
        fs::write(repo.join(name), content).expect("write");
        run_git_checked(repo, ["add", "--", name]).expect("add");
        run_git_checked(repo, ["commit", "-m", msg]).expect("commit");
        run_git_readonly_checked(repo, ["rev-parse", "HEAD"])
            .expect("rev-parse")
            .trim()
            .to_string()
    }

    #[test]
    fn test_parse_bisect_vars_standard_and_final() {
        let raw = concat!(
            "bisect_rev='1234567890abcdef1234567890abcdef12345678'\n",
            "bisect_nr=4\n",
            "bisect_good=2\n",
            "bisect_bad=2\n",
            "bisect_all=5\n",
            "bisect_steps=2\n",
        );
        let parsed = parse_bisect_vars(raw);
        assert_eq!(
            parsed.bisect_rev.as_deref(),
            Some("1234567890abcdef1234567890abcdef12345678")
        );
        assert_eq!(parsed.bisect_nr, Some(4));
        assert_eq!(parsed.bisect_good, Some(2));
        assert_eq!(parsed.bisect_bad, Some(2));
        assert_eq!(parsed.bisect_all, Some(5));
        assert_eq!(parsed.bisect_steps, Some(2));

        let done_raw = "bisect_rev='aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'\nbisect_nr=0\nbisect_all=1\nbisect_steps=0\n";
        let done = parse_bisect_vars(done_raw);
        assert_eq!(done.bisect_all, Some(1));
        assert_eq!(done.bisect_nr, Some(0));
        assert_eq!(done.bisect_steps, Some(0));
    }

    #[test]
    fn test_parse_gitlink_diff_tree_z() {
        let old_sha = "1111111111111111111111111111111111111111";
        let new_sha = "2222222222222222222222222222222222222222";
        let zeros = "0000000000000000000000000000000000000000";

        let raw = format!(
            ":100644 100644 {old_sha} {new_sha} M\0README.md\0:160000 160000 {old_sha} {new_sha} M\0libs/sub core\0"
        );
        assert_eq!(
            parse_gitlink_diff_tree_z(&raw),
            Some((
                "libs/sub core".to_string(),
                old_sha.to_string(),
                new_sha.to_string(),
            ))
        );

        let added_only = format!(":000000 160000 {zeros} {new_sha} A\0libs/new\0");
        assert_eq!(parse_gitlink_diff_tree_z(&added_only), None);

        let files_only = format!(":100644 100644 {old_sha} {new_sha} M\0src/lib.rs\0");
        assert_eq!(parse_gitlink_diff_tree_z(&files_only), None);
    }

    #[test]
    fn test_bisect_start_mark_find_culprit_and_reset_in_temp_repo() {
        let dir = init_temp_repo();
        let root = dir.path();

        assert!(!get_bisect_status(root).expect("initial status").active);

        // Validation guards
        assert!(bisect_start(root, "--bad", "HEAD", false).is_err());
        assert!(bisect_start(root, "HEAD", "-x", false).is_err());

        let c1 = commit_file(root, "app.txt", "ok 1\n", "c1 good");
        let _c2 = commit_file(root, "app.txt", "ok 2\n", "c2 good");
        let c3 = commit_file(root, "app.txt", "BUG 3\n", "c3 introduces bug");
        let _c4 = commit_file(root, "app.txt", "BUG 4\n", "c4 bad");
        let _c5 = commit_file(root, "app.txt", "BUG 5\n", "c5 bad");

        let mut status = bisect_start(root, "HEAD", &c1, false).expect("bisect start");
        assert!(status.active);
        assert!(status.bad_ref.is_some());
        assert!(!status.good_refs.is_empty());
        assert!(status.culprit_sha.is_none());
        assert!(status.estimated_steps.is_some());

        for _ in 0..10 {
            if status.culprit_sha.is_some() {
                break;
            }
            let content = fs::read_to_string(root.join("app.txt")).expect("read app.txt");
            let mark = if content.contains("BUG") {
                BisectMark::Bad
            } else {
                BisectMark::Good
            };
            status = bisect_mark(root, mark, false).expect("bisect mark");
        }

        assert_eq!(status.culprit_sha.as_deref(), Some(c3.as_str()));
        assert_eq!(status.culprit_submodule_bump, None);

        bisect_reset(root).expect("bisect reset");
        let after = get_bisect_status(root).expect("status after reset");
        assert!(!after.active);
    }

    #[test]
    fn test_detect_gitlink_culprit_in_temp_repo() {
        let dir = init_temp_repo();
        let root = dir.path();

        let sub_sha_1 = "1111111111111111111111111111111111111111";
        let sub_sha_2 = "2222222222222222222222222222222222222222";

        run_git_checked(
            root,
            [
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("160000,{sub_sha_1},libs/core"),
            ],
        )
        .expect("add gitlink 1");
        run_git_checked(root, ["commit", "-m", "Add core gitlink"]).expect("commit 1");
        let c1 = run_git_readonly_checked(root, ["rev-parse", "HEAD"])
            .expect("rev-parse c1")
            .trim()
            .to_string();

        run_git_checked(
            root,
            [
                "update-index",
                "--cacheinfo",
                &format!("160000,{sub_sha_2},libs/core"),
            ],
        )
        .expect("bump gitlink");
        run_git_checked(root, ["commit", "-m", "Bump core gitlink"]).expect("commit 2");
        let c2 = run_git_readonly_checked(root, ["rev-parse", "HEAD"])
            .expect("rev-parse c2")
            .trim()
            .to_string();

        assert_eq!(detect_gitlink_culprit(root, &c1), None);
        assert_eq!(
            detect_gitlink_culprit(root, &c2),
            Some((
                "libs/core".to_string(),
                sub_sha_1.to_string(),
                sub_sha_2.to_string(),
            ))
        );
    }
}
