use crate::git::cmd::{
    remove_path_force, run_git, run_git_checked, run_git_readonly, run_git_readonly_bytes,
    run_git_readonly_checked, run_git_with_stdin_checked, validate_ref_arg,
    validate_relative_subpath,
};
use crate::git::{ChangeKind, FileChange, GitError};
use std::collections::HashSet;
use std::io::Read;
use std::path::Path;

const MAX_UNTRACKED_PREVIEW_BYTES: usize = 256 * 1024;
const MAX_WORD_DIFF_TOKENS: usize = 256;
const NO_NEWLINE_MARKER: &[u8] = b"\\ No newline at end of file";

fn parse_status_char(c: char) -> Option<ChangeKind> {
    match c {
        'A' => Some(ChangeKind::Added),
        'M' => Some(ChangeKind::Modified),
        'D' => Some(ChangeKind::Deleted),
        'R' => Some(ChangeKind::Renamed),
        'C' => Some(ChangeKind::Copied),
        'T' => Some(ChangeKind::TypeChanged),
        'U' => Some(ChangeKind::Unmerged),
        '?' => Some(ChangeKind::Untracked),
        _ => None,
    }
}

fn is_unmerged_pair(x: char, y: char) -> bool {
    matches!(
        (x, y),
        ('D', 'D') | ('A', 'U') | ('U', 'D') | ('U', 'A') | ('D', 'U') | ('A', 'A') | ('U', 'U')
    )
}

/// Parse NUL-delimited `git status --porcelain=v1 -uall -z` output into structured `FileChange` records.
fn parse_status_porcelain_z(out: &str) -> Vec<FileChange> {
    let mut changes = Vec::new();
    let mut tokens = out.split('\0');

    while let Some(record) = tokens.next() {
        if record.len() < 4 {
            continue;
        }
        let mut chars = record.chars();
        let x = chars.next().unwrap_or(' ');
        let y = chars.next().unwrap_or(' ');
        let _space = chars.next();
        let path = chars.as_str().to_string();

        // With `-z`, rename/copy records emit a second NUL-delimited `orig_path` entry.
        let orig_path = if x == 'R' || x == 'C' || y == 'R' || y == 'C' {
            tokens
                .next()
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        } else {
            None
        };

        if x == '?' && y == '?' {
            changes.push(FileChange {
                path,
                orig_path: None,
                index_status: None,
                worktree_status: Some(ChangeKind::Untracked),
            });
        } else if is_unmerged_pair(x, y) {
            changes.push(FileChange {
                path,
                orig_path: None,
                index_status: None,
                worktree_status: Some(ChangeKind::Unmerged),
            });
        } else {
            changes.push(FileChange {
                path,
                orig_path,
                index_status: parse_status_char(x),
                worktree_status: parse_status_char(y),
            });
        }
    }

    changes
}

/// List staged, unstaged, and untracked file changes inside a repository or submodule.
/// Uses `-z` so non-ASCII filenames, spaces, and literal `" -> "` in filenames are never corrupted.
pub fn get_changes(repo_path: &Path) -> Result<Vec<FileChange>, GitError> {
    let out = run_git_readonly_checked(repo_path, ["status", "--porcelain=v1", "-uall", "-z"])?;
    Ok(parse_status_porcelain_z(&out))
}

/// Fetch unified diff for a specific file inside `repo_path`.
pub fn get_file_diff(
    repo_path: &Path,
    file_path: &str,
    staged: bool,
    is_untracked: bool,
) -> Result<String, GitError> {
    if is_untracked {
        let full = repo_path.join(file_path);
        if full.is_dir() {
            return Ok(format!(
                "Untracked directory or nested repository: {file_path}\n(Directory preview is not shown as a textual file diff.)"
            ));
        }

        let file = std::fs::File::open(&full)?;
        let total_size = file.metadata().map(|m| m.len()).ok();
        let mut bytes = Vec::new();
        file.take((MAX_UNTRACKED_PREVIEW_BYTES + 1) as u64)
            .read_to_end(&mut bytes)?;

        if bytes.iter().take(4096).any(|&b| b == 0) {
            let size_label = total_size
                .map(|s| format!("{s} bytes"))
                .unwrap_or_else(|| format!("{} bytes", bytes.len()));
            return Ok(format!("Binary untracked file ({size_label})"));
        }
        let truncated = bytes.len() > MAX_UNTRACKED_PREVIEW_BYTES;
        let slice = if truncated {
            &bytes[..MAX_UNTRACKED_PREVIEW_BYTES]
        } else {
            &bytes
        };
        let text = String::from_utf8_lossy(slice);
        let mut out = format!("--- /dev/null\n+++ b/{file_path}\n@@ -0,0 +1 @@ (untracked)\n");
        for line in text.lines() {
            out.push('+');
            out.push_str(line);
            out.push('\n');
        }
        if truncated {
            out.push_str("\n... (file truncated at 256 KB) ...\n");
        }
        return Ok(out);
    }

    let args = if staged {
        vec!["diff", "--cached", "--", file_path]
    } else {
        vec!["diff", "--", file_path]
    };
    let out = run_git_readonly(repo_path, args)?;
    if out.success() {
        if out.stdout.trim().is_empty() {
            Ok("(No textual diff available)".into())
        } else {
            Ok(out.stdout)
        }
    } else {
        Err(GitError::CommandFailed {
            code: out.exit_code,
            stderr: out.stderr,
        })
    }
}

pub fn stage_file(repo_path: &Path, file_path: &str) -> Result<(), GitError> {
    run_git_checked(repo_path, ["add", "--", file_path])?;
    Ok(())
}

fn has_valid_head(repo_path: &Path) -> Result<bool, GitError> {
    let out = run_git_readonly(repo_path, ["rev-parse", "--verify", "--quiet", "HEAD"])?;
    Ok(out.success())
}

pub fn unstage_file(repo_path: &Path, file_path: &str) -> Result<(), GitError> {
    unstage_file_with_orig(repo_path, file_path, None)
}

/// Unstage `path` (and `orig_path` when provided for staged renames/copies) so both index
/// entries are cleanly restored together.
pub fn unstage_file_with_orig(
    repo_root: &Path,
    path: &str,
    orig_path: Option<&str>,
) -> Result<(), GitError> {
    let orig = orig_path.filter(|s| !s.is_empty() && *s != path);
    if has_valid_head(repo_root)? {
        let mut restore_args = vec!["restore", "--staged", "--"];
        if let Some(o) = orig {
            restore_args.push(o);
        }
        restore_args.push(path);
        let res = run_git(repo_root, &restore_args)?;
        if res.success() {
            return Ok(());
        }

        let mut reset_args = vec!["reset", "HEAD", "--"];
        if let Some(o) = orig {
            reset_args.push(o);
        }
        reset_args.push(path);
        run_git_checked(repo_root, &reset_args)?;
        Ok(())
    } else {
        let mut rm_args = vec!["rm", "--cached", "--ignore-unmatch", "--"];
        if let Some(o) = orig {
            rm_args.push(o);
        }
        rm_args.push(path);
        run_git_checked(repo_root, &rm_args)?;
        Ok(())
    }
}

pub fn stage_all(repo_path: &Path) -> Result<(), GitError> {
    run_git_checked(repo_path, ["add", "-A"])?;
    Ok(())
}

pub fn unstage_all(repo_path: &Path) -> Result<(), GitError> {
    if has_valid_head(repo_path)? {
        run_git_checked(repo_path, ["reset", "HEAD"])?;
        Ok(())
    } else {
        run_git_checked(repo_path, ["rm", "-r", "--cached", "--ignore-unmatch", "."])?;
        Ok(())
    }
}

