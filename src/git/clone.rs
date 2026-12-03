use crate::git::cmd::{
    parse_git_progress_line, remove_path_force, run_git_checked, run_git_streaming,
    validate_ref_arg, validate_single_folder_name,
};
use crate::git::{GitError, LogLine, LogStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const MAX_STDERR_TAIL: usize = 40;

#[derive(Debug, Clone)]
pub struct CloneOptions {
    pub url: String,
    pub parent_dir: PathBuf,
    pub folder_name: String,
    pub recurse_submodules: bool,
    pub shallow_clone: bool,
    pub shallow_submodules: bool,
    pub branch: Option<String>,
    pub jobs: usize,
    /// Disabled by default for remote URLs (CVE-2022-39253); enable only for explicit local clones/tests.
    pub allow_file_protocol: bool,
}

#[derive(Debug, Clone)]
pub enum CloneEvent {
    Log(LogLine),
    Progress {
        stage: String,
        percent: Option<u8>,
        current_submodule: Option<String>,
    },
    /// Emitted exclusively by the caller thread wrapper (e.g. `app.rs`), not by `clone_repository_streaming`.
    Finished(Result<PathBuf, String>),
}

#[derive(Debug, Clone)]
pub struct InitRepoOptions {
    pub target_dir: PathBuf,
    pub default_branch: String,
    pub create_initial_commit: bool,
    pub readme_title: Option<String>,
    /// Optional `(user.name, user.email)` override passed via `-c` for hermetic commits.
    pub author_override: Option<(String, String)>,
}

/// Derive a clean destination folder name from an HTTPS, SSH, or local Git URL/path.
pub fn derive_repo_folder_name(url: &str) -> String {
    let mut trimmed = url.trim();
    if let Some((before, _)) = trimmed.split_once('?') {
        trimmed = before;
    }
    if let Some((before, _)) = trimmed.split_once('#') {
        trimmed = before;
    }
    let trimmed = trimmed.trim().trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return String::new();
    }

    // Handle SCP-like SSH syntax (`git@github.com:org/repo.git`) and standard `/` or `\` paths
    let last_segment = trimmed
        .rsplit(['/', '\\', ':'])
        .next()
        .unwrap_or(trimmed)
        .trim();

    let stripped = if last_segment.len() >= 4
        && last_segment.is_char_boundary(last_segment.len() - 4)
        && last_segment[last_segment.len() - 4..].eq_ignore_ascii_case(".git")
    {
        &last_segment[..last_segment.len() - 4]
    } else {
        last_segment
    };

    stripped.trim().to_string()
}

