use crate::ui::WorkspaceTab;
use crate::ui::pointer_sync::PointerSubView;
use std::path::{Path, PathBuf};

pub const ENV_REBASE_TODO_PATH: &str = "SUBFLOW_REBASE_TODO_PATH";
pub const ENV_REBASE_MSG_QUEUE_PATH: &str = "SUBFLOW_REBASE_MSG_QUEUE_PATH";
pub const ENV_REBASE_PRESERVE_UPDATE_REFS: &str = "SUBFLOW_REBASE_PRESERVE_UPDATE_REFS";

pub const FLAG_INTERNAL_REBASE_SEQ: &str = "--internal-rebase-seq";
pub const FLAG_INTERNAL_REBASE_MSG: &str = "--internal-rebase-msg";

/// Sentinel queue entry instructing `--internal-rebase-msg` to leave Git's generated
/// `COMMIT_EDITMSG` untouched (e.g. preserving combined parent+squash commit messages).
pub const REBASE_MSG_KEEP_DEFAULT: &str = "__SUBFLOW_KEEP_GIT_DEFAULT__";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaunchIntent {
    pub repo_path: Option<PathBuf>,
    pub initial_tab: Option<WorkspaceTab>,
    pub initial_pointer_subview: Option<PointerSubView>,
    pub focus_subpath: Option<String>,
    pub diff_file: Option<String>,
    pub open_conflicts: bool,
    pub open_worktrees: bool,
}

fn apply_tab_name(intent: &mut LaunchIntent, raw: &str) {
    match raw.trim().to_ascii_lowercase().as_str() {
        "foreach" => {
            intent.initial_tab = Some(WorkspaceTab::ForeachOutput);
            intent.initial_pointer_subview = None;
        }
        "changes" => {
            intent.initial_tab = Some(WorkspaceTab::ChangesDiff);
            intent.initial_pointer_subview = None;
        }
        "history" => {
            intent.initial_tab = Some(WorkspaceTab::History);
            intent.initial_pointer_subview = None;
        }
        "pointers" => {
            intent.initial_tab = Some(WorkspaceTab::PointerSync);
            intent.initial_pointer_subview = None;
        }
        "topology" => {
            intent.initial_tab = Some(WorkspaceTab::PointerSync);
            intent.initial_pointer_subview = Some(PointerSubView::Topology);
        }
        "snapshots" => {
            intent.initial_tab = Some(WorkspaceTab::PointerSync);
            intent.initial_pointer_subview = Some(PointerSubView::Snapshots);
        }
        "health" => {
            intent.initial_tab = Some(WorkspaceTab::Health);
            intent.initial_pointer_subview = None;
        }
        "details" => {
            intent.initial_tab = Some(WorkspaceTab::SubmoduleInfo);
            intent.initial_pointer_subview = None;
        }
        "branches" => {
            intent.initial_tab = Some(WorkspaceTab::Branches);
            intent.initial_pointer_subview = None;
        }
        "worktrees" => {
            intent.initial_tab = Some(WorkspaceTab::Branches);
            intent.initial_pointer_subview = None;
            intent.open_worktrees = true;
        }
        "search" => {
            intent.initial_tab = Some(WorkspaceTab::Search);
            intent.initial_pointer_subview = None;
        }
        _ => {}
    }
}

