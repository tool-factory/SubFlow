pub mod bisect;
pub mod branch;
pub mod cascade;
pub mod clone;
pub mod cmd;
pub mod composer;
pub mod conflict;
pub mod diff;
pub mod fleet;
pub mod health;
pub mod history;
pub mod large_repo;
pub mod manage;
pub mod rebase;
pub mod repo_ops;
pub mod search;
pub mod security;
pub mod snapshot;
pub mod stash;
pub mod submodule;
pub mod worktree;

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum GitError {
    #[error("Git executable not found in PATH or standard locations")]
    GitNotFound,
    #[error("Not a Git repository: {0}")]
    NotARepo(PathBuf),
    #[error("Git command failed ({code:?}): {stderr}")]
    CommandFailed { code: Option<i32>, stderr: String },
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Invalid command syntax: {0}")]
    InvalidCommand(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShellMode {
    DirectGit,
    PowerShell,
    GitBash,
    Cmd,
}

impl ShellMode {
    pub const ALL: [ShellMode; 4] = [
        ShellMode::DirectGit,
        ShellMode::PowerShell,
        ShellMode::GitBash,
        ShellMode::Cmd,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ShellMode::DirectGit => "Direct git",
            ShellMode::PowerShell => "PowerShell",
            ShellMode::GitBash => "Git Bash (sh)",
            ShellMode::Cmd => "CMD",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogStream {
    Stdout,
    Stderr,
    System,
}

#[derive(Debug, Clone)]
pub struct LogLine {
    pub stream: LogStream,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InitState {
    Clean,
    Uninitialized,
    PointerDrift,
    MergeConflict,
}

impl InitState {
    pub fn label(self) -> &'static str {
        match self {
            InitState::Clean => "Synced",
            InitState::Uninitialized => "Uninit",
            InitState::PointerDrift => "Drift",
            InitState::MergeConflict => "Conflict",
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub enum BranchState {
    Branch(String),
    Detached,
    #[default]
    Unknown,
}

impl BranchState {
    pub fn display(&self) -> &str {
        match self {
            BranchState::Branch(b) => b.as_str(),
            BranchState::Detached => "HEAD (detached)",
            BranchState::Unknown => "—",
        }
    }

    pub fn is_detached(&self) -> bool {
        matches!(self, BranchState::Detached)
    }
}

#[derive(Debug, Clone)]
pub struct SubmoduleNode {
    /// Normalized forward-slash relative path from repository root (unique identifier).
    pub id: String,
    /// Logical submodule name from `.gitmodules`.
    pub name: String,
    /// Relative path from repository root.
    pub rel_path: PathBuf,
    /// Absolute path on disk.
    pub abs_path: PathBuf,
    /// Parent submodule id if nested inside another submodule, or `None` if direct child of root.
    pub parent_id: Option<String>,
    /// Nesting depth (0 = direct child of root repo).
    pub depth: usize,
    /// Remote URL from `.gitmodules`.
    pub url: String,
    /// Optional tracked branch configured in `.gitmodules`.
    pub tracked_branch: Option<String>,
    /// Initialization / gitlink sync state.
    pub state: InitState,
    /// Commit SHA recorded by the parent repository's gitlink.
    pub recorded_sha: String,
    /// Actual checked-out `HEAD` SHA inside the submodule (if initialized).
    pub head_sha: Option<String>,
    /// Short subject of the submodule's `HEAD` commit.
    pub head_subject: Option<String>,
    /// Current branch or detached state.
    pub branch: BranchState,
    /// Commits ahead of upstream tracking branch.
    pub ahead: u32,
    /// Commits behind upstream tracking branch.
    pub behind: u32,
    pub staged_count: usize,
    pub unstaged_count: usize,
    pub untracked_count: usize,
    /// True if the updated gitlink pointer is already staged in the immediate parent repo.
    pub pointer_staged_in_parent: bool,
    /// Nested child submodules.
    pub children: Vec<SubmoduleNode>,
}

impl SubmoduleNode {
    pub fn is_dirty(&self) -> bool {
        self.staged_count > 0 || self.unstaged_count > 0 || self.untracked_count > 0
    }

    pub fn total_changes(&self) -> usize {
        self.staged_count + self.unstaged_count + self.untracked_count
    }

    pub fn is_drifted(&self) -> bool {
        self.state == InitState::PointerDrift
            || matches!(
                (&self.head_sha, self.recorded_sha.as_str()),
                (Some(head), rec) if !rec.is_empty() && !head.starts_with(rec) && !rec.starts_with(head.as_str())
            )
    }

    pub fn short_recorded_sha(&self) -> &str {
        short_sha(&self.recorded_sha)
    }

    pub fn short_head_sha(&self) -> &str {
        self.head_sha.as_deref().map(short_sha).unwrap_or("—")
    }
}

pub fn short_sha(sha: &str) -> &str {
    if sha.len() <= 7 {
        return sha;
    }
    let end = sha.floor_char_boundary(7);
    &sha[..end]
}

#[derive(Debug, Clone)]
pub struct RepoSnapshot {
    pub root_path: PathBuf,
    pub repo_name: String,
    pub branch: BranchState,
    pub head_sha: String,
    pub head_subject: String,
    pub ahead: u32,
    pub behind: u32,
    pub staged_count: usize,
    pub unstaged_count: usize,
    pub untracked_count: usize,
    /// Recursive tree of submodules.
    pub tree: Vec<SubmoduleNode>,
    /// Flattened list of all submodules in depth-first traversal order.
    pub flat_submodules: Vec<SubmoduleNode>,
}

impl RepoSnapshot {
    pub fn find_submodule(&self, id: &str) -> Option<&SubmoduleNode> {
        self.flat_submodules.iter().find(|s| s.id == id)
    }

    pub fn drifted_direct_submodules(&self) -> Vec<&SubmoduleNode> {
        self.flat_submodules
            .iter()
            .filter(|s| s.parent_id.is_none() && s.is_drifted())
            .collect()
    }

    pub fn drifted_count(&self) -> usize {
        self.flat_submodules
            .iter()
            .filter(|s| s.is_drifted())
            .count()
    }

    pub fn dirty_count(&self) -> usize {
        self.flat_submodules.iter().filter(|s| s.is_dirty()).count()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
    Untracked,
    Unmerged,
    TypeChanged,
}

impl ChangeKind {
    pub fn short_code(&self) -> &'static str {
        match self {
            ChangeKind::Added => "A",
            ChangeKind::Modified => "M",
            ChangeKind::Deleted => "D",
            ChangeKind::Renamed => "R",
            ChangeKind::Copied => "C",
            ChangeKind::Untracked => "?",
            ChangeKind::Unmerged => "U",
            ChangeKind::TypeChanged => "T",
        }
    }
}

#[derive(Debug, Clone)]
pub struct FileChange {
    pub path: String,
    pub orig_path: Option<String>,
    pub index_status: Option<ChangeKind>,
    pub worktree_status: Option<ChangeKind>,
}

impl FileChange {
    pub fn is_staged(&self) -> bool {
        self.index_status.is_some() && !matches!(self.index_status, Some(ChangeKind::Untracked))
    }

    pub fn is_unstaged(&self) -> bool {
        self.worktree_status.is_some()
            && !matches!(self.worktree_status, Some(ChangeKind::Untracked))
    }

    pub fn is_untracked(&self) -> bool {
        matches!(self.worktree_status, Some(ChangeKind::Untracked))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_node(
        id: &str,
        parent_id: Option<&str>,
        dirty: usize,
        state: InitState,
    ) -> SubmoduleNode {
        SubmoduleNode {
            id: id.into(),
            name: id.into(),
            rel_path: PathBuf::from(id),
            abs_path: PathBuf::from(format!("/repo/{id}")),
            parent_id: parent_id.map(ToOwned::to_owned),
            depth: if parent_id.is_some() { 1 } else { 0 },
            url: "https://example.com/sub.git".into(),
            tracked_branch: Some("main".into()),
            state,
            recorded_sha: "11111112222222".into(),
            head_sha: Some("abcdef12345678".into()),
            head_subject: Some("sub commit".into()),
            branch: BranchState::Branch("main".into()),
            ahead: 0,
            behind: 0,
            staged_count: dirty,
            unstaged_count: 0,
            untracked_count: 0,
            pointer_staged_in_parent: false,
            children: Vec::new(),
        }
    }

    #[test]
    fn test_short_sha_utf8_safe() {
        assert_eq!(short_sha("1234567890abcdef"), "1234567");
        assert_eq!(short_sha("abc"), "abc");
        assert_eq!(short_sha("abc—def"), "abc—d");
        assert_eq!(short_sha("abcdef🚀"), "abcdef");
    }

    #[test]
    fn test_enums_labels_and_branch_state() {
        assert_eq!(ShellMode::DirectGit.label(), "Direct git");
        assert_eq!(ShellMode::PowerShell.label(), "PowerShell");
        assert_eq!(ShellMode::GitBash.label(), "Git Bash (sh)");
        assert_eq!(ShellMode::Cmd.label(), "CMD");

        assert_eq!(InitState::Clean.label(), "Synced");
        assert_eq!(InitState::Uninitialized.label(), "Uninit");
        assert_eq!(InitState::PointerDrift.label(), "Drift");
        assert_eq!(InitState::MergeConflict.label(), "Conflict");

        assert_eq!(BranchState::Branch("dev".into()).display(), "dev");
        assert!(!BranchState::Branch("dev".into()).is_detached());
        assert_eq!(BranchState::Detached.display(), "HEAD (detached)");
        assert!(BranchState::Detached.is_detached());
        assert_eq!(BranchState::Unknown.display(), "—");
        assert!(!BranchState::Unknown.is_detached());
    }

    #[test]
    fn test_file_change_and_change_kind_helpers() {
        assert_eq!(ChangeKind::Added.short_code(), "A");
        assert_eq!(ChangeKind::Modified.short_code(), "M");
        assert_eq!(ChangeKind::Deleted.short_code(), "D");
        assert_eq!(ChangeKind::Renamed.short_code(), "R");
        assert_eq!(ChangeKind::Copied.short_code(), "C");
        assert_eq!(ChangeKind::Untracked.short_code(), "?");
        assert_eq!(ChangeKind::Unmerged.short_code(), "U");
        assert_eq!(ChangeKind::TypeChanged.short_code(), "T");

        let staged_only = FileChange {
            path: "a.rs".into(),
            orig_path: None,
            index_status: Some(ChangeKind::Added),
            worktree_status: None,
        };
        assert!(
            staged_only.is_staged() && !staged_only.is_unstaged() && !staged_only.is_untracked()
        );

        let dual = FileChange {
            path: "b.rs".into(),
            orig_path: None,
            index_status: Some(ChangeKind::Modified),
            worktree_status: Some(ChangeKind::Modified),
        };
        assert!(dual.is_staged() && dual.is_unstaged() && !dual.is_untracked());

        let untracked = FileChange {
            path: "new.txt".into(),
            orig_path: None,
            index_status: None,
            worktree_status: Some(ChangeKind::Untracked),
        };
        assert!(!untracked.is_staged() && !untracked.is_unstaged() && untracked.is_untracked());
    }

    #[test]
    fn test_repo_snapshot_and_submodule_node_aggregates() {
        let n1 = sample_node("libs/a", None, 2, InitState::PointerDrift);
        let n2 = sample_node("libs/a/inner", Some("libs/a"), 0, InitState::PointerDrift);
        let mut n3 = sample_node("libs/clean", None, 0, InitState::Clean);
        n3.head_sha = None;

        assert_eq!(n1.total_changes(), 2);
        assert!(n1.is_dirty());
        assert!(n1.is_drifted());
        assert_eq!(n1.short_recorded_sha(), "1111111");
        assert_eq!(n1.short_head_sha(), "abcdef1");
        assert_eq!(n3.short_head_sha(), "—");

        let snap = RepoSnapshot {
            root_path: PathBuf::from("/repo"),
            repo_name: "repo".into(),
            branch: BranchState::Branch("main".into()),
            head_sha: "deadbeef1234".into(),
            head_subject: "init".into(),
            ahead: 0,
            behind: 0,
            staged_count: 0,
            unstaged_count: 0,
            untracked_count: 0,
            tree: vec![n1.clone(), n3.clone()],
            flat_submodules: vec![n1, n2, n3],
        };

        assert_eq!(snap.dirty_count(), 1);
        assert_eq!(snap.drifted_count(), 2);
        assert_eq!(snap.drifted_direct_submodules().len(), 1);
        assert_eq!(snap.drifted_direct_submodules()[0].id, "libs/a");
        assert!(snap.find_submodule("libs/a/inner").is_some());
        assert!(snap.find_submodule("missing").is_none());
    }
}
