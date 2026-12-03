use crate::git::cmd::{
    run_git_checked, run_git_readonly, run_git_readonly_checked, run_git_with_env_checked,
    validate_ref_arg, validate_relative_subpath,
};
use crate::git::{GitError, short_sha};
use std::collections::HashMap;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct CommitSummary {
    pub sha: String,
    pub short_sha: String,
    pub author: String,
    pub relative_date: String,
    pub refs: Vec<String>,
    pub subject: String,
}

#[derive(Debug, Clone)]
pub struct CommitFileEntry {
    pub status: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphEdge {
    pub from_lane: usize,
    pub to_lane: usize,
    pub color_idx: usize,
}

#[derive(Debug, Clone)]
pub struct CommitGraphRow {
    pub commit: CommitSummary,
    pub parents: Vec<String>,
    pub lane: usize,
    pub color_idx: usize,
    pub merge_in_lanes: Vec<(usize, usize)>,
    pub outgoing_edges: Vec<GraphEdge>,
    pub pass_through_lanes: Vec<(usize, usize)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResetMode {
    Soft,
    Mixed,
    Hard,
}

impl ResetMode {
    pub fn flag(self) -> &'static str {
        match self {
            ResetMode::Soft => "--soft",
            ResetMode::Mixed => "--mixed",
            ResetMode::Hard => "--hard",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ResetMode::Soft => "Soft",
            ResetMode::Mixed => "Mixed",
            ResetMode::Hard => "Hard",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReflogEntry {
    pub sha: String,
    pub short_sha: String,
    pub selector: String,
    pub action: String,
    pub relative_date: String,
    pub iso_date: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlameLine {
    pub sha: String,
    pub short_sha: String,
    pub author: String,
    pub timestamp: i64,
    pub summary: String,
    pub line_no: usize,
    pub content: String,
    pub is_uncommitted: bool,
}

fn parse_commit_log_output(stdout: &str) -> Vec<CommitSummary> {
    let mut commits = Vec::new();
    for line in stdout.lines() {
        let parts: Vec<&str> = line.split('\x1f').collect();
        if parts.len() < 6 {
            continue;
        }
        let refs = parts[4]
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect();
        commits.push(CommitSummary {
            sha: parts[0].trim().to_string(),
            short_sha: parts[1].trim().to_string(),
            author: parts[2].trim().to_string(),
            relative_date: parts[3].trim().to_string(),
            refs,
            subject: parts[5].trim().to_string(),
        });
    }
    commits
}

fn parse_commit_graph_log_output(stdout: &str) -> Vec<(CommitSummary, Vec<String>)> {
    let mut entries = Vec::new();
    for line in stdout.lines() {
        let parts: Vec<&str> = line.split('\x1f').collect();
        if parts.len() < 7 {
            continue;
        }
        let parents: Vec<String> = parts[1].split_whitespace().map(ToOwned::to_owned).collect();
        let refs = parts[5]
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect();
        let summary = CommitSummary {
            sha: parts[0].trim().to_string(),
            short_sha: parts[2].trim().to_string(),
            author: parts[3].trim().to_string(),
            relative_date: parts[4].trim().to_string(),
            refs,
            subject: parts[6].trim().to_string(),
        };
        entries.push((summary, parents));
    }
    entries
}

#[derive(Debug, Clone)]
struct LaneSlot {
    sha: String,
    color_idx: usize,
}

fn alloc_lane(lanes: &mut Vec<Option<LaneSlot>>, slot: LaneSlot) -> usize {
    if let Some(idx) = lanes.iter().position(Option::is_none) {
        lanes[idx] = Some(slot);
        idx
    } else {
        lanes.push(Some(slot));
        lanes.len() - 1
    }
}

/// Deterministic `O(N * L)` topological lane-assignment algorithm for visual commit graphs.
///
/// `entries` must be ordered top-to-bottom (children before parents, e.g. from `git log --topo-order`).
pub fn compute_commit_graph(entries: Vec<(CommitSummary, Vec<String>)>) -> Vec<CommitGraphRow> {
    let mut lanes: Vec<Option<LaneSlot>> = Vec::new();
    let mut next_color: usize = 0;
    let mut rows = Vec::with_capacity(entries.len());

    for (commit, parents) in entries {
        // Locate all active lanes currently expecting this commit SHA.
        let matching: Vec<(usize, usize)> = lanes
            .iter()
            .enumerate()
            .filter_map(|(idx, slot)| {
                slot.as_ref()
                    .filter(|s| s.sha == commit.sha)
                    .map(|s| (idx, s.color_idx))
            })
            .collect();

        let (lane, color_idx, merge_in_lanes) =
            if let Some(&(first_lane, first_color)) = matching.first() {
                let mut merged = Vec::new();
                for &(extra_lane, extra_color) in matching.iter().skip(1) {
                    merged.push((extra_lane, extra_color));
                    lanes[extra_lane] = None;
                }
                lanes[first_lane] = None;
                (first_lane, first_color, merged)
            } else {
                let c = next_color;
                next_color = next_color.wrapping_add(1);
                let assigned = if let Some(idx) = lanes.iter().position(Option::is_none) {
                    idx
                } else {
                    lanes.push(None);
                    lanes.len() - 1
                };
                (assigned, c, Vec::new())
            };

        // Remaining occupied lanes continue straight through this row.
        let pass_through_lanes: Vec<(usize, usize)> = lanes
            .iter()
            .enumerate()
            .filter_map(|(idx, slot)| slot.as_ref().map(|s| (idx, s.color_idx)))
            .collect();

        // Assign outgoing edges for each parent.
        let mut outgoing_edges = Vec::with_capacity(parents.len());
        for (p_idx, parent_sha) in parents.iter().enumerate() {
            let existing = lanes.iter().enumerate().find_map(|(idx, slot)| {
                slot.as_ref()
                    .filter(|s| s.sha == *parent_sha)
                    .map(|s| (idx, s.color_idx))
            });

            if p_idx == 0 {
                if let Some((existing_lane, _)) = existing
                    && existing_lane < lane
                {
                    // Collapse rightward branch back into the leftward lane already waiting for parent.
                    outgoing_edges.push(GraphEdge {
                        from_lane: lane,
                        to_lane: existing_lane,
                        color_idx,
                    });
                } else {
                    // Keep first-parent lineage straight down the current lane.
                    lanes[lane] = Some(LaneSlot {
                        sha: parent_sha.clone(),
                        color_idx,
                    });
                    outgoing_edges.push(GraphEdge {
                        from_lane: lane,
                        to_lane: lane,
                        color_idx,
                    });
                }
            } else if let Some((existing_lane, existing_color)) = existing {
                outgoing_edges.push(GraphEdge {
                    from_lane: lane,
                    to_lane: existing_lane,
                    color_idx: existing_color,
                });
            } else {
                let c = next_color;
                next_color = next_color.wrapping_add(1);
                let target_lane = alloc_lane(
                    &mut lanes,
                    LaneSlot {
                        sha: parent_sha.clone(),
                        color_idx: c,
                    },
                );
                outgoing_edges.push(GraphEdge {
                    from_lane: lane,
                    to_lane: target_lane,
                    color_idx: c,
                });
            }
        }

        // Trim trailing empty slots so graph width stays compact.
        while matches!(lanes.last(), Some(None)) {
            lanes.pop();
        }

        rows.push(CommitGraphRow {
            commit,
            parents,
            lane,
            color_idx,
            merge_in_lanes,
            outgoing_edges,
            pass_through_lanes,
        });
    }

    rows
}

fn parse_commit_files_z(stdout: &str) -> Vec<CommitFileEntry> {
    let mut files = Vec::new();
    let mut tokens = stdout.split('\0').filter(|t| !t.is_empty());
    while let Some(status) = tokens.next() {
        let status = status.trim();
        if status.is_empty() {
            continue;
        }
        let path = if status.starts_with('R') || status.starts_with('C') {
            let _old = tokens.next();
            let Some(new_path) = tokens.next() else {
                break;
            };
            new_path.to_string()
        } else {
            let Some(p) = tokens.next() else {
                break;
            };
            p.to_string()
        };
        files.push(CommitFileEntry {
            status: status.to_string(),
            path,
        });
    }
    files
}

fn has_valid_head(repo_path: &Path) -> Result<bool, GitError> {
    let head_check = run_git_readonly(repo_path, ["rev-parse", "--verify", "--quiet", "HEAD"])?;
    Ok(head_check.success())
}

/// Fetch recent commits from `repo_path`, optionally filtered by a literal case-insensitive query.
pub fn get_commit_history(
    repo_path: &Path,
    limit: usize,
    search: &str,
) -> Result<Vec<CommitSummary>, GitError> {
    // Check unborn HEAD cleanly (locale-independent)
    if !has_valid_head(repo_path)? {
        return Ok(Vec::new());
    }

    let limit_arg = format!("-n{}", limit.max(1));
    let mut args: Vec<String> = vec![
        "log".into(),
        limit_arg,
        "--format=%H%x1f%h%x1f%an%x1f%ar%x1f%D%x1f%s".into(),
    ];
    let q = search.trim();
    if !q.is_empty() {
        args.push("--fixed-strings".into());
        args.push("--regexp-ignore-case".into());
        args.push(format!("--grep={q}"));
    }

    let out = run_git_readonly(repo_path, &args)?;
    if !out.success() {
        return Err(GitError::CommandFailed {
            code: out.exit_code,
            stderr: out.stderr,
        });
    }

    Ok(parse_commit_log_output(&out.stdout))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistoryFilter {
    pub message: String,
    pub author: String,
    pub since: String,
    pub until: String,
    pub path: String,
    pub pickaxe: String,
    pub all_branches: bool,
}

impl HistoryFilter {
    pub fn is_empty(&self) -> bool {
        self.message.trim().is_empty()
            && self.author.trim().is_empty()
            && self.since.trim().is_empty()
            && self.until.trim().is_empty()
            && self.path.trim().is_empty()
            && self.pickaxe.trim().is_empty()
    }
}

fn validate_filter_text<'a>(val: &'a str, label: &str) -> Result<&'a str, GitError> {
    let trimmed = val.trim();
    if trimmed.contains('\0') || trimmed.contains('\r') || trimmed.contains('\n') {
        return Err(GitError::InvalidCommand(format!(
            "{label} contains invalid control characters"
        )));
    }
    Ok(trimmed)
}

/// Fetch topological commit history with parent SHAs and computed graph lanes, applying rich
/// optional filters (`message`, `author`, `since`, `until`, `path`, `pickaxe` `-S`, `all_branches`).
pub fn get_commit_graph_history_filtered(
    repo_path: &Path,
    limit: usize,
    filter: &HistoryFilter,
) -> Result<Vec<CommitGraphRow>, GitError> {
    let clean_path = {
        let p = filter.path.trim();
        if p.is_empty() {
            None
        } else {
            Some(validate_relative_subpath(p, "History path filter")?)
        }
    };

    let msg = validate_filter_text(&filter.message, "Message filter")?;
    let author = validate_filter_text(&filter.author, "Author filter")?;
    let since = validate_filter_text(&filter.since, "Since filter")?;
    let until = validate_filter_text(&filter.until, "Until filter")?;
    let pickaxe = validate_filter_text(&filter.pickaxe, "Pickaxe filter")?;

    if !has_valid_head(repo_path)? {
        return Ok(Vec::new());
    }

    let limit_arg = format!("-n{}", limit.max(1));
    let mut args: Vec<String> = vec!["log".into(), "--topo-order".into(), limit_arg];
    if filter.all_branches {
        args.push("--all".into());
    }
    args.push("--format=%H%x1f%P%x1f%h%x1f%an%x1f%ar%x1f%D%x1f%s".into());

    if !msg.is_empty() || !author.is_empty() {
        args.push("--fixed-strings".into());
        args.push("--regexp-ignore-case".into());
    }
    if !msg.is_empty() {
        args.push(format!("--grep={msg}"));
    }
    if !author.is_empty() {
        args.push(format!("--author={author}"));
    }
    if !since.is_empty() {
        args.push(format!("--since={since}"));
    }
    if !until.is_empty() {
        args.push(format!("--until={until}"));
    }
    if !pickaxe.is_empty() {
        args.push(format!("-S{pickaxe}"));
    }
    if let Some(ref rel_path) = clean_path {
        args.push("--".into());
        args.push(rel_path.clone());
    }

    let out = run_git_readonly_checked(repo_path, &args)?;
    let entries = parse_commit_graph_log_output(&out);
    Ok(compute_commit_graph(entries))
}

/// Fetch topological commit history with parent SHAs and computed graph lanes.
pub fn get_commit_graph_history(
    repo_path: &Path,
    limit: usize,
    search: &str,
    all_branches: bool,
) -> Result<Vec<CommitGraphRow>, GitError> {
    let filter = HistoryFilter {
        message: search.to_string(),
        all_branches,
        ..HistoryFilter::default()
    };
    get_commit_graph_history_filtered(repo_path, limit, &filter)
}

/// Fetch changed files and full (or single-file) unified diff patch for a commit.
/// Uses `-m --first-parent -z` so merge commits show their real changed files and non-ASCII paths
/// are parsed verbatim.
pub fn get_commit_details(
    repo_path: &Path,
    sha: &str,
    file_filter: Option<&str>,
) -> Result<(Vec<CommitFileEntry>, String), GitError> {
    let valid_sha = validate_ref_arg(sha, "Commit SHA")?;
    let files_out = run_git_readonly_checked(
        repo_path,
        [
            "show",
            "-m",
            "--first-parent",
            "--name-status",
            "-z",
            "--format=",
            valid_sha,
            "--",
        ],
    )?;

    let files = parse_commit_files_z(&files_out);

    let mut diff_args: Vec<&str> = vec![
        "show",
        "-m",
        "--first-parent",
        "--patch",
        "--format=fuller",
        valid_sha,
        "--",
    ];
    if let Some(f) = file_filter {
        diff_args.push(f);
    }
    let patch = run_git_readonly_checked(repo_path, diff_args)?;
    Ok((files, patch))
}

/// Checkout a specific commit SHA (detached HEAD).
pub fn checkout_commit(repo_path: &Path, sha: &str) -> Result<String, GitError> {
    let valid_sha = validate_ref_arg(sha, "Commit SHA")?;
    run_git_checked(repo_path, ["checkout", valid_sha, "--"])
}

/// Apply the changes introduced by `sha` onto the current `HEAD`.
pub fn cherry_pick_commit(repo_path: &Path, sha: &str) -> Result<String, GitError> {
    let valid_sha = validate_ref_arg(sha, "Commit SHA")?;
    run_git_checked(repo_path, ["cherry-pick", "--", valid_sha])
}

/// Abort an in-progress cherry-pick operation.
pub fn abort_cherry_pick(repo_path: &Path) -> Result<String, GitError> {
    run_git_checked(repo_path, ["cherry-pick", "--abort"])
}

/// Continue an in-progress cherry-pick non-interactively (never hangs waiting on an editor).
pub fn continue_cherry_pick(repo_path: &Path) -> Result<String, GitError> {
    run_git_with_env_checked(
        repo_path,
        ["-c", "core.editor=true", "cherry-pick", "--continue"],
        &[("GIT_EDITOR", "true")],
    )
}

/// Revert `sha` non-interactively; passes `-m 1` when `is_merge` is true.
pub fn revert_commit(repo_path: &Path, sha: &str, is_merge: bool) -> Result<String, GitError> {
    let valid_sha = validate_ref_arg(sha, "Commit SHA")?;
    if is_merge {
        run_git_with_env_checked(
            repo_path,
            [
                "-c",
                "core.editor=true",
                "revert",
                "-m",
                "1",
                "--no-edit",
                "--",
                valid_sha,
            ],
            &[("GIT_EDITOR", "true")],
        )
    } else {
        run_git_with_env_checked(
            repo_path,
            [
                "-c",
                "core.editor=true",
                "revert",
                "--no-edit",
                "--",
                valid_sha,
            ],
            &[("GIT_EDITOR", "true")],
        )
    }
}

/// Abort an in-progress revert operation.
pub fn abort_revert(repo_path: &Path) -> Result<String, GitError> {
    run_git_checked(repo_path, ["revert", "--abort"])
}

/// Continue an in-progress revert non-interactively (never hangs waiting on an editor).
pub fn continue_revert(repo_path: &Path) -> Result<String, GitError> {
    run_git_with_env_checked(
        repo_path,
        ["-c", "core.editor=true", "revert", "--continue"],
        &[("GIT_EDITOR", "true")],
    )
}

/// Reset current `HEAD` to `sha` using the specified `ResetMode` (`--soft`, `--mixed`, or `--hard`).
pub fn reset_to_commit(repo_path: &Path, sha: &str, mode: ResetMode) -> Result<String, GitError> {
    let valid_sha = validate_ref_arg(sha, "Commit SHA")?;
    run_git_checked(repo_path, ["reset", mode.flag(), valid_sha])
}

/// Parse `%H%x1f%h%x1f%gd%x1f%gs%x1f%cr%x1f%cI` reflog output into `ReflogEntry` records.
pub fn parse_reflog_output(stdout: &str) -> Vec<ReflogEntry> {
    let mut entries = Vec::new();
    for line in stdout.lines() {
        let parts: Vec<&str> = line.split('\x1f').collect();
        if parts.len() < 6 {
            continue;
        }
        let sha = parts[0].trim();
        if sha.is_empty() {
            continue;
        }
        entries.push(ReflogEntry {
            sha: sha.to_string(),
            short_sha: parts[1].trim().to_string(),
            selector: parts[2].trim().to_string(),
            action: parts[3].trim().to_string(),
            relative_date: parts[4].trim().to_string(),
            iso_date: parts[5].trim().to_string(),
        });
    }
    entries
}

/// Fetch `HEAD` reflog entries (up to `limit`). Returns an empty `Vec` on unborn repositories.
///
/// Intentionally omits `--date=iso-strict` because that flag overwrites `%gd` `HEAD@{n}`
/// selectors; `%cI` emits strict ISO-8601 timestamps directly.
pub fn get_reflog(repo_path: &Path, limit: usize) -> Result<Vec<ReflogEntry>, GitError> {
    if !has_valid_head(repo_path)? {
        return Ok(Vec::new());
    }

    let limit_str = limit.max(1).to_string();
    let out = run_git_readonly_checked(
        repo_path,
        [
            "reflog",
            "show",
            "-n",
            &limit_str,
            "--format=%H%x1f%h%x1f%gd%x1f%gs%x1f%cr%x1f%cI",
            "HEAD",
        ],
    )?;
    Ok(parse_reflog_output(&out))
}

#[derive(Debug, Default, Clone)]
struct BlameCommitMeta {
    author: String,
    timestamp: i64,
    summary: String,
}

/// Parse `git blame --porcelain` output into structured per-line records, caching commit metadata
/// across repeated SHAs and flagging uncommitted `0000...` lines.
pub fn parse_blame_porcelain(stdout: &str) -> Vec<BlameLine> {
    let mut lines_out = Vec::new();
    let mut meta_by_sha: HashMap<String, BlameCommitMeta> = HashMap::new();
    let mut current_sha: Option<String> = None;
    let mut current_line_no: usize = 0;

    for raw_line in stdout.lines() {
        if let Some(content) = raw_line.strip_prefix('\t') {
            if let Some(sha) = current_sha.take() {
                let (author, timestamp, summary) = match meta_by_sha.get(&sha) {
                    Some(m) => (m.author.clone(), m.timestamp, m.summary.clone()),
                    None => (String::new(), 0, String::new()),
                };
                let is_uncommitted = !sha.is_empty() && sha.bytes().all(|b| b == b'0');
                lines_out.push(BlameLine {
                    short_sha: short_sha(&sha).to_string(),
                    author,
                    timestamp,
                    summary,
                    line_no: current_line_no,
                    content: content.to_string(),
                    is_uncommitted,
                    sha,
                });
            }
            continue;
        }

        if let Some(ref sha) = current_sha {
            if let Some(author) = raw_line.strip_prefix("author ") {
                meta_by_sha.entry(sha.clone()).or_default().author = author.to_string();
            } else if let Some(ts) = raw_line.strip_prefix("author-time ")
                && let Ok(parsed) = ts.trim().parse::<i64>()
            {
                meta_by_sha.entry(sha.clone()).or_default().timestamp = parsed;
            } else if let Some(summary) = raw_line.strip_prefix("summary ") {
                meta_by_sha.entry(sha.clone()).or_default().summary = summary.to_string();
            }
            continue;
        }

        let mut parts = raw_line.split_whitespace();
        let Some(sha) = parts.next() else {
            continue;
        };
        let Some(_orig_line) = parts.next() else {
            continue;
        };
        let Some(final_line_str) = parts.next() else {
            continue;
        };
        if sha.len() >= 7
            && sha.bytes().all(|b| b.is_ascii_hexdigit())
            && let Ok(final_line) = final_line_str.parse::<usize>()
        {
            current_sha = Some(sha.to_string());
            current_line_no = final_line;
        }
    }

    lines_out
}

/// Run read-only `git blame --porcelain` on a repository-relative file, optionally at `rev` and
/// optionally ignoring whitespace (`-w`).
pub fn get_file_blame(
    repo_path: &Path,
    file_path: &str,
    rev: Option<&str>,
    ignore_whitespace: bool,
) -> Result<Vec<BlameLine>, GitError> {
    let clean_path = validate_relative_subpath(file_path, "File path")?;
    let mut args: Vec<String> = vec!["blame".into(), "--porcelain".into()];
    if ignore_whitespace {
        args.push("-w".into());
    }
    if let Some(r) = rev.map(str::trim).filter(|s| !s.is_empty()) {
        let valid_rev = validate_ref_arg(r, "Revision")?;
        args.push(valid_rev.to_string());
    }
    args.push("--".into());
    args.push(clean_path);

    let out = run_git_readonly_checked(repo_path, &args)?;
    Ok(parse_blame_porcelain(&out))
}

/// Fetch commit history for a single file across renames (`git log --follow`).
pub fn get_file_history(
    repo_path: &Path,
    file_path: &str,
    limit: usize,
) -> Result<Vec<CommitSummary>, GitError> {
    let clean_path = validate_relative_subpath(file_path, "File path")?;
    if !has_valid_head(repo_path)? {
        return Ok(Vec::new());
    }

    let limit_arg = format!("-n{}", limit.max(1));
    let out = run_git_readonly_checked(
        repo_path,
        [
            "log",
            "--follow",
            &limit_arg,
            "--format=%H%x1f%h%x1f%an%x1f%ar%x1f%D%x1f%s",
            "--",
            &clean_path,
        ],
    )?;
    Ok(parse_commit_log_output(&out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn mk_commit(sha: &str, subject: &str) -> CommitSummary {
        CommitSummary {
            sha: sha.to_string(),
            short_sha: short_sha(sha).to_string(),
            author: "Tester".to_string(),
            relative_date: "1 minute ago".to_string(),
            refs: Vec::new(),
            subject: subject.to_string(),
        }
    }

    fn init_temp_repo() -> TempDir {
        let dir = TempDir::new().expect("tempdir");
        let root = dir.path();
        run_git_checked(root, ["init", "-b", "main"]).expect("git init");
        run_git_checked(root, ["config", "user.name", "Test User"]).expect("user.name");
        run_git_checked(root, ["config", "user.email", "test@example.com"]).expect("user.email");
        run_git_checked(root, ["config", "commit.gpgsign", "false"]).expect("gpgsign");
        dir
    }

    #[test]
    fn test_parse_commit_log_output_refs_and_malformed_lines() {
        let raw = concat!(
            "aaaa1111\x1faaaa111\x1fAlice\x1f2 hours ago\x1fHEAD -> main, tag: v1.0, origin/main\x1fRelease v1.0\n",
            "bbbb2222\x1fbbbb222\x1fBob\x1f1 day ago\x1f\x1fPlain commit\n",
            "incomplete\x1fline\n",
        );
        let commits = parse_commit_log_output(raw);
        assert_eq!(commits.len(), 2);
        assert_eq!(
            commits[0].refs,
            vec!["HEAD -> main", "tag: v1.0", "origin/main"]
        );
        assert_eq!(commits[0].subject, "Release v1.0");
        assert!(commits[1].refs.is_empty());
        assert_eq!(commits[1].author, "Bob");
    }

    #[test]
    fn test_parse_commit_files_z_renames_copies_and_utf8() {
        let raw = "M\0src/main.rs\0R100\0old path.rs\0new 🚀.rs\0C095\0a.txt\0b.txt\0D\0gone.txt\0";
        let files = parse_commit_files_z(raw);
        assert_eq!(files.len(), 4);
        assert_eq!(files[0].status, "M");
        assert_eq!(files[0].path, "src/main.rs");
        assert_eq!(files[1].status, "R100");
        assert_eq!(files[1].path, "new 🚀.rs");
        assert_eq!(files[2].status, "C095");
        assert_eq!(files[2].path, "b.txt");
        assert_eq!(files[3].status, "D");
        assert_eq!(files[3].path, "gone.txt");
    }

    #[test]
    fn test_compute_commit_graph_diamond_merge_both_orders() {
        // Order 1: M -> [A, B], B -> [Base], A -> [Base], Base -> []
        let rows = compute_commit_graph(vec![
            (mk_commit("M", "Merge B"), vec!["A".into(), "B".into()]),
            (mk_commit("B", "Side"), vec!["Base".into()]),
            (mk_commit("A", "Main"), vec!["Base".into()]),
            (mk_commit("Base", "Root"), vec![]),
        ]);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].lane, 0);
        assert_eq!(rows[0].outgoing_edges.len(), 2);
        assert_eq!(rows[0].outgoing_edges[0].to_lane, 0);
        assert_eq!(rows[0].outgoing_edges[1].to_lane, 1);

        assert_eq!(rows[1].lane, 1);
        assert_eq!(rows[1].pass_through_lanes, vec![(0, rows[0].color_idx)]);

        assert_eq!(rows[2].lane, 0);
        assert_eq!(rows[2].pass_through_lanes, vec![(1, rows[1].color_idx)]);

        assert_eq!(rows[3].lane, 0);
        assert_eq!(rows[3].merge_in_lanes, vec![(1, rows[1].color_idx)]);
        assert!(rows[3].outgoing_edges.is_empty());

        // Order 2: M -> [A, B], A -> [Base], B -> [Base], Base -> []
        let rows2 = compute_commit_graph(vec![
            (mk_commit("M", "Merge B"), vec!["A".into(), "B".into()]),
            (mk_commit("A", "Main"), vec!["Base".into()]),
            (mk_commit("B", "Side"), vec!["Base".into()]),
            (mk_commit("Base", "Root"), vec![]),
        ]);
        assert_eq!(rows2[0].lane, 0);
        assert_eq!(rows2[1].lane, 0);
        assert_eq!(rows2[2].lane, 1);
        assert_eq!(
            rows2[2].outgoing_edges,
            vec![GraphEdge {
                from_lane: 1,
                to_lane: 0,
                color_idx: rows2[2].color_idx,
            }]
        );
        assert_eq!(rows2[3].lane, 0);
        assert!(rows2[3].pass_through_lanes.is_empty());
    }

    #[test]
    fn test_compute_commit_graph_octopus_merge() {
        let rows = compute_commit_graph(vec![
            (
                mk_commit("O", "Octopus"),
                vec!["A".into(), "B".into(), "C".into()],
            ),
            (mk_commit("A", "Branch A"), vec!["Base".into()]),
            (mk_commit("B", "Branch B"), vec!["Base".into()]),
            (mk_commit("C", "Branch C"), vec!["Base".into()]),
            (mk_commit("Base", "Root"), vec![]),
        ]);
        assert_eq!(rows[0].lane, 0);
        assert_eq!(rows[0].outgoing_edges.len(), 3);
        assert_eq!(rows[0].outgoing_edges[0].to_lane, 0);
        assert_eq!(rows[0].outgoing_edges[1].to_lane, 1);
        assert_eq!(rows[0].outgoing_edges[2].to_lane, 2);
        assert_ne!(
            rows[0].outgoing_edges[0].color_idx,
            rows[0].outgoing_edges[1].color_idx
        );
        assert_ne!(
            rows[0].outgoing_edges[1].color_idx,
            rows[0].outgoing_edges[2].color_idx
        );

        assert_eq!(rows[1].lane, 0);
        assert_eq!(rows[1].pass_through_lanes.len(), 2);
        assert_eq!(rows[2].lane, 1);
        assert_eq!(rows[2].outgoing_edges[0].to_lane, 0);
        assert_eq!(rows[3].lane, 2);
        assert_eq!(rows[3].outgoing_edges[0].to_lane, 0);
        assert_eq!(rows[4].lane, 0);
        assert!(rows[4].outgoing_edges.is_empty());
    }

    #[test]
    fn test_compute_commit_graph_multi_root_orphan_branches() {
        let rows = compute_commit_graph(vec![
            (mk_commit("C2", "Main 2"), vec!["C1".into()]),
            (mk_commit("O2", "Orphan 2"), vec!["O1".into()]),
            (mk_commit("C1", "Main root"), vec![]),
            (mk_commit("O1", "Orphan root"), vec![]),
            (mk_commit("R1", "Third root"), vec![]),
        ]);
        assert_eq!(rows[0].lane, 0);
        assert_eq!(rows[1].lane, 1);
        assert_eq!(rows[1].pass_through_lanes, vec![(0, rows[0].color_idx)]);
        assert_eq!(rows[2].lane, 0);
        assert!(rows[2].outgoing_edges.is_empty());
        assert_eq!(rows[2].pass_through_lanes, vec![(1, rows[1].color_idx)]);
        assert_eq!(rows[3].lane, 1);
        assert!(rows[3].outgoing_edges.is_empty());
        assert!(rows[3].pass_through_lanes.is_empty());
        // After both roots close, lane 0 is recycled cleanly.
        assert_eq!(rows[4].lane, 0);
        assert!(rows[4].outgoing_edges.is_empty());
    }

    #[test]
    fn test_parse_reflog_output_selectors_and_iso_dates() {
        let raw = concat!(
            "1111111111111111111111111111111111111111\x1f1111111\x1fHEAD@{0}\x1freset: moving to main\x1f2 minutes ago\x1f2026-12-01T08:06:07+03:30\n",
            "2222222222222222222222222222222222222222\x1f2222222\x1fHEAD@{1}\x1fcommit: feat: add graph\x1f10 minutes ago\x1f2026-12-01T07:58:00+03:30\n",
            "malformed\x1fline\n",
        );
        let entries = parse_reflog_output(raw);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].selector, "HEAD@{0}");
        assert_eq!(entries[0].short_sha, "1111111");
        assert_eq!(entries[0].action, "reset: moving to main");
        assert_eq!(entries[0].relative_date, "2 minutes ago");
        assert_eq!(entries[0].iso_date, "2026-12-01T08:06:07+03:30");
        assert_eq!(entries[1].selector, "HEAD@{1}");
        assert_eq!(entries[1].action, "commit: feat: add graph");
    }

