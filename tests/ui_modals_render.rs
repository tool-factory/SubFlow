use egui::{Context, Event, Key, Modifiers, RawInput, Rect, pos2, vec2};
use std::path::PathBuf;
use subflow::config::{AppConfig, CommandPreset, StepCondition, WorkflowPipeline, WorkflowStep};
use subflow::git::branch::{BranchInfo, BranchKind, TrackStatus};
use subflow::git::worktree::WorktreeInfo;
use subflow::git::{
    BranchState, InitState, LogLine, LogStream, RepoSnapshot, ShellMode, SubmoduleNode,
};
use subflow::ui::clone_modal::{
    CloneModalOutcome, CloneModalState, InitRepoModalState, show_clone_and_init_modals,
};
use subflow::ui::modals::{
    BranchModalMode, FleetBranchMode, ModalOutcome, ModalsState, empty_workflow_draft, show_modals,
};
use subflow::ui::palette::{CommandPaletteState, show_command_palette};
use subflow::ui::worktree_modals::{
    AddWorktreeModeKind, WorktreeModalOutcome, WorktreeModalsState, show_worktree_modals,
};
use subflow::ui::{UiAction, theme};

fn make_ctx() -> Context {
    let ctx = Context::default();
    theme::apply_obsidian_theme(&ctx);
    ctx
}

fn key_event(key: Key) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

fn run_frame(ctx: &Context, size: egui::Vec2, events: Vec<Event>, mut body: impl FnMut(&Context)) {
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), size)),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| {
        body(ui.ctx());
    });
    out.textures_delta.clear();
}

fn sample_presets() -> Vec<CommandPreset> {
    vec![CommandPreset {
        id: "p-fetch".into(),
        name: "Fetch All".into(),
        description: "Fetch with prune".into(),
        command: "git fetch --all --prune".into(),
        shell: ShellMode::DirectGit,
        parallel: true,
        stop_on_error: false,
        requires_confirmation: false,
        builtin: false,
    }]
}

fn sample_workflows() -> Vec<WorkflowPipeline> {
    vec![WorkflowPipeline {
        id: "wf-sync".into(),
        name: "Sync Fleet".into(),
        description: "Fetch and status".into(),
        steps: vec![
            WorkflowStep {
                name: "Fetch".into(),
                command: "git fetch --all".into(),
                shell: ShellMode::DirectGit,
                parallel: true,
                stop_on_error: false,
                condition: StepCondition::Always,
                continue_on_step_failure: false,
            },
            WorkflowStep {
                name: "Status".into(),
                command: "git status -s".into(),
                shell: ShellMode::DirectGit,
                parallel: true,
                stop_on_error: false,
                condition: StepCondition::DirtyOnly,
                continue_on_step_failure: true,
            },
        ],
        builtin: false,
    }]
}

fn sample_branches() -> Vec<BranchInfo> {
    vec![
        BranchInfo {
            name: "main".into(),
            full_ref: "refs/heads/main".into(),
            kind: BranchKind::Local,
            remote_name: None,
            is_current: true,
            short_sha: "aaaa111".into(),
            upstream: Some("origin/main".into()),
            track: TrackStatus {
                ahead: 1,
                behind: 0,
                gone: false,
            },
            worktree_path: Some(PathBuf::from(r"C:\repos\demo")),
            relative_date: "1h ago".into(),
            subject: "Initial commit".into(),
        },
        BranchInfo {
            name: "feature/free".into(),
            full_ref: "refs/heads/feature/free".into(),
            kind: BranchKind::Local,
            remote_name: None,
            is_current: false,
            short_sha: "bbbb222".into(),
            upstream: None,
            track: TrackStatus::default(),
            worktree_path: None,
            relative_date: "2h ago".into(),
            subject: "Ready for worktree".into(),
        },
        BranchInfo {
            name: "origin/main".into(),
            full_ref: "refs/remotes/origin/main".into(),
            kind: BranchKind::Remote,
            remote_name: Some("origin".into()),
            is_current: false,
            short_sha: "aaaa111".into(),
            upstream: None,
            track: TrackStatus::default(),
            worktree_path: None,
            relative_date: "1h ago".into(),
            subject: "Initial commit".into(),
        },
        BranchInfo {
            name: "origin/release".into(),
            full_ref: "refs/remotes/origin/release".into(),
            kind: BranchKind::Remote,
            remote_name: Some("origin".into()),
            is_current: false,
            short_sha: "cccc333".into(),
            upstream: None,
            track: TrackStatus::default(),
            worktree_path: None,
            relative_date: "3h ago".into(),
            subject: "Release cut".into(),
        },
    ]
}