pub fn discard_file(repo_path: &Path, file_path: &str, is_untracked: bool) -> Result<(), GitError> {
    if is_untracked {
        let full = repo_path.join(file_path);
        remove_path_force(&full)?;
        return Ok(());
    }
    run_git_checked(repo_path, ["checkout", "--", file_path])?;
    Ok(())
}

pub fn commit(repo_path: &Path, message: &str) -> Result<String, GitError> {
    commit_with_options(repo_path, message, false)
}

/// Commit staged changes (or amend `HEAD` when `amend == true`).
pub fn commit_with_options(
    repo_path: &Path,
    message: &str,
    amend: bool,
) -> Result<String, GitError> {
    commit_with_extended_options(repo_path, message, amend, false, false)
}

/// Commit staged changes with optional `--amend`, `-S` (sign), and `--no-verify` flags.
pub fn commit_with_extended_options(
    repo_path: &Path,
    message: &str,
    amend: bool,
    sign: bool,
    no_verify: bool,
) -> Result<String, GitError> {
    let msg = message.trim();
    if msg.is_empty() {
        return Err(GitError::InvalidCommand(
            "Commit message cannot be empty".into(),
        ));
    }
    let mut args: Vec<&str> = vec!["commit"];
    if amend {
        args.push("--amend");
    }
    if sign {
        args.push("-S");
    }
    if no_verify {
        args.push("--no-verify");
    }
    args.push("-m");
    args.push(msg);
    run_git_checked(repo_path, args)
}

/// Return the full commit message (`%B`) of `HEAD`.
pub fn head_commit_message(repo_path: &Path) -> Result<String, GitError> {
    let out = run_git_readonly_checked(repo_path, ["log", "-1", "--format=%B"])?;
    Ok(out.trim_end_matches(['\r', '\n']).to_string())
}

/// Return `true` if `HEAD` is an ancestor of its upstream tracking branch (`@{u}`).
pub fn is_head_pushed_to_upstream(repo_path: &Path) -> bool {
    run_git_readonly(repo_path, ["merge-base", "--is-ancestor", "HEAD", "@{u}"])
        .is_ok_and(|out| out.success())
}

/// Kind of line inside a parsed unified diff hunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParsedLineKind {
    Context,
    Addition,
    Deletion,
}

/// A single line inside a parsed unified diff hunk, preserving raw bytes (including trailing `\r`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedDiffLine {
    pub kind: ParsedLineKind,
    pub old_lineno: Option<usize>,
    pub new_lineno: Option<usize>,
    pub raw: Vec<u8>,
    pub text: String,
    pub no_newline_eof: bool,
}

/// A single `@@ -a,b +c,d @@` hunk within a parsed unified diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffHunk {
    pub index: usize,
    pub header: String,
    pub old_start: usize,
    pub old_count: usize,
    pub new_start: usize,
    pub new_count: usize,
    pub lines: Vec<ParsedDiffLine>,
}

/// Structured raw-byte representation of a single-file unified diff.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedDiff {
    pub header_lines: Vec<Vec<u8>>,
    pub hunks: Vec<DiffHunk>,
    pub is_binary: bool,
    pub is_new_file: bool,
    pub is_deleted_file: bool,
}

/// An inline word-diff text segment with emphasis flag for changed tokens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineSpan {
    pub text: String,
    pub emphasized: bool,
}

/// Target for applying a synthesized unified diff patch via `git apply`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatchTarget {
    StageIndex,
    UnstageIndex,
    DiscardWorktree,
}

/// A file entry returned by `git diff --name-status -z` between two refs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefDiffEntry {
    pub status: String,
    pub path: String,
}

fn strip_trailing_cr(line: &[u8]) -> &[u8] {
    line.strip_suffix(b"\r").unwrap_or(line)
}

fn parse_hunk_range(part: &str) -> Option<(usize, usize)> {
    if let Some((start, count)) = part.split_once(',') {
        Some((start.parse().ok()?, count.parse().ok()?))
    } else {
        Some((part.parse().ok()?, 1))
    }
}

fn parse_hunk_header(line: &[u8]) -> Option<(usize, usize, usize, usize)> {
    let text = std::str::from_utf8(strip_trailing_cr(line)).ok()?;
    let rest = text.strip_prefix("@@ -")?;
    let end = rest.find(" @@")?;
    let range_part = &rest[..end];
    let (old_part, new_part) = range_part.split_once(' ')?;
    let new_part = new_part.strip_prefix('+')?;
    let (old_start, old_count) = parse_hunk_range(old_part)?;
    let (new_start, new_count) = parse_hunk_range(new_part)?;
    Some((old_start, old_count, new_start, new_count))
}

