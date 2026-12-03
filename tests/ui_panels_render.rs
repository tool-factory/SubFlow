use egui::{Context, Rect, Vec2, pos2, vec2};
use std::path::{Path, PathBuf};
use std::time::Duration;
use subflow::config::{AppConfig, StepCondition, SubmoduleGroup, WorkflowPipeline, WorkflowStep};
use subflow::git::branch::{BranchInfo, BranchKind, RepoOpState, TrackStatus};
use subflow::git::health::{HealthIssue, HealthIssueKind, HealthSeverity};
use subflow::git::history::{CommitFileEntry, CommitSummary};
use subflow::git::repo_ops::{RemoteInfo, TagInfo};
use subflow::git::stash::StashEntry;
use subflow::git::worktree::WorktreeInfo;
use subflow::git::{
    BranchState, ChangeKind, FileChange, InitState, LogLine, LogStream, RepoSnapshot, ShellMode,
    SubmoduleNode,
};
use subflow::runner::pipeline::{PipelineEvent, PipelineRequest, PipelineRunState, StepStatus};
use subflow::runner::{
    ExecutionMode, ForeachRequest, ForeachRunState, ForeachTarget, RunnerEvent, TargetStatus,
};
use subflow::ui::branches_panel::{
    BranchesSubView, BranchesWorktreesUiState, show_branches_worktrees_panel,
};
use subflow::ui::details_panel::{DetailsExtrasState, show_details_panel};
use subflow::ui::diff_panel::{ChangesSubView, DiffUiState, show_diff_panel};
use subflow::ui::foreach_panel::{
    ActiveRunRef, ForeachUiState, OutputViewMode, show_foreach_command_bar, show_foreach_output_tab,
};
use subflow::ui::health_panel::{HealthUiState, show_health_panel};
use subflow::ui::history_panel::{HistoryUiState, show_history_panel};
use subflow::ui::pointer_sync::{PointerSyncState, show_pointer_sync_panel};
use subflow::ui::stash_panel::StashUiState;
use subflow::ui::tree::{TreeViewState, show_submodule_tree};
use subflow::ui::{FocusTarget, TreeFilter, theme};

fn render_panel(sizes: &[Vec2], mut body: impl FnMut(&mut egui::Ui)) {
    let ctx = Context::default();
    theme::apply_obsidian_theme(&ctx);
    for &size in sizes {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), size)),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                body(ui);
            });
        });
        assert!(
            !out.shapes.is_empty(),
            "panel render at {size:?} must emit visible UI geometry"
        );
        out.textures_delta.clear();
    }
}

fn make_node(
    id: &str,
    parent_id: Option<&str>,
    depth: usize,
    state: InitState,
    branch: BranchState,
    dirty: usize,
    children: Vec<SubmoduleNode>,
) -> SubmoduleNode {
    SubmoduleNode {
        id: id.into(),
        name: id.into(),
        rel_path: PathBuf::from(id),
        abs_path: PathBuf::from(format!(r"C:\repos\demo\{id}")),
        parent_id: parent_id.map(ToOwned::to_owned),
        depth,
        url: format!("https://github.com/org/{id}.git"),
        tracked_branch: Some("main".into()),
        state,
        recorded_sha: "1111111aaaa".into(),
        head_sha: if state == InitState::Uninitialized {
            None
        } else {
            Some("2222222bbbb".into())
        },
        head_subject: Some("Sample submodule commit".into()),
        branch,
        ahead: 1,
        behind: 0,
        staged_count: dirty,
        unstaged_count: dirty,
        untracked_count: 0,
        pointer_staged_in_parent: state == InitState::PointerDrift,
        children,
    }
}

fn sample_snapshot() -> RepoSnapshot {
    let nested = make_node(
        "libs/outer/inner",
        Some("libs/outer"),
        1,
        InitState::PointerDrift,
        BranchState::Detached,
        1,
        Vec::new(),
    );
    let outer = make_node(
        "libs/outer",
        None,
        0,
        InitState::Clean,
        BranchState::Branch("main".into()),
        0,
        vec![nested.clone()],
    );
    let drifted = make_node(
        "libs/drifted",
        None,
        0,
        InitState::PointerDrift,
        BranchState::Branch("feat/ui".into()),
        2,
        Vec::new(),
    );
    let uninit = make_node(
        "libs/uninit",
        None,
        0,
        InitState::Uninitialized,
        BranchState::Unknown,
        0,
        Vec::new(),
    );
    let conflict = make_node(
        "libs/conflict",
        None,
        0,
        InitState::MergeConflict,
        BranchState::Detached,
        0,
        Vec::new(),
    );

    RepoSnapshot {
        root_path: PathBuf::from(r"C:\repos\demo"),
        repo_name: "demo".into(),
        branch: BranchState::Branch("main".into()),
        head_sha: "abcdef1234567890".into(),
        head_subject: "Initial commit".into(),
        ahead: 2,
        behind: 1,
        staged_count: 1,
        unstaged_count: 2,
        untracked_count: 1,
        tree: vec![
            outer.clone(),
            drifted.clone(),
            uninit.clone(),
            conflict.clone(),
        ],
        flat_submodules: vec![outer, nested, drifted, uninit, conflict],
    }
}

