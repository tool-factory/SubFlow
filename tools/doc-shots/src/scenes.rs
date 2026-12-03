use subflow::config::ThemeMode;
use subflow::doc_scene::DocSceneCommand;
use subflow::ui::branches_panel::BranchesSubView;
use subflow::ui::diff_panel::ChangesSubView;
use subflow::ui::diff_view::DiffViewMode;
use subflow::ui::history_panel::HistorySubView;
use subflow::ui::pointer_sync::PointerSubView;
use subflow::ui::{FocusTarget, WorkspaceTab};

/// Which fixture repository (or Welcome Hero state) a scene requires.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepoTarget {
    /// No repository open (`snapshot == None`); displays the Welcome Hero screen.
    Welcome,
    /// Primary deterministic multi-submodule fixture (`demo-app`).
    MainRepo,
    /// Sibling conflict fixture paused mid-merge (`demo-app-conflict`).
    ConflictRepo,
}

/// Declarative specification for one documentation screenshot scene.
#[derive(Debug, Clone)]
pub struct SceneSpec {
    pub id: &'static str,
    pub repo: RepoTarget,
    pub themes: &'static [ThemeMode],
    pub commands: Vec<DocSceneCommand>,
}

const DARK_AND_LIGHT: &[ThemeMode] = &[ThemeMode::ObsidianDark, ThemeMode::CrispLight];
const HIGH_CONTRAST_ONLY: &[ThemeMode] = &[ThemeMode::HighContrast];

/// Canonical filename suffix for each theme variant (`dark`, `light`, `hc`).
pub fn theme_slug(mode: ThemeMode) -> &'static str {
    match mode {
        ThemeMode::ObsidianDark => "dark",
        ThemeMode::CrispLight => "light",
        ThemeMode::HighContrast => "hc",
    }
}

