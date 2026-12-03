use crate::git::cmd::{
    remove_path_force, run_git, run_git_checked, run_git_readonly_checked, validate_ref_arg,
    validate_relative_subpath,
};
use crate::git::{GitError, SubmoduleNode};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default)]
pub struct UpdateOptions {
    pub init: bool,
    pub recursive: bool,
    pub remote: bool,
    pub merge: bool,
    pub rebase: bool,
    pub depth: Option<u32>,
    pub paths: Vec<String>,
}

/// Add a new Git submodule to `root`.
pub fn add_submodule(
    root: &Path,
    url: &str,
    path: &str,
    branch: Option<&str>,
) -> Result<String, GitError> {
    let trimmed_url = url.trim();
    if trimmed_url.is_empty() {
        return Err(GitError::InvalidCommand(
            "Submodule URL cannot be empty".into(),
        ));
    }

    let mut args: Vec<String> = vec!["submodule".into(), "add".into()];
    if let Some(b) = branch.map(str::trim).filter(|b| !b.is_empty()) {
        let valid_b = validate_ref_arg(b, "Tracked branch")?;
        args.push("-b".into());
        args.push(valid_b.to_string());
    }
    args.push("--".into());
    args.push(trimmed_url.to_string());
    if !path.trim().is_empty() {
        let norm_path = validate_relative_subpath(path, "Submodule path")?;
        args.push(norm_path);
    }
    run_git_checked(root, &args)
}

/// Run `git submodule update` with the requested options.
pub fn update_submodules(root: &Path, opts: &UpdateOptions) -> Result<String, GitError> {
    let mut args: Vec<String> = vec!["submodule".into(), "update".into()];
    if opts.init {
        args.push("--init".into());
    }
    if opts.recursive {
        args.push("--recursive".into());
    }
    if opts.remote {
        args.push("--remote".into());
    }
    if opts.merge {
        args.push("--merge".into());
    } else if opts.rebase {
        args.push("--rebase".into());
    }
    if let Some(d) = opts.depth.filter(|&d| d > 0) {
        args.push("--depth".into());
        args.push(d.to_string());
    }
    if !opts.paths.is_empty() {
        args.push("--".into());
        for p in &opts.paths {
            args.push(validate_relative_subpath(p, "Submodule path")?);
        }
    }
    run_git_checked(root, &args)
}

/// Run `git submodule sync [--recursive]`.
pub fn sync_submodules(root: &Path, recursive: bool, paths: &[String]) -> Result<String, GitError> {
    let mut args: Vec<String> = vec!["submodule".into(), "sync".into()];
    if recursive {
        args.push("--recursive".into());
    }
    if !paths.is_empty() {
        args.push("--".into());
        for p in paths {
            args.push(validate_relative_subpath(p, "Submodule path")?);
        }
    }
    run_git_checked(root, &args)
}

/// Safely deinitialize and remove a submodule from its parent repository.
pub fn remove_submodule(
    parent_repo: &Path,
    sm_rel_path: &str,
    sm_name: &str,
    purge_git_modules: bool,
) -> Result<String, GitError> {
    let rel = validate_relative_subpath(sm_rel_path, "Submodule path")?;
    let valid_name = if purge_git_modules {
        Some(validate_relative_subpath(sm_name, "Submodule name")?)
    } else {
        None
    };

    let mut log = String::new();

    // 1. Deinit (non-fatal if already uninitialized)
    let deinit = run_git(parent_repo, ["submodule", "deinit", "-f", "--", &rel])?;
    if !deinit.stdout.trim().is_empty() {
        log.push_str(deinit.stdout.trim());
        log.push('\n');
    }

    // 2. Remove from index and working tree
    let rm_out = run_git_checked(parent_repo, ["rm", "-f", "--", &rel])?;
    if !rm_out.trim().is_empty() {
        log.push_str(rm_out.trim());
        log.push('\n');
    }

    // 3. Optionally purge cached `<git-common-dir>/modules/<name>` safely
    if let Some(name) = valid_name {
        let git_dir_str = run_git_readonly_checked(parent_repo, ["rev-parse", "--git-common-dir"])?;
        let git_dir_raw = PathBuf::from(git_dir_str.trim());
        let git_common_dir = if git_dir_raw.is_absolute() {
            git_dir_raw
        } else {
            parent_repo.join(git_dir_raw)
        };
        let modules_root = git_common_dir.join("modules");
        let modules_dir = modules_root.join(&name);

        if !modules_dir.starts_with(&modules_root) || modules_dir == modules_root {
            return Err(GitError::InvalidCommand(format!(
                "Refusing to purge path outside .git/modules: '{sm_name}'"
            )));
        }

        if std::fs::symlink_metadata(&modules_dir).is_ok() {
            remove_path_force(&modules_dir)?;
            log.push_str(&format!("Purged {}\n", modules_dir.display()));
        }
    }

    Ok(log)
}