fn sample_foreach_run(snap: &RepoSnapshot) -> ForeachRunState {
    let targets: Vec<ForeachTarget> = snap
        .flat_submodules
        .iter()
        .take(3)
        .map(|n| ForeachTarget::from_submodule(&snap.root_path, n))
        .collect();
    let req = ForeachRequest {
        run_id: 1,
        command: "git status -sb".into(),
        shell: ShellMode::DirectGit,
        targets,
        mode: ExecutionMode::Parallel { max_workers: 4 },
        dry_run: false,
    };
    let mut run = ForeachRunState::new(&req);
    run.apply_event(RunnerEvent::TargetStarted {
        run_id: 1,
        target_id: "libs/outer".into(),
    });
    for i in 0..80 {
        run.apply_event(RunnerEvent::TargetOutput {
            run_id: 1,
            target_id: "libs/outer".into(),
            line: LogLine {
                stream: if i % 3 == 0 {
                    LogStream::Stderr
                } else {
                    LogStream::Stdout
                },
                text: format!("output line {i} from libs/outer"),
            },
        });
    }
    run.apply_event(RunnerEvent::TargetFinished {
        run_id: 1,
        target_id: "libs/outer".into(),
        status: TargetStatus::Succeeded,
        duration: Duration::from_millis(45),
    });
    run.apply_event(RunnerEvent::TargetFinished {
        run_id: 1,
        target_id: "libs/drifted".into(),
        status: TargetStatus::Failed(1),
        duration: Duration::from_millis(120),
    });
    run.apply_event(RunnerEvent::RunCompleted { run_id: 1 });
    run
}

#[test]
fn test_render_tree_sidebar_nested_filters_and_run_badges() {
    let snap = sample_snapshot();
    let run = sample_foreach_run(&snap);
    let cfg = AppConfig::default();
    let groups = vec![SubmoduleGroup {
        name: "core".into(),
        member_ids: vec!["libs/outer".into(), "libs/drifted".into()],
    }];
    let mut state = TreeViewState::default();
    state.selected_ids.insert("libs/drifted".into());
    let mut actions = Vec::new();

    for filter in TreeFilter::ALL {
        state.filter = filter;
        render_panel(&[vec2(300.0, 720.0), vec2(220.0, 480.0)], |ui| {
            show_submodule_tree(
                ui,
                &snap,
                &mut state,
                &FocusTarget::Submodule("libs/outer/inner".into()),
                Some(&run),
                &cfg.presets,
                &groups,
                &mut actions,
            );
        });
    }
}

#[test]
fn test_render_foreach_bar_and_output_split_combined_and_pipeline() {
    let snap = sample_snapshot();
    let run = sample_foreach_run(&snap);
    let cfg = AppConfig::default();
    let mut state = ForeachUiState::new(ShellMode::DirectGit, 4);
    state.command = "git reset --hard".into();
    state.active_preset_requires_confirm = true;
    state.log_filter = "line 1".into();
    let mut actions = Vec::new();

    // 1. Empty + Split + Combined
    render_panel(&[vec2(1280.0, 800.0), vec2(420.0, 520.0)], |ui| {
        show_foreach_command_bar(
            ui,
            &mut state,
            &cfg.presets,
            &cfg.workflows,
            &cfg.history,
            3,
            false,
            &mut actions,
        );
        show_foreach_output_tab(ui, &mut state, None, &mut actions);
    });

    for mode in [OutputViewMode::PerSubmodule, OutputViewMode::Combined] {
        state.view_mode = mode;
        render_panel(&[vec2(1280.0, 800.0), vec2(420.0, 520.0)], |ui| {
            show_foreach_output_tab(
                ui,
                &mut state,
                Some(ActiveRunRef::Single(&run)),
                &mut actions,
            );
        });
    }

    // 2. Pipeline stepper
    let wf = WorkflowPipeline {
        id: "wf-1".into(),
        name: "Sync Fleet".into(),
        description: "Test".into(),
        steps: vec![
            WorkflowStep {
                name: "Fetch".into(),
                command: "git fetch".into(),
                shell: ShellMode::DirectGit,
                parallel: true,
                stop_on_error: false,
                condition: StepCondition::Always,
                continue_on_step_failure: false,
            },
            WorkflowStep {
                name: "Status".into(),
                command: "git status -sb".into(),
                shell: ShellMode::DirectGit,
                parallel: true,
                stop_on_error: false,
                condition: StepCondition::CleanOnly,
                continue_on_step_failure: true,
            },
        ],
        builtin: false,
    };
    let preq = PipelineRequest {
        run_id: 2,
        pipeline: wf,
        targets: vec![ForeachTarget::from_root(
            Path::new(r"C:\repos\demo"),
            "demo",
            "abcdef1",
        )],
        max_workers: 2,
        dry_run: false,
    };
    let mut pipe = PipelineRunState::new(&preq);
    pipe.apply_event(PipelineEvent::StepFinished {
        run_id: 2,
        step_idx: 0,
        status: StepStatus::Succeeded,
    });
    pipe.apply_event(PipelineEvent::StepFinished {
        run_id: 2,
        step_idx: 1,
        status: StepStatus::Skipped,
    });
    pipe.apply_event(PipelineEvent::PipelineCompleted { run_id: 2 });

    render_panel(&[vec2(1280.0, 800.0), vec2(420.0, 520.0)], |ui| {
        show_foreach_output_tab(
            ui,
            &mut state,
            Some(ActiveRunRef::Pipeline(&pipe)),
            &mut actions,
        );
    });
}