fn sample_snapshot() -> RepoSnapshot {
    let sub = SubmoduleNode {
        id: "libs/core".into(),
        name: "libs/core".into(),
        rel_path: PathBuf::from("libs/core"),
        abs_path: PathBuf::from(r"C:\repos\demo\libs\core"),
        url: "https://example.com/core.git".into(),
        tracked_branch: Some("main".into()),
        recorded_sha: "1111111111111111111111111111111111111111".into(),
        head_sha: Some("2222222222222222222222222222222222222222".into()),
        head_subject: Some("feat: core update".into()),
        branch: BranchState::Branch("main".into()),
        state: InitState::PointerDrift,
        pointer_staged_in_parent: false,
        staged_count: 1,
        unstaged_count: 0,
        untracked_count: 0,
        ahead: 1,
        behind: 0,
        depth: 0,
        parent_id: None,
        children: Vec::new(),
    };
    RepoSnapshot {
        root_path: PathBuf::from(r"C:\repos\demo"),
        repo_name: "demo".into(),
        branch: BranchState::Branch("main".into()),
        head_sha: "aaaa111111111111111111111111111111111111".into(),
        head_subject: "root commit".into(),
        ahead: 0,
        behind: 0,
        staged_count: 0,
        unstaged_count: 0,
        untracked_count: 0,
        tree: vec![sub.clone()],
        flat_submodules: vec![sub],
    }
}