/// Deinitialize a submodule without removing it from `.gitmodules`.
pub fn deinit_submodule(
    parent_repo: &Path,
    sm_rel_path: &str,
    force: bool,
) -> Result<String, GitError> {
    let rel = validate_relative_subpath(sm_rel_path, "Submodule path")?;
    let mut args = vec!["submodule", "deinit"];
    if force {
        args.push("-f");
    }
    args.push("--");
    args.push(&rel);
    run_git_checked(parent_repo, args)
}

/// Set or clear (`--default`) the tracked branch configured in `.gitmodules` for a submodule.
pub fn set_submodule_branch(
    parent_repo: &Path,
    sm_rel_path: &str,
    branch: Option<&str>,
) -> Result<String, GitError> {
    let rel = validate_relative_subpath(sm_rel_path, "Submodule path")?;
    let cleaned = branch.map(str::trim).filter(|b| !b.is_empty());
    match cleaned {
        Some(b) => {
            // Allow literal `.` (superproject's tracked branch) while rejecting leading `-`.
            let valid_b = validate_ref_arg(b, "Tracked branch")?;
            run_git_checked(
                parent_repo,
                ["submodule", "set-branch", "--branch", valid_b, "--", &rel],
            )
        }
        None => run_git_checked(
            parent_repo,
            ["submodule", "set-branch", "--default", "--", &rel],
        ),
    }
}

/// Update a submodule's remote URL in `.gitmodules` and sync `.git/config`.
pub fn set_submodule_url(
    parent_repo: &Path,
    sm_rel_path: &str,
    new_url: &str,
) -> Result<String, GitError> {
    let rel = validate_relative_subpath(sm_rel_path, "Submodule path")?;
    let url = new_url.trim();
    if url.is_empty() {
        return Err(GitError::InvalidCommand(
            "New submodule URL cannot be empty".into(),
        ));
    }
    let out1 = run_git_checked(parent_repo, ["submodule", "set-url", "--", &rel, url])?;
    let out2 = sync_submodules(parent_repo, true, std::slice::from_ref(&rel))?;
    Ok(format!("{out1}{out2}"))
}

/// Relocate a submodule to a new path inside its parent repository using `git mv`.
pub fn move_submodule(
    parent_repo: &Path,
    old_rel_path: &str,
    new_rel_path: &str,
) -> Result<String, GitError> {
    let old = validate_relative_subpath(old_rel_path, "Old submodule path")?;
    let new = validate_relative_subpath(new_rel_path, "New submodule path")?;
    if old == new {
        return Err(GitError::InvalidCommand(
            "New submodule path must differ from current path".into(),
        ));
    }

    let dest = parent_repo.join(&new);
    let mut created_dirs: Vec<PathBuf> = Vec::new();
    if let Some(parent_dir) = dest.parent()
        && !parent_dir.exists()
    {
        // Track newly created ancestor dirs so we can clean them up if `git mv` fails.
        let mut missing = Vec::new();
        let mut cur = parent_dir;
        while !cur.exists() && cur != parent_repo {
            missing.push(cur.to_path_buf());
            let Some(p) = cur.parent() else { break };
            cur = p;
        }
        std::fs::create_dir_all(parent_dir)?;
        created_dirs = missing;
    }

    match run_git_checked(parent_repo, ["mv", "--", &old, &new]) {
        Ok(out) => Ok(out),
        Err(err) => {
            // Best-effort remove newly created empty directories (deepest first).
            for d in created_dirs {
                let _ = std::fs::remove_dir(&d);
            }
            Err(err)
        }
    }
}

