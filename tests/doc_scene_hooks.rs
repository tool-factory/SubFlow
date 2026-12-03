use egui::{Context, RawInput, Rect, Vec2, pos2, vec2};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use subflow::app::SubFlowApp;
use subflow::config::{AppConfig, SubmoduleGroup, ThemeMode};
use subflow::doc_scene::DocSceneCommand;
use subflow::git::ShellMode;
use subflow::ui::branches_panel::BranchesSubView;
use subflow::ui::diff_panel::ChangesSubView;
use subflow::ui::diff_view::DiffViewMode;
use subflow::ui::history_panel::HistorySubView;
use subflow::ui::pointer_sync::PointerSubView;
use subflow::ui::{FocusTarget, WorkspaceTab};

fn run_app_frame(ctx: &Context, app: &mut SubFlowApp, size: Vec2) {
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), size)),
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| {
        app.render_ui(ui);
    });
    out.textures_delta.clear();
}

fn pump_until_idle(ctx: &Context, app: &mut SubFlowApp, size: Vec2, timeout: Duration) {
    let start = Instant::now();
    loop {
        run_app_frame(ctx, app, size);
        if !app.is_busy() {
            // One extra settle frame so newly populated UI renders cleanly.
            run_app_frame(ctx, app, size);
            return;
        }
        assert!(
            start.elapsed() < timeout,
            "Timed out waiting for SubFlowApp::is_busy() to become false"
        );
        std::thread::sleep(Duration::from_millis(15));
    }
}

fn git_ok(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "Doc Test")
        .env("GIT_AUTHOR_EMAIL", "doc-test@subflow.dev")
        .env("GIT_COMMITTER_NAME", "Doc Test")
        .env("GIT_COMMITTER_EMAIL", "doc-test@subflow.dev")
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

fn create_temp_git_repo(_tag: &str) -> tempfile::TempDir {
    let tmp = tempfile::TempDir::new().expect("create temp repo dir");
    let dir = tmp.path();

    git_ok(dir, &["init", "-b", "main"]);
    git_ok(dir, &["config", "user.name", "Doc Test"]);
    git_ok(dir, &["config", "user.email", "doc-test@subflow.dev"]);

    std::fs::create_dir_all(dir.join("src")).expect("create src dir");
    std::fs::write(
        dir.join("src/engine.rs"),
        "pub fn compute(x: i32) -> i32 {\n    x + 1\n}\n",
    )
    .expect("write initial engine.rs");
    git_ok(dir, &["add", "."]);
    git_ok(dir, &["commit", "-m", "feat: initial engine"]);
    git_ok(dir, &["tag", "-a", "v1.0.0", "-m", "v1.0.0"]);

    std::fs::write(
        dir.join("src/engine.rs"),
        "pub fn compute(x: i32) -> i32 {\n    let doubled = x * 2;\n    doubled + 1\n}\n",
    )
    .expect("write updated engine.rs");
    git_ok(dir, &["add", "."]);
    git_ok(dir, &["commit", "-m", "feat: double value in engine"]);
    git_ok(dir, &["tag", "-a", "v2.0.0", "-m", "v2.0.0"]);

    // Leave a working-tree modification for diff/hunk/line-select coverage.
    std::fs::write(
        dir.join("src/engine.rs"),
        "pub fn compute(x: i32) -> i32 {\n    let doubled = x * 2;\n    let adjusted = doubled + 2;\n    adjusted\n}\n",
    )
    .expect("modify engine.rs");

    tmp
}

#[test]
fn test_app_config_ephemeral_is_hermetic_and_serde_skipped() {
    let mut cfg = AppConfig {
        ephemeral: true,
        ..Default::default()
    };

    // Calling every mutator with ephemeral == true must succeed without panicking or touching disk.
    cfg.push_recent_repo(PathBuf::from(r"C:\dev\workspaces\demo-app"));
    cfg.set_theme_mode(ThemeMode::CrispLight);
    cfg.set_ui_zoom(1.1);
    cfg.push_history("git status -sb".into(), ShellMode::DirectGit, 4);
    cfg.upsert_group(
        Path::new(r"C:\dev\workspaces\demo-app"),
        SubmoduleGroup {
            name: "core-team".into(),
            member_ids: vec!["libs/core".into(), "libs/auth".into()],
        },
    );

    assert!(cfg.ephemeral);
    assert_eq!(cfg.recent_repos.len(), 1);
    assert_eq!(cfg.theme_mode, ThemeMode::CrispLight);
    assert!(!cfg.dark_mode);
    assert_eq!(
        cfg.groups_for_repo(Path::new(r"C:\dev\workspaces\demo-app"))
            .len(),
        1
    );

    // `ephemeral` must be #[serde(skip)] so it is never serialized and defaults to false on load.
    let json = serde_json::to_string(&cfg).expect("serialize AppConfig");
    assert!(
        !json.contains("ephemeral"),
        "ephemeral field must not be serialized into config JSON"
    );
    let parsed: AppConfig = serde_json::from_str(&json).expect("deserialize AppConfig");
    assert!(!parsed.ephemeral);
}