#[test]
fn test_render_all_13_core_modals_open_and_close_via_escape() {
    let ctx = make_ctx();
    let presets = sample_presets();
    let workflows = sample_workflows();

    let verify_modal = |setup: &dyn Fn(&mut ModalsState),
                        is_open: &dyn Fn(&ModalsState) -> bool| {
        let mut modals = ModalsState::default();
        setup(&mut modals);
        assert!(is_open(&modals));

        let mut outcomes: Vec<ModalOutcome> = Vec::new();
        run_frame(&ctx, vec2(1024.0, 768.0), vec![], |c| {
            show_modals(c, &mut modals, &presets, &workflows, 3, &mut outcomes);
        });
        run_frame(&ctx, vec2(500.0, 500.0), vec![], |c| {
            show_modals(c, &mut modals, &presets, &workflows, 3, &mut outcomes);
        });
        assert!(is_open(&modals));

        // Escape dismisses the modal cleanly
        run_frame(
            &ctx,
            vec2(1024.0, 768.0),
            vec![key_event(Key::Escape)],
            |c| {
                show_modals(c, &mut modals, &presets, &workflows, 3, &mut outcomes);
            },
        );
        assert!(!is_open(&modals));
    };

    // 1. Add Submodule
    verify_modal(
        &|m| {
            m.add_submodule.open = true;
            m.add_submodule.url = "https://example.com/pkg.git".into();
            m.add_submodule.path = "libs/pkg".into();
            m.add_submodule.branch = "main".into();
        },
        &|m| m.add_submodule.open,
    );

    // 2. Deinit Submodule
    verify_modal(
        &|m| {
            m.deinit_submodule.open = true;
            m.deinit_submodule.id = "libs/core".into();
            m.deinit_submodule.force = true;
        },
        &|m| m.deinit_submodule.open,
    );

    // 3. Edit Submodule Config
    verify_modal(
        &|m| {
            m.edit_submodule_config.open = true;
            m.edit_submodule_config.id = "libs/core".into();
            m.edit_submodule_config.url = "https://example.com/core-v2.git".into();
            m.edit_submodule_config.original_url = "https://example.com/core.git".into();
            m.edit_submodule_config.tracked_branch = "develop".into();
            m.edit_submodule_config.original_branch = "main".into();
        },
        &|m| m.edit_submodule_config.open,
    );

    // 4. Move Submodule
    verify_modal(
        &|m| {
            m.move_submodule.open = true;
            m.move_submodule.id = "libs/core".into();
            m.move_submodule.new_rel_path = "packages/core".into();
        },
        &|m| m.move_submodule.open,
    );

    // 5. Remove Submodule
    verify_modal(
        &|m| {
            m.remove_submodule.open = true;
            m.remove_submodule.id = "libs/core".into();
            m.remove_submodule.name = "libs/core".into();
            m.remove_submodule.purge_git_modules = true;
        },
        &|m| m.remove_submodule.open,
    );

    // 6. Preset Editor (populated)
    verify_modal(
        &|m| {
            m.preset_editor.open = true;
            m.preset_editor.draft = presets[0].clone();
            m.preset_editor.is_new = false;
        },
        &|m| m.preset_editor.open,
    );

    // 7. Fleet Branch (all 3 modes)
    for mode in [
        FleetBranchMode::CreateAndSwitch,
        FleetBranchMode::SwitchExisting,
        FleetBranchMode::DeleteLocal,
    ] {
        verify_modal(
            &move |m| {
                m.fleet_branch.open = true;
                m.fleet_branch.mode = mode;
                m.fleet_branch.branch = "feature/fleet".into();
                m.fleet_branch.start_point = "main".into();
            },
            &|m| m.fleet_branch.open,
        );
    }

    // 8. Workflow Editor (populated)
    verify_modal(
        &|m| {
            m.workflow_editor.open = true;
            m.workflow_editor.draft = empty_workflow_draft();
            m.workflow_editor.draft.name = "Custom CI".into();
            m.workflow_editor.is_new = true;
        },
        &|m| m.workflow_editor.open,
    );

    // 9. Branch Action (Create & Manage modes)
    for mode in [BranchModalMode::Create, BranchModalMode::Manage] {
        verify_modal(
            &move |m| {
                m.branch_action.open = true;
                m.branch_action.mode = mode;
                m.branch_action.target_branch = "feature/ui".into();
                m.branch_action.new_name = "feature/ui-v2".into();
            },
            &|m| m.branch_action.open,
        );
    }

    // 10. Remote Editor (Add & Edit modes)
    for is_edit in [false, true] {
        verify_modal(
            &move |m| {
                m.remote_editor.open = true;
                m.remote_editor.is_edit = is_edit;
                m.remote_editor.name = "upstream".into();
                m.remote_editor.url = "https://example.com/upstream.git".into();
            },
            &|m| m.remote_editor.open,
        );
    }

    // 11. Create Tag
    verify_modal(
        &|m| {
            m.create_tag.open = true;
            m.create_tag.name = "v1.2.3".into();
            m.create_tag.message = "Release v1.2.3".into();
            m.create_tag.target_ref = "HEAD".into();
        },
        &|m| m.create_tag.open,
    );

    // 12. Save Group
    verify_modal(
        &|m| {
            m.save_group.open = true;
            m.save_group.name = "core-libs".into();
        },
        &|m| m.save_group.open,
    );

    // 13. Confirm Modal
    verify_modal(
        &|m| {
            m.confirm.open = true;
            m.confirm.title = "Confirm Action".into();
            m.confirm.message = "Proceed with operation?".into();
            m.confirm.pending_action = Some(UiAction::RefreshRepo);
        },
        &|m| m.confirm.open,
    );
}