/// Absorb legacy embedded `.git` directories of submodules into the superproject's `.git/modules/`.
pub fn absorb_git_dirs(root: &Path) -> Result<String, GitError> {
    run_git_checked(root, ["submodule", "absorbgitdirs"])
}

/// Stage a single submodule pointer inside its parent repo (`git add -- <path>`).
pub fn stage_submodule_pointer(parent_repo: &Path, sm_rel_path: &str) -> Result<String, GitError> {
    let rel = validate_relative_subpath(sm_rel_path, "Submodule path")?;
    run_git_checked(parent_repo, ["add", "--", &rel])
}

/// Stage selected submodule paths and commit ONLY those submodule pointers in the parent repository.
pub fn stage_and_commit_pointers(
    parent_repo: &Path,
    sm_paths: &[String],
    commit_message: &str,
) -> Result<String, GitError> {
    if sm_paths.is_empty() {
        return Err(GitError::InvalidCommand(
            "No submodules selected for pointer commit".into(),
        ));
    }
    let msg = commit_message.trim();
    if msg.is_empty() {
        return Err(GitError::InvalidCommand(
            "Commit message cannot be empty".into(),
        ));
    }

    let mut normalized = Vec::with_capacity(sm_paths.len());
    for p in sm_paths {
        normalized.push(validate_relative_subpath(p, "Submodule path")?);
    }

    let mut add_args: Vec<String> = vec!["add".into(), "--".into()];
    add_args.extend(normalized.iter().cloned());
    run_git_checked(parent_repo, &add_args)?;

    let mut commit_args: Vec<String> = vec!["commit".into(), "-m".into(), msg.into(), "--".into()];
    commit_args.extend(normalized);
    run_git_checked(parent_repo, &commit_args)
}

/// Generate a helpful default commit message summarizing updated submodule pointers.
pub fn generate_pointer_commit_message(nodes: &[&SubmoduleNode]) -> String {
    if nodes.is_empty() {
        return String::new();
    }
    if nodes.len() == 1 {
        let n = nodes[0];
        return format!(
            "Update submodule {} ({} -> {})",
            n.name,
            n.short_recorded_sha(),
            n.short_head_sha()
        );
    }

    let mut msg = format!("Update {} submodules\n", nodes.len());
    for n in nodes {
        let subject = n.head_subject.as_deref().unwrap_or("");
        if subject.is_empty() {
            msg.push_str(&format!(
                "\n- {}: {} -> {}",
                n.id,
                n.short_recorded_sha(),
                n.short_head_sha()
            ));
        } else {
            msg.push_str(&format!(
                "\n- {}: {} -> {} ({})",
                n.id,
                n.short_recorded_sha(),
                n.short_head_sha(),
                subject
            ));
        }
    }
    msg
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::{BranchState, InitState};
    use std::path::PathBuf;

    fn drifted_node(id: &str, name: &str, subj: Option<&str>) -> SubmoduleNode {
        SubmoduleNode {
            id: id.into(),
            name: name.into(),
            rel_path: PathBuf::from(id),
            abs_path: PathBuf::from(format!("/repo/{id}")),
            parent_id: None,
            depth: 0,
            url: String::new(),
            tracked_branch: None,
            state: InitState::PointerDrift,
            recorded_sha: "1111111aaaa".into(),
            head_sha: Some("2222222bbbb".into()),
            head_subject: subj.map(ToOwned::to_owned),
            branch: BranchState::Branch("main".into()),
            ahead: 0,
            behind: 0,
            staged_count: 0,
            unstaged_count: 0,
            untracked_count: 0,
            pointer_staged_in_parent: false,
            children: Vec::new(),
        }
    }

    #[test]
    fn test_generate_pointer_commit_message_zero_one_and_many() {
        assert_eq!(generate_pointer_commit_message(&[]), "");

        let a = drifted_node("libs/core", "core", Some("Add parser"));
        assert_eq!(
            generate_pointer_commit_message(&[&a]),
            "Update submodule core (1111111 -> 2222222)"
        );

        let b = drifted_node("libs/ui", "ui", None);
        let multi = generate_pointer_commit_message(&[&a, &b]);
        assert!(multi.starts_with("Update 2 submodules\n"));
        assert!(multi.contains("- libs/core: 1111111 -> 2222222 (Add parser)"));
        assert!(multi.contains("- libs/ui: 1111111 -> 2222222"));
    }
}