#[test]
fn test_render_diff_and_stash_panels_populated_and_uninitialized() {
    let mut big_diff = String::from(
        "diff --git a/src/app.rs b/src/app.rs\n--- a/src/app.rs\n+++ b/src/app.rs\n@@ -1,3 +1,3 @@\n",
    );
    for i in 0..220 {
        big_diff.push_str(&format!(
            "+added line {i}\n-removed line {i}\n context line {i}\n"
        ));
    }

    let mut diff_state = DiffUiState {
        target_label: "libs/drifted".into(),
        is_submodule: true,
        sub_view: ChangesSubView::WorkingTree,
        changes: vec![
            FileChange {
                path: "src/staged.rs".into(),
                orig_path: None,
                index_status: Some(ChangeKind::Added),
                worktree_status: None,
            },
            FileChange {
                path: "src/modified.rs".into(),
                orig_path: None,
                index_status: None,
                worktree_status: Some(ChangeKind::Modified),
            },
            FileChange {
                path: "src/untracked.rs".into(),
                orig_path: None,
                index_status: None,
                worktree_status: Some(ChangeKind::Untracked),
            },
            FileChange {
                path: "src/conflict.rs".into(),
                orig_path: None,
                index_status: None,
                worktree_status: Some(ChangeKind::Unmerged),
            },
        ],
        selected_file: Some(("src/modified.rs".into(), false, false)),
        diff_text: big_diff.clone(),
        parsed_diff: Some(subflow::git::diff::parse_unified_diff_bytes(big_diff.as_bytes())),
        commit_message: "A very long commit subject line exceeding seventy-two characters to trigger the amber length warning".into(),
        stage_pointer_in_parent: true,
        amend: true,
        head_is_pushed: true,
        ..Default::default()
    };
    let mut stash_state = StashUiState {
        entries: vec![
            StashEntry {
                reference: "stash@{0}".into(),
                index: 0,
                relative_date: "5 minutes ago".into(),
                message: "WIP on main: polish UI".into(),
            },
            StashEntry {
                reference: "stash@{1}".into(),
                index: 1,
                relative_date: "2 days ago".into(),
                message: "Experiment".into(),
            },
        ],
        selected_ref: Some("stash@{0}".into()),
        diff_text: big_diff,
        message: "New stash".into(),
        include_untracked: true,
        loading: false,
    };
    let mut actions = Vec::new();
    let templates = subflow::config::default_commit_templates();

    // Unified interactive diff + Amend + templates + syntax highlighting + inline search + composer
    diff_state.diff_search_open = true;
    diff_state.diff_search_query = "fn".into();
    diff_state.composer_open = true;
    diff_state.composer_draft.scope = "ui".into();
    diff_state.composer_draft.subject = "add syntax highlighting toolbar".into();
    render_panel(&[vec2(1280.0, 800.0), vec2(420.0, 520.0)], |ui| {
        show_diff_panel(
            ui,
            &mut diff_state,
            &mut stash_state,
            &templates,
            false,
            true,
            &mut actions,
        );
    });
    diff_state.composer_open = false;

    // Side-by-side split interactive diff with Ignore WS (-w)
    diff_state.view_mode = subflow::ui::diff_view::DiffViewMode::SideBySide;
    diff_state.diff_options.ignore_whitespace = true;
    render_panel(&[vec2(1280.0, 800.0), vec2(420.0, 520.0)], |ui| {
        show_diff_panel(
            ui,
            &mut diff_state,
            &mut stash_state,
            &templates,
            false,
            true,
            &mut actions,
        );
    });

    diff_state.sub_view = ChangesSubView::Stashes;
    render_panel(&[vec2(1280.0, 800.0), vec2(420.0, 520.0)], |ui| {
        show_diff_panel(
            ui,
            &mut diff_state,
            &mut stash_state,
            &templates,
            false,
            true,
            &mut actions,
        );
    });

    // Conflicts sub-view (merge, rebase stage-2/3 relabeling, delete/modify & submodule pointer)
    diff_state.sub_view = ChangesSubView::Conflicts;
    diff_state.conflict.active_op = subflow::git::branch::ActiveGitOp::Rebase;
    let unmerged_text = subflow::git::conflict::UnmergedFile {
        path: "src/app.rs".into(),
        kind: subflow::git::conflict::ConflictKind::BothModified,
        base_sha: Some("111111111111".into()),
        ours_sha: Some("222222222222".into()),
        theirs_sha: Some("333333333333".into()),
        is_submodule: false,
    };
    let unmerged_sm = subflow::git::conflict::UnmergedFile {
        path: "libs/core".into(),
        kind: subflow::git::conflict::ConflictKind::SubmodulePointer,
        base_sha: Some("aaaa11111111".into()),
        ours_sha: Some("bbbb22222222".into()),
        theirs_sha: Some("cccc33333333".into()),
        is_submodule: true,
    };
    diff_state.conflict.unmerged_files = vec![unmerged_text, unmerged_sm];
    diff_state.conflict.selected_path = Some("src/app.rs".into());
    let (segs, crlf) = subflow::git::conflict::parse_conflict_markers(
        "top\n<<<<<<< HEAD\nours\n||||||| base\norig\n=======\ntheirs\n>>>>>>> feat\nbottom\n",
    );
    diff_state.conflict.segments = segs;
    diff_state.conflict.uses_crlf = crlf;
    render_panel(&[vec2(1280.0, 800.0), vec2(420.0, 520.0)], |ui| {
        show_diff_panel(
            ui,
            &mut diff_state,
            &mut stash_state,
            &templates,
            false,
            true,
            &mut actions,
        );
    });
    diff_state.conflict.selected_path = Some("libs/core".into());
    render_panel(&[vec2(1280.0, 800.0), vec2(420.0, 520.0)], |ui| {
        show_diff_panel(
            ui,
            &mut diff_state,
            &mut stash_state,
            &templates,
            false,
            true,
            &mut actions,
        );
    });

    // Uninitialized guard
    render_panel(&[vec2(800.0, 600.0)], |ui| {
        show_diff_panel(
            ui,
            &mut diff_state,
            &mut stash_state,
            &templates,
            true,
            true,
            &mut actions,
        );
    });
}

