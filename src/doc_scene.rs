use crate::config::ThemeMode;
use crate::ui::branches_panel::BranchesSubView;
use crate::ui::diff_panel::ChangesSubView;
use crate::ui::diff_view::DiffViewMode;
use crate::ui::history_panel::HistorySubView;
use crate::ui::pointer_sync::PointerSubView;
use crate::ui::{FocusTarget, WorkspaceTab};
use std::path::PathBuf;

/// Deterministic scene automation commands used by `tools/doc-shots` and headless UI tests.
#[derive(Debug, Clone)]
pub enum DocSceneCommand {
    /// Update active theme & zoom directly without triggering a toast or writing config to disk.
    SetTheme { mode: ThemeMode, zoom: f32 },
    /// Open a repository (`Some(path)`), or reset `snapshot = None` to display the Welcome Hero
    /// screen while preserving `config.recent_repos`.
    OpenRepo(Option<PathBuf>),
    /// Close all open modals, worktree modals, clone/init modals, command palette, blame drawer,
    /// and clear any active toast notification.
    CloseOverlays,
    /// Focus either the root repository or a specific submodule by id.
    Focus(FocusTarget),
    /// Switch the active workspace tab and trigger its associated loader.
    SwitchTab(WorkspaceTab),
    /// Configure the Changes / Diff tab view mode, sub-view, file selection, and line selection.
    SetChangesView {
        sub_view: ChangesSubView,
        diff_mode: DiffViewMode,
        word_diff: bool,
        select_file_substring: Option<String>,
        select_staged: bool,
        select_lines: Vec<usize>,
        also_stage_parent: bool,
    },
    /// Configure the History tab sub-view, `--all` toggle, and ref compare inputs.
    SetHistoryView {
        sub_view: HistorySubView,
        all_branches: bool,
        compare_base: Option<String>,
        compare_head: Option<String>,
    },
    /// Configure the Pointer Sync tab sub-view, ref compare inputs, and optional cascade dry-run.
    SetPointerView {
        sub_view: PointerSubView,
        compare_base: Option<String>,
        compare_head: Option<String>,
        run_cascade_dry_run: bool,
    },
    /// Configure the Branches & Worktrees tab sub-view.
    SetBranchesView(BranchesSubView),
    /// Run a cross-repo fleet code search in the Search tab.
    RunFleetSearch { query: String },
    /// Trigger a full submodule health audit in the Health tab.
    RunHealthAudit,
    /// Open the Command Palette pre-filled with `query`.
    OpenCommandPalette { query: String },
    /// Open the Settings modal populated from the current `AppConfig`.
    OpenSettingsModal,
    /// Open the Clone Repository modal populated with deterministic mid-progress logs.
    OpenCloneModalPreview,
    /// Open the Add Worktree modal pre-configured for spin-out & ignored-file copying.
    OpenAddWorktreeSpinOutModal,
    /// Open the Blame / File History drawer for `rel_path`.
    OpenBlameDrawer {
        rel_path: String,
        history_mode: bool,
    },
    /// Seed a deterministic completed Foreach run (`git status -sb`) and `@core-team` saved group.
    SeedDeterministicForeachRun,
    /// Seed a deterministic completed 3-step *Sync Tracked Branches* workflow pipeline run.
    SeedDeterministicPipelineRun,
    /// Open the Visual Interactive Rebase modal populated with deterministic stacked branch commits.
    OpenRebaseModalPreview,
    /// Activate a deterministic `git bisect` banner with submodule gitlink culprit drill-down + rich filter bar.
    OpenBisectSubmodulePreview,
    /// Open the Conventional Commit Composer modal over the syntax-highlighted split diff view.
    OpenCommitComposerPreview,
    /// Open the Fleet Worktrees modal populated with coordinated batch creation settings.
    OpenFleetWorktreeModalPreview,
}