#[test]
fn test_render_all_5_worktree_modals_and_locked_remove_guard() {
    let ctx = make_ctx();
    let branches = sample_branches();

    // 1. Add Worktree across all 3 modes + invalid folder name preview
    for mode in [
        AddWorktreeModeKind::NewBranch,
        AddWorktreeModeKind::ExistingBranch,
        AddWorktreeModeKind::DetachedHead,
    ] {
        let mut modals = WorktreeModalsState::default();
        modals.add.open = true;
        modals.add.repo_name = "demo".into();
        modals.add.parent_dir = r"C:\repos".into();
        modals.add.folder_name = "bad/folder".into();
        modals.add.mode_kind = mode;
        modals.add.branch_name = "feature/wt".into();

        let mut outcomes: Vec<WorktreeModalOutcome> = Vec::new();
        run_frame(&ctx, vec2(1024.0, 768.0), vec![], |c| {
            show_worktree_modals(c, &mut modals, &branches, &mut outcomes);
        });
        run_frame(&ctx, vec2(500.0, 500.0), vec![], |c| {
            show_worktree_modals(c, &mut modals, &branches, &mut outcomes);
        });
        assert!(modals.add.open);
        run_frame(
            &ctx,
            vec2(1024.0, 768.0),
            vec![key_event(Key::Escape)],
            |c| {
                show_worktree_modals(c, &mut modals, &branches, &mut outcomes);
            },
        );
        assert!(!modals.add.open);
    }

    // 2. Move Worktree
    {
        let mut modals = WorktreeModalsState::default();
        modals.move_wt.open = true;
        modals.move_wt.source_path = PathBuf::from(r"C:\repos\demo-wt");
        modals.move_wt.new_parent_dir = r"C:\repos".into();
        modals.move_wt.new_folder_name = "demo-wt-moved".into();
        let mut outcomes = Vec::new();
        run_frame(&ctx, vec2(1024.0, 768.0), vec![], |c| {
            show_worktree_modals(c, &mut modals, &branches, &mut outcomes);
        });
        run_frame(
            &ctx,
            vec2(1024.0, 768.0),
            vec![key_event(Key::Escape)],
            |c| {
                show_worktree_modals(c, &mut modals, &branches, &mut outcomes);
            },
        );
        assert!(!modals.move_wt.open);
    }

    // 3. Lock Worktree
    {
        let mut modals = WorktreeModalsState::default();
        modals.lock_wt.open = true;
        modals.lock_wt.path = PathBuf::from(r"C:\repos\demo-wt");
        modals.lock_wt.reason = "Pinned build".into();
        let mut outcomes = Vec::new();
        run_frame(&ctx, vec2(1024.0, 768.0), vec![], |c| {
            show_worktree_modals(c, &mut modals, &branches, &mut outcomes);
        });
        run_frame(
            &ctx,
            vec2(1024.0, 768.0),
            vec![key_event(Key::Escape)],
            |c| {
                show_worktree_modals(c, &mut modals, &branches, &mut outcomes);
            },
        );
        assert!(!modals.lock_wt.open);
    }

    // 4. Remove Worktree (both unlocked and locked variants)
    for locked in [false, true] {
        let mut modals = WorktreeModalsState::default();
        modals.remove_wt.open = true;
        modals.remove_wt.path = PathBuf::from(r"C:\repos\demo-wt");
        modals.remove_wt.branch = Some("feature/wt".into());
        modals.remove_wt.locked = locked;
        let mut outcomes = Vec::new();
        run_frame(&ctx, vec2(1024.0, 768.0), vec![], |c| {
            show_worktree_modals(c, &mut modals, &branches, &mut outcomes);
        });
        run_frame(
            &ctx,
            vec2(1024.0, 768.0),
            vec![key_event(Key::Escape)],
            |c| {
                show_worktree_modals(c, &mut modals, &branches, &mut outcomes);
            },
        );
        assert!(!modals.remove_wt.open);
    }

    // 5. Set Upstream (with remote branches dropdown)
    {
        let mut modals = WorktreeModalsState::default();
        modals.set_upstream.open = true;
        modals.set_upstream.branch = "feature/free".into();
        modals.set_upstream.upstream = "origin/main".into();
        let mut outcomes = Vec::new();
        run_frame(&ctx, vec2(1024.0, 768.0), vec![], |c| {
            show_worktree_modals(c, &mut modals, &branches, &mut outcomes);
        });
        run_frame(
            &ctx,
            vec2(1024.0, 768.0),
            vec![key_event(Key::Escape)],
            |c| {
                show_worktree_modals(c, &mut modals, &branches, &mut outcomes);
            },
        );
        assert!(!modals.set_upstream.open);
    }

    // 6. Recycle Worktree modal + Fleet Worktrees modal + Unpushed Submodule risk banner
    {
        let mut modals = WorktreeModalsState::default();
        modals.recycle_wt.open = true;
        modals.recycle_wt.path = PathBuf::from(r"C:\repos\demo-wt");
        modals.recycle_wt.new_branch = "feat/next".into();
        let mut outcomes = Vec::new();
        run_frame(&ctx, vec2(1024.0, 768.0), vec![], |c| {
            show_worktree_modals(c, &mut modals, &branches, &mut outcomes);
        });
        run_frame(
            &ctx,
            vec2(1024.0, 768.0),
            vec![key_event(Key::Escape)],
            |c| {
                show_worktree_modals(c, &mut modals, &branches, &mut outcomes);
            },
        );
        assert!(!modals.recycle_wt.open);

        modals.fleet_wt.open = true;
        modals.fleet_wt.target_count = 3;
        modals.fleet_wt.parent_dir = r"C:\repos".into();
        modals.fleet_wt.branch = "feat/fleet".into();
        run_frame(&ctx, vec2(1024.0, 768.0), vec![], |c| {
            show_worktree_modals(c, &mut modals, &branches, &mut outcomes);
        });
        run_frame(
            &ctx,
            vec2(1024.0, 768.0),
            vec![key_event(Key::Escape)],
            |c| {
                show_worktree_modals(c, &mut modals, &branches, &mut outcomes);
            },
        );
        assert!(!modals.fleet_wt.open);
    }
}

