use crate::git::cmd::run_git_readonly;
use crate::runner::ForeachTarget;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

const MAX_SEARCH_WORKERS: usize = 8;

#[derive(Debug, Clone)]
pub struct SearchOptions {
    pub query: String,
    pub case_insensitive: bool,
    pub regex: bool,
    pub max_matches_per_repo: usize,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            query: String::new(),
            case_insensitive: true,
            regex: false,
            max_matches_per_repo: 200,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    pub target_id: String,
    pub repo_path: PathBuf,
    pub file_path: String,
    pub line_no: usize,
    pub col_no: usize,
    pub line_text: String,
}

#[derive(Debug, Clone, Default)]
pub struct SearchResult {
    pub hits: Vec<SearchHit>,
    pub errors: Vec<(String, String)>,
    pub truncated_repos: Vec<String>,
    pub cancelled: bool,
}

/// Parse a single NUL-delimited line emitted by `git grep -n --column --null`.
///
/// MinGit/Git emits 3 NUL separators: `<path>\0<line_no>\0<col_no>\0<line_text>`.
pub fn parse_git_grep_line(target_id: &str, repo_path: &Path, line: &str) -> Option<SearchHit> {
    let trimmed = line.trim_end_matches('\r');
    let mut parts = trimmed.splitn(4, '\0');
    let file_path = parts.next()?;
    if file_path.is_empty() {
        return None;
    }
    let line_no = parts.next()?.parse::<usize>().ok()?;
    let col_no = parts.next()?.parse::<usize>().ok()?;
    let line_text = parts.next()?;

    Some(SearchHit {
        target_id: target_id.to_string(),
        repo_path: repo_path.to_path_buf(),
        file_path: file_path.to_string(),
        line_no,
        col_no,
        line_text: line_text.to_string(),
    })
}

struct TargetSearchOutcome {
    slot: usize,
    hits: Vec<SearchHit>,
    error: Option<(String, String)>,
    truncated_target: Option<String>,
}

