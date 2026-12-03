use crate::git::GitError;
use crate::git::cascade::diff_submodule_pointers_between_refs;
use crate::git::cmd::{run_git_readonly_checked, validate_ref_arg};
use std::collections::HashMap;
use std::path::Path;

pub const CONVENTIONAL_TYPES: &[&str] = &[
    "feat", "fix", "refactor", "perf", "docs", "test", "chore", "build", "ci", "style", "revert",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConventionalCommitDraft {
    pub kind: &'static str,
    pub scope: String,
    pub breaking: bool,
    pub subject: String,
    pub body: String,
    pub trailers: Vec<(String, String)>,
}

impl Default for ConventionalCommitDraft {
    fn default() -> Self {
        Self {
            kind: "feat",
            scope: String::new(),
            breaking: false,
            subject: String::new(),
            body: String::new(),
            trailers: Vec::new(),
        }
    }
}

impl ConventionalCommitDraft {
    pub fn format_conventional_commit(&self) -> String {
        let mut header = self.kind.to_string();
        let scope = self.scope.trim();
        if !scope.is_empty() {
            header.push('(');
            header.push_str(scope);
            header.push(')');
        }
        if self.breaking {
            header.push('!');
        }
        header.push_str(": ");
        header.push_str(self.subject.trim());

        let mut sections = vec![header];
        let body = self.body.trim();
        if !body.is_empty() {
            sections.push(body.to_string());
        }
        let trailer_lines: Vec<String> = self
            .trailers
            .iter()
            .filter_map(|(k, v)| {
                let k = k.trim();
                let v = v.trim();
                if k.is_empty() || v.is_empty() {
                    None
                } else {
                    Some(format!("{k}: {v}"))
                }
            })
            .collect();
        if !trailer_lines.is_empty() {
            sections.push(trailer_lines.join("\n"));
        }
        sections.join("\n\n")
    }

    pub fn lint_subject(&self) -> Vec<String> {
        let mut warnings = Vec::new();
        let subject = self.subject.trim();
        if subject.is_empty() {
            warnings.push("Subject is required.".into());
            return warnings;
        }
        let first_line = self
            .format_conventional_commit()
            .lines()
            .next()
            .unwrap_or_default()
            .to_string();
        let len = first_line.chars().count();
        if len > 72 {
            warnings.push(format!("Header is {len} chars (recommended <= 72)."));
        } else if len > 50 {
            warnings.push(format!("Header is {len} chars (ideal <= 50)."));
        }
        if subject.ends_with('.') {
            warnings.push("Avoid trailing period in commit subject.".into());
        }
        warnings
    }
}

/// Deterministically suggest a Conventional Commit scope from staged relative paths (or active submodule name).
pub fn suggest_scope_from_paths(paths: &[String], submodule_name: Option<&str>) -> String {
    if let Some(name) = submodule_name.map(str::trim).filter(|s| !s.is_empty()) {
        return name.rsplit('/').next().unwrap_or(name).to_string();
    }
    let mut counts: HashMap<String, usize> = HashMap::new();
    for raw in paths {
        let norm = raw.replace('\\', "/");
        let segs: Vec<&str> = norm.split('/').filter(|s| !s.is_empty()).collect();
        let candidate = match segs.as_slice() {
            ["src", second, ..] if segs.len() >= 3 => *second,
            [first, ..] if segs.len() >= 2 => *first,
            [file] => file.split('.').next().unwrap_or(file),
            _ => continue,
        };
        *counts.entry(candidate.to_ascii_lowercase()).or_default() += 1;
    }
    counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
        .map(|(k, _)| k)
        .unwrap_or_default()
}

/// Generate a deterministic Markdown PR/Release summary for `base_ref..head_ref`, grouping commits
/// by Conventional Commit type plus diffstat and submodule pointer changes (zero AI/network).
pub fn generate_pr_summary_markdown(
    repo: &Path,
    base_ref: &str,
    head_ref: &str,
) -> Result<String, GitError> {
    let base = validate_ref_arg(base_ref, "Base ref")?;
    let head = validate_ref_arg(head_ref, "Head ref")?;
    let range = format!("{base}..{head}");

    let log_out = run_git_readonly_checked(repo, ["log", "--format=%h%x1f%s%x1f%an", &range])?;

    let mut features = Vec::new();
    let mut fixes = Vec::new();
    let mut refactors = Vec::new();
    let mut other = Vec::new();
    let mut breaking = Vec::new();

    for line in log_out.lines() {
        let parts: Vec<&str> = line.split('\x1f').collect();
        if parts.len() < 2 {
            continue;
        }
        let sha = parts[0].trim();
        let subj = parts[1].trim();
        let item = format!("- `{sha}` {subj}");
        let lower = subj.to_ascii_lowercase();
        if let Some((prefix, _)) = lower.split_once(':') {
            if prefix.ends_with('!') {
                breaking.push(item.clone());
            }
            if prefix.starts_with("feat") {
                features.push(item);
            } else if prefix.starts_with("fix") {
                fixes.push(item);
            } else if prefix.starts_with("refactor") || prefix.starts_with("perf") {
                refactors.push(item);
            } else {
                other.push(item);
            }
        } else {
            other.push(item);
        }
    }

    let diffstat = run_git_readonly_checked(repo, ["diff", "--stat", "--no-color", &range])
        .unwrap_or_default();
    let pointer_diffs = diff_submodule_pointers_between_refs(repo, base, head).unwrap_or_default();

    let mut md = format!("## Summary (`{base}` → `{head}`)\n");

    let push_section = |md: &mut String, title: &str, items: &[String]| {
        if !items.is_empty() {
            md.push_str(&format!("\n### {title}\n"));
            for it in items {
                md.push_str(it);
                md.push('\n');
            }
        }
    };

    push_section(&mut md, "Breaking Changes", &breaking);
    push_section(&mut md, "Features", &features);
    push_section(&mut md, "Bug Fixes", &fixes);
    push_section(&mut md, "Refactors & Performance", &refactors);
    push_section(&mut md, "Docs / Tests / Chore", &other);

    if !pointer_diffs.is_empty() {
        md.push_str("\n### Submodule Pointer Updates\n");
        for pd in &pointer_diffs {
            let status_note = if pd.is_rewind {
                "rewind"
            } else if pd.commits_missing {
                "commits not present locally"
            } else {
                "updated"
            };
            md.push_str(&format!(
                "- `{}`: `{}` → `{}` ({status_note})\n",
                pd.submodule_path, pd.old_sha, pd.new_sha
            ));
        }
    }

    if !diffstat.trim().is_empty() {
        md.push_str("\n### Diffstat\n```text\n");
        md.push_str(diffstat.trim());
        md.push_str("\n```\n");
    }

    Ok(md)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::cmd::run_git_checked;

    #[test]
    fn test_conventional_commit_format_scope_and_lint() {
        let draft = ConventionalCommitDraft {
            kind: "feat",
            scope: "worktree".into(),
            breaking: true,
            subject: "add auto-branch policy".into(),
            body: "Creates matching branches inside linked worktrees.".into(),
            trailers: vec![("Co-authored-by".into(), "Alice <a@example.com>".into())],
        };
        let rendered = draft.format_conventional_commit();
        assert!(rendered.starts_with("feat(worktree)!: add auto-branch policy\n\n"));
        assert!(rendered.contains("Co-authored-by: Alice <a@example.com>"));
        assert!(draft.lint_subject().is_empty());

        let scope = suggest_scope_from_paths(
            &[
                "src/ui/diff_view.rs".into(),
                "src/ui/syntax.rs".into(),
                "src/git/diff.rs".into(),
            ],
            None,
        );
        assert_eq!(scope, "ui");
        assert_eq!(suggest_scope_from_paths(&[], Some("libs/core")), "core");
    }

    #[test]
    fn test_generate_pr_summary_markdown_groups_commits() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path();
        run_git_checked(repo, ["init", "-b", "main"]).unwrap();
        run_git_checked(repo, ["config", "user.name", "SubFlow"]).unwrap();
        run_git_checked(repo, ["config", "user.email", "t@subflow.local"]).unwrap();
        run_git_checked(repo, ["config", "commit.gpgsign", "false"]).unwrap();

        std::fs::write(repo.join("a.txt"), "1\n").unwrap();
        run_git_checked(repo, ["add", "."]).unwrap();
        run_git_checked(repo, ["commit", "-m", "chore: init"]).unwrap();
        let base = run_git_readonly_checked(repo, ["rev-parse", "HEAD"])
            .unwrap()
            .trim()
            .to_string();

        std::fs::write(repo.join("a.txt"), "2\n").unwrap();
        run_git_checked(repo, ["add", "."]).unwrap();
        run_git_checked(repo, ["commit", "-m", "feat(ui)!: add syntax highlighting"]).unwrap();

        std::fs::write(repo.join("b.txt"), "3\n").unwrap();
        run_git_checked(repo, ["add", "."]).unwrap();
        run_git_checked(repo, ["commit", "-m", "fix: handle empty diff"]).unwrap();

        let md = generate_pr_summary_markdown(repo, &base, "HEAD").unwrap();
        assert!(md.contains("### Breaking Changes"));
        assert!(md.contains("### Features"));
        assert!(md.contains("### Bug Fixes"));
        assert!(md.contains("### Diffstat"));
    }
}