#[test]
fn test_render_history_panel_populated_many_files_and_uninitialized() {
    let files: Vec<CommitFileEntry> = (0..60)
        .map(|i| CommitFileEntry {
            status: "M".into(),
            path: format!("src/module_{i}/file_{i}.rs"),
        })
        .collect();
    let c1 = CommitSummary {
        sha: "1111222233334444555566667777888899990000".into(),
        short_sha: "1111222".into(),
        author: "Developer".into(),
        relative_date: "10 minutes ago".into(),
        refs: vec!["HEAD -> main".into(), "tag: v2.0".into()],
        subject: "Merge feature/graph into main".into(),
    };
    let c2 = CommitSummary {
        sha: "bbbb222233334444555566667777888899990000".into(),
        short_sha: "bbbb222".into(),
        author: "Alice".into(),
        relative_date: "1 hour ago".into(),
        refs: vec!["feature/graph".into()],
        subject: "Add topological graph lanes".into(),
    };
    let c3 = CommitSummary {
        sha: "aaaa222233334444555566667777888899990000".into(),
        short_sha: "aaaa222".into(),
        author: "Developer".into(),
        relative_date: "2 days ago".into(),
        refs: Vec::new(),
        subject: "Initial commit".into(),
    };
    let graph_rows = subflow::git::history::compute_commit_graph(vec![
        (c1.clone(), vec![c3.sha.clone(), c2.sha.clone()]),
        (c2.clone(), vec![c3.sha.clone()]),
        (c3.clone(), Vec::new()),
    ]);
    let mut state = HistoryUiState {
        target_label: "demo (root)".into(),
        search: "feat".into(),
        commits: vec![c1.clone(), c2.clone(), c3.clone()],
        graph_rows,
        selected_sha: Some(c1.sha.clone()),
        selected_file_filter: Some("src/module_0/file_0.rs".into()),
        files,
        patch_text: "commit 1111222\n@@ -1,2 +1,2 @@\n-old\n+new\n".into(),
        reflog: vec![subflow::git::history::ReflogEntry {
            sha: c1.sha.clone(),
            short_sha: "1111222".into(),
            selector: "HEAD@{0}".into(),
            action: "commit (merge): Merge feature/graph into main".into(),
            relative_date: "10 minutes ago".into(),
            iso_date: "2026-11-30T10:00:00Z".into(),
        }],
        compare: subflow::ui::history_panel::RefCompareState {
            base_ref: "HEAD~2".into(),
            head_ref: "HEAD".into(),
            three_dot: true,
            files: vec![subflow::git::diff::RefDiffEntry {
                status: "R100".into(),
                path: "src/new.rs".into(),
            }],
            selected_file: None,
            diff_text: "diff --git a/src/old.rs b/src/new.rs\n@@ -1 +1 @@\n-a\n+b\n".into(),
            loading: false,
            pr_summary: Some(
                "## Summary (`HEAD~2` → `HEAD`)\n\n### Features\n- `1111222` feat: demo\n".into(),
            ),
            pr_summary_loading: false,
            pr_summary_error: None,
            pr_summary_open: true,
            pr_copied_at: None,
        },
        ..Default::default()
    };
    let mut actions = Vec::new();

    // Commits sub-view (with multi-branch painter graph, rich filter bar, and active bisect banner + submodule drill-down)
    state.filter_bar_open = true;
    state.filter.author = "Alice".into();
    state.filter.pickaxe = "lane".into();
    state.bisect = subflow::git::bisect::BisectStatus {
        active: true,
        start_ref: Some("main".into()),
        current_sha: Some(c2.sha.clone()),
        remaining_commits: Some(4),
        estimated_steps: Some(2),
        good_refs: vec![c3.sha.clone()],
        bad_ref: Some(c1.sha.clone()),
        log_lines: Vec::new(),
        culprit_sha: Some(c2.sha.clone()),
        culprit_submodule_bump: Some((
            "libs/core".into(),
            "aaaa111122223333444455556666777788889999".into(),
            "bbbb111122223333444455556666777788889999".into(),
        )),
    };
    render_panel(&[vec2(1280.0, 800.0), vec2(420.0, 520.0)], |ui| {
        show_history_panel(ui, &mut state, false, true, &mut actions);
    });
    // Reflog sub-view
    state.sub_view = subflow::ui::history_panel::HistorySubView::Reflog;
    render_panel(&[vec2(1280.0, 800.0), vec2(420.0, 520.0)], |ui| {
        show_history_panel(ui, &mut state, false, true, &mut actions);
    });
    // Compare sub-view (with PR summary window open)
    state.sub_view = subflow::ui::history_panel::HistorySubView::Compare;
    render_panel(&[vec2(1280.0, 800.0), vec2(420.0, 520.0)], |ui| {
        show_history_panel(ui, &mut state, false, true, &mut actions);
    });
    // Uninitialized guard
    render_panel(&[vec2(800.0, 600.0)], |ui| {
        show_history_panel(ui, &mut state, true, true, &mut actions);
    });
}