    #[test]
    fn test_parse_blame_porcelain_caching_boundary_and_uncommitted() {
        let raw = concat!(
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa 1 1 2\n",
            "author Alice Dev\n",
            "author-mail <alice@example.com>\n",
            "author-time 1700000000\n",
            "author-tz +0000\n",
            "committer Alice Dev\n",
            "committer-mail <alice@example.com>\n",
            "committer-time 1700000000\n",
            "committer-tz +0000\n",
            "summary Initial commit\n",
            "boundary\n",
            "filename src/lib.rs\n",
            "\tfn main() {\n",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa 2 2\n",
            "filename src/lib.rs\n",
            "\t\tprintln!(\"hi\");\n",
            "0000000000000000000000000000000000000000 3 3 1\n",
            "author Not Committed Yet\n",
            "author-mail <not.committed.yet>\n",
            "author-time 1700001234\n",
            "author-tz +0000\n",
            "summary Version of src/lib.rs from working tree\n",
            "filename src/lib.rs\n",
            "\t}\n",
        );

        let lines = parse_blame_porcelain(raw);
        assert_eq!(lines.len(), 3);

        assert_eq!(lines[0].sha, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        assert_eq!(lines[0].short_sha, "aaaaaaa");
        assert_eq!(lines[0].author, "Alice Dev");
        assert_eq!(lines[0].timestamp, 1_700_000_000);
        assert_eq!(lines[0].summary, "Initial commit");
        assert_eq!(lines[0].line_no, 1);
        assert_eq!(lines[0].content, "fn main() {");
        assert!(!lines[0].is_uncommitted);

        // Second line from the same SHA inherits cached metadata and preserves leading tab.
        assert_eq!(lines[1].sha, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        assert_eq!(lines[1].author, "Alice Dev");
        assert_eq!(lines[1].timestamp, 1_700_000_000);
        assert_eq!(lines[1].summary, "Initial commit");
        assert_eq!(lines[1].line_no, 2);
        assert_eq!(lines[1].content, "\tprintln!(\"hi\");");
        assert!(!lines[1].is_uncommitted);

        // Uncommitted line flagged accurately.
        assert_eq!(lines[2].sha, "0000000000000000000000000000000000000000");
        assert_eq!(lines[2].short_sha, "0000000");
        assert_eq!(lines[2].author, "Not Committed Yet");
        assert_eq!(lines[2].line_no, 3);
        assert_eq!(lines[2].content, "}");
        assert!(lines[2].is_uncommitted);
    }

    #[test]
    fn test_reset_mode_flags_and_labels() {
        assert_eq!(ResetMode::Soft.flag(), "--soft");
        assert_eq!(ResetMode::Soft.label(), "Soft");
        assert_eq!(ResetMode::Mixed.flag(), "--mixed");
        assert_eq!(ResetMode::Mixed.label(), "Mixed");
        assert_eq!(ResetMode::Hard.flag(), "--hard");
        assert_eq!(ResetMode::Hard.label(), "Hard");
    }

    #[test]
    fn test_history_ops_reflog_blame_and_file_history_in_temp_repo() {
        let dir = init_temp_repo();
        let root = dir.path();

        // Unborn HEAD returns empty vectors cleanly instead of failing.
        assert!(get_reflog(root, 10).expect("unborn reflog").is_empty());
        assert!(
            get_commit_graph_history(root, 20, "", true)
                .expect("unborn graph")
                .is_empty()
        );
        assert!(
            get_file_history(root, "notes.txt", 10)
                .expect("unborn file history")
                .is_empty()
        );

        // Validation guards reject flag injection and path traversal.
        assert!(cherry_pick_commit(root, "--bad").is_err());
        assert!(revert_commit(root, "-x", false).is_err());
        assert!(reset_to_commit(root, "-x", ResetMode::Hard).is_err());
        assert!(get_file_blame(root, "../outside.txt", None, false).is_err());
        assert!(get_file_history(root, "../outside.txt", 10).is_err());

        // Commit 1 (base)
        fs::write(root.join("notes.txt"), "line one\nline two\n").expect("write notes");
        run_git_checked(root, ["add", "notes.txt"]).expect("add");
        run_git_checked(root, ["commit", "-m", "Base commit"]).expect("commit base");

        // Branch `feature` adds a new file
        run_git_checked(root, ["checkout", "-b", "feature"]).expect("checkout feature");
        fs::write(root.join("feature.txt"), "feature content\n").expect("write feature");
        run_git_checked(root, ["add", "feature.txt"]).expect("add feature");
        run_git_checked(root, ["commit", "-m", "Add feature file"]).expect("commit feature");
        let feat_sha = run_git_readonly_checked(root, ["rev-parse", "HEAD"])
            .expect("feat sha")
            .trim()
            .to_string();

        // Back on `main`, edit `notes.txt` and commit
        run_git_checked(root, ["checkout", "main"]).expect("checkout main");
        fs::write(root.join("notes.txt"), "line one\nline two updated\n").expect("update notes");
        run_git_checked(root, ["add", "notes.txt"]).expect("add notes");
        run_git_checked(root, ["commit", "-m", "Update notes on main"]).expect("commit main");
        let main_sha = run_git_readonly_checked(root, ["rev-parse", "HEAD"])
            .expect("main sha")
            .trim()
            .to_string();

        // Create a true 2-parent merge commit
        run_git_checked(root, ["merge", "--no-ff", "feature", "-m", "Merge feature"])
            .expect("merge feature");
        let merge_sha = run_git_readonly_checked(root, ["rev-parse", "HEAD"])
            .expect("merge sha")
            .trim()
            .to_string();
        assert!(root.join("feature.txt").exists());

        // Verify graph history captures the 2-parent merge and assigns lanes cleanly
        let graph = get_commit_graph_history(root, 20, "", true).expect("graph history");
        assert_eq!(graph.len(), 4);
        assert_eq!(graph[0].commit.sha, merge_sha);
        assert_eq!(graph[0].parents.len(), 2);

        // Revert the 2-parent merge commit non-interactively via `-m 1`
        revert_commit(root, &merge_sha, true).expect("revert merge commit");
        assert!(
            !root.join("feature.txt").exists(),
            "reverting merge should remove feature.txt"
        );

        // Cherry-pick `feat_sha` back onto `main`
        cherry_pick_commit(root, &feat_sha).expect("cherry-pick feature commit");
        assert!(
            root.join("feature.txt").exists(),
            "cherry-pick should restore feature.txt"
        );

        // Reset back to `main_sha` using ResetMode::Hard
        reset_to_commit(root, &main_sha, ResetMode::Hard).expect("reset hard");
        let head_after_reset = run_git_readonly_checked(root, ["rev-parse", "HEAD"])
            .expect("head after reset")
            .trim()
            .to_string();
        assert_eq!(head_after_reset, main_sha);
        assert!(!root.join("feature.txt").exists());

        // Reflog preserves HEAD@{n} selectors and strict ISO-8601 dates
        let reflog = get_reflog(root, 20).expect("get_reflog");
        assert!(!reflog.is_empty());
        assert_eq!(reflog[0].selector, "HEAD@{0}");
        assert_eq!(reflog[0].sha, main_sha);
        assert!(
            reflog[0].iso_date.contains('T'),
            "expected ISO-8601 timestamp, got {}",
            reflog[0].iso_date
        );

        // Blame with an uncommitted working-tree edit and at HEAD
        fs::write(
            root.join("notes.txt"),
            "line one\nline two updated\nuncommitted line\n",
        )
        .expect("write uncommitted");
        let blame_wt = get_file_blame(root, "notes.txt", None, false).expect("blame worktree");
        assert_eq!(blame_wt.len(), 3);
        assert!(!blame_wt[0].is_uncommitted);
        assert_eq!(blame_wt[0].author, "Test User");
        assert!(blame_wt[0].timestamp > 0);
        assert!(blame_wt[2].is_uncommitted);
        assert_eq!(blame_wt[2].content, "uncommitted line");

        let blame_head = get_file_blame(root, "notes.txt", Some("HEAD"), true).expect("blame HEAD");
        assert_eq!(blame_head.len(), 2);
        assert!(blame_head.iter().all(|l| !l.is_uncommitted));

        // Restore working tree, rename `notes.txt` -> `renamed_notes.txt`, and verify `--follow`
        run_git_checked(root, ["checkout", "--", "notes.txt"]).expect("restore notes");
        run_git_checked(root, ["mv", "notes.txt", "renamed_notes.txt"]).expect("git mv");
        run_git_checked(root, ["commit", "-m", "Rename notes"]).expect("commit rename");

        let history = get_file_history(root, "renamed_notes.txt", 20).expect("file history");
        assert_eq!(history.len(), 3, "expected rename + update + base commits");
        assert_eq!(history[0].subject, "Rename notes");
        assert_eq!(history[1].subject, "Update notes on main");
        assert_eq!(history[2].subject, "Base commit");
    }
}