/// Parse raw unified diff bytes into structured headers, hunks, and lines while preserving
/// exact `\r` bytes and `\ No newline at end of file` markers.
pub fn parse_unified_diff_bytes(raw: &[u8]) -> ParsedDiff {
    if raw.is_empty() {
        return ParsedDiff::default();
    }

    let mut raw_lines: Vec<&[u8]> = Vec::new();
    let mut start = 0usize;
    for (idx, &b) in raw.iter().enumerate() {
        if b == b'\n' {
            raw_lines.push(&raw[start..idx]);
            start = idx + 1;
        }
    }
    if start < raw.len() {
        raw_lines.push(&raw[start..]);
    }

    let mut header_lines: Vec<Vec<u8>> = Vec::new();
    let mut hunks: Vec<DiffHunk> = Vec::new();
    let mut is_binary = false;
    let mut is_new_file = false;
    let mut is_deleted_file = false;

    let mut current_hunk: Option<DiffHunk> = None;
    let mut old_line = 0usize;
    let mut new_line = 0usize;
    let mut seen_old = 0usize;
    let mut seen_new = 0usize;

    for line in raw_lines {
        if let Some((old_start, old_count, new_start, new_count)) = parse_hunk_header(line) {
            if let Some(finished) = current_hunk.take() {
                hunks.push(finished);
            }
            let header = String::from_utf8_lossy(strip_trailing_cr(line)).into_owned();
            current_hunk = Some(DiffHunk {
                index: hunks.len(),
                header,
                old_start,
                old_count,
                new_start,
                new_count,
                lines: Vec::new(),
            });
            old_line = old_start;
            new_line = new_start;
            seen_old = 0;
            seen_new = 0;
            continue;
        }

        if let Some(hunk) = current_hunk.as_mut() {
            if line.starts_with(b"\\") {
                if let Some(last) = hunk.lines.last_mut() {
                    last.no_newline_eof = true;
                }
                continue;
            }

            match line.first().copied() {
                Some(b'+') => {
                    let payload = &line[1..];
                    hunk.lines.push(ParsedDiffLine {
                        kind: ParsedLineKind::Addition,
                        old_lineno: None,
                        new_lineno: Some(new_line),
                        raw: payload.to_vec(),
                        text: String::from_utf8_lossy(strip_trailing_cr(payload)).into_owned(),
                        no_newline_eof: false,
                    });
                    new_line += 1;
                    seen_new += 1;
                }
                Some(b'-') => {
                    let payload = &line[1..];
                    hunk.lines.push(ParsedDiffLine {
                        kind: ParsedLineKind::Deletion,
                        old_lineno: Some(old_line),
                        new_lineno: None,
                        raw: payload.to_vec(),
                        text: String::from_utf8_lossy(strip_trailing_cr(payload)).into_owned(),
                        no_newline_eof: false,
                    });
                    old_line += 1;
                    seen_old += 1;
                }
                Some(b' ') => {
                    let payload = &line[1..];
                    hunk.lines.push(ParsedDiffLine {
                        kind: ParsedLineKind::Context,
                        old_lineno: Some(old_line),
                        new_lineno: Some(new_line),
                        raw: payload.to_vec(),
                        text: String::from_utf8_lossy(strip_trailing_cr(payload)).into_owned(),
                        no_newline_eof: false,
                    });
                    old_line += 1;
                    new_line += 1;
                    seen_old += 1;
                    seen_new += 1;
                }
                None | Some(b'\r')
                    if (line.is_empty() || line == b"\r")
                        && seen_old < hunk.old_count
                        && seen_new < hunk.new_count =>
                {
                    hunk.lines.push(ParsedDiffLine {
                        kind: ParsedLineKind::Context,
                        old_lineno: Some(old_line),
                        new_lineno: Some(new_line),
                        raw: line.to_vec(),
                        text: String::new(),
                        no_newline_eof: false,
                    });
                    old_line += 1;
                    new_line += 1;
                    seen_old += 1;
                    seen_new += 1;
                }
                _ => {}
            }
        } else {
            let trimmed = strip_trailing_cr(line);
            if trimmed.starts_with(b"Binary files ") || trimmed.starts_with(b"GIT binary patch") {
                is_binary = true;
            }
            if trimmed.starts_with(b"new file mode ") || trimmed == b"--- /dev/null" {
                is_new_file = true;
            }
            if trimmed.starts_with(b"deleted file mode ") || trimmed == b"+++ /dev/null" {
                is_deleted_file = true;
            }
            header_lines.push(line.to_vec());
        }
    }

    if let Some(finished) = current_hunk {
        hunks.push(finished);
    }

    ParsedDiff {
        header_lines,
        hunks,
        is_binary,
        is_new_file,
        is_deleted_file,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TokenClass {
    Ident,
    Whitespace,
    Punct,
}

fn char_token_class(c: char) -> TokenClass {
    if c.is_alphanumeric() || c == '_' {
        TokenClass::Ident
    } else if c.is_whitespace() {
        TokenClass::Whitespace
    } else {
        TokenClass::Punct
    }
}

fn tokenize_for_word_diff(s: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut iter = s.char_indices();
    let Some((mut start, first_ch)) = iter.next() else {
        return tokens;
    };
    let mut current_class = char_token_class(first_ch);
    for (idx, ch) in iter {
        let cls = char_token_class(ch);
        if cls != current_class {
            tokens.push(&s[start..idx]);
            start = idx;
            current_class = cls;
        }
    }
    tokens.push(&s[start..]);
    tokens
}

fn push_inline_span(spans: &mut Vec<InlineSpan>, text: &str, emphasized: bool) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = spans.last_mut()
        && last.emphasized == emphasized
    {
        last.text.push_str(text);
    } else {
        spans.push(InlineSpan {
            text: text.to_string(),
            emphasized,
        });
    }
}

/// Compute token-level intra-line diff spans for a deleted/added line pair.
/// Falls back cleanly to single unemphasized spans if either side exceeds 256 tokens.
pub fn compute_word_diff_spans(
    old_line: &str,
    new_line: &str,
) -> (Vec<InlineSpan>, Vec<InlineSpan>) {
    let single_unemphasized = |s: &str| {
        if s.is_empty() {
            Vec::new()
        } else {
            vec![InlineSpan {
                text: s.to_string(),
                emphasized: false,
            }]
        }
    };

    if old_line == new_line {
        return (single_unemphasized(old_line), single_unemphasized(new_line));
    }

    let old_tokens = tokenize_for_word_diff(old_line);
    let new_tokens = tokenize_for_word_diff(new_line);
    if old_tokens.len() > MAX_WORD_DIFF_TOKENS || new_tokens.len() > MAX_WORD_DIFF_TOKENS {
        return (single_unemphasized(old_line), single_unemphasized(new_line));
    }

    let n = old_tokens.len();
    let m = new_tokens.len();
    let cols = m + 1;
    let mut dp = vec![0u16; (n + 1) * cols];

    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i * cols + j] = if old_tokens[i] == new_tokens[j] {
                dp[(i + 1) * cols + (j + 1)] + 1
            } else {
                dp[(i + 1) * cols + j].max(dp[i * cols + (j + 1)])
            };
        }
    }

    let mut old_spans = Vec::new();
    let mut new_spans = Vec::new();
    let mut i = 0usize;
    let mut j = 0usize;

    while i < n && j < m {
        if old_tokens[i] == new_tokens[j] {
            push_inline_span(&mut old_spans, old_tokens[i], false);
            push_inline_span(&mut new_spans, new_tokens[j], false);
            i += 1;
            j += 1;
        } else if dp[(i + 1) * cols + j] >= dp[i * cols + (j + 1)] {
            push_inline_span(&mut old_spans, old_tokens[i], true);
            i += 1;
        } else {
            push_inline_span(&mut new_spans, new_tokens[j], true);
            j += 1;
        }
    }
    while i < n {
        push_inline_span(&mut old_spans, old_tokens[i], true);
        i += 1;
    }
    while j < m {
        push_inline_span(&mut new_spans, new_tokens[j], true);
        j += 1;
    }

    (old_spans, new_spans)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiffOptions {
    pub ignore_whitespace: bool,
    pub context_lines: u32,
}

impl Default for DiffOptions {
    fn default() -> Self {
        Self {
            ignore_whitespace: false,
            context_lines: 3,
        }
    }
}

/// Fetch exact raw unified diff bytes for a tracked file (preserving CRLF and exact headers).
pub fn get_file_diff_bytes(
    repo_path: &Path,
    file_path: &str,
    staged: bool,
) -> Result<Vec<u8>, GitError> {
    get_file_diff_bytes_with_options(repo_path, file_path, staged, DiffOptions::default())
}

/// Fetch raw unified diff bytes with configurable whitespace and context-line options.
pub fn get_file_diff_bytes_with_options(
    repo_path: &Path,
    file_path: &str,
    staged: bool,
    opts: DiffOptions,
) -> Result<Vec<u8>, GitError> {
    get_file_diff_bytes_with_options_and_orig(repo_path, file_path, staged, opts, None)
}

/// Fetch raw unified diff bytes with configurable whitespace and context-line options,
/// passing both `orig_path` and `file_path` for staged renames/copies so `git diff --cached`
/// preserves rename pairing instead of rendering a detached full-file addition.
pub fn get_file_diff_bytes_with_options_and_orig(
    repo_path: &Path,
    file_path: &str,
    staged: bool,
    opts: DiffOptions,
    orig_path: Option<&str>,
) -> Result<Vec<u8>, GitError> {
    let mut args: Vec<String> = vec!["diff".into()];
    if staged {
        args.push("--cached".into());
    }
    if opts.ignore_whitespace {
        args.push("-w".into());
    }
    args.push(format!("-U{}", opts.context_lines));
    args.extend([
        "--no-color".into(),
        "--no-ext-diff".into(),
        "--no-textconv".into(),
        "--src-prefix=a/".into(),
        "--dst-prefix=b/".into(),
        "--".into(),
    ]);
    if staged && let Some(orig) = orig_path.filter(|s| !s.is_empty() && *s != file_path) {
        args.push(orig.to_string());
    }
    args.push(file_path.to_string());
    run_git_readonly_bytes(repo_path, args)
}

