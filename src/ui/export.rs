use crate::git::RepoSnapshot;
use crate::git::cascade::PointerRefDiff;
use crate::git::health::{HealthIssue, HealthSeverity};
use crate::runner::ForeachRunState;
use crate::ui::foreach_panel::ActiveRunRef;
use serde::Serialize;
use std::collections::HashMap;
use std::fmt::Write as _;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Markdown,
    Json,
}

#[derive(Serialize)]
struct HealthReportJson<'a> {
    repo_name: &'a str,
    total_issues: usize,
    errors: usize,
    warnings: usize,
    info: usize,
    issues: Vec<HealthIssueJson<'a>>,
}

#[derive(Serialize)]
struct HealthIssueJson<'a> {
    id: &'a str,
    severity: &'static str,
    submodule_id: &'a str,
    title: &'a str,
    detail: &'a str,
    safe_for_batch_fix: bool,
    fix_label: Option<&'a str>,
}

/// Format a repository Health Audit report as GitHub-flavored Markdown.
pub fn format_health_report_markdown(repo_name: &str, issues: &[HealthIssue]) -> String {
    let errors = issues
        .iter()
        .filter(|i| i.severity == HealthSeverity::Error)
        .count();
    let warnings = issues
        .iter()
        .filter(|i| i.severity == HealthSeverity::Warning)
        .count();
    let info = issues.len().saturating_sub(errors + warnings);

    let mut out = String::new();
    let _ = writeln!(out, "# SubFlow Health Audit Report — {repo_name}\n");
    let _ = writeln!(
        out,
        "- **Total issues:** {} ({} errors, {} warnings, {} info)\n",
        issues.len(),
        errors,
        warnings,
        info
    );

    if issues.is_empty() {
        out.push_str("All submodules passed health checks with no issues.\n");
        return out;
    }

    out.push_str("| Severity | Submodule | Issue | Safe Auto-Fix |\n");
    out.push_str("| :--- | :--- | :--- | :--- |\n");
    for issue in issues {
        let safe = if issue.safe_for_batch_fix {
            "Yes"
        } else {
            "No"
        };
        let title = issue.title.replace('|', "\\|");
        let sub = issue.submodule_id.replace('|', "\\|");
        let _ = writeln!(
            out,
            "| {} | `{}` | {} | {} |",
            issue.severity.label(),
            sub,
            title,
            safe
        );
    }

    out.push_str("\n## Details\n\n");
    for issue in issues {
        let _ = writeln!(
            out,
            "### [{}] `{}` — {}",
            issue.severity.label(),
            issue.submodule_id,
            issue.title
        );
        let _ = writeln!(out, "{}\n", issue.detail);
    }

    out
}

/// Format a repository Health Audit report as pretty-printed JSON.
pub fn format_health_report_json(
    repo_name: &str,
    issues: &[HealthIssue],
) -> Result<String, serde_json::Error> {
    let errors = issues
        .iter()
        .filter(|i| i.severity == HealthSeverity::Error)
        .count();
    let warnings = issues
        .iter()
        .filter(|i| i.severity == HealthSeverity::Warning)
        .count();
    let info = issues.len().saturating_sub(errors + warnings);

    let payload = HealthReportJson {
        repo_name,
        total_issues: issues.len(),
        errors,
        warnings,
        info,
        issues: issues
            .iter()
            .map(|i| HealthIssueJson {
                id: &i.id,
                severity: i.severity.label(),
                submodule_id: &i.submodule_id,
                title: &i.title,
                detail: &i.detail,
                safe_for_batch_fix: i.safe_for_batch_fix,
                fix_label: i.fix_label.as_deref(),
            })
            .collect(),
    };
    serde_json::to_string_pretty(&payload)
}

#[derive(Serialize)]
struct SingleRunJson<'a> {
    kind: &'static str,
    run_id: u64,
    command: &'a str,
    shell: &'static str,
    dry_run: bool,
    elapsed_secs: f32,
    passed: usize,
    failed: usize,
    total: usize,
    targets: Vec<RunTargetJson<'a>>,
}

#[derive(Serialize)]
struct PipelineRunJson<'a> {
    kind: &'static str,
    run_id: u64,
    pipeline_name: &'a str,
    dry_run: bool,
    elapsed_secs: f32,
    steps: Vec<PipelineStepJson<'a>>,
}

#[derive(Serialize)]
struct PipelineStepJson<'a> {
    name: &'a str,
    command: &'a str,
    status: &'static str,
    passed: usize,
    failed: usize,
    total: usize,
    targets: Vec<RunTargetJson<'a>>,
}

#[derive(Serialize)]
struct RunTargetJson<'a> {
    id: &'a str,
    status: String,
    duration_ms: Option<u128>,
    lines: Vec<String>,
}

fn collect_targets_json(run: &ForeachRunState) -> Vec<RunTargetJson<'_>> {
    run.targets
        .iter()
        .map(|t| RunTargetJson {
            id: &t.target.id,
            status: t.status.label(),
            duration_ms: t.duration.map(|d| d.as_millis()),
            lines: t.lines.iter().map(|l| l.text.clone()).collect(),
        })
        .collect()
}

