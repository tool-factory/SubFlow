use crate::git::GitError;
use crate::git::cmd::{
    run_git_readonly, run_git_readonly_checked, run_git_with_env_raw, validate_ref_arg,
};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SigStatus {
    Good,
    Bad,
    GoodUnknownValidity,
    ExpiredSig,
    ExpiredKey,
    RevokedKey,
    CannotCheck,
    #[default]
    Unsigned,
}

impl SigStatus {
    pub fn from_git_code(code: &str) -> Self {
        match code.trim() {
            "G" => SigStatus::Good,
            "B" => SigStatus::Bad,
            "U" => SigStatus::GoodUnknownValidity,
            "X" => SigStatus::ExpiredSig,
            "Y" => SigStatus::ExpiredKey,
            "R" => SigStatus::RevokedKey,
            "E" => SigStatus::CannotCheck,
            _ => SigStatus::Unsigned,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SigStatus::Good => "Verified",
            SigStatus::Bad => "Bad Signature",
            SigStatus::GoodUnknownValidity => "Valid (Untrusted Key)",
            SigStatus::ExpiredSig => "Expired Signature",
            SigStatus::ExpiredKey => "Expired Key",
            SigStatus::RevokedKey => "Revoked Key",
            SigStatus::CannotCheck => "Unverified (Missing Key)",
            SigStatus::Unsigned => "Unsigned",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitSignatureInfo {
    pub sha: String,
    pub status: SigStatus,
    pub signer: String,
    pub key_id: String,
    pub fingerprint: String,
    pub trust: String,
    pub raw_output: String,
    pub ssh_setup_hint: Option<String>,
}

pub fn parse_commit_signature_output(sha: &str, stdout: &str) -> CommitSignatureInfo {
    let mut parts = stdout.splitn(6, '\x1f');
    let code = parts.next().unwrap_or_default().trim();
    let signer = parts.next().unwrap_or_default().trim().to_string();
    let key_id = parts.next().unwrap_or_default().trim().to_string();
    let fingerprint = parts.next().unwrap_or_default().trim().to_string();
    let trust = parts.next().unwrap_or_default().trim().to_string();
    let raw_output = parts.next().unwrap_or_default().trim().to_string();

    let status = SigStatus::from_git_code(code);
    let ssh_setup_hint = if status == SigStatus::CannotCheck
        && raw_output
            .to_ascii_lowercase()
            .contains("allowedsignersfile")
    {
        Some(
            "Configure SSH signature verification via `git config --global gpg.ssh.allowedSignersFile ~/.ssh/allowed_signers`."
                .to_string(),
        )
    } else {
        None
    };

    CommitSignatureInfo {
        sha: sha.to_string(),
        status,
        signer,
        key_id,
        fingerprint,
        trust,
        raw_output,
        ssh_setup_hint,
    }
}

/// Lazily inspect a single commit's GPG/SSH/X.509 signature via `git show -s`.
pub fn get_commit_signature(repo: &Path, sha: &str) -> Result<CommitSignatureInfo, GitError> {
    let valid_sha = validate_ref_arg(sha, "Commit SHA")?;
    let out = run_git_readonly_checked(
        repo,
        [
            "show",
            "-s",
            "--format=%G?%x1f%GS%x1f%GK%x1f%GF%x1f%GT%x1f%GG",
            valid_sha,
        ],
    )?;
    Ok(parse_commit_signature_output(valid_sha, &out))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookEntry {
    pub name: String,
    pub path: PathBuf,
    pub enabled: bool,
    pub is_sample: bool,
    pub is_repo_tracked_hooks_path: bool,
    pub shebang: Option<String>,
    pub preview: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HooksInventory {
    pub effective_dir: PathBuf,
    pub core_hooks_path_origin: Option<String>,
    pub is_repo_tracked: bool,
    pub entries: Vec<HookEntry>,
}

fn read_hook_shebang_and_preview(path: &Path) -> (Option<String>, String) {
    let Ok(bytes) = std::fs::read(path) else {
        return (None, String::new());
    };
    let text = String::from_utf8_lossy(&bytes);
    let mut lines = text.lines();
    let first = lines.next().unwrap_or_default().trim();
    let shebang = if first.starts_with("#!") {
        Some(first.to_string())
    } else {
        None
    };
    let preview: String = text.lines().take(12).collect::<Vec<_>>().join("\n");
    (shebang, preview)
}

/// Inspect effective Git hooks for `repo` (respecting `core.hooksPath` and worktree `--git-path hooks`).
pub fn inspect_git_hooks(repo: &Path) -> Result<HooksInventory, GitError> {
    // Check `core.hooksPath` using unchecked env runner: exit code 1 with empty stdout means unset.
    let hooks_cfg_out = run_git_with_env_raw(
        repo,
        ["config", "--show-origin", "--get", "core.hooksPath"],
        &[("GIT_OPTIONAL_LOCKS", "0")],
    )?;

    let (effective_dir, core_hooks_path_origin, is_repo_tracked) = if hooks_cfg_out.status.success()
    {
        let line = String::from_utf8_lossy(&hooks_cfg_out.stdout)
            .trim()
            .to_string();
        let (origin, raw_path) = match line.split_once('\t') {
            Some((o, p)) => (Some(o.trim().to_string()), p.trim().to_string()),
            None => (None, line),
        };
        let p = PathBuf::from(&raw_path);
        let resolved = if p.is_absolute() { p } else { repo.join(&p) };
        // Repo-tracked hooks directories (e.g. `.husky`, `.githooks`) live inside the worktree.
        let tracked = resolved.starts_with(repo) && !resolved.starts_with(repo.join(".git"));
        (resolved, origin, tracked)
    } else {
        // Exit code 1 with empty stdout means `core.hooksPath` is unset; fall back to `--git-path hooks`.
        let git_hooks_raw = run_git_readonly(repo, ["rev-parse", "--git-path", "hooks"])?;
        let raw = git_hooks_raw.stdout.trim();
        let p = PathBuf::from(raw);
        let resolved = if p.is_absolute() { p } else { repo.join(p) };
        (resolved, None, false)
    };

    let mut entries = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&effective_dir) {
        for item in rd.flatten() {
            let path = item.path();
            if !path.is_file() {
                continue;
            }
            let file_name = item.file_name().to_string_lossy().into_owned();
            let is_sample = file_name.ends_with(".sample");
            let is_disabled = file_name.ends_with(".disabled");
            let base_name = if let Some(s) = file_name.strip_suffix(".disabled") {
                s.to_string()
            } else {
                file_name.clone()
            };
            let (shebang, preview) = read_hook_shebang_and_preview(&path);
            let enabled = !is_sample && !is_disabled && shebang.is_some();

            entries.push(HookEntry {
                name: base_name,
                path,
                enabled,
                is_sample,
                is_repo_tracked_hooks_path: is_repo_tracked,
                shebang,
                preview,
            });
        }
    }

    entries.sort_by(|a, b| {
        a.is_sample
            .cmp(&b.is_sample)
            .then_with(|| a.name.cmp(&b.name))
    });

    Ok(HooksInventory {
        effective_dir,
        core_hooks_path_origin,
        is_repo_tracked,
        entries,
    })
}

/// Enable or disable a local `.git/hooks/<name>` script by renaming `<name>` <-> `<name>.disabled`.
/// Refuses to mutate repo-tracked `core.hooksPath` hooks (`.husky`, `.githooks`, etc., `INV-2`).
pub fn toggle_local_hook(entry: &HookEntry, enable: bool) -> Result<PathBuf, GitError> {
    if entry.is_repo_tracked_hooks_path {
        return Err(GitError::InvalidCommand(
            "Refusing to modify repo-tracked hooks under core.hooksPath (read-only by design)."
                .into(),
        ));
    }
    if entry.is_sample {
        return Err(GitError::InvalidCommand(
            "Cannot toggle a .sample hook template directly.".into(),
        ));
    }

    let parent = entry
        .path
        .parent()
        .ok_or_else(|| GitError::InvalidCommand("Invalid hook file path".into()))?;
    let target = if enable {
        parent.join(&entry.name)
    } else {
        parent.join(format!("{}.disabled", entry.name))
    };

    if target == entry.path {
        return Ok(target);
    }
    if target.exists() {
        return Err(GitError::InvalidCommand(format!(
            "Target hook path already exists: {}",
            target.display()
        )));
    }
    std::fs::rename(&entry.path, &target)?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::cmd::run_git_checked;

    #[test]
    fn test_parse_commit_signature_multiline_gg_and_ssh_hint() {
        let raw = "E\x1fAlice\x1fKEY123\x1fFP456\x1fundefined\x1ferror: gpg.ssh.allowedSignersFile needs to be configured\nsecond raw line\n";
        let info = parse_commit_signature_output("abcdef1", raw);
        assert_eq!(info.status, SigStatus::CannotCheck);
        assert_eq!(info.signer, "Alice");
        assert_eq!(info.key_id, "KEY123");
        assert_eq!(info.fingerprint, "FP456");
        assert!(info.raw_output.contains("second raw line"));
        assert!(info.ssh_setup_hint.is_some());

        let good =
            parse_commit_signature_output("1234567", "G\x1fBob\x1fK\x1fF\x1fultimate\x1fgood sig");
        assert_eq!(good.status, SigStatus::Good);
        assert!(good.ssh_setup_hint.is_none());
    }

    #[test]
    fn test_inspect_git_hooks_unset_hooks_path_and_toggle_and_repo_tracked_guard() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path();
        run_git_checked(repo, ["init", "-b", "main"]).unwrap();

        let hooks_dir = repo.join(".git").join("hooks");
        std::fs::create_dir_all(&hooks_dir).unwrap();
        std::fs::write(hooks_dir.join("pre-commit"), "#!/bin/sh\necho ok\n").unwrap();

        let inv = inspect_git_hooks(repo).unwrap();
        assert!(!inv.is_repo_tracked);
        let pre = inv.entries.iter().find(|e| e.name == "pre-commit").unwrap();
        assert!(pre.enabled);
        assert_eq!(pre.shebang.as_deref(), Some("#!/bin/sh"));

        // Disable then re-enable local hook
        let disabled_path = toggle_local_hook(pre, false).unwrap();
        assert!(disabled_path.ends_with("pre-commit.disabled"));
        let inv2 = inspect_git_hooks(repo).unwrap();
        let pre2 = inv2
            .entries
            .iter()
            .find(|e| e.name == "pre-commit")
            .unwrap();
        assert!(!pre2.enabled);
        let enabled_path = toggle_local_hook(pre2, true).unwrap();
        assert!(enabled_path.ends_with("pre-commit"));

        // Repo-tracked core.hooksPath is detected as read-only and refused by toggle_local_hook
        std::fs::create_dir_all(repo.join(".githooks")).unwrap();
        std::fs::write(
            repo.join(".githooks").join("pre-push"),
            "#!/bin/sh\nexit 0\n",
        )
        .unwrap();
        run_git_checked(repo, ["config", "core.hooksPath", ".githooks"]).unwrap();
        let inv3 = inspect_git_hooks(repo).unwrap();
        assert!(inv3.is_repo_tracked);
        let push_hook = inv3.entries.iter().find(|e| e.name == "pre-push").unwrap();
        assert!(toggle_local_hook(push_hook, false).is_err());
    }
}