#[test]
fn test_render_clone_and_init_modals_idle_running_and_escape_guard() {
    let ctx = make_ctx();
    let mut clone_state = CloneModalState::default();
    let mut init_state = InitRepoModalState::default();
    let mut outcomes: Vec<CloneModalOutcome> = Vec::new();

    // 1. Clone modal idle with local path URL & invalid folder name error
    clone_state.open_fresh(Some(PathBuf::from(r"C:\repos")));
    clone_state.url = r"C:\remotes\upstream.git".into();
    clone_state.is_local_url = true;
    clone_state.folder_name = "bad..name/x".into();

    run_frame(&ctx, vec2(1024.0, 768.0), vec![], |c| {
        show_clone_and_init_modals(c, &mut clone_state, &mut init_state, &mut outcomes);
    });
    assert!(clone_state.open);

    // 2. Running state: progress + logs + Escape must NOT close modal while running
    clone_state.folder_name = "upstream".into();
    clone_state.begin_run();
    clone_state.percent = Some(55);
    clone_state.stage = "Receiving objects".into();
    clone_state.current_submodule = Some("libs/core".into());
    clone_state.logs.push(LogLine {
        stream: LogStream::Stderr,
        text: "Receiving objects: 55%".into(),
    });
    run_frame(&ctx, vec2(1024.0, 768.0), vec![], |c| {
        show_clone_and_init_modals(c, &mut clone_state, &mut init_state, &mut outcomes);
    });
    run_frame(
        &ctx,
        vec2(1024.0, 768.0),
        vec![key_event(Key::Escape)],
        |c| {
            show_clone_and_init_modals(c, &mut clone_state, &mut init_state, &mut outcomes);
        },
    );
    assert!(
        clone_state.open,
        "Escape must not dismiss Clone modal while clone is running"
    );

    // 3. Error state: Escape now closes modal
    clone_state.running = false;
    clone_state.error = Some("fatal: repository not found".into());
    run_frame(&ctx, vec2(1024.0, 768.0), vec![], |c| {
        show_clone_and_init_modals(c, &mut clone_state, &mut init_state, &mut outcomes);
    });
    run_frame(
        &ctx,
        vec2(1024.0, 768.0),
        vec![key_event(Key::Escape)],
        |c| {
            show_clone_and_init_modals(c, &mut clone_state, &mut init_state, &mut outcomes);
        },
    );
    assert!(!clone_state.open);

    // 4. Init Repo modal idle + Escape closes
    init_state.open_fresh();
    init_state.target_dir = r"C:\repos\fresh".into();
    init_state.readme_title = "Fresh Repo".into();
    run_frame(&ctx, vec2(1024.0, 768.0), vec![], |c| {
        show_clone_and_init_modals(c, &mut clone_state, &mut init_state, &mut outcomes);
    });
    run_frame(
        &ctx,
        vec2(1024.0, 768.0),
        vec![key_event(Key::Escape)],
        |c| {
            show_clone_and_init_modals(c, &mut clone_state, &mut init_state, &mut outcomes);
        },
    );
    assert!(!init_state.open);
}