#[test]
fn test_render_pointer_sync_panel_synced_direct_and_nested_drift() {
    let snap = sample_snapshot();
    let mut state = PointerSyncState::default();
    state.sync_with_snapshot(&snap);
    state.commit_logs.insert(
        "libs/drifted".into(),
        vec!["2222222 Fix layout".into(), "3333333 Add tests".into()],
    );
    state.cascade_preflight = Some(subflow::git::cascade::CascadePreflight {
        items: vec![
            subflow::git::cascade::CascadePlanItem {
                id: "libs/drifted".into(),
                abs_path: PathBuf::from(r"C:\repos\demo\libs\drifted"),
                depth: 1,
                direct_children: Vec::new(),
                is_dirty: false,
                is_drifted: true,
                ahead: 1,
                is_detached: false,
                active_op: subflow::git::branch::ActiveGitOp::None,
                has_remote: true,
                is_uninitialized: false,
            },
            subflow::git::cascade::CascadePlanItem {
                id: ".".into(),
                abs_path: PathBuf::from(r"C:\repos\demo"),
                depth: 0,
                direct_children: vec![("libs/drifted".into(), "libs/drifted".into())],
                is_dirty: false,
                is_drifted: false,
                ahead: 0,
                is_detached: false,
                active_op: subflow::git::branch::ActiveGitOp::None,
                has_remote: true,
                is_uninitialized: false,
            },
        ],
        blockers: vec!["libs/detached: detached HEAD".into()],
    });
    state.cascade_outcomes = vec![subflow::git::cascade::CascadeStepOutcome {
        id: "libs/drifted".into(),
        depth: 1,
        success: true,
        summary: "pushed".into(),
    }];
    state.matrix_rows = vec![subflow::git::cascade::SubmoduleReleaseRow {
        id: "libs/drifted".into(),
        depth: 1,
        head_short: "2222222".into(),
        nearest_tag: Some("v1.0.0".into()),
        tracked_branch: Some("main".into()),
        current_branch: "main".into(),
        ahead: 1,
        behind: 0,
        dirty: false,
    }];
    state.pointer_diffs = vec![subflow::git::cascade::PointerRefDiff {
        submodule_path: "libs/drifted".into(),
        old_sha: "1111111".into(),
        new_sha: "2222222".into(),
        is_rewind: true,
        commits_missing: false,
        commits: vec!["> 2222222 Fix layout".into()],
    }];
    let mut actions = Vec::new();

    // Direct + nested drifted + cascade shipper at normal and narrow/short viewports
    render_panel(&[vec2(1280.0, 800.0), vec2(420.0, 340.0)], |ui| {
        show_pointer_sync_panel(ui, &snap, &mut state, &mut actions);
    });

    // Topology sub-view (including diamond skew drawer & DAG canvas)
    state.sub_view = subflow::ui::pointer_sync::PointerSubView::Topology;
    render_panel(&[vec2(1280.0, 800.0), vec2(420.0, 520.0)], |ui| {
        show_pointer_sync_panel(ui, &snap, &mut state, &mut actions);
    });

    // Snapshots sub-view (populated snapshot + diff table)
    let frozen = subflow::git::snapshot::capture_fleet_snapshot(&snap, "Release Base".into());
    state.snapshots.selected_snapshot_id = Some(frozen.id.clone());
    state.snapshots.active_diff = Some(subflow::git::snapshot::diff_fleet_snapshot(&frozen, &snap));
    state.snapshots.snapshots = vec![frozen];
    state.sub_view = subflow::ui::pointer_sync::PointerSubView::Snapshots;
    render_panel(&[vec2(1280.0, 800.0), vec2(420.0, 520.0)], |ui| {
        show_pointer_sync_panel(ui, &snap, &mut state, &mut actions);
    });

    // Release Matrix sub-view (with Pre-Flight Release Gate)
    state.preflight_gate = Some(subflow::git::cascade::evaluate_preflight_release_gate(
        &snap, false,
    ));
    state.sub_view = subflow::ui::pointer_sync::PointerSubView::ReleaseMatrix;
    render_panel(&[vec2(1280.0, 800.0), vec2(420.0, 520.0)], |ui| {
        show_pointer_sync_panel(ui, &snap, &mut state, &mut actions);
    });

    // Compare Pointers sub-view
    state.sub_view = subflow::ui::pointer_sync::PointerSubView::ComparePointers;
    render_panel(&[vec2(1280.0, 800.0), vec2(420.0, 520.0)], |ui| {
        show_pointer_sync_panel(ui, &snap, &mut state, &mut actions);
    });

    // All synced empty state
    state.sub_view = subflow::ui::pointer_sync::PointerSubView::DriftAndShip;
    let mut clean_snap = snap;
    clean_snap.flat_submodules.clear();
    clean_snap.tree.clear();
    render_panel(&[vec2(800.0, 600.0)], |ui| {
        show_pointer_sync_panel(ui, &clean_snap, &mut state, &mut actions);
    });
}