fn write_single_run_markdown(out: &mut String, run: &ForeachRunState, heading: &str) {
    let counts = run.counts();
    let _ = writeln!(out, "{heading}");
    let _ = writeln!(out, "- **Command:** `{}`", run.command);
    let _ = writeln!(out, "- **Shell:** {}", run.shell.label());
    let _ = writeln!(
        out,
        "- **Dry Run:** {}",
        if run.dry_run { "Yes" } else { "No" }
    );
    let _ = writeln!(
        out,
        "- **Summary:** {}/{} passed, {} failed ({:.2}s)\n",
        counts.passed,
        counts.total,
        counts.failed,
        run.elapsed().as_secs_f32()
    );

    out.push_str("| Target | Status | Duration |\n");
    out.push_str("| :--- | :--- | :--- |\n");
    for t in &run.targets {
        let dur = t
            .duration
            .map(|d| format!("{:.2}s", d.as_secs_f32()))
            .unwrap_or_else(|| "-".to_string());
        let _ = writeln!(
            out,
            "| `{}` | {} | {} |",
            t.target.id,
            t.status.label(),
            dur
        );
    }
    out.push('\n');

    for t in &run.targets {
        if t.lines.is_empty() {
            continue;
        }
        let _ = writeln!(out, "### `{}` ({})\n", t.target.id, t.status.label());
        out.push_str("```text\n");
        for l in &t.lines {
            out.push_str(&l.text);
            out.push('\n');
        }
        out.push_str("```\n\n");
    }
}

/// Format an active Foreach or Pipeline run as Markdown.
pub fn format_run_report_markdown(run: ActiveRunRef<'_>) -> String {
    let mut out = String::new();
    match run {
        ActiveRunRef::Single(r) => {
            write_single_run_markdown(&mut out, r, "# SubFlow Foreach Execution Report\n");
        }
        ActiveRunRef::Pipeline(p) => {
            let _ = writeln!(
                out,
                "# SubFlow Workflow Pipeline Report — {}\n",
                p.pipeline_name
            );
            let _ = writeln!(
                out,
                "- **Dry Run:** {}",
                if p.dry_run { "Yes" } else { "No" }
            );
            let _ = writeln!(out, "- **Steps:** {}", p.steps.len());
            let _ = writeln!(out, "- **Elapsed:** {:.2}s\n", p.elapsed().as_secs_f32());
            for (idx, st) in p.steps.iter().enumerate() {
                let heading = format!(
                    "## Step {}: {} ({})\n",
                    idx + 1,
                    st.step.name,
                    st.status.label()
                );
                write_single_run_markdown(&mut out, &st.foreach_state, &heading);
            }
        }
    }
    out
}

/// Format an active Foreach or Pipeline run as pretty-printed JSON.
pub fn format_run_report_json(run: ActiveRunRef<'_>) -> Result<String, serde_json::Error> {
    match run {
        ActiveRunRef::Single(r) => {
            let counts = r.counts();
            let payload = SingleRunJson {
                kind: "foreach",
                run_id: r.run_id,
                command: &r.command,
                shell: r.shell.label(),
                dry_run: r.dry_run,
                elapsed_secs: r.elapsed().as_secs_f32(),
                passed: counts.passed,
                failed: counts.failed,
                total: counts.total,
                targets: collect_targets_json(r),
            };
            serde_json::to_string_pretty(&payload)
        }
        ActiveRunRef::Pipeline(p) => {
            let payload = PipelineRunJson {
                kind: "pipeline",
                run_id: p.run_id,
                pipeline_name: &p.pipeline_name,
                dry_run: p.dry_run,
                elapsed_secs: p.elapsed().as_secs_f32(),
                steps: p
                    .steps
                    .iter()
                    .map(|st| {
                        let c = st.foreach_state.counts();
                        PipelineStepJson {
                            name: &st.step.name,
                            command: &st.step.command,
                            status: st.status.label(),
                            passed: c.passed,
                            failed: c.failed,
                            total: c.total,
                            targets: collect_targets_json(&st.foreach_state),
                        }
                    })
                    .collect(),
            };
            serde_json::to_string_pretty(&payload)
        }
    }
}