/// Run parallel `git grep` across all initialized targets using bounded worker threads.
///
/// Uninitialized submodule directories (missing `.git`) are skipped cleanly so Git never
/// traverses upward into the parent repository. Exit code `1` (no matches) is treated as
/// zero matches rather than an error, while exit codes `>= 2` are reported in `errors`.
pub fn search_across_targets(
    targets: &[ForeachTarget],
    opts: &SearchOptions,
    cancel: Arc<AtomicBool>,
) -> SearchResult {
    if opts.query.is_empty() {
        return SearchResult::default();
    }
    if cancel.load(Ordering::Relaxed) {
        return SearchResult {
            cancelled: true,
            ..Default::default()
        };
    }

    let eligible: Vec<(usize, &ForeachTarget)> = targets
        .iter()
        .enumerate()
        .filter(|(_, t)| t.abs_path.join(".git").exists())
        .collect();

    if eligible.is_empty() {
        return SearchResult::default();
    }

    let mut base_args: Vec<String> = vec![
        "grep".into(),
        "-n".into(),
        "--column".into(),
        "-I".into(),
        "--null".into(),
        "--no-color".into(),
    ];
    if opts.case_insensitive {
        base_args.push("-i".into());
    }
    if opts.regex {
        base_args.push("-E".into());
    } else {
        base_args.push("-F".into());
    }
    if opts.max_matches_per_repo > 0 {
        base_args.push(format!(
            "--max-count={}",
            opts.max_matches_per_repo.saturating_add(1)
        ));
    }
    base_args.push("-e".into());
    base_args.push(opts.query.clone());

    let worker_count = eligible.len().clamp(1, MAX_SEARCH_WORKERS);
    let next_idx = AtomicUsize::new(0);
    let outcomes: Mutex<Vec<TargetSearchOutcome>> = Mutex::new(Vec::with_capacity(eligible.len()));
    let hit_cancel = AtomicBool::new(false);

    thread::scope(|s| {
        for _ in 0..worker_count {
            let eligible_ref = &eligible;
            let args_ref = &base_args;
            let next_ref = &next_idx;
            let outcomes_ref = &outcomes;
            let cancel_ref = &cancel;
            let hit_cancel_ref = &hit_cancel;
            let max_matches = opts.max_matches_per_repo;

            s.spawn(move || {
                loop {
                    if cancel_ref.load(Ordering::Relaxed) {
                        hit_cancel_ref.store(true, Ordering::Relaxed);
                        break;
                    }
                    let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                    let Some(&(slot, target)) = eligible_ref.get(idx) else {
                        break;
                    };

                    let mut target_hits = Vec::new();
                    let mut error = None;
                    let mut truncated_target = None;

                    match run_git_readonly(&target.abs_path, args_ref) {
                        Ok(out) => match out.exit_code {
                            Some(0) => {
                                for line in out.stdout.lines() {
                                    if let Some(hit) =
                                        parse_git_grep_line(&target.id, &target.abs_path, line)
                                    {
                                        if max_matches > 0 && target_hits.len() >= max_matches {
                                            truncated_target = Some(target.id.clone());
                                            break;
                                        }
                                        target_hits.push(hit);
                                    }
                                }
                            }
                            Some(1) => {
                                // `git grep` exits with status 1 when zero lines match — not an error.
                            }
                            other => {
                                let detail = out.stderr.trim();
                                let msg = if detail.is_empty() {
                                    format!("git grep failed with exit code {other:?}")
                                } else {
                                    detail.to_string()
                                };
                                error = Some((target.id.clone(), msg));
                            }
                        },
                        Err(err) => {
                            error = Some((target.id.clone(), err.to_string()));
                        }
                    }

                    let mut guard = outcomes_ref.lock().unwrap_or_else(|e| e.into_inner());
                    guard.push(TargetSearchOutcome {
                        slot,
                        hits: target_hits,
                        error,
                        truncated_target,
                    });
                }
            });
        }
    });

    let mut collected = outcomes.into_inner().unwrap_or_else(|e| e.into_inner());
    collected.sort_by_key(|o| o.slot);

    let mut result = SearchResult {
        cancelled: hit_cancel.load(Ordering::Relaxed) || cancel.load(Ordering::Relaxed),
        ..Default::default()
    };

    for item in collected {
        result.hits.extend(item.hits);
        if let Some(err) = item.error {
            result.errors.push(err);
        }
        if let Some(trunc) = item.truncated_target {
            result.truncated_repos.push(trunc);
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::cmd::run_git_checked;

    fn make_target(id: &str, path: &Path) -> ForeachTarget {
        ForeachTarget {
            id: id.into(),
            name: id.into(),
            sm_path: id.into(),
            abs_path: path.to_path_buf(),
            sha1: "aaaaaaa".into(),
            toplevel: path.to_path_buf(),
            tracked_branch: None,
            is_dirty: false,
            is_detached: false,
        }
    }

    #[test]
    fn test_parse_git_grep_line_three_nuls_and_colons() {
        let repo = Path::new("/workspace/sub");
        let line = "src/net/client.rs\x0042\x0015\x00let url = \"https://example.com:8443/api\";\r";
        let hit = parse_git_grep_line("libs/net", repo, line).expect("valid grep line");
        assert_eq!(hit.target_id, "libs/net");
        assert_eq!(hit.repo_path, repo);
        assert_eq!(hit.file_path, "src/net/client.rs");
        assert_eq!(hit.line_no, 42);
        assert_eq!(hit.col_no, 15);
        assert_eq!(hit.line_text, "let url = \"https://example.com:8443/api\";");

        // Malformed lines return None cleanly
        assert!(parse_git_grep_line("a", repo, "missing\x00nuls").is_none());
        assert!(parse_git_grep_line("a", repo, "\x0010\x001\x00empty path").is_none());
        assert!(parse_git_grep_line("a", repo, "file.rs\x00notnum\x001\x00text").is_none());
        assert!(parse_git_grep_line("a", repo, "file.rs\x0010\x00notnum\x00text").is_none());
    }

    #[test]
    fn test_search_across_targets_matches_exit1_flag_safety_uninit_truncation_and_cancel() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        let uninit = tmp.path().join("uninit_sub");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&uninit).unwrap();

        run_git_checked(&repo, ["init", "-b", "main"]).unwrap();
        run_git_checked(&repo, ["config", "user.name", "SubFlow Test"]).unwrap();
        run_git_checked(&repo, ["config", "user.email", "test@subflow.local"]).unwrap();
        run_git_checked(&repo, ["config", "commit.gpgsign", "false"]).unwrap();

        std::fs::write(
            repo.join("sample.txt"),
            "alpha:100\n--dash-pattern value\nbeta:200\nalpha:300\nalpha:400\n",
        )
        .unwrap();
        run_git_checked(&repo, ["add", "--", "sample.txt"]).unwrap();
        run_git_checked(&repo, ["commit", "-m", "seed"]).unwrap();

        let targets = vec![make_target(".", &repo), make_target("libs/uninit", &uninit)];

        // 1. Standard fixed-string match (uninit is skipped cleanly with zero errors)
        let res = search_across_targets(
            &targets,
            &SearchOptions {
                query: "alpha:".into(),
                case_insensitive: false,
                regex: false,
                max_matches_per_repo: 2,
            },
            Arc::new(AtomicBool::new(false)),
        );
        assert!(res.errors.is_empty(), "unexpected errors: {:?}", res.errors);
        assert!(!res.cancelled);
        assert_eq!(res.hits.len(), 2);
        assert_eq!(res.hits[0].file_path, "sample.txt");
        assert_eq!(res.hits[0].line_no, 1);
        assert_eq!(res.hits[0].col_no, 1);
        assert_eq!(res.hits[0].line_text, "alpha:100");
        assert_eq!(res.truncated_repos, vec![".".to_string()]);

        // 2. Pattern starting with `-` is safely passed via `-e`
        let flag_res = search_across_targets(
            &targets,
            &SearchOptions {
                query: "--dash-pattern".into(),
                case_insensitive: false,
                regex: false,
                max_matches_per_repo: 50,
            },
            Arc::new(AtomicBool::new(false)),
        );
        assert!(flag_res.errors.is_empty());
        assert_eq!(flag_res.hits.len(), 1);
        assert_eq!(flag_res.hits[0].line_no, 2);

        // 3. Zero matches (exit code 1) is NOT treated as an error
        let empty_res = search_across_targets(
            &targets,
            &SearchOptions {
                query: "definitely_not_in_repo_xyz".into(),
                case_insensitive: true,
                regex: false,
                max_matches_per_repo: 50,
            },
            Arc::new(AtomicBool::new(false)),
        );
        assert!(empty_res.hits.is_empty());
        assert!(empty_res.errors.is_empty());

        // 4. Invalid regex (exit code >= 2) IS reported as an error
        let bad_regex = search_across_targets(
            &targets,
            &SearchOptions {
                query: "[unclosed".into(),
                case_insensitive: false,
                regex: true,
                max_matches_per_repo: 50,
            },
            Arc::new(AtomicBool::new(false)),
        );
        assert!(bad_regex.hits.is_empty());
        assert_eq!(bad_regex.errors.len(), 1);
        assert_eq!(bad_regex.errors[0].0, ".");

        // 5. Cancellation short-circuits cleanly
        let cancelled = search_across_targets(
            &targets,
            &SearchOptions {
                query: "alpha".into(),
                case_insensitive: true,
                regex: false,
                max_matches_per_repo: 50,
            },
            Arc::new(AtomicBool::new(true)),
        );
        assert!(cancelled.cancelled);
        assert!(cancelled.hits.is_empty());
    }
}