fn append_diff_line(out: &mut Vec<u8>, prefix: u8, raw: &[u8], no_newline_eof: bool) {
    out.push(prefix);
    out.extend_from_slice(raw);
    out.push(b'\n');
    if no_newline_eof {
        out.extend_from_slice(NO_NEWLINE_MARKER);
        out.push(b'\n');
    }
}

/// Synthesize a byte-exact unified diff patch containing a single hunk from `parsed`.
pub fn build_hunk_patch(parsed: &ParsedDiff, hunk_idx: usize) -> Result<Vec<u8>, GitError> {
    if parsed.is_binary {
        return Err(GitError::InvalidCommand(
            "Cannot build hunk patch for a binary file.".into(),
        ));
    }
    if parsed.header_lines.is_empty() {
        return Err(GitError::InvalidCommand(
            "Diff is missing file headers.".into(),
        ));
    }
    let hunk = parsed.hunks.get(hunk_idx).ok_or_else(|| {
        GitError::InvalidCommand(format!(
            "Hunk index {hunk_idx} out of range ({} hunks).",
            parsed.hunks.len()
        ))
    })?;

    let mut patch = Vec::new();
    for header in &parsed.header_lines {
        patch.extend_from_slice(header);
        patch.push(b'\n');
    }
    patch.extend_from_slice(hunk.header.as_bytes());
    patch.push(b'\n');

    for line in &hunk.lines {
        let prefix = match line.kind {
            ParsedLineKind::Context => b' ',
            ParsedLineKind::Addition => b'+',
            ParsedLineKind::Deletion => b'-',
        };
        append_diff_line(&mut patch, prefix, &line.raw, line.no_newline_eof);
    }

    Ok(patch)
}

/// Synthesize a byte-exact unified diff patch for a subset of changed lines inside one hunk.
/// Use `reverse = false` when staging forward (`PatchTarget::StageIndex`), and `reverse = true`
/// when unstaging or discarding in reverse (`PatchTarget::UnstageIndex` / `DiscardWorktree`).
pub fn build_line_selection_patch(
    parsed: &ParsedDiff,
    hunk_idx: usize,
    selected_line_indices: &HashSet<usize>,
    reverse: bool,
) -> Result<Vec<u8>, GitError> {
    if parsed.is_binary {
        return Err(GitError::InvalidCommand(
            "Cannot build line-selection patch for a binary file.".into(),
        ));
    }
    if parsed.is_new_file {
        return Err(GitError::InvalidCommand(
            "Partial line selection is not supported for newly added files; stage or unstage the whole file or hunk instead.".into(),
        ));
    }
    if parsed.is_deleted_file {
        return Err(GitError::InvalidCommand(
            "Partial line selection is not supported for deleted files; stage or unstage the whole file or hunk instead.".into(),
        ));
    }
    if parsed.header_lines.is_empty() {
        return Err(GitError::InvalidCommand(
            "Diff is missing file headers.".into(),
        ));
    }
    let hunk = parsed.hunks.get(hunk_idx).ok_or_else(|| {
        GitError::InvalidCommand(format!(
            "Hunk index {hunk_idx} out of range ({} hunks).",
            parsed.hunks.len()
        ))
    })?;

    let mut body = Vec::new();
    let mut old_count = 0usize;
    let mut new_count = 0usize;
    let mut has_change = false;

    for (idx, line) in hunk.lines.iter().enumerate() {
        let selected = selected_line_indices.contains(&idx);
        match line.kind {
            ParsedLineKind::Context => {
                append_diff_line(&mut body, b' ', &line.raw, line.no_newline_eof);
                old_count += 1;
                new_count += 1;
            }
            ParsedLineKind::Addition => {
                if selected {
                    append_diff_line(&mut body, b'+', &line.raw, line.no_newline_eof);
                    new_count += 1;
                    has_change = true;
                } else if reverse {
                    append_diff_line(&mut body, b' ', &line.raw, line.no_newline_eof);
                    old_count += 1;
                    new_count += 1;
                }
            }
            ParsedLineKind::Deletion => {
                if selected {
                    append_diff_line(&mut body, b'-', &line.raw, line.no_newline_eof);
                    old_count += 1;
                    has_change = true;
                } else if !reverse {
                    append_diff_line(&mut body, b' ', &line.raw, line.no_newline_eof);
                    old_count += 1;
                    new_count += 1;
                }
            }
        }
    }

    if !has_change {
        return Err(GitError::InvalidCommand(
            "No changed lines selected in hunk.".into(),
        ));
    }

    let old_start = if old_count == 0 {
        hunk.old_start
    } else {
        hunk.old_start.max(1)
    };
    let new_start = if new_count == 0 {
        hunk.new_start
    } else {
        hunk.new_start.max(1)
    };

    let mut patch = Vec::new();
    for header in &parsed.header_lines {
        patch.extend_from_slice(header);
        patch.push(b'\n');
    }
    patch.extend_from_slice(
        format!("@@ -{old_start},{old_count} +{new_start},{new_count} @@\n").as_bytes(),
    );
    patch.extend_from_slice(&body);
    Ok(patch)
}

/// Apply a synthesized unified diff patch to the index or worktree via `git apply`.
pub fn apply_patch(repo_path: &Path, patch: &[u8], target: PatchTarget) -> Result<(), GitError> {
    if patch.is_empty() {
        return Err(GitError::InvalidCommand("Patch cannot be empty.".into()));
    }
    let mut args = vec!["apply"];
    match target {
        PatchTarget::StageIndex => {
            args.push("--cached");
        }
        PatchTarget::UnstageIndex => {
            args.push("--cached");
            args.push("--reverse");
        }
        PatchTarget::DiscardWorktree => {
            args.push("--reverse");
        }
    }
    args.extend(["--unidiff-zero", "--whitespace=nowarn", "-"]);
    run_git_with_stdin_checked(repo_path, args, patch)?;
    Ok(())
}

/// Parse NUL-delimited `git diff --name-status -z` output, consuming 3 tokens
/// (`status\0old_path\0new_path\0`) for `R*`/`C*` records and 2 tokens for all other statuses.
pub fn parse_ref_diff_files_z(stdout: &str) -> Vec<RefDiffEntry> {
    let mut entries = Vec::new();
    let mut tokens = stdout.split('\0');

    while let Some(status) = tokens.next() {
        if status.is_empty() {
            continue;
        }
        if status.starts_with('R') || status.starts_with('C') {
            let Some(_old_path) = tokens.next() else {
                break;
            };
            let Some(new_path) = tokens.next() else {
                break;
            };
            if !new_path.is_empty() {
                entries.push(RefDiffEntry {
                    status: status.to_string(),
                    path: new_path.to_string(),
                });
            }
        } else {
            let Some(path) = tokens.next() else {
                break;
            };
            if !path.is_empty() {
                entries.push(RefDiffEntry {
                    status: status.to_string(),
                    path: path.to_string(),
                });
            }
        }
    }

    entries
}

/// List changed files between `base_ref` and `head_ref` (`...` when `three_dot`, `..` otherwise).
pub fn diff_files_between_refs(
    repo_path: &Path,
    base_ref: &str,
    head_ref: &str,
    three_dot: bool,
) -> Result<Vec<RefDiffEntry>, GitError> {
    let base = validate_ref_arg(base_ref, "Base ref")?;
    let head = validate_ref_arg(head_ref, "Head ref")?;
    let sep = if three_dot { "..." } else { ".." };
    let range = format!("{base}{sep}{head}");
    let out = run_git_readonly_checked(repo_path, ["diff", "--name-status", "-z", &range])?;
    Ok(parse_ref_diff_files_z(&out))
}