#[test]
fn test_command_palette_render_keyboard_navigation_and_execution() {
    let ctx = make_ctx();
    let snap = sample_snapshot();
    let worktrees = vec![
        WorktreeInfo {
            path: PathBuf::from(r"C:\repos\demo"),
            head_sha: "aaaa111".into(),
            branch: Some("main".into()),
            is_bare: false,
            is_detached: false,
            is_main: true,
            is_current: true,
            locked: false,
            lock_reason: None,
            prunable: false,
            prunable_reason: None,
        },
        WorktreeInfo {
            path: PathBuf::from(r"C:\repos\demo-wt"),
            head_sha: "bbbb222".into(),
            branch: Some("feature/wt".into()),
            is_bare: false,
            is_detached: false,
            is_main: false,
            is_current: false,
            locked: false,
            lock_reason: None,
            prunable: false,
            prunable_reason: None,
        },
    ];
    let config = AppConfig::default();

    let mut state = CommandPaletteState::default();
    let mut actions: Vec<UiAction> = Vec::new();
    state.open_fresh();

    // Initial render
    run_frame(&ctx, vec2(1024.0, 768.0), vec![], |c| {
        show_command_palette(
            c,
            &mut state,
            Some(&snap),
            &worktrees,
            &config,
            &mut actions,
        );
    });
    assert!(state.open);
    assert_eq!(state.selected_idx, 0);

    // ArrowDown moves selection to 1
    run_frame(
        &ctx,
        vec2(1024.0, 768.0),
        vec![key_event(Key::ArrowDown)],
        |c| {
            show_command_palette(
                c,
                &mut state,
                Some(&snap),
                &worktrees,
                &config,
                &mut actions,
            );
        },
    );
    assert_eq!(state.selected_idx, 1);

    // ArrowUp moves selection back to 0
    run_frame(
        &ctx,
        vec2(1024.0, 768.0),
        vec![key_event(Key::ArrowUp)],
        |c| {
            show_command_palette(
                c,
                &mut state,
                Some(&snap),
                &worktrees,
                &config,
                &mut actions,
            );
        },
    );
    assert_eq!(state.selected_idx, 0);

    // Enter executes the selected action and closes palette
    run_frame(
        &ctx,
        vec2(1024.0, 768.0),
        vec![key_event(Key::Enter)],
        |c| {
            show_command_palette(
                c,
                &mut state,
                Some(&snap),
                &worktrees,
                &config,
                &mut actions,
            );
        },
    );
    assert!(!state.open);
    assert_eq!(actions.len(), 1);

    // Reopen and press Escape -> closes without emitting another action
    actions.clear();
    state.open_fresh();
    run_frame(&ctx, vec2(1024.0, 768.0), vec![], |c| {
        show_command_palette(
            c,
            &mut state,
            Some(&snap),
            &worktrees,
            &config,
            &mut actions,
        );
    });
    run_frame(
        &ctx,
        vec2(1024.0, 768.0),
        vec![key_event(Key::Escape)],
        |c| {
            show_command_palette(
                c,
                &mut state,
                Some(&snap),
                &worktrees,
                &config,
                &mut actions,
            );
        },
    );
    assert!(!state.open);
    assert!(actions.is_empty());
}

#[test]
fn test_render_settings_modal_and_blame_drawer_escape_dismissal() {
    use subflow::config::{CommitTemplate, ThemeMode};
    use subflow::git::history::{BlameLine, CommitSummary};
    use subflow::ui::blame_panel::{BlameDrawerState, FileInspectMode, show_blame_drawer};
    use subflow::ui::modals::SettingsDraft;

    let ctx = make_ctx();
    let presets = sample_presets();
    let workflows = sample_workflows();

    // 1. Settings Modal (14th modal) renders at 1280x800 and 420x520 and dismisses via Escape
    let mut modals = ModalsState::default();
    modals.settings.open = true;
    modals.settings.draft = SettingsDraft {
        theme_mode: ThemeMode::CrispLight,
        original_theme_mode: ThemeMode::ObsidianDark,
        ui_zoom: 1.1,
        original_ui_zoom: 1.0,
        default_shell: ShellMode::DirectGit,
        default_concurrency: 6,
        external_editor: "code -g {file}:{line}".into(),
        commit_templates: vec![CommitTemplate {
            id: "tpl-feat".into(),
            name: "Feature".into(),
            body: "feat: ".into(),
        }],
        default_worktree_patterns_text: ".env\n.env.local".into(),
        new_template_name: String::new(),
        new_template_body: String::new(),
        ..Default::default()
    };
    let mut outcomes = Vec::new();
    for size in [vec2(1280.0, 800.0), vec2(420.0, 520.0)] {
        run_frame(&ctx, size, vec![], |c| {
            show_modals(c, &mut modals, &presets, &workflows, 2, &mut outcomes);
        });
        assert!(modals.settings.open);
    }
    run_frame(
        &ctx,
        vec2(1280.0, 800.0),
        vec![key_event(Key::Escape)],
        |c| {
            show_modals(c, &mut modals, &presets, &workflows, 2, &mut outcomes);
        },
    );
    assert!(!modals.settings.open);

    // 2. Blame & File History Drawer renders both modes across desktop & narrow viewports and closes on Escape
    let mut blame = BlameDrawerState {
        open: true,
        file_path: "src/app.rs".into(),
        mode: FileInspectMode::Blame,
        ignore_whitespace: false,
        blame_lines: vec![
            BlameLine {
                sha: "1111222233334444555566667777888899990000".into(),
                short_sha: "1111222".into(),
                author: "Developer".into(),
                timestamp: 1_760_000_000,
                summary: "Add blame drawer".into(),
                line_no: 1,
                content: "pub fn show_blame_drawer() {".into(),
                is_uncommitted: false,
            },
            BlameLine {
                sha: "0000000000000000000000000000000000000000".into(),
                short_sha: "0000000".into(),
                author: "Not Committed Yet".into(),
                timestamp: 0,
                summary: "Working tree".into(),
                line_no: 2,
                content: "    // local edit".into(),
                is_uncommitted: true,
            },
        ],
        file_commits: vec![CommitSummary {
            sha: "1111222233334444555566667777888899990000".into(),
            short_sha: "1111222".into(),
            author: "Developer".into(),
            relative_date: "1h ago".into(),
            refs: vec!["HEAD -> main".into()],
            subject: "Add blame drawer".into(),
        }],
        loading: false,
    };
    let mut actions = Vec::new();
    for size in [vec2(1280.0, 800.0), vec2(420.0, 520.0)] {
        blame.mode = FileInspectMode::Blame;
        run_frame(&ctx, size, vec![], |c| {
            show_blame_drawer(c, &mut blame, &mut actions);
        });
        assert!(blame.open);

        blame.mode = FileInspectMode::FileHistory;
        run_frame(&ctx, size, vec![], |c| {
            show_blame_drawer(c, &mut blame, &mut actions);
        });
        assert!(blame.open);
    }

    run_frame(
        &ctx,
        vec2(1280.0, 800.0),
        vec![key_event(Key::Escape)],
        |c| {
            show_blame_drawer(c, &mut blame, &mut actions);
        },
    );
    assert!(!blame.open);
}