/// Parse SubFlow CLI launch arguments (excluding `argv[0]`).
///
/// Supported forms:
/// - `subflow [path]`
/// - `subflow open <path>`
/// - `subflow diff <path> [--file <rel_path>]`
/// - `subflow conflicts <path>`
/// - `subflow worktree <path>`
/// - `subflow [path] [--tab <name>|--tab=<name>] [--diff <file>|--diff=<file>] [--file <file>|--file=<file>] [--conflicts] [--worktree|--worktrees]`
pub fn parse_launch_args(args: &[String]) -> LaunchIntent {
    let mut intent = LaunchIntent::default();
    if args.is_empty() {
        return intent;
    }

    let mut idx = match args[0].as_str() {
        "open" => 1,
        "diff" => {
            intent.initial_tab = Some(WorkspaceTab::ChangesDiff);
            1
        }
        "conflicts" => {
            intent.initial_tab = Some(WorkspaceTab::ChangesDiff);
            intent.open_conflicts = true;
            1
        }
        "worktree" => {
            intent.initial_tab = Some(WorkspaceTab::Branches);
            intent.open_worktrees = true;
            1
        }
        _ => 0,
    };

    while idx < args.len() {
        let arg = args[idx].as_str();
        if arg == "--tab"
            && let Some(tab) = args.get(idx + 1)
            && !tab.starts_with('-')
        {
            apply_tab_name(&mut intent, tab);
            idx += 2;
            continue;
        } else if let Some(tab) = arg.strip_prefix("--tab=")
            && !tab.is_empty()
        {
            apply_tab_name(&mut intent, tab);
        } else if (arg == "--diff" || arg == "--file")
            && let Some(file) = args.get(idx + 1)
            && !file.is_empty()
            && !file.starts_with('-')
        {
            intent.initial_tab = Some(WorkspaceTab::ChangesDiff);
            intent.diff_file = Some(file.clone());
            idx += 2;
            continue;
        } else if let Some(file) = arg
            .strip_prefix("--diff=")
            .or_else(|| arg.strip_prefix("--file="))
            && !file.is_empty()
        {
            intent.initial_tab = Some(WorkspaceTab::ChangesDiff);
            intent.diff_file = Some(file.to_string());
        } else if arg == "--conflicts" {
            intent.initial_tab = Some(WorkspaceTab::ChangesDiff);
            intent.open_conflicts = true;
        } else if arg == "--worktrees" || arg == "--worktree" {
            intent.initial_tab = Some(WorkspaceTab::Branches);
            intent.open_worktrees = true;
        } else if !arg.starts_with('-') && intent.repo_path.is_none() {
            intent.repo_path = Some(PathBuf::from(arg));
        }
        idx += 1;
    }

    intent
}

/// Format an executable + internal helper flag for `GIT_SEQUENCE_EDITOR` / `GIT_EDITOR`.
///
/// Git invokes editor commands through POSIX `sh -c`, so Windows backslashes must be converted to
/// forward slashes and single-quoted safely (`'` -> `'\''`).
pub fn format_sh_editor_command(exe: &Path, flag: &str) -> String {
    let raw = exe.to_string_lossy().replace('\\', "/");
    let escaped = raw.replace('\'', "'\\''");
    format!("'{escaped}' {flag}")
}

/// Rewrite Git's `git-rebase-todo` file with the planned UTF-8 LF todo list.
///
/// When `preserve_update_refs` is true, any `update-ref <ref>` lines already present in the
/// original Git-generated todo that are absent from the planned todo are appended cleanly.
pub fn rewrite_rebase_todo_file(
    git_todo_path: &Path,
    planned_todo_path: &Path,
    preserve_update_refs: bool,
) -> Result<(), String> {
    let planned_raw = std::fs::read_to_string(planned_todo_path)
        .map_err(|e| format!("Failed reading planned rebase todo: {e}"))?;
    let mut normalized = planned_raw.replace("\r\n", "\n");
    if !normalized.is_empty() && !normalized.ends_with('\n') {
        normalized.push('\n');
    }

    if preserve_update_refs && let Ok(existing_raw) = std::fs::read_to_string(git_todo_path) {
        let existing_lines: Vec<String> = existing_raw
            .replace("\r\n", "\n")
            .lines()
            .map(str::trim)
            .filter(|line| line.starts_with("update-ref "))
            .map(ToString::to_string)
            .collect();
        for ref_line in existing_lines {
            let already_present = normalized.lines().any(|l| l.trim() == ref_line);
            if !already_present {
                normalized.push_str(&ref_line);
                normalized.push('\n');
            }
        }
    }

    std::fs::write(git_todo_path, normalized.as_bytes())
        .map_err(|e| format!("Failed writing git-rebase-todo: {e}"))
}