#[test]
fn test_render_search_panel_empty_running_and_grouped_hits() {
    let mut state = subflow::ui::search_panel::SearchUiState::default();
    let mut actions = Vec::new();

    // Idle empty state
    render_panel(&[vec2(1280.0, 800.0), vec2(420.0, 520.0)], |ui| {
        subflow::ui::search_panel::show_search_panel(ui, &mut state, &mut actions);
    });

    // Running state with Cancel button
    state.query = "TODO".into();
    state.running = true;
    render_panel(&[vec2(1280.0, 800.0), vec2(420.0, 520.0)], |ui| {
        subflow::ui::search_panel::show_search_panel(ui, &mut state, &mut actions);
    });

    // Populated grouped hits with truncated & error banners
    state.running = false;
    state.result = Some(subflow::git::search::SearchResult {
        hits: vec![
            subflow::git::search::SearchHit {
                target_id: ".".into(),
                repo_path: PathBuf::from(r"C:\repos\demo"),
                file_path: "src/main.rs".into(),
                line_no: 12,
                col_no: 5,
                line_text: "// TODO: wire search".into(),
            },
            subflow::git::search::SearchHit {
                target_id: "libs/core".into(),
                repo_path: PathBuf::from(r"C:\repos\demo\libs\core"),
                file_path: "src/lib.rs".into(),
                line_no: 44,
                col_no: 9,
                line_text: "// TODO: optimize".into(),
            },
        ],
        errors: vec![("libs/broken".into(), "not a git repo".into())],
        truncated_repos: vec!["libs/core".into()],
        cancelled: false,
    });
    render_panel(&[vec2(1280.0, 800.0), vec2(420.0, 520.0)], |ui| {
        subflow::ui::search_panel::show_search_panel(ui, &mut state, &mut actions);
    });
}

#[test]
fn test_render_health_panel_empty_scanning_and_all_severities() {
    let mut actions = Vec::new();

    // Empty & scanning
    let scanning = HealthUiState {
        issues: Vec::new(),
        scanning: true,
    };
    render_panel(&[vec2(800.0, 600.0)], |ui| {
        show_health_panel(ui, &scanning, &mut actions);
    });

    let healthy = HealthUiState::default();
    render_panel(&[vec2(800.0, 600.0)], |ui| {
        show_health_panel(ui, &healthy, &mut actions);
    });

    // All 8 issue kinds
    let make_issue =
        |id: &str, sub: &str, sev: HealthSeverity, kind: HealthIssueKind| HealthIssue {
            id: id.into(),
            submodule_id: sub.into(),
            submodule_path: PathBuf::from(r"C:\repos\demo"),
            parent_repo_path: PathBuf::from(r"C:\repos\demo"),
            rel_path_in_parent: sub.into(),
            severity: sev,
            title: format!("Issue {id}"),
            detail: "Detailed explanation of the issue".into(),
            fix_label: Some("Fix".into()),
            safe_for_batch_fix: true,
            kind,
        };
    let populated = HealthUiState {
        issues: vec![
            make_issue(
                "1",
                "libs/a",
                HealthSeverity::Error,
                HealthIssueKind::MergeConflict,
            ),
            make_issue(
                "2",
                "libs/b",
                HealthSeverity::Error,
                HealthIssueKind::UnpushedSubmoduleCommit,
            ),
            make_issue(
                "3",
                "libs/c",
                HealthSeverity::Warning,
                HealthIssueKind::UrlConfigMismatch {
                    gitmodules_url: "a".into(),
                    config_url: "b".into(),
                },
            ),
            make_issue(
                "4",
                "libs/d",
                HealthSeverity::Warning,
                HealthIssueKind::UninitializedSubmodule,
            ),
            make_issue(
                "5",
                "libs/e",
                HealthSeverity::Warning,
                HealthIssueKind::DetachedHead {
                    suggested_branch: "main".into(),
                },
            ),
            make_issue(
                "6",
                "libs/f",
                HealthSeverity::Info,
                HealthIssueKind::DirtySubmodule { change_count: 3 },
            ),
            make_issue(
                "7",
                "libs/g",
                HealthSeverity::Info,
                HealthIssueKind::DriftedPointer {
                    recorded_sha: "111".into(),
                    head_sha: "222".into(),
                },
            ),
            make_issue(
                "8",
                "(root)",
                HealthSeverity::Warning,
                HealthIssueKind::PrunableWorktree {
                    worktree_path: PathBuf::from(r"C:\repos\demo-stale"),
                },
            ),
        ],
        scanning: false,
    };
    render_panel(&[vec2(1280.0, 800.0), vec2(420.0, 520.0)], |ui| {
        show_health_panel(ui, &populated, &mut actions);
    });
}