/// Fetch unified diff text between `base_ref` and `head_ref`, optionally filtered to a relative path.
pub fn diff_between_refs(
    repo_path: &Path,
    base_ref: &str,
    head_ref: &str,
    three_dot: bool,
    file_filter: Option<&str>,
) -> Result<String, GitError> {
    diff_between_refs_with_options(
        repo_path,
        base_ref,
        head_ref,
        three_dot,
        file_filter,
        DiffOptions::default(),
    )
}

/// Fetch unified diff text between `base_ref` and `head_ref` with configurable whitespace & context options.
pub fn diff_between_refs_with_options(
    repo_path: &Path,
    base_ref: &str,
    head_ref: &str,
    three_dot: bool,
    file_filter: Option<&str>,
    opts: DiffOptions,
) -> Result<String, GitError> {
    let base = validate_ref_arg(base_ref, "Base ref")?;
    let head = validate_ref_arg(head_ref, "Head ref")?;
    let sep = if three_dot { "..." } else { ".." };
    let range = format!("{base}{sep}{head}");

    let mut args: Vec<String> = vec!["diff".into()];
    if opts.ignore_whitespace {
        args.push("-w".into());
    }
    args.push(format!("-U{}", opts.context_lines));
    args.extend([
        "--no-color".into(),
        "--no-ext-diff".into(),
        "--submodule=log".into(),
        range,
    ]);
    if let Some(filter) = file_filter {
        let clean = validate_relative_subpath(filter, "File filter")?;
        args.push("--".into());
        args.push(clean);
    }

    run_git_readonly_checked(repo_path, args)
}

/// List local branches inside `repo_path`.
pub fn list_branches(repo_path: &Path) -> Result<Vec<String>, GitError> {
    let out = run_git_readonly_checked(repo_path, ["branch", "--format=%(refname:short)"])?;
    Ok(out
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(ToOwned::to_owned)
        .collect())
}

pub fn checkout_branch(repo_path: &Path, branch: &str) -> Result<String, GitError> {
    let b = validate_ref_arg(branch, "Branch name")?;
    run_git_checked(repo_path, ["checkout", b, "--"])
}