#[test]
fn test_render_interactive_rebase_modal_plan_and_post_rebase_stack() {
    use subflow::git::rebase::{
        InteractiveRebasePlan, RebaseAction, RebasePlanItem, StackedBranchRef,
    };
    use subflow::ui::rebase_modal::{RebaseModalState, show_rebase_modal};

    let ctx = make_ctx();
    let mut state = RebaseModalState {
        open: true,
        plan: Some(InteractiveRebasePlan {
            base_ref: "main".into(),
            onto_root: false,
            update_refs: true,
            autostash: true,
            items: vec![
                RebasePlanItem {
                    sha: "1111222233334444555566667777888899990000".into(),
                    short_sha: "1111222".into(),
                    subject: "feat: first stacked commit".into(),
                    author: "Alice".into(),
                    refs: vec!["feat/part-1".into()],
                    is_merge: false,
                    action: RebaseAction::Reword,
                    edited_message: Some("feat: refined first stacked commit".into()),
                },
                RebasePlanItem {
                    sha: "aaaa222233334444555566667777888899990000".into(),
                    short_sha: "aaaa222".into(),
                    subject: "fixup! squash into first".into(),
                    author: "Alice".into(),
                    refs: Vec::new(),
                    is_merge: false,
                    action: RebaseAction::Squash,
                    edited_message: None,
                },
            ],
            stacked_branches: vec![StackedBranchRef {
                name: "feat/part-1".into(),
                sha: "1111222233334444555566667777888899990000".into(),
            }],
            locked_worktree_branches: vec!["feat/part-1".into()],
        }),
        editing_idx: Some(0),
        ..Default::default()
    };

    for size in [vec2(1280.0, 800.0), vec2(420.0, 520.0)] {
        run_frame(&ctx, size, vec![], |c| {
            let _ = show_rebase_modal(c, &mut state);
        });
        assert!(state.open);
    }

    // Post-rebase stacked push view
    state.plan = None;
    state.post_rebase_branches = vec!["feat/part-1".into(), "feat/part-2".into()];
    state.push_results = vec![("feat/part-1".into(), Ok(()))];
    run_frame(&ctx, vec2(1280.0, 800.0), vec![], |c| {
        let _ = show_rebase_modal(c, &mut state);
    });
    assert!(state.open);

    // Escape closes cleanly
    run_frame(
        &ctx,
        vec2(1280.0, 800.0),
        vec![key_event(Key::Escape)],
        |c| {
            let _ = show_rebase_modal(c, &mut state);
        },
    );
    assert!(!state.open);
}