pub fn extract_cloning_into_target(line: &str) -> Option<String> {
    let rest = line.trim().strip_prefix("Cloning into '")?;
    let target = rest
        .strip_suffix("'...")
        .or_else(|| rest.rsplit_once('\'').map(|(t, _)| t))?
        .trim();
    if target.is_empty() {
        None
    } else {
        Some(target.to_string())
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PartialCloneFilter {
    #[default]
    None,
    BlobNone,
    TreeZero,
}

impl PartialCloneFilter {
    pub const ALL: [PartialCloneFilter; 3] = [
        PartialCloneFilter::None,
        PartialCloneFilter::BlobNone,
        PartialCloneFilter::TreeZero,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PartialCloneFilter::None => "Full Clone",
            PartialCloneFilter::BlobNone => "Blobless (--filter=blob:none)",
            PartialCloneFilter::TreeZero => "Treeless (--filter=tree:0)",
        }
    }

    pub fn git_flag(self) -> Option<&'static str> {
        match self {
            PartialCloneFilter::None => None,
            PartialCloneFilter::BlobNone => Some("--filter=blob:none"),
            PartialCloneFilter::TreeZero => Some("--filter=tree:0"),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LargeRepoCloneOptions {
    pub partial_filter: PartialCloneFilter,
    pub sparse: bool,
    pub also_filter_submodules: bool,
}

/// Build validated `git clone` argument vector including optional partial-clone & sparse-checkout flags.
pub fn build_clone_args_with_large_opts(
    opts: &CloneOptions,
    large: LargeRepoCloneOptions,
) -> Result<(Vec<String>, PathBuf), GitError> {
    let url = opts.url.trim();
    if url.is_empty() {
        return Err(GitError::InvalidCommand(
            "Repository URL cannot be empty".into(),
        ));
    }
    let folder = validate_single_folder_name(&opts.folder_name, "Destination folder name")?;
    let valid_branch = match opts
        .branch
        .as_deref()
        .map(str::trim)
        .filter(|b| !b.is_empty())
    {
        Some(b) => Some(validate_ref_arg(b, "Clone branch")?),
        None => None,
    };
    let dest = opts.parent_dir.join(folder);

    let mut args: Vec<String> = Vec::new();
    // Global `-c` option MUST precede the `clone` subcommand
    if opts.allow_file_protocol {
        args.push("-c".into());
        args.push("protocol.file.allow=always".into());
    }
    args.push("clone".into());
    args.push("--progress".into());

    if let Some(filter_flag) = large.partial_filter.git_flag() {
        args.push(filter_flag.into());
        if opts.recurse_submodules && large.also_filter_submodules {
            args.push("--also-filter-submodules".into());
        }
    }
    if large.sparse {
        args.push("--sparse".into());
    }

    if opts.recurse_submodules {
        args.push("--recurse-submodules".into());
        args.push("-j".into());
        args.push(opts.jobs.max(1).to_string());
    }
    if opts.shallow_clone {
        args.push("--depth".into());
        args.push("1".into());
    }
    if opts.shallow_submodules && opts.recurse_submodules {
        args.push("--shallow-submodules".into());
    }
    if let Some(branch) = valid_branch {
        args.push("-b".into());
        args.push(branch.to_string());
    }
    args.push("--".into());
    args.push(url.to_string());
    args.push(dest.to_string_lossy().into_owned());

    Ok((args, dest))
}

/// Clone a Git repository (optionally with `--recurse-submodules`, shallow depth, and branch)
/// while streaming live `--progress` updates and honoring `cancel_flag`.
///
/// Ownership contract: this function does NOT emit `CloneEvent::Finished`; callers emit completion
/// once from the returned `Result<PathBuf, GitError>`.
pub fn clone_repository_streaming<F>(
    opts: &CloneOptions,
    cancel_flag: Arc<AtomicBool>,
    emit: F,
) -> Result<PathBuf, GitError>
where
    F: Fn(CloneEvent) + Send + Sync + 'static,
{
    clone_repository_streaming_with_large_opts(
        opts,
        LargeRepoCloneOptions::default(),
        cancel_flag,
        emit,
    )
}

/// Extended streaming clone supporting partial clone filters (`--filter=blob:none`, `--filter=tree:0`),
/// `--also-filter-submodules`, and `--sparse`.
pub fn clone_repository_streaming_with_large_opts<F>(
    opts: &CloneOptions,
    large: LargeRepoCloneOptions,
    cancel_flag: Arc<AtomicBool>,
    emit: F,
) -> Result<PathBuf, GitError>
where
    F: Fn(CloneEvent) + Send + Sync + 'static,
{
    let (args, dest) = build_clone_args_with_large_opts(opts, large)?;

    if !opts.parent_dir.exists() {
        std::fs::create_dir_all(&opts.parent_dir)?;
    }

    let existed_before = dest.exists();
    if existed_before {
        let is_non_empty = std::fs::read_dir(&dest)
            .map(|mut rd| rd.next().is_some())
            .unwrap_or(true);
        if is_non_empty {
            return Err(GitError::InvalidCommand(format!(
                "Destination directory already exists and is not empty: {}",
                dest.display()
            )));
        }
    }

    let emit_arc = Arc::new(emit);
    let current_sub: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let stderr_tail: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));

    let emit_cb = Arc::clone(&emit_arc);
    let sub_cb = Arc::clone(&current_sub);
    let err_cb = Arc::clone(&stderr_tail);

    let exit_code = run_git_streaming(
        &opts.parent_dir,
        &args,
        Arc::clone(&cancel_flag),
        move |line| {
            emit_cb(CloneEvent::Log(line.clone()));

            if line.stream == LogStream::Stderr {
                let mut tail = err_cb.lock().unwrap_or_else(|e| e.into_inner());
                if tail.len() >= MAX_STDERR_TAIL {
                    tail.remove(0);
                }
                tail.push(line.text.clone());
            }

            if let Some(target) = extract_cloning_into_target(&line.text) {
                let mut guard = sub_cb.lock().unwrap_or_else(|e| e.into_inner());
                *guard = Some(target);
            }

            if let Some(progress) = parse_git_progress_line(&line.text) {
                let active_sub = sub_cb.lock().unwrap_or_else(|e| e.into_inner()).clone();
                emit_cb(CloneEvent::Progress {
                    stage: progress.stage,
                    percent: progress.percent,
                    current_submodule: active_sub,
                });
            }
        },
    )?;

    if cancel_flag.load(Ordering::Relaxed) || exit_code.is_none() {
        if !existed_before {
            let _ = remove_path_force(&dest);
        }
        return Err(GitError::CommandFailed {
            code: None,
            stderr: "Clone cancelled".into(),
        });
    }

    if exit_code != Some(0) {
        let tail = stderr_tail
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .join("\n");
        return Err(GitError::CommandFailed {
            code: exit_code,
            stderr: if tail.trim().is_empty() {
                "git clone failed".into()
            } else {
                tail
            },
        });
    }

    Ok(dest)
}

/// Initialize a new Git repository, optionally creating `README.md` and an initial commit.
pub fn init_repository(opts: &InitRepoOptions) -> Result<PathBuf, GitError> {
    let branch = {
        let b = opts.default_branch.trim();
        if b.is_empty() {
            "main"
        } else {
            validate_ref_arg(b, "Default branch")?
        }
    };

    if !opts.target_dir.exists() {
        std::fs::create_dir_all(&opts.target_dir)?;
    }

    run_git_checked(&opts.target_dir, ["init", "-b", branch])?;

    if opts.create_initial_commit {
        let readme = opts.target_dir.join("README.md");
        if !readme.exists() {
            let title = opts
                .readme_title
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| {
                    opts.target_dir
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "Repository".into())
                });
            std::fs::write(&readme, format!("# {title}\n"))?;
        }

        run_git_checked(&opts.target_dir, ["add", "--", "README.md"])?;

        let mut commit_args: Vec<String> = Vec::new();
        if let Some((name, email)) = &opts.author_override {
            commit_args.push("-c".into());
            commit_args.push(format!("user.name={name}"));
            commit_args.push("-c".into());
            commit_args.push(format!("user.email={email}"));
        }
        commit_args.push("commit".into());
        commit_args.push("-m".into());
        commit_args.push("Initial commit".into());
        run_git_checked(&opts.target_dir, &commit_args)?;
    }

    Ok(opts.target_dir.clone())
}

