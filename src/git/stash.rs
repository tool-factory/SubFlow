use crate::git::GitError;
use crate::git::cmd::{
    run_git_checked, run_git_readonly, run_git_readonly_checked, validate_ref_arg,
};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StashEntry {
    pub reference: String,
    pub index: usize,
    pub relative_date: String,
    pub message: String,
}

fn parse_stash_index(reference: &str, fallback: usize) -> usize {
    reference
        .strip_prefix("stash@{")
        .and_then(|s| s.strip_suffix('}'))
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or(fallback)
}

fn parse_stash_list_output(stdout: &str) -> Vec<StashEntry> {
    let mut entries = Vec::new();
    for (idx, line) in stdout.lines().enumerate() {
        let parts: Vec<&str> = line.split('\x1f').collect();
        if parts.len() < 3 {
            continue;
        }
        let reference = parts[0].trim().to_string();
        let parsed_idx = parse_stash_index(&reference, idx);
        entries.push(StashEntry {
            reference,
            index: parsed_idx,
            relative_date: parts[1].trim().to_string(),
            message: parts[2].trim().to_string(),
        });
    }
    entries
}

pub fn list_stashes(repo: &Path) -> Result<Vec<StashEntry>, GitError> {
    let out = run_git_readonly(repo, ["stash", "list", "--format=%gd\x1f%cr\x1f%gs"])?;
    if !out.success() {
        return Err(GitError::CommandFailed {
            code: out.exit_code,
            stderr: out.stderr,
        });
    }

    Ok(parse_stash_list_output(&out.stdout))
}

pub fn show_stash_diff(repo: &Path, reference: &str) -> Result<String, GitError> {
    let r = validate_ref_arg(reference, "Stash reference")?;
    let with_untracked = run_git_readonly(repo, ["stash", "show", "-p", "--include-untracked", r])?;
    if with_untracked.success() {
        return Ok(with_untracked.stdout);
    }
    run_git_readonly_checked(repo, ["stash", "show", "-p", r])
}

pub fn save_stash(
    repo: &Path,
    message: Option<&str>,
    include_untracked: bool,
) -> Result<String, GitError> {
    let mut args: Vec<&str> = vec!["stash", "push"];
    if include_untracked {
        args.push("-u");
    }
    if let Some(msg) = message.map(str::trim).filter(|m| !m.is_empty()) {
        args.push("-m");
        args.push(msg);
    }
    run_git_checked(repo, args)
}

pub fn apply_stash(repo: &Path, reference: &str) -> Result<String, GitError> {
    let r = validate_ref_arg(reference, "Stash reference")?;
    run_git_checked(repo, ["stash", "apply", r])
}

pub fn pop_stash(repo: &Path, reference: &str) -> Result<String, GitError> {
    let r = validate_ref_arg(reference, "Stash reference")?;
    run_git_checked(repo, ["stash", "pop", r])
}

pub fn drop_stash(repo: &Path, reference: &str) -> Result<String, GitError> {
    let r = validate_ref_arg(reference, "Stash reference")?;
    run_git_checked(repo, ["stash", "drop", r])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_stash_index_and_list_output() {
        assert_eq!(parse_stash_index("stash@{0}", 99), 0);
        assert_eq!(parse_stash_index("stash@{14}", 99), 14);
        assert_eq!(parse_stash_index("bad-ref", 7), 7);

        let raw = "stash@{0}\x1f5 minutes ago\x1fWIP on main: abc\nstash@{3}\x1f2 days ago\x1fOn feat: msg\nbadline\n";
        let entries = parse_stash_list_output(raw);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].index, 0);
        assert_eq!(entries[0].reference, "stash@{0}");
        assert_eq!(entries[1].index, 3);
        assert_eq!(entries[1].message, "On feat: msg");
    }
}
