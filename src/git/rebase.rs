use crate::cli::{
    ENV_REBASE_MSG_QUEUE_PATH, ENV_REBASE_PRESERVE_UPDATE_REFS, ENV_REBASE_TODO_PATH,
    FLAG_INTERNAL_REBASE_MSG, FLAG_INTERNAL_REBASE_SEQ, REBASE_MSG_KEEP_DEFAULT,
    format_sh_editor_command,
};
use crate::git::cmd::{
    normalize_windows_path, run_git_checked, run_git_readonly, run_git_readonly_checked,
    run_git_with_env_raw, validate_ref_arg,
};
use crate::git::worktree::list_worktrees;
use crate::git::{GitError, short_sha};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Filename persisted inside `<git_dir>/rebase-merge/` when an interactive rebase pauses for
/// `edit` or conflict with remaining commit-message queue entries.
pub const PERSISTED_REBASE_MSG_QUEUE_FILE: &str = "subflow-msg-queue.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RebaseAction {
    Pick,
    Reword,
    Squash,
    Fixup,
    Drop,
    Edit,
}

impl RebaseAction {
    pub const ALL: [RebaseAction; 6] = [
        RebaseAction::Pick,
        RebaseAction::Reword,
        RebaseAction::Squash,
        RebaseAction::Fixup,
        RebaseAction::Drop,
        RebaseAction::Edit,
    ];