/// Format a Pointer Sync / Submodule Pointer Diff Changelog as Markdown.
pub fn format_pointer_changelog_markdown(
    snapshot: &RepoSnapshot,
    commit_logs: &HashMap<String, Vec<String>>,
    pointer_diffs: &[PointerRefDiff],
) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "# Submodule Pointer Changelog — {}\n",
        snapshot.repo_name
    );

    let drifted = snapshot.drifted_direct_submodules();
    if !drifted.is_empty() {
        out.push_str("## Working-Tree Pointer Drift\n\n");
        for node in drifted {
            let _ = writeln!(
                out,
                "### `{}` (`{}..{}`)",
                node.id,
                node.short_recorded_sha(),
                node.short_head_sha()
            );
            if let Some(logs) = commit_logs.get(&node.id)
                && !logs.is_empty()
            {
                for line in logs {
                    let _ = writeln!(out, "- {line}");
                }
            } else if let Some(subj) = &node.head_subject {
                let _ = writeln!(out, "- {subj}");
            }
            out.push('\n');
        }
    }

    if !pointer_diffs.is_empty() {
        out.push_str("## Ref Comparison Pointer Changes\n\n");
        for diff in pointer_diffs {
            let mut tags = Vec::new();
            if diff.is_rewind {
                tags.push("rewind");
            }
            if diff.commits_missing {
                tags.push("commits not present");
            }
            let suffix = if tags.is_empty() {
                String::new()
            } else {
                format!(" [{}]", tags.join(", "))
            };
            let _ = writeln!(
                out,
                "### `{}` (`{} -> {}`){suffix}",
                diff.submodule_path, diff.old_sha, diff.new_sha
            );
            for line in &diff.commits {
                let _ = writeln!(out, "- {line}");
            }
            out.push('\n');
        }
    }

    if snapshot.drifted_direct_submodules().is_empty() && pointer_diffs.is_empty() {
        out.push_str("No submodule pointer changes recorded.\n");
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::health::HealthIssueKind;
    use crate::git::{BranchState, LogLine, LogStream, ShellMode};
    use crate::runner::{ExecutionMode, ForeachRequest, ForeachTarget, TargetStatus};
    use std::path::PathBuf;
    use std::time::Duration;

    #[test]
    fn test_health_report_markdown_and_valid_json() {
        let issues = vec![HealthIssue {
            id: "i1".into(),
            kind: HealthIssueKind::DetachedHead {
                suggested_branch: "main".into(),
            },
            severity: HealthSeverity::Warning,
            submodule_id: "libs/core".into(),
            submodule_path: PathBuf::from("C:/repo/libs/core"),
            parent_repo_path: PathBuf::from("C:/repo"),
            rel_path_in_parent: "libs/core".into(),
            title: "Detached HEAD".into(),
            detail: "Submodule is detached".into(),
            fix_label: Some("Checkout main".into()),
            safe_for_batch_fix: true,
        }];

        let md = format_health_report_markdown("demo", &issues);
        assert!(md.contains("# SubFlow Health Audit Report — demo"));
        assert!(md.contains("`libs/core`"));
        assert!(md.contains("Detached HEAD"));

        let json_str = format_health_report_json("demo", &issues).expect("json");
        let parsed: serde_json::Value = serde_json::from_str(&json_str).expect("valid json");
        assert_eq!(parsed["repo_name"], "demo");
        assert_eq!(parsed["total_issues"], 1);
        assert_eq!(parsed["warnings"], 1);
        assert_eq!(parsed["issues"][0]["submodule_id"], "libs/core");
    }

    #[test]
    fn test_foreach_run_report_markdown_and_valid_json() {
        let req = ForeachRequest {
            run_id: 7,
            command: "git status -sb".into(),
            shell: ShellMode::DirectGit,
            targets: vec![ForeachTarget::from_root(
                std::path::Path::new("C:/repo"),
                "demo",
                "abcdef1",
            )],
            mode: ExecutionMode::Parallel { max_workers: 4 },
            dry_run: false,
        };
        let mut run = ForeachRunState::new(&req);
        run.targets[0].status = TargetStatus::Succeeded;
        run.targets[0].duration = Some(Duration::from_millis(42));
        run.targets[0].lines.push_back(LogLine {
            stream: LogStream::Stdout,
            text: "## main".into(),
        });

        let md = format_run_report_markdown(ActiveRunRef::Single(&run));
        assert!(md.contains("git status -sb"));
        assert!(md.contains("## main"));

        let json_str = format_run_report_json(ActiveRunRef::Single(&run)).expect("json");
        let parsed: serde_json::Value = serde_json::from_str(&json_str).expect("valid json");
        assert_eq!(parsed["kind"], "foreach");
        assert_eq!(parsed["passed"], 1);
        assert_eq!(parsed["targets"][0]["lines"][0], "## main");
    }

    #[test]
    fn test_pointer_changelog_markdown() {
        let snap = RepoSnapshot {
            root_path: PathBuf::from("C:/repo"),
            repo_name: "demo".into(),
            head_sha: "1111111".into(),
            head_subject: "init".into(),
            branch: BranchState::Branch("main".into()),
            ahead: 0,
            behind: 0,
            staged_count: 0,
            unstaged_count: 0,
            untracked_count: 0,
            tree: Vec::new(),
            flat_submodules: Vec::new(),
        };
        let diffs = vec![PointerRefDiff {
            submodule_path: "libs/core".into(),
            old_sha: "aaaa111".into(),
            new_sha: "bbbb222".into(),
            is_rewind: true,
            commits_missing: false,
            commits: vec!["> bbbb222 Revert breaking change".into()],
        }];
        let md = format_pointer_changelog_markdown(&snap, &HashMap::new(), &diffs);
        assert!(md.contains("libs/core"));
        assert!(md.contains("[rewind]"));
        assert!(md.contains("Revert breaking change"));
    }
}