/// Return short commit log between `old_sha` and `new_sha` inside a submodule (for Pointer Sync).
pub fn commit_log_between(
    submodule_path: &Path,
    old_sha: &str,
    new_sha: &str,
) -> Result<Vec<String>, GitError> {
    if old_sha.trim().is_empty() || new_sha.trim().is_empty() {
        return Ok(Vec::new());
    }
    let old = validate_ref_arg(old_sha, "Old commit SHA")?;
    let new = validate_ref_arg(new_sha, "New commit SHA")?;
    let range = format!("{old}..{new}");
    let out = run_git_readonly(submodule_path, ["log", "--oneline", "-n", "10", &range])?;
    if out.success() {
        Ok(out.stdout.lines().map(ToOwned::to_owned).collect())
    } else {
        Ok(Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_status_porcelain_z_all_kinds_renames_unmerged_and_utf8() {
        let raw = concat!(
            "A  added.rs\0",
            " M modified.rs\0",
            "MM both.rs\0",
            "?? untracked -> arrow 🚀.txt\0",
            "R  new_name.rs\0old_name.rs\0",
            "C  copy_dst.rs\0copy_src.rs\0",
            "UU conflict_uu.rs\0",
            "AA conflict_aa.rs\0",
            "DD conflict_dd.rs\0",
            "AU conflict_au.rs\0",
            "UD conflict_ud.rs\0",
            "UA conflict_ua.rs\0",
            "DU conflict_du.rs\0",
            "bad\0",
        );

        let changes = parse_status_porcelain_z(raw);
        assert_eq!(
            changes.len(),
            13,
            "rename/copy orig paths and short garbage must not become entries"
        );

        assert_eq!(changes[0].path, "added.rs");
        assert!(changes[0].is_staged() && !changes[0].is_unstaged());

        assert_eq!(changes[1].path, "modified.rs");
        assert!(!changes[1].is_staged() && changes[1].is_unstaged());

        assert_eq!(changes[2].path, "both.rs");
        assert!(changes[2].is_staged() && changes[2].is_unstaged());

        assert_eq!(changes[3].path, "untracked -> arrow 🚀.txt");
        assert!(changes[3].is_untracked());

        assert_eq!(changes[4].path, "new_name.rs");
        assert_eq!(changes[4].index_status, Some(ChangeKind::Renamed));

        assert_eq!(changes[5].path, "copy_dst.rs");
        assert_eq!(changes[5].index_status, Some(ChangeKind::Copied));

        for c in &changes[6..13] {
            assert_eq!(c.worktree_status, Some(ChangeKind::Unmerged));
            assert!(c.index_status.is_none());
        }
    }

    #[test]
    fn test_parse_unified_diff_bytes_crlf_linenos_no_newline_and_flags() {
        let raw = concat!(
            "diff --git a/demo.txt b/demo.txt\n",
            "index 1111111..2222222 100644\n",
            "--- a/demo.txt\n",
            "+++ b/demo.txt\n",
            "@@ -1,3 +1,3 @@ fn demo()\n",
            " alpha\r\n",
            "-beta\r\n",
            "+BETA\r\n",
            " gamma\r\n",
            "\\ No newline at end of file\n",
        )
        .as_bytes();

        let parsed = parse_unified_diff_bytes(raw);
        assert!(!parsed.is_binary);
        assert!(!parsed.is_new_file);
        assert!(!parsed.is_deleted_file);
        assert_eq!(parsed.header_lines.len(), 4);
        assert_eq!(parsed.hunks.len(), 1);

        let hunk = &parsed.hunks[0];
        assert_eq!(hunk.index, 0);
        assert_eq!(hunk.old_start, 1);
        assert_eq!(hunk.old_count, 3);
        assert_eq!(hunk.new_start, 1);
        assert_eq!(hunk.new_count, 3);
        assert_eq!(hunk.lines.len(), 4);

        assert_eq!(hunk.lines[0].kind, ParsedLineKind::Context);
        assert_eq!(hunk.lines[0].old_lineno, Some(1));
        assert_eq!(hunk.lines[0].new_lineno, Some(1));
        assert_eq!(hunk.lines[0].raw, b"alpha\r");
        assert_eq!(hunk.lines[0].text, "alpha");
        assert!(!hunk.lines[0].no_newline_eof);

        assert_eq!(hunk.lines[1].kind, ParsedLineKind::Deletion);
        assert_eq!(hunk.lines[1].old_lineno, Some(2));
        assert_eq!(hunk.lines[1].new_lineno, None);
        assert_eq!(hunk.lines[1].raw, b"beta\r");
        assert_eq!(hunk.lines[1].text, "beta");

        assert_eq!(hunk.lines[2].kind, ParsedLineKind::Addition);
        assert_eq!(hunk.lines[2].old_lineno, None);
        assert_eq!(hunk.lines[2].new_lineno, Some(2));
        assert_eq!(hunk.lines[2].raw, b"BETA\r");
        assert_eq!(hunk.lines[2].text, "BETA");

        assert_eq!(hunk.lines[3].kind, ParsedLineKind::Context);
        assert_eq!(hunk.lines[3].old_lineno, Some(3));
        assert_eq!(hunk.lines[3].new_lineno, Some(3));
        assert!(hunk.lines[3].no_newline_eof);

        // Binary, new, and deleted flags
        let bin = parse_unified_diff_bytes(
            b"diff --git a/img.png b/img.png\nBinary files a/img.png and b/img.png differ\n",
        );
        assert!(bin.is_binary);
        assert!(build_hunk_patch(&bin, 0).is_err());

        let git_bin = parse_unified_diff_bytes(
            b"diff --git a/img.bin b/img.bin\nGIT binary patch\nliteral 0\n",
        );
        assert!(git_bin.is_binary);

        let new_file = parse_unified_diff_bytes(
            b"diff --git a/a.txt b/a.txt\nnew file mode 100644\n--- /dev/null\n+++ b/a.txt\n@@ -0,0 +1 @@\n+hello\n",
        );
        assert!(new_file.is_new_file);
        assert!(!new_file.is_deleted_file);
        assert_eq!(new_file.hunks[0].new_count, 1);
        let sel = HashSet::from([0usize]);
        assert!(build_line_selection_patch(&new_file, 0, &sel, false).is_err());

        let del_file = parse_unified_diff_bytes(
            b"diff --git a/old.txt b/old.txt\ndeleted file mode 100644\n--- a/old.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-bye\n",
        );
        assert!(del_file.is_deleted_file);
        assert!(!del_file.is_new_file);
        assert!(build_line_selection_patch(&del_file, 0, &sel, true).is_err());
    }

    #[test]
    fn test_compute_word_diff_spans_and_token_cap_fallback() {
        let (old_spans, new_spans) =
            compute_word_diff_spans("let alpha = count + 1;", "let beta = count + 2;");
        assert_eq!(
            old_spans,
            vec![
                InlineSpan {
                    text: "let ".into(),
                    emphasized: false,
                },
                InlineSpan {
                    text: "alpha".into(),
                    emphasized: true,
                },
                InlineSpan {
                    text: " = count + ".into(),
                    emphasized: false,
                },
                InlineSpan {
                    text: "1".into(),
                    emphasized: true,
                },
                InlineSpan {
                    text: ";".into(),
                    emphasized: false,
                },
            ]
        );
        assert_eq!(
            new_spans,
            vec![
                InlineSpan {
                    text: "let ".into(),
                    emphasized: false,
                },
                InlineSpan {
                    text: "beta".into(),
                    emphasized: true,
                },
                InlineSpan {
                    text: " = count + ".into(),
                    emphasized: false,
                },
                InlineSpan {
                    text: "2".into(),
                    emphasized: true,
                },
                InlineSpan {
                    text: ";".into(),
                    emphasized: false,
                },
            ]
        );

        // Over 256 tokens triggers clean fallback to single unemphasized spans
        let long_old: String = (0..150).map(|i| format!("tok{i} ")).collect();
        let long_new: String = (0..150).map(|i| format!("alt{i} ")).collect();
        let (fb_old, fb_new) = compute_word_diff_spans(&long_old, &long_new);
        assert_eq!(fb_old.len(), 1);
        assert!(!fb_old[0].emphasized);
        assert_eq!(fb_old[0].text, long_old);
        assert_eq!(fb_new.len(), 1);
        assert!(!fb_new[0].emphasized);
        assert_eq!(fb_new[0].text, long_new);
    }

    #[test]
    fn test_build_hunk_and_line_selection_patches_forward_and_reverse() {
        let raw = concat!(
            "diff --git a/f.txt b/f.txt\n",
            "index 1111111..2222222 100644\n",
            "--- a/f.txt\n",
            "+++ b/f.txt\n",
            "@@ -1,3 +1,5 @@\n",
            " line1\r\n",
            "+addA\r\n",
            "+addB\r\n",
            "-line2\r\n",
            "+line2_mod\r\n",
            " line3\r\n",
        )
        .as_bytes();
        let parsed = parse_unified_diff_bytes(raw);

        // Full hunk patch matches original byte-for-byte
        let hunk_patch = build_hunk_patch(&parsed, 0).unwrap();
        assert_eq!(hunk_patch, raw);
        assert!(build_hunk_patch(&parsed, 1).is_err());

        // Forward: select only +addA (index 1); unselected -line2 becomes context, unselected + lines dropped
        let fwd = build_line_selection_patch(&parsed, 0, &HashSet::from([1]), false).unwrap();
        let expected_fwd = concat!(
            "diff --git a/f.txt b/f.txt\n",
            "index 1111111..2222222 100644\n",
            "--- a/f.txt\n",
            "+++ b/f.txt\n",
            "@@ -1,3 +1,4 @@\n",
            " line1\r\n",
            "+addA\r\n",
            " line2\r\n",
            " line3\r\n",
        )
        .as_bytes();
        assert_eq!(fwd, expected_fwd);

        // Reverse: select only +addA (index 1); unselected + lines become context, unselected -line2 dropped
        let rev = build_line_selection_patch(&parsed, 0, &HashSet::from([1]), true).unwrap();
        let expected_rev = concat!(
            "diff --git a/f.txt b/f.txt\n",
            "index 1111111..2222222 100644\n",
            "--- a/f.txt\n",
            "+++ b/f.txt\n",
            "@@ -1,4 +1,5 @@\n",
            " line1\r\n",
            "+addA\r\n",
            " addB\r\n",
            " line2_mod\r\n",
            " line3\r\n",
        )
        .as_bytes();
        assert_eq!(rev, expected_rev);

        // Selecting only context lines fails cleanly
        assert!(build_line_selection_patch(&parsed, 0, &HashSet::from([0]), false).is_err());
    }

    #[test]
    fn test_parse_ref_diff_files_z_renames_copies_and_alignment() {
        let raw = concat!(
            "M\0src/lib.rs\0",
            "R100\0old path/file.rs\0new path/file.rs\0",
            "C095\0src/orig.rs\0src/copy.rs\0",
            "D\0removed.txt\0",
            "A\0added 🚀.txt\0",
        );
        let entries = parse_ref_diff_files_z(raw);
        assert_eq!(
            entries,
            vec![
                RefDiffEntry {
                    status: "M".into(),
                    path: "src/lib.rs".into(),
                },
                RefDiffEntry {
                    status: "R100".into(),
                    path: "new path/file.rs".into(),
                },
                RefDiffEntry {
                    status: "C095".into(),
                    path: "src/copy.rs".into(),
                },
                RefDiffEntry {
                    status: "D".into(),
                    path: "removed.txt".into(),
                },
                RefDiffEntry {
                    status: "A".into(),
                    path: "added 🚀.txt".into(),
                },
            ]
        );
    }

    fn assert_all_lines_crlf(bytes: &[u8]) {
        assert!(!bytes.is_empty());
        for (i, &b) in bytes.iter().enumerate() {
            if b == b'\n' {
                assert!(
                    i > 0 && bytes[i - 1] == b'\r',
                    "Found bare LF without CR at byte index {i}"
                );
            }
        }
    }

    #[test]
    fn test_temp_repo_crlf_hunk_line_stage_unstage_discard_amend_and_ref_compare() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path();

        run_git_checked(repo, ["init"]).unwrap();
        run_git_checked(repo, ["config", "user.name", "Test User"]).unwrap();
        run_git_checked(repo, ["config", "user.email", "test@example.com"]).unwrap();
        run_git_checked(repo, ["config", "commit.gpgsign", "false"]).unwrap();
        run_git_checked(repo, ["config", "core.autocrlf", "false"]).unwrap();
        run_git_checked(repo, ["config", "diff.renames", "true"]).unwrap();

        let initial_crlf = (1..=12)
            .map(|i| format!("line{i:02}\r\n"))
            .collect::<String>();
        std::fs::write(repo.join("crlf.txt"), initial_crlf.as_bytes()).unwrap();
        stage_file(repo, "crlf.txt").unwrap();
        commit_with_options(repo, "initial commit\n\ndetails", false).unwrap();

        assert_eq!(
            head_commit_message(repo).unwrap(),
            "initial commit\n\ndetails"
        );
        assert!(!is_head_pushed_to_upstream(repo));

        // Modify line 2 (two added lines) and line 11 (separate hunk) preserving CRLF
        let modified_crlf = concat!(
            "line01\r\n",
            "line02_a\r\n",
            "line02_b\r\n",
            "line03\r\n",
            "line04\r\n",
            "line05\r\n",
            "line06\r\n",
            "line07\r\n",
            "line08\r\n",
            "line09\r\n",
            "line10\r\n",
            "line11_mod\r\n",
            "line12\r\n",
        );
        std::fs::write(repo.join("crlf.txt"), modified_crlf.as_bytes()).unwrap();

        let raw_diff = get_file_diff_bytes(repo, "crlf.txt", false).unwrap();
        let parsed = parse_unified_diff_bytes(&raw_diff);
        assert!(!parsed.is_binary && !parsed.is_new_file && !parsed.is_deleted_file);
        assert_eq!(parsed.hunks.len(), 2);
        assert!(parsed.hunks[0].lines[0].raw.ends_with(b"\r"));
        assert!(!parsed.hunks[0].lines[0].text.contains('\r'));

        // 1. Stage second hunk only
        let hunk1_patch = build_hunk_patch(&parsed, 1).unwrap();
        apply_patch(repo, &hunk1_patch, PatchTarget::StageIndex).unwrap();
        let idx_after_hunk = run_git_readonly_bytes(repo, ["show", ":crlf.txt"]).unwrap();
        assert_all_lines_crlf(&idx_after_hunk);
        let idx_str = String::from_utf8(idx_after_hunk).unwrap();
        assert!(idx_str.contains("line11_mod\r\n"));
        assert!(idx_str.contains("line02\r\n"));
        assert!(!idx_str.contains("line02_a"));

        // 2. Partial-line stage: stage only +line02_a from the remaining unstaged hunk
        let unstaged_raw = get_file_diff_bytes(repo, "crlf.txt", false).unwrap();
        let unstaged_parsed = parse_unified_diff_bytes(&unstaged_raw);
        assert_eq!(unstaged_parsed.hunks.len(), 1);
        let add_a_idx = unstaged_parsed.hunks[0]
            .lines
            .iter()
            .position(|l| l.kind == ParsedLineKind::Addition && l.text == "line02_a")
            .expect("line02_a addition should exist");
        let line_stage_patch =
            build_line_selection_patch(&unstaged_parsed, 0, &HashSet::from([add_a_idx]), false)
                .unwrap();
        apply_patch(repo, &line_stage_patch, PatchTarget::StageIndex).unwrap();

        let idx_after_line = run_git_readonly_bytes(repo, ["show", ":crlf.txt"]).unwrap();
        assert_all_lines_crlf(&idx_after_line);
        let idx_line_str = String::from_utf8(idx_after_line).unwrap();
        assert!(idx_line_str.contains("line02\r\n"));
        assert!(idx_line_str.contains("line02_a\r\n"));
        assert!(!idx_line_str.contains("line02_b"));

        // 3. Partial-line unstage: unstage +line02_a from the staged diff
        let staged_raw = get_file_diff_bytes(repo, "crlf.txt", true).unwrap();
        let staged_parsed = parse_unified_diff_bytes(&staged_raw);
        let staged_add_a_idx = staged_parsed.hunks[0]
            .lines
            .iter()
            .position(|l| l.kind == ParsedLineKind::Addition && l.text == "line02_a")
            .expect("line02_a should be staged in hunk 0");
        let line_unstage_patch =
            build_line_selection_patch(&staged_parsed, 0, &HashSet::from([staged_add_a_idx]), true)
                .unwrap();
        apply_patch(repo, &line_unstage_patch, PatchTarget::UnstageIndex).unwrap();

        let idx_after_unstage = run_git_readonly_bytes(repo, ["show", ":crlf.txt"]).unwrap();
        assert_all_lines_crlf(&idx_after_unstage);
        let idx_unstage_str = String::from_utf8(idx_after_unstage).unwrap();
        assert!(!idx_unstage_str.contains("line02_a"));
        assert!(idx_unstage_str.contains("line11_mod\r\n"));

        // 4. Partial-line discard: discard +line02_b from worktree while keeping +line02_a
        let unstaged_raw2 = get_file_diff_bytes(repo, "crlf.txt", false).unwrap();
        let unstaged_parsed2 = parse_unified_diff_bytes(&unstaged_raw2);
        let add_b_idx = unstaged_parsed2.hunks[0]
            .lines
            .iter()
            .position(|l| l.kind == ParsedLineKind::Addition && l.text == "line02_b")
            .expect("line02_b addition should exist in unstaged diff");
        let line_discard_patch =
            build_line_selection_patch(&unstaged_parsed2, 0, &HashSet::from([add_b_idx]), true)
                .unwrap();
        apply_patch(repo, &line_discard_patch, PatchTarget::DiscardWorktree).unwrap();

        let wt_bytes = std::fs::read(repo.join("crlf.txt")).unwrap();
        assert_all_lines_crlf(&wt_bytes);
        let wt_str = String::from_utf8(wt_bytes).unwrap();
        assert!(wt_str.contains("line02_a\r\n"));
        assert!(!wt_str.contains("line02_b"));
        assert!(wt_str.contains("line11_mod\r\n"));

        // 5. Amend commit
        stage_all(repo).unwrap();
        commit_with_options(repo, "amended initial commit", true).unwrap();
        assert_eq!(head_commit_message(repo).unwrap(), "amended initial commit");
        let count = run_git_readonly_checked(repo, ["rev-list", "--count", "HEAD"]).unwrap();
        assert_eq!(count.trim(), "1");

        // 6. Ref-compare (including rename R100 and file filter validation)
        run_git_checked(repo, ["mv", "crlf.txt", "renamed.txt"]).unwrap();
        std::fs::write(repo.join("extra.txt"), "hello\nworld\n").unwrap();
        stage_all(repo).unwrap();
        commit_with_options(repo, "rename and add", false).unwrap();

        let files = diff_files_between_refs(repo, "HEAD~1", "HEAD", false).unwrap();
        assert!(
            files
                .iter()
                .any(|e| e.status.starts_with('R') && e.path == "renamed.txt"),
            "expected rename entry, got: {files:?}"
        );
        assert!(
            files
                .iter()
                .any(|e| e.status == "A" && e.path == "extra.txt"),
            "expected added entry, got: {files:?}"
        );

        let filtered = diff_between_refs(repo, "HEAD~1", "HEAD", false, Some("extra.txt")).unwrap();
        assert!(filtered.contains("+hello"));
        assert!(!filtered.contains("renamed.txt"));

        let three_dot = diff_between_refs(repo, "HEAD~1", "HEAD", true, None).unwrap();
        assert!(three_dot.contains("extra.txt"));

        assert!(diff_files_between_refs(repo, "--bad-flag", "HEAD", false).is_err());
        assert!(diff_between_refs(repo, "HEAD~1", "HEAD", false, Some("../escape.txt")).is_err());

        // 7. Verify LF partial-line stage/unstage/discard on `extra.txt`
        std::fs::write(repo.join("extra.txt"), "hello\nkeep_me\ndrop_me\nworld\n").unwrap();
        let lf_raw = get_file_diff_bytes(repo, "extra.txt", false).unwrap();
        let lf_parsed = parse_unified_diff_bytes(&lf_raw);
        let keep_idx = lf_parsed.hunks[0]
            .lines
            .iter()
            .position(|l| l.kind == ParsedLineKind::Addition && l.text == "keep_me")
            .unwrap();
        let lf_stage_patch =
            build_line_selection_patch(&lf_parsed, 0, &HashSet::from([keep_idx]), false).unwrap();
        apply_patch(repo, &lf_stage_patch, PatchTarget::StageIndex).unwrap();
        let lf_idx_bytes = run_git_readonly_bytes(repo, ["show", ":extra.txt"]).unwrap();
        assert_eq!(lf_idx_bytes, b"hello\nkeep_me\nworld\n");

        let lf_staged =
            parse_unified_diff_bytes(&get_file_diff_bytes(repo, "extra.txt", true).unwrap());
        let lf_unstage_idx = lf_staged.hunks[0]
            .lines
            .iter()
            .position(|l| l.kind == ParsedLineKind::Addition && l.text == "keep_me")
            .unwrap();
        let lf_unstage_patch =
            build_line_selection_patch(&lf_staged, 0, &HashSet::from([lf_unstage_idx]), true)
                .unwrap();
        apply_patch(repo, &lf_unstage_patch, PatchTarget::UnstageIndex).unwrap();
        assert_eq!(
            run_git_readonly_bytes(repo, ["show", ":extra.txt"]).unwrap(),
            b"hello\nworld\n"
        );

        let lf_unstaged =
            parse_unified_diff_bytes(&get_file_diff_bytes(repo, "extra.txt", false).unwrap());
        let drop_idx = lf_unstaged.hunks[0]
            .lines
            .iter()
            .position(|l| l.kind == ParsedLineKind::Addition && l.text == "drop_me")
            .unwrap();
        let lf_discard_patch =
            build_line_selection_patch(&lf_unstaged, 0, &HashSet::from([drop_idx]), true).unwrap();
        apply_patch(repo, &lf_discard_patch, PatchTarget::DiscardWorktree).unwrap();
        assert_eq!(
            std::fs::read(repo.join("extra.txt")).unwrap(),
            b"hello\nkeep_me\nworld\n"
        );

        // 8. Verify is_head_pushed_to_upstream via tracking ref (no external push transport needed)
        let head_sha = run_git_checked(repo, ["rev-parse", "HEAD"]).unwrap();
        let branch_name = run_git_checked(repo, ["symbolic-ref", "--short", "HEAD"])
            .unwrap()
            .trim()
            .to_string();
        run_git_checked(
            repo,
            [
                "config",
                "remote.origin.url",
                "https://example.com/local.git",
            ],
        )
        .unwrap();
        run_git_checked(
            repo,
            [
                "config",
                "remote.origin.fetch",
                "+refs/heads/*:refs/remotes/origin/*",
            ],
        )
        .unwrap();
        run_git_checked(
            repo,
            [
                "update-ref",
                &format!("refs/remotes/origin/{branch_name}"),
                head_sha.trim(),
            ],
        )
        .unwrap();
        run_git_checked(
            repo,
            ["branch", &format!("--set-upstream-to=origin/{branch_name}")],
        )
        .unwrap();
        assert!(is_head_pushed_to_upstream(repo));

        stage_all(repo).unwrap();
        commit_with_options(repo, "local unpushed commit", false).unwrap();
        assert!(!is_head_pushed_to_upstream(repo));
    }

    #[test]
    fn test_diff_options_ignore_whitespace_and_context_lines() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path();
        run_git_checked(repo, ["init"]).unwrap();
        run_git_checked(repo, ["config", "user.email", "t@example.com"]).unwrap();
        run_git_checked(repo, ["config", "user.name", "Tester"]).unwrap();

        let original = (1..=15)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        std::fs::write(repo.join("sample.txt"), &original).unwrap();
        stage_all(repo).unwrap();
        commit_with_options(repo, "init", false).unwrap();

        // Whitespace-only change on line 8
        let ws_only = original.replace("line 8", "line    8");
        std::fs::write(repo.join("sample.txt"), &ws_only).unwrap();

        let raw_default =
            get_file_diff_bytes_with_options(repo, "sample.txt", false, DiffOptions::default())
                .unwrap();
        assert!(!raw_default.is_empty());

        let raw_ignore_ws = get_file_diff_bytes_with_options(
            repo,
            "sample.txt",
            false,
            DiffOptions {
                ignore_whitespace: true,
                context_lines: 3,
            },
        )
        .unwrap();
        assert!(raw_ignore_ws.is_empty());

        // Real edit on line 8 with -U10 includes line 1 in context
        let edited = original.replace("line 8", "line EIGHT");
        std::fs::write(repo.join("sample.txt"), &edited).unwrap();
        let raw_u10 = get_file_diff_bytes_with_options(
            repo,
            "sample.txt",
            false,
            DiffOptions {
                ignore_whitespace: false,
                context_lines: 10,
            },
        )
        .unwrap();
        let u10_str = String::from_utf8_lossy(&raw_u10);
        assert!(u10_str.contains(" line 1"));
    }

    #[test]
    fn test_staged_rename_diff_and_unstage_with_orig_restores_both_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path();
        run_git_checked(repo, ["init", "-b", "main"]).unwrap();
        run_git_checked(repo, ["config", "user.email", "t@example.com"]).unwrap();
        run_git_checked(repo, ["config", "user.name", "Tester"]).unwrap();
        run_git_checked(repo, ["config", "commit.gpgsign", "false"]).unwrap();
        run_git_checked(repo, ["config", "diff.renames", "true"]).unwrap();

        let original = "alpha\nbeta\ngamma\ndelta\nepsilon\n";
        std::fs::write(repo.join("old_name.txt"), original).unwrap();
        stage_file(repo, "old_name.txt").unwrap();
        commit_with_options(repo, "initial", false).unwrap();

        // Stage a rename + minor edit
        run_git_checked(repo, ["mv", "old_name.txt", "new_name.txt"]).unwrap();
        std::fs::write(
            repo.join("new_name.txt"),
            "alpha\nbeta_mod\ngamma\ndelta\nepsilon\n",
        )
        .unwrap();
        stage_file(repo, "new_name.txt").unwrap();

        // Staged diff with orig_path preserves rename pairing
        let paired_raw = get_file_diff_bytes_with_options_and_orig(
            repo,
            "new_name.txt",
            true,
            DiffOptions::default(),
            Some("old_name.txt"),
        )
        .unwrap();
        let paired_text = String::from_utf8_lossy(&paired_raw);
        assert!(
            paired_text.contains("rename from old_name.txt")
                && paired_text.contains("rename to new_name.txt"),
            "expected paired rename headers, got:\n{paired_text}"
        );
        assert!(paired_text.contains("-beta\n+beta_mod"));

        // Unstage rename with orig_path cleanly unstages BOTH old_name.txt and new_name.txt
        unstage_file_with_orig(repo, "new_name.txt", Some("old_name.txt")).unwrap();
        let after = get_changes(repo).unwrap();
        assert!(
            after.iter().all(|c| !c.is_staged()),
            "expected zero staged entries after unstage_file_with_orig, got: {after:?}"
        );
        assert!(
            after
                .iter()
                .any(|c| c.path == "old_name.txt" && c.worktree_status == Some(ChangeKind::Deleted)),
            "expected unstaged deletion for old_name.txt, got: {after:?}"
        );
        assert!(
            after
                .iter()
                .any(|c| c.path == "new_name.txt" && c.is_untracked()),
            "expected untracked new_name.txt after unstaging rename, got: {after:?}"
        );
    }
}