    pub fn label(self) -> &'static str {
        match self {
            RebaseAction::Pick => "Pick",
            RebaseAction::Reword => "Reword",
            RebaseAction::Squash => "Squash",
            RebaseAction::Fixup => "Fixup",
            RebaseAction::Drop => "Drop",
            RebaseAction::Edit => "Edit",
        }
    }

    pub fn todo_keyword(self) -> &'static str {
        match self {
            RebaseAction::Pick => "pick",
            RebaseAction::Reword => "reword",
            RebaseAction::Squash => "squash",
            RebaseAction::Fixup => "fixup",
            RebaseAction::Drop => "drop",
            RebaseAction::Edit => "edit",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackedBranchRef {
    pub name: String,
    pub sha: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RebasePlanItem {
    pub sha: String,
    pub short_sha: String,
    pub subject: String,
    pub author: String,
    pub refs: Vec<String>,
    pub is_merge: bool,
    pub action: RebaseAction,
    pub edited_message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InteractiveRebasePlan {
    pub base_ref: String,
    pub onto_root: bool,
    pub update_refs: bool,
    pub autostash: bool,
    pub items: Vec<RebasePlanItem>,
    pub stacked_branches: Vec<StackedBranchRef>,
    pub locked_worktree_branches: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RebaseExecOutcome {
    Completed,
    StoppedForConflict(String),
    StoppedForEdit(String),
}

struct TempFilesGuard {
    paths: Vec<PathBuf>,
}

impl Drop for TempFilesGuard {
    fn drop(&mut self) {
        for p in &self.paths {
            let _ = std::fs::remove_file(p);
        }
    }
}

fn resolve_git_path(repo: &Path, rel: &str) -> Option<PathBuf> {
    let out = run_git_readonly(repo, ["rev-parse", "--git-path", rel]).ok()?;
    if !out.success() {
        return None;
    }
    let raw = out.stdout.trim();
    if raw.is_empty() {
        return None;
    }
    let p = Path::new(raw);
    if p.is_absolute() {
        Some(normalize_windows_path(p))
    } else {
        Some(normalize_windows_path(&repo.join(p)))
    }
}

/// Resolve `<git_dir>/rebase-merge/subflow-msg-queue.json` for `repo` (supports submodules and linked worktrees).
pub(crate) fn persisted_rebase_msg_queue_path(repo: &Path) -> Option<PathBuf> {
    resolve_git_path(repo, "rebase-merge").map(|dir| dir.join(PERSISTED_REBASE_MSG_QUEUE_FILE))
}

fn persist_remaining_msg_queue(rebase_merge_dir: Option<&Path>, temp_queue_path: &Path) {
    let Some(dir) = rebase_merge_dir else {
        return;
    };
    if !dir.is_dir() {
        return;
    }
    let dest = dir.join(PERSISTED_REBASE_MSG_QUEUE_FILE);
    let Ok(raw) = std::fs::read_to_string(temp_queue_path) else {
        return;
    };
    let Ok(remaining) = serde_json::from_str::<Vec<String>>(&raw) else {
        return;
    };
    if remaining.is_empty() {
        let _ = std::fs::remove_file(&dest);
        return;
    }
    if let Ok(json) = serde_json::to_string(&remaining) {
        let _ = std::fs::write(&dest, json.as_bytes());
    }
}

fn has_unmerged_files(repo: &Path) -> bool {
    run_git_readonly(repo, ["ls-files", "-u"])
        .is_ok_and(|out| out.success() && !out.stdout.trim().is_empty())
}

fn parse_rev_list_plan_items(stdout: &str) -> Vec<RebasePlanItem> {
    let mut items = Vec::new();
    for line in stdout.lines() {
        if !line.contains('\x1f') {
            continue;
        }
        let parts: Vec<&str> = line.splitn(6, '\x1f').collect();
        if parts.len() < 6 {
            continue;
        }
        let sha = parts[0].trim().to_string();
        if sha.is_empty() {
            continue;
        }
        let is_merge = parts[1].split_whitespace().count() > 1;
        let short = parts[2].trim();
        let short_sha_str = if short.is_empty() {
            short_sha(&sha).to_string()
        } else {
            short.to_string()
        };
        let author = parts[3].trim().to_string();
        let refs = parts[4]
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect();
        let subject = parts[5].trim().to_string();

        items.push(RebasePlanItem {
            sha,
            short_sha: short_sha_str,
            subject,
            author,
            refs,
            is_merge,
            action: RebaseAction::Pick,
            edited_message: None,
        });
    }
    items
}

fn current_head_branch(repo: &Path) -> Option<String> {
    let out = run_git_readonly(repo, ["symbolic-ref", "--quiet", "--short", "HEAD"]).ok()?;
    if !out.success() {
        return None;
    }
    let name = out.stdout.trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

fn discover_stacked_branches(repo: &Path, items: &[RebasePlanItem]) -> Vec<StackedBranchRef> {
    if items.is_empty() {
        return Vec::new();
    }

    let current_branch = current_head_branch(repo);
    let item_order: HashMap<&str, usize> = items
        .iter()
        .enumerate()
        .map(|(idx, item)| (item.sha.as_str(), idx))
        .collect();

    let Ok(out) = run_git_readonly(
        repo,
        [
            "for-each-ref",
            "--format=%(refname:short)%09%(objectname)",
            "refs/heads",
        ],
    ) else {
        return Vec::new();
    };
    if !out.success() {
        return Vec::new();
    }

    let mut found: Vec<(usize, StackedBranchRef)> = Vec::new();
    for line in out.stdout.lines() {
        let Some((name, sha)) = line.split_once('\t') else {
            continue;
        };
        let name = name.trim();
        let sha = sha.trim();
        if name.is_empty() || sha.is_empty() {
            continue;
        }
        if current_branch.as_deref() == Some(name) {
            continue;
        }
        if let Some(&idx) = item_order.get(sha) {
            found.push((
                idx,
                StackedBranchRef {
                    name: name.to_string(),
                    sha: sha.to_string(),
                },
            ));
        }
    }

    found.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.name.cmp(&b.1.name)));
    found.into_iter().map(|(_, sb)| sb).collect()
}

fn find_locked_worktree_branches(repo: &Path, stacked: &[StackedBranchRef]) -> Vec<String> {
    if stacked.is_empty() {
        return Vec::new();
    }
    let stacked_names: HashSet<&str> = stacked.iter().map(|s| s.name.as_str()).collect();
    let Ok(worktrees) = list_worktrees(repo) else {
        return Vec::new();
    };

    let mut locked: Vec<String> = Vec::new();
    for wt in worktrees {
        if wt.is_current {
            continue;
        }
        if let Some(branch) = wt.branch
            && stacked_names.contains(branch.as_str())
            && !locked.contains(&branch)
        {
            locked.push(branch);
        }
    }
    locked.sort();
    locked
}

/// Build an interactive rebase plan for `<base_ref>..HEAD` or `--root` (when `base_ref` is `None`).
///
/// Automatically detects merge commits in range, stacked local branches eligible for
/// `--update-refs`, and any stacked branches currently checked out in another worktree.
pub fn build_interactive_rebase_plan(
    repo: &Path,
    base_ref: Option<&str>,
) -> Result<InteractiveRebasePlan, GitError> {
    let (plan_base_ref, onto_root, update_refs, range_arg) = match base_ref {
        Some(base) => {
            let valid = validate_ref_arg(base, "Base ref")?;
            (valid.to_string(), false, true, format!("{valid}..HEAD"))
        }
        None => (String::new(), true, false, "HEAD".to_string()),
    };

    let stdout = run_git_readonly_checked(
        repo,
        [
            "rev-list",
            "--reverse",
            "--format=%H%x1f%P%x1f%h%x1f%an%x1f%D%x1f%s",
            &range_arg,
        ],
    )?;

    let items = parse_rev_list_plan_items(&stdout);
    let stacked_branches = discover_stacked_branches(repo, &items);
    let locked_worktree_branches = find_locked_worktree_branches(repo, &stacked_branches);

    Ok(InteractiveRebasePlan {
        base_ref: plan_base_ref,
        onto_root,
        update_refs,
        autostash: false,
        items,
        stacked_branches,
        locked_worktree_branches,
    })
}

fn sanitize_todo_subject(subject: &str) -> String {
    subject
        .replace("\r\n", " ")
        .replace(['\r', '\n'], " ")
        .trim()
        .to_string()
}

fn normalize_lf(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Render a UTF-8 LF `git-rebase-todo` script and the ordered `COMMIT_EDITMSG` message queue
/// for all `Reword` and `Squash` steps in `plan`.
///
/// When `plan.update_refs && !plan.onto_root`, emits `update-ref refs/heads/<branch>` directives
/// right after each commit targeted by a stacked branch.
pub fn render_rebase_todo(plan: &InteractiveRebasePlan) -> (String, Vec<String>) {
    struct PendingSquash {
        base_edited: Option<String>,
        squash_edited: Vec<String>,
    }

    let non_empty_edited = |item: &RebasePlanItem| -> Option<String> {
        item.edited_message
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(ToOwned::to_owned)
    };

    let mut todo = String::new();
    let mut msg_queue: Vec<String> = Vec::new();
    let mut current_base_edited: Option<String> = None;
    let mut pending_squash: Option<PendingSquash> = None;

    let emit_update_refs = plan.update_refs && !plan.onto_root;
    let mut branches_by_sha: HashMap<&str, Vec<&str>> = HashMap::new();
    if emit_update_refs {
        for sb in &plan.stacked_branches {
            branches_by_sha
                .entry(sb.sha.as_str())
                .or_default()
                .push(sb.name.as_str());
        }
    }
    let mut emitted_branches: HashSet<&str> = HashSet::new();

    let flush_squash = |pending: &mut Option<PendingSquash>, queue: &mut Vec<String>| {
        if let Some(group) = pending.take() {
            let mut parts: Vec<String> = Vec::new();
            if let Some(base_msg) = group.base_edited {
                parts.push(base_msg);
            }
            parts.extend(group.squash_edited);
            if parts.is_empty() {
                queue.push(REBASE_MSG_KEEP_DEFAULT.to_string());
            } else {
                let combined = parts.join("\n\n");
                queue.push(normalize_lf(&combined));
            }
        }
    };

    for item in &plan.items {
        let commit_ref = if item.sha.is_empty() {
            item.short_sha.as_str()
        } else {
            item.sha.as_str()
        };
        let subj = sanitize_todo_subject(&item.subject);
        if subj.is_empty() {
            todo.push_str(&format!("{} {commit_ref}\n", item.action.todo_keyword()));
        } else {
            todo.push_str(&format!(
                "{} {commit_ref} {subj}\n",
                item.action.todo_keyword()
            ));
        }

        if emit_update_refs && let Some(branches) = branches_by_sha.get(item.sha.as_str()) {
            for &branch in branches {
                if emitted_branches.insert(branch) {
                    todo.push_str(&format!("update-ref refs/heads/{branch}\n"));
                }
            }
        }

        match item.action {
            RebaseAction::Reword => {
                flush_squash(&mut pending_squash, &mut msg_queue);
                let msg = item
                    .edited_message
                    .as_deref()
                    .map(str::trim)
                    .filter(|m| !m.is_empty())
                    .unwrap_or(item.subject.as_str());
                msg_queue.push(normalize_lf(msg));
                current_base_edited = None;
            }
            RebaseAction::Squash => {
                let group = pending_squash.get_or_insert_with(|| PendingSquash {
                    base_edited: current_base_edited.take(),
                    squash_edited: Vec::new(),
                });
                if let Some(edited) = non_empty_edited(item) {
                    group.squash_edited.push(edited);
                }
            }
            RebaseAction::Fixup | RebaseAction::Drop => {
                // In Git's sequencer, neither `fixup` nor `drop` ends an active squash group;
                // Git opens the combined commit editor once the entire squash run completes.
            }
            RebaseAction::Pick | RebaseAction::Edit => {
                flush_squash(&mut pending_squash, &mut msg_queue);
                current_base_edited = non_empty_edited(item);
            }
        }
    }

    flush_squash(&mut pending_squash, &mut msg_queue);

    if emit_update_refs {
        for sb in &plan.stacked_branches {
            if emitted_branches.insert(sb.name.as_str()) {
                todo.push_str(&format!("update-ref refs/heads/{}\n", sb.name));
            }
        }
    }

    (todo, msg_queue)
}

fn combine_cmd_text(stdout: &str, stderr: &str) -> String {
    match (stdout.trim(), stderr.trim()) {
        ("", s) => s.to_string(),
        (o, "") => o.to_string(),
        (o, s) => format!("{s}\n{o}"),
    }
}

/// Execute an interactive rebase non-interactively using the current SubFlow executable as both
/// `GIT_SEQUENCE_EDITOR` and `GIT_EDITOR`.
pub fn execute_interactive_rebase(
    repo: &Path,
    plan: &InteractiveRebasePlan,
) -> Result<RebaseExecOutcome, GitError> {
    execute_interactive_rebase_with_editor(repo, plan, None)
}

/// Execute an interactive rebase non-interactively using an optional explicit `editor_exe` path
/// (defaults to `std::env::current_exe()` when `None`).
///
/// Temporary todo and message-queue files are written under `std::env::temp_dir()` and cleaned up
/// on exit; if the rebase pauses for `edit` or conflict with remaining queued messages, the
/// remaining queue is persisted to `<git_dir>/rebase-merge/subflow-msg-queue.json` for `continue_rebase`.
pub fn execute_interactive_rebase_with_editor(
    repo: &Path,
    plan: &InteractiveRebasePlan,
    editor_exe: Option<&Path>,
) -> Result<RebaseExecOutcome, GitError> {
    if plan.items.is_empty() {
        return Err(GitError::InvalidCommand(
            "Interactive rebase plan has no commits".into(),
        ));
    }

    let valid_base = if plan.onto_root {
        None
    } else {
        Some(validate_ref_arg(&plan.base_ref, "Base ref")?.to_string())
    };

    let exe_path: PathBuf = match editor_exe {
        Some(p) => p.to_path_buf(),
        None => std::env::current_exe()?,
    };

    let (todo_text, msg_queue) = render_rebase_todo(plan);

    let pid = std::process::id();
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let temp_dir = std::env::temp_dir();
    let todo_path = temp_dir.join(format!("subflow-rebase-{pid}-{seq}-{nanos}.todo"));
    let msg_queue_path = temp_dir.join(format!("subflow-rebase-{pid}-{seq}-{nanos}.json"));
    let msg_queue_tmp = msg_queue_path.with_extension("tmp");

    let _cleanup_guard = TempFilesGuard {
        paths: vec![todo_path.clone(), msg_queue_path.clone(), msg_queue_tmp],
    };

    std::fs::write(&todo_path, todo_text.as_bytes())?;
    let queue_json = serde_json::to_string(&msg_queue)
        .map_err(|e| GitError::InvalidCommand(format!("Failed serializing message queue: {e}")))?;
    std::fs::write(&msg_queue_path, queue_json.as_bytes())?;

    let seq_editor = format_sh_editor_command(&exe_path, FLAG_INTERNAL_REBASE_SEQ);
    let msg_editor = format_sh_editor_command(&exe_path, FLAG_INTERNAL_REBASE_MSG);
    let todo_path_str = todo_path.to_string_lossy().into_owned();
    let msg_queue_path_str = msg_queue_path.to_string_lossy().into_owned();
    let preserve_refs = if plan.update_refs && !plan.onto_root {
        "1"
    } else {
        "0"
    };

    let envs = [
        ("GIT_SEQUENCE_EDITOR", seq_editor.as_str()),
        ("GIT_EDITOR", msg_editor.as_str()),
        (ENV_REBASE_TODO_PATH, todo_path_str.as_str()),
        (ENV_REBASE_MSG_QUEUE_PATH, msg_queue_path_str.as_str()),
        (ENV_REBASE_PRESERVE_UPDATE_REFS, preserve_refs),
    ];

    let mut args: Vec<String> = vec!["rebase".into(), "-i".into()];
    if plan.update_refs && !plan.onto_root {
        args.push("--update-refs".into());
    }
    if plan.autostash {
        args.push("--autostash".into());
    }
    if plan.onto_root {
        args.push("--root".into());
    } else if let Some(base) = valid_base {
        args.push(base);
    }

    let output = run_git_with_env_raw(repo, &args, &envs)?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let detail = combine_cmd_text(&stdout, &stderr);

    let rebase_merge_dir = resolve_git_path(repo, "rebase-merge");
    let rebase_active = rebase_merge_dir.as_ref().is_some_and(|p| p.exists());

    if output.status.success() {
        if rebase_active {
            persist_remaining_msg_queue(rebase_merge_dir.as_deref(), &msg_queue_path);
            return Ok(RebaseExecOutcome::StoppedForEdit(detail));
        }
        return Ok(RebaseExecOutcome::Completed);
    }

    if rebase_active {
        persist_remaining_msg_queue(rebase_merge_dir.as_deref(), &msg_queue_path);
        let is_edit_pause = rebase_merge_dir
            .as_ref()
            .is_some_and(|p| p.join("amend").exists())
            && !has_unmerged_files(repo);
        if is_edit_pause {
            return Ok(RebaseExecOutcome::StoppedForEdit(detail));
        }
        return Ok(RebaseExecOutcome::StoppedForConflict(detail));
    }

    Err(GitError::CommandFailed {
        code: output.status.code(),
        stderr: detail,
    })
}

/// Push each rebased stacked branch to `remote` using `--force-with-lease`.
pub fn push_stacked_branches(
    repo: &Path,
    remote: &str,
    branches: &[String],
) -> Vec<(String, Result<(), String>)> {
    let valid_remote = match validate_ref_arg(remote, "Remote") {
        Ok(r) => r,
        Err(e) => {
            let msg = e.to_string();
            return branches
                .iter()
                .map(|b| (b.clone(), Err(msg.clone())))
                .collect();
        }
    };

    let mut results = Vec::with_capacity(branches.len());
    for branch in branches {
        let valid_branch = match validate_ref_arg(branch, "Branch") {
            Ok(b) => b,
            Err(e) => {
                results.push((branch.clone(), Err(e.to_string())));
                continue;
            }
        };
        let outcome = run_git_checked(
            repo,
            [
                "push",
                "--force-with-lease",
                "--",
                valid_remote,
                valid_branch,
            ],
        )
        .map(|_| ())
        .map_err(|e| e.to_string());
        results.push((branch.clone(), outcome));
    }
    results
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
        run_git_checked(root, ["config", "user.name", "Rebase Tester"]).expect("user.name");
        run_git_checked(root, ["config", "user.email", "rebase@example.com"]).expect("user.email");
        run_git_checked(root, ["config", "commit.gpgsign", "false"]).expect("gpgsign");
        dir
    }

    fn commit_file(repo: &Path, name: &str, content: &str, msg: &str) -> String {
        fs::write(repo.join(name), content).expect("write file");
        run_git_checked(repo, ["add", "--", name]).expect("git add");
        run_git_checked(repo, ["commit", "-m", msg]).expect("git commit");
        run_git_readonly_checked(repo, ["rev-parse", "HEAD"])
            .expect("rev-parse HEAD")
            .trim()
            .to_string()
    }

    #[test]
    fn test_rebase_action_all_labels_and_keywords() {
        assert_eq!(RebaseAction::ALL.len(), 6);
        assert_eq!(RebaseAction::Pick.label(), "Pick");
        assert_eq!(RebaseAction::Pick.todo_keyword(), "pick");
        assert_eq!(RebaseAction::Reword.label(), "Reword");
        assert_eq!(RebaseAction::Reword.todo_keyword(), "reword");
        assert_eq!(RebaseAction::Squash.label(), "Squash");
        assert_eq!(RebaseAction::Squash.todo_keyword(), "squash");
        assert_eq!(RebaseAction::Fixup.label(), "Fixup");
        assert_eq!(RebaseAction::Fixup.todo_keyword(), "fixup");
        assert_eq!(RebaseAction::Drop.label(), "Drop");
        assert_eq!(RebaseAction::Drop.todo_keyword(), "drop");
        assert_eq!(RebaseAction::Edit.label(), "Edit");
        assert_eq!(RebaseAction::Edit.todo_keyword(), "edit");
    }

    #[test]
    fn test_render_rebase_todo_update_refs_and_message_queue() {
        let item =
            |sha: &str, subj: &str, action: RebaseAction, edited: Option<&str>| RebasePlanItem {
                sha: sha.to_string(),
                short_sha: short_sha(sha).to_string(),
                subject: subj.to_string(),
                author: "Tester".to_string(),
                refs: Vec::new(),
                is_merge: false,
                action,
                edited_message: edited.map(ToOwned::to_owned),
            };

        let plan = InteractiveRebasePlan {
            base_ref: "main".into(),
            onto_root: false,
            update_refs: true,
            autostash: true,
            items: vec![
                item("1111111111", "feat: first", RebaseAction::Pick, None),
                item(
                    "2222222222",
                    "feat: second",
                    RebaseAction::Reword,
                    Some("feat: second rewritten\r\n\r\nbody"),
                ),
                item(
                    "3333333333",
                    "wip: fold",
                    RebaseAction::Squash,
                    Some("feat: combined"),
                ),
                item("4444444444", "fix: typo", RebaseAction::Fixup, None),
                item("5555555555", "chore: drop me", RebaseAction::Drop, None),
                item("6666666666", "refactor: pause", RebaseAction::Edit, None),
            ],
            stacked_branches: vec![
                StackedBranchRef {
                    name: "stack-a".into(),
                    sha: "2222222222".into(),
                },
                StackedBranchRef {
                    name: "stack-b".into(),
                    sha: "4444444444".into(),
                },
            ],
            locked_worktree_branches: Vec::new(),
        };

        let (todo, msgs) = render_rebase_todo(&plan);
        assert!(!todo.contains('\r'), "todo must use LF line endings only");
        assert_eq!(
            todo,
            concat!(
                "pick 1111111111 feat: first\n",
                "reword 2222222222 feat: second\n",
                "update-ref refs/heads/stack-a\n",
                "squash 3333333333 wip: fold\n",
                "fixup 4444444444 fix: typo\n",
                "update-ref refs/heads/stack-b\n",
                "drop 5555555555 chore: drop me\n",
                "edit 6666666666 refactor: pause\n",
            )
        );
        assert_eq!(
            msgs,
            vec![
                "feat: second rewritten\n\nbody".to_string(),
                "feat: combined".to_string(),
            ]
        );

        // `--root` rebases MUST NOT emit `update-ref` directives even if `update_refs` is true.
        let mut root_plan = plan.clone();
        root_plan.onto_root = true;
        let (root_todo, _) = render_rebase_todo(&root_plan);
        assert!(!root_todo.contains("update-ref"));
    }

    #[test]
    fn test_build_interactive_rebase_plan_range_root_merges_and_worktree_lock() {
        let dir = init_temp_repo();
        let root = dir.path();

        // Flag injection guard
        assert!(build_interactive_rebase_plan(root, Some("--bad")).is_err());

        // Base commit on `main`
        let base_sha = commit_file(root, "base.txt", "base\n", "Base commit");

        // Stacked branch `stack-1`
        run_git_checked(root, ["checkout", "-b", "stack-1"]).expect("checkout stack-1");
        let s1_sha = commit_file(root, "s1.txt", "s1\n", "Stack 1 commit");

        // Side branch merged into `stack-2` to test merge detection
        run_git_checked(root, ["checkout", "-b", "side"]).expect("checkout side");
        commit_file(root, "side.txt", "side\n", "Side branch commit");

        run_git_checked(root, ["checkout", "-b", "stack-2", "stack-1"]).expect("checkout stack-2");
        commit_file(root, "s2.txt", "s2\n", "Stack 2 commit");
        run_git_checked(root, ["merge", "--no-ff", "side", "-m", "Merge side"]).expect("merge");
        let s2_sha = run_git_readonly_checked(root, ["rev-parse", "HEAD"])
            .expect("rev-parse stack-2")
            .trim()
            .to_string();

        // Top branch `stack-3`
        run_git_checked(root, ["checkout", "-b", "stack-3"]).expect("checkout stack-3");
        let s3_sha = commit_file(root, "s3.txt", "s3\n", "Stack 3 commit");

        // Delete helper `side` so only stack-1 & stack-2 remain as stacked refs
        run_git_checked(root, ["branch", "-D", "side"]).expect("delete side");

        let plan = build_interactive_rebase_plan(root, Some("main")).expect("build plan");
        assert!(!plan.onto_root);
        assert!(plan.update_refs);
        assert_eq!(plan.base_ref, "main");
        assert_eq!(
            plan.items.first().map(|i| i.sha.as_str()),
            Some(s1_sha.as_str())
        );
        assert_eq!(
            plan.items.last().map(|i| i.sha.as_str()),
            Some(s3_sha.as_str())
        );
        assert!(
            plan.items.iter().any(|i| i.sha == s2_sha && i.is_merge),
            "merge commit in range should be flagged"
        );
        let stacked_names: Vec<&str> = plan
            .stacked_branches
            .iter()
            .map(|b| b.name.as_str())
            .collect();
        assert_eq!(stacked_names, vec!["stack-1", "stack-2"]);
        assert!(plan.locked_worktree_branches.is_empty());

        // Check out `stack-1` in a linked worktree and verify locked_worktree_branches detects it.
        let wt_parent = TempDir::new().expect("wt parent");
        let wt_path = wt_parent.path().join("wt-stack-1");
        run_git_checked(
            root,
            [
                "worktree",
                "add",
                wt_path.to_str().expect("utf8 path"),
                "stack-1",
            ],
        )
        .expect("worktree add");

        let plan_with_wt =
            build_interactive_rebase_plan(root, Some("main")).expect("plan with worktree");
        assert_eq!(plan_with_wt.locked_worktree_branches, vec!["stack-1"]);

        // `--root` plan (`base_ref = None`) disables `update_refs` and includes the initial root commit.
        let root_plan = build_interactive_rebase_plan(root, None).expect("build --root plan");
        assert!(root_plan.onto_root);
        assert!(!root_plan.update_refs);
        assert!(root_plan.base_ref.is_empty());
        assert_eq!(
            root_plan.items.first().map(|i| i.sha.as_str()),
            Some(base_sha.as_str())
        );
        assert_eq!(root_plan.items.len(), plan.items.len() + 1);
    }

    #[test]
    fn test_push_stacked_branches_validates_args() {
        let dir = init_temp_repo();
        let res = push_stacked_branches(dir.path(), "--bad-remote", &["feat-a".into()]);
        assert_eq!(res.len(), 1);
        assert!(res[0].1.is_err());

        let res2 = push_stacked_branches(dir.path(), "origin", &["-bad-branch".into()]);
        assert_eq!(res2.len(), 1);
        assert!(res2[0].1.is_err());
    }

    #[test]
    fn test_render_rebase_todo_squash_without_edit_keeps_git_default_and_drop_does_not_split() {
        let item =
            |sha: &str, subj: &str, action: RebaseAction, edited: Option<&str>| RebasePlanItem {
                sha: sha.to_string(),
                short_sha: short_sha(sha).to_string(),
                subject: subj.to_string(),
                author: "Tester".to_string(),
                refs: Vec::new(),
                is_merge: false,
                action,
                edited_message: edited.map(ToOwned::to_owned),
            };

        // 1. Pick + Squash without any edited_message emits REBASE_MSG_KEEP_DEFAULT
        let simple_plan = InteractiveRebasePlan {
            base_ref: "main".into(),
            onto_root: false,
            update_refs: false,
            autostash: false,
            items: vec![
                item("1111111111", "feat: parent", RebaseAction::Pick, None),
                item("2222222222", "wip: child", RebaseAction::Squash, None),
            ],
            stacked_branches: Vec::new(),
            locked_worktree_branches: Vec::new(),
        };
        let (_todo, msgs) = render_rebase_todo(&simple_plan);
        assert_eq!(msgs, vec![REBASE_MSG_KEEP_DEFAULT.to_string()]);

        // 2. Pick + Squash + Drop + Squash produces a SINGLE squash editor entry (not 2)
        let with_drop_plan = InteractiveRebasePlan {
            base_ref: "main".into(),
            onto_root: false,
            update_refs: false,
            autostash: false,
            items: vec![
                item("1111111111", "feat: parent", RebaseAction::Pick, None),
                item("2222222222", "wip: part 1", RebaseAction::Squash, None),
                item("3333333333", "chore: drop me", RebaseAction::Drop, None),
                item("4444444444", "wip: part 2", RebaseAction::Squash, None),
            ],
            stacked_branches: Vec::new(),
            locked_worktree_branches: Vec::new(),
        };
        let (_todo2, msgs2) = render_rebase_todo(&with_drop_plan);
        assert_eq!(
            msgs2,
            vec![REBASE_MSG_KEEP_DEFAULT.to_string()],
            "Drop inside a squash run must not split it into two editor prompts"
        );

        // 3. Pick + Squash(edited) + Drop + Squash(edited) joins edited messages into 1 entry
        let edited_with_drop = InteractiveRebasePlan {
            base_ref: "main".into(),
            onto_root: false,
            update_refs: false,
            autostash: false,
            items: vec![
                item("1111111111", "feat: parent", RebaseAction::Pick, None),
                item(
                    "2222222222",
                    "wip: part 1",
                    RebaseAction::Squash,
                    Some("feat: combined part 1"),
                ),
                item("3333333333", "chore: drop me", RebaseAction::Drop, None),
                item(
                    "4444444444",
                    "wip: part 2",
                    RebaseAction::Squash,
                    Some("feat: combined part 2"),
                ),
            ],
            stacked_branches: Vec::new(),
            locked_worktree_branches: Vec::new(),
        };
        let (_todo3, msgs3) = render_rebase_todo(&edited_with_drop);
        assert_eq!(
            msgs3,
            vec!["feat: combined part 1\n\nfeat: combined part 2".to_string()]
        );

        // 4. Base Pick with edited_message + unedited Squash preserves base edited_message
        let base_edited = InteractiveRebasePlan {
            base_ref: "main".into(),
            onto_root: false,
            update_refs: false,
            autostash: false,
            items: vec![
                item(
                    "1111111111",
                    "feat: parent",
                    RebaseAction::Pick,
                    Some("feat: custom parent"),
                ),
                item("2222222222", "wip: child", RebaseAction::Squash, None),
            ],
            stacked_branches: Vec::new(),
            locked_worktree_branches: Vec::new(),
        };
        let (_todo4, msgs4) = render_rebase_todo(&base_edited);
        assert_eq!(msgs4, vec!["feat: custom parent".to_string()]);
    }

    #[test]
    fn test_persist_remaining_msg_queue_writes_non_empty_and_clears_empty() {
        let tmp = TempDir::new().unwrap();
        let rebase_merge = tmp.path().join("rebase-merge");
        fs::create_dir_all(&rebase_merge).unwrap();
        let temp_queue = tmp.path().join("temp-queue.json");
        let persisted = rebase_merge.join(PERSISTED_REBASE_MSG_QUEUE_FILE);

        fs::write(&temp_queue, r#"["msg one","__SUBFLOW_KEEP_GIT_DEFAULT__"]"#).unwrap();
        persist_remaining_msg_queue(Some(&rebase_merge), &temp_queue);
        assert!(persisted.is_file());
        let saved: Vec<String> =
            serde_json::from_str(&fs::read_to_string(&persisted).unwrap()).unwrap();
        assert_eq!(saved, vec!["msg one", REBASE_MSG_KEEP_DEFAULT]);

        fs::write(&temp_queue, "[]").unwrap();
        persist_remaining_msg_queue(Some(&rebase_merge), &temp_queue);
        assert!(!persisted.exists());
    }
}