#[test]
fn test_doc_scene_commands_render_cleanly_in_headless_egui() {
    let ctx = Context::default();
    let size = vec2(1440.0, 900.0);

    let seeded_recent = vec![
        PathBuf::from(r"C:\dev\workspaces\demo-app"),
        PathBuf::from(r"C:\dev\workspaces\platform-sdk"),
    ];
    let config = AppConfig {
        recent_repos: seeded_recent.clone(),
        ..Default::default()
    };

    let mut app = SubFlowApp::new_headless_ephemeral(&ctx, None, config);
    assert!(!app.has_snapshot());
    assert!(!app.is_busy());

    // 1. Welcome Hero + themes (no toast)
    for mode in ThemeMode::ALL {
        app.apply_doc_scene(&ctx, DocSceneCommand::SetTheme { mode, zoom: 1.0 });
        run_app_frame(&ctx, &mut app, size);
    }
    app.apply_doc_scene(
        &ctx,
        DocSceneCommand::SetTheme {
            mode: ThemeMode::ObsidianDark,
            zoom: 1.0,
        },
    );

    // 2. Clone modal preview (must NOT block is_busy())
    app.apply_doc_scene(&ctx, DocSceneCommand::OpenCloneModalPreview);
    assert!(!app.is_busy());
    run_app_frame(&ctx, &mut app, size);

    // 3. Close overlays + open a real temporary Git repository
    let repo_tmp = create_temp_git_repo("headless");
    let repo_dir = repo_tmp.path().to_path_buf();
    app.apply_doc_scene(&ctx, DocSceneCommand::CloseOverlays);
    app.apply_doc_scene(&ctx, DocSceneCommand::OpenRepo(Some(repo_dir.clone())));
    assert!(app.is_busy(), "OpenRepo must mark app busy while loading");
    pump_until_idle(&ctx, &mut app, size, Duration::from_secs(10));
    assert!(
        app.has_snapshot(),
        "Snapshot should be populated after OpenRepo"
    );

    // 4. Deterministic Foreach & Pipeline runs
    app.apply_doc_scene(&ctx, DocSceneCommand::SeedDeterministicForeachRun);
    assert!(!app.is_busy());
    run_app_frame(&ctx, &mut app, size);

    app.apply_doc_scene(&ctx, DocSceneCommand::SeedDeterministicPipelineRun);
    assert!(!app.is_busy());
    run_app_frame(&ctx, &mut app, size);

    // 5. Changes / Diff views (SideBySide, Unified with line selection, Stashes, Conflicts)
    app.apply_doc_scene(&ctx, DocSceneCommand::SwitchTab(WorkspaceTab::ChangesDiff));
    pump_until_idle(&ctx, &mut app, size, Duration::from_secs(10));

    app.apply_doc_scene(
        &ctx,
        DocSceneCommand::SetChangesView {
            sub_view: ChangesSubView::WorkingTree,
            diff_mode: DiffViewMode::SideBySide,
            word_diff: true,
            select_file_substring: Some("engine.rs".into()),
            select_staged: false,
            select_lines: vec![0, 1],
            also_stage_parent: false,
        },
    );
    pump_until_idle(&ctx, &mut app, size, Duration::from_secs(10));

    app.apply_doc_scene(
        &ctx,
        DocSceneCommand::SetChangesView {
            sub_view: ChangesSubView::Stashes,
            diff_mode: DiffViewMode::Unified,
            word_diff: true,
            select_file_substring: None,
            select_staged: false,
            select_lines: Vec::new(),
            also_stage_parent: false,
        },
    );
    pump_until_idle(&ctx, &mut app, size, Duration::from_secs(10));

    app.apply_doc_scene(
        &ctx,
        DocSceneCommand::SetChangesView {
            sub_view: ChangesSubView::Conflicts,
            diff_mode: DiffViewMode::Unified,
            word_diff: true,
            select_file_substring: None,
            select_staged: false,
            select_lines: Vec::new(),
            also_stage_parent: false,
        },
    );
    pump_until_idle(&ctx, &mut app, size, Duration::from_secs(10));

    // 6. History views (Commits, Reflog, Compare)
    app.apply_doc_scene(
        &ctx,
        DocSceneCommand::SetHistoryView {
            sub_view: HistorySubView::Commits,
            all_branches: true,
            compare_base: None,
            compare_head: None,
        },
    );
    pump_until_idle(&ctx, &mut app, size, Duration::from_secs(10));

    app.apply_doc_scene(
        &ctx,
        DocSceneCommand::SetHistoryView {
            sub_view: HistorySubView::Reflog,
            all_branches: false,
            compare_base: None,
            compare_head: None,
        },
    );
    pump_until_idle(&ctx, &mut app, size, Duration::from_secs(10));

    app.apply_doc_scene(
        &ctx,
        DocSceneCommand::SetHistoryView {
            sub_view: HistorySubView::Compare,
            all_branches: false,
            compare_base: Some("v1.0.0".into()),
            compare_head: Some("v2.0.0".into()),
        },
    );
    pump_until_idle(&ctx, &mut app, size, Duration::from_secs(10));

    // 7. Pointer Sync views
    app.apply_doc_scene(
        &ctx,
        DocSceneCommand::SetPointerView {
            sub_view: PointerSubView::DriftAndShip,
            compare_base: None,
            compare_head: None,
            run_cascade_dry_run: true,
        },
    );
    pump_until_idle(&ctx, &mut app, size, Duration::from_secs(10));

    app.apply_doc_scene(
        &ctx,
        DocSceneCommand::SetPointerView {
            sub_view: PointerSubView::ReleaseMatrix,
            compare_base: None,
            compare_head: None,
            run_cascade_dry_run: false,
        },
    );
    pump_until_idle(&ctx, &mut app, size, Duration::from_secs(10));

    app.apply_doc_scene(
        &ctx,
        DocSceneCommand::SetPointerView {
            sub_view: PointerSubView::ComparePointers,
            compare_base: Some("v1.0.0".into()),
            compare_head: Some("v2.0.0".into()),
            run_cascade_dry_run: false,
        },
    );
    pump_until_idle(&ctx, &mut app, size, Duration::from_secs(10));

    // 8. Health, Details, Branches/Worktrees, Search
    app.apply_doc_scene(&ctx, DocSceneCommand::RunHealthAudit);
    pump_until_idle(&ctx, &mut app, size, Duration::from_secs(10));

    app.apply_doc_scene(&ctx, DocSceneCommand::Focus(FocusTarget::Root));
    app.apply_doc_scene(
        &ctx,
        DocSceneCommand::SwitchTab(WorkspaceTab::SubmoduleInfo),
    );
    pump_until_idle(&ctx, &mut app, size, Duration::from_secs(10));

    app.apply_doc_scene(
        &ctx,
        DocSceneCommand::SetBranchesView(BranchesSubView::Branches),
    );
    pump_until_idle(&ctx, &mut app, size, Duration::from_secs(10));

    app.apply_doc_scene(
        &ctx,
        DocSceneCommand::SetBranchesView(BranchesSubView::Worktrees),
    );
    pump_until_idle(&ctx, &mut app, size, Duration::from_secs(10));

    app.apply_doc_scene(
        &ctx,
        DocSceneCommand::RunFleetSearch {
            query: "pub fn".into(),
        },
    );
    pump_until_idle(&ctx, &mut app, size, Duration::from_secs(10));

    // 9. Overlays: Command Palette, Settings, Add Worktree Spin-Out, Blame & File History
    app.apply_doc_scene(
        &ctx,
        DocSceneCommand::OpenCommandPalette {
            query: "worktree".into(),
        },
    );
    run_app_frame(&ctx, &mut app, size);

    app.apply_doc_scene(&ctx, DocSceneCommand::CloseOverlays);
    app.apply_doc_scene(&ctx, DocSceneCommand::OpenSettingsModal);
    run_app_frame(&ctx, &mut app, size);

    app.apply_doc_scene(&ctx, DocSceneCommand::CloseOverlays);
    app.apply_doc_scene(&ctx, DocSceneCommand::OpenAddWorktreeSpinOutModal);
    run_app_frame(&ctx, &mut app, size);

    app.apply_doc_scene(&ctx, DocSceneCommand::CloseOverlays);
    app.apply_doc_scene(
        &ctx,
        DocSceneCommand::OpenBlameDrawer {
            rel_path: "src/engine.rs".into(),
            history_mode: false,
        },
    );
    pump_until_idle(&ctx, &mut app, size, Duration::from_secs(10));

    app.apply_doc_scene(
        &ctx,
        DocSceneCommand::OpenBlameDrawer {
            rel_path: "src/engine.rs".into(),
            history_mode: true,
        },
    );
    pump_until_idle(&ctx, &mut app, size, Duration::from_secs(10));

    // Exercise v4 preview commands cleanly
    for cmd in [
        DocSceneCommand::OpenRebaseModalPreview,
        DocSceneCommand::OpenBisectSubmodulePreview,
        DocSceneCommand::OpenCommitComposerPreview,
        DocSceneCommand::OpenFleetWorktreeModalPreview,
    ] {
        app.apply_doc_scene(&ctx, DocSceneCommand::CloseOverlays);
        app.apply_doc_scene(&ctx, cmd);
        run_app_frame(&ctx, &mut app, size);
    }

    // 10. Reset back to Welcome Hero via OpenRepo(None)
    app.apply_doc_scene(&ctx, DocSceneCommand::CloseOverlays);
    app.apply_doc_scene(&ctx, DocSceneCommand::OpenRepo(None));
    assert!(!app.has_snapshot());
    assert!(!app.is_busy());
    run_app_frame(&ctx, &mut app, size);
}