/// Purely syntactic heuristic (zero filesystem I/O, safe on UI thread) to decide whether
/// a URL refers to a local filesystem path or `file://` URI.
pub fn is_local_path_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.len() >= 7
        && trimmed.is_char_boundary(7)
        && trimmed[..7].eq_ignore_ascii_case("file://")
    {
        return true;
    }
    // Windows UNC path (`\\server\share`)
    if trimmed.starts_with(r"\\") {
        return true;
    }
    // Windows drive-letter path (`C:\...` or `C:/...`), never matching 1-char SSH host `g:org/repo.git`
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        return true;
    }
    // POSIX absolute or explicit relative path
    trimmed.starts_with('/')
        || trimmed.starts_with("./")
        || trimmed.starts_with("../")
        || trimmed.starts_with(r".\")
        || trimmed.starts_with(r"..\")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_clone_args_with_large_opts() {
        let opts = CloneOptions {
            url: "https://example.com/org/mono.git".into(),
            parent_dir: PathBuf::from("/tmp/work"),
            folder_name: "mono".into(),
            recurse_submodules: true,
            shallow_clone: false,
            shallow_submodules: false,
            branch: Some("main".into()),
            jobs: 4,
            allow_file_protocol: false,
        };
        let large = LargeRepoCloneOptions {
            partial_filter: PartialCloneFilter::BlobNone,
            sparse: true,
            also_filter_submodules: true,
        };
        let (args, dest) = build_clone_args_with_large_opts(&opts, large).unwrap();
        assert!(args.contains(&"--filter=blob:none".to_string()));
        assert!(args.contains(&"--also-filter-submodules".to_string()));
        assert!(args.contains(&"--sparse".to_string()));
        assert!(dest.ends_with("mono"));
    }
}