#[test]
fn test_render_details_panel_root_submodule_and_tag_overflow() {
    let snap = sample_snapshot();
    let branches = vec!["main".into(), "feature/worktrees".into()];
    let remotes = vec![
        RemoteInfo {
            name: "origin".into(),
            fetch_url: "https://github.com/org/demo.git".into(),
            push_url: "https://github.com/org/demo.git".into(),
        },
        RemoteInfo {
            name: "upstream".into(),
            fetch_url: "https://github.com/upstream/demo.git".into(),
            push_url: "https://github.com/upstream/demo.git".into(),
        },
    ];
    let tags: Vec<TagInfo> = (0..25)
        .map(|i| TagInfo {
            name: format!("v1.0.{i}"),
            short_sha: format!("{i:07x}"),
            subject: format!("Release v1.0.{i}"),
        })
        .collect();
    let mut actions = Vec::new();

    let mut extras = DetailsExtrasState {
        hooks: Some(subflow::git::security::HooksInventory {
            effective_dir: PathBuf::from(r"C:\repos\demo\.git\hooks"),
            core_hooks_path_origin: None,
            is_repo_tracked: false,
            entries: vec![subflow::git::security::HookEntry {
                name: "pre-commit".into(),
                path: PathBuf::from(r"C:\repos\demo\.git\hooks\pre-commit"),
                enabled: true,
                is_sample: false,
                is_repo_tracked_hooks_path: false,
                shebang: Some("#!/bin/sh".into()),
                preview: "#!/bin/sh\necho ok".into(),
            }],
        }),
        sparse: Some(subflow::git::large_repo::SparseCheckoutStatus {
            enabled: true,
            cone_mode: true,
            patterns: vec!["src".into()],
        }),
        tree_dirs: vec!["src".into(), "docs".into(), "tests".into()],
        selected_sparse_dirs: ["src".to_string()].into_iter().collect(),
        partial_clone: Some(subflow::git::large_repo::PartialCloneInfo {
            is_partial_clone: true,
            filter: Some("blob:none".into()),
        }),
        lfs: Some(subflow::git::large_repo::GitLfsInfo {
            binary_installed: true,
            version: Some("git-lfs/3.5.0".into()),
            uses_lfs_attributes: true,
            tracked_files: vec!["assets/banner.png".into()],
        }),
        loading: false,
        loaded: true,
    };

    for focus in [
        FocusTarget::Root,
        FocusTarget::Submodule("libs/drifted".into()),
        FocusTarget::Submodule("libs/uninit".into()),
        FocusTarget::Submodule("libs/missing".into()),
    ] {
        render_panel(&[vec2(1280.0, 800.0), vec2(420.0, 520.0)], |ui| {
            show_details_panel(
                ui,
                &snap,
                &focus,
                &branches,
                &remotes,
                &tags,
                &mut extras,
                &mut actions,
            );
        });
    }
}