/// Pop the next commit message from a JSON `Vec<String>` queue file and write it to `editmsg_path`.
pub fn pop_rebase_msg_queue(editmsg_path: &Path, queue_path: &Path) -> Result<(), String> {
    let raw = std::fs::read_to_string(queue_path)
        .map_err(|e| format!("Failed reading rebase message queue: {e}"))?;
    let mut queue: Vec<String> = serde_json::from_str(&raw)
        .map_err(|e| format!("Invalid rebase message queue JSON: {e}"))?;
    if queue.is_empty() {
        return Ok(());
    }
    let msg = queue.remove(0).replace("\r\n", "\n");

    let remaining_json = serde_json::to_string(&queue)
        .map_err(|e| format!("Failed serializing remaining rebase message queue: {e}"))?;
    let tmp_path = queue_path.with_extension("tmp");
    std::fs::write(&tmp_path, remaining_json.as_bytes())
        .map_err(|e| format!("Failed writing temp queue file: {e}"))?;
    if std::fs::rename(&tmp_path, queue_path).is_err() {
        let _ = std::fs::remove_file(queue_path);
        std::fs::rename(&tmp_path, queue_path)
            .map_err(|e| format!("Failed updating rebase message queue: {e}"))?;
    }

    if msg == REBASE_MSG_KEEP_DEFAULT {
        return Ok(());
    }

    let mut out = msg;
    if !out.ends_with('\n') {
        out.push('\n');
    }
    std::fs::write(editmsg_path, out.as_bytes())
        .map_err(|e| format!("Failed writing COMMIT_EDITMSG: {e}"))
}