/// Returns all 23 base scenes (`dark` + `light` = 46 PNGs) plus 1 High Contrast scene
/// (`23-workspace-high-contrast-hc.png`) for a total of 47 deterministic PNGs.
pub fn all_scenes() -> Vec<SceneSpec> {
    vec![
        // 01 — Welcome Hero screen (with deterministic seeded recent repositories)
        SceneSpec {
            id: "01-welcome-hero",
            repo: RepoTarget::Welcome,
            themes: DARK_AND_LIGHT,
            commands: vec![],
        },
        // 02 — Recursive Clone Modal with deterministic mid-progress logs
        SceneSpec {
            id: "02-clone-modal-progress",
            repo: RepoTarget::Welcome,
            themes: DARK_AND_LIGHT,
            commands: vec![DocSceneCommand::OpenCloneModalPreview],
        },
        // 03 — Workspace overview: submodule tree + @core-team group + Foreach Output split view
        SceneSpec {
            id: "03-workspace-overview-foreach-split",
            repo: RepoTarget::MainRepo,
            themes: DARK_AND_LIGHT,
            commands: vec![
                DocSceneCommand::Focus(FocusTarget::Root),
                DocSceneCommand::SeedDeterministicForeachRun,
            ],
        },
        // 04 — Multi-step Workflow Pipeline stepper (Sync Tracked Branches)
        SceneSpec {
            id: "04-workflow-pipeline-stepper",
            repo: RepoTarget::MainRepo,
            themes: DARK_AND_LIGHT,
            commands: vec![
                DocSceneCommand::Focus(FocusTarget::Root),
                DocSceneCommand::SeedDeterministicPipelineRun,
            ],
        },
        // 05 — Command Palette overlay (Ctrl+K) with fuzzy query
        SceneSpec {
            id: "05-command-palette-open",
            repo: RepoTarget::MainRepo,
            themes: DARK_AND_LIGHT,
            commands: vec![
                DocSceneCommand::Focus(FocusTarget::Root),
                DocSceneCommand::SeedDeterministicForeachRun,
                DocSceneCommand::OpenCommandPalette {
                    query: "sync".into(),
                },
            ],
        },
        // 06 — Changes / Diff: Side-by-Side view with word-level highlights on libs/ui-kit src/button.rs
        SceneSpec {
            id: "06-changes-split-word-diff",
            repo: RepoTarget::MainRepo,
            themes: DARK_AND_LIGHT,
            commands: vec![
                DocSceneCommand::Focus(FocusTarget::Submodule("libs/ui-kit".into())),
                DocSceneCommand::SwitchTab(WorkspaceTab::ChangesDiff),
                DocSceneCommand::SetChangesView {
                    sub_view: ChangesSubView::WorkingTree,
                    diff_mode: DiffViewMode::SideBySide,
                    word_diff: true,
                    select_file_substring: Some("src/button.rs".into()),
                    select_staged: false,
                    select_lines: Vec::new(),
                    also_stage_parent: true,
                },
            ],
        },
        // 07 — Changes / Diff: Unified view with hunk & line-level selection on libs/ui-kit src/button.rs
        SceneSpec {
            id: "07-changes-hunk-staging-unified",
            repo: RepoTarget::MainRepo,
            themes: DARK_AND_LIGHT,
            commands: vec![
                DocSceneCommand::Focus(FocusTarget::Submodule("libs/ui-kit".into())),
                DocSceneCommand::SwitchTab(WorkspaceTab::ChangesDiff),
                DocSceneCommand::SetChangesView {
                    sub_view: ChangesSubView::WorkingTree,
                    diff_mode: DiffViewMode::Unified,
                    word_diff: true,
                    select_file_substring: Some("src/button.rs".into()),
                    select_staged: false,
                    select_lines: vec![0, 1, 2],
                    also_stage_parent: true,
                },
            ],
        },
        // 08 — Changes / Stashes: 2 stashes on libs/ui-kit with live stash diff preview
        SceneSpec {
            id: "08-changes-stashes",
            repo: RepoTarget::MainRepo,
            themes: DARK_AND_LIGHT,
            commands: vec![
                DocSceneCommand::Focus(FocusTarget::Submodule("libs/ui-kit".into())),
                DocSceneCommand::SwitchTab(WorkspaceTab::ChangesDiff),
                DocSceneCommand::SetChangesView {
                    sub_view: ChangesSubView::Stashes,
                    diff_mode: DiffViewMode::Unified,
                    word_diff: true,
                    select_file_substring: None,
                    select_staged: false,
                    select_lines: Vec::new(),
                    also_stage_parent: false,
                },
            ],
        },
        // 09 — Changes / Conflicts: 3-way diff3 text conflict (src/config.rs) + submodule pointer conflict (libs/core)
        SceneSpec {
            id: "09-changes-conflict-resolver",
            repo: RepoTarget::ConflictRepo,
            themes: DARK_AND_LIGHT,
            commands: vec![
                DocSceneCommand::Focus(FocusTarget::Root),
                DocSceneCommand::SwitchTab(WorkspaceTab::ChangesDiff),
                DocSceneCommand::SetChangesView {
                    sub_view: ChangesSubView::Conflicts,
                    diff_mode: DiffViewMode::Unified,
                    word_diff: true,
                    select_file_substring: Some("src/config.rs".into()),
                    select_staged: false,
                    select_lines: Vec::new(),
                    also_stage_parent: false,
                },
            ],
        },
        // 10 — History: Multi-branch commit graph (--all) on libs/core with merge lanes & tags
        SceneSpec {
            id: "10-history-commit-graph",
            repo: RepoTarget::MainRepo,
            themes: DARK_AND_LIGHT,
            commands: vec![
                DocSceneCommand::Focus(FocusTarget::Submodule("libs/core".into())),
                DocSceneCommand::SwitchTab(WorkspaceTab::History),
                DocSceneCommand::SetHistoryView {
                    sub_view: HistorySubView::Commits,
                    all_branches: true,
                    compare_base: None,
                    compare_head: None,
                },
            ],
        },
        // 11 — History: Reflog Time Machine on root demo-app (checkout, amend, reset)
        SceneSpec {
            id: "11-history-reflog-timemachine",
            repo: RepoTarget::MainRepo,
            themes: DARK_AND_LIGHT,
            commands: vec![
                DocSceneCommand::Focus(FocusTarget::Root),
                DocSceneCommand::SwitchTab(WorkspaceTab::History),
                DocSceneCommand::SetHistoryView {
                    sub_view: HistorySubView::Reflog,
                    all_branches: false,
                    compare_base: None,
                    compare_head: None,
                },
            ],
        },
        // 12 — History: Ref-to-Ref Compare between v1.0.0 and v2.0.0-rc1 on root demo-app
        SceneSpec {
            id: "12-history-ref-compare",
            repo: RepoTarget::MainRepo,
            themes: DARK_AND_LIGHT,
            commands: vec![
                DocSceneCommand::Focus(FocusTarget::Root),
                DocSceneCommand::SwitchTab(WorkspaceTab::History),
                DocSceneCommand::SetHistoryView {
                    sub_view: HistorySubView::Compare,
                    all_branches: false,
                    compare_base: Some("v1.0.0".into()),
                    compare_head: Some("v2.0.0-rc1".into()),
                },
            ],
        },
        // 13 — Blame & File History modal on multi-author libs/core src/engine.rs
        SceneSpec {
            id: "13-blame-file-history-modal",
            repo: RepoTarget::MainRepo,
            themes: DARK_AND_LIGHT,
            commands: vec![
                DocSceneCommand::Focus(FocusTarget::Submodule("libs/core".into())),
                DocSceneCommand::SwitchTab(WorkspaceTab::History),
                DocSceneCommand::SetHistoryView {
                    sub_view: HistorySubView::Commits,
                    all_branches: true,
                    compare_base: None,
                    compare_head: None,
                },
                DocSceneCommand::OpenBlameDrawer {
                    rel_path: "src/engine.rs".into(),
                    history_mode: false,
                },
            ],
        },
        // 14 — Pointer Sync: Bottom-Up Cascade dry-run (depth-2 math-kit -> libs/core -> demo-app)
        SceneSpec {
            id: "14-sync-bottom-up-cascade",
            repo: RepoTarget::MainRepo,
            themes: DARK_AND_LIGHT,
            commands: vec![
                DocSceneCommand::Focus(FocusTarget::Root),
                DocSceneCommand::SetPointerView {
                    sub_view: PointerSubView::DriftAndShip,
                    compare_base: None,
                    compare_head: None,
                    run_cascade_dry_run: true,
                },
            ],
        },
        // 15 — Pointer Sync: Release Matrix across all submodules & tags
        SceneSpec {
            id: "15-sync-release-matrix",
            repo: RepoTarget::MainRepo,
            themes: DARK_AND_LIGHT,
            commands: vec![
                DocSceneCommand::Focus(FocusTarget::Root),
                DocSceneCommand::SetPointerView {
                    sub_view: PointerSubView::ReleaseMatrix,
                    compare_base: None,
                    compare_head: None,
                    run_cascade_dry_run: false,
                },
            ],
        },
        // 16 — Pointer Sync: Compare Submodule Pointers between v1.0.0 and v2.0.0-rc1
        SceneSpec {
            id: "16-sync-compare-pointers",
            repo: RepoTarget::MainRepo,
            themes: DARK_AND_LIGHT,
            commands: vec![
                DocSceneCommand::Focus(FocusTarget::Root),
                DocSceneCommand::SetPointerView {
                    sub_view: PointerSubView::ComparePointers,
                    compare_base: Some("v1.0.0".into()),
                    compare_head: Some("v2.0.0-rc1".into()),
                    run_cascade_dry_run: false,
                },
            ],
        },
        // 17 — Health Audit panel showing real findings (unpushed, drift, detached, URL mismatch, uninit, prunable)
        SceneSpec {
            id: "17-health-audit-panel",
            repo: RepoTarget::MainRepo,
            themes: DARK_AND_LIGHT,
            commands: vec![
                DocSceneCommand::Focus(FocusTarget::Root),
                DocSceneCommand::RunHealthAudit,
            ],
        },
        // 18 — Details / Submodule Info tab for libs/core (remotes, tags, tracked branch, nested child)
        SceneSpec {
            id: "18-details-submodule-info",
            repo: RepoTarget::MainRepo,
            themes: DARK_AND_LIGHT,
            commands: vec![
                DocSceneCommand::Focus(FocusTarget::Submodule("libs/core".into())),
                DocSceneCommand::SwitchTab(WorkspaceTab::SubmoduleInfo),
            ],
        },
        // 19a — Branches list on root demo-app (local, remote, and linked-worktree branch badges)
        SceneSpec {
            id: "19a-branches-list",
            repo: RepoTarget::MainRepo,
            themes: DARK_AND_LIGHT,
            commands: vec![
                DocSceneCommand::Focus(FocusTarget::Root),
                DocSceneCommand::SetBranchesView(BranchesSubView::Branches),
            ],
        },
        // 19b — Worktrees list on root demo-app (main + locked dirty hotfix + prunable stale worktree)
        SceneSpec {
            id: "19b-worktrees-list",
            repo: RepoTarget::MainRepo,
            themes: DARK_AND_LIGHT,
            commands: vec![
                DocSceneCommand::Focus(FocusTarget::Root),
                DocSceneCommand::SetBranchesView(BranchesSubView::Worktrees),
            ],
        },
        // 20 — Add Worktree modal configured with Spin-Out & Ignored-File Seeding
        SceneSpec {
            id: "20-add-worktree-spinout-modal",
            repo: RepoTarget::MainRepo,
            themes: DARK_AND_LIGHT,
            commands: vec![
                DocSceneCommand::Focus(FocusTarget::Root),
                DocSceneCommand::SetBranchesView(BranchesSubView::Worktrees),
                DocSceneCommand::OpenAddWorktreeSpinOutModal,
            ],
        },
        // 21 — Fleet Code Search across root and all initialized submodules (`pub fn`)
        SceneSpec {
            id: "21-fleet-code-search",
            repo: RepoTarget::MainRepo,
            themes: DARK_AND_LIGHT,
            commands: vec![
                DocSceneCommand::Focus(FocusTarget::Root),
                DocSceneCommand::RunFleetSearch {
                    query: "pub fn".into(),
                },
            ],
        },
        // 22 — Settings modal (themes, UI zoom, shell, external editor, commit templates, worktree copy patterns)
        SceneSpec {
            id: "22-settings-modal",
            repo: RepoTarget::MainRepo,
            themes: DARK_AND_LIGHT,
            commands: vec![
                DocSceneCommand::Focus(FocusTarget::Root),
                DocSceneCommand::SeedDeterministicForeachRun,
                DocSceneCommand::OpenSettingsModal,
            ],
        },
        // 23 — High Contrast accessibility theme showcase
        SceneSpec {
            id: "23-workspace-high-contrast",
            repo: RepoTarget::MainRepo,
            themes: HIGH_CONTRAST_ONLY,
            commands: vec![
                DocSceneCommand::Focus(FocusTarget::Root),
                DocSceneCommand::SeedDeterministicForeachRun,
            ],
        },
        // 24 — Submodule Topology & Diamond-Skew Interactive DAG (v4.0)
        SceneSpec {
            id: "24-topology-diamond-graph",
            repo: RepoTarget::MainRepo,
            themes: DARK_AND_LIGHT,
            commands: vec![
                DocSceneCommand::Focus(FocusTarget::Root),
                DocSceneCommand::SetPointerView {
                    sub_view: PointerSubView::Topology,
                    compare_base: None,
                    compare_head: None,
                    run_cascade_dry_run: false,
                },
            ],
        },
        // 25 — Fleet Snapshots Freeze / Diff / Restore Panel (v4.0)
        SceneSpec {
            id: "25-fleet-snapshots",
            repo: RepoTarget::MainRepo,
            themes: DARK_AND_LIGHT,
            commands: vec![
                DocSceneCommand::Focus(FocusTarget::Root),
                DocSceneCommand::SetPointerView {
                    sub_view: PointerSubView::Snapshots,
                    compare_base: None,
                    compare_head: None,
                    run_cascade_dry_run: false,
                },
            ],
        },
        // 26 — Visual Interactive Rebase Modal with Stacked Branches (--update-refs) (v4.0)
        SceneSpec {
            id: "26-interactive-rebase-modal",
            repo: RepoTarget::MainRepo,
            themes: DARK_AND_LIGHT,
            commands: vec![
                DocSceneCommand::Focus(FocusTarget::Root),
                DocSceneCommand::OpenRebaseModalPreview,
            ],
        },
        // 27 — Visual Git Bisect Banner with Submodule Culprit Drill-Down & Rich Filter Bar (v4.0)
        SceneSpec {
            id: "27-bisect-submodule-drilldown",
            repo: RepoTarget::MainRepo,
            themes: DARK_AND_LIGHT,
            commands: vec![
                DocSceneCommand::Focus(FocusTarget::Root),
                DocSceneCommand::OpenBisectSubmodulePreview,
            ],
        },
        // 28 — Syntax-Highlighted Split Diff & Conventional Commit Composer (v4.0)
        SceneSpec {
            id: "28-syntax-split-diff-composer",
            repo: RepoTarget::MainRepo,
            themes: DARK_AND_LIGHT,
            commands: vec![
                DocSceneCommand::Focus(FocusTarget::Root),
                DocSceneCommand::SetChangesView {
                    sub_view: ChangesSubView::WorkingTree,
                    diff_mode: DiffViewMode::SideBySide,
                    word_diff: true,
                    select_file_substring: Some("src/".into()),
                    select_staged: false,
                    select_lines: Vec::new(),
                    also_stage_parent: false,
                },
                DocSceneCommand::OpenCommitComposerPreview,
            ],
        },
        // 29 — Coordinated Fleet Worktree Modal & Multi-Repo Tab Bar (v4.0)
        SceneSpec {
            id: "29-fleet-worktree-modal",
            repo: RepoTarget::MainRepo,
            themes: DARK_AND_LIGHT,
            commands: vec![
                DocSceneCommand::Focus(FocusTarget::Root),
                DocSceneCommand::OpenFleetWorktreeModalPreview,
            ],
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn test_scene_inventory_produces_59_unique_shots() {
        let scenes = all_scenes();
        assert_eq!(scenes.len(), 30, "Expected 29 dark+light scenes + 1 HC scene");

        let mut seen_ids = HashSet::new();
        let mut total_shots = 0usize;
        for s in &scenes {
            assert!(seen_ids.insert(s.id), "Duplicate scene id: {}", s.id);
            total_shots += s.themes.len();
        }
        assert_eq!(total_shots, 59, "Expected 29*2 + 1 = 59 PNGs");

        assert_eq!(scenes.first().unwrap().id, "01-welcome-hero");
        assert!(scenes.iter().any(|s| s.id == "23-workspace-high-contrast" && s.themes == HIGH_CONTRAST_ONLY));
        assert_eq!(scenes.last().unwrap().id, "29-fleet-worktree-modal");

        assert_eq!(theme_slug(ThemeMode::ObsidianDark), "dark");
        assert_eq!(theme_slug(ThemeMode::CrispLight), "light");
        assert_eq!(theme_slug(ThemeMode::HighContrast), "hc");
    }
}