#[test]
fn test_render_branches_and_worktrees_panel_all_states() {
    let mut state = BranchesWorktreesUiState {
        target_label: "demo (root)".into(),
        is_submodule: false,
        sub_view: BranchesSubView::Branches,
        search: String::new(),
        branches: vec![
            BranchInfo {
                name: "main".into(),
                full_ref: "refs/heads/main".into(),
                kind: BranchKind::Local,
                remote_name: None,
                is_current: true,
                short_sha: "1111111".into(),
                upstream: Some("origin/main".into()),
                track: TrackStatus {
                    ahead: 2,
                    behind: 1,
                    gone: false,
                },
                worktree_path: Some(PathBuf::from(r"C:\repos\demo")),
                relative_date: "5 minutes ago".into(),
                subject: "Current HEAD commit".into(),
            },
            BranchInfo {
                name: "feat/in-wt".into(),
                full_ref: "refs/heads/feat/in-wt".into(),
                kind: BranchKind::Local,
                remote_name: None,
                is_current: false,
                short_sha: "2222222".into(),
                upstream: Some("origin/feat/in-wt".into()),
                track: TrackStatus {
                    ahead: 0,
                    behind: 0,
                    gone: true,
                },
                worktree_path: Some(PathBuf::from(r"C:\repos\demo-wt")),
                relative_date: "1 hour ago".into(),
                subject: "Branch owned by another worktree".into(),
            },
            BranchInfo {
                name: "feat/local-free".into(),
                full_ref: "refs/heads/feat/local-free".into(),
                kind: BranchKind::Local,
                remote_name: None,
                is_current: false,
                short_sha: "3333333".into(),
                upstream: None,
                track: TrackStatus::default(),
                worktree_path: None,
                relative_date: "2 days ago".into(),
                subject: "Free local branch".into(),
            },
            BranchInfo {
                name: "origin/release".into(),
                full_ref: "refs/remotes/origin/release".into(),
                kind: BranchKind::Remote,
                remote_name: Some("origin".into()),
                is_current: false,
                short_sha: "4444444".into(),
                upstream: None,
                track: TrackStatus::default(),
                worktree_path: None,
                relative_date: "3 days ago".into(),
                subject: "Remote release branch".into(),
            },
        ],
        worktrees: vec![
            WorktreeInfo {
                path: PathBuf::from(r"C:\repos\demo"),
                head_sha: "111111111111".into(),
                branch: Some("main".into()),
                is_main: true,
                is_bare: false,
                is_detached: false,
                is_current: true,
                locked: false,
                lock_reason: None,
                prunable: false,
                prunable_reason: None,
            },
            WorktreeInfo {
                path: PathBuf::from(r"C:\repos\demo-wt"),
                head_sha: "222222222222".into(),
                branch: Some("feat/in-wt".into()),
                is_main: false,
                is_bare: false,
                is_detached: false,
                is_current: false,
                locked: true,
                lock_reason: Some("External drive".into()),
                prunable: false,
                prunable_reason: None,
            },
            WorktreeInfo {
                path: PathBuf::from(r"C:\repos\demo-prunable"),
                head_sha: "333333333333".into(),
                branch: None,
                is_main: false,
                is_bare: false,
                is_detached: true,
                is_current: false,
                locked: false,
                lock_reason: None,
                prunable: true,
                prunable_reason: Some("gitdir file points to non-existent location".into()),
            },
        ],
        op_state: RepoOpState {
            rebase_in_progress: true,
            merge_in_progress: false,
        },
        loading_branches: false,
        loading_worktrees: false,
        ..Default::default()
    };
    let mut out = Vec::new();

    render_panel(&[vec2(1280.0, 800.0), vec2(420.0, 520.0)], |ui| {
        show_branches_worktrees_panel(ui, &mut state, false, &mut out);
    });

    state.sub_view = BranchesSubView::Worktrees;
    state.worktree_badges.insert(
        subflow::config::normalize_repo_key(&PathBuf::from(r"C:\repos\demo")),
        subflow::git::worktree::WorktreeStatusBadge {
            path: PathBuf::from(r"C:\repos\demo"),
            dirty_count: 3,
            ahead: 2,
            behind: 1,
            drifted_submodules: 1,
        },
    );
    render_panel(&[vec2(1280.0, 800.0), vec2(420.0, 520.0)], |ui| {
        show_branches_worktrees_panel(ui, &mut state, false, &mut out);
    });

    render_panel(&[vec2(800.0, 600.0)], |ui| {
        show_branches_worktrees_panel(ui, &mut state, true, &mut out);
    });
}

#[test]
fn test_render_all_three_themes_in_parallel_contexts_across_viewports() {
    use subflow::config::ThemeMode;

    let modes = [
        (ThemeMode::ObsidianDark, true),
        (ThemeMode::CrispLight, false),
        (ThemeMode::HighContrast, true),
    ];

    let handles: Vec<_> = modes
        .into_iter()
        .map(|(mode, expect_dark)| {
            std::thread::spawn(move || {
                let ctx = Context::default();
                theme::apply_theme(&ctx, mode, 1.0);
                assert_eq!(theme::palette(&ctx).is_dark, expect_dark);

                let snap = sample_snapshot();
                let mut ptr_state = PointerSyncState::default();
                ptr_state.sync_with_snapshot(&snap);
                let mut search_state = subflow::ui::search_panel::SearchUiState {
                    query: "main".into(),
                    ..Default::default()
                };
                let mut hist_state = HistoryUiState {
                    target_label: "demo".into(),
                    ..Default::default()
                };
                let mut actions = Vec::new();

                for size in [vec2(1280.0, 800.0), vec2(420.0, 520.0)] {
                    let input = egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), size)),
                        ..Default::default()
                    };
                    let mut out = ctx.run_ui(input, |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            assert_eq!(theme::of(ui).is_dark, expect_dark);
                            show_pointer_sync_panel(ui, &snap, &mut ptr_state, &mut actions);
                        });
                    });
                    out.textures_delta.clear();

                    let input2 = egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), size)),
                        ..Default::default()
                    };
                    let mut out2 = ctx.run_ui(input2, |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            assert_eq!(theme::of(ui).is_dark, expect_dark);
                            subflow::ui::search_panel::show_search_panel(
                                ui,
                                &mut search_state,
                                &mut actions,
                            );
                        });
                    });
                    out2.textures_delta.clear();

                    let input3 = egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), size)),
                        ..Default::default()
                    };
                    let mut out3 = ctx.run_ui(input3, |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            assert_eq!(theme::of(ui).is_dark, expect_dark);
                            show_history_panel(ui, &mut hist_state, false, true, &mut actions);
                        });
                    });
                    out3.textures_delta.clear();
                }
            })
        })
        .collect();

    for h in handles {
        h.join().expect("theme thread panicked");
    }
}