/// Check if `args` (excluding `argv[0]`) invoke an internal non-GUI SubFlow helper.
/// Returns `Some(Ok(()))` / `Some(Err(msg))` when handled, or `None` for normal GUI launch.
pub fn try_run_internal_helper_args(args: &[String]) -> Option<Result<(), String>> {
    let flag = args.first()?.as_str();
    match flag {
        FLAG_INTERNAL_REBASE_SEQ => {
            let Some(git_todo) = args.get(1) else {
                return Some(Err("Missing git-rebase-todo target path".into()));
            };
            let planned = match std::env::var(ENV_REBASE_TODO_PATH) {
                Ok(v) if !v.is_empty() => PathBuf::from(v),
                _ => return Some(Err(format!("Missing {ENV_REBASE_TODO_PATH} env var"))),
            };
            let preserve = std::env::var(ENV_REBASE_PRESERVE_UPDATE_REFS)
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(false);
            Some(rewrite_rebase_todo_file(
                Path::new(git_todo),
                &planned,
                preserve,
            ))
        }
        FLAG_INTERNAL_REBASE_MSG => {
            let Some(editmsg) = args.get(1) else {
                return Some(Err("Missing COMMIT_EDITMSG target path".into()));
            };
            let queue = match std::env::var(ENV_REBASE_MSG_QUEUE_PATH) {
                Ok(v) if !v.is_empty() => PathBuf::from(v),
                _ => return Some(Err(format!("Missing {ENV_REBASE_MSG_QUEUE_PATH} env var"))),
            };
            Some(pop_rebase_msg_queue(Path::new(editmsg), &queue))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|i| (*i).to_string()).collect()
    }

    #[test]
    fn test_parse_launch_args_all_modes() {
        assert_eq!(parse_launch_args(&[]), LaunchIntent::default());

        let direct = parse_launch_args(&s(&[r"C:\repo\app"]));
        assert_eq!(direct.repo_path, Some(PathBuf::from(r"C:\repo\app")));
        assert_eq!(direct.initial_tab, None);

        let open = parse_launch_args(&s(&["open", r"C:\repo\app"]));
        assert_eq!(open.repo_path, Some(PathBuf::from(r"C:\repo\app")));
        assert_eq!(open.initial_tab, None);

        let diff = parse_launch_args(&s(&["diff", r"C:\repo\app", "--file", "src/main.rs"]));
        assert_eq!(diff.repo_path, Some(PathBuf::from(r"C:\repo\app")));
        assert_eq!(diff.initial_tab, Some(WorkspaceTab::ChangesDiff));
        assert_eq!(diff.diff_file.as_deref(), Some("src/main.rs"));
        assert!(!diff.open_conflicts);

        let diff_eq = parse_launch_args(&s(&["diff", "--file=README.md", r"C:\repo\app"]));
        assert_eq!(diff_eq.repo_path, Some(PathBuf::from(r"C:\repo\app")));
        assert_eq!(diff_eq.diff_file.as_deref(), Some("README.md"));

        let conflicts = parse_launch_args(&s(&["conflicts", r"C:\repo\app"]));
        assert_eq!(conflicts.repo_path, Some(PathBuf::from(r"C:\repo\app")));
        assert_eq!(conflicts.initial_tab, Some(WorkspaceTab::ChangesDiff));
        assert!(conflicts.open_conflicts);

        let wt = parse_launch_args(&s(&["worktree", r"C:\repo\app"]));
        assert_eq!(wt.repo_path, Some(PathBuf::from(r"C:\repo\app")));
        assert_eq!(wt.initial_tab, Some(WorkspaceTab::Branches));
        assert!(wt.open_worktrees);
    }

    #[test]
    fn test_format_sh_editor_command_windows_spaces_and_quotes() {
        let exe = Path::new(r"C:\Program Files\SubFlow O'Brien\subflow.exe");
        let cmd = format_sh_editor_command(exe, FLAG_INTERNAL_REBASE_SEQ);
        assert_eq!(
            cmd,
            "'C:/Program Files/SubFlow O'\\''Brien/subflow.exe' --internal-rebase-seq"
        );
    }

    #[test]
    fn test_rewrite_rebase_todo_file_utf8_lf_and_preserve_update_refs() {
        let tmp = tempfile::tempdir().unwrap();
        let git_todo = tmp.path().join("git-rebase-todo");
        let planned = tmp.path().join("planned.todo");

        std::fs::write(
            &git_todo,
            "pick aaa first\nupdate-ref refs/heads/stack-a\npick bbb second\nupdate-ref refs/heads/stack-b\n",
        )
        .unwrap();
        std::fs::write(
            &planned,
            "pick bbb second\r\nupdate-ref refs/heads/stack-b\r\nsquash aaa first\r\n",
        )
        .unwrap();

        rewrite_rebase_todo_file(&git_todo, &planned, true).unwrap();
        let out = std::fs::read_to_string(&git_todo).unwrap();
        assert!(!out.contains('\r'));
        assert_eq!(
            out,
            "pick bbb second\nupdate-ref refs/heads/stack-b\nsquash aaa first\nupdate-ref refs/heads/stack-a\n"
        );
    }

    #[test]
    fn test_pop_rebase_msg_queue_multi_step() {
        let tmp = tempfile::tempdir().unwrap();
        let queue_path = tmp.path().join("msgs.json");
        let editmsg_path = tmp.path().join("COMMIT_EDITMSG");

        let msgs = vec![
            "feat: first\r\n\r\nbody".to_string(),
            "fix: second".to_string(),
        ];
        std::fs::write(&queue_path, serde_json::to_string(&msgs).unwrap()).unwrap();

        pop_rebase_msg_queue(&editmsg_path, &queue_path).unwrap();
        assert_eq!(
            std::fs::read_to_string(&editmsg_path).unwrap(),
            "feat: first\n\nbody\n"
        );

        pop_rebase_msg_queue(&editmsg_path, &queue_path).unwrap();
        assert_eq!(
            std::fs::read_to_string(&editmsg_path).unwrap(),
            "fix: second\n"
        );

        let remaining: Vec<String> =
            serde_json::from_str(&std::fs::read_to_string(&queue_path).unwrap()).unwrap();
        assert!(remaining.is_empty());
    }

    #[test]
    fn test_parse_launch_args_flag_forms_and_all_tabs() {
        let cases = [
            ("foreach", WorkspaceTab::ForeachOutput, None, false),
            ("CHANGES", WorkspaceTab::ChangesDiff, None, false),
            ("History", WorkspaceTab::History, None, false),
            ("pointers", WorkspaceTab::PointerSync, None, false),
            (
                "topology",
                WorkspaceTab::PointerSync,
                Some(PointerSubView::Topology),
                false,
            ),
            (
                "Snapshots",
                WorkspaceTab::PointerSync,
                Some(PointerSubView::Snapshots),
                false,
            ),
            ("health", WorkspaceTab::Health, None, false),
            ("details", WorkspaceTab::SubmoduleInfo, None, false),
            ("branches", WorkspaceTab::Branches, None, false),
            ("worktrees", WorkspaceTab::Branches, None, true),
            ("SEARCH", WorkspaceTab::Search, None, false),
        ];

        for (name, expected_tab, expected_subview, expected_wt) in cases {
            let after = parse_launch_args(&s(&[r"C:\repo\app", "--tab", name]));
            assert_eq!(after.repo_path, Some(PathBuf::from(r"C:\repo\app")));
            assert_eq!(after.initial_tab, Some(expected_tab), "tab={name}");
            assert_eq!(
                after.initial_pointer_subview, expected_subview,
                "tab={name}"
            );
            assert_eq!(after.open_worktrees, expected_wt, "tab={name}");

            let eq_form = parse_launch_args(&s(&[&format!("--tab={name}"), r"C:\repo\app"]));
            assert_eq!(eq_form, after, "eq form should match space form for {name}");
        }

        let diff_flag = parse_launch_args(&s(&[r"C:\repo\app", "--diff", "src/lib.rs"]));
        assert_eq!(diff_flag.repo_path, Some(PathBuf::from(r"C:\repo\app")));
        assert_eq!(diff_flag.initial_tab, Some(WorkspaceTab::ChangesDiff));
        assert_eq!(diff_flag.diff_file.as_deref(), Some("src/lib.rs"));

        let diff_eq = parse_launch_args(&s(&["--diff=Cargo.toml", r"C:\repo\app"]));
        assert_eq!(diff_eq.repo_path, Some(PathBuf::from(r"C:\repo\app")));
        assert_eq!(diff_eq.initial_tab, Some(WorkspaceTab::ChangesDiff));
        assert_eq!(diff_eq.diff_file.as_deref(), Some("Cargo.toml"));

        let file_flag = parse_launch_args(&s(&[r"C:\repo\app", "--file", "src/cli.rs"]));
        assert_eq!(file_flag.initial_tab, Some(WorkspaceTab::ChangesDiff));
        assert_eq!(file_flag.diff_file.as_deref(), Some("src/cli.rs"));

        let file_eq = parse_launch_args(&s(&[r"C:\repo\app", "--file=README.md"]));
        assert_eq!(file_eq.initial_tab, Some(WorkspaceTab::ChangesDiff));
        assert_eq!(file_eq.diff_file.as_deref(), Some("README.md"));

        let conflicts_flag = parse_launch_args(&s(&[r"C:\repo\app", "--conflicts"]));
        assert_eq!(
            conflicts_flag.repo_path,
            Some(PathBuf::from(r"C:\repo\app"))
        );
        assert_eq!(conflicts_flag.initial_tab, Some(WorkspaceTab::ChangesDiff));
        assert!(conflicts_flag.open_conflicts);

        let wt_plural = parse_launch_args(&s(&[r"C:\repo\app", "--worktrees"]));
        assert_eq!(wt_plural.initial_tab, Some(WorkspaceTab::Branches));
        assert!(wt_plural.open_worktrees);

        let wt_singular = parse_launch_args(&s(&["--worktree", r"C:\repo\app"]));
        assert_eq!(wt_singular.repo_path, Some(PathBuf::from(r"C:\repo\app")));
        assert_eq!(wt_singular.initial_tab, Some(WorkspaceTab::Branches));
        assert!(wt_singular.open_worktrees);
    }

    #[test]
    fn test_parse_launch_args_unknown_and_missing_flag_values() {
        let missing_tab = parse_launch_args(&s(&[r"C:\repo\app", "--tab"]));
        assert_eq!(missing_tab.repo_path, Some(PathBuf::from(r"C:\repo\app")));
        assert_eq!(missing_tab.initial_tab, None);

        let missing_tab_before_flag =
            parse_launch_args(&s(&["--tab", "--conflicts", r"C:\repo\app"]));
        assert_eq!(
            missing_tab_before_flag.repo_path,
            Some(PathBuf::from(r"C:\repo\app"))
        );
        assert_eq!(
            missing_tab_before_flag.initial_tab,
            Some(WorkspaceTab::ChangesDiff)
        );
        assert!(missing_tab_before_flag.open_conflicts);

        let unknown_tab = parse_launch_args(&s(&["--tab", "nonexistent", r"C:\repo\app"]));
        assert_eq!(unknown_tab.repo_path, Some(PathBuf::from(r"C:\repo\app")));
        assert_eq!(unknown_tab.initial_tab, None);

        let empty_eq = parse_launch_args(&s(&[
            "--tab=",
            "--diff=",
            "--file=",
            "--unknown-flag",
            r"C:\repo\app",
        ]));
        assert_eq!(empty_eq.repo_path, Some(PathBuf::from(r"C:\repo\app")));
        assert_eq!(empty_eq.initial_tab, None);
        assert_eq!(empty_eq.diff_file, None);

        let missing_diff_val = parse_launch_args(&s(&[r"C:\repo\app", "--diff", "--worktree"]));
        assert_eq!(missing_diff_val.diff_file, None);
        assert!(missing_diff_val.open_worktrees);
        assert_eq!(missing_diff_val.initial_tab, Some(WorkspaceTab::Branches));
    }

    #[test]
    fn test_pop_rebase_msg_queue_keep_default_preserves_editmsg() {
        let tmp = tempfile::tempdir().unwrap();
        let queue_path = tmp.path().join("msgs.json");
        let editmsg_path = tmp.path().join("COMMIT_EDITMSG");

        let git_combined = "feat: parent title\n\nParent body\n\nfeat: squashed title\n";
        std::fs::write(&editmsg_path, git_combined).unwrap();

        let msgs = vec![
            REBASE_MSG_KEEP_DEFAULT.to_string(),
            "fix: next reword".to_string(),
        ];
        std::fs::write(&queue_path, serde_json::to_string(&msgs).unwrap()).unwrap();

        // First pop sees sentinel: pops queue entry, leaves COMMIT_EDITMSG untouched.
        pop_rebase_msg_queue(&editmsg_path, &queue_path).unwrap();
        assert_eq!(
            std::fs::read_to_string(&editmsg_path).unwrap(),
            git_combined
        );
        let remaining: Vec<String> =
            serde_json::from_str(&std::fs::read_to_string(&queue_path).unwrap()).unwrap();
        assert_eq!(remaining, vec!["fix: next reword".to_string()]);

        // Second pop overwrites COMMIT_EDITMSG with the next explicit message.
        pop_rebase_msg_queue(&editmsg_path, &queue_path).unwrap();
        assert_eq!(
            std::fs::read_to_string(&editmsg_path).unwrap(),
            "fix: next reword\n"
        );
    }

    #[test]
    fn test_try_run_internal_helper_args_error_paths() {
        assert!(try_run_internal_helper_args(&[]).is_none());
        assert!(try_run_internal_helper_args(&s(&["open", r"C:\repo"])).is_none());

        let seq_missing_path = try_run_internal_helper_args(&s(&[FLAG_INTERNAL_REBASE_SEQ]));
        assert!(matches!(seq_missing_path, Some(Err(ref m)) if m.contains("git-rebase-todo")));

        let msg_missing_path = try_run_internal_helper_args(&s(&[FLAG_INTERNAL_REBASE_MSG]));
        assert!(matches!(msg_missing_path, Some(Err(ref m)) if m.contains("COMMIT_EDITMSG")));

        if std::env::var(ENV_REBASE_TODO_PATH).is_err() {
            let seq_missing_env =
                try_run_internal_helper_args(&s(&[FLAG_INTERNAL_REBASE_SEQ, "todo.txt"]));
            assert!(
                matches!(seq_missing_env, Some(Err(ref m)) if m.contains(ENV_REBASE_TODO_PATH))
            );
        }

        if std::env::var(ENV_REBASE_MSG_QUEUE_PATH).is_err() {
            let msg_missing_env =
                try_run_internal_helper_args(&s(&[FLAG_INTERNAL_REBASE_MSG, "COMMIT_EDITMSG"]));
            assert!(
                matches!(msg_missing_env, Some(Err(ref m)) if m.contains(ENV_REBASE_MSG_QUEUE_PATH))
            );
        }
    }
}
