use crate::cli::LaunchIntent;
use crate::config::{
    AppConfig, ShortcutAction, SubmoduleGroup, WorkflowPipeline, WorktreeSetupHook,
    default_workflows, normalize_repo_key,
};
use crate::doc_scene::DocSceneCommand;
use crate::git::bisect::{
    BisectStatus, bisect_mark, bisect_reset, bisect_run_automated, bisect_start, get_bisect_status,
};
use crate::git::branch::{
    ActiveGitOp, BranchInfo, RepoOpState, abort_merge, abort_rebase, checkout_remote_branch,
    continue_merge, continue_rebase, delete_remote_branch, detect_active_git_op,
    detect_repo_op_state, list_branches_detailed, rebase_branch, set_branch_upstream,
};
use crate::git::cascade::{
    CascadePreflight, CascadeStepOutcome, PointerRefDiff, PreFlightGateReport, SubmoduleReleaseRow,
    build_cascade_plan, collect_release_matrix, diff_submodule_pointers_between_refs,
    evaluate_preflight_release_gate, execute_bottom_up_cascade,
};
use crate::git::clone::{
    CloneEvent, clone_repository_streaming_with_large_opts, init_repository, is_local_path_url,
};
use crate::git::cmd::{
    open_in_external_editor, open_in_file_explorer, open_in_terminal, validate_relative_subpath,
};
use crate::git::composer::{generate_pr_summary_markdown, suggest_scope_from_paths};
use crate::git::conflict::{
    ConflictSegment, ThreeWayBlobs, UnmergedFile, list_unmerged_files, load_three_way_blobs,
    parse_conflict_markers, resolve_submodule_pointer_conflict, resolve_whole_file,
    write_resolved_file_and_stage,
};
use crate::git::diff::{
    ParsedDiff, ParsedLineKind, PatchTarget, RefDiffEntry, apply_patch, build_hunk_patch,
    build_line_selection_patch, checkout_branch, commit_log_between, commit_with_extended_options,
    diff_between_refs, diff_files_between_refs, discard_file, get_changes, get_file_diff,
    get_file_diff_bytes_with_options_and_orig, head_commit_message, is_head_pushed_to_upstream,
    list_branches, parse_unified_diff_bytes, stage_all, stage_file, unstage_all,
    unstage_file_with_orig,
};
use crate::git::fleet::{
    FleetQuickOp, FleetWorktreeRequest, execute_fleet_branch, execute_fleet_pin_ref,
    execute_fleet_tag, execute_fleet_worktree_add, execute_fleet_worktree_remove,
};
use crate::git::health::{HealthIssue, align_diamond_skew, apply_health_fix, audit_repo};
use crate::git::history::{
    BlameLine, CommitFileEntry, CommitGraphRow, CommitSummary, ReflogEntry, ResetMode,
    abort_cherry_pick, abort_revert, checkout_commit, cherry_pick_commit, continue_cherry_pick,
    continue_revert, get_commit_details, get_commit_graph_history_filtered, get_file_blame,
    get_file_history, get_reflog, reset_to_commit, revert_commit,
};
use crate::git::large_repo::{
    GitLfsInfo, PartialCloneInfo, SparseCheckoutStatus, am_abort, am_continue, am_patch_file,
    am_skip, apply_patch_file, create_git_bundle, detect_git_lfs, export_format_patch,
    fetch_git_bundle, get_partial_clone_info, get_sparse_checkout_status, list_bundle_heads,
    list_tree_directories, run_git_lfs_prune, run_git_lfs_pull, sparse_checkout_disable,
    sparse_checkout_set_cone, verify_git_bundle,
};
use crate::git::manage::{
    UpdateOptions, absorb_git_dirs, add_submodule, deinit_submodule, move_submodule,
    remove_submodule, set_submodule_branch, set_submodule_url, stage_and_commit_pointers,
    stage_submodule_pointer, sync_submodules, update_submodules,
};
use crate::git::rebase::{
    InteractiveRebasePlan, RebaseExecOutcome, build_interactive_rebase_plan,
    execute_interactive_rebase, push_stacked_branches,
};
use crate::git::repo_ops::{
    RemoteInfo, TagInfo, add_remote, create_branch, create_tag, delete_branch, delete_tag,
    fetch_repo, list_remotes, list_tags, merge_branch, pull_repo, push_repo, push_tag,
    remove_remote, rename_branch, set_remote_url,
};
use crate::git::search::{SearchOptions, SearchResult, search_across_targets};
use crate::git::security::{
    CommitSignatureInfo, HooksInventory, get_commit_signature, inspect_git_hooks, toggle_local_hook,
};
use crate::git::snapshot::{
    FleetSnapshot, FleetSnapshotDiff, capture_fleet_snapshot, delete_snapshot, diff_fleet_snapshot,
    export_snapshot_json, import_snapshot_json, load_snapshots_for_repo, restore_fleet_snapshot,
    save_snapshot_to_dir,
};
use crate::git::stash::{
    StashEntry, apply_stash, drop_stash, list_stashes, pop_stash, save_stash, show_stash_diff,
};
use crate::git::submodule::discover_repo;
use crate::git::worktree::{
    AddWorktreeResult, SpinOutOptions, WorktreeBranchHealth, WorktreeDiskReport, WorktreeInfo,
    WorktreeSafetyReport, WorktreeStatusBadge, add_worktree,
    apply_worktree_submodule_branch_policy, audit_worktree_submodule_safety,
    copy_ignored_files_to_worktree, derive_worktree_folder_name, detect_merged_or_gone_branch,
    enrich_worktree_statuses, list_worktrees, lock_worktree, measure_worktree_disk_bytes,
    move_worktree, prune_worktrees, recycle_worktree, remove_worktree, repair_worktrees,
    resolve_default_branch_ref, run_worktree_setup_hook, spin_out_to_worktree, unlock_worktree,
};
use crate::git::{FileChange, InitState, LogLine, LogStream, RepoSnapshot, ShellMode};
use crate::runner::pipeline::{
    PipelineEvent, PipelineRequest, PipelineRunState, StepRunState, StepStatus,
    filter_targets_for_condition, start_pipeline,
};
use crate::runner::{
    ExecutionMode, ForeachRequest, ForeachRunState, ForeachTarget, RunnerEvent, TargetRunResult,
    TargetStatus, start_foreach,
};
use crate::ui::blame_panel::{BlameDrawerState, FileInspectMode, show_blame_drawer};
use crate::ui::branches_panel::{
    BranchWorktreeAction, BranchesSubView, BranchesWorktreesUiState, show_branches_worktrees_panel,
};
use crate::ui::clone_modal::{
    CloneModalOutcome, CloneModalState, InitRepoModalState, show_clone_and_init_modals,
};
use crate::ui::conflict_view::ConflictAction;
use crate::ui::details_panel::{DetailsExtrasState, show_details_panel};
use crate::ui::diff_panel::{ChangesSubView, DiffUiState, show_diff_panel};
use crate::ui::export::{
    ExportFormat, format_health_report_json, format_health_report_markdown,
    format_pointer_changelog_markdown, format_run_report_json, format_run_report_markdown,
};
use crate::ui::foreach_panel::{
    ActiveRunRef, ForeachUiState, show_foreach_command_bar, show_foreach_output_tab,
};
use crate::ui::health_panel::{HealthUiState, show_health_panel};
use crate::ui::history_panel::{HistorySubView, HistoryUiState, show_history_panel};
use crate::ui::modals::{
    AddSubmoduleModal, BranchModalMode, FleetBranchModal, ModalOutcome, ModalsState,
    PresetEditorModal, SettingsDraft, empty_workflow_draft, show_modals,
};
use crate::ui::palette::{CommandPaletteState, show_command_palette};
use crate::ui::pointer_sync::{PointerSubView, PointerSyncState, show_pointer_sync_panel};
use crate::ui::rebase_modal::{RebaseModalOutcome, RebaseModalState, show_rebase_modal};
use crate::ui::search_panel::{SearchUiState, show_search_panel};
use crate::ui::shortcuts::poll_shortcut_action_for_tab;
use crate::ui::stash_panel::StashUiState;
use crate::ui::tree::{TreeViewState, show_submodule_tree};
use crate::ui::workspace_tabs::{
    WorkspaceTabBarAction, WorkspaceTabSummary, show_workspace_tab_bar,
};
use crate::ui::worktree_modals::{
    AddWorktreeModal, AddWorktreeModeKind, FleetWorktreeModal, LockWorktreeModal,
    MoveWorktreeModal, RecycleWorktreeModal, RemoveWorktreeModal, SetUpstreamModal,
    WorktreeModalOutcome, WorktreeModalsState, show_worktree_modals,
};
use crate::ui::{
    FocusTarget, UiAction, WorkspaceTab, card_frame, dropdown_menu_button, ghost_button, hairline,
    kbd_badge, primary_button, section_header, settings_icon_button, status_dot, theme,
    underline_tab,
};
use crate::watcher::RepoWatcher;
use egui::{
    Color32, Context, CornerRadius, CursorIcon, Frame, Id, Margin, Order, Rect, RichText,
    ScrollArea, Sense, Shadow, Stroke, vec2,
};

const APP_ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ComposerKind {
    DiffCommit,
    PointerSyncCommit,
    StashMessage,
}

fn truncate_toolbar_label(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    let prefix: String = s.chars().take(keep).collect();
    format!("{prefix}…")
}

struct MutationOutcome {
    message: String,
    is_error: bool,
    refresh_repo: bool,
    refresh_diff: bool,
}

enum AppEvent {
    RepoLoaded {
        repo_gen: u64,
        result: Result<RepoSnapshot, String>,
    },
    Runner(RunnerEvent),
    Pipeline(PipelineEvent),
    DiffChangesLoaded {
        repo_gen: u64,
        focus_gen: u64,
        target: FocusTarget,
        changes: Result<Vec<FileChange>, String>,
        branches: Vec<String>,
    },
    FileDiffLoaded {
        repo_gen: u64,
        file_diff_gen: u64,
        path: String,
        staged: bool,
        untracked: bool,
        diff: String,
        parsed_diff: Option<ParsedDiff>,
    },
    HeadCommitMessageLoaded {
        repo_gen: u64,
        head_msg_gen: u64,
        message: Result<String, String>,
        is_pushed: bool,
    },
    StashesLoaded {
        repo_gen: u64,
        focus_gen: u64,
        target: FocusTarget,
        entries: Vec<StashEntry>,
    },
    StashDiffLoaded {
        repo_gen: u64,
        stash_diff_gen: u64,
        reference: String,
        diff: String,
    },
    RepoMetaLoaded {
        repo_gen: u64,
        focus_gen: u64,
        target: FocusTarget,
        remotes: Vec<RemoteInfo>,
        tags: Vec<TagInfo>,
    },
    HistoryLoaded {
        repo_gen: u64,
        history_gen: u64,
        target: FocusTarget,
        graph_rows: Result<Vec<CommitGraphRow>, String>,
    },
    CommitDetailsLoaded {
        repo_gen: u64,
        commit_detail_gen: u64,
        sha: String,
        files: Vec<CommitFileEntry>,
        patch: String,
    },
    ReflogLoaded {
        repo_gen: u64,
        reflog_gen: u64,
        target: FocusTarget,
        entries: Result<Vec<ReflogEntry>, String>,
    },
    CompareFilesLoaded {
        repo_gen: u64,
        compare_gen: u64,
        files: Result<Vec<RefDiffEntry>, String>,
        diff_text: String,
    },
    CompareFileDiffLoaded {
        repo_gen: u64,
        compare_gen: u64,
        file: Option<String>,
        diff_text: String,
    },
    BlameLoaded {
        repo_gen: u64,
        blame_gen: u64,
        file_path: String,
        lines: Result<Vec<BlameLine>, String>,
    },
    FileHistoryLoaded {
        repo_gen: u64,
        blame_gen: u64,
        file_path: String,
        commits: Result<Vec<CommitSummary>, String>,
    },
    HealthAuditLoaded {
        repo_gen: u64,
        health_gen: u64,
        issues: Vec<HealthIssue>,
    },
    PointerLogsLoaded {
        repo_gen: u64,
        pointer_logs_gen: u64,
        logs: HashMap<String, Vec<String>>,
    },
    Clone {
        clone_run_id: u64,
        event: CloneEvent,
    },
    RepoInitialized(Result<PathBuf, String>),
    WatcherTriggered {
        repo_gen: u64,
    },
    OperationFinished {
        repo_gen: u64,
        clear_composer: Option<ComposerKind>,
        outcome: MutationOutcome,
    },
    BranchesAndWorktreesLoaded {
        repo_gen: u64,
        focus_gen: u64,
        target: FocusTarget,
        branches: Vec<BranchInfo>,
        worktrees: Vec<WorktreeInfo>,
        op_state: RepoOpState,
    },
    RootWorktreesLoaded {
        repo_gen: u64,
        worktrees: Vec<WorktreeInfo>,
    },
    WorktreeAdded {
        repo_gen: u64,
        open_after_create: bool,
        open_in_new_tab: bool,
        result: Result<AddWorktreeResult, String>,
    },
    WorktreeDiagnosticsLoaded {
        repo_gen: u64,
        worktree_status_gen: u64,
        disk: HashMap<PathBuf, WorktreeDiskReport>,
        safety: HashMap<PathBuf, WorktreeSafetyReport>,
        branch_health: HashMap<PathBuf, WorktreeBranchHealth>,
    },
    ConflictFilesLoaded {
        repo_gen: u64,
        focus_gen: u64,
        target: FocusTarget,
        unmerged: Vec<UnmergedFile>,
        active_op: ActiveGitOp,
    },
    ConflictDetailLoaded {
        repo_gen: u64,
        conflict_gen: u64,
        path: String,
        blobs: Option<ThreeWayBlobs>,
        segments: Vec<ConflictSegment>,
        uses_crlf: bool,
    },
    WorktreeStatusesLoaded {
        repo_gen: u64,
        worktree_status_gen: u64,
        badges: HashMap<PathBuf, WorktreeStatusBadge>,
    },
    RootWorktreeStatusesLoaded {
        repo_gen: u64,
        badges: HashMap<PathBuf, WorktreeStatusBadge>,
    },
    CascadePreflightLoaded {
        repo_gen: u64,
        cascade_gen: u64,
        preflight: CascadePreflight,
    },
    CascadeStepCompleted {
        repo_gen: u64,
        cascade_gen: u64,
        outcome: CascadeStepOutcome,
    },
    CascadeFinished {
        repo_gen: u64,
        cascade_gen: u64,
        outcomes: Vec<CascadeStepOutcome>,
        dry_run: bool,
    },
    ReleaseMatrixLoaded {
        repo_gen: u64,
        matrix_gen: u64,
        rows: Vec<SubmoduleReleaseRow>,
    },
    PointerRefDiffLoaded {
        repo_gen: u64,
        pointer_diff_gen: u64,
        diffs: Result<Vec<PointerRefDiff>, String>,
    },
    FleetSearchFinished {
        repo_gen: u64,
        search_gen: u64,
        result: SearchResult,
    },
    FleetSnapshotsLoaded {
        repo_gen: u64,
        snapshots: Vec<FleetSnapshot>,
    },
    FleetSnapshotDiffLoaded {
        repo_gen: u64,
        diff: FleetSnapshotDiff,
    },
    PreFlightGateLoaded {
        repo_gen: u64,
        matrix_gen: u64,
        report: PreFlightGateReport,
    },
    PrSummaryLoaded {
        repo_gen: u64,
        result: Result<String, String>,
    },
    RebasePlanLoaded {
        repo_gen: u64,
        result: Result<InteractiveRebasePlan, String>,
    },
    InteractiveRebaseFinished {
        repo_gen: u64,
        outcome: Result<RebaseExecOutcome, String>,
        stacked_branches: Vec<String>,
    },
    StackedPushFinished {
        repo_gen: u64,
        results: Vec<(String, Result<(), String>)>,
    },
    BisectStatusLoaded {
        repo_gen: u64,
        target: FocusTarget,
        status: BisectStatus,
    },
    BisectStepFinished {
        repo_gen: u64,
        target: FocusTarget,
        result: Result<BisectStatus, String>,
        action_label: String,
    },
    CommitSignaturesLoaded {
        repo_gen: u64,
        infos: Vec<CommitSignatureInfo>,
    },
    DetailsExtrasLoaded {
        repo_gen: u64,
        target: FocusTarget,
        hooks: Option<HooksInventory>,
        sparse: Option<SparseCheckoutStatus>,
        tree_dirs: Vec<String>,
        partial_clone: Option<PartialCloneInfo>,
        lfs: Option<GitLfsInfo>,
    },
}

struct SessionEvent {
    session_id: u64,
    event: AppEvent,
}

#[derive(Clone)]
struct SessionTx {
    session_id: u64,
    tx: Sender<SessionEvent>,
}

impl SessionTx {
    fn send(&self, event: AppEvent) -> Result<(), ()> {
        self.tx
            .send(SessionEvent {
                session_id: self.session_id,
                event,
            })
            .map_err(|_| ())
    }
}

struct WorkspaceSession {
    session_id: u64,
    repo_path: Option<PathBuf>,
    pending_repo_path: Option<PathBuf>,
    pending_diff_file: Option<String>,
    snapshot: Option<RepoSnapshot>,
    loading_repo: bool,
    loading_file_diff: bool,
    loading_stash_diff: bool,
    loading_pointer_logs: bool,
    loading_root_worktrees: bool,
    loading_worktree_statuses: bool,
    repo_gen: u64,
    watcher_gen: u64,
    focus_gen: u64,
    file_diff_gen: u64,
    head_msg_gen: u64,
    stash_diff_gen: u64,
    history_gen: u64,
    commit_detail_gen: u64,
    reflog_gen: u64,
    blame_gen: u64,
    compare_gen: u64,
    health_gen: u64,
    pointer_logs_gen: u64,
    conflict_gen: u64,
    worktree_status_gen: u64,
    cascade_gen: u64,
    matrix_gen: u64,
    pointer_diff_gen: u64,
    search_gen: u64,
    focus: FocusTarget,
    active_tab: WorkspaceTab,
    tree_state: TreeViewState,
    foreach_state: ForeachUiState,
    diff_state: DiffUiState,
    stash_state: StashUiState,
    history_state: HistoryUiState,
    blame_state: BlameDrawerState,
    health_state: HealthUiState,
    pointer_sync_state: PointerSyncState,
    search_state: SearchUiState,
    branches_state: BranchesWorktreesUiState,
    root_worktrees: Vec<WorktreeInfo>,
    root_worktree_badges: HashMap<PathBuf, WorktreeStatusBadge>,
    focused_branches: Vec<String>,
    focused_remotes: Vec<RemoteInfo>,
    focused_tags: Vec<TagInfo>,
    details_extras: DetailsExtrasState,
    last_run: Option<ForeachRunState>,
    last_pipeline: Option<PipelineRunState>,
    active_run_is_pipeline: bool,
    run_is_automated_bisect: bool,
    cancel_flag: Option<Arc<AtomicBool>>,
    cascade_running: bool,
    cascade_cancel_flag: Option<Arc<AtomicBool>>,
    search_cancel_flag: Option<Arc<AtomicBool>>,
    watcher: Option<RepoWatcher>,
    pending_mutations: usize,
}

impl WorkspaceSession {
    fn new_empty(session_id: u64, default_shell: ShellMode, default_concurrency: usize) -> Self {
        let foreach_state = ForeachUiState::new(default_shell, default_concurrency);
        Self {
            session_id,
            repo_path: None,
            pending_repo_path: None,
            pending_diff_file: None,
            snapshot: None,
            loading_repo: false,
            loading_file_diff: false,
            loading_stash_diff: false,
            loading_pointer_logs: false,
            loading_root_worktrees: false,
            loading_worktree_statuses: false,
            repo_gen: 0,
            watcher_gen: 0,
            focus_gen: 0,
            file_diff_gen: 0,
            head_msg_gen: 0,
            stash_diff_gen: 0,
            history_gen: 0,
            commit_detail_gen: 0,
            reflog_gen: 0,
            blame_gen: 0,
            compare_gen: 0,
            health_gen: 0,
            pointer_logs_gen: 0,
            conflict_gen: 0,
            worktree_status_gen: 0,
            cascade_gen: 0,
            matrix_gen: 0,
            pointer_diff_gen: 0,
            search_gen: 0,
            focus: FocusTarget::Root,
            active_tab: WorkspaceTab::ForeachOutput,
            tree_state: TreeViewState::default(),
            foreach_state,
            diff_state: DiffUiState::default(),
            stash_state: StashUiState::default(),
            history_state: HistoryUiState::default(),
            blame_state: BlameDrawerState::default(),
            health_state: HealthUiState::default(),
            pointer_sync_state: PointerSyncState::default(),
            search_state: SearchUiState::default(),
            branches_state: BranchesWorktreesUiState::default(),
            root_worktrees: Vec::new(),
            root_worktree_badges: HashMap::new(),
            focused_branches: Vec::new(),
            focused_remotes: Vec::new(),
            focused_tags: Vec::new(),
            details_extras: DetailsExtrasState::default(),
            last_run: None,
            last_pipeline: None,
            active_run_is_pipeline: false,
            run_is_automated_bisect: false,
            cancel_flag: None,
            cascade_running: false,
            cascade_cancel_flag: None,
            search_cancel_flag: None,
            watcher: None,
            pending_mutations: 0,
        }
    }

    fn cancel_background_tasks(&mut self) {
        if let Some(flag) = self.cancel_flag.take() {
            flag.store(true, Ordering::Relaxed);
        }
        if let Some(flag) = self.cascade_cancel_flag.take() {
            flag.store(true, Ordering::Relaxed);
        }
        if let Some(flag) = self.search_cancel_flag.take() {
            flag.store(true, Ordering::Relaxed);
        }
        self.cascade_running = false;
        self.watcher = None;
    }
}

enum TabSlot {
    Active(u64),
    Background(Box<WorkspaceSession>),
}

impl TabSlot {
    fn session_id(&self) -> u64 {
        match self {
            TabSlot::Active(id) => *id,
            TabSlot::Background(s) => s.session_id,
        }
    }
}

pub struct SubFlowApp {
    config: AppConfig,
    active_session_id: u64,
    next_session_id: u64,
    tabs: Vec<TabSlot>,
    active_tab_idx: usize,
    restoring_tabs: bool,
    repo_path: Option<PathBuf>,
    pending_repo_path: Option<PathBuf>,
    pending_diff_file: Option<String>,
    snapshot: Option<RepoSnapshot>,
    loading_repo: bool,
    loading_file_diff: bool,
    loading_stash_diff: bool,
    loading_pointer_logs: bool,
    loading_root_worktrees: bool,
    loading_worktree_statuses: bool,
    pending_doc_selected_lines: Option<Vec<usize>>,
    pending_doc_cascade_dry_run: bool,
    pending_launch_intent: Option<LaunchIntent>,

    // Monotonic generation counters to drop stale async results
    repo_gen: u64,
    watcher_gen: u64,
    focus_gen: u64,
    file_diff_gen: u64,
    head_msg_gen: u64,
    stash_diff_gen: u64,
    history_gen: u64,
    commit_detail_gen: u64,
    reflog_gen: u64,
    blame_gen: u64,
    compare_gen: u64,
    health_gen: u64,
    pointer_logs_gen: u64,
    conflict_gen: u64,
    worktree_status_gen: u64,
    cascade_gen: u64,
    matrix_gen: u64,
    pointer_diff_gen: u64,
    search_gen: u64,
    clone_run_id: u64,

    focus: FocusTarget,
    active_tab: WorkspaceTab,
    tree_state: TreeViewState,
    foreach_state: ForeachUiState,
    diff_state: DiffUiState,
    stash_state: StashUiState,
    history_state: HistoryUiState,
    blame_state: BlameDrawerState,
    health_state: HealthUiState,
    pointer_sync_state: PointerSyncState,
    search_state: SearchUiState,
    branches_state: BranchesWorktreesUiState,
    worktree_modals: WorktreeModalsState,
    rebase_modal: RebaseModalState,
    root_worktrees: Vec<WorktreeInfo>,
    root_worktree_badges: HashMap<PathBuf, WorktreeStatusBadge>,
    palette_state: CommandPaletteState,
    clone_modal: CloneModalState,
    init_modal: InitRepoModalState,
    clone_cancel_flag: Option<Arc<AtomicBool>>,
    clone_auto_open: bool,
    modals: ModalsState,

    focused_branches: Vec<String>,
    focused_remotes: Vec<RemoteInfo>,
    focused_tags: Vec<TagInfo>,
    details_extras: DetailsExtrasState,
    last_run: Option<ForeachRunState>,
    last_pipeline: Option<PipelineRunState>,
    active_run_is_pipeline: bool,
    run_is_automated_bisect: bool,
    cancel_flag: Option<Arc<AtomicBool>>,
    cascade_running: bool,
    cascade_cancel_flag: Option<Arc<AtomicBool>>,
    search_cancel_flag: Option<Arc<AtomicBool>>,
    next_run_id: u64,

    watcher: Option<RepoWatcher>,
    pending_mutations: usize,

    toast: Option<(String, bool, Instant)>,
    brand_icon: Option<egui::TextureHandle>,
    last_window_title: String,

    event_tx: SessionTx,
    event_rx: Receiver<SessionEvent>,
}

impl SubFlowApp {
    pub fn new(cc: &eframe::CreationContext<'_>, initial_repo: Option<PathBuf>) -> Self {
        Self::new_with_intent(
            cc,
            LaunchIntent {
                repo_path: initial_repo,
                ..Default::default()
            },
        )
    }

    pub fn new_with_intent(cc: &eframe::CreationContext<'_>, intent: LaunchIntent) -> Self {
        let config = AppConfig::load();
        let mut app = Self::new_with_ctx(&cc.egui_ctx, intent.repo_path.clone(), config, true);
        app.apply_launch_intent_immediate(&intent);
        if intent.diff_file.is_some() || intent.open_conflicts || intent.open_worktrees {
            app.pending_launch_intent = Some(intent);
        }
        app
    }

    fn apply_launch_intent_immediate(&mut self, intent: &LaunchIntent) {
        if intent.open_conflicts {
            self.active_tab = WorkspaceTab::ChangesDiff;
            self.diff_state.sub_view = ChangesSubView::Conflicts;
            return;
        }
        if intent.open_worktrees {
            self.active_tab = WorkspaceTab::Branches;
            self.branches_state.sub_view = BranchesSubView::Worktrees;
            return;
        }
        if intent.diff_file.is_some() {
            self.active_tab = WorkspaceTab::ChangesDiff;
            self.diff_state.sub_view = ChangesSubView::WorkingTree;
            return;
        }
        if let Some(tab) = intent.initial_tab {
            self.active_tab = tab;
        }
    }

    pub fn new_ephemeral(
        cc: &eframe::CreationContext<'_>,
        initial_repo: Option<PathBuf>,
        config: AppConfig,
    ) -> Self {
        Self::new_headless_ephemeral(&cc.egui_ctx, initial_repo, config)
    }

    pub fn new_headless_ephemeral(
        ctx: &egui::Context,
        initial_repo: Option<PathBuf>,
        mut config: AppConfig,
    ) -> Self {
        config.ephemeral = true;
        config.live_watch_enabled = false;
        Self::new_with_ctx(ctx, initial_repo, config, false)
    }

    fn new_with_ctx(
        ctx: &egui::Context,
        initial_repo: Option<PathBuf>,
        config: AppConfig,
        auto_open_recent: bool,
    ) -> Self {
        theme::install_fonts(ctx);
        theme::apply_theme(ctx, config.theme_mode, config.ui_zoom);

        let brand_icon = eframe::icon_data::from_png_bytes(APP_ICON_PNG)
            .ok()
            .map(|icon| {
                let color_image = egui::ColorImage::from_rgba_unmultiplied(
                    [icon.width as usize, icon.height as usize],
                    &icon.rgba,
                );
                ctx.load_texture(
                    "subflow_brand_icon",
                    color_image,
                    egui::TextureOptions::LINEAR,
                )
            });

        let (raw_tx, event_rx) = mpsc::channel();
        let event_tx = SessionTx {
            session_id: 1,
            tx: raw_tx,
        };
        let foreach_state = ForeachUiState::new(config.default_shell, config.default_concurrency);

        let mut app = Self {
            config,
            active_session_id: 1,
            next_session_id: 2,
            tabs: vec![TabSlot::Active(1)],
            active_tab_idx: 0,
            restoring_tabs: false,
            repo_path: None,
            pending_repo_path: None,
            pending_diff_file: None,
            snapshot: None,
            loading_repo: false,
            loading_file_diff: false,
            loading_stash_diff: false,
            loading_pointer_logs: false,
            loading_root_worktrees: false,
            loading_worktree_statuses: false,
            pending_doc_selected_lines: None,
            pending_doc_cascade_dry_run: false,
            pending_launch_intent: None,
            repo_gen: 0,
            watcher_gen: 0,
            focus_gen: 0,
            file_diff_gen: 0,
            head_msg_gen: 0,
            stash_diff_gen: 0,
            history_gen: 0,
            commit_detail_gen: 0,
            reflog_gen: 0,
            blame_gen: 0,
            compare_gen: 0,
            health_gen: 0,
            pointer_logs_gen: 0,
            conflict_gen: 0,
            worktree_status_gen: 0,
            cascade_gen: 0,
            matrix_gen: 0,
            pointer_diff_gen: 0,
            search_gen: 0,
            clone_run_id: 0,
            focus: FocusTarget::Root,
            active_tab: WorkspaceTab::ForeachOutput,
            tree_state: TreeViewState::default(),
            foreach_state,
            diff_state: DiffUiState::default(),
            stash_state: StashUiState::default(),
            history_state: HistoryUiState::default(),
            blame_state: BlameDrawerState::default(),
            health_state: HealthUiState::default(),
            pointer_sync_state: PointerSyncState::default(),
            search_state: SearchUiState::default(),
            branches_state: BranchesWorktreesUiState::default(),
            worktree_modals: WorktreeModalsState::default(),
            rebase_modal: RebaseModalState::default(),
            root_worktrees: Vec::new(),
            root_worktree_badges: HashMap::new(),
            palette_state: CommandPaletteState::default(),
            clone_modal: CloneModalState::default(),
            init_modal: InitRepoModalState::default(),
            clone_cancel_flag: None,
            clone_auto_open: true,
            modals: ModalsState::default(),
            focused_branches: Vec::new(),
            focused_remotes: Vec::new(),
            focused_tags: Vec::new(),
            details_extras: DetailsExtrasState::default(),
            last_run: None,
            last_pipeline: None,
            active_run_is_pipeline: false,
            run_is_automated_bisect: false,
            cancel_flag: None,
            cascade_running: false,
            cascade_cancel_flag: None,
            search_cancel_flag: None,
            next_run_id: 1,
            watcher: None,
            pending_mutations: 0,
            toast: None,
            brand_icon,
            last_window_title: String::new(),
            event_tx,
            event_rx,
        };

        if auto_open_recent && initial_repo.is_none() && !app.config.open_tabs.is_empty() {
            let saved_tabs: Vec<PathBuf> = app
                .config
                .open_tabs
                .iter()
                .filter(|p| p.exists())
                .cloned()
                .collect();
            let desired_active = app.config.active_tab_index;
            if let Some((first, rest)) = saved_tabs.split_first() {
                app.restoring_tabs = true;
                app.open_repo(ctx.clone(), first.clone());
                for extra in rest {
                    app.open_repo_in_new_tab(ctx.clone(), extra.clone());
                }
                if desired_active < app.tabs.len() {
                    app.swap_active_tab_raw(desired_active);
                }
                app.restoring_tabs = false;
                app.persist_open_tabs();
            }
        } else {
            let auto_open = if auto_open_recent {
                initial_repo.or_else(|| app.config.recent_repos.first().cloned())
            } else {
                initial_repo
            };
            if let Some(path) = auto_open
                && path.exists()
            {
                app.open_repo(ctx.clone(), path);
            }
        }

        app
    }

    fn swap_with_session(&mut self, slot: &mut WorkspaceSession) {
        std::mem::swap(&mut self.active_session_id, &mut slot.session_id);
        std::mem::swap(&mut self.repo_path, &mut slot.repo_path);
        std::mem::swap(&mut self.pending_repo_path, &mut slot.pending_repo_path);
        std::mem::swap(&mut self.pending_diff_file, &mut slot.pending_diff_file);
        std::mem::swap(&mut self.snapshot, &mut slot.snapshot);
        std::mem::swap(&mut self.loading_repo, &mut slot.loading_repo);
        std::mem::swap(&mut self.loading_file_diff, &mut slot.loading_file_diff);
        std::mem::swap(&mut self.loading_stash_diff, &mut slot.loading_stash_diff);
        std::mem::swap(
            &mut self.loading_pointer_logs,
            &mut slot.loading_pointer_logs,
        );
        std::mem::swap(
            &mut self.loading_root_worktrees,
            &mut slot.loading_root_worktrees,
        );
        std::mem::swap(
            &mut self.loading_worktree_statuses,
            &mut slot.loading_worktree_statuses,
        );
        std::mem::swap(&mut self.repo_gen, &mut slot.repo_gen);
        std::mem::swap(&mut self.watcher_gen, &mut slot.watcher_gen);
        std::mem::swap(&mut self.focus_gen, &mut slot.focus_gen);
        std::mem::swap(&mut self.file_diff_gen, &mut slot.file_diff_gen);
        std::mem::swap(&mut self.head_msg_gen, &mut slot.head_msg_gen);
        std::mem::swap(&mut self.stash_diff_gen, &mut slot.stash_diff_gen);
        std::mem::swap(&mut self.history_gen, &mut slot.history_gen);
        std::mem::swap(&mut self.commit_detail_gen, &mut slot.commit_detail_gen);
        std::mem::swap(&mut self.reflog_gen, &mut slot.reflog_gen);
        std::mem::swap(&mut self.blame_gen, &mut slot.blame_gen);
        std::mem::swap(&mut self.compare_gen, &mut slot.compare_gen);
        std::mem::swap(&mut self.health_gen, &mut slot.health_gen);
        std::mem::swap(&mut self.pointer_logs_gen, &mut slot.pointer_logs_gen);
        std::mem::swap(&mut self.conflict_gen, &mut slot.conflict_gen);
        std::mem::swap(&mut self.worktree_status_gen, &mut slot.worktree_status_gen);
        std::mem::swap(&mut self.cascade_gen, &mut slot.cascade_gen);
        std::mem::swap(&mut self.matrix_gen, &mut slot.matrix_gen);
        std::mem::swap(&mut self.pointer_diff_gen, &mut slot.pointer_diff_gen);
        std::mem::swap(&mut self.search_gen, &mut slot.search_gen);
        std::mem::swap(&mut self.focus, &mut slot.focus);
        std::mem::swap(&mut self.active_tab, &mut slot.active_tab);
        std::mem::swap(&mut self.tree_state, &mut slot.tree_state);
        std::mem::swap(&mut self.foreach_state, &mut slot.foreach_state);
        std::mem::swap(&mut self.diff_state, &mut slot.diff_state);
        std::mem::swap(&mut self.stash_state, &mut slot.stash_state);
        std::mem::swap(&mut self.history_state, &mut slot.history_state);
        std::mem::swap(&mut self.blame_state, &mut slot.blame_state);
        std::mem::swap(&mut self.health_state, &mut slot.health_state);
        std::mem::swap(&mut self.pointer_sync_state, &mut slot.pointer_sync_state);
        std::mem::swap(&mut self.search_state, &mut slot.search_state);
        std::mem::swap(&mut self.branches_state, &mut slot.branches_state);
        std::mem::swap(&mut self.root_worktrees, &mut slot.root_worktrees);
        std::mem::swap(
            &mut self.root_worktree_badges,
            &mut slot.root_worktree_badges,
        );
        std::mem::swap(&mut self.focused_branches, &mut slot.focused_branches);
        std::mem::swap(&mut self.focused_remotes, &mut slot.focused_remotes);
        std::mem::swap(&mut self.focused_tags, &mut slot.focused_tags);
        std::mem::swap(&mut self.details_extras, &mut slot.details_extras);
        std::mem::swap(&mut self.last_run, &mut slot.last_run);
        std::mem::swap(&mut self.last_pipeline, &mut slot.last_pipeline);
        std::mem::swap(
            &mut self.active_run_is_pipeline,
            &mut slot.active_run_is_pipeline,
        );
        std::mem::swap(
            &mut self.run_is_automated_bisect,
            &mut slot.run_is_automated_bisect,
        );
        std::mem::swap(&mut self.cancel_flag, &mut slot.cancel_flag);
        std::mem::swap(&mut self.cascade_running, &mut slot.cascade_running);
        std::mem::swap(&mut self.cascade_cancel_flag, &mut slot.cascade_cancel_flag);
        std::mem::swap(&mut self.search_cancel_flag, &mut slot.search_cancel_flag);
        std::mem::swap(&mut self.watcher, &mut slot.watcher);
        std::mem::swap(&mut self.pending_mutations, &mut slot.pending_mutations);
        self.event_tx.session_id = self.active_session_id;
    }

    fn swap_active_tab_raw(&mut self, target_idx: usize) {
        if target_idx >= self.tabs.len() || target_idx == self.active_tab_idx {
            return;
        }
        let old_idx = self.active_tab_idx;
        let old_id = self.active_session_id;
        let target_slot = std::mem::replace(&mut self.tabs[target_idx], TabSlot::Active(0));
        let mut incoming = match target_slot {
            TabSlot::Background(sess) => sess,
            TabSlot::Active(_) => return,
        };
        let new_id = incoming.session_id;
        self.swap_with_session(&mut incoming);
        self.tabs[old_idx] = TabSlot::Background(incoming);
        self.tabs[target_idx] = TabSlot::Active(new_id);
        self.active_tab_idx = target_idx;
        let _ = old_id;
    }

    fn select_workspace_tab(&mut self, target_idx: usize) {
        if target_idx < self.tabs.len() && target_idx != self.active_tab_idx {
            self.swap_active_tab_raw(target_idx);
            self.persist_open_tabs();
        }
    }

    fn new_workspace_tab(&mut self) {
        let new_id = self.next_session_id;
        self.next_session_id = self.next_session_id.wrapping_add(1);
        let new_sess = Box::new(WorkspaceSession::new_empty(
            new_id,
            self.config.default_shell,
            self.config.default_concurrency,
        ));
        let new_idx = self.tabs.len();
        self.tabs.push(TabSlot::Background(new_sess));
        self.swap_active_tab_raw(new_idx);
        self.persist_open_tabs();
    }

    fn open_repo_in_new_tab(&mut self, ctx: Context, path: PathBuf) {
        let target_key = normalize_repo_key(&path);
        // If already open or loading in an existing tab, focus that tab instead of duplicating.
        for (idx, slot) in self.tabs.iter().enumerate() {
            let existing_path = match slot {
                TabSlot::Active(_) => self
                    .repo_path
                    .as_deref()
                    .or(self.pending_repo_path.as_deref()),
                TabSlot::Background(s) => s.repo_path.as_deref().or(s.pending_repo_path.as_deref()),
            };
            if existing_path.is_some_and(|p| normalize_repo_key(p) == target_key) {
                self.select_workspace_tab(idx);
                return;
            }
        }
        self.new_workspace_tab();
        self.open_repo(ctx, path);
    }

    fn close_workspace_tab(&mut self, idx: usize) {
        if self.tabs.len() <= 1 || idx >= self.tabs.len() {
            return;
        }
        if idx == self.active_tab_idx {
            let next_idx = if idx > 0 { idx - 1 } else { 1 };
            self.swap_active_tab_raw(next_idx);
        }
        if let TabSlot::Background(mut closed) = self.tabs.remove(idx) {
            closed.cancel_background_tasks();
        }
        if self.active_tab_idx > idx {
            self.active_tab_idx -= 1;
        }
        self.persist_open_tabs();
    }

    fn next_workspace_tab(&mut self) {
        if self.tabs.len() > 1 {
            let next = (self.active_tab_idx + 1) % self.tabs.len();
            self.select_workspace_tab(next);
        }
    }

    fn persist_open_tabs(&mut self) {
        if self.config.ephemeral || self.restoring_tabs {
            return;
        }
        let mut paths = Vec::new();
        let mut active_pos = 0usize;
        for (idx, slot) in self.tabs.iter().enumerate() {
            let p_opt = match slot {
                TabSlot::Active(_) => self.repo_path.as_ref().or(self.pending_repo_path.as_ref()),
                TabSlot::Background(s) => s.repo_path.as_ref().or(s.pending_repo_path.as_ref()),
            };
            if let Some(p) = p_opt {
                if idx == self.active_tab_idx {
                    active_pos = paths.len();
                }
                paths.push(p.clone());
            }
        }
        self.config.set_open_tabs(paths, active_pos);
    }

    fn build_tab_summaries(&self) -> Vec<WorkspaceTabSummary> {
        self.tabs
            .iter()
            .enumerate()
            .map(|(idx, slot)| match slot {
                TabSlot::Active(id) => {
                    let is_linked = self
                        .root_worktrees
                        .iter()
                        .find(|w| w.is_current)
                        .is_some_and(|w| !w.is_main);
                    let is_dirty = self.snapshot.as_ref().is_some_and(|s| {
                        s.staged_count > 0
                            || s.unstaged_count > 0
                            || s.untracked_count > 0
                            || s.flat_submodules.iter().any(|sm| sm.is_dirty())
                    });
                    let title = self
                        .snapshot
                        .as_ref()
                        .map(|s| s.repo_name.clone())
                        .or_else(|| {
                            self.repo_path
                                .as_ref()
                                .and_then(|p| p.file_name())
                                .map(|n| n.to_string_lossy().into_owned())
                        })
                        .unwrap_or_else(|| "New Tab".into());
                    let path_tooltip = self
                        .repo_path
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "Welcome — Open a Git repository".into());
                    WorkspaceTabSummary {
                        session_id: *id,
                        title,
                        path_tooltip,
                        is_linked_worktree: is_linked,
                        is_dirty,
                        is_active: idx == self.active_tab_idx,
                    }
                }
                TabSlot::Background(sess) => {
                    let is_linked = sess
                        .root_worktrees
                        .iter()
                        .find(|w| w.is_current)
                        .is_some_and(|w| !w.is_main);
                    let is_dirty = sess.snapshot.as_ref().is_some_and(|s| {
                        s.staged_count > 0
                            || s.unstaged_count > 0
                            || s.untracked_count > 0
                            || s.flat_submodules.iter().any(|sm| sm.is_dirty())
                    });
                    let title = sess
                        .snapshot
                        .as_ref()
                        .map(|s| s.repo_name.clone())
                        .or_else(|| {
                            sess.repo_path
                                .as_ref()
                                .and_then(|p| p.file_name())
                                .map(|n| n.to_string_lossy().into_owned())
                        })
                        .unwrap_or_else(|| "New Tab".into());
                    let path_tooltip = sess
                        .repo_path
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "Welcome — Open a Git repository".into());
                    WorkspaceTabSummary {
                        session_id: sess.session_id,
                        title,
                        path_tooltip,
                        is_linked_worktree: is_linked,
                        is_dirty,
                        is_active: false,
                    }
                }
            })
            .collect()
    }

    pub fn has_snapshot(&self) -> bool {
        self.snapshot.is_some()
    }

    pub fn is_busy(&self) -> bool {
        self.loading_repo
            || self.pending_mutations > 0
            || self.cascade_running
            || self.diff_state.loading
            || self.diff_state.conflict.loading
            || self.loading_file_diff
            || self.stash_state.loading
            || self.loading_stash_diff
            || self.history_state.loading_list
            || self.history_state.loading_detail
            || self.history_state.loading_reflog
            || self.history_state.compare.loading
            || self.pointer_sync_state.cascade_loading_plan
            || self.pointer_sync_state.cascade_running
            || self.pointer_sync_state.matrix_loading
            || self.pointer_sync_state.pointer_diff_loading
            || self.loading_pointer_logs
            || self.health_state.scanning
            || self.branches_state.loading_branches
            || self.branches_state.loading_worktrees
            || self.loading_worktree_statuses
            || self.loading_root_worktrees
            || self.search_state.running
            || self.blame_state.loading
            || self.is_any_run_active()
    }

    fn set_toast(&mut self, msg: impl Into<String>, is_error: bool) {
        self.toast = Some((msg.into(), is_error, Instant::now()));
    }

    fn is_any_run_active(&self) -> bool {
        self.last_run.as_ref().is_some_and(|r| r.is_running())
            || self.last_pipeline.as_ref().is_some_and(|p| p.is_running())
    }

    fn any_modal_open(&self) -> bool {
        self.modals.any_open()
            || self.worktree_modals.any_open()
            || self.rebase_modal.open
            || self.blame_state.open
            || self.clone_modal.open
            || self.init_modal.open
            || self.diff_state.composer_open
            || self.history_state.compare.pr_summary_open
    }

    fn sync_watcher_pause(&self) {
        if let Some(w) = &self.watcher {
            let should_pause = !self.config.live_watch_enabled
                || self.is_any_run_active()
                || self.cascade_running
                || self.pending_mutations > 0
                || self.loading_repo;
            w.set_paused(should_pause);
        }
    }

    fn ensure_watcher(&mut self, ctx: Context, root: PathBuf) {
        if self.config.ephemeral || !self.config.live_watch_enabled {
            self.watcher = None;
            return;
        }
        if self
            .watcher
            .as_ref()
            .is_some_and(|w| normalize_repo_key(w.watched_root()) == normalize_repo_key(&root))
        {
            self.sync_watcher_pause();
            return;
        }
        self.watcher = None;
        self.watcher_gen = self.watcher_gen.wrapping_add(1);
        let tx = self.event_tx.clone();
        let watcher_gen = self.watcher_gen;
        match RepoWatcher::start(root, move || {
            let _ = tx.send(AppEvent::WatcherTriggered {
                repo_gen: watcher_gen,
            });
            ctx.request_repaint();
        }) {
            Ok(w) => {
                self.watcher = Some(w);
                self.sync_watcher_pause();
            }
            Err(e) => {
                self.set_toast(format!("Live watcher unavailable: {e}"), true);
            }
        }
    }

    fn open_repo(&mut self, ctx: Context, path: PathBuf) {
        self.loading_repo = true;
        self.pending_repo_path = Some(path.clone());
        self.loading_file_diff = false;
        self.loading_stash_diff = false;
        self.loading_pointer_logs = false;
        self.loading_root_worktrees = false;
        self.loading_worktree_statuses = false;
        self.pending_doc_selected_lines = None;
        self.pending_doc_cascade_dry_run = false;
        self.repo_gen = self.repo_gen.wrapping_add(1);
        let repo_gen = self.repo_gen;
        self.sync_watcher_pause();
        let tx = self.event_tx.clone();

        thread::spawn(move || {
            let res = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                discover_repo(&path)
            })) {
                Ok(r) => r.map_err(|e| e.to_string()),
                Err(_) => Err("Internal panic while discovering repository.".into()),
            };
            let _ = tx.send(AppEvent::RepoLoaded {
                repo_gen,
                result: res,
            });
            ctx.request_repaint();
        });
    }

    fn reset_state_for_repo_switch(&mut self) {
        if let Some(flag) = self.cancel_flag.take() {
            flag.store(true, Ordering::Relaxed);
        }
        if let Some(flag) = self.cascade_cancel_flag.take() {
            flag.store(true, Ordering::Relaxed);
        }
        if let Some(flag) = self.search_cancel_flag.take() {
            flag.store(true, Ordering::Relaxed);
        }
        self.cascade_running = false;
        self.loading_file_diff = false;
        self.loading_stash_diff = false;
        self.loading_pointer_logs = false;
        self.loading_root_worktrees = false;
        self.loading_worktree_statuses = false;
        self.pending_doc_selected_lines = None;
        self.pending_doc_cascade_dry_run = false;
        self.focus = FocusTarget::Root;
        self.tree_state = TreeViewState::default();
        self.diff_state = DiffUiState::default();
        self.stash_state = StashUiState::default();
        self.history_state = HistoryUiState::default();
        self.blame_state.reset();
        self.health_state = HealthUiState::default();
        self.pointer_sync_state = PointerSyncState::default();
        self.search_state = SearchUiState::default();
        self.branches_state = BranchesWorktreesUiState::default();
        self.worktree_modals.close_all();
        self.rebase_modal.close();
        self.root_worktrees.clear();
        self.root_worktree_badges.clear();
        self.focused_branches.clear();
        self.focused_remotes.clear();
        self.focused_tags.clear();
        self.details_extras.reset();
        self.last_run = None;
        self.last_pipeline = None;
        self.active_run_is_pipeline = false;
        self.run_is_automated_bisect = false;
        self.pending_diff_file = None;
        self.modals = ModalsState::default();
        self.focus_gen = self.focus_gen.wrapping_add(1);
        self.file_diff_gen = self.file_diff_gen.wrapping_add(1);
        self.head_msg_gen = self.head_msg_gen.wrapping_add(1);
        self.stash_diff_gen = self.stash_diff_gen.wrapping_add(1);
        self.history_gen = self.history_gen.wrapping_add(1);
        self.commit_detail_gen = self.commit_detail_gen.wrapping_add(1);
        self.reflog_gen = self.reflog_gen.wrapping_add(1);
        self.blame_gen = self.blame_gen.wrapping_add(1);
        self.compare_gen = self.compare_gen.wrapping_add(1);
        self.health_gen = self.health_gen.wrapping_add(1);
        self.pointer_logs_gen = self.pointer_logs_gen.wrapping_add(1);
        self.conflict_gen = self.conflict_gen.wrapping_add(1);
        self.worktree_status_gen = self.worktree_status_gen.wrapping_add(1);
        self.cascade_gen = self.cascade_gen.wrapping_add(1);
        self.matrix_gen = self.matrix_gen.wrapping_add(1);
        self.pointer_diff_gen = self.pointer_diff_gen.wrapping_add(1);
        self.search_gen = self.search_gen.wrapping_add(1);
    }

    fn refresh_repo(&mut self, ctx: Context) {
        if let Some(path) = self.repo_path.clone() {
            self.open_repo(ctx, path);
        }
    }

    fn focused_repo_path(&self) -> Option<PathBuf> {
        let snap = self.snapshot.as_ref()?;
        match &self.focus {
            FocusTarget::Root => Some(snap.root_path.clone()),
            FocusTarget::Submodule(id) => snap.find_submodule(id).map(|s| s.abs_path.clone()),
        }
    }

    /// Resolve the immediate parent repository path and relative submodule path inside that parent
    /// (works identically for direct and nested submodules).
    fn resolve_submodule_parent(snap: &RepoSnapshot, id: &str) -> Option<(PathBuf, String)> {
        let node = snap.find_submodule(id)?;
        let parent_dir = match &node.parent_id {
            Some(pid) => snap.find_submodule(pid)?.abs_path.clone(),
            None => snap.root_path.clone(),
        };
        let rel = node
            .abs_path
            .strip_prefix(&parent_dir)
            .ok()?
            .to_string_lossy()
            .replace('\\', "/");
        Some((parent_dir, rel))
    }

    fn focused_label(&self) -> (String, bool) {
        let Some(snap) = self.snapshot.as_ref() else {
            return (String::new(), false);
        };
        match &self.focus {
            FocusTarget::Root => (format!("{} (root)", snap.repo_name), false),
            FocusTarget::Submodule(id) => (id.clone(), true),
        }
    }

    fn is_focused_uninitialized(&self) -> bool {
        let Some(snap) = self.snapshot.as_ref() else {
            return false;
        };
        match &self.focus {
            FocusTarget::Root => false,
            FocusTarget::Submodule(id) => snap
                .find_submodule(id)
                .is_some_and(|n| n.state == InitState::Uninitialized),
        }
    }

    fn load_diff_for_focus(&mut self, ctx: Context) {
        let Some(path) = self.focused_repo_path() else {
            return;
        };
        let (label, is_sm) = self.focused_label();
        self.focus_gen = self.focus_gen.wrapping_add(1);
        self.file_diff_gen = self.file_diff_gen.wrapping_add(1);
        self.head_msg_gen = self.head_msg_gen.wrapping_add(1);
        self.stash_diff_gen = self.stash_diff_gen.wrapping_add(1);
        self.loading_file_diff = false;
        self.loading_stash_diff = false;
        self.pending_doc_selected_lines = None;
        self.focused_branches.clear();
        self.focused_remotes.clear();
        self.focused_tags.clear();
        self.details_extras.reset();

        if self.is_focused_uninitialized() {
            self.diff_state.reset_for_target(label, is_sm);
            self.diff_state.loading = false;
            self.stash_state.reset();
            self.stash_state.loading = false;
            return;
        }
        self.diff_state.reset_for_target(label, is_sm);
        self.stash_state.reset();

        let repo_gen = self.repo_gen;
        let focus_gen = self.focus_gen;
        let target = self.focus.clone();
        let tx = self.event_tx.clone();
        thread::spawn(move || {
            let changes = get_changes(&path).map_err(|e| e.to_string());
            let branches = list_branches(&path).unwrap_or_default();
            let stashes = list_stashes(&path).unwrap_or_default();
            let remotes = list_remotes(&path).unwrap_or_default();
            let tags = list_tags(&path).unwrap_or_default();
            let unmerged = list_unmerged_files(&path).unwrap_or_default();
            let active_op = detect_active_git_op(&path);
            let _ = tx.send(AppEvent::DiffChangesLoaded {
                repo_gen,
                focus_gen,
                target: target.clone(),
                changes,
                branches,
            });
            let _ = tx.send(AppEvent::StashesLoaded {
                repo_gen,
                focus_gen,
                target: target.clone(),
                entries: stashes,
            });
            let _ = tx.send(AppEvent::RepoMetaLoaded {
                repo_gen,
                focus_gen,
                target: target.clone(),
                remotes,
                tags,
            });
            let _ = tx.send(AppEvent::ConflictFilesLoaded {
                repo_gen,
                focus_gen,
                target,
                unmerged,
                active_op,
            });
            ctx.request_repaint();
        });
    }

    fn request_conflict_detail(&mut self, ctx: Context, path: String) {
        if self.is_focused_uninitialized() {
            return;
        }
        let Some(repo) = self.focused_repo_path() else {
            return;
        };
        let Some(file) = self
            .diff_state
            .conflict
            .unmerged_files
            .iter()
            .find(|f| f.path == path)
            .cloned()
        else {
            return;
        };
        self.conflict_gen = self.conflict_gen.wrapping_add(1);
        let repo_gen = self.repo_gen;
        let conflict_gen = self.conflict_gen;
        self.diff_state.conflict.selected_path = Some(path.clone());
        self.diff_state.conflict.choices.clear();
        self.diff_state.conflict.loading = true;
        let tx = self.event_tx.clone();
        thread::spawn(move || {
            let blobs = load_three_way_blobs(&repo, &file).ok();
            let (segments, uses_crlf) =
                if file.is_submodule || blobs.as_ref().is_some_and(|b| b.is_binary) {
                    (Vec::new(), false)
                } else {
                    let full = repo.join(&file.path);
                    match std::fs::read_to_string(&full) {
                        Ok(content) => parse_conflict_markers(&content),
                        Err(_) => (Vec::new(), false),
                    }
                };
            let _ = tx.send(AppEvent::ConflictDetailLoaded {
                repo_gen,
                conflict_gen,
                path,
                blobs,
                segments,
                uses_crlf,
            });
            ctx.request_repaint();
        });
    }

    fn request_stash_diff(&mut self, ctx: Context, reference: String) {
        if self.is_focused_uninitialized() {
            self.loading_stash_diff = false;
            return;
        }
        let Some(repo) = self.focused_repo_path() else {
            self.loading_stash_diff = false;
            return;
        };
        self.stash_diff_gen = self.stash_diff_gen.wrapping_add(1);
        let repo_gen = self.repo_gen;
        let stash_diff_gen = self.stash_diff_gen;
        self.stash_state.selected_ref = Some(reference.clone());
        self.loading_stash_diff = true;
        let tx = self.event_tx.clone();
        thread::spawn(move || {
            let diff = show_stash_diff(&repo, &reference)
                .unwrap_or_else(|e| format!("Failed to load stash diff: {e}"));
            let _ = tx.send(AppEvent::StashDiffLoaded {
                repo_gen,
                stash_diff_gen,
                reference,
                diff,
            });
            ctx.request_repaint();
        });
    }

    fn load_root_worktrees(&mut self, ctx: Context, root: PathBuf) {
        self.loading_root_worktrees = true;
        let repo_gen = self.repo_gen;
        let tx = self.event_tx.clone();
        thread::spawn(move || {
            let worktrees = list_worktrees(&root).unwrap_or_default();
            let _ = tx.send(AppEvent::RootWorktreesLoaded {
                repo_gen,
                worktrees: worktrees.clone(),
            });
            ctx.request_repaint();
            if worktrees.len() > 1 {
                let badges = enrich_worktree_statuses(&worktrees);
                let _ = tx.send(AppEvent::RootWorktreeStatusesLoaded { repo_gen, badges });
                ctx.request_repaint();
            }
        });
    }

    fn load_branches_and_worktrees_for_focus(&mut self, ctx: Context) {
        let Some(path) = self.focused_repo_path() else {
            return;
        };
        let (label, is_sm) = self.focused_label();
        self.worktree_status_gen = self.worktree_status_gen.wrapping_add(1);
        if self.is_focused_uninitialized() {
            self.branches_state.reset_for_target(label, is_sm);
            self.branches_state.loading_branches = false;
            self.branches_state.loading_worktrees = false;
            self.loading_worktree_statuses = false;
            return;
        }
        self.branches_state.reset_for_target(label, is_sm);
        self.loading_worktree_statuses = true;
        let repo_gen = self.repo_gen;
        let focus_gen = self.focus_gen;
        let worktree_status_gen = self.worktree_status_gen;
        let target = self.focus.clone();
        let tx = self.event_tx.clone();
        thread::spawn(move || {
            let branches = list_branches_detailed(&path).unwrap_or_default();
            let default_ref = resolve_default_branch_ref(&path).or_else(|| {
                branches
                    .iter()
                    .find(|b| b.name == "main" || b.name == "master")
                    .map(|b| b.name.clone())
            });
            let worktrees = list_worktrees(&path).unwrap_or_default();
            let op_state = detect_repo_op_state(&path);
            let _ = tx.send(AppEvent::BranchesAndWorktreesLoaded {
                repo_gen,
                focus_gen,
                target,
                branches,
                worktrees: worktrees.clone(),
                op_state,
            });
            ctx.request_repaint();
            if !worktrees.is_empty() {
                let badges = enrich_worktree_statuses(&worktrees);
                let _ = tx.send(AppEvent::WorktreeStatusesLoaded {
                    repo_gen,
                    worktree_status_gen,
                    badges,
                });
                ctx.request_repaint();

                // Async diagnostics: disk usage, unpushed submodule safety, and merged/gone branch health
                let mut disk = HashMap::new();
                let mut safety = HashMap::new();
                let mut branch_health = HashMap::new();
                for wt in &worktrees {
                    if wt.prunable || wt.is_bare {
                        continue;
                    }
                    let key = normalize_repo_key(&wt.path);
                    disk.insert(key.clone(), measure_worktree_disk_bytes(&wt.path));
                    if !wt.is_main {
                        safety.insert(key.clone(), audit_worktree_submodule_safety(&wt.path));
                        if let Some(br) = wt.branch.as_deref() {
                            let health = if let Some(dref) = default_ref.as_deref() {
                                detect_merged_or_gone_branch(&path, br, dref)
                            } else {
                                WorktreeBranchHealth::Active
                            };
                            branch_health.insert(key, health);
                        }
                    }
                }
                let _ = tx.send(AppEvent::WorktreeDiagnosticsLoaded {
                    repo_gen,
                    worktree_status_gen,
                    disk,
                    safety,
                    branch_health,
                });
                ctx.request_repaint();
            }
        });
    }

    fn open_add_worktree_modal(&mut self, preset_branch: Option<String>) {
        self.open_add_worktree_modal_with_stash(preset_branch, None);
    }

    fn open_add_worktree_modal_with_stash(
        &mut self,
        preset_branch: Option<String>,
        from_stash_ref: Option<String>,
    ) {
        let Some(repo_path) = self.focused_repo_path() else {
            return;
        };
        let repo_name = repo_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "repo".into());
        let parent_dir = repo_path
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let has_local_submodules = self.snapshot.as_ref().is_some_and(|s| {
            s.flat_submodules
                .iter()
                .any(|m| !m.url.is_empty() && is_local_path_url(&m.url))
        });
        let patterns = self.config.worktree_patterns_for(&repo_path);
        let setup_hook_preview = self
            .config
            .worktree_setup_hook_for(&repo_path)
            .filter(|h| h.enabled && !h.command.trim().is_empty())
            .map(|h| h.command.clone());

        let mut modal = AddWorktreeModal {
            open: true,
            repo_name: repo_name.clone(),
            parent_dir,
            allow_file_protocol: has_local_submodules,
            copy_patterns_text: patterns.join("\n"),
            setup_hook_preview,
            from_stash_ref,
            ..AddWorktreeModal::default()
        };
        if let Some(br) = preset_branch {
            modal.mode_kind = AddWorktreeModeKind::ExistingBranch;
            modal.folder_name = derive_worktree_folder_name(&repo_name, &br);
            modal.branch_name = br;
        }
        self.worktree_modals.add = modal;
    }

    fn load_history_for_focus(&mut self, ctx: Context, search: Option<String>) {
        let Some(path) = self.focused_repo_path() else {
            return;
        };
        let (label, _) = self.focused_label();
        self.history_gen = self.history_gen.wrapping_add(1);
        self.commit_detail_gen = self.commit_detail_gen.wrapping_add(1);

        if self.is_focused_uninitialized() {
            self.history_state.reset_for_target(label);
            self.history_state.loading_list = false;
            return;
        }

        let query = match search {
            Some(q) => {
                self.history_state.search = q.clone();
                q
            }
            None => self.history_state.search.clone(),
        };
        self.history_state.filter.message = query;
        self.history_state.filter.all_branches = self.history_state.all_branches;
        let filter = self.history_state.filter.clone();
        let sub_view = self.history_state.sub_view;
        self.history_state.reset_for_target(label);

        let repo_gen = self.repo_gen;
        let history_gen = self.history_gen;
        let target = self.focus.clone();
        let tx = self.event_tx.clone();
        let ctx_hist = ctx.clone();
        thread::spawn(move || {
            let graph_rows =
                get_commit_graph_history_filtered(&path, 150, &filter).map_err(|e| e.to_string());
            let _ = tx.send(AppEvent::HistoryLoaded {
                repo_gen,
                history_gen,
                target: target.clone(),
                graph_rows,
            });
            if let Ok(bisect_status) = get_bisect_status(&path) {
                let _ = tx.send(AppEvent::BisectStatusLoaded {
                    repo_gen,
                    target,
                    status: bisect_status,
                });
            }
            ctx_hist.request_repaint();
        });

        if sub_view == HistorySubView::Reflog {
            self.load_reflog_for_focus(ctx);
        }
    }

    fn load_reflog_for_focus(&mut self, ctx: Context) {
        if self.is_focused_uninitialized() {
            self.history_state.reflog.clear();
            self.history_state.loading_reflog = false;
            return;
        }
        let Some(path) = self.focused_repo_path() else {
            return;
        };
        self.reflog_gen = self.reflog_gen.wrapping_add(1);
        let repo_gen = self.repo_gen;
        let reflog_gen = self.reflog_gen;
        let target = self.focus.clone();
        self.history_state.loading_reflog = true;
        let tx = self.event_tx.clone();
        thread::spawn(move || {
            let entries = get_reflog(&path, 120).map_err(|e| e.to_string());
            let _ = tx.send(AppEvent::ReflogLoaded {
                repo_gen,
                reflog_gen,
                target,
                entries,
            });
            ctx.request_repaint();
        });
    }

    fn run_ref_compare(&mut self, ctx: Context) {
        if self.is_focused_uninitialized() {
            return;
        }
        let Some(path) = self.focused_repo_path() else {
            return;
        };
        let base_ref = self.history_state.compare.base_ref.trim().to_string();
        let head_ref = self.history_state.compare.head_ref.trim().to_string();
        if base_ref.is_empty() || head_ref.is_empty() {
            self.set_toast("Both Base and Head refs are required to compare.", true);
            return;
        }
        let three_dot = self.history_state.compare.three_dot;
        self.compare_gen = self.compare_gen.wrapping_add(1);
        let repo_gen = self.repo_gen;
        let compare_gen = self.compare_gen;
        self.history_state.compare.loading = true;
        self.history_state.compare.selected_file = None;
        let tx = self.event_tx.clone();
        thread::spawn(move || {
            let files = diff_files_between_refs(&path, &base_ref, &head_ref, three_dot)
                .map_err(|e| e.to_string());
            let diff_text = match diff_between_refs(&path, &base_ref, &head_ref, three_dot, None) {
                Ok(d) => d,
                Err(e) => format!("Failed to compute diff: {e}"),
            };
            let _ = tx.send(AppEvent::CompareFilesLoaded {
                repo_gen,
                compare_gen,
                files,
                diff_text,
            });
            ctx.request_repaint();
        });
    }

    fn request_compare_file_diff(&mut self, ctx: Context, file: Option<String>) {
        if self.is_focused_uninitialized() {
            return;
        }
        let Some(path) = self.focused_repo_path() else {
            return;
        };
        let base_ref = self.history_state.compare.base_ref.trim().to_string();
        let head_ref = self.history_state.compare.head_ref.trim().to_string();
        if base_ref.is_empty() || head_ref.is_empty() {
            return;
        }
        let three_dot = self.history_state.compare.three_dot;
        self.compare_gen = self.compare_gen.wrapping_add(1);
        let repo_gen = self.repo_gen;
        let compare_gen = self.compare_gen;
        self.history_state.compare.loading = true;
        let tx = self.event_tx.clone();
        thread::spawn(move || {
            let diff_text =
                match diff_between_refs(&path, &base_ref, &head_ref, three_dot, file.as_deref()) {
                    Ok(d) => d,
                    Err(e) => format!("Failed to load file diff: {e}"),
                };
            let _ = tx.send(AppEvent::CompareFileDiffLoaded {
                repo_gen,
                compare_gen,
                file,
                diff_text,
            });
            ctx.request_repaint();
        });
    }

    fn open_file_blame(&mut self, ctx: Context, file_path: String, mode: FileInspectMode) {
        if self.is_focused_uninitialized() {
            return;
        }
        self.blame_state.open = true;
        self.blame_state.file_path = file_path;
        self.blame_state.mode = mode;
        self.blame_state.blame_lines.clear();
        self.blame_state.file_commits.clear();
        self.load_blame_for_drawer(ctx);
    }

    fn load_blame_for_drawer(&mut self, ctx: Context) {
        let Some(repo) = self.focused_repo_path() else {
            return;
        };
        let file_path = self.blame_state.file_path.clone();
        if file_path.is_empty() {
            return;
        }
        self.blame_gen = self.blame_gen.wrapping_add(1);
        let repo_gen = self.repo_gen;
        let blame_gen = self.blame_gen;
        let mode = self.blame_state.mode;
        let ignore_ws = self.blame_state.ignore_whitespace;
        self.blame_state.loading = true;
        let tx = self.event_tx.clone();
        thread::spawn(move || {
            match mode {
                FileInspectMode::Blame => {
                    let lines = get_file_blame(&repo, &file_path, None, ignore_ws)
                        .map_err(|e| e.to_string());
                    let _ = tx.send(AppEvent::BlameLoaded {
                        repo_gen,
                        blame_gen,
                        file_path,
                        lines,
                    });
                }
                FileInspectMode::FileHistory => {
                    let commits =
                        get_file_history(&repo, &file_path, 150).map_err(|e| e.to_string());
                    let _ = tx.send(AppEvent::FileHistoryLoaded {
                        repo_gen,
                        blame_gen,
                        file_path,
                        commits,
                    });
                }
            }
            ctx.request_repaint();
        });
    }

    fn refresh_cascade_preflight(&mut self, ctx: Context) {
        let Some(snap) = self.snapshot.clone() else {
            return;
        };
        let selected = if self.tree_state.selected_ids.is_empty() {
            None
        } else {
            Some(self.tree_state.selected_ids.clone())
        };
        self.cascade_gen = self.cascade_gen.wrapping_add(1);
        let repo_gen = self.repo_gen;
        let cascade_gen = self.cascade_gen;
        self.pointer_sync_state.cascade_loading_plan = true;
        let tx = self.event_tx.clone();
        thread::spawn(move || {
            let preflight = build_cascade_plan(&snap, selected.as_ref());
            let _ = tx.send(AppEvent::CascadePreflightLoaded {
                repo_gen,
                cascade_gen,
                preflight,
            });
            ctx.request_repaint();
        });
    }

    fn run_bottom_up_cascade(&mut self, ctx: Context) {
        if self.cascade_running {
            self.set_toast("A bottom-up ship cascade is already running.", true);
            return;
        }
        let Some(preflight) = self.pointer_sync_state.cascade_preflight.clone() else {
            self.set_toast("Refresh the cascade plan before shipping.", true);
            return;
        };
        let opts = self.pointer_sync_state.cascade_options.clone();
        let blockers = preflight.blockers_for(opts.push_each);
        if !blockers.is_empty() {
            self.set_toast(
                format!("Resolve {} cascade blocker(s) first.", blockers.len()),
                true,
            );
            return;
        }
        if preflight.items.is_empty() {
            self.set_toast("Cascade plan is empty.", true);
            return;
        }

        let cancel = Arc::new(AtomicBool::new(false));
        self.cascade_cancel_flag = Some(Arc::clone(&cancel));
        self.cascade_running = true;
        self.pointer_sync_state.cascade_running = true;
        self.pointer_sync_state.cascade_outcomes.clear();
        self.sync_watcher_pause();

        self.cascade_gen = self.cascade_gen.wrapping_add(1);
        let repo_gen = self.repo_gen;
        let cascade_gen = self.cascade_gen;
        let dry_run = opts.dry_run;
        let tx = self.event_tx.clone();
        self.set_toast(
            if dry_run {
                "Running Bottom-Up Ship Cascade (Dry Run)..."
            } else {
                "Executing Bottom-Up Atomic Ship Cascade..."
            },
            false,
        );
        thread::spawn(move || {
            let tx_step = tx.clone();
            let ctx_step = ctx.clone();
            let outcomes = execute_bottom_up_cascade(&preflight, &opts, cancel.as_ref(), |step| {
                let _ = tx_step.send(AppEvent::CascadeStepCompleted {
                    repo_gen,
                    cascade_gen,
                    outcome: step.clone(),
                });
                ctx_step.request_repaint();
            });
            let _ = tx.send(AppEvent::CascadeFinished {
                repo_gen,
                cascade_gen,
                outcomes,
                dry_run,
            });
            ctx.request_repaint();
        });
    }

    fn refresh_release_matrix(&mut self, ctx: Context) {
        let Some(snap) = self.snapshot.clone() else {
            return;
        };
        self.matrix_gen = self.matrix_gen.wrapping_add(1);
        let repo_gen = self.repo_gen;
        let matrix_gen = self.matrix_gen;
        self.pointer_sync_state.matrix_loading = true;
        let tx = self.event_tx.clone();
        thread::spawn(move || {
            let rows = collect_release_matrix(&snap);
            let _ = tx.send(AppEvent::ReleaseMatrixLoaded {
                repo_gen,
                matrix_gen,
                rows,
            });
            ctx.request_repaint();
        });
    }

    fn run_pointer_ref_diff(&mut self, ctx: Context) {
        let Some(root) = self.repo_path.clone() else {
            return;
        };
        let base_ref = self.pointer_sync_state.compare_base_ref.trim().to_string();
        let head_ref = self.pointer_sync_state.compare_head_ref.trim().to_string();
        if base_ref.is_empty() || head_ref.is_empty() {
            self.set_toast("Both Base and Head refs are required.", true);
            return;
        }
        self.pointer_diff_gen = self.pointer_diff_gen.wrapping_add(1);
        let repo_gen = self.repo_gen;
        let pointer_diff_gen = self.pointer_diff_gen;
        self.pointer_sync_state.pointer_diff_loading = true;
        let tx = self.event_tx.clone();
        thread::spawn(move || {
            let diffs = diff_submodule_pointers_between_refs(&root, &base_ref, &head_ref)
                .map_err(|e| e.to_string());
            let _ = tx.send(AppEvent::PointerRefDiffLoaded {
                repo_gen,
                pointer_diff_gen,
                diffs,
            });
            ctx.request_repaint();
        });
    }

    fn run_fleet_search(&mut self, ctx: Context) {
        let query = self.search_state.query.trim().to_string();
        if query.is_empty() {
            return;
        }
        let Some(snap) = &self.snapshot else {
            return;
        };

        if let Some(prev) = self.search_cancel_flag.take() {
            prev.store(true, Ordering::Relaxed);
        }

        let mut targets = Vec::new();
        if !self.search_state.scope_selected_only {
            targets.push(ForeachTarget::from_root(
                &snap.root_path,
                &snap.repo_name,
                &snap.head_sha,
            ));
            for node in &snap.flat_submodules {
                if node.state != InitState::Uninitialized {
                    targets.push(ForeachTarget::from_submodule(&snap.root_path, node));
                }
            }
        } else {
            targets = self.resolve_foreach_targets(Some(false));
        }

        let opts = SearchOptions {
            query,
            case_insensitive: self.search_state.case_insensitive,
            regex: self.search_state.regex,
            max_matches_per_repo: 200,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.search_cancel_flag = Some(Arc::clone(&cancel));
        self.search_state.running = true;
        self.search_gen = self.search_gen.wrapping_add(1);
        let repo_gen = self.repo_gen;
        let search_gen = self.search_gen;
        let tx = self.event_tx.clone();
        thread::spawn(move || {
            let result = search_across_targets(&targets, &opts, cancel);
            let _ = tx.send(AppEvent::FleetSearchFinished {
                repo_gen,
                search_gen,
                result,
            });
            ctx.request_repaint();
        });
    }

    fn save_text_report(
        &mut self,
        default_name: &str,
        filter_label: &str,
        ext: &str,
        content: &str,
    ) {
        if let Some(path) = rfd::FileDialog::new()
            .set_file_name(default_name)
            .add_filter(filter_label, &[ext])
            .save_file()
        {
            match std::fs::write(&path, content) {
                Ok(()) => self.set_toast(format!("Exported report to {}", path.display()), false),
                Err(e) => self.set_toast(format!("Failed to write report: {e}"), true),
            }
        }
    }

    fn request_commit_details(&mut self, ctx: Context, sha: String, file_filter: Option<String>) {
        if self.is_focused_uninitialized() {
            return;
        }
        let Some(path) = self.focused_repo_path() else {
            return;
        };
        self.commit_detail_gen = self.commit_detail_gen.wrapping_add(1);
        let repo_gen = self.repo_gen;
        let commit_detail_gen = self.commit_detail_gen;
        self.history_state.selected_sha = Some(sha.clone());
        self.history_state.loading_detail = true;
        let tx = self.event_tx.clone();
        let need_sig = !self.history_state.signatures.contains_key(&sha);
        thread::spawn(move || {
            let (files, patch) = match get_commit_details(&path, &sha, file_filter.as_deref()) {
                Ok(res) => res,
                Err(e) => (Vec::new(), format!("Failed to load commit details: {e}")),
            };
            let sig_opt = if need_sig {
                get_commit_signature(&path, &sha).ok()
            } else {
                None
            };
            let _ = tx.send(AppEvent::CommitDetailsLoaded {
                repo_gen,
                commit_detail_gen,
                sha,
                files,
                patch,
            });
            if let Some(info) = sig_opt {
                let _ = tx.send(AppEvent::CommitSignaturesLoaded {
                    repo_gen,
                    infos: vec![info],
                });
            }
            ctx.request_repaint();
        });
    }

    fn load_details_extras_async(&mut self, ctx: Context) {
        if self.is_focused_uninitialized() {
            self.details_extras.reset();
            self.details_extras.loaded = true;
            return;
        }
        let Some(repo) = self.focused_repo_path() else {
            self.details_extras.loaded = true;
            return;
        };
        self.details_extras.loading = true;
        let repo_gen = self.repo_gen;
        let target = self.focus.clone();
        let tx = self.event_tx.clone();
        thread::spawn(move || {
            let (hooks, sparse, tree_dirs, partial_clone, lfs) =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    (
                        inspect_git_hooks(&repo).ok(),
                        get_sparse_checkout_status(&repo).ok(),
                        list_tree_directories(&repo, None).unwrap_or_default(),
                        get_partial_clone_info(&repo).ok(),
                        Some(detect_git_lfs(&repo)),
                    )
                }))
                .unwrap_or_default();
            let _ = tx.send(AppEvent::DetailsExtrasLoaded {
                repo_gen,
                target,
                hooks,
                sparse,
                tree_dirs,
                partial_clone,
                lfs,
            });
            ctx.request_repaint();
        });
    }

    fn trigger_health_audit(&mut self, ctx: Context, snapshot: RepoSnapshot) {
        self.health_gen = self.health_gen.wrapping_add(1);
        let repo_gen = self.repo_gen;
        let health_gen = self.health_gen;
        self.health_state.scanning = true;
        let tx = self.event_tx.clone();
        thread::spawn(move || {
            let issues = audit_repo(&snapshot);
            let _ = tx.send(AppEvent::HealthAuditLoaded {
                repo_gen,
                health_gen,
                issues,
            });
            ctx.request_repaint();
        });
    }

    fn load_pointer_logs(&mut self, ctx: Context, snapshot: &RepoSnapshot) {
        self.pointer_logs_gen = self.pointer_logs_gen.wrapping_add(1);
        let drifted: Vec<(String, PathBuf, String, String)> = snapshot
            .drifted_direct_submodules()
            .into_iter()
            .filter_map(|s| {
                let head = s.head_sha.as_ref()?;
                Some((
                    s.id.clone(),
                    s.abs_path.clone(),
                    s.recorded_sha.clone(),
                    head.clone(),
                ))
            })
            .collect();

        if drifted.is_empty() {
            self.pointer_sync_state.commit_logs.clear();
            self.loading_pointer_logs = false;
            return;
        }

        let repo_gen = self.repo_gen;
        let pointer_logs_gen = self.pointer_logs_gen;
        self.loading_pointer_logs = true;
        let tx = self.event_tx.clone();
        thread::spawn(move || {
            let mut logs = HashMap::new();
            for (id, path, old_sha, new_sha) in drifted {
                if let Ok(lines) = commit_log_between(&path, &old_sha, &new_sha) {
                    logs.insert(id, lines);
                }
            }
            let _ = tx.send(AppEvent::PointerLogsLoaded {
                repo_gen,
                pointer_logs_gen,
                logs,
            });
            ctx.request_repaint();
        });
    }

    fn count_foreach_targets(&self, force_include_root: Option<bool>) -> usize {
        let Some(snap) = self.snapshot.as_ref() else {
            return 0;
        };
        let mut count =
            usize::from(force_include_root.unwrap_or(self.tree_state.include_root_in_foreach));
        let use_explicit_selection = !self.tree_state.selected_ids.is_empty();
        for node in &snap.flat_submodules {
            if !self.tree_state.include_nested_in_foreach && node.depth > 0 {
                continue;
            }
            let included = if use_explicit_selection {
                self.tree_state.selected_ids.contains(&node.id)
            } else {
                self.tree_state.node_matches_filter(node)
            };
            if included {
                count += 1;
            }
        }
        count
    }

    fn resolve_foreach_targets(&self, force_include_root: Option<bool>) -> Vec<ForeachTarget> {
        let Some(snap) = self.snapshot.as_ref() else {
            return Vec::new();
        };

        let mut targets = Vec::new();
        let include_root = force_include_root.unwrap_or(self.tree_state.include_root_in_foreach);
        if include_root {
            let root_dirty = snap.staged_count + snap.unstaged_count + snap.untracked_count > 0;
            targets.push(
                ForeachTarget::from_root(&snap.root_path, &snap.repo_name, &snap.head_sha)
                    .with_root_flags(root_dirty, snap.branch.is_detached()),
            );
        }

        let use_explicit_selection = !self.tree_state.selected_ids.is_empty();
        for node in &snap.flat_submodules {
            if !self.tree_state.include_nested_in_foreach && node.depth > 0 {
                continue;
            }
            let included = if use_explicit_selection {
                self.tree_state.selected_ids.contains(&node.id)
            } else {
                self.tree_state.node_matches_filter(node)
            };
            if included {
                targets.push(ForeachTarget::from_submodule(&snap.root_path, node));
            }
        }
        targets
    }

    fn launch_foreach_request(&mut self, ctx: Context, req: ForeachRequest) {
        if self.is_any_run_active() {
            self.set_toast(
                "Another run is currently active. Stop it before starting a new run.",
                true,
            );
            return;
        }
        if req.targets.is_empty() {
            self.set_toast("No matching target submodules for this action.", true);
            return;
        }
        if !req.dry_run {
            self.config
                .push_history(req.command.clone(), req.shell, req.targets.len());
        }

        let state = ForeachRunState::new(&req);
        self.foreach_state.selected_output_target =
            state.targets.first().map(|t| t.target.id.clone());
        self.last_run = Some(state);
        self.active_run_is_pipeline = false;
        self.active_tab = WorkspaceTab::ForeachOutput;

        let tx = self.event_tx.clone();
        let cancel = start_foreach(req, move |ev| {
            let _ = tx.send(AppEvent::Runner(ev));
            ctx.request_repaint();
        });
        self.cancel_flag = Some(cancel);
        self.sync_watcher_pause();
    }

    fn launch_foreach(&mut self, ctx: Context, targets: Vec<ForeachTarget>, dry_run: bool) {
        let cmd = self.foreach_state.command.trim().to_string();
        if cmd.is_empty() {
            self.set_toast("Enter a command to run.", true);
            return;
        }

        let run_id = self.next_run_id;
        self.next_run_id += 1;

        let mode = if self.foreach_state.parallel {
            ExecutionMode::Parallel {
                max_workers: self.foreach_state.max_workers.max(1),
            }
        } else {
            ExecutionMode::Sequential {
                stop_on_error: self.foreach_state.stop_on_error,
            }
        };

        let req = ForeachRequest {
            run_id,
            command: cmd,
            shell: self.foreach_state.shell,
            targets,
            mode,
            dry_run,
        };
        self.launch_foreach_request(ctx, req);
    }

    fn launch_pipeline(
        &mut self,
        ctx: Context,
        pipeline: WorkflowPipeline,
        targets: Vec<ForeachTarget>,
        dry_run: bool,
    ) {
        if self.is_any_run_active() {
            self.set_toast(
                "Another run is currently active. Stop it before starting a workflow.",
                true,
            );
            return;
        }
        if targets.is_empty() {
            self.set_toast("No target submodules selected.", true);
            return;
        }
        let run_id = self.next_run_id;
        self.next_run_id += 1;

        let req = PipelineRequest {
            run_id,
            pipeline,
            targets,
            max_workers: self.foreach_state.max_workers.max(1),
            dry_run,
        };
        let state = PipelineRunState::new(&req);
        self.foreach_state.selected_pipeline_step = Some(0);
        self.last_pipeline = Some(state);
        self.active_run_is_pipeline = true;
        self.active_tab = WorkspaceTab::ForeachOutput;

        let tx = self.event_tx.clone();
        let cancel = start_pipeline(req, move |ev| {
            let _ = tx.send(AppEvent::Pipeline(ev));
            ctx.request_repaint();
        });
        self.cancel_flag = Some(cancel);
        self.sync_watcher_pause();
    }

    fn drain_events(&mut self, ctx: &Context) {
        let mut active_refresh = false;
        let mut active_diff = false;
        let mut active_history = false;
        let mut active_branches = false;

        let pending: Vec<SessionEvent> =
            std::iter::from_fn(|| self.event_rx.try_recv().ok()).collect();
        for sev in pending {
            let is_global = matches!(
                sev.event,
                AppEvent::Clone { .. } | AppEvent::RepoInitialized(_)
            );
            if is_global || sev.session_id == self.active_session_id {
                self.handle_app_event(
                    ctx,
                    sev.event,
                    &mut active_refresh,
                    &mut active_diff,
                    &mut active_history,
                    &mut active_branches,
                );
            } else if let Some(bg_idx) = self
                .tabs
                .iter()
                .position(|t| t.session_id() == sev.session_id)
            {
                let prev_session_id = self.active_session_id;
                let bg_session_id = sev.session_id;
                self.swap_active_tab_raw(bg_idx);
                let mut bg_refresh = false;
                let mut bg_diff = false;
                let mut bg_history = false;
                let mut bg_branches = false;
                self.handle_app_event(
                    ctx,
                    sev.event,
                    &mut bg_refresh,
                    &mut bg_diff,
                    &mut bg_history,
                    &mut bg_branches,
                );
                if bg_refresh {
                    self.refresh_repo(ctx.clone());
                } else {
                    if bg_diff {
                        self.load_diff_for_focus(ctx.clone());
                    }
                    if bg_history {
                        self.load_history_for_focus(ctx.clone(), None);
                    }
                    if bg_branches {
                        self.load_branches_and_worktrees_for_focus(ctx.clone());
                    }
                }
                // Only swap back to the previous tab if the background event did not intentionally
                // activate a newly opened tab (e.g. `WorktreeAdded { open_in_new_tab: true }`).
                if self.active_session_id == bg_session_id
                    && let Some(prev_idx) = self
                        .tabs
                        .iter()
                        .position(|t| t.session_id() == prev_session_id)
                {
                    self.swap_active_tab_raw(prev_idx);
                }
            }
            // Otherwise the owning tab was closed: drop stale event cleanly (`INV-4`).
        }

        if active_refresh {
            self.refresh_repo(ctx.clone());
        } else {
            if active_diff {
                self.load_diff_for_focus(ctx.clone());
            }
            if active_history {
                self.load_history_for_focus(ctx.clone(), None);
            }
            if active_branches {
                self.load_branches_and_worktrees_for_focus(ctx.clone());
            }
        }
    }

    fn handle_app_event(
        &mut self,
        ctx: &Context,
        ev: AppEvent,
        trigger_refresh: &mut bool,
        trigger_diff_reload: &mut bool,
        trigger_history_reload: &mut bool,
        trigger_branches_reload: &mut bool,
    ) {
        match ev {
            AppEvent::RepoLoaded { repo_gen, result } => {
                if repo_gen != self.repo_gen {
                    return;
                }
                self.loading_repo = false;
                match result {
                    Ok(snap) => {
                        let is_different_repo = self.repo_path.as_ref().is_some_and(|prev| {
                            normalize_repo_key(prev) != normalize_repo_key(&snap.root_path)
                        });
                        if is_different_repo {
                            self.reset_state_for_repo_switch();
                        }

                        self.repo_path = Some(snap.root_path.clone());
                        self.pending_repo_path = None;
                        self.config.push_recent_repo(snap.root_path.clone());
                        self.persist_open_tabs();

                        self.tree_state
                            .selected_ids
                            .retain(|id| snap.find_submodule(id).is_some());

                        if let FocusTarget::Submodule(id) = &self.focus
                            && snap.find_submodule(id).is_none()
                        {
                            self.focus = FocusTarget::Root;
                        }

                        self.pointer_sync_state.sync_with_snapshot(&snap);
                        self.load_pointer_logs(ctx.clone(), &snap);
                        self.load_root_worktrees(ctx.clone(), snap.root_path.clone());
                        self.ensure_watcher(ctx.clone(), snap.root_path.clone());
                        let snap_for_audit = snap.clone();
                        self.snapshot = Some(snap);
                        self.trigger_health_audit(ctx.clone(), snap_for_audit);

                        *trigger_diff_reload = true;
                        if let Some(intent) = self.pending_launch_intent.take() {
                            if let Some(tab) = intent.initial_tab {
                                self.active_tab = tab;
                            }
                            if let Some(subview) = intent.initial_pointer_subview {
                                self.active_tab = WorkspaceTab::PointerSync;
                                self.pointer_sync_state.sub_view = subview;
                            }
                            if intent.open_conflicts {
                                self.active_tab = WorkspaceTab::ChangesDiff;
                                self.diff_state.sub_view = ChangesSubView::Conflicts;
                            } else if intent.open_worktrees {
                                self.active_tab = WorkspaceTab::Branches;
                                self.branches_state.sub_view = BranchesSubView::Worktrees;
                                *trigger_branches_reload = true;
                            } else if let Some(file_path) = intent.diff_file {
                                self.active_tab = WorkspaceTab::ChangesDiff;
                                self.diff_state.sub_view = ChangesSubView::WorkingTree;
                                self.pending_diff_file = Some(file_path);
                            }
                        }
                        if self.active_tab == WorkspaceTab::History {
                            *trigger_history_reload = true;
                        }
                        if self.active_tab == WorkspaceTab::Branches {
                            *trigger_branches_reload = true;
                        }
                        if self.active_tab == WorkspaceTab::SubmoduleInfo {
                            self.load_details_extras_async(ctx.clone());
                        }
                        self.sync_watcher_pause();
                    }
                    Err(err) => {
                        self.pending_repo_path = None;
                        self.sync_watcher_pause();
                        self.set_toast(format!("Failed to open repository: {err}"), true);
                    }
                }
            }
            AppEvent::Runner(rev) => {
                let ev_run_id = match &rev {
                    RunnerEvent::TargetStarted { run_id, .. }
                    | RunnerEvent::TargetOutput { run_id, .. }
                    | RunnerEvent::TargetFinished { run_id, .. }
                    | RunnerEvent::RunCompleted { run_id } => *run_id,
                };
                let matches_active = self
                    .last_run
                    .as_ref()
                    .is_some_and(|r| r.run_id == ev_run_id);
                if !matches_active {
                    return;
                }
                let completed = matches!(rev, RunnerEvent::RunCompleted { .. });
                let was_dry = self.last_run.as_ref().is_some_and(|r| r.dry_run);
                if let Some(run) = self.last_run.as_mut() {
                    run.apply_event(rev);
                }
                if completed {
                    if !self.active_run_is_pipeline {
                        self.cancel_flag = None;
                    }
                    let was_bisect = self.run_is_automated_bisect;
                    self.run_is_automated_bisect = false;
                    self.sync_watcher_pause();
                    if !was_dry && !was_bisect {
                        *trigger_refresh = true;
                    }
                }
            }
            AppEvent::Pipeline(pev) => {
                let ev_run_id = match &pev {
                    PipelineEvent::StepStarted { run_id, .. }
                    | PipelineEvent::StepRunnerEvent { run_id, .. }
                    | PipelineEvent::StepFinished { run_id, .. }
                    | PipelineEvent::PipelineCompleted { run_id } => *run_id,
                };
                let matches_active = self
                    .last_pipeline
                    .as_ref()
                    .is_some_and(|p| p.run_id == ev_run_id);
                if !matches_active {
                    return;
                }
                let completed = matches!(pev, PipelineEvent::PipelineCompleted { .. });
                let was_dry = self.last_pipeline.as_ref().is_some_and(|p| p.dry_run);
                if let PipelineEvent::StepStarted { step_idx, .. } = &pev {
                    self.foreach_state.selected_pipeline_step = Some(*step_idx);
                }
                if let Some(pipe) = self.last_pipeline.as_mut() {
                    pipe.apply_event(pev);
                }
                if completed {
                    if self.active_run_is_pipeline {
                        self.cancel_flag = None;
                    }
                    self.sync_watcher_pause();
                    if !was_dry {
                        *trigger_refresh = true;
                    }
                }
            }
            AppEvent::DiffChangesLoaded {
                repo_gen,
                focus_gen,
                target,
                changes,
                branches,
            } => {
                if repo_gen == self.repo_gen && focus_gen == self.focus_gen && target == self.focus
                {
                    self.diff_state.loading = false;
                    self.focused_branches = branches;
                    match changes {
                        Ok(list) => {
                            let requested_sel = self.pending_diff_file.take().and_then(|req| {
                                let norm_req = req.replace('\\', "/");
                                list.iter()
                                    .find(|c| c.path.replace('\\', "/") == norm_req)
                                    .map(|c| {
                                        if c.is_unstaged() {
                                            (c.path.clone(), false, false)
                                        } else if c.is_staged() {
                                            (c.path.clone(), true, false)
                                        } else {
                                            (c.path.clone(), false, c.is_untracked())
                                        }
                                    })
                                    .or(Some((req, false, false)))
                            });
                            let next_sel = requested_sel
                                .or_else(|| self.diff_state.resolve_next_selection(&list));
                            self.diff_state.changes = list;
                            if let Some((path, staged, untracked)) = next_sel {
                                self.request_file_diff(ctx.clone(), path, staged, untracked);
                            } else {
                                self.diff_state.selected_file = None;
                                self.diff_state.diff_text.clear();
                                self.diff_state.parsed_diff = None;
                                self.diff_state.diff_rev = self.diff_state.diff_rev.wrapping_add(1);
                            }
                        }
                        Err(e) => {
                            self.set_toast(format!("Failed to load changes: {e}"), true);
                        }
                    }
                }
            }
            AppEvent::FileDiffLoaded {
                repo_gen,
                file_diff_gen,
                path,
                staged,
                untracked,
                diff,
                parsed_diff,
            } => {
                if repo_gen == self.repo_gen && file_diff_gen == self.file_diff_gen {
                    self.loading_file_diff = false;
                    self.diff_state.selected_file = Some((path, staged, untracked));
                    self.diff_state.diff_text = diff;
                    self.diff_state.parsed_diff = parsed_diff;
                    self.diff_state.diff_rev = self.diff_state.diff_rev.wrapping_add(1);
                    self.diff_state.selected_lines.clear();
                    if let Some(lines) = self.pending_doc_selected_lines.take() {
                        Self::apply_selected_lines_to_diff(&mut self.diff_state, &lines);
                    }
                }
            }
            AppEvent::HeadCommitMessageLoaded {
                repo_gen,
                head_msg_gen,
                message,
                is_pushed,
            } => {
                if repo_gen == self.repo_gen && head_msg_gen == self.head_msg_gen {
                    self.diff_state.head_is_pushed = is_pushed;
                    match message {
                        Ok(msg) => {
                            if self.diff_state.amend
                                && self.diff_state.commit_message.trim().is_empty()
                            {
                                self.diff_state.commit_message = msg;
                            }
                        }
                        Err(e) => {
                            self.diff_state.amend = false;
                            self.set_toast(format!("Cannot amend HEAD: {e}"), true);
                        }
                    }
                }
            }
            AppEvent::StashesLoaded {
                repo_gen,
                focus_gen,
                target,
                entries,
            } => {
                if repo_gen == self.repo_gen && focus_gen == self.focus_gen && target == self.focus
                {
                    self.stash_state.loading = false;
                    let first_ref = entries.first().map(|e| e.reference.clone());
                    self.stash_state.entries = entries;
                    if let Some(r) = first_ref {
                        self.request_stash_diff(ctx.clone(), r);
                    } else {
                        self.stash_state.selected_ref = None;
                        self.stash_state.diff_text.clear();
                    }
                }
            }
            AppEvent::StashDiffLoaded {
                repo_gen,
                stash_diff_gen,
                reference,
                diff,
            } => {
                if repo_gen == self.repo_gen && stash_diff_gen == self.stash_diff_gen {
                    self.loading_stash_diff = false;
                    if self.stash_state.selected_ref.as_deref() == Some(reference.as_str()) {
                        self.stash_state.diff_text = diff;
                    }
                }
            }
            AppEvent::RepoMetaLoaded {
                repo_gen,
                focus_gen,
                target,
                remotes,
                tags,
            } => {
                if repo_gen == self.repo_gen && focus_gen == self.focus_gen && target == self.focus
                {
                    self.focused_remotes = remotes;
                    self.focused_tags = tags;
                }
            }
            AppEvent::HistoryLoaded {
                repo_gen,
                history_gen,
                target,
                graph_rows,
            } => {
                if repo_gen == self.repo_gen
                    && history_gen == self.history_gen
                    && target == self.focus
                {
                    self.history_state.loading_list = false;
                    match graph_rows {
                        Ok(rows) => {
                            let first_sha = rows.first().map(|r| r.commit.sha.clone());
                            self.history_state.commits =
                                rows.iter().map(|r| r.commit.clone()).collect();
                            self.history_state.set_graph_rows(rows);
                            if let Some(sha) = self.history_state.selected_sha.clone().or(first_sha)
                            {
                                let filter = self.history_state.selected_file_filter.clone();
                                self.request_commit_details(ctx.clone(), sha, filter);
                            }
                            if self.config.verify_signatures_batch
                                && let Some(repo) = self.focused_repo_path()
                            {
                                let shas: Vec<String> = self
                                    .history_state
                                    .commits
                                    .iter()
                                    .take(20)
                                    .map(|c| c.sha.clone())
                                    .filter(|s| !self.history_state.signatures.contains_key(s))
                                    .collect();
                                if !shas.is_empty() {
                                    let repo_gen = self.repo_gen;
                                    let tx = self.event_tx.clone();
                                    let ctx_bg = ctx.clone();
                                    thread::spawn(move || {
                                        let infos: Vec<CommitSignatureInfo> = shas
                                            .iter()
                                            .filter_map(|s| get_commit_signature(&repo, s).ok())
                                            .collect();
                                        if !infos.is_empty() {
                                            let _ = tx.send(AppEvent::CommitSignaturesLoaded {
                                                repo_gen,
                                                infos,
                                            });
                                            ctx_bg.request_repaint();
                                        }
                                    });
                                }
                            }
                        }
                        Err(e) => {
                            self.set_toast(format!("Failed to load history: {e}"), true);
                        }
                    }
                }
            }
            AppEvent::CommitDetailsLoaded {
                repo_gen,
                commit_detail_gen,
                sha,
                files,
                patch,
            } => {
                if repo_gen == self.repo_gen
                    && commit_detail_gen == self.commit_detail_gen
                    && self.history_state.selected_sha.as_deref() == Some(&sha)
                {
                    self.history_state.loading_detail = false;
                    self.history_state.files = files;
                    self.history_state.patch_text = patch;
                }
            }
            AppEvent::ReflogLoaded {
                repo_gen,
                reflog_gen,
                target,
                entries,
            } => {
                if repo_gen == self.repo_gen
                    && reflog_gen == self.reflog_gen
                    && target == self.focus
                {
                    self.history_state.loading_reflog = false;
                    match entries {
                        Ok(list) => self.history_state.reflog = list,
                        Err(e) => {
                            self.set_toast(format!("Failed to load reflog: {e}"), true);
                        }
                    }
                }
            }
            AppEvent::CompareFilesLoaded {
                repo_gen,
                compare_gen,
                files,
                diff_text,
            } => {
                if repo_gen == self.repo_gen && compare_gen == self.compare_gen {
                    self.history_state.compare.loading = false;
                    match files {
                        Ok(list) => {
                            self.history_state.compare.files = list;
                            self.history_state.compare.diff_text = diff_text;
                        }
                        Err(e) => {
                            self.history_state.compare.files.clear();
                            self.history_state.compare.diff_text = format!("Compare failed: {e}");
                            self.set_toast(format!("Compare failed: {e}"), true);
                        }
                    }
                }
            }
            AppEvent::CompareFileDiffLoaded {
                repo_gen,
                compare_gen,
                file,
                diff_text,
            } => {
                if repo_gen == self.repo_gen && compare_gen == self.compare_gen {
                    self.history_state.compare.loading = false;
                    self.history_state.compare.selected_file = file;
                    self.history_state.compare.diff_text = diff_text;
                }
            }
            AppEvent::BlameLoaded {
                repo_gen,
                blame_gen,
                file_path,
                lines,
            } => {
                if repo_gen == self.repo_gen
                    && blame_gen == self.blame_gen
                    && self.blame_state.file_path == file_path
                {
                    self.blame_state.loading = false;
                    match lines {
                        Ok(list) => self.blame_state.blame_lines = list,
                        Err(e) => {
                            self.blame_state.blame_lines.clear();
                            self.set_toast(format!("Blame failed: {e}"), true);
                        }
                    }
                }
            }
            AppEvent::FileHistoryLoaded {
                repo_gen,
                blame_gen,
                file_path,
                commits,
            } => {
                if repo_gen == self.repo_gen
                    && blame_gen == self.blame_gen
                    && self.blame_state.file_path == file_path
                {
                    self.blame_state.loading = false;
                    match commits {
                        Ok(list) => self.blame_state.file_commits = list,
                        Err(e) => {
                            self.blame_state.file_commits.clear();
                            self.set_toast(format!("File history failed: {e}"), true);
                        }
                    }
                }
            }
            AppEvent::HealthAuditLoaded {
                repo_gen,
                health_gen,
                issues,
            } => {
                if repo_gen == self.repo_gen && health_gen == self.health_gen {
                    self.health_state.scanning = false;
                    self.health_state.issues = issues;
                }
            }
            AppEvent::PointerLogsLoaded {
                repo_gen,
                pointer_logs_gen,
                logs,
            } => {
                if repo_gen == self.repo_gen && pointer_logs_gen == self.pointer_logs_gen {
                    self.loading_pointer_logs = false;
                    self.pointer_sync_state.commit_logs = logs;
                }
            }
            AppEvent::Clone {
                clone_run_id,
                event: cev,
            } => {
                if clone_run_id != self.clone_run_id {
                    return;
                }
                self.clone_modal.apply_event(&cev);
                if let CloneEvent::Finished(res) = cev {
                    self.clone_cancel_flag = None;
                    match res {
                        Ok(dest) => {
                            self.set_toast(
                                format!("Cloned repository to {}", dest.display()),
                                false,
                            );
                            if self.clone_auto_open {
                                self.open_repo(ctx.clone(), dest);
                            }
                        }
                        Err(err) => {
                            self.set_toast(format!("Clone failed: {err}"), true);
                        }
                    }
                }
            }
            AppEvent::RepoInitialized(res) => match res {
                Ok(dir) => {
                    self.set_toast(
                        format!("Initialized repository at {}", dir.display()),
                        false,
                    );
                    self.open_repo(ctx.clone(), dir);
                }
                Err(err) => {
                    self.set_toast(format!("Init failed: {err}"), true);
                }
            },
            AppEvent::WatcherTriggered { repo_gen } => {
                if repo_gen == self.watcher_gen
                    && self.config.live_watch_enabled
                    && !self.loading_repo
                    && !self.is_any_run_active()
                    && self.pending_mutations == 0
                {
                    *trigger_refresh = true;
                }
            }
            AppEvent::OperationFinished {
                repo_gen,
                clear_composer,
                outcome,
            } => {
                self.pending_mutations = self.pending_mutations.saturating_sub(1);
                self.sync_watcher_pause();
                if repo_gen != self.repo_gen {
                    return;
                }
                if !outcome.is_error
                    && let Some(kind) = clear_composer
                {
                    match kind {
                        ComposerKind::DiffCommit => {
                            self.diff_state.commit_message.clear();
                            self.diff_state.amend = false;
                            self.diff_state.head_is_pushed = false;
                        }
                        ComposerKind::PointerSyncCommit => {
                            self.pointer_sync_state.commit_message.clear()
                        }
                        ComposerKind::StashMessage => self.stash_state.message.clear(),
                    }
                }
                self.set_toast(outcome.message, outcome.is_error);
                if outcome.refresh_repo {
                    *trigger_refresh = true;
                }
                if outcome.refresh_diff {
                    *trigger_diff_reload = true;
                }
                if (outcome.refresh_repo || outcome.refresh_diff)
                    && self.active_tab == WorkspaceTab::Branches
                {
                    *trigger_branches_reload = true;
                }
            }
            AppEvent::BranchesAndWorktreesLoaded {
                repo_gen,
                focus_gen,
                target,
                branches,
                worktrees,
                op_state,
            } => {
                if repo_gen == self.repo_gen && focus_gen == self.focus_gen && target == self.focus
                {
                    let no_worktrees = worktrees.is_empty();
                    self.branches_state.branches = branches;
                    self.branches_state.worktrees = worktrees.clone();
                    self.branches_state.op_state = op_state;
                    self.branches_state.loading_branches = false;
                    self.branches_state.loading_worktrees = false;
                    if no_worktrees {
                        self.loading_worktree_statuses = false;
                    }
                    if target == FocusTarget::Root {
                        self.root_worktrees = worktrees;
                    }
                }
            }
            AppEvent::RootWorktreesLoaded {
                repo_gen,
                worktrees,
            } => {
                if repo_gen == self.repo_gen {
                    if worktrees.len() <= 1 {
                        self.loading_root_worktrees = false;
                    }
                    self.root_worktrees = worktrees;
                }
            }
            AppEvent::WorktreeAdded {
                repo_gen,
                open_after_create,
                open_in_new_tab,
                result,
            } => {
                self.pending_mutations = self.pending_mutations.saturating_sub(1);
                self.sync_watcher_pause();
                if repo_gen != self.repo_gen {
                    return;
                }
                match result {
                    Ok(res) => {
                        if let Some(warn) = res.warning {
                            self.set_toast(warn, true);
                        } else if res.submodules_initialized {
                            self.set_toast(
                                format!(
                                    "Created worktree at {} (submodules initialized).",
                                    res.path.display()
                                ),
                                false,
                            );
                        } else {
                            self.set_toast(
                                format!("Created worktree at {}.", res.path.display()),
                                false,
                            );
                        }
                        if open_after_create {
                            if open_in_new_tab {
                                self.open_repo_in_new_tab(ctx.clone(), res.path);
                            } else {
                                self.open_repo(ctx.clone(), res.path);
                            }
                        } else {
                            *trigger_refresh = true;
                            *trigger_branches_reload = true;
                        }
                    }
                    Err(err) => {
                        self.set_toast(format!("Add worktree failed: {err}"), true);
                    }
                }
            }
            AppEvent::WorktreeDiagnosticsLoaded {
                repo_gen,
                worktree_status_gen,
                disk,
                safety,
                branch_health,
            } => {
                if repo_gen == self.repo_gen && worktree_status_gen == self.worktree_status_gen {
                    self.branches_state.worktree_disk = disk;
                    self.branches_state.worktree_safety = safety;
                    self.branches_state.worktree_branch_health = branch_health;
                }
            }
            AppEvent::ConflictFilesLoaded {
                repo_gen,
                focus_gen,
                target,
                unmerged,
                active_op,
            } => {
                if repo_gen == self.repo_gen && focus_gen == self.focus_gen && target == self.focus
                {
                    let prev_sel = self.diff_state.conflict.selected_path.clone();
                    self.diff_state.conflict.active_op = active_op;
                    self.diff_state.conflict.unmerged_files = unmerged;
                    let next_path = prev_sel
                        .filter(|p| {
                            self.diff_state
                                .conflict
                                .unmerged_files
                                .iter()
                                .any(|f| &f.path == p)
                        })
                        .or_else(|| {
                            self.diff_state
                                .conflict
                                .unmerged_files
                                .first()
                                .map(|f| f.path.clone())
                        });
                    if let Some(path) = next_path {
                        self.request_conflict_detail(ctx.clone(), path);
                    } else {
                        self.diff_state.conflict.selected_path = None;
                        self.diff_state.conflict.blobs = None;
                        self.diff_state.conflict.segments.clear();
                        self.diff_state.conflict.choices.clear();
                        self.diff_state.conflict.loading = false;
                    }
                }
            }
            AppEvent::ConflictDetailLoaded {
                repo_gen,
                conflict_gen,
                path,
                blobs,
                segments,
                uses_crlf,
            } => {
                if repo_gen == self.repo_gen && conflict_gen == self.conflict_gen {
                    self.diff_state.conflict.selected_path = Some(path);
                    self.diff_state.conflict.blobs = blobs;
                    self.diff_state.conflict.segments = segments;
                    self.diff_state.conflict.uses_crlf = uses_crlf;
                    self.diff_state.conflict.loading = false;
                }
            }
            AppEvent::WorktreeStatusesLoaded {
                repo_gen,
                worktree_status_gen,
                badges,
            } => {
                if repo_gen == self.repo_gen && worktree_status_gen == self.worktree_status_gen {
                    self.loading_worktree_statuses = false;
                    self.branches_state.worktree_badges = badges;
                }
            }
            AppEvent::RootWorktreeStatusesLoaded { repo_gen, badges } => {
                if repo_gen == self.repo_gen {
                    self.loading_root_worktrees = false;
                    self.root_worktree_badges = badges;
                }
            }
            AppEvent::CascadePreflightLoaded {
                repo_gen,
                cascade_gen,
                preflight,
            } => {
                if repo_gen == self.repo_gen && cascade_gen == self.cascade_gen {
                    let run_dry = self.pending_doc_cascade_dry_run;
                    self.pending_doc_cascade_dry_run = false;
                    self.pointer_sync_state.cascade_preflight = Some(preflight);
                    self.pointer_sync_state.cascade_loading_plan = false;
                    if run_dry && let Some(pf) = self.pointer_sync_state.cascade_preflight.as_ref()
                    {
                        let push_each = self.pointer_sync_state.cascade_options.push_each;
                        if !pf.items.is_empty() && pf.blockers_for(push_each).is_empty() {
                            self.run_bottom_up_cascade(ctx.clone());
                        }
                    }
                }
            }
            AppEvent::CascadeStepCompleted {
                repo_gen,
                cascade_gen,
                outcome,
            } => {
                if repo_gen == self.repo_gen && cascade_gen == self.cascade_gen {
                    self.pointer_sync_state.cascade_outcomes.push(outcome);
                }
            }
            AppEvent::CascadeFinished {
                repo_gen,
                cascade_gen,
                outcomes,
                dry_run,
            } => {
                if repo_gen == self.repo_gen && cascade_gen == self.cascade_gen {
                    self.cascade_running = false;
                    self.cascade_cancel_flag = None;
                    self.pointer_sync_state.cascade_running = false;
                    self.sync_watcher_pause();
                    let ok = outcomes.iter().filter(|o| o.success).count();
                    let fail = outcomes.len().saturating_sub(ok);
                    self.pointer_sync_state.cascade_outcomes = outcomes;
                    if fail == 0 {
                        self.set_toast(
                            format!(
                                "Cascade {} complete: {ok} step(s) succeeded.",
                                if dry_run { "dry-run" } else { "ship" }
                            ),
                            false,
                        );
                    } else {
                        self.set_toast(format!("Cascade halted: {ok} ok, {fail} failed."), true);
                    }
                    if !dry_run {
                        *trigger_refresh = true;
                    }
                }
            }
            AppEvent::ReleaseMatrixLoaded {
                repo_gen,
                matrix_gen,
                rows,
            } => {
                if repo_gen == self.repo_gen && matrix_gen == self.matrix_gen {
                    self.pointer_sync_state.matrix_rows = rows;
                    self.pointer_sync_state.matrix_loading = false;
                }
            }
            AppEvent::PointerRefDiffLoaded {
                repo_gen,
                pointer_diff_gen,
                diffs,
            } => {
                if repo_gen == self.repo_gen && pointer_diff_gen == self.pointer_diff_gen {
                    self.pointer_sync_state.pointer_diff_loading = false;
                    match diffs {
                        Ok(list) => self.pointer_sync_state.pointer_diffs = list,
                        Err(e) => {
                            self.pointer_sync_state.pointer_diffs.clear();
                            self.set_toast(format!("Pointer compare failed: {e}"), true);
                        }
                    }
                }
            }
            AppEvent::FleetSearchFinished {
                repo_gen,
                search_gen,
                result,
            } => {
                if repo_gen == self.repo_gen && search_gen == self.search_gen {
                    self.search_state.running = false;
                    self.search_cancel_flag = None;
                    self.search_state.result = Some(result);
                }
            }
            AppEvent::FleetSnapshotsLoaded {
                repo_gen,
                snapshots,
            } => {
                if repo_gen == self.repo_gen {
                    self.pointer_sync_state.snapshots.loading = false;
                    self.pointer_sync_state.snapshots.snapshots = snapshots;
                    let selected_valid = self
                        .pointer_sync_state
                        .snapshots
                        .selected_snapshot_id
                        .as_deref()
                        .is_some_and(|id| {
                            self.pointer_sync_state
                                .snapshots
                                .snapshots
                                .iter()
                                .any(|s| s.id == id)
                        });
                    if !selected_valid {
                        self.pointer_sync_state.snapshots.selected_snapshot_id = self
                            .pointer_sync_state
                            .snapshots
                            .snapshots
                            .first()
                            .map(|s| s.id.clone());
                    }
                    if let Some(sel_id) = self
                        .pointer_sync_state
                        .snapshots
                        .selected_snapshot_id
                        .clone()
                    {
                        self.compute_snapshot_diff_async(ctx.clone(), sel_id);
                    } else {
                        self.pointer_sync_state.snapshots.active_diff = None;
                    }
                }
            }
            AppEvent::FleetSnapshotDiffLoaded { repo_gen, diff } => {
                if repo_gen == self.repo_gen
                    && self
                        .pointer_sync_state
                        .snapshots
                        .selected_snapshot_id
                        .as_deref()
                        == Some(diff.snapshot_id.as_str())
                {
                    self.pointer_sync_state.snapshots.active_diff = Some(diff);
                }
            }
            AppEvent::PreFlightGateLoaded {
                repo_gen,
                matrix_gen,
                report,
            } => {
                if repo_gen == self.repo_gen && matrix_gen == self.matrix_gen {
                    self.pointer_sync_state.preflight_loading = false;
                    self.pointer_sync_state.preflight_gate = Some(report);
                }
            }
            AppEvent::PrSummaryLoaded { repo_gen, result } => {
                if repo_gen == self.repo_gen {
                    self.history_state.compare.pr_summary_loading = false;
                    match result {
                        Ok(md) => {
                            self.history_state.compare.pr_summary = Some(md);
                            self.history_state.compare.pr_summary_error = None;
                        }
                        Err(err) => {
                            self.history_state.compare.pr_summary_error = Some(err);
                        }
                    }
                }
            }
            AppEvent::RebasePlanLoaded { repo_gen, result } => {
                if repo_gen == self.repo_gen {
                    self.rebase_modal.loading = false;
                    match result {
                        Ok(plan) => {
                            self.rebase_modal.plan = Some(plan);
                            self.rebase_modal.error = None;
                        }
                        Err(err) => {
                            self.rebase_modal.error = Some(err);
                        }
                    }
                }
            }
            AppEvent::InteractiveRebaseFinished {
                repo_gen,
                outcome,
                stacked_branches,
            } => {
                self.pending_mutations = self.pending_mutations.saturating_sub(1);
                self.sync_watcher_pause();
                self.rebase_modal.loading = false;
                if repo_gen == self.repo_gen {
                    match outcome {
                        Ok(RebaseExecOutcome::Completed) => {
                            if !stacked_branches.is_empty() {
                                self.rebase_modal.plan = None;
                                self.rebase_modal.error = None;
                                self.rebase_modal.post_rebase_branches = stacked_branches;
                                self.rebase_modal.push_results.clear();
                                self.rebase_modal.open = true;
                            } else {
                                self.rebase_modal.close();
                            }
                            self.set_toast("Interactive rebase completed.", false);
                            self.refresh_repo(ctx.clone());
                            self.load_history_for_focus(ctx.clone(), None);
                        }
                        Ok(RebaseExecOutcome::StoppedForConflict(msg)) => {
                            self.rebase_modal.close();
                            self.set_toast(format!("Rebase paused on conflicts: {msg}"), true);
                            self.active_tab = WorkspaceTab::ChangesDiff;
                            self.diff_state.sub_view = ChangesSubView::Conflicts;
                            self.refresh_repo(ctx.clone());
                            self.load_diff_for_focus(ctx.clone());
                        }
                        Ok(RebaseExecOutcome::StoppedForEdit(msg)) => {
                            self.rebase_modal.close();
                            self.set_toast(
                                format!(
                                    "Rebase paused for edit: {msg} (Use Continue/Abort banner)"
                                ),
                                false,
                            );
                            self.refresh_repo(ctx.clone());
                            self.load_diff_for_focus(ctx.clone());
                        }
                        Err(err) => {
                            self.rebase_modal.error = Some(err.clone());
                            self.set_toast(format!("Interactive rebase failed: {err}"), true);
                        }
                    }
                }
            }
            AppEvent::StackedPushFinished { repo_gen, results } => {
                self.rebase_modal.push_in_progress = false;
                if repo_gen == self.repo_gen {
                    let failed = results.iter().filter(|(_, r)| r.is_err()).count();
                    let total = results.len();
                    self.rebase_modal.push_results = results;
                    if failed == 0 {
                        self.set_toast(
                            format!("Pushed {total} stacked branch(es) with --force-with-lease."),
                            false,
                        );
                    } else {
                        self.set_toast(
                            format!("Stacked push finished: {failed}/{total} branch(es) failed."),
                            true,
                        );
                    }
                    self.refresh_repo(ctx.clone());
                }
            }
            AppEvent::BisectStatusLoaded {
                repo_gen,
                target,
                status,
            } => {
                if repo_gen == self.repo_gen && target == self.focus {
                    self.history_state.bisect = status;
                }
            }
            AppEvent::BisectStepFinished {
                repo_gen,
                target,
                result,
                action_label,
            } => {
                self.pending_mutations = self.pending_mutations.saturating_sub(1);
                self.sync_watcher_pause();
                self.history_state.bisect_running = false;
                if repo_gen == self.repo_gen && target == self.focus {
                    match result {
                        Ok(status) => {
                            let msg = if let Some(culprit) = &status.culprit_sha {
                                format!("Bisect culprit found: {}", crate::git::short_sha(culprit))
                            } else if !status.active {
                                format!("{action_label} completed.")
                            } else {
                                format!(
                                    "{action_label} → testing {}",
                                    status
                                        .current_sha
                                        .as_deref()
                                        .map(crate::git::short_sha)
                                        .unwrap_or("HEAD")
                                )
                            };
                            self.history_state.bisect = status;
                            self.set_toast(msg, false);
                            self.refresh_repo(ctx.clone());
                            self.load_history_for_focus(ctx.clone(), None);
                        }
                        Err(err) => {
                            self.set_toast(format!("{action_label} failed: {err}"), true);
                        }
                    }
                }
            }
            AppEvent::CommitSignaturesLoaded { repo_gen, infos } => {
                if repo_gen == self.repo_gen {
                    for info in infos {
                        self.history_state.signatures.insert(info.sha.clone(), info);
                    }
                }
            }
            AppEvent::DetailsExtrasLoaded {
                repo_gen,
                target,
                hooks,
                sparse,
                tree_dirs,
                partial_clone,
                lfs,
            } => {
                if repo_gen == self.repo_gen && target == self.focus {
                    self.details_extras.loading = false;
                    self.details_extras.loaded = true;
                    self.details_extras.hooks = hooks;
                    if let Some(sp) = &sparse {
                        self.details_extras.selected_sparse_dirs =
                            sp.patterns.iter().cloned().collect();
                    }
                    self.details_extras.sparse = sparse;
                    self.details_extras.tree_dirs = tree_dirs;
                    self.details_extras.partial_clone = partial_clone;
                    self.details_extras.lfs = lfs;
                }
            }
        }
    }

    fn request_file_diff(&mut self, ctx: Context, path: String, staged: bool, untracked: bool) {
        if self.is_focused_uninitialized() {
            self.loading_file_diff = false;
            return;
        }
        let Some(repo) = self.focused_repo_path() else {
            self.loading_file_diff = false;
            return;
        };
        self.file_diff_gen = self.file_diff_gen.wrapping_add(1);
        let repo_gen = self.repo_gen;
        let file_diff_gen = self.file_diff_gen;
        let diff_opts = self.diff_state.diff_options;
        let orig_path = if staged {
            self.diff_state
                .changes
                .iter()
                .find(|c| c.path == path)
                .and_then(|c| c.orig_path.clone())
        } else {
            None
        };
        self.loading_file_diff = true;
        let tx = self.event_tx.clone();
        thread::spawn(move || {
            let (diff, parsed_diff) = if untracked {
                let text = get_file_diff(&repo, &path, false, true)
                    .unwrap_or_else(|e| format!("Failed to load diff: {e}"));
                (text, None)
            } else {
                match get_file_diff_bytes_with_options_and_orig(
                    &repo,
                    &path,
                    staged,
                    diff_opts,
                    orig_path.as_deref(),
                ) {
                    Ok(bytes) => {
                        let parsed = parse_unified_diff_bytes(&bytes);
                        let text = String::from_utf8_lossy(&bytes).into_owned();
                        (text, Some(parsed))
                    }
                    Err(e) => (format!("Failed to load diff: {e}"), None),
                }
            };
            let _ = tx.send(AppEvent::FileDiffLoaded {
                repo_gen,
                file_diff_gen,
                path,
                staged,
                untracked,
                diff,
                parsed_diff,
            });
            ctx.request_repaint();
        });
    }

    fn spawn_mutation<F>(&mut self, ctx: Context, work: F)
    where
        F: FnOnce() -> MutationOutcome + Send + 'static,
    {
        self.spawn_mutation_with_composer(ctx, None, work);
    }

    fn spawn_mutation_with_composer<F>(
        &mut self,
        ctx: Context,
        clear_composer: Option<ComposerKind>,
        work: F,
    ) where
        F: FnOnce() -> MutationOutcome + Send + 'static,
    {
        self.pending_mutations += 1;
        self.sync_watcher_pause();
        let repo_gen = self.repo_gen;
        let tx = self.event_tx.clone();
        thread::spawn(move || {
            let outcome = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
                Ok(out) => out,
                Err(_) => MutationOutcome {
                    message: "Internal panic during background Git operation.".into(),
                    is_error: true,
                    refresh_repo: true,
                    refresh_diff: true,
                },
            };
            let _ = tx.send(AppEvent::OperationFinished {
                repo_gen,
                clear_composer,
                outcome,
            });
            ctx.request_repaint();
        });
    }

    fn handle_actions(&mut self, ctx: &Context, actions: Vec<UiAction>) {
        for action in actions {
            match action {
                UiAction::OpenFolderDialog => {
                    if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                        self.open_repo(ctx.clone(), folder);
                    }
                }
                UiAction::OpenCloneModal => {
                    let default_parent = self
                        .repo_path
                        .as_deref()
                        .and_then(|p| p.parent())
                        .map(PathBuf::from);
                    self.clone_modal.open_fresh(default_parent);
                }
                UiAction::OpenInitRepoModal => {
                    self.init_modal.open_fresh();
                }
                UiAction::OpenRepo(path) => {
                    self.open_repo(ctx.clone(), path);
                }
                UiAction::OpenRepoInNewTab(path) => {
                    self.open_repo_in_new_tab(ctx.clone(), path);
                }
                UiAction::NewWorkspaceTab => {
                    self.new_workspace_tab();
                }
                UiAction::CloseWorkspaceTab(idx) => {
                    self.close_workspace_tab(idx);
                }
                UiAction::SelectWorkspaceTab(idx) => {
                    self.select_workspace_tab(idx);
                }
                UiAction::NextWorkspaceTab => {
                    self.next_workspace_tab();
                }
                UiAction::RefreshRepo => {
                    self.refresh_repo(ctx.clone());
                }
                UiAction::UpdateAllRecursive { remote } => {
                    if let Some(root) = self.repo_path.clone() {
                        self.set_toast("Updating submodules recursively...", false);
                        self.spawn_mutation(ctx.clone(), move || {
                            match update_submodules(
                                &root,
                                &UpdateOptions {
                                    init: true,
                                    recursive: true,
                                    remote,
                                    ..Default::default()
                                },
                            ) {
                                Ok(_) => MutationOutcome {
                                    message: "Submodules updated.".into(),
                                    is_error: false,
                                    refresh_repo: true,
                                    refresh_diff: false,
                                },
                                Err(e) => MutationOutcome {
                                    message: format!("Update failed: {e}"),
                                    is_error: true,
                                    refresh_repo: true,
                                    refresh_diff: false,
                                },
                            }
                        });
                    }
                }
                UiAction::SyncAllRecursive => {
                    if let Some(root) = self.repo_path.clone() {
                        self.set_toast("Syncing submodule URLs...", false);
                        self.spawn_mutation(ctx.clone(), move || {
                            match sync_submodules(&root, true, &[]) {
                                Ok(_) => MutationOutcome {
                                    message: "Submodule URLs synced.".into(),
                                    is_error: false,
                                    refresh_repo: true,
                                    refresh_diff: false,
                                },
                                Err(e) => MutationOutcome {
                                    message: format!("Sync failed: {e}"),
                                    is_error: true,
                                    refresh_repo: false,
                                    refresh_diff: false,
                                },
                            }
                        });
                    }
                }
                UiAction::UpdateAllShallowRecursive => {
                    if let Some(root) = self.repo_path.clone() {
                        self.set_toast("Updating submodules shallowly (--depth 1)...", false);
                        self.spawn_mutation(ctx.clone(), move || {
                            match update_submodules(
                                &root,
                                &UpdateOptions {
                                    init: true,
                                    recursive: true,
                                    depth: Some(1),
                                    ..Default::default()
                                },
                            ) {
                                Ok(_) => MutationOutcome {
                                    message: "Submodules shallow-updated.".into(),
                                    is_error: false,
                                    refresh_repo: true,
                                    refresh_diff: false,
                                },
                                Err(e) => MutationOutcome {
                                    message: format!("Shallow update failed: {e}"),
                                    is_error: true,
                                    refresh_repo: true,
                                    refresh_diff: false,
                                },
                            }
                        });
                    }
                }
                UiAction::AbsorbGitDirs => {
                    if let Some(root) = self.repo_path.clone() {
                        self.set_toast("Absorbing submodule .git dirs...", false);
                        self.spawn_mutation(ctx.clone(), move || match absorb_git_dirs(&root) {
                            Ok(_) => MutationOutcome {
                                message: "Absorbed submodule .git directories.".into(),
                                is_error: false,
                                refresh_repo: true,
                                refresh_diff: false,
                            },
                            Err(e) => MutationOutcome {
                                message: format!("Absorb failed: {e}"),
                                is_error: true,
                                refresh_repo: false,
                                refresh_diff: false,
                            },
                        });
                    }
                }
                UiAction::UpdateSingleSubmodule { id, init, remote } => {
                    if let Some((parent_dir, rel)) = self
                        .snapshot
                        .as_ref()
                        .and_then(|s| Self::resolve_submodule_parent(s, &id))
                    {
                        self.set_toast(format!("Updating {id}..."), false);
                        self.spawn_mutation(ctx.clone(), move || {
                            match update_submodules(
                                &parent_dir,
                                &UpdateOptions {
                                    init,
                                    recursive: true,
                                    remote,
                                    paths: vec![rel],
                                    ..Default::default()
                                },
                            ) {
                                Ok(_) => MutationOutcome {
                                    message: format!("Updated {id}."),
                                    is_error: false,
                                    refresh_repo: true,
                                    refresh_diff: false,
                                },
                                Err(e) => MutationOutcome {
                                    message: format!("Update {id} failed: {e}"),
                                    is_error: true,
                                    refresh_repo: true,
                                    refresh_diff: false,
                                },
                            }
                        });
                    }
                }
                UiAction::SyncSingleSubmodule(id) => {
                    if let Some((parent_dir, rel)) = self
                        .snapshot
                        .as_ref()
                        .and_then(|s| Self::resolve_submodule_parent(s, &id))
                    {
                        self.spawn_mutation(ctx.clone(), move || {
                            match sync_submodules(&parent_dir, true, std::slice::from_ref(&rel)) {
                                Ok(_) => MutationOutcome {
                                    message: format!("Synced {id}."),
                                    is_error: false,
                                    refresh_repo: true,
                                    refresh_diff: false,
                                },
                                Err(e) => MutationOutcome {
                                    message: format!("Sync {id} failed: {e}"),
                                    is_error: true,
                                    refresh_repo: false,
                                    refresh_diff: false,
                                },
                            }
                        });
                    }
                }
                UiAction::OpenAddSubmoduleModal => {
                    self.modals.add_submodule = AddSubmoduleModal {
                        open: true,
                        ..Default::default()
                    };
                }
                UiAction::OpenDeinitSubmoduleModal { id } => {
                    self.modals.deinit_submodule.open = true;
                    self.modals.deinit_submodule.id = id;
                    self.modals.deinit_submodule.force = false;
                }
                UiAction::OpenEditSubmoduleConfigModal {
                    id,
                    url,
                    tracked_branch,
                } => {
                    let b = tracked_branch.unwrap_or_default();
                    self.modals.edit_submodule_config.open = true;
                    self.modals.edit_submodule_config.id = id;
                    self.modals.edit_submodule_config.url = url.clone();
                    self.modals.edit_submodule_config.original_url = url;
                    self.modals.edit_submodule_config.tracked_branch = b.clone();
                    self.modals.edit_submodule_config.original_branch = b;
                }
                UiAction::OpenMoveSubmoduleModal { id } => {
                    let rel = self
                        .snapshot
                        .as_ref()
                        .and_then(|s| Self::resolve_submodule_parent(s, &id))
                        .map(|(_, r)| r)
                        .unwrap_or_else(|| id.clone());
                    self.modals.move_submodule.open = true;
                    self.modals.move_submodule.id = id;
                    self.modals.move_submodule.new_rel_path = rel;
                }
                UiAction::OpenRemoveSubmoduleModal { id, name } => {
                    self.modals.remove_submodule.open = true;
                    self.modals.remove_submodule.id = id;
                    self.modals.remove_submodule.name = name;
                    self.modals.remove_submodule.purge_git_modules = true;
                }
                UiAction::OpenPresetEditor(maybe_draft) => {
                    if let Some(draft) = maybe_draft {
                        self.modals.preset_editor.draft = draft;
                        self.modals.preset_editor.is_new = true;
                    } else if let Some(first) = self.config.presets.first() {
                        self.modals.preset_editor.draft = first.clone();
                        self.modals.preset_editor.is_new = false;
                    } else {
                        self.modals.preset_editor.draft = PresetEditorModal::default().draft;
                        self.modals.preset_editor.is_new = true;
                    }
                    self.modals.preset_editor.open = true;
                }
                UiAction::DeletePreset(id) => {
                    self.config.delete_preset(&id);
                }
                UiAction::ApplyPreset(preset) => {
                    self.foreach_state.command = preset.command;
                    self.foreach_state.shell = preset.shell;
                    self.foreach_state.parallel = preset.parallel;
                    self.foreach_state.stop_on_error = preset.stop_on_error;
                    self.foreach_state.active_preset_requires_confirm =
                        preset.requires_confirmation;
                }
                UiAction::OpenWorkflowEditor(maybe_wf) => {
                    if let Some(wf) = maybe_wf {
                        self.modals.workflow_editor.draft = wf;
                        self.modals.workflow_editor.is_new = false;
                    } else if let Some(first) = self.config.workflows.first() {
                        self.modals.workflow_editor.draft = first.clone();
                        self.modals.workflow_editor.is_new = false;
                    } else {
                        self.modals.workflow_editor.draft = empty_workflow_draft();
                        self.modals.workflow_editor.is_new = true;
                    }
                    self.modals.workflow_editor.open = true;
                }
                UiAction::RunWorkflow { pipeline, dry_run } => {
                    let targets = self.resolve_foreach_targets(None);
                    self.launch_pipeline(ctx.clone(), pipeline, targets, dry_run);
                }
                UiAction::OpenFleetBranchModal => {
                    self.modals.fleet_branch = FleetBranchModal {
                        open: true,
                        ..Default::default()
                    };
                }
                UiAction::RunFleetQuickOp(op) => {
                    let targets = self.resolve_foreach_targets(None);
                    let run_id = self.next_run_id;
                    self.next_run_id += 1;
                    let req = op.build_request(run_id, targets, self.foreach_state.max_workers);
                    self.launch_foreach_request(ctx.clone(), req);
                }
                UiAction::OpenSaveGroupModal => {
                    self.modals.save_group.open = true;
                    self.modals.save_group.name.clear();
                }
                UiAction::SelectGroup(members) => {
                    if let Some(snap) = &self.snapshot {
                        self.tree_state.selected_ids = members
                            .into_iter()
                            .filter(|id| snap.find_submodule(id).is_some())
                            .collect();
                    } else {
                        self.tree_state.selected_ids.clear();
                    }
                }
                UiAction::DeleteGroup(name) => {
                    if let Some(root) = self.repo_path.clone() {
                        self.config.delete_group(&root, &name);
                        self.set_toast(format!("Deleted group @{name}."), false);
                    }
                }
                UiAction::SelectAllFiltered => {
                    if let Some(snap) = &self.snapshot {
                        for node in &snap.flat_submodules {
                            if self.tree_state.node_matches_filter(node) {
                                self.tree_state.selected_ids.insert(node.id.clone());
                            }
                        }
                    }
                }
                UiAction::SelectNone => {
                    self.tree_state.selected_ids.clear();
                }
                UiAction::SelectDirty => {
                    self.tree_state.selected_ids.clear();
                    if let Some(snap) = &self.snapshot {
                        for node in &snap.flat_submodules {
                            if node.is_dirty() {
                                self.tree_state.selected_ids.insert(node.id.clone());
                            }
                        }
                    }
                }
                UiAction::SelectDrifted => {
                    self.tree_state.selected_ids.clear();
                    if let Some(snap) = &self.snapshot {
                        for node in &snap.flat_submodules {
                            if node.is_drifted() {
                                self.tree_state.selected_ids.insert(node.id.clone());
                            }
                        }
                    }
                }
                UiAction::Focus(target) => {
                    if self.focus != target {
                        self.focus = target;
                        self.load_diff_for_focus(ctx.clone());
                        if self.active_tab == WorkspaceTab::History {
                            self.load_history_for_focus(ctx.clone(), None);
                        } else if self.active_tab == WorkspaceTab::Branches {
                            self.load_branches_and_worktrees_for_focus(ctx.clone());
                        }
                    }
                }
                UiAction::RunForeach { dry_run } => {
                    if !dry_run && self.foreach_state.active_preset_requires_confirm {
                        let count = self.resolve_foreach_targets(None).len();
                        self.modals.confirm.open = true;
                        self.modals.confirm.title = "Confirm Destructive Command".into();
                        self.modals.confirm.message = format!(
                            "Run `{}` across {count} target(s)?\nThis preset may discard uncommitted local changes.",
                            self.foreach_state.command
                        );
                        self.modals.confirm.pending_action =
                            Some(UiAction::RunForeachConfirmed { dry_run: false });
                    } else {
                        let targets = self.resolve_foreach_targets(None);
                        self.launch_foreach(ctx.clone(), targets, dry_run);
                    }
                }
                UiAction::RunForeachConfirmed { dry_run } => {
                    let targets = self.resolve_foreach_targets(None);
                    self.launch_foreach(ctx.clone(), targets, dry_run);
                }
                UiAction::RunPresetOnSingle { id, preset } => {
                    if preset.requires_confirmation {
                        self.modals.confirm.open = true;
                        self.modals.confirm.title = "Confirm Destructive Preset".into();
                        self.modals.confirm.message = format!(
                            "Run `{}` on submodule `{id}`?\nThis preset may discard uncommitted local changes.",
                            preset.command
                        );
                        self.modals.confirm.pending_action =
                            Some(UiAction::RunPresetOnSingleConfirmed { id, preset });
                    } else {
                        self.handle_actions(
                            ctx,
                            vec![UiAction::RunPresetOnSingleConfirmed { id, preset }],
                        );
                    }
                }
                UiAction::RunPresetOnSingleConfirmed { id, preset } => {
                    self.foreach_state.command = preset.command;
                    self.foreach_state.shell = preset.shell;
                    self.foreach_state.parallel = false;
                    self.foreach_state.active_preset_requires_confirm =
                        preset.requires_confirmation;
                    if let Some(snap) = &self.snapshot
                        && let Some(node) = snap.find_submodule(&id)
                    {
                        let target = ForeachTarget::from_submodule(&snap.root_path, node);
                        self.launch_foreach(ctx.clone(), vec![target], false);
                    }
                }
                UiAction::CancelForeach => {
                    if let Some(flag) = &self.cancel_flag {
                        flag.store(true, Ordering::Relaxed);
                        self.set_toast("Cancelling run...", false);
                    }
                }
                UiAction::RerunFailedOnly => {
                    if self.is_any_run_active() {
                        self.set_toast(
                            "Another run is currently active. Stop it before rerunning failed targets.",
                            true,
                        );
                    } else if let Some(run) = &self.last_run {
                        let failed = run.failed_targets();
                        if !failed.is_empty() {
                            self.foreach_state.command = run.command.clone();
                            self.foreach_state.shell = run.shell;
                            self.launch_foreach(ctx.clone(), failed, false);
                        }
                    }
                }
                UiAction::SelectDiffFile {
                    path,
                    staged,
                    untracked,
                } => {
                    self.request_file_diff(ctx.clone(), path, staged, untracked);
                }
                UiAction::StageFile(path) => {
                    self.run_diff_op(ctx.clone(), move |repo| stage_file(&repo, &path));
                }
                UiAction::UnstageFile(path) => {
                    let orig_path = self
                        .diff_state
                        .changes
                        .iter()
                        .find(|c| c.path == path)
                        .and_then(|c| c.orig_path.clone());
                    self.run_diff_op(ctx.clone(), move |repo| {
                        unstage_file_with_orig(&repo, &path, orig_path.as_deref())
                    });
                }
                UiAction::StageAllFiles => {
                    self.run_diff_op(ctx.clone(), |repo| stage_all(&repo));
                }
                UiAction::UnstageAllFiles => {
                    self.run_diff_op(ctx.clone(), |repo| unstage_all(&repo));
                }
                UiAction::RequestDiscardFile { path, untracked } => {
                    if !self.is_focused_uninitialized()
                        && let Some(repo_path) = self.focused_repo_path()
                    {
                        let (label, _) = self.focused_label();
                        self.modals.confirm.open = true;
                        self.modals.confirm.title = if untracked {
                            "Delete Untracked File".into()
                        } else {
                            "Discard File Changes".into()
                        };
                        self.modals.confirm.message = if untracked {
                            format!(
                                "Permanently delete untracked '{path}' in {label}?\nThis cannot be undone."
                            )
                        } else {
                            format!(
                                "Discard all unstaged edits to '{path}' in {label}?\nUncommitted changes will be lost."
                            )
                        };
                        self.modals.confirm.pending_action = Some(UiAction::DiscardFileConfirmed {
                            repo_path,
                            path,
                            untracked,
                        });
                    }
                }
                UiAction::DiscardFileConfirmed {
                    repo_path,
                    path,
                    untracked,
                } => {
                    self.spawn_mutation(ctx.clone(), move || {
                        match discard_file(&repo_path, &path, untracked) {
                            Ok(()) => MutationOutcome {
                                message: format!("Discarded changes in '{path}'."),
                                is_error: false,
                                refresh_repo: true,
                                refresh_diff: true,
                            },
                            Err(e) => MutationOutcome {
                                message: format!("Discard failed: {e}"),
                                is_error: true,
                                refresh_repo: false,
                                refresh_diff: true,
                            },
                        }
                    });
                }
                UiAction::OpenStashesView => {
                    self.active_tab = WorkspaceTab::ChangesDiff;
                    self.diff_state.sub_view = ChangesSubView::Stashes;
                    self.load_diff_for_focus(ctx.clone());
                }
                UiAction::SelectStash(reference) => {
                    self.request_stash_diff(ctx.clone(), reference);
                }
                UiAction::SaveStash {
                    message,
                    include_untracked,
                } => {
                    if !self.is_focused_uninitialized()
                        && let Some(repo) = self.focused_repo_path()
                    {
                        self.spawn_mutation_with_composer(
                            ctx.clone(),
                            Some(ComposerKind::StashMessage),
                            move || match save_stash(&repo, Some(&message), include_untracked) {
                                Ok(out) => {
                                    let summary = out
                                        .lines()
                                        .next()
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty())
                                        .unwrap_or("Saved stash.")
                                        .to_string();
                                    MutationOutcome {
                                        message: summary,
                                        is_error: false,
                                        refresh_repo: true,
                                        refresh_diff: true,
                                    }
                                }
                                Err(e) => MutationOutcome {
                                    message: format!("Save stash failed: {e}"),
                                    is_error: true,
                                    refresh_repo: false,
                                    refresh_diff: true,
                                },
                            },
                        );
                    }
                }
                UiAction::ApplyStash(reference) => {
                    if !self.is_focused_uninitialized()
                        && let Some(repo) = self.focused_repo_path()
                    {
                        self.spawn_mutation(ctx.clone(), move || {
                            match apply_stash(&repo, &reference) {
                                Ok(_) => MutationOutcome {
                                    message: format!("Applied {reference}."),
                                    is_error: false,
                                    refresh_repo: true,
                                    refresh_diff: true,
                                },
                                Err(e) => MutationOutcome {
                                    message: format!("Apply stash failed: {e}"),
                                    is_error: true,
                                    refresh_repo: true,
                                    refresh_diff: true,
                                },
                            }
                        });
                    }
                }
                UiAction::PopStash(reference) => {
                    if !self.is_focused_uninitialized()
                        && let Some(repo) = self.focused_repo_path()
                    {
                        self.spawn_mutation(ctx.clone(), move || {
                            match pop_stash(&repo, &reference) {
                                Ok(_) => MutationOutcome {
                                    message: format!("Popped {reference}."),
                                    is_error: false,
                                    refresh_repo: true,
                                    refresh_diff: true,
                                },
                                Err(e) => MutationOutcome {
                                    message: format!("Pop stash failed: {e}"),
                                    is_error: true,
                                    refresh_repo: true,
                                    refresh_diff: true,
                                },
                            }
                        });
                    }
                }
                UiAction::RequestDropStash(reference) => {
                    if !self.is_focused_uninitialized()
                        && let Some(repo_path) = self.focused_repo_path()
                    {
                        let (label, _) = self.focused_label();
                        self.modals.confirm.open = true;
                        self.modals.confirm.title = "Drop Stash".into();
                        self.modals.confirm.message = format!(
                            "Permanently drop '{reference}' in {label}? This cannot be undone easily."
                        );
                        self.modals.confirm.pending_action = Some(UiAction::DropStashConfirmed {
                            repo_path,
                            reference,
                        });
                    }
                }
                UiAction::DropStashConfirmed {
                    repo_path,
                    reference,
                } => {
                    self.spawn_mutation(ctx.clone(), move || {
                        match drop_stash(&repo_path, &reference) {
                            Ok(_) => MutationOutcome {
                                message: format!("Dropped {reference}."),
                                is_error: false,
                                refresh_repo: false,
                                refresh_diff: true,
                            },
                            Err(e) => MutationOutcome {
                                message: format!("Drop stash failed: {e}"),
                                is_error: true,
                                refresh_repo: false,
                                refresh_diff: true,
                            },
                        }
                    });
                }
                UiAction::FocusedFetch => {
                    if !self.is_focused_uninitialized()
                        && let Some(repo) = self.focused_repo_path()
                    {
                        self.set_toast("Fetching remotes...", false);
                        self.spawn_mutation(ctx.clone(), move || match fetch_repo(&repo, true) {
                            Ok(_) => MutationOutcome {
                                message: "Fetched remotes.".into(),
                                is_error: false,
                                refresh_repo: true,
                                refresh_diff: true,
                            },
                            Err(e) => MutationOutcome {
                                message: format!("Fetch failed: {e}"),
                                is_error: true,
                                refresh_repo: false,
                                refresh_diff: false,
                            },
                        });
                    }
                }
                UiAction::FocusedPull(strategy) => {
                    if !self.is_focused_uninitialized()
                        && let Some(repo) = self.focused_repo_path()
                    {
                        self.set_toast(format!("Pulling ({})...", strategy.label()), false);
                        self.spawn_mutation(ctx.clone(), move || {
                            match pull_repo(&repo, strategy) {
                                Ok(_) => MutationOutcome {
                                    message: "Pull completed.".into(),
                                    is_error: false,
                                    refresh_repo: true,
                                    refresh_diff: true,
                                },
                                Err(e) => MutationOutcome {
                                    message: format!("Pull failed: {e}"),
                                    is_error: true,
                                    refresh_repo: true,
                                    refresh_diff: true,
                                },
                            }
                        });
                    }
                }
                UiAction::FocusedPush { force_with_lease } => {
                    if !self.is_focused_uninitialized()
                        && let Some(repo_path) = self.focused_repo_path()
                    {
                        self.handle_actions(
                            ctx,
                            vec![UiAction::FocusedPushConfirmed {
                                repo_path,
                                force_with_lease,
                            }],
                        );
                    }
                }
                UiAction::FocusedPushConfirmed {
                    repo_path,
                    force_with_lease,
                } => {
                    self.set_toast("Pushing...", false);
                    self.spawn_mutation(ctx.clone(), move || {
                        match push_repo(&repo_path, true, force_with_lease) {
                            Ok(_) => MutationOutcome {
                                message: "Pushed successfully.".into(),
                                is_error: false,
                                refresh_repo: true,
                                refresh_diff: true,
                            },
                            Err(e) => MutationOutcome {
                                message: format!("Push failed: {e}"),
                                is_error: true,
                                refresh_repo: false,
                                refresh_diff: false,
                            },
                        }
                    });
                }
                UiAction::RequestFocusedForcePush => {
                    if !self.is_focused_uninitialized()
                        && let Some(repo_path) = self.focused_repo_path()
                    {
                        let (label, _) = self.focused_label();
                        self.modals.confirm.open = true;
                        self.modals.confirm.title = "Force Push (--force-with-lease)".into();
                        self.modals.confirm.message = format!(
                            "Push {label} with --force-with-lease to overwrite diverged remote history?"
                        );
                        self.modals.confirm.pending_action = Some(UiAction::FocusedPushConfirmed {
                            repo_path,
                            force_with_lease: true,
                        });
                    }
                }
                UiAction::OpenCreateBranchModal => {
                    if !self.is_focused_uninitialized() {
                        self.modals.branch_action = Default::default();
                        self.modals.branch_action.mode = BranchModalMode::Create;
                        self.modals.branch_action.open = true;
                    }
                }
                UiAction::OpenManageBranchModal { branch } => {
                    if !self.is_focused_uninitialized() {
                        self.modals.branch_action = Default::default();
                        self.modals.branch_action.mode = BranchModalMode::Manage;
                        self.modals.branch_action.target_branch = branch.clone();
                        self.modals.branch_action.new_name = branch;
                        self.modals.branch_action.open = true;
                    }
                }
                UiAction::RequestDeleteBranch { branch, force } => {
                    if !self.is_focused_uninitialized()
                        && let Some(repo_path) = self.focused_repo_path()
                    {
                        let (label, _) = self.focused_label();
                        self.modals.confirm.open = true;
                        self.modals.confirm.title = "Delete Branch".into();
                        self.modals.confirm.message = format!(
                            "Delete local branch '{branch}' in {label}{}?",
                            if force { " with force (-D)" } else { "" }
                        );
                        self.modals.confirm.pending_action =
                            Some(UiAction::DeleteBranchConfirmed {
                                repo_path,
                                branch,
                                force,
                            });
                    }
                }
                UiAction::DeleteBranchConfirmed {
                    repo_path,
                    branch,
                    force,
                } => {
                    self.spawn_mutation(ctx.clone(), move || {
                        match delete_branch(&repo_path, &branch, force) {
                            Ok(_) => MutationOutcome {
                                message: format!("Deleted branch '{branch}'."),
                                is_error: false,
                                refresh_repo: true,
                                refresh_diff: true,
                            },
                            Err(e) => MutationOutcome {
                                message: format!("Delete branch failed: {e}"),
                                is_error: true,
                                refresh_repo: false,
                                refresh_diff: false,
                            },
                        }
                    });
                }
                UiAction::OpenRemoteModal(maybe_remote) => {
                    if !self.is_focused_uninitialized() {
                        match maybe_remote {
                            Some(r) => {
                                self.modals.remote_editor.is_edit = true;
                                self.modals.remote_editor.name = r.name;
                                self.modals.remote_editor.url = r.fetch_url;
                            }
                            None => {
                                self.modals.remote_editor.is_edit = false;
                                self.modals.remote_editor.name.clear();
                                self.modals.remote_editor.url.clear();
                            }
                        }
                        self.modals.remote_editor.open = true;
                    }
                }
                UiAction::RequestRemoveRemote(name) => {
                    if !self.is_focused_uninitialized()
                        && let Some(repo_path) = self.focused_repo_path()
                    {
                        let (label, _) = self.focused_label();
                        self.modals.confirm.open = true;
                        self.modals.confirm.title = "Remove Remote".into();
                        self.modals.confirm.message =
                            format!("Remove Git remote '{name}' from {label}?");
                        self.modals.confirm.pending_action =
                            Some(UiAction::RemoveRemoteConfirmed { repo_path, name });
                    }
                }
                UiAction::RemoveRemoteConfirmed { repo_path, name } => {
                    self.spawn_mutation(ctx.clone(), move || {
                        match remove_remote(&repo_path, &name) {
                            Ok(()) => MutationOutcome {
                                message: format!("Removed remote '{name}'."),
                                is_error: false,
                                refresh_repo: true,
                                refresh_diff: true,
                            },
                            Err(e) => MutationOutcome {
                                message: format!("Remove remote failed: {e}"),
                                is_error: true,
                                refresh_repo: false,
                                refresh_diff: false,
                            },
                        }
                    });
                }
                UiAction::OpenCreateTagModal => {
                    if !self.is_focused_uninitialized() {
                        self.modals.create_tag = Default::default();
                        self.modals.create_tag.open = true;
                    }
                }
                UiAction::PushTag { remote, name } => {
                    if !self.is_focused_uninitialized()
                        && let Some(repo) = self.focused_repo_path()
                    {
                        self.set_toast(format!("Pushing tag '{name}' to {remote}..."), false);
                        self.spawn_mutation(ctx.clone(), move || {
                            match push_tag(&repo, &remote, &name) {
                                Ok(_) => MutationOutcome {
                                    message: format!("Pushed tag '{name}' to {remote}."),
                                    is_error: false,
                                    refresh_repo: false,
                                    refresh_diff: false,
                                },
                                Err(e) => MutationOutcome {
                                    message: format!("Push tag failed: {e}"),
                                    is_error: true,
                                    refresh_repo: false,
                                    refresh_diff: false,
                                },
                            }
                        });
                    }
                }
                UiAction::RequestDeleteTag(name) => {
                    if !self.is_focused_uninitialized()
                        && let Some(repo_path) = self.focused_repo_path()
                    {
                        let (label, _) = self.focused_label();
                        self.modals.confirm.open = true;
                        self.modals.confirm.title = "Delete Tag".into();
                        self.modals.confirm.message =
                            format!("Delete local Git tag '{name}' in {label}?");
                        self.modals.confirm.pending_action =
                            Some(UiAction::DeleteTagConfirmed { repo_path, name });
                    }
                }
                UiAction::DeleteTagConfirmed { repo_path, name } => {
                    self.spawn_mutation(ctx.clone(), move || match delete_tag(&repo_path, &name) {
                        Ok(()) => MutationOutcome {
                            message: format!("Deleted tag '{name}'."),
                            is_error: false,
                            refresh_repo: false,
                            refresh_diff: true,
                        },
                        Err(e) => MutationOutcome {
                            message: format!("Delete tag failed: {e}"),
                            is_error: true,
                            refresh_repo: false,
                            refresh_diff: false,
                        },
                    });
                }
                UiAction::ApplyDiffPatch {
                    path,
                    staged: _,
                    action,
                } => {
                    if !self.is_focused_uninitialized()
                        && let Some(repo_path) = self.focused_repo_path()
                        && let Some(parsed) = self.diff_state.parsed_diff.as_ref()
                    {
                        use crate::ui::diff_view::DiffPatchAction;
                        let built = match &action {
                            DiffPatchAction::StageHunk(idx) => {
                                build_hunk_patch(parsed, *idx).map(|p| {
                                    (
                                        p,
                                        PatchTarget::StageIndex,
                                        format!("Staged hunk #{} in '{path}'", idx + 1),
                                        false,
                                    )
                                })
                            }
                            DiffPatchAction::UnstageHunk(idx) => build_hunk_patch(parsed, *idx)
                                .map(|p| {
                                    (
                                        p,
                                        PatchTarget::UnstageIndex,
                                        format!("Unstaged hunk #{} in '{path}'", idx + 1),
                                        false,
                                    )
                                }),
                            DiffPatchAction::DiscardHunk(idx) => build_hunk_patch(parsed, *idx)
                                .map(|p| {
                                    (
                                        p,
                                        PatchTarget::DiscardWorktree,
                                        format!("Discarded hunk #{} in '{path}'", idx + 1),
                                        true,
                                    )
                                }),
                            DiffPatchAction::StageSelectedLines { hunk_idx, lines } => {
                                build_line_selection_patch(parsed, *hunk_idx, lines, false).map(
                                    |p| {
                                        (
                                            p,
                                            PatchTarget::StageIndex,
                                            format!("Staged {} line(s) in '{path}'", lines.len()),
                                            false,
                                        )
                                    },
                                )
                            }
                            DiffPatchAction::UnstageSelectedLines { hunk_idx, lines } => {
                                build_line_selection_patch(parsed, *hunk_idx, lines, true).map(
                                    |p| {
                                        (
                                            p,
                                            PatchTarget::UnstageIndex,
                                            format!("Unstaged {} line(s) in '{path}'", lines.len()),
                                            false,
                                        )
                                    },
                                )
                            }
                            DiffPatchAction::DiscardSelectedLines { hunk_idx, lines } => {
                                build_line_selection_patch(parsed, *hunk_idx, lines, true).map(
                                    |p| {
                                        (
                                            p,
                                            PatchTarget::DiscardWorktree,
                                            format!(
                                                "Discarded {} line(s) in '{path}'",
                                                lines.len()
                                            ),
                                            true,
                                        )
                                    },
                                )
                            }
                        };

                        match built {
                            Ok((patch, target, label, needs_confirm)) => {
                                if needs_confirm {
                                    let (focus_lbl, _) = self.focused_label();
                                    self.modals.confirm.open = true;
                                    self.modals.confirm.title = "Discard Selected Changes".into();
                                    self.modals.confirm.message = format!(
                                        "Permanently discard selected diff lines in '{path}' ({focus_lbl})?\nThis cannot be undone."
                                    );
                                    self.modals.confirm.pending_action =
                                        Some(UiAction::ApplyDiffPatchConfirmed {
                                            repo_path,
                                            patch,
                                            target,
                                            label,
                                        });
                                } else {
                                    self.handle_actions(
                                        ctx,
                                        vec![UiAction::ApplyDiffPatchConfirmed {
                                            repo_path,
                                            patch,
                                            target,
                                            label,
                                        }],
                                    );
                                }
                            }
                            Err(e) => {
                                self.set_toast(format!("Patch error: {e}"), true);
                            }
                        }
                    }
                }
                UiAction::ApplyDiffPatchConfirmed {
                    repo_path,
                    patch,
                    target,
                    label,
                } => {
                    self.spawn_mutation(ctx.clone(), move || {
                        match apply_patch(&repo_path, &patch, target) {
                            Ok(()) => MutationOutcome {
                                message: label,
                                is_error: false,
                                refresh_repo: true,
                                refresh_diff: true,
                            },
                            Err(e) => MutationOutcome {
                                message: format!("Apply patch failed: {e}"),
                                is_error: true,
                                refresh_repo: false,
                                refresh_diff: true,
                            },
                        }
                    });
                }
                UiAction::LoadHeadCommitMessage => {
                    if !self.is_focused_uninitialized()
                        && let Some(repo) = self.focused_repo_path()
                    {
                        self.head_msg_gen = self.head_msg_gen.wrapping_add(1);
                        let repo_gen = self.repo_gen;
                        let head_msg_gen = self.head_msg_gen;
                        let tx = self.event_tx.clone();
                        let ctx_bg = ctx.clone();
                        thread::spawn(move || {
                            let message = head_commit_message(&repo).map_err(|e| e.to_string());
                            let is_pushed = is_head_pushed_to_upstream(&repo);
                            let _ = tx.send(AppEvent::HeadCommitMessageLoaded {
                                repo_gen,
                                head_msg_gen,
                                message,
                                is_pushed,
                            });
                            ctx_bg.request_repaint();
                        });
                    }
                }
                UiAction::CommitFocused {
                    message,
                    stage_pointer_in_parent,
                    amend,
                    sign,
                    no_verify,
                } => {
                    if let Some(repo) = self.focused_repo_path() {
                        let parent_info = if stage_pointer_in_parent {
                            self.snapshot.as_ref().and_then(|snap| {
                                if let FocusTarget::Submodule(id) = &self.focus {
                                    Self::resolve_submodule_parent(snap, id)
                                } else {
                                    None
                                }
                            })
                        } else {
                            None
                        };

                        self.spawn_mutation_with_composer(
                            ctx.clone(),
                            Some(ComposerKind::DiffCommit),
                            move || match commit_with_extended_options(
                                &repo, &message, amend, sign, no_verify,
                            ) {
                                Ok(_) => {
                                    let mut msg = if amend {
                                        "Amended HEAD commit.".to_string()
                                    } else {
                                        "Committed changes.".to_string()
                                    };
                                    if let Some((parent_dir, rel)) = parent_info {
                                        match stage_submodule_pointer(&parent_dir, &rel) {
                                            Ok(_) => {
                                                msg.push_str(" Staged updated pointer in parent.");
                                            }
                                            Err(e) => {
                                                msg.push_str(&format!(
                                                    " (Warning: failed to stage pointer: {e})"
                                                ));
                                            }
                                        }
                                    }
                                    MutationOutcome {
                                        message: msg,
                                        is_error: false,
                                        refresh_repo: true,
                                        refresh_diff: true,
                                    }
                                }
                                Err(e) => MutationOutcome {
                                    message: format!("Commit failed: {e}"),
                                    is_error: true,
                                    refresh_repo: false,
                                    refresh_diff: false,
                                },
                            },
                        );
                    }
                }
                UiAction::CheckoutBranch { repo_path, branch } => {
                    self.spawn_mutation(ctx.clone(), move || {
                        match checkout_branch(&repo_path, &branch) {
                            Ok(_) => MutationOutcome {
                                message: format!("Checked out '{branch}'."),
                                is_error: false,
                                refresh_repo: true,
                                refresh_diff: true,
                            },
                            Err(e) => MutationOutcome {
                                message: format!("Checkout failed: {e}"),
                                is_error: true,
                                refresh_repo: false,
                                refresh_diff: false,
                            },
                        }
                    });
                }
                UiAction::StageAndCommitPointers { paths, message } => {
                    if let Some(root) = self.repo_path.clone() {
                        self.spawn_mutation_with_composer(
                            ctx.clone(),
                            Some(ComposerKind::PointerSyncCommit),
                            move || match stage_and_commit_pointers(&root, &paths, &message) {
                                Ok(_) => MutationOutcome {
                                    message: format!(
                                        "Committed {} submodule pointer update(s).",
                                        paths.len()
                                    ),
                                    is_error: false,
                                    refresh_repo: true,
                                    refresh_diff: true,
                                },
                                Err(e) => MutationOutcome {
                                    message: format!("Pointer commit failed: {e}"),
                                    is_error: true,
                                    refresh_repo: false,
                                    refresh_diff: false,
                                },
                            },
                        );
                    }
                }
                UiAction::SearchCommitHistory(q) => {
                    self.load_history_for_focus(ctx.clone(), Some(q));
                }
                UiAction::SelectCommit { sha, file_filter } => {
                    self.request_commit_details(ctx.clone(), sha, file_filter);
                }
                UiAction::CheckoutCommit { sha } => {
                    if !self.is_focused_uninitialized()
                        && let Some(repo) = self.focused_repo_path()
                    {
                        self.spawn_mutation(ctx.clone(), move || {
                            match checkout_commit(&repo, &sha) {
                                Ok(_) => MutationOutcome {
                                    message: format!(
                                        "Checked out {} (detached HEAD).",
                                        crate::git::short_sha(&sha)
                                    ),
                                    is_error: false,
                                    refresh_repo: true,
                                    refresh_diff: true,
                                },
                                Err(e) => MutationOutcome {
                                    message: format!("Checkout failed: {e}"),
                                    is_error: true,
                                    refresh_repo: false,
                                    refresh_diff: false,
                                },
                            }
                        });
                    }
                }
                UiAction::ToggleHistoryAllBranches(all) => {
                    self.history_state.all_branches = all;
                    self.load_history_for_focus(ctx.clone(), None);
                }
                UiAction::CherryPickCommit { sha } => {
                    if !self.is_focused_uninitialized()
                        && let Some(repo) = self.focused_repo_path()
                    {
                        let short = crate::git::short_sha(&sha).to_string();
                        self.set_toast(format!("Cherry-picking {short}..."), false);
                        self.spawn_mutation(ctx.clone(), move || {
                            match cherry_pick_commit(&repo, &sha) {
                                Ok(_) => MutationOutcome {
                                    message: format!("Cherry-picked commit {short}."),
                                    is_error: false,
                                    refresh_repo: true,
                                    refresh_diff: true,
                                },
                                Err(e) => MutationOutcome {
                                    message: format!("Cherry-pick failed: {e}"),
                                    is_error: true,
                                    refresh_repo: true,
                                    refresh_diff: true,
                                },
                            }
                        });
                    }
                }
                UiAction::RequestRevertCommit { sha, is_merge } => {
                    if !self.is_focused_uninitialized()
                        && let Some(repo_path) = self.focused_repo_path()
                    {
                        let short = crate::git::short_sha(&sha);
                        let (label, _) = self.focused_label();
                        let extra = if is_merge {
                            " (merge commit — will use mainline parent `-m 1`)"
                        } else {
                            ""
                        };
                        self.modals.confirm.open = true;
                        self.modals.confirm.title = format!("Revert commit {short}?");
                        self.modals.confirm.message =
                            format!("Create a new commit in '{label}' reverting {short}{extra}?");
                        self.modals.confirm.pending_action =
                            Some(UiAction::RevertCommitConfirmed {
                                repo_path,
                                sha,
                                is_merge,
                            });
                    }
                }
                UiAction::RevertCommitConfirmed {
                    repo_path,
                    sha,
                    is_merge,
                } => {
                    let short = crate::git::short_sha(&sha).to_string();
                    self.set_toast(format!("Reverting {short}..."), false);
                    self.spawn_mutation(ctx.clone(), move || {
                        match revert_commit(&repo_path, &sha, is_merge) {
                            Ok(_) => MutationOutcome {
                                message: format!("Reverted commit {short}."),
                                is_error: false,
                                refresh_repo: true,
                                refresh_diff: true,
                            },
                            Err(e) => MutationOutcome {
                                message: format!("Revert failed: {e}"),
                                is_error: true,
                                refresh_repo: true,
                                refresh_diff: true,
                            },
                        }
                    });
                }
                UiAction::RequestResetToCommit { sha, mode } => {
                    if !self.is_focused_uninitialized()
                        && let Some(repo_path) = self.focused_repo_path()
                    {
                        let short = crate::git::short_sha(&sha);
                        let (label, _) = self.focused_label();
                        let desc = match mode {
                            ResetMode::Soft => {
                                "Moves HEAD only; keeps all changes staged in the index."
                            }
                            ResetMode::Mixed => {
                                "Moves HEAD and resets the index; keeps modifications in the working tree."
                            }
                            ResetMode::Hard => {
                                "DESTRUCTIVE: Moves HEAD and permanently discards all staged and unstaged changes in tracked files!"
                            }
                        };
                        self.modals.confirm.open = true;
                        self.modals.confirm.title = format!("Reset {} to {}?", mode.label(), short);
                        self.modals.confirm.message = format!(
                            "Run `git reset {} {sha}` in '{label}'?\n\n{desc}",
                            mode.flag()
                        );
                        self.modals.confirm.pending_action =
                            Some(UiAction::ResetToCommitConfirmed {
                                repo_path,
                                sha,
                                mode,
                            });
                    }
                }
                UiAction::ResetToCommitConfirmed {
                    repo_path,
                    sha,
                    mode,
                } => {
                    let short = crate::git::short_sha(&sha).to_string();
                    self.set_toast(format!("Resetting ({}) to {short}...", mode.label()), false);
                    self.spawn_mutation(ctx.clone(), move || {
                        match reset_to_commit(&repo_path, &sha, mode) {
                            Ok(_) => MutationOutcome {
                                message: format!("Reset ({}) to {short}.", mode.label()),
                                is_error: false,
                                refresh_repo: true,
                                refresh_diff: true,
                            },
                            Err(e) => MutationOutcome {
                                message: format!("Reset failed: {e}"),
                                is_error: true,
                                refresh_repo: false,
                                refresh_diff: false,
                            },
                        }
                    });
                }
                UiAction::OpenCreateBranchAt { start_point } => {
                    if !self.is_focused_uninitialized() {
                        self.modals.branch_action = Default::default();
                        self.modals.branch_action.mode = BranchModalMode::Create;
                        self.modals.branch_action.start_point = start_point;
                        self.modals.branch_action.open = true;
                    }
                }
                UiAction::OpenCreateTagAt { target_ref } => {
                    if !self.is_focused_uninitialized() {
                        self.modals.create_tag = Default::default();
                        self.modals.create_tag.target_ref = target_ref;
                        self.modals.create_tag.open = true;
                    }
                }
                UiAction::RefreshReflog => {
                    self.load_reflog_for_focus(ctx.clone());
                }
                UiAction::CompareRefs {
                    base_ref,
                    head_ref,
                    three_dot,
                } => {
                    self.active_tab = WorkspaceTab::History;
                    self.history_state.sub_view = HistorySubView::Compare;
                    self.history_state.compare.base_ref = base_ref;
                    self.history_state.compare.head_ref = head_ref;
                    self.history_state.compare.three_dot = three_dot;
                    self.run_ref_compare(ctx.clone());
                }
                UiAction::RunRefCompare => {
                    self.run_ref_compare(ctx.clone());
                }
                UiAction::SelectCompareFile(file) => {
                    self.request_compare_file_diff(ctx.clone(), file);
                }
                UiAction::OpenFileBlame { path, mode } => {
                    self.open_file_blame(ctx.clone(), path, mode);
                }
                UiAction::SwitchBlameMode(mode) => {
                    self.blame_state.mode = mode;
                    self.load_blame_for_drawer(ctx.clone());
                }
                UiAction::ToggleBlameIgnoreWhitespace(ignore) => {
                    self.blame_state.ignore_whitespace = ignore;
                    self.load_blame_for_drawer(ctx.clone());
                }
                UiAction::JumpToHistoryCommit { sha, file_filter } => {
                    self.active_tab = WorkspaceTab::History;
                    self.history_state.sub_view = HistorySubView::Commits;
                    if self.history_state.graph_rows.is_empty() && !self.history_state.loading_list
                    {
                        self.load_history_for_focus(ctx.clone(), None);
                    }
                    self.history_state.selected_file_filter = file_filter.clone();
                    self.request_commit_details(ctx.clone(), sha, file_filter);
                }
                UiAction::OpenFileInEditor { path, line } => {
                    if let Some(repo) = self.focused_repo_path() {
                        let full = repo.join(&path);
                        if let Err(e) =
                            open_in_external_editor(&self.config.external_editor, &full, line)
                        {
                            self.set_toast(format!("Failed to open editor: {e}"), true);
                        }
                    }
                }
                UiAction::RunHealthAudit => {
                    if let Some(snap) = self.snapshot.clone() {
                        self.trigger_health_audit(ctx.clone(), snap);
                    }
                }
                UiAction::FixHealthIssue(issue) => {
                    self.set_toast(format!("Fixing {}...", issue.submodule_id), false);
                    self.spawn_mutation(ctx.clone(), move || match apply_health_fix(&issue) {
                        Ok(msg) => MutationOutcome {
                            message: msg,
                            is_error: false,
                            refresh_repo: true,
                            refresh_diff: true,
                        },
                        Err(e) => MutationOutcome {
                            message: format!("Fix failed: {e}"),
                            is_error: true,
                            refresh_repo: true,
                            refresh_diff: false,
                        },
                    });
                }
                UiAction::FixAllSafeHealthIssues => {
                    let safe_issues: Vec<HealthIssue> = self
                        .health_state
                        .issues
                        .iter()
                        .filter(|i| i.safe_for_batch_fix)
                        .cloned()
                        .collect();
                    if !safe_issues.is_empty() {
                        let total = safe_issues.len();
                        self.set_toast(format!("Applying {total} safe fix(es)..."), false);
                        self.spawn_mutation(ctx.clone(), move || {
                            let mut fixed = 0;
                            let mut failed = 0;
                            for issue in &safe_issues {
                                match apply_health_fix(issue) {
                                    Ok(_) => fixed += 1,
                                    Err(_) => failed += 1,
                                }
                            }
                            MutationOutcome {
                                message: if failed == 0 {
                                    format!("Fixed {fixed} health issue(s).")
                                } else {
                                    format!("Fixed {fixed}, {failed} failed.")
                                },
                                is_error: failed > 0,
                                refresh_repo: true,
                                refresh_diff: true,
                            }
                        });
                    }
                }
                UiAction::ToggleLiveWatch => {
                    self.config.live_watch_enabled = !self.config.live_watch_enabled;
                    self.config.save();
                    if self.config.live_watch_enabled {
                        if let Some(root) = self.repo_path.clone() {
                            self.ensure_watcher(ctx.clone(), root);
                        }
                        if self.watcher.is_some() {
                            self.set_toast("Live file watcher enabled.", false);
                        }
                    } else {
                        self.watcher = None;
                        self.set_toast("Live file watcher paused.", false);
                    }
                }
                UiAction::OpenCommandPalette => {
                    self.palette_state.open_fresh();
                }
                UiAction::OpenInExplorer(path) => open_in_file_explorer(&path),
                UiAction::OpenInTerminal(path) => open_in_terminal(&path),
                UiAction::SwitchTab(tab) => {
                    self.active_tab = tab;
                    match tab {
                        WorkspaceTab::ChangesDiff => self.load_diff_for_focus(ctx.clone()),
                        WorkspaceTab::History => self.load_history_for_focus(ctx.clone(), None),
                        WorkspaceTab::PointerSync => match self.pointer_sync_state.sub_view {
                            PointerSubView::DriftAndShip => {
                                self.refresh_cascade_preflight(ctx.clone());
                            }
                            PointerSubView::Topology => {}
                            PointerSubView::Snapshots => {
                                self.load_fleet_snapshots_async(ctx.clone());
                            }
                            PointerSubView::ReleaseMatrix => {
                                self.refresh_release_matrix(ctx.clone());
                                self.refresh_preflight_gate(
                                    ctx.clone(),
                                    self.pointer_sync_state.preflight_include_ci,
                                );
                            }
                            PointerSubView::ComparePointers => {
                                if self.pointer_sync_state.pointer_diffs.is_empty() {
                                    self.run_pointer_ref_diff(ctx.clone());
                                }
                            }
                        },
                        WorkspaceTab::Health => {
                            if let Some(snap) = self.snapshot.clone() {
                                self.trigger_health_audit(ctx.clone(), snap);
                            }
                        }
                        WorkspaceTab::Branches => {
                            self.load_branches_and_worktrees_for_focus(ctx.clone());
                        }
                        _ => {}
                    }
                }
                UiAction::OpenWorktreesView => {
                    self.branches_state.sub_view = BranchesSubView::Worktrees;
                    self.active_tab = WorkspaceTab::Branches;
                    self.load_branches_and_worktrees_for_focus(ctx.clone());
                }
                UiAction::OpenAddWorktreeModal => {
                    if self.branches_state.branches.is_empty() {
                        self.load_branches_and_worktrees_for_focus(ctx.clone());
                    }
                    self.open_add_worktree_modal(None);
                }
                UiAction::OpenAddWorktreeModalFor(target) => {
                    if self.focus != target {
                        self.focus = target;
                        self.load_diff_for_focus(ctx.clone());
                    }
                    self.load_branches_and_worktrees_for_focus(ctx.clone());
                    self.open_add_worktree_modal(None);
                }
                UiAction::OpenFleetWorktreeModal => {
                    let targets = self.resolve_foreach_targets(Some(false));
                    let default_parent = self
                        .repo_path
                        .as_deref()
                        .and_then(|p| p.parent())
                        .map(|p| p.display().to_string())
                        .unwrap_or_default();
                    self.worktree_modals.fleet_wt = FleetWorktreeModal {
                        open: true,
                        target_count: targets.len(),
                        parent_dir: default_parent,
                        ..FleetWorktreeModal::default()
                    };
                }
                UiAction::PruneWorktrees => {
                    let Some(repo) = self.focused_repo_path() else {
                        continue;
                    };
                    self.spawn_mutation(ctx.clone(), move || match prune_worktrees(&repo) {
                        Ok(_) => MutationOutcome {
                            message: "Pruned stale worktree records.".into(),
                            is_error: false,
                            refresh_repo: true,
                            refresh_diff: false,
                        },
                        Err(e) => MutationOutcome {
                            message: format!("Worktree prune failed: {e}"),
                            is_error: true,
                            refresh_repo: false,
                            refresh_diff: false,
                        },
                    });
                }
                UiAction::DeleteRemoteBranchConfirmed {
                    repo_path,
                    remote,
                    branch,
                } => {
                    self.spawn_mutation(ctx.clone(), move || {
                        match delete_remote_branch(&repo_path, &remote, &branch) {
                            Ok(_) => MutationOutcome {
                                message: format!("Deleted remote branch '{remote}/{branch}'."),
                                is_error: false,
                                refresh_repo: true,
                                refresh_diff: false,
                            },
                            Err(e) => MutationOutcome {
                                message: format!("Delete remote branch failed: {e}"),
                                is_error: true,
                                refresh_repo: false,
                                refresh_diff: false,
                            },
                        }
                    });
                }
                UiAction::Notify { message, is_error } => {
                    self.set_toast(message, is_error);
                }
                UiAction::RemoveRecentRepo(path) => {
                    self.config.remove_recent_repo(&path);
                }
                UiAction::OpenSettingsModal => {
                    self.open_settings_modal();
                }
                UiAction::SetThemeMode(mode) => {
                    self.config.set_theme_mode(mode);
                    theme::apply_theme(ctx, self.config.theme_mode, self.config.ui_zoom);
                    self.set_toast(format!("Switched theme to {}.", mode.label()), false);
                }
                UiAction::AdjustZoom(delta) => {
                    self.config.set_ui_zoom(self.config.ui_zoom + delta);
                    theme::apply_theme(ctx, self.config.theme_mode, self.config.ui_zoom);
                }
                UiAction::ResetZoom => {
                    self.config.set_ui_zoom(1.0);
                    theme::apply_theme(ctx, self.config.theme_mode, self.config.ui_zoom);
                }
                UiAction::OpenSpinOutWorktreeFromStash(stash_ref) => {
                    if self.branches_state.branches.is_empty() {
                        self.load_branches_and_worktrees_for_focus(ctx.clone());
                    }
                    self.open_add_worktree_modal_with_stash(None, Some(stash_ref));
                }
                UiAction::Conflict(c_act) => {
                    self.handle_conflict_action(ctx, c_act);
                }
                UiAction::RefreshCascadePreflight => {
                    self.refresh_cascade_preflight(ctx.clone());
                }
                UiAction::RunBottomUpCascade => {
                    self.run_bottom_up_cascade(ctx.clone());
                }
                UiAction::CancelBottomUpCascade => {
                    if let Some(flag) = &self.cascade_cancel_flag {
                        flag.store(true, Ordering::Relaxed);
                        self.set_toast("Cancelling cascade after current step...", false);
                    }
                }
                UiAction::RefreshReleaseMatrix => {
                    self.refresh_release_matrix(ctx.clone());
                }
                UiAction::RequestFleetTag { tag, message } => {
                    let targets = self.resolve_foreach_targets(Some(false));
                    if targets.is_empty() {
                        self.set_toast("No initialized targets available to tag.", true);
                    } else {
                        self.modals.confirm.open = true;
                        self.modals.confirm.title = format!("Bulk Tag Fleet '{tag}'?");
                        self.modals.confirm.message = format!(
                            "Create Git tag '{tag}' across {} initialized repository target(s)?",
                            targets.len()
                        );
                        self.modals.confirm.pending_action =
                            Some(UiAction::FleetTagConfirmed { tag, message });
                    }
                }
                UiAction::FleetTagConfirmed { tag, message } => {
                    let targets = self.resolve_foreach_targets(Some(false));
                    if !targets.is_empty() {
                        self.set_toast(
                            format!("Tagging {} target(s) with '{tag}'...", targets.len()),
                            false,
                        );
                        self.spawn_mutation(ctx.clone(), move || {
                            let res = execute_fleet_tag(&targets, &tag, message.as_deref(), None);
                            let ok = res.iter().filter(|r| r.success).count();
                            let fail = res.len().saturating_sub(ok);
                            MutationOutcome {
                                message: if fail == 0 {
                                    format!("Created tag '{tag}' across {ok} target(s).")
                                } else {
                                    format!("Tag '{tag}': {ok} succeeded, {fail} failed.")
                                },
                                is_error: fail > 0,
                                refresh_repo: true,
                                refresh_diff: false,
                            }
                        });
                    }
                }
                UiAction::RequestFleetPinRef { target_ref } => {
                    let targets = self.resolve_foreach_targets(Some(false));
                    if targets.is_empty() {
                        self.set_toast("No initialized targets available to pin.", true);
                    } else {
                        self.modals.confirm.open = true;
                        self.modals.confirm.title = format!("Bulk Pin Fleet to '{target_ref}'?");
                        self.modals.confirm.message = format!(
                            "Checkout '{target_ref}' across {} initialized submodule target(s)? Dirty repositories may fail to checkout.",
                            targets.len()
                        );
                        self.modals.confirm.pending_action =
                            Some(UiAction::FleetPinRefConfirmed { target_ref });
                    }
                }
                UiAction::FleetPinRefConfirmed { target_ref } => {
                    let targets = self.resolve_foreach_targets(Some(false));
                    if !targets.is_empty() {
                        self.set_toast(
                            format!("Pinning {} target(s) to '{target_ref}'...", targets.len()),
                            false,
                        );
                        self.spawn_mutation(ctx.clone(), move || {
                            let res = execute_fleet_pin_ref(&targets, &target_ref);
                            let ok = res.iter().filter(|r| r.success).count();
                            let fail = res.len().saturating_sub(ok);
                            MutationOutcome {
                                message: if fail == 0 {
                                    format!("Pinned {ok} target(s) to '{target_ref}'.")
                                } else {
                                    format!("Pin '{target_ref}': {ok} succeeded, {fail} failed.")
                                },
                                is_error: fail > 0,
                                refresh_repo: true,
                                refresh_diff: true,
                            }
                        });
                    }
                }
                UiAction::RunPointerRefDiff => {
                    self.run_pointer_ref_diff(ctx.clone());
                }
                UiAction::RunFleetSearch => {
                    self.run_fleet_search(ctx.clone());
                }
                UiAction::CancelFleetSearch => {
                    if let Some(flag) = self.search_cancel_flag.take() {
                        flag.store(true, Ordering::Relaxed);
                        self.set_toast("Cancelling fleet search...", false);
                    }
                }
                UiAction::OpenSearchHitInEditor {
                    repo_path,
                    file_path,
                    line,
                } => {
                    let full = repo_path.join(&file_path);
                    if let Err(e) =
                        open_in_external_editor(&self.config.external_editor, &full, Some(line))
                    {
                        self.set_toast(format!("Failed to open editor: {e}"), true);
                    }
                }
                UiAction::ExportHealthReport(fmt) => {
                    let repo_name = self
                        .snapshot
                        .as_ref()
                        .map(|s| s.repo_name.as_str())
                        .unwrap_or("repository");
                    match fmt {
                        ExportFormat::Markdown => {
                            let md =
                                format_health_report_markdown(repo_name, &self.health_state.issues);
                            self.save_text_report("health-audit.md", "Markdown", "md", &md);
                        }
                        ExportFormat::Json => {
                            match format_health_report_json(repo_name, &self.health_state.issues) {
                                Ok(j) => {
                                    self.save_text_report("health-audit.json", "JSON", "json", &j);
                                }
                                Err(e) => {
                                    self.set_toast(format!("JSON export failed: {e}"), true);
                                }
                            }
                        }
                    }
                }
                UiAction::ExportRunReport(fmt) => {
                    let active_ref = if self.active_run_is_pipeline {
                        self.last_pipeline.as_ref().map(ActiveRunRef::Pipeline)
                    } else {
                        self.last_run.as_ref().map(ActiveRunRef::Single)
                    };
                    if let Some(run_ref) = active_ref {
                        match fmt {
                            ExportFormat::Markdown => {
                                let md = format_run_report_markdown(run_ref);
                                self.save_text_report("subflow-run.md", "Markdown", "md", &md);
                            }
                            ExportFormat::Json => match format_run_report_json(run_ref) {
                                Ok(j) => {
                                    self.save_text_report("subflow-run.json", "JSON", "json", &j);
                                }
                                Err(e) => {
                                    self.set_toast(format!("JSON export failed: {e}"), true);
                                }
                            },
                        }
                    } else {
                        self.set_toast("No active foreach or pipeline run to export.", true);
                    }
                }
                UiAction::ExportPointerChangelog => {
                    if let Some(snap) = &self.snapshot {
                        let md = format_pointer_changelog_markdown(
                            snap,
                            &self.pointer_sync_state.commit_logs,
                            &self.pointer_sync_state.pointer_diffs,
                        );
                        self.save_text_report("pointer-changelog.md", "Markdown", "md", &md);
                    }
                }
                UiAction::OpenConflictsView => {
                    self.active_tab = WorkspaceTab::ChangesDiff;
                    self.diff_state.sub_view = ChangesSubView::Conflicts;
                    self.load_diff_for_focus(ctx.clone());
                }
                UiAction::OpenReflogView => {
                    self.active_tab = WorkspaceTab::History;
                    self.history_state.sub_view = HistorySubView::Reflog;
                    self.load_reflog_for_focus(ctx.clone());
                }
                UiAction::OpenPointerReleaseMatrix => {
                    self.active_tab = WorkspaceTab::PointerSync;
                    self.pointer_sync_state.sub_view = PointerSubView::ReleaseMatrix;
                    self.refresh_release_matrix(ctx.clone());
                    self.refresh_preflight_gate(
                        ctx.clone(),
                        self.pointer_sync_state.preflight_include_ci,
                    );
                }
                UiAction::OpenPointerCompareView => {
                    self.active_tab = WorkspaceTab::PointerSync;
                    self.pointer_sync_state.sub_view = PointerSubView::ComparePointers;
                    self.run_pointer_ref_diff(ctx.clone());
                }
                UiAction::OpenTopologyView => {
                    self.active_tab = WorkspaceTab::PointerSync;
                    self.pointer_sync_state.sub_view = PointerSubView::Topology;
                }
                UiAction::OpenSnapshotsView => {
                    self.active_tab = WorkspaceTab::PointerSync;
                    self.pointer_sync_state.sub_view = PointerSubView::Snapshots;
                    self.load_fleet_snapshots_async(ctx.clone());
                }
                UiAction::AlignDiamondSkew { group, target_sha } => {
                    let Some(root) = self.repo_path.clone() else {
                        continue;
                    };
                    self.spawn_mutation(ctx.clone(), move || {
                        match align_diamond_skew(&root, &group, &target_sha) {
                            Ok(updated) => MutationOutcome {
                                message: format!(
                                    "Aligned {} diamond submodule instance(s).",
                                    updated.len()
                                ),
                                is_error: false,
                                refresh_repo: true,
                                refresh_diff: true,
                            },
                            Err(e) => MutationOutcome {
                                message: format!("Align diamond skew failed: {e}"),
                                is_error: true,
                                refresh_repo: false,
                                refresh_diff: false,
                            },
                        }
                    });
                }
                UiAction::FreezeFleetSnapshot(name) => {
                    let Some(snap) = self.snapshot.clone() else {
                        continue;
                    };
                    let Some(dir) = AppConfig::snapshots_dir() else {
                        self.set_toast("Cannot resolve user config directory for snapshots.", true);
                        continue;
                    };
                    let frozen = capture_fleet_snapshot(&snap, name);
                    let frozen_id = frozen.id.clone();
                    let frozen_name = frozen.name.clone();
                    match save_snapshot_to_dir(&dir, &frozen) {
                        Ok(_) => {
                            self.pointer_sync_state.snapshots.selected_snapshot_id =
                                Some(frozen_id);
                            self.set_toast(format!("Froze snapshot '{frozen_name}'."), false);
                            self.load_fleet_snapshots_async(ctx.clone());
                        }
                        Err(e) => {
                            self.set_toast(format!("Failed to save snapshot: {e}"), true);
                        }
                    }
                }
                UiAction::SelectFleetSnapshot(id) => {
                    self.pointer_sync_state.snapshots.selected_snapshot_id = Some(id.clone());
                    self.compute_snapshot_diff_async(ctx.clone(), id);
                }
                UiAction::RequestDeleteFleetSnapshot(id) => {
                    let name = self
                        .pointer_sync_state
                        .snapshots
                        .snapshots
                        .iter()
                        .find(|s| s.id == id)
                        .map(|s| s.name.clone())
                        .unwrap_or_else(|| id.clone());
                    self.modals.confirm.open = true;
                    self.modals.confirm.title = "Delete Fleet Snapshot".into();
                    self.modals.confirm.message = format!(
                        "Permanently delete saved fleet snapshot '{name}'?\nThis cannot be undone."
                    );
                    self.modals.confirm.pending_action = Some(UiAction::DeleteFleetSnapshot(id));
                }
                UiAction::DeleteFleetSnapshot(id) => {
                    if let Some(dir) = AppConfig::snapshots_dir() {
                        match delete_snapshot(&dir, &id) {
                            Ok(_) => {
                                self.set_toast("Deleted fleet snapshot.", false);
                                self.load_fleet_snapshots_async(ctx.clone());
                            }
                            Err(e) => {
                                self.set_toast(format!("Delete snapshot failed: {e}"), true);
                            }
                        }
                    }
                }
                UiAction::ExportFleetSnapshot(id) => {
                    if let Some(snap) = self
                        .pointer_sync_state
                        .snapshots
                        .snapshots
                        .iter()
                        .find(|s| s.id == id)
                        .cloned()
                        && let Some(path) = rfd::FileDialog::new()
                            .set_file_name(format!("{}.json", snap.id))
                            .add_filter("JSON", &["json"])
                            .save_file()
                    {
                        match export_snapshot_json(&path, &snap) {
                            Ok(_) => self.set_toast(
                                format!("Exported snapshot to {}", path.display()),
                                false,
                            ),
                            Err(e) => {
                                self.set_toast(format!("Export snapshot failed: {e}"), true);
                            }
                        }
                    }
                }
                UiAction::ImportFleetSnapshot => {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("JSON", &["json"])
                        .pick_file()
                    {
                        match import_snapshot_json(&path) {
                            Ok(mut imported) => {
                                if let Some(root) = &self.repo_path {
                                    imported.repo_key =
                                        normalize_repo_key(root).to_string_lossy().into_owned();
                                }
                                if let Some(dir) = AppConfig::snapshots_dir() {
                                    match save_snapshot_to_dir(&dir, &imported) {
                                        Ok(_) => {
                                            self.pointer_sync_state
                                                .snapshots
                                                .selected_snapshot_id = Some(imported.id.clone());
                                            self.set_toast(
                                                format!("Imported snapshot '{}'.", imported.name),
                                                false,
                                            );
                                            self.load_fleet_snapshots_async(ctx.clone());
                                        }
                                        Err(e) => self.set_toast(
                                            format!("Failed saving imported snapshot: {e}"),
                                            true,
                                        ),
                                    }
                                }
                            }
                            Err(e) => self.set_toast(format!("Import snapshot failed: {e}"), true),
                        }
                    }
                }
                UiAction::RequestRestoreFleetSnapshot(snapshot_id) => {
                    let Some(snap) = self
                        .pointer_sync_state
                        .snapshots
                        .snapshots
                        .iter()
                        .find(|s| s.id == snapshot_id)
                        .cloned()
                    else {
                        continue;
                    };
                    let opts = self.pointer_sync_state.snapshots.restore_opts;
                    let sub_count = snap.submodules.len();
                    let stash_note = if opts.auto_stash {
                        "Dirty working trees will be auto-stashed before checkout."
                    } else {
                        "Restore will abort before checkout if any working tree is dirty."
                    };
                    self.modals.confirm.open = true;
                    self.modals.confirm.title = "Restore Fleet Snapshot".into();
                    self.modals.confirm.message = format!(
                        "Check out root and {sub_count} submodule(s) to snapshot '{}'?\n\n{stash_note}",
                        snap.name
                    );
                    self.modals.confirm.pending_action =
                        Some(UiAction::RestoreFleetSnapshot { snapshot_id, opts });
                }
                UiAction::RestoreFleetSnapshot { snapshot_id, opts } => {
                    let Some(root) = self.repo_path.clone() else {
                        continue;
                    };
                    let Some(snap) = self
                        .pointer_sync_state
                        .snapshots
                        .snapshots
                        .iter()
                        .find(|s| s.id == snapshot_id)
                        .cloned()
                    else {
                        continue;
                    };
                    self.spawn_mutation(ctx.clone(), move || {
                        match restore_fleet_snapshot(&root, &snap, opts) {
                            Ok(report) => MutationOutcome {
                                message: format!(
                                    "Restored {} repo(s) from snapshot '{}' ({} stashed, {} skipped).",
                                    report.restored.len(),
                                    snap.name,
                                    report.stashed.len(),
                                    report.skipped.len()
                                ),
                                is_error: false,
                                refresh_repo: true,
                                refresh_diff: true,
                            },
                            Err(e) => MutationOutcome {
                                message: format!("Restore snapshot failed: {e}"),
                                is_error: true,
                                refresh_repo: false,
                                refresh_diff: false,
                            },
                        }
                    });
                }
                UiAction::RefreshPreFlightGate { include_cli_ci } => {
                    self.refresh_preflight_gate(ctx.clone(), include_cli_ci);
                }
                UiAction::SetDiffSyntaxHighlighting(enabled) => {
                    self.config.diff_syntax_highlighting = enabled;
                    self.config.save();
                }
                UiAction::SetDiffOptions(opts) => {
                    self.diff_state.diff_options = opts;
                    self.diff_state.selected_lines.clear();
                    if let Some((path, staged, untracked)) = self.diff_state.selected_file.clone() {
                        self.request_file_diff(ctx.clone(), path, staged, untracked);
                    }
                }
                UiAction::OpenCommitComposer => {
                    self.active_tab = WorkspaceTab::ChangesDiff;
                    self.diff_state.sub_view = ChangesSubView::WorkingTree;
                    self.diff_state.composer_open = true;
                    if self.diff_state.composer_draft.scope.is_empty() {
                        let staged_paths: Vec<String> = self
                            .diff_state
                            .changes
                            .iter()
                            .filter(|c| c.is_staged())
                            .map(|c| c.path.clone())
                            .collect();
                        let sub_hint = if self.diff_state.is_submodule {
                            Some(self.diff_state.target_label.as_str())
                        } else {
                            None
                        };
                        self.diff_state.composer_draft.scope =
                            suggest_scope_from_paths(&staged_paths, sub_hint);
                    }
                }
                UiAction::GeneratePrSummary { base_ref, head_ref } => {
                    if let Some(repo) = self.focused_repo_path() {
                        self.history_state.compare.pr_summary_open = true;
                        self.history_state.compare.pr_summary_loading = true;
                        self.history_state.compare.pr_summary_error = None;
                        let repo_gen = self.repo_gen;
                        let tx = self.event_tx.clone();
                        let ctx_bg = ctx.clone();
                        thread::spawn(move || {
                            let result = generate_pr_summary_markdown(&repo, &base_ref, &head_ref)
                                .map_err(|e| format!("Failed to generate PR summary: {e}"));
                            let _ = tx.send(AppEvent::PrSummaryLoaded { repo_gen, result });
                            ctx_bg.request_repaint();
                        });
                    }
                }
                UiAction::ExportPrSummaryMarkdown(md) => {
                    if let Some(dest) = rfd::FileDialog::new()
                        .add_filter("Markdown", &["md"])
                        .set_file_name("PR_SUMMARY.md")
                        .save_file()
                    {
                        match std::fs::write(&dest, md) {
                            Ok(()) => {
                                self.set_toast(
                                    format!("Exported PR summary to {}", dest.display()),
                                    false,
                                );
                            }
                            Err(e) => {
                                self.set_toast(format!("Failed to write file: {e}"), true);
                            }
                        }
                    }
                }
                UiAction::ApplyHistoryFilter => {
                    self.load_history_for_focus(ctx.clone(), None);
                }
                UiAction::OpenInteractiveRebase { base_ref } => {
                    if !self.is_focused_uninitialized()
                        && let Some(repo) = self.focused_repo_path()
                    {
                        self.rebase_modal.open_loading();
                        self.rebase_modal.target_repo = Some(repo.clone());
                        let repo_gen = self.repo_gen;
                        let tx = self.event_tx.clone();
                        let ctx_bg = ctx.clone();
                        thread::spawn(move || {
                            let result = build_interactive_rebase_plan(&repo, base_ref.as_deref())
                                .map_err(|e| format!("Failed to build rebase plan: {e}"));
                            let _ = tx.send(AppEvent::RebasePlanLoaded { repo_gen, result });
                            ctx_bg.request_repaint();
                        });
                    }
                }
                UiAction::StartBisect {
                    bad,
                    good,
                    sync_submodules,
                } => {
                    if !self.is_focused_uninitialized()
                        && let Some(repo) = self.focused_repo_path()
                    {
                        self.history_state.bisect_running = true;
                        self.pending_mutations += 1;
                        self.sync_watcher_pause();
                        let repo_gen = self.repo_gen;
                        let target = self.focus.clone();
                        let tx = self.event_tx.clone();
                        let ctx_bg = ctx.clone();
                        thread::spawn(move || {
                            let result = bisect_start(&repo, &bad, &good, sync_submodules)
                                .map_err(|e| e.to_string());
                            let _ = tx.send(AppEvent::BisectStepFinished {
                                repo_gen,
                                target,
                                result,
                                action_label: "Bisect start".into(),
                            });
                            ctx_bg.request_repaint();
                        });
                    }
                }
                UiAction::MarkBisect {
                    mark,
                    sync_submodules,
                } => {
                    if !self.is_focused_uninitialized()
                        && let Some(repo) = self.focused_repo_path()
                    {
                        self.history_state.bisect_running = true;
                        self.pending_mutations += 1;
                        self.sync_watcher_pause();
                        let repo_gen = self.repo_gen;
                        let target = self.focus.clone();
                        let tx = self.event_tx.clone();
                        let ctx_bg = ctx.clone();
                        let label = format!("Bisect {}", mark.label());
                        thread::spawn(move || {
                            let result = bisect_mark(&repo, mark, sync_submodules)
                                .map_err(|e| e.to_string());
                            let _ = tx.send(AppEvent::BisectStepFinished {
                                repo_gen,
                                target,
                                result,
                                action_label: label,
                            });
                            ctx_bg.request_repaint();
                        });
                    }
                }
                UiAction::ResetBisect => {
                    if !self.is_focused_uninitialized()
                        && let Some(repo) = self.focused_repo_path()
                    {
                        self.history_state.bisect_running = true;
                        self.pending_mutations += 1;
                        self.sync_watcher_pause();
                        let repo_gen = self.repo_gen;
                        let target = self.focus.clone();
                        let tx = self.event_tx.clone();
                        let ctx_bg = ctx.clone();
                        thread::spawn(move || {
                            let result = bisect_reset(&repo)
                                .and_then(|()| get_bisect_status(&repo))
                                .map_err(|e| e.to_string());
                            let _ = tx.send(AppEvent::BisectStepFinished {
                                repo_gen,
                                target,
                                result,
                                action_label: "Bisect reset".into(),
                            });
                            ctx_bg.request_repaint();
                        });
                    }
                }
                UiAction::RunAutomatedBisect {
                    command,
                    sync_submodules,
                } => {
                    if self.is_any_run_active() {
                        self.set_toast(
                            "Another run is currently active. Stop it before starting automated bisect.",
                            true,
                        );
                        continue;
                    }
                    if !self.is_focused_uninitialized()
                        && let Some(repo) = self.focused_repo_path()
                    {
                        let run_id = self.next_run_id;
                        self.next_run_id = self.next_run_id.wrapping_add(1);
                        let target = ForeachTarget {
                            id: "bisect".into(),
                            name: "bisect".into(),
                            sm_path: "bisect".into(),
                            abs_path: repo.clone(),
                            toplevel: repo.clone(),
                            sha1: self
                                .history_state
                                .bisect
                                .current_sha
                                .clone()
                                .unwrap_or_default(),
                            tracked_branch: None,
                            is_dirty: false,
                            is_detached: true,
                        };
                        let req = ForeachRequest {
                            run_id,
                            command: format!("bisect run: {command}"),
                            shell: self.foreach_state.shell,
                            mode: ExecutionMode::Sequential {
                                stop_on_error: false,
                            },
                            dry_run: false,
                            targets: vec![target],
                        };
                        self.last_run = Some(ForeachRunState::new(&req));
                        self.active_run_is_pipeline = false;
                        self.run_is_automated_bisect = true;
                        self.foreach_state.selected_output_target = Some("bisect".into());
                        let cancel = Arc::new(AtomicBool::new(false));
                        self.cancel_flag = Some(cancel.clone());
                        self.history_state.bisect_running = true;
                        self.pending_mutations += 1;
                        self.sync_watcher_pause();
                        let repo_gen = self.repo_gen;
                        let focus_target = self.focus.clone();
                        let shell = self.foreach_state.shell;
                        let tx = self.event_tx.clone();
                        let tx_line = tx.clone();
                        let ctx_bg = ctx.clone();
                        let ctx_line = ctx.clone();
                        let _ = tx.send(AppEvent::Runner(RunnerEvent::TargetStarted {
                            run_id,
                            target_id: "bisect".into(),
                        }));
                        thread::spawn(move || {
                            let started = std::time::Instant::now();
                            let result = bisect_run_automated(
                                &repo,
                                &command,
                                shell,
                                sync_submodules,
                                cancel,
                                move |line| {
                                    let _ =
                                        tx_line.send(AppEvent::Runner(RunnerEvent::TargetOutput {
                                            run_id,
                                            target_id: "bisect".into(),
                                            line,
                                        }));
                                    ctx_line.request_repaint();
                                },
                            )
                            .map_err(|e| e.to_string());
                            let status = if result.is_ok() {
                                TargetStatus::Succeeded
                            } else {
                                TargetStatus::Failed(1)
                            };
                            let _ = tx.send(AppEvent::Runner(RunnerEvent::TargetFinished {
                                run_id,
                                target_id: "bisect".into(),
                                status,
                                duration: started.elapsed(),
                            }));
                            let _ = tx.send(AppEvent::Runner(RunnerEvent::RunCompleted { run_id }));
                            let _ = tx.send(AppEvent::BisectStepFinished {
                                repo_gen,
                                target: focus_target,
                                result,
                                action_label: "Automated bisect".into(),
                            });
                            ctx_bg.request_repaint();
                        });
                    }
                }
                UiAction::DrillIntoSubmoduleBisect {
                    submodule_path,
                    old_sha,
                    new_sha,
                } => {
                    if let Err(err) = validate_relative_subpath(&submodule_path, "submodule path") {
                        self.set_toast(format!("Invalid submodule path: {err}"), true);
                        continue;
                    }
                    let sub_abs = self
                        .snapshot
                        .as_ref()
                        .and_then(|s| s.flat_submodules.iter().find(|n| n.id == submodule_path))
                        .map(|n| n.abs_path.clone())
                        .or_else(|| self.focused_repo_path().map(|r| r.join(&submodule_path)));
                    if let Some(sub_repo) = sub_abs {
                        if !sub_repo.join(".git").exists() {
                            self.set_toast(
                                format!(
                                    "Cannot bisect uninitialized submodule '{submodule_path}'. Initialize it first."
                                ),
                                true,
                            );
                            continue;
                        }
                        let next_focus = FocusTarget::Submodule(submodule_path.clone());
                        self.focus = next_focus.clone();
                        self.active_tab = WorkspaceTab::History;
                        self.history_state.sub_view = HistorySubView::Commits;
                        self.history_state.bisect_running = true;
                        self.pending_mutations += 1;
                        self.sync_watcher_pause();
                        let repo_gen = self.repo_gen;
                        let tx = self.event_tx.clone();
                        let ctx_bg = ctx.clone();
                        thread::spawn(move || {
                            let result = bisect_start(&sub_repo, &new_sha, &old_sha, false)
                                .map_err(|e| e.to_string());
                            let _ = tx.send(AppEvent::BisectStepFinished {
                                repo_gen,
                                target: next_focus,
                                result,
                                action_label: format!("Submodule bisect ({submodule_path})"),
                            });
                            ctx_bg.request_repaint();
                        });
                    }
                }
                UiAction::RefreshDetailsExtras => {
                    self.load_details_extras_async(ctx.clone());
                }
                UiAction::ToggleLocalHook { entry, enable } => {
                    let name = entry.name.clone();
                    let verb = if enable { "Enabled" } else { "Disabled" };
                    let ctx_after = ctx.clone();
                    self.spawn_mutation(ctx.clone(), move || {
                        match toggle_local_hook(&entry, enable) {
                            Ok(_) => MutationOutcome {
                                message: format!("{verb} local Git hook '{name}'."),
                                is_error: false,
                                refresh_repo: true,
                                refresh_diff: false,
                            },
                            Err(e) => MutationOutcome {
                                message: format!("Hook toggle failed: {e}"),
                                is_error: true,
                                refresh_repo: false,
                                refresh_diff: false,
                            },
                        }
                    });
                    self.load_details_extras_async(ctx_after);
                }
                UiAction::OpenAbsPathInEditor(abs_path) => {
                    // Validate path is strictly inside the inspected effective hooks directory.
                    let allowed = self.details_extras.hooks.as_ref().is_some_and(|inv| {
                        let norm_dir = crate::git::cmd::normalize_windows_path(&inv.effective_dir);
                        let norm_path = crate::git::cmd::normalize_windows_path(&abs_path);
                        norm_path.starts_with(&norm_dir)
                    });
                    if !allowed {
                        self.set_toast(
                            "Refused to open path outside the inspected Git hooks directory.",
                            true,
                        );
                    } else if let Err(e) =
                        open_in_external_editor(&self.config.external_editor, &abs_path, None)
                    {
                        self.set_toast(format!("Failed to open editor: {e}"), true);
                    }
                }
                UiAction::ApplySparseCone(dirs) => {
                    if let Some(repo) = self.focused_repo_path() {
                        let count = dirs.len();
                        self.spawn_mutation(ctx.clone(), move || {
                            match sparse_checkout_set_cone(&repo, &dirs) {
                                Ok(_) => MutationOutcome {
                                    message: format!(
                                        "Applied sparse-checkout cone ({count} directories)."
                                    ),
                                    is_error: false,
                                    refresh_repo: true,
                                    refresh_diff: true,
                                },
                                Err(e) => MutationOutcome {
                                    message: format!("Sparse-checkout failed: {e}"),
                                    is_error: true,
                                    refresh_repo: false,
                                    refresh_diff: false,
                                },
                            }
                        });
                    }
                }
                UiAction::DisableSparseCheckout => {
                    if let Some(repo) = self.focused_repo_path() {
                        self.spawn_mutation(ctx.clone(), move || {
                            match sparse_checkout_disable(&repo) {
                                Ok(_) => MutationOutcome {
                                    message: "Disabled sparse-checkout (full tree restored)."
                                        .into(),
                                    is_error: false,
                                    refresh_repo: true,
                                    refresh_diff: true,
                                },
                                Err(e) => MutationOutcome {
                                    message: format!("Disable sparse-checkout failed: {e}"),
                                    is_error: true,
                                    refresh_repo: false,
                                    refresh_diff: false,
                                },
                            }
                        });
                    }
                }
                UiAction::RunGitLfsPull => {
                    if let Some(repo) = self.focused_repo_path() {
                        self.set_toast("Running git lfs pull...", false);
                        self.spawn_mutation(ctx.clone(), move || match run_git_lfs_pull(&repo) {
                            Ok(_) => MutationOutcome {
                                message: "Git LFS pull completed.".into(),
                                is_error: false,
                                refresh_repo: true,
                                refresh_diff: true,
                            },
                            Err(e) => MutationOutcome {
                                message: format!("Git LFS pull failed: {e}"),
                                is_error: true,
                                refresh_repo: false,
                                refresh_diff: false,
                            },
                        });
                    }
                }
                UiAction::RunGitLfsPrune => {
                    if let Some(repo) = self.focused_repo_path() {
                        self.set_toast("Running git lfs prune...", false);
                        self.spawn_mutation(ctx.clone(), move || match run_git_lfs_prune(&repo) {
                            Ok(_) => MutationOutcome {
                                message: "Git LFS prune completed.".into(),
                                is_error: false,
                                refresh_repo: true,
                                refresh_diff: false,
                            },
                            Err(e) => MutationOutcome {
                                message: format!("Git LFS prune failed: {e}"),
                                is_error: true,
                                refresh_repo: false,
                                refresh_diff: false,
                            },
                        });
                    }
                }
                UiAction::ExportFormatPatch { range_or_sha } => {
                    if let Some(repo) = self.focused_repo_path()
                        && let Some(dest) = rfd::FileDialog::new()
                            .add_filter("Git Patch", &["patch", "diff"])
                            .set_file_name("changes.patch")
                            .save_file()
                    {
                        self.spawn_mutation(ctx.clone(), move || {
                            match export_format_patch(&repo, &range_or_sha, &dest) {
                                Ok(()) => MutationOutcome {
                                    message: format!("Exported patch to {}.", dest.display()),
                                    is_error: false,
                                    refresh_repo: false,
                                    refresh_diff: false,
                                },
                                Err(e) => MutationOutcome {
                                    message: format!("Export patch failed: {e}"),
                                    is_error: true,
                                    refresh_repo: false,
                                    refresh_diff: false,
                                },
                            }
                        });
                    }
                }
                UiAction::ApplyPatchFile { use_am } => {
                    if let Some(repo) = self.focused_repo_path()
                        && let Some(src) = rfd::FileDialog::new()
                            .add_filter("Git Patch", &["patch", "diff", "mbox"])
                            .pick_file()
                    {
                        self.spawn_mutation(ctx.clone(), move || {
                            let res = if use_am {
                                am_patch_file(&repo, &src, true)
                            } else {
                                apply_patch_file(&repo, &src, true, false)
                            };
                            match res {
                                Ok(_) => MutationOutcome {
                                    message: if use_am {
                                        format!("Applied mailbox patch {}.", src.display())
                                    } else {
                                        format!("Applied patch {} (--3way).", src.display())
                                    },
                                    is_error: false,
                                    refresh_repo: true,
                                    refresh_diff: true,
                                },
                                Err(e) => MutationOutcome {
                                    message: format!(
                                        "Patch apply encountered conflicts or error: {e}"
                                    ),
                                    is_error: true,
                                    refresh_repo: true,
                                    refresh_diff: true,
                                },
                            }
                        });
                    }
                }
                UiAction::ExportGitBundle { rev_range } => {
                    if let Some(repo) = self.focused_repo_path()
                        && let Some(dest) = rfd::FileDialog::new()
                            .add_filter("Git Bundle", &["bundle"])
                            .set_file_name("repo.bundle")
                            .save_file()
                    {
                        self.spawn_mutation(ctx.clone(), move || {
                            match create_git_bundle(&repo, &rev_range, &dest) {
                                Ok(_) => MutationOutcome {
                                    message: format!("Created Git bundle {}.", dest.display()),
                                    is_error: false,
                                    refresh_repo: false,
                                    refresh_diff: false,
                                },
                                Err(e) => MutationOutcome {
                                    message: format!("Create bundle failed: {e}"),
                                    is_error: true,
                                    refresh_repo: false,
                                    refresh_diff: false,
                                },
                            }
                        });
                    }
                }
                UiAction::InspectAndFetchBundle => {
                    if let Some(repo) = self.focused_repo_path()
                        && let Some(src) = rfd::FileDialog::new()
                            .add_filter("Git Bundle", &["bundle"])
                            .pick_file()
                    {
                        self.spawn_mutation(ctx.clone(), move || {
                            let heads = match list_bundle_heads(&repo, &src) {
                                Ok(h) => h,
                                Err(e) => {
                                    return MutationOutcome {
                                        message: format!("Failed to read bundle heads: {e}"),
                                        is_error: true,
                                        refresh_repo: false,
                                        refresh_diff: false,
                                    };
                                }
                            };
                            if let Err(e) = verify_git_bundle(&repo, &src) {
                                return MutationOutcome {
                                    message: format!("Bundle verification failed: {e}"),
                                    is_error: true,
                                    refresh_repo: false,
                                    refresh_diff: false,
                                };
                            }
                            let refspec = heads
                                .first()
                                .map(|(_, r)| format!("{r}:refs/heads/bundle-import"))
                                .unwrap_or_else(|| "HEAD:refs/heads/bundle-import".into());
                            match fetch_git_bundle(&repo, &src, &refspec) {
                                Ok(_) => MutationOutcome {
                                    message: format!(
                                        "Verified ({} head(s)) & fetched bundle into refs/heads/bundle-import.",
                                        heads.len()
                                    ),
                                    is_error: false,
                                    refresh_repo: true,
                                    refresh_diff: false,
                                },
                                Err(e) => MutationOutcome {
                                    message: format!("Bundle fetch failed: {e}"),
                                    is_error: true,
                                    refresh_repo: false,
                                    refresh_diff: false,
                                },
                            }
                        });
                    }
                }
            }
        }
    }

    fn load_fleet_snapshots_async(&mut self, ctx: Context) {
        let Some(root) = self.repo_path.clone() else {
            return;
        };
        let Some(dir) = AppConfig::snapshots_dir() else {
            return;
        };
        self.pointer_sync_state.snapshots.loading = true;
        let repo_gen = self.repo_gen;
        let tx = self.event_tx.clone();
        thread::spawn(move || {
            let snapshots = load_snapshots_for_repo(&dir, &root);
            let _ = tx.send(AppEvent::FleetSnapshotsLoaded {
                repo_gen,
                snapshots,
            });
            ctx.request_repaint();
        });
    }

    fn compute_snapshot_diff_async(&mut self, ctx: Context, snapshot_id: String) {
        let Some(live) = self.snapshot.clone() else {
            return;
        };
        let Some(saved) = self
            .pointer_sync_state
            .snapshots
            .snapshots
            .iter()
            .find(|s| s.id == snapshot_id)
            .cloned()
        else {
            return;
        };
        let repo_gen = self.repo_gen;
        let tx = self.event_tx.clone();
        thread::spawn(move || {
            let diff = diff_fleet_snapshot(&saved, &live);
            let _ = tx.send(AppEvent::FleetSnapshotDiffLoaded { repo_gen, diff });
            ctx.request_repaint();
        });
    }

    fn refresh_preflight_gate(&mut self, ctx: Context, include_cli_ci: bool) {
        let Some(snap) = self.snapshot.clone() else {
            return;
        };
        self.pointer_sync_state.preflight_loading = true;
        let repo_gen = self.repo_gen;
        let matrix_gen = self.matrix_gen;
        let tx = self.event_tx.clone();
        thread::spawn(move || {
            let report = evaluate_preflight_release_gate(&snap, include_cli_ci);
            let _ = tx.send(AppEvent::PreFlightGateLoaded {
                repo_gen,
                matrix_gen,
                report,
            });
            ctx.request_repaint();
        });
    }

    fn handle_conflict_action(&mut self, ctx: &Context, action: ConflictAction) {
        let Some(repo) = self.focused_repo_path() else {
            return;
        };
        match action {
            ConflictAction::SelectFile(path) => {
                self.request_conflict_detail(ctx.clone(), path);
            }
            ConflictAction::ResolveWholeFile { file, choose_ours } => {
                let side = if choose_ours { "ours" } else { "theirs" };
                let path_lbl = file.path.clone();
                self.spawn_mutation(ctx.clone(), move || {
                    match resolve_whole_file(&repo, &file, choose_ours) {
                        Ok(()) => MutationOutcome {
                            message: format!("Resolved '{path_lbl}' using {side}."),
                            is_error: false,
                            refresh_repo: true,
                            refresh_diff: true,
                        },
                        Err(e) => MutationOutcome {
                            message: format!("Resolve failed: {e}"),
                            is_error: true,
                            refresh_repo: false,
                            refresh_diff: true,
                        },
                    }
                });
            }
            ConflictAction::SaveResolvedContent {
                path,
                content,
                mark_resolved,
            } => {
                self.spawn_mutation(ctx.clone(), move || {
                    match write_resolved_file_and_stage(&repo, &path, &content, mark_resolved) {
                        Ok(()) => MutationOutcome {
                            message: format!("Saved and marked '{path}' resolved."),
                            is_error: false,
                            refresh_repo: true,
                            refresh_diff: true,
                        },
                        Err(e) => MutationOutcome {
                            message: format!("Failed to save resolution: {e}"),
                            is_error: true,
                            refresh_repo: false,
                            refresh_diff: true,
                        },
                    }
                });
            }
            ConflictAction::ResolveSubmodulePointer { file, sha } => {
                let path_lbl = file.path.clone();
                let short = crate::git::short_sha(&sha).to_string();
                self.spawn_mutation(
                    ctx.clone(),
                    move || match resolve_submodule_pointer_conflict(&repo, &file, &sha) {
                        Ok(()) => MutationOutcome {
                            message: format!("Resolved submodule '{path_lbl}' to {short}."),
                            is_error: false,
                            refresh_repo: true,
                            refresh_diff: true,
                        },
                        Err(e) => MutationOutcome {
                            message: format!("Submodule conflict resolution failed: {e}"),
                            is_error: true,
                            refresh_repo: true,
                            refresh_diff: true,
                        },
                    },
                );
            }
            ConflictAction::OpenInEditor(rel_path) => {
                let full = repo.join(&rel_path);
                if let Err(e) = open_in_external_editor(&self.config.external_editor, &full, None) {
                    self.set_toast(e.to_string(), true);
                }
            }
            ConflictAction::AbortActiveOp(op) => {
                self.spawn_mutation(ctx.clone(), move || {
                    let res = match op {
                        ActiveGitOp::Merge => abort_merge(&repo),
                        ActiveGitOp::Rebase => abort_rebase(&repo),
                        ActiveGitOp::Am => am_abort(&repo),
                        ActiveGitOp::CherryPick => abort_cherry_pick(&repo),
                        ActiveGitOp::Revert => abort_revert(&repo),
                        _ => Ok(String::new()),
                    };
                    match res {
                        Ok(_) => MutationOutcome {
                            message: format!("Aborted {}.", op.label().unwrap_or("operation")),
                            is_error: false,
                            refresh_repo: true,
                            refresh_diff: true,
                        },
                        Err(e) => MutationOutcome {
                            message: format!("Abort failed: {e}"),
                            is_error: true,
                            refresh_repo: false,
                            refresh_diff: true,
                        },
                    }
                });
            }
            ConflictAction::ContinueActiveOp(op) => {
                self.spawn_mutation(ctx.clone(), move || {
                    let res = match op {
                        ActiveGitOp::Merge => continue_merge(&repo),
                        ActiveGitOp::Rebase => continue_rebase(&repo),
                        ActiveGitOp::Am => am_continue(&repo),
                        ActiveGitOp::CherryPick => continue_cherry_pick(&repo),
                        ActiveGitOp::Revert => continue_revert(&repo),
                        _ => Ok(String::new()),
                    };
                    match res {
                        Ok(_) => MutationOutcome {
                            message: format!("Continued {}.", op.label().unwrap_or("operation")),
                            is_error: false,
                            refresh_repo: true,
                            refresh_diff: true,
                        },
                        Err(e) => MutationOutcome {
                            message: format!("Continue failed: {e}"),
                            is_error: true,
                            refresh_repo: true,
                            refresh_diff: true,
                        },
                    }
                });
            }
            ConflictAction::SkipActiveOp(op) => {
                self.spawn_mutation(ctx.clone(), move || {
                    let res = match op {
                        ActiveGitOp::Am => am_skip(&repo),
                        _ => Ok(String::new()),
                    };
                    match res {
                        Ok(_) => MutationOutcome {
                            message: format!(
                                "Skipped patch in {}.",
                                op.label().unwrap_or("operation")
                            ),
                            is_error: false,
                            refresh_repo: true,
                            refresh_diff: true,
                        },
                        Err(e) => MutationOutcome {
                            message: format!("Skip failed: {e}"),
                            is_error: true,
                            refresh_repo: true,
                            refresh_diff: true,
                        },
                    }
                });
            }
        }
    }

    fn run_diff_op<F>(&mut self, ctx: Context, op: F)
    where
        F: FnOnce(PathBuf) -> Result<(), crate::git::GitError> + Send + 'static,
    {
        let Some(repo) = self.focused_repo_path() else {
            return;
        };
        self.spawn_mutation(ctx, move || match op(repo) {
            Ok(()) => MutationOutcome {
                message: "Updated staging state.".into(),
                is_error: false,
                refresh_repo: true,
                refresh_diff: true,
            },
            Err(e) => MutationOutcome {
                message: format!("Git operation failed: {e}"),
                is_error: true,
                refresh_repo: false,
                refresh_diff: true,
            },
        });
    }

    fn handle_modal_outcomes(&mut self, ctx: &Context, outcomes: Vec<ModalOutcome>) {
        for outcome in outcomes {
            match outcome {
                ModalOutcome::AddSubmodule { url, path, branch } => {
                    if let Some(root) = self.repo_path.clone() {
                        self.set_toast(format!("Adding submodule {url}..."), false);
                        self.spawn_mutation(ctx.clone(), move || {
                            match add_submodule(&root, &url, &path, branch.as_deref()) {
                                Ok(_) => MutationOutcome {
                                    message: "Submodule added.".into(),
                                    is_error: false,
                                    refresh_repo: true,
                                    refresh_diff: true,
                                },
                                Err(e) => MutationOutcome {
                                    message: format!("Add submodule failed: {e}"),
                                    is_error: true,
                                    refresh_repo: false,
                                    refresh_diff: false,
                                },
                            }
                        });
                    }
                }
                ModalOutcome::RemoveSubmodule {
                    id,
                    name,
                    purge_git_modules,
                } => {
                    if let Some((parent_dir, rel)) = self
                        .snapshot
                        .as_ref()
                        .and_then(|s| Self::resolve_submodule_parent(s, &id))
                    {
                        self.set_toast(format!("Removing {id}..."), false);
                        self.spawn_mutation(ctx.clone(), move || {
                            match remove_submodule(&parent_dir, &rel, &name, purge_git_modules) {
                                Ok(_) => MutationOutcome {
                                    message: format!("Removed {id}."),
                                    is_error: false,
                                    refresh_repo: true,
                                    refresh_diff: true,
                                },
                                Err(e) => MutationOutcome {
                                    message: format!("Remove failed: {e}"),
                                    is_error: true,
                                    refresh_repo: true,
                                    refresh_diff: false,
                                },
                            }
                        });
                    }
                }
                ModalOutcome::DeinitSubmodule { id, force } => {
                    if let Some((parent_dir, rel)) = self
                        .snapshot
                        .as_ref()
                        .and_then(|s| Self::resolve_submodule_parent(s, &id))
                    {
                        self.set_toast(format!("Deinitializing {id}..."), false);
                        self.spawn_mutation(ctx.clone(), move || {
                            match deinit_submodule(&parent_dir, &rel, force) {
                                Ok(_) => MutationOutcome {
                                    message: format!("Deinitialized {id}."),
                                    is_error: false,
                                    refresh_repo: true,
                                    refresh_diff: true,
                                },
                                Err(e) => MutationOutcome {
                                    message: format!("Deinit failed: {e}"),
                                    is_error: true,
                                    refresh_repo: true,
                                    refresh_diff: false,
                                },
                            }
                        });
                    }
                }
                ModalOutcome::UpdateSubmoduleConfig {
                    id,
                    new_url,
                    new_branch,
                } => {
                    if new_url.is_none() && new_branch.is_none() {
                        self.set_toast("No submodule config changes to apply.", false);
                    } else if let Some((parent_dir, rel)) = self
                        .snapshot
                        .as_ref()
                        .and_then(|s| Self::resolve_submodule_parent(s, &id))
                    {
                        self.set_toast(format!("Updating config for {id}..."), false);
                        self.spawn_mutation(ctx.clone(), move || {
                            if let Some(url) = new_url
                                && let Err(e) = set_submodule_url(&parent_dir, &rel, &url)
                            {
                                return MutationOutcome {
                                    message: format!("Failed to set URL: {e}"),
                                    is_error: true,
                                    refresh_repo: true,
                                    refresh_diff: false,
                                };
                            }
                            if let Some(branch_opt) = new_branch
                                && let Err(e) =
                                    set_submodule_branch(&parent_dir, &rel, branch_opt.as_deref())
                            {
                                return MutationOutcome {
                                    message: format!("Failed to set branch: {e}"),
                                    is_error: true,
                                    refresh_repo: true,
                                    refresh_diff: false,
                                };
                            }
                            MutationOutcome {
                                message: format!("Updated config for {id}."),
                                is_error: false,
                                refresh_repo: true,
                                refresh_diff: true,
                            }
                        });
                    }
                }
                ModalOutcome::MoveSubmodule { id, new_rel_path } => {
                    if let Some((parent_dir, old_rel)) = self
                        .snapshot
                        .as_ref()
                        .and_then(|s| Self::resolve_submodule_parent(s, &id))
                    {
                        self.set_toast(format!("Moving {id} -> {new_rel_path}..."), false);
                        self.spawn_mutation(ctx.clone(), move || {
                            match move_submodule(&parent_dir, &old_rel, &new_rel_path) {
                                Ok(_) => MutationOutcome {
                                    message: format!("Moved submodule to {new_rel_path}."),
                                    is_error: false,
                                    refresh_repo: true,
                                    refresh_diff: true,
                                },
                                Err(e) => MutationOutcome {
                                    message: format!("Move failed: {e}"),
                                    is_error: true,
                                    refresh_repo: true,
                                    refresh_diff: false,
                                },
                            }
                        });
                    }
                }
                ModalOutcome::SavePreset(preset) => {
                    self.config.upsert_preset(preset);
                    self.set_toast("Saved preset.", false);
                }
                ModalOutcome::DeletePreset(id) => {
                    self.config.delete_preset(&id);
                    self.set_toast("Deleted preset.", false);
                }
                ModalOutcome::ExecuteFleetBranch { op, include_root } => {
                    let targets = self.resolve_foreach_targets(Some(include_root));
                    if targets.is_empty() {
                        self.set_toast("No targets selected for branch operation.", true);
                    } else {
                        self.set_toast(
                            format!(
                                "Running fleet branch operation across {} repo(s)...",
                                targets.len()
                            ),
                            false,
                        );
                        self.spawn_mutation(ctx.clone(), move || {
                            let results = execute_fleet_branch(&targets, &op);
                            let ok = results.iter().filter(|r| r.success).count();
                            let fail = results.len() - ok;
                            let msg = if fail == 0 {
                                format!("Fleet branch operation succeeded across {ok} repo(s).")
                            } else {
                                let first_err = results
                                    .iter()
                                    .find(|r| !r.success)
                                    .map(|r| format!("{}: {}", r.target_id, r.message))
                                    .unwrap_or_default();
                                format!("Fleet branch: {ok} ok, {fail} failed ({first_err})")
                            };
                            MutationOutcome {
                                message: msg,
                                is_error: fail > 0,
                                refresh_repo: true,
                                refresh_diff: true,
                            }
                        });
                    }
                }
                ModalOutcome::SaveWorkflow(wf) => {
                    self.config.upsert_workflow(wf);
                    self.set_toast("Saved workflow.", false);
                }
                ModalOutcome::DeleteWorkflow(id) => {
                    self.config.delete_workflow(&id);
                    self.set_toast("Deleted workflow.", false);
                }
                ModalOutcome::CreateBranch {
                    name,
                    start_point,
                    checkout,
                } => {
                    if !self.is_focused_uninitialized()
                        && let Some(repo) = self.focused_repo_path()
                    {
                        self.spawn_mutation(ctx.clone(), move || {
                            match create_branch(&repo, &name, start_point.as_deref(), checkout) {
                                Ok(_) => MutationOutcome {
                                    message: format!("Created branch '{name}'."),
                                    is_error: false,
                                    refresh_repo: true,
                                    refresh_diff: true,
                                },
                                Err(e) => MutationOutcome {
                                    message: format!("Create branch failed: {e}"),
                                    is_error: true,
                                    refresh_repo: false,
                                    refresh_diff: false,
                                },
                            }
                        });
                    }
                }
                ModalOutcome::RenameBranch { old_name, new_name } => {
                    if !self.is_focused_uninitialized()
                        && let Some(repo) = self.focused_repo_path()
                    {
                        self.spawn_mutation(ctx.clone(), move || {
                            match rename_branch(&repo, &old_name, &new_name) {
                                Ok(_) => MutationOutcome {
                                    message: format!("Renamed '{old_name}' -> '{new_name}'."),
                                    is_error: false,
                                    refresh_repo: true,
                                    refresh_diff: true,
                                },
                                Err(e) => MutationOutcome {
                                    message: format!("Rename branch failed: {e}"),
                                    is_error: true,
                                    refresh_repo: false,
                                    refresh_diff: false,
                                },
                            }
                        });
                    }
                }
                ModalOutcome::MergeBranch { source_branch } => {
                    if !self.is_focused_uninitialized()
                        && let Some(repo) = self.focused_repo_path()
                    {
                        self.spawn_mutation(ctx.clone(), move || {
                            match merge_branch(&repo, &source_branch) {
                                Ok(_) => MutationOutcome {
                                    message: format!("Merged '{source_branch}' into HEAD."),
                                    is_error: false,
                                    refresh_repo: true,
                                    refresh_diff: true,
                                },
                                Err(e) => MutationOutcome {
                                    message: format!("Merge failed: {e}"),
                                    is_error: true,
                                    refresh_repo: true,
                                    refresh_diff: true,
                                },
                            }
                        });
                    }
                }
                ModalOutcome::RequestDeleteBranch { branch, force } => {
                    self.handle_actions(ctx, vec![UiAction::RequestDeleteBranch { branch, force }]);
                }
                ModalOutcome::SaveRemote { is_edit, name, url } => {
                    if !self.is_focused_uninitialized()
                        && let Some(repo) = self.focused_repo_path()
                    {
                        self.spawn_mutation(ctx.clone(), move || {
                            let res = if is_edit {
                                set_remote_url(&repo, &name, &url)
                            } else {
                                add_remote(&repo, &name, &url)
                            };
                            match res {
                                Ok(()) => MutationOutcome {
                                    message: format!("Saved remote '{name}'."),
                                    is_error: false,
                                    refresh_repo: false,
                                    refresh_diff: true,
                                },
                                Err(e) => MutationOutcome {
                                    message: format!("Save remote failed: {e}"),
                                    is_error: true,
                                    refresh_repo: false,
                                    refresh_diff: false,
                                },
                            }
                        });
                    }
                }
                ModalOutcome::CreateTag {
                    name,
                    message,
                    target_ref,
                } => {
                    if !self.is_focused_uninitialized()
                        && let Some(repo) = self.focused_repo_path()
                    {
                        self.spawn_mutation(ctx.clone(), move || {
                            match create_tag(
                                &repo,
                                &name,
                                message.as_deref(),
                                target_ref.as_deref(),
                            ) {
                                Ok(_) => MutationOutcome {
                                    message: format!("Created tag '{name}'."),
                                    is_error: false,
                                    refresh_repo: false,
                                    refresh_diff: true,
                                },
                                Err(e) => MutationOutcome {
                                    message: format!("Create tag failed: {e}"),
                                    is_error: true,
                                    refresh_repo: false,
                                    refresh_diff: false,
                                },
                            }
                        });
                    }
                }
                ModalOutcome::SaveGroup(name) => {
                    if let Some(root) = self.repo_path.clone() {
                        let mut members: Vec<String> =
                            self.tree_state.selected_ids.iter().cloned().collect();
                        members.sort();
                        if !members.is_empty() {
                            self.config.upsert_group(
                                &root,
                                SubmoduleGroup {
                                    name: name.clone(),
                                    member_ids: members,
                                },
                            );
                            self.set_toast(format!("Saved local group @{name}."), false);
                        }
                    }
                }
                ModalOutcome::ConfirmedAction(act) => {
                    self.handle_actions(ctx, vec![act]);
                }
                ModalOutcome::PreviewTheme { mode, zoom } => {
                    theme::apply_theme(ctx, mode, zoom);
                }
                ModalOutcome::SaveSettings(draft) => {
                    self.config.theme_mode = draft.theme_mode;
                    self.config.dark_mode =
                        !matches!(draft.theme_mode, crate::config::ThemeMode::CrispLight);
                    self.config.ui_zoom = draft.ui_zoom.clamp(0.8, 1.6);
                    self.config.default_shell = draft.default_shell;
                    self.config.default_concurrency = draft.default_concurrency.clamp(1, 16);
                    self.config.external_editor = draft.external_editor.trim().to_string();
                    self.config.commit_templates = draft.commit_templates;
                    self.config.default_worktree_copy_patterns = draft
                        .default_worktree_patterns_text
                        .lines()
                        .flat_map(|l| l.split(','))
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                    self.config.diff_syntax_highlighting = draft.diff_syntax_highlighting;
                    self.config.verify_signatures_batch = draft.verify_signatures_batch;
                    self.config.keybindings = draft.keybindings;
                    if let Some(root) = &self.repo_path {
                        let key = normalize_repo_key(root);
                        let cmd = draft.worktree_setup_hook_command.trim().to_string();
                        if cmd.is_empty() && !draft.worktree_setup_hook_enabled {
                            self.config.worktree_setup_hooks.remove(&key);
                        } else {
                            self.config.worktree_setup_hooks.insert(
                                key,
                                WorktreeSetupHook {
                                    command: cmd,
                                    shell: draft.worktree_setup_hook_shell,
                                    enabled: draft.worktree_setup_hook_enabled,
                                },
                            );
                        }
                    }
                    self.foreach_state.shell = self.config.default_shell;
                    self.foreach_state.max_workers = self.config.default_concurrency;
                    self.config.save();
                    theme::apply_theme(ctx, self.config.theme_mode, self.config.ui_zoom);
                    self.set_toast("Saved settings.", false);
                }
            }
        }
    }

    fn handle_branch_worktree_actions(
        &mut self,
        ctx: &Context,
        bw_actions: Vec<BranchWorktreeAction>,
    ) {
        for act in bw_actions {
            match act {
                BranchWorktreeAction::Refresh => {
                    self.load_branches_and_worktrees_for_focus(ctx.clone());
                }
                BranchWorktreeAction::OpenCreateBranchModal => {
                    self.handle_actions(ctx, vec![UiAction::OpenCreateBranchModal]);
                }
                BranchWorktreeAction::CheckoutLocalBranch(branch) => {
                    let Some(repo) = self.focused_repo_path() else {
                        continue;
                    };
                    self.handle_actions(
                        ctx,
                        vec![UiAction::CheckoutBranch {
                            repo_path: repo,
                            branch,
                        }],
                    );
                }
                BranchWorktreeAction::CheckoutRemoteBranch {
                    remote_ref,
                    default_local_name,
                } => {
                    let Some(repo) = self.focused_repo_path() else {
                        continue;
                    };
                    self.spawn_mutation(ctx.clone(), move || {
                        match checkout_remote_branch(&repo, &remote_ref, Some(&default_local_name))
                        {
                            Ok(_) => MutationOutcome {
                                message: format!(
                                    "Checked out '{default_local_name}' tracking '{remote_ref}'."
                                ),
                                is_error: false,
                                refresh_repo: true,
                                refresh_diff: true,
                            },
                            Err(e) => MutationOutcome {
                                message: format!("Checkout remote branch failed: {e}"),
                                is_error: true,
                                refresh_repo: false,
                                refresh_diff: false,
                            },
                        }
                    });
                }
                BranchWorktreeAction::OpenManageBranchModal(branch) => {
                    self.handle_actions(ctx, vec![UiAction::OpenManageBranchModal { branch }]);
                }
                BranchWorktreeAction::RebaseOnto(onto) => {
                    let Some(repo) = self.focused_repo_path() else {
                        continue;
                    };
                    self.spawn_mutation(ctx.clone(), move || match rebase_branch(&repo, &onto) {
                        Ok(_) => MutationOutcome {
                            message: format!("Rebased current branch onto '{onto}'."),
                            is_error: false,
                            refresh_repo: true,
                            refresh_diff: true,
                        },
                        Err(e) => MutationOutcome {
                            message: format!("Rebase onto '{onto}' failed: {e}"),
                            is_error: true,
                            refresh_repo: true,
                            refresh_diff: true,
                        },
                    });
                }
                BranchWorktreeAction::AbortRebase => {
                    let Some(repo) = self.focused_repo_path() else {
                        continue;
                    };
                    self.spawn_mutation(ctx.clone(), move || match abort_rebase(&repo) {
                        Ok(_) => MutationOutcome {
                            message: "Aborted rebase.".into(),
                            is_error: false,
                            refresh_repo: true,
                            refresh_diff: true,
                        },
                        Err(e) => MutationOutcome {
                            message: format!("Abort rebase failed: {e}"),
                            is_error: true,
                            refresh_repo: false,
                            refresh_diff: false,
                        },
                    });
                }
                BranchWorktreeAction::ContinueRebase => {
                    let Some(repo) = self.focused_repo_path() else {
                        continue;
                    };
                    self.spawn_mutation(ctx.clone(), move || match continue_rebase(&repo) {
                        Ok(_) => MutationOutcome {
                            message: "Continued rebase.".into(),
                            is_error: false,
                            refresh_repo: true,
                            refresh_diff: true,
                        },
                        Err(e) => MutationOutcome {
                            message: format!("Continue rebase failed: {e}"),
                            is_error: true,
                            refresh_repo: true,
                            refresh_diff: true,
                        },
                    });
                }
                BranchWorktreeAction::MergeBranch(source_branch) => {
                    self.handle_modal_outcomes(
                        ctx,
                        vec![ModalOutcome::MergeBranch { source_branch }],
                    );
                }
                BranchWorktreeAction::RequestDeleteLocalBranch { branch, force } => {
                    self.handle_actions(ctx, vec![UiAction::RequestDeleteBranch { branch, force }]);
                }
                BranchWorktreeAction::RequestDeleteRemoteBranch { remote, branch } => {
                    let Some(repo_path) = self.focused_repo_path() else {
                        continue;
                    };
                    self.modals.confirm.open = true;
                    self.modals.confirm.title = "Delete Remote Branch".into();
                    self.modals.confirm.message = format!(
                        "Permanently delete branch '{branch}' from remote '{remote}'?\nThis pushes a deletion to the remote server."
                    );
                    self.modals.confirm.pending_action =
                        Some(UiAction::DeleteRemoteBranchConfirmed {
                            repo_path,
                            remote,
                            branch,
                        });
                }
                BranchWorktreeAction::OpenSetUpstreamModal {
                    branch,
                    current_upstream,
                } => {
                    self.worktree_modals.set_upstream = SetUpstreamModal {
                        open: true,
                        branch,
                        upstream: current_upstream.unwrap_or_default(),
                    };
                }
                BranchWorktreeAction::OpenAddWorktreeModal { preset_branch } => {
                    self.open_add_worktree_modal(preset_branch);
                }
                BranchWorktreeAction::OpenWorktreeInSubFlow(path) => {
                    self.open_repo(ctx.clone(), path);
                }
                BranchWorktreeAction::OpenWorktreeInNewTab(path) => {
                    self.open_repo_in_new_tab(ctx.clone(), path);
                }
                BranchWorktreeAction::OpenWorktreeInExplorer(path) => {
                    open_in_file_explorer(&path);
                }
                BranchWorktreeAction::OpenWorktreeInTerminal(path) => {
                    open_in_terminal(&path);
                }
                BranchWorktreeAction::OpenLockWorktreeModal(path) => {
                    self.worktree_modals.lock_wt = LockWorktreeModal {
                        open: true,
                        path,
                        reason: String::new(),
                    };
                }
                BranchWorktreeAction::UnlockWorktree(path) => {
                    let Some(repo) = self.focused_repo_path() else {
                        continue;
                    };
                    self.spawn_mutation(ctx.clone(), move || match unlock_worktree(&repo, &path) {
                        Ok(_) => MutationOutcome {
                            message: format!("Unlocked worktree '{}'.", path.display()),
                            is_error: false,
                            refresh_repo: true,
                            refresh_diff: false,
                        },
                        Err(e) => MutationOutcome {
                            message: format!("Unlock worktree failed: {e}"),
                            is_error: true,
                            refresh_repo: false,
                            refresh_diff: false,
                        },
                    });
                }
                BranchWorktreeAction::OpenMoveWorktreeModal(source_path) => {
                    let new_parent_dir = source_path
                        .parent()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default();
                    let new_folder_name = source_path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    self.worktree_modals.move_wt = MoveWorktreeModal {
                        open: true,
                        source_path,
                        new_parent_dir,
                        new_folder_name,
                    };
                }
                BranchWorktreeAction::OpenRecycleWorktreeModal {
                    path,
                    current_branch,
                } => {
                    self.worktree_modals.recycle_wt = RecycleWorktreeModal {
                        open: true,
                        path,
                        current_branch,
                        new_branch: String::new(),
                        start_point: String::new(),
                    };
                }
                BranchWorktreeAction::OpenFleetWorktreeModal => {
                    self.handle_actions(ctx, vec![UiAction::OpenFleetWorktreeModal]);
                }
                BranchWorktreeAction::SweepMergedWorktrees => {
                    let Some(repo) = self.focused_repo_path() else {
                        continue;
                    };
                    let sweep_targets: Vec<(String, PathBuf, PathBuf)> = self
                        .branches_state
                        .worktrees
                        .iter()
                        .filter(|w| {
                            let key = normalize_repo_key(&w.path);
                            let is_dirty = self
                                .branches_state
                                .worktree_badges
                                .get(&key)
                                .or_else(|| self.root_worktree_badges.get(&key))
                                .is_some_and(|b| b.dirty_count > 0);
                            !w.is_main
                                && !w.is_current
                                && !w.locked
                                && !w.prunable
                                && !is_dirty
                                && matches!(
                                    self.branches_state.worktree_branch_health.get(&key),
                                    Some(
                                        WorktreeBranchHealth::MergedIntoDefault
                                            | WorktreeBranchHealth::UpstreamGone
                                    )
                                )
                        })
                        .map(|w| (w.folder_name(), repo.clone(), w.path.clone()))
                        .collect();
                    if sweep_targets.is_empty() {
                        self.set_toast("No clean merged/gone worktrees to sweep.", false);
                        continue;
                    }
                    self.spawn_mutation(ctx.clone(), move || {
                        let results = execute_fleet_worktree_remove(sweep_targets, false);
                        let ok = results.iter().filter(|r| r.success).count();
                        let fail = results.len() - ok;
                        MutationOutcome {
                            message: if fail == 0 {
                                format!("Swept {ok} merged/gone worktree(s).")
                            } else {
                                format!(
                                    "Swept {ok} worktree(s); {fail} skipped/blocked (unpushed or dirty)."
                                )
                            },
                            is_error: fail > 0 && ok == 0,
                            refresh_repo: ok > 0,
                            refresh_diff: false,
                        }
                    });
                }
                BranchWorktreeAction::OpenRemoveWorktreeModal {
                    path,
                    branch,
                    locked,
                } => {
                    let safety_report = self
                        .branches_state
                        .worktree_safety
                        .get(&normalize_repo_key(&path))
                        .cloned();
                    self.worktree_modals.remove_wt = RemoveWorktreeModal {
                        open: true,
                        path,
                        branch,
                        locked,
                        force: false,
                        safety_report,
                    };
                }
                BranchWorktreeAction::PruneWorktrees => {
                    self.handle_actions(ctx, vec![UiAction::PruneWorktrees]);
                }
                BranchWorktreeAction::RepairWorktrees => {
                    let Some(repo) = self.focused_repo_path() else {
                        continue;
                    };
                    self.spawn_mutation(ctx.clone(), move || match repair_worktrees(&repo) {
                        Ok(_) => MutationOutcome {
                            message: "Repaired worktree administrative links.".into(),
                            is_error: false,
                            refresh_repo: true,
                            refresh_diff: false,
                        },
                        Err(e) => MutationOutcome {
                            message: format!("Worktree repair failed: {e}"),
                            is_error: true,
                            refresh_repo: false,
                            refresh_diff: false,
                        },
                    });
                }
                BranchWorktreeAction::CompareWithHead(branch) => {
                    self.active_tab = WorkspaceTab::History;
                    self.history_state.sub_view = HistorySubView::Compare;
                    self.history_state.compare.base_ref = branch;
                    self.history_state.compare.head_ref = "HEAD".to_string();
                    self.history_state.compare.three_dot = true;
                    self.run_ref_compare(ctx.clone());
                }
            }
        }
    }

    fn handle_worktree_modal_outcomes(
        &mut self,
        ctx: &Context,
        outcomes: Vec<WorktreeModalOutcome>,
    ) {
        for outcome in outcomes {
            match outcome {
                WorktreeModalOutcome::AddWorktree {
                    opts,
                    open_after_create,
                    open_in_new_tab,
                    copy_patterns,
                    submodule_policy,
                    run_setup_hook,
                } => {
                    let Some(repo) = self.focused_repo_path() else {
                        continue;
                    };
                    if !copy_patterns.is_empty() {
                        self.config
                            .set_worktree_patterns_for(&repo, copy_patterns.clone());
                    }
                    let setup_hook = if run_setup_hook {
                        self.config.worktree_setup_hook_for(&repo).cloned()
                    } else {
                        None
                    };
                    let branch_label = match &opts.mode {
                        crate::git::worktree::WorktreeAddMode::NewBranch { branch, .. }
                        | crate::git::worktree::WorktreeAddMode::ExistingBranch { branch } => {
                            branch.clone()
                        }
                        crate::git::worktree::WorktreeAddMode::DetachedHead { .. } => {
                            "HEAD".to_string()
                        }
                    };
                    self.pending_mutations += 1;
                    self.sync_watcher_pause();
                    let repo_gen = self.repo_gen;
                    let tx = self.event_tx.clone();
                    let ctx_bg = ctx.clone();
                    thread::spawn(move || {
                        let result =
                            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                let mut res = add_worktree(&repo, &opts)?;
                                if opts.init_submodules
                                    && let Ok(outcomes) = apply_worktree_submodule_branch_policy(
                                        &res.path,
                                        &submodule_policy,
                                    )
                                {
                                    let failed = outcomes.iter().filter(|o| !o.ok).count();
                                    if failed > 0 {
                                        let note = format!(
                                            "Submodule branch policy had {failed} failure(s)."
                                        );
                                        res.warning = match res.warning {
                                            Some(w) => Some(format!("{w}\n{note}")),
                                            None => Some(note),
                                        };
                                    }
                                }
                                if !copy_patterns.is_empty() {
                                    let seed = copy_ignored_files_to_worktree(
                                        &repo,
                                        &res.path,
                                        &copy_patterns,
                                    );
                                    if !seed.skipped.is_empty() && seed.copied.is_empty() {
                                        let note = format!(
                                            "Seeded 0 ignored files ({} skipped).",
                                            seed.skipped.len()
                                        );
                                        res.warning = match res.warning {
                                            Some(w) => Some(format!("{w}\n{note}")),
                                            None => Some(note),
                                        };
                                    }
                                }
                                if let Some(hook) = setup_hook.as_ref().filter(|h| h.enabled) {
                                    let cancel = Arc::new(AtomicBool::new(false));
                                    if let Ok(code) = run_worktree_setup_hook(
                                        &res.path,
                                        &repo,
                                        &branch_label,
                                        hook,
                                        cancel,
                                        |_| {},
                                    ) && code != Some(0)
                                    {
                                        let note = format!(
                                            "Post-create setup hook exited with code {code:?}."
                                        );
                                        res.warning = match res.warning {
                                            Some(w) => Some(format!("{w}\n{note}")),
                                            None => Some(note),
                                        };
                                    }
                                }
                                Ok::<AddWorktreeResult, crate::git::GitError>(res)
                            })) {
                                Ok(r) => r.map_err(|e| e.to_string()),
                                Err(_) => Err("Internal panic during worktree creation.".into()),
                            };
                        let _ = tx.send(AppEvent::WorktreeAdded {
                            repo_gen,
                            open_after_create,
                            open_in_new_tab,
                            result,
                        });
                        ctx_bg.request_repaint();
                    });
                }
                WorktreeModalOutcome::SpinOutWorktree {
                    opts,
                    open_after_create,
                    open_in_new_tab,
                    copy_patterns,
                    include_untracked,
                    from_stash_ref,
                    submodule_policy,
                    run_setup_hook,
                } => {
                    let Some(repo) = self.focused_repo_path() else {
                        continue;
                    };
                    if !copy_patterns.is_empty() {
                        self.config
                            .set_worktree_patterns_for(&repo, copy_patterns.clone());
                    }
                    let setup_hook = if run_setup_hook {
                        self.config.worktree_setup_hook_for(&repo).cloned()
                    } else {
                        None
                    };
                    let branch_label = match &opts.mode {
                        crate::git::worktree::WorktreeAddMode::NewBranch { branch, .. }
                        | crate::git::worktree::WorktreeAddMode::ExistingBranch { branch } => {
                            branch.clone()
                        }
                        crate::git::worktree::WorktreeAddMode::DetachedHead { .. } => {
                            "HEAD".to_string()
                        }
                    };
                    let init_subs = opts.init_submodules;
                    self.pending_mutations += 1;
                    self.sync_watcher_pause();
                    let repo_gen = self.repo_gen;
                    let tx = self.event_tx.clone();
                    let ctx_bg = ctx.clone();
                    let spin_opts = SpinOutOptions {
                        add_opts: opts,
                        copy_patterns,
                        include_untracked,
                        from_existing_stash: from_stash_ref,
                    };
                    thread::spawn(move || {
                        let result =
                            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                let (mut res, _) = spin_out_to_worktree(&repo, &spin_opts)?;
                                if init_subs {
                                    let _ = apply_worktree_submodule_branch_policy(
                                        &res.path,
                                        &submodule_policy,
                                    );
                                }
                                if let Some(hook) = setup_hook.as_ref().filter(|h| h.enabled) {
                                    let cancel = Arc::new(AtomicBool::new(false));
                                    if let Ok(code) = run_worktree_setup_hook(
                                        &res.path,
                                        &repo,
                                        &branch_label,
                                        hook,
                                        cancel,
                                        |_| {},
                                    ) && code != Some(0)
                                    {
                                        let note = format!(
                                            "Post-create setup hook exited with code {code:?}."
                                        );
                                        res.warning = match res.warning {
                                            Some(w) => Some(format!("{w}\n{note}")),
                                            None => Some(note),
                                        };
                                    }
                                }
                                Ok::<AddWorktreeResult, crate::git::GitError>(res)
                            })) {
                                Ok(r) => r.map_err(|e| e.to_string()),
                                Err(_) => Err("Internal panic during worktree spin-out.".into()),
                            };
                        let _ = tx.send(AppEvent::WorktreeAdded {
                            repo_gen,
                            open_after_create,
                            open_in_new_tab,
                            result,
                        });
                        ctx_bg.request_repaint();
                    });
                }
                WorktreeModalOutcome::MoveWorktree {
                    source_path,
                    new_parent,
                    new_folder_name,
                } => {
                    let Some(repo) = self.focused_repo_path() else {
                        continue;
                    };
                    self.spawn_mutation(ctx.clone(), move || {
                        match move_worktree(&repo, &source_path, &new_parent, &new_folder_name) {
                            Ok(dest) => MutationOutcome {
                                message: format!("Moved worktree to '{}'.", dest.display()),
                                is_error: false,
                                refresh_repo: true,
                                refresh_diff: false,
                            },
                            Err(e) => MutationOutcome {
                                message: format!("Move worktree failed: {e}"),
                                is_error: true,
                                refresh_repo: false,
                                refresh_diff: false,
                            },
                        }
                    });
                }
                WorktreeModalOutcome::LockWorktree { path, reason } => {
                    let Some(repo) = self.focused_repo_path() else {
                        continue;
                    };
                    self.spawn_mutation(ctx.clone(), move || {
                        match lock_worktree(&repo, &path, reason.as_deref()) {
                            Ok(_) => MutationOutcome {
                                message: format!("Locked worktree '{}'.", path.display()),
                                is_error: false,
                                refresh_repo: true,
                                refresh_diff: false,
                            },
                            Err(e) => MutationOutcome {
                                message: format!("Lock worktree failed: {e}"),
                                is_error: true,
                                refresh_repo: false,
                                refresh_diff: false,
                            },
                        }
                    });
                }
                WorktreeModalOutcome::RemoveWorktree {
                    path,
                    force,
                    force_locked,
                } => {
                    let Some(repo) = self.focused_repo_path() else {
                        continue;
                    };
                    if normalize_repo_key(&path) == normalize_repo_key(&repo) {
                        self.set_toast(
                            "Switch to another worktree before removing the currently open worktree.",
                            true,
                        );
                        continue;
                    }
                    self.spawn_mutation(ctx.clone(), move || {
                        match remove_worktree(&repo, &path, force, force_locked) {
                            Ok(_) => MutationOutcome {
                                message: format!("Removed worktree '{}'.", path.display()),
                                is_error: false,
                                refresh_repo: true,
                                refresh_diff: false,
                            },
                            Err(e) => MutationOutcome {
                                message: format!("Remove worktree failed: {e}"),
                                is_error: true,
                                refresh_repo: false,
                                refresh_diff: false,
                            },
                        }
                    });
                }
                WorktreeModalOutcome::SetUpstream { branch, upstream } => {
                    let Some(repo) = self.focused_repo_path() else {
                        continue;
                    };
                    self.spawn_mutation(ctx.clone(), move || {
                        match set_branch_upstream(&repo, &branch, upstream.as_deref()) {
                            Ok(_) => MutationOutcome {
                                message: match &upstream {
                                    Some(u) => format!("Set upstream of '{branch}' to '{u}'."),
                                    None => format!("Unset upstream for '{branch}'."),
                                },
                                is_error: false,
                                refresh_repo: true,
                                refresh_diff: false,
                            },
                            Err(e) => MutationOutcome {
                                message: format!("Update upstream failed: {e}"),
                                is_error: true,
                                refresh_repo: false,
                                refresh_diff: false,
                            },
                        }
                    });
                }
                WorktreeModalOutcome::RecycleWorktree {
                    path,
                    new_branch,
                    start_point,
                } => {
                    let Some(repo) = self.focused_repo_path() else {
                        continue;
                    };
                    let active_root = self.repo_path.clone();
                    self.spawn_mutation(ctx.clone(), move || {
                        match recycle_worktree(
                            &repo,
                            &path,
                            &new_branch,
                            start_point.as_deref(),
                            active_root.as_deref(),
                        ) {
                            Ok(_) => MutationOutcome {
                                message: format!(
                                    "Recycled worktree '{}' onto branch '{new_branch}'.",
                                    path.display()
                                ),
                                is_error: false,
                                refresh_repo: true,
                                refresh_diff: false,
                            },
                            Err(e) => MutationOutcome {
                                message: format!("Recycle worktree failed: {e}"),
                                is_error: true,
                                refresh_repo: false,
                                refresh_diff: false,
                            },
                        }
                    });
                }
                WorktreeModalOutcome::FleetWorktreeAdd {
                    parent_dir,
                    folder_prefix,
                    branch,
                    start_point,
                    create_new_branch,
                } => {
                    let targets = self.resolve_foreach_targets(Some(false));
                    let workers = self.config.default_concurrency.max(1);
                    let req = FleetWorktreeRequest {
                        targets,
                        parent_dir,
                        folder_prefix,
                        branch,
                        start_point,
                        create_new_branch,
                    };
                    self.spawn_mutation(ctx.clone(), move || {
                        let results = execute_fleet_worktree_add(&req, workers);
                        let ok = results.iter().filter(|r| r.success).count();
                        let fail = results.len() - ok;
                        MutationOutcome {
                            message: if fail == 0 {
                                format!("Created {ok} fleet worktree(s).")
                            } else {
                                let first_err = results
                                    .iter()
                                    .find(|r| !r.success)
                                    .map(|r| format!("{}: {}", r.target_id, r.message))
                                    .unwrap_or_default();
                                format!(
                                    "Fleet worktrees: {ok} succeeded, {fail} failed ({first_err})."
                                )
                            },
                            is_error: fail > 0 && ok == 0,
                            refresh_repo: ok > 0,
                            refresh_diff: false,
                        }
                    });
                }
            }
        }
    }
}

impl eframe::App for SubFlowApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.render_ui(ui);
    }
}

impl SubFlowApp {
    fn open_settings_modal(&mut self) {
        let active_hook = self
            .repo_path
            .as_ref()
            .and_then(|root| {
                self.config
                    .worktree_setup_hooks
                    .get(&normalize_repo_key(root))
            })
            .cloned();
        self.modals.settings.draft = SettingsDraft {
            theme_mode: self.config.theme_mode,
            original_theme_mode: self.config.theme_mode,
            ui_zoom: self.config.ui_zoom,
            original_ui_zoom: self.config.ui_zoom,
            default_shell: self.config.default_shell,
            default_concurrency: self.config.default_concurrency,
            external_editor: self.config.external_editor.clone(),
            commit_templates: self.config.commit_templates.clone(),
            default_worktree_patterns_text: self.config.default_worktree_copy_patterns.join("\n"),
            new_template_name: String::new(),
            new_template_body: String::new(),
            diff_syntax_highlighting: self.config.diff_syntax_highlighting,
            verify_signatures_batch: self.config.verify_signatures_batch,
            worktree_setup_hook_enabled: active_hook.as_ref().is_some_and(|h| h.enabled),
            worktree_setup_hook_command: active_hook
                .as_ref()
                .map(|h| h.command.clone())
                .unwrap_or_default(),
            worktree_setup_hook_shell: active_hook
                .as_ref()
                .map(|h| h.shell)
                .unwrap_or(ShellMode::PowerShell),
            keybindings: self.config.keybindings.clone(),
            recording_shortcut: None,
        };
        self.modals.settings.open = true;
    }

    fn apply_selected_lines_to_diff(diff_state: &mut DiffUiState, select_lines: &[usize]) {
        if select_lines.is_empty() {
            return;
        }
        if let Some(parsed) = diff_state.parsed_diff.as_ref() {
            if let Some(hunk) = parsed.hunks.first() {
                let selectable: Vec<usize> = hunk
                    .lines
                    .iter()
                    .enumerate()
                    .filter_map(|(idx, line)| {
                        matches!(
                            line.kind,
                            ParsedLineKind::Addition | ParsedLineKind::Deletion
                        )
                        .then_some(idx)
                    })
                    .collect();
                let all_direct = select_lines.iter().all(|idx| {
                    hunk.lines.get(*idx).is_some_and(|l| {
                        matches!(l.kind, ParsedLineKind::Addition | ParsedLineKind::Deletion)
                    })
                });
                let entry = diff_state.selected_lines.entry(hunk.index).or_default();
                if all_direct {
                    for &idx in select_lines {
                        entry.insert(idx);
                    }
                } else {
                    for &k in select_lines {
                        if let Some(&line_idx) = selectable.get(k) {
                            entry.insert(line_idx);
                        }
                    }
                }
            }
        } else {
            let entry = diff_state.selected_lines.entry(0).or_default();
            for &idx in select_lines {
                entry.insert(idx);
            }
        }
    }

    fn deterministic_doc_targets(&self) -> Vec<ForeachTarget> {
        if let Some(snap) = &self.snapshot {
            let mut targets: Vec<ForeachTarget> = snap
                .flat_submodules
                .iter()
                .filter(|n| n.state != InitState::Uninitialized)
                .map(|n| ForeachTarget::from_submodule(&snap.root_path, n))
                .collect();
            if !targets.is_empty() {
                return targets;
            }
            targets.push(ForeachTarget::from_root(
                &snap.root_path,
                &snap.repo_name,
                &snap.head_sha,
            ));
            return targets;
        }
        let root = PathBuf::from(r"C:\dev\workspaces\demo-app");
        let make = |id: &str, sha: &str, dirty: bool, detached: bool| ForeachTarget {
            id: id.into(),
            name: id.into(),
            sm_path: id.into(),
            abs_path: root.join(id),
            sha1: sha.into(),
            toplevel: root.clone(),
            tracked_branch: Some("main".into()),
            is_dirty: dirty,
            is_detached: detached,
        };
        vec![
            make("libs/core", "a1b2c3d", false, false),
            make("libs/core/vendor/math-kit", "b2c3d4e", false, false),
            make("libs/ui-kit", "c3d4e5f", true, false),
            make("libs/auth", "d4e5f60", false, false),
            make("libs/analytics", "e5f6071", false, true),
        ]
    }

    fn seed_deterministic_foreach_run(&mut self) {
        let targets = self.deterministic_doc_targets();
        let now = Instant::now();
        let started_at = now.checked_sub(Duration::from_millis(340)).unwrap_or(now);
        let durations_ms: [u64; 6] = [48, 72, 64, 53, 81, 41];

        let mut target_results = Vec::with_capacity(targets.len());
        let mut combined_log = VecDeque::new();

        for (idx, target) in targets.into_iter().enumerate() {
            let dur = Duration::from_millis(durations_ms[idx % durations_ms.len()]);
            let mut lines = VecDeque::new();
            let header = if target.is_detached {
                "## HEAD (no branch)".to_string()
            } else if target.id.ends_with("auth") {
                "## main...origin/main [ahead 1]".to_string()
            } else {
                "## main...origin/main".to_string()
            };
            let line0 = LogLine {
                stream: LogStream::Stdout,
                text: header,
            };
            combined_log.push_back((target.id.clone(), line0.clone()));
            lines.push_back(line0);

            if target.id.ends_with("ui-kit") || target.is_dirty {
                for extra in ["M  src/theme.rs", " M src/button.rs", "?? src/badge.rs"] {
                    let l = LogLine {
                        stream: LogStream::Stdout,
                        text: extra.into(),
                    };
                    combined_log.push_back((target.id.clone(), l.clone()));
                    lines.push_back(l);
                }
            }

            target_results.push(TargetRunResult {
                target,
                status: TargetStatus::Succeeded,
                started_at: Some(started_at),
                duration: Some(dur),
                lines,
                truncated_lines: 0,
            });
        }

        let first_id = target_results.first().map(|t| t.target.id.clone());
        let run_id = self.next_run_id;
        self.next_run_id += 1;

        self.foreach_state.command = "git status -sb".into();
        self.foreach_state.shell = ShellMode::DirectGit;
        self.foreach_state.selected_output_target = first_id;
        self.foreach_state.selected_pipeline_step = None;
        self.last_run = Some(ForeachRunState {
            run_id,
            command: "git status -sb".into(),
            shell: ShellMode::DirectGit,
            mode: ExecutionMode::Parallel {
                max_workers: self.foreach_state.max_workers.max(1),
            },
            dry_run: false,
            started_at,
            finished_at: Some(now),
            targets: target_results,
            combined_log,
            combined_truncated_lines: 0,
        });
        self.active_run_is_pipeline = false;
        self.active_tab = WorkspaceTab::ForeachOutput;

        let (group_root, member_ids) = if let Some(snap) = &self.snapshot {
            let preferred: Vec<String> = snap
                .flat_submodules
                .iter()
                .filter(|n| {
                    n.id.contains("core") || n.id.contains("auth") || n.id.contains("math-kit")
                })
                .map(|n| n.id.clone())
                .collect();
            let members = if preferred.is_empty() {
                snap.flat_submodules
                    .iter()
                    .take(3)
                    .map(|n| n.id.clone())
                    .collect()
            } else {
                preferred
            };
            (snap.root_path.clone(), members)
        } else {
            (
                self.repo_path
                    .clone()
                    .unwrap_or_else(|| PathBuf::from(r"C:\dev\workspaces\demo-app")),
                vec![
                    "libs/core".into(),
                    "libs/core/vendor/math-kit".into(),
                    "libs/auth".into(),
                ],
            )
        };
        if !member_ids.is_empty() {
            self.config.upsert_group(
                &group_root,
                SubmoduleGroup {
                    name: "core-team".into(),
                    member_ids,
                },
            );
        }
    }

    fn seed_deterministic_pipeline_run(&mut self) {
        let pipeline = default_workflows()
            .into_iter()
            .find(|w| w.id == "wf-sync-tracked")
            .unwrap_or_else(|| default_workflows().remove(0));
        let all_targets = self.deterministic_doc_targets();
        let now = Instant::now();
        let pipe_started = now.checked_sub(Duration::from_millis(940)).unwrap_or(now);
        let run_id = self.next_run_id;
        self.next_run_id += 1;

        let step_durations_ms: [u64; 3] = [380, 210, 350];
        let mut steps = Vec::with_capacity(pipeline.steps.len());

        for (step_idx, step) in pipeline.steps.iter().enumerate() {
            let matched = filter_targets_for_condition(&all_targets, step.condition);
            let step_dur =
                Duration::from_millis(step_durations_ms[step_idx % step_durations_ms.len()]);
            let step_started = now.checked_sub(step_dur).unwrap_or(now);

            let mut results = Vec::with_capacity(matched.len());
            let mut combined_log = VecDeque::new();
            for (t_idx, target) in matched.into_iter().enumerate() {
                let dur = Duration::from_millis(55 + ((t_idx as u64) * 19));
                let out_text = match step_idx {
                    0 => "Fetching origin\nFrom origin\n * [up to date] main -> origin/main"
                        .to_string(),
                    1 => format!(
                        "Already on '{}'",
                        target.tracked_branch.as_deref().unwrap_or("main")
                    ),
                    _ => "Already up to date.".to_string(),
                };
                let mut lines = VecDeque::new();
                for raw_line in out_text.lines() {
                    let ll = LogLine {
                        stream: LogStream::Stdout,
                        text: raw_line.to_string(),
                    };
                    combined_log.push_back((target.id.clone(), ll.clone()));
                    lines.push_back(ll);
                }
                results.push(TargetRunResult {
                    target,
                    status: TargetStatus::Succeeded,
                    started_at: Some(step_started),
                    duration: Some(dur),
                    lines,
                    truncated_lines: 0,
                });
            }

            steps.push(StepRunState {
                step: step.clone(),
                status: StepStatus::Succeeded,
                foreach_state: ForeachRunState {
                    run_id: run_id.saturating_mul(1000).saturating_add(step_idx as u64),
                    command: step.command.clone(),
                    shell: step.shell,
                    mode: ExecutionMode::Parallel {
                        max_workers: self.foreach_state.max_workers.max(1),
                    },
                    dry_run: false,
                    started_at: step_started,
                    finished_at: Some(now),
                    targets: results,
                    combined_log,
                    combined_truncated_lines: 0,
                },
            });
        }

        let selected_step = if steps.len() > 1 { 1 } else { 0 };
        let selected_target = steps
            .get(selected_step)
            .and_then(|s| s.foreach_state.targets.first())
            .map(|t| t.target.id.clone());

        self.last_pipeline = Some(PipelineRunState {
            run_id,
            pipeline_name: pipeline.name,
            dry_run: false,
            started_at: pipe_started,
            finished_at: Some(now),
            active_step_idx: steps.len().saturating_sub(1),
            steps,
        });
        self.active_run_is_pipeline = true;
        self.active_tab = WorkspaceTab::ForeachOutput;
        self.foreach_state.selected_pipeline_step = Some(selected_step);
        self.foreach_state.selected_output_target = selected_target;
    }

    pub fn apply_doc_scene(&mut self, ctx: &egui::Context, cmd: DocSceneCommand) {
        match cmd {
            DocSceneCommand::SetTheme { mode, zoom } => {
                self.config.theme_mode = mode;
                self.config.dark_mode = !matches!(mode, crate::config::ThemeMode::CrispLight);
                let clamped = if zoom.is_finite() {
                    zoom.clamp(0.8, 1.6)
                } else {
                    1.0
                };
                self.config.ui_zoom = (clamped * 100.0).round() / 100.0;
                theme::apply_theme(ctx, self.config.theme_mode, self.config.ui_zoom);
            }
            DocSceneCommand::OpenRepo(maybe_path) => match maybe_path {
                Some(path) => {
                    self.open_repo(ctx.clone(), path);
                }
                None => {
                    self.repo_gen = self.repo_gen.wrapping_add(1);
                    self.repo_path = None;
                    self.snapshot = None;
                    self.loading_repo = false;
                    self.watcher = None;
                    self.reset_state_for_repo_switch();
                    self.toast = None;
                }
            },
            DocSceneCommand::CloseOverlays => {
                self.modals.close_all();
                self.worktree_modals.close_all();
                self.rebase_modal.close();
                self.clone_modal = CloneModalState::default();
                self.init_modal = InitRepoModalState::default();
                self.palette_state = CommandPaletteState::default();
                self.blame_state.reset();
                self.toast = None;
            }
            DocSceneCommand::Focus(target) => {
                self.handle_actions(ctx, vec![UiAction::Focus(target)]);
            }
            DocSceneCommand::SwitchTab(tab) => {
                self.handle_actions(ctx, vec![UiAction::SwitchTab(tab)]);
            }
            DocSceneCommand::SetChangesView {
                sub_view,
                diff_mode,
                word_diff,
                select_file_substring,
                select_staged,
                select_lines,
                also_stage_parent,
            } => {
                self.active_tab = WorkspaceTab::ChangesDiff;
                self.diff_state.sub_view = sub_view;
                self.diff_state.view_mode = diff_mode;
                self.diff_state.word_diff = word_diff;
                self.diff_state.stage_pointer_in_parent = also_stage_parent;

                match sub_view {
                    ChangesSubView::WorkingTree => {
                        if let Some(substr) = select_file_substring {
                            let matched = self
                                .diff_state
                                .changes
                                .iter()
                                .find(|c| {
                                    c.path.contains(&substr)
                                        && if select_staged {
                                            c.is_staged()
                                        } else {
                                            c.is_unstaged() || c.is_untracked()
                                        }
                                })
                                .or_else(|| {
                                    self.diff_state
                                        .changes
                                        .iter()
                                        .find(|c| c.path.contains(&substr))
                                })
                                .cloned();

                            if let Some(ch) = matched {
                                let staged = if select_staged && ch.is_staged() {
                                    true
                                } else if !select_staged && (ch.is_unstaged() || ch.is_untracked())
                                {
                                    false
                                } else {
                                    ch.is_staged()
                                };
                                let untracked = !staged && ch.is_untracked();
                                let desired = (ch.path, staged, untracked);
                                if self.diff_state.selected_file.as_ref() == Some(&desired)
                                    && (!self.diff_state.diff_text.is_empty()
                                        || self.diff_state.parsed_diff.is_some())
                                {
                                    self.diff_state.selected_lines.clear();
                                    Self::apply_selected_lines_to_diff(
                                        &mut self.diff_state,
                                        &select_lines,
                                    );
                                } else {
                                    self.pending_doc_selected_lines =
                                        (!select_lines.is_empty()).then_some(select_lines);
                                    self.request_file_diff(
                                        ctx.clone(),
                                        desired.0,
                                        desired.1,
                                        desired.2,
                                    );
                                }
                            } else {
                                self.diff_state.selected_lines.clear();
                                Self::apply_selected_lines_to_diff(
                                    &mut self.diff_state,
                                    &select_lines,
                                );
                            }
                        } else {
                            self.diff_state.selected_lines.clear();
                            Self::apply_selected_lines_to_diff(&mut self.diff_state, &select_lines);
                        }
                    }
                    ChangesSubView::Stashes => {
                        if self.stash_state.selected_ref.is_none()
                            && let Some(first) = self
                                .stash_state
                                .entries
                                .first()
                                .map(|e| e.reference.clone())
                        {
                            self.request_stash_diff(ctx.clone(), first);
                        }
                    }
                    ChangesSubView::Conflicts => {
                        let target_path = if let Some(substr) = select_file_substring {
                            self.diff_state
                                .conflict
                                .unmerged_files
                                .iter()
                                .find(|f| f.path.contains(&substr))
                                .map(|f| f.path.clone())
                        } else if self.diff_state.conflict.selected_path.is_none() {
                            self.diff_state
                                .conflict
                                .unmerged_files
                                .first()
                                .map(|f| f.path.clone())
                        } else {
                            None
                        };
                        if let Some(path) = target_path
                            && self.diff_state.conflict.selected_path.as_deref()
                                != Some(path.as_str())
                        {
                            self.request_conflict_detail(ctx.clone(), path);
                        }
                    }
                }
            }
            DocSceneCommand::SetHistoryView {
                sub_view,
                all_branches,
                compare_base,
                compare_head,
            } => {
                self.active_tab = WorkspaceTab::History;
                self.history_state.sub_view = sub_view;
                let all_changed = self.history_state.all_branches != all_branches;
                self.history_state.all_branches = all_branches;
                if let Some(base) = compare_base {
                    self.history_state.compare.base_ref = base;
                }
                if let Some(head) = compare_head {
                    self.history_state.compare.head_ref = head;
                }
                match sub_view {
                    HistorySubView::Commits => {
                        if all_changed || self.history_state.graph_rows.is_empty() {
                            self.load_history_for_focus(ctx.clone(), None);
                        }
                    }
                    HistorySubView::Reflog => {
                        self.load_reflog_for_focus(ctx.clone());
                    }
                    HistorySubView::Compare => {
                        self.run_ref_compare(ctx.clone());
                    }
                }
            }
            DocSceneCommand::SetPointerView {
                sub_view,
                compare_base,
                compare_head,
                run_cascade_dry_run,
            } => {
                self.active_tab = WorkspaceTab::PointerSync;
                self.pointer_sync_state.sub_view = sub_view;
                if let Some(base) = compare_base {
                    self.pointer_sync_state.compare_base_ref = base;
                }
                if let Some(head) = compare_head {
                    self.pointer_sync_state.compare_head_ref = head;
                }
                match sub_view {
                    PointerSubView::DriftAndShip => {
                        if run_cascade_dry_run {
                            self.pointer_sync_state.cascade_options.dry_run = true;
                            if self.tree_state.selected_ids.is_empty()
                                && let Some(snap) = &self.snapshot
                            {
                                let has_blocked = snap.flat_submodules.iter().any(|n| {
                                    n.state == InitState::Uninitialized
                                        || n.state == InitState::MergeConflict
                                        || n.branch.is_detached()
                                });
                                if has_blocked {
                                    for n in &snap.flat_submodules {
                                        if n.state != InitState::Uninitialized
                                            && n.state != InitState::MergeConflict
                                            && !n.branch.is_detached()
                                        {
                                            self.tree_state.selected_ids.insert(n.id.clone());
                                        }
                                    }
                                }
                            }
                            self.pending_doc_cascade_dry_run = true;
                            self.refresh_cascade_preflight(ctx.clone());
                        } else {
                            self.pending_doc_cascade_dry_run = false;
                            self.refresh_cascade_preflight(ctx.clone());
                        }
                    }
                    PointerSubView::Topology => {}
                    PointerSubView::Snapshots => {
                        self.load_fleet_snapshots_async(ctx.clone());
                    }
                    PointerSubView::ReleaseMatrix => {
                        self.refresh_release_matrix(ctx.clone());
                        self.refresh_preflight_gate(
                            ctx.clone(),
                            self.pointer_sync_state.preflight_include_ci,
                        );
                    }
                    PointerSubView::ComparePointers => {
                        self.run_pointer_ref_diff(ctx.clone());
                    }
                }
            }
            DocSceneCommand::SetBranchesView(sub_view) => {
                self.active_tab = WorkspaceTab::Branches;
                self.branches_state.sub_view = sub_view;
                self.load_branches_and_worktrees_for_focus(ctx.clone());
            }
            DocSceneCommand::RunFleetSearch { query } => {
                self.active_tab = WorkspaceTab::Search;
                self.search_state.query = query;
                self.search_state.scope_selected_only = false;
                self.run_fleet_search(ctx.clone());
            }
            DocSceneCommand::RunHealthAudit => {
                self.active_tab = WorkspaceTab::Health;
                if let Some(snap) = self.snapshot.clone() {
                    self.trigger_health_audit(ctx.clone(), snap);
                }
            }
            DocSceneCommand::OpenCommandPalette { query } => {
                self.palette_state.open_fresh();
                self.palette_state.query = query;
                self.palette_state.selected_idx = 0;
            }
            DocSceneCommand::OpenSettingsModal => {
                self.open_settings_modal();
            }
            DocSceneCommand::OpenCloneModalPreview => {
                self.clone_modal = CloneModalState {
                    open: true,
                    url: "https://github.com/acme/demo-app.git".into(),
                    parent_dir: r"C:\dev\workspaces".into(),
                    folder_name: "demo-app".into(),
                    folder_name_edited: true,
                    recurse_submodules: true,
                    shallow_clone: false,
                    shallow_submodules: false,
                    partial_filter: crate::git::clone::PartialCloneFilter::None,
                    also_filter_submodules: false,
                    sparse_checkout: false,
                    branch: "main".into(),
                    jobs: 4,
                    auto_open: true,
                    allow_file_protocol: false,
                    is_local_url: false,
                    allow_file_protocol_edited: false,
                    running: false,
                    stage: "Cloning submodule libs/core (3/6)...".into(),
                    percent: Some(64),
                    current_submodule: Some("libs/core".into()),
                    logs: vec![
                        LogLine {
                            stream: LogStream::System,
                            text: "$ git clone --progress --recurse-submodules -j 4 https://github.com/acme/demo-app.git demo-app".into(),
                        },
                        LogLine {
                            stream: LogStream::Stdout,
                            text: "Cloning into 'demo-app'...".into(),
                        },
                        LogLine {
                            stream: LogStream::Stdout,
                            text: "Receiving objects: 100% (412/412), 1.48 MiB | 14.20 MiB/s, done.".into(),
                        },
                        LogLine {
                            stream: LogStream::Stdout,
                            text: "Submodule 'libs/auth' registered for path 'libs/auth'".into(),
                        },
                        LogLine {
                            stream: LogStream::Stdout,
                            text: "Submodule 'libs/ui-kit' registered for path 'libs/ui-kit'".into(),
                        },
                        LogLine {
                            stream: LogStream::Stdout,
                            text: "Cloning into 'demo-app/libs/core'...".into(),
                        },
                        LogLine {
                            stream: LogStream::Stdout,
                            text: "Receiving objects:  64% (184/288), 642.00 KiB | 11.40 MiB/s".into(),
                        },
                    ],
                    error: None,
                };
            }
            DocSceneCommand::OpenAddWorktreeSpinOutModal => {
                let repo_name = self
                    .snapshot
                    .as_ref()
                    .map(|s| s.repo_name.clone())
                    .unwrap_or_else(|| "demo-app".into());
                let parent_dir = self
                    .repo_path
                    .as_deref()
                    .and_then(|p| p.parent())
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| r"C:\dev\workspaces".into());
                self.worktree_modals.add = AddWorktreeModal {
                    open: true,
                    repo_name,
                    parent_dir,
                    folder_name: "demo-app-spin-out-ui".into(),
                    folder_name_edited: true,
                    mode_kind: AddWorktreeModeKind::NewBranch,
                    branch_name: "feature/spin-out-ui".into(),
                    start_point: "HEAD".into(),
                    track_upstream: false,
                    init_submodules: true,
                    allow_file_protocol: false,
                    open_after_create: true,
                    copy_ignored_files: true,
                    copy_patterns_text: ".env\n.env.local\n.vscode/settings.json".into(),
                    move_uncommitted_changes: true,
                    include_untracked_in_move: true,
                    from_stash_ref: None,
                    ..AddWorktreeModal::default()
                };
            }
            DocSceneCommand::OpenBlameDrawer {
                rel_path,
                history_mode,
            } => {
                let mode = if history_mode {
                    FileInspectMode::FileHistory
                } else {
                    FileInspectMode::Blame
                };
                self.open_file_blame(ctx.clone(), rel_path, mode);
            }
            DocSceneCommand::SeedDeterministicForeachRun => {
                self.seed_deterministic_foreach_run();
            }
            DocSceneCommand::SeedDeterministicPipelineRun => {
                self.seed_deterministic_pipeline_run();
            }
            DocSceneCommand::OpenRebaseModalPreview => {
                self.active_tab = WorkspaceTab::History;
                self.history_state.sub_view = HistorySubView::Commits;
                self.rebase_modal = RebaseModalState {
                    open: true,
                    plan: Some(InteractiveRebasePlan {
                        base_ref: "main".into(),
                        onto_root: false,
                        update_refs: true,
                        autostash: true,
                        items: vec![
                            crate::git::rebase::RebasePlanItem {
                                sha: "1111222233334444555566667777888899990001".into(),
                                short_sha: "1111222".into(),
                                subject: "feat(worktree): auto-branch initialized submodules"
                                    .into(),
                                author: "Alex Rivera".into(),
                                refs: vec!["feat/agent-worktrees".into()],
                                is_merge: false,
                                action: crate::git::rebase::RebaseAction::Reword,
                                edited_message: Some(
                                    "feat(worktree): auto-branch initialized submodules cleanly"
                                        .into(),
                                ),
                            },
                            crate::git::rebase::RebasePlanItem {
                                sha: "2222333344445555666677778888999900001112".into(),
                                short_sha: "2222333".into(),
                                subject: "fixup! handle detached HEAD unpushed guard".into(),
                                author: "Alex Rivera".into(),
                                refs: Vec::new(),
                                is_merge: false,
                                action: crate::git::rebase::RebaseAction::Squash,
                                edited_message: None,
                            },
                            crate::git::rebase::RebasePlanItem {
                                sha: "3333444455556666777788889999000011112223".into(),
                                short_sha: "3333444".into(),
                                subject: "feat(topology): render diamond skew bezier DAG".into(),
                                author: "Alex Rivera".into(),
                                refs: vec!["feat/topology-dag".into()],
                                is_merge: false,
                                action: crate::git::rebase::RebaseAction::Pick,
                                edited_message: None,
                            },
                        ],
                        stacked_branches: vec![
                            crate::git::rebase::StackedBranchRef {
                                name: "feat/agent-worktrees".into(),
                                sha: "1111222233334444555566667777888899990001".into(),
                            },
                            crate::git::rebase::StackedBranchRef {
                                name: "feat/topology-dag".into(),
                                sha: "3333444455556666777788889999000011112223".into(),
                            },
                        ],
                        locked_worktree_branches: Vec::new(),
                    }),
                    editing_idx: Some(0),
                    ..RebaseModalState::default()
                };
            }
            DocSceneCommand::OpenBisectSubmodulePreview => {
                self.active_tab = WorkspaceTab::History;
                self.history_state.sub_view = HistorySubView::Commits;
                self.history_state.filter_bar_open = true;
                self.history_state.filter.author = "Alex".into();
                self.history_state.filter.path = "libs/".into();
                self.history_state.bisect = BisectStatus {
                    active: true,
                    start_ref: Some("main".into()),
                    current_sha: Some("4444555566667777888899990000111122223333".into()),
                    remaining_commits: Some(0),
                    estimated_steps: Some(0),
                    good_refs: vec!["aaaa111122223333444455556666777788889999".into()],
                    bad_ref: Some("bbbb111122223333444455556666777788889999".into()),
                    log_lines: Vec::new(),
                    culprit_sha: Some("4444555566667777888899990000111122223333".into()),
                    culprit_submodule_bump: Some((
                        "libs/core".into(),
                        "1111aaaa2222bbbb3333cccc4444dddd5555eeee".into(),
                        "9999ffff8888eeee7777dddd6666cccc5555bbbb".into(),
                    )),
                };
            }
            DocSceneCommand::OpenCommitComposerPreview => {
                self.active_tab = WorkspaceTab::ChangesDiff;
                self.diff_state.sub_view = ChangesSubView::WorkingTree;
                self.diff_state.diff_search_open = true;
                self.diff_state.diff_search_query = "fn".into();
                self.diff_state.composer_open = true;
                self.diff_state.composer_draft.kind = "feat";
                self.diff_state.composer_draft.scope = "diff".into();
                self.diff_state.composer_draft.subject =
                    "add zero-dep syntax highlighting and inline search".into();
            }
            DocSceneCommand::OpenFleetWorktreeModalPreview => {
                self.active_tab = WorkspaceTab::Branches;
                self.branches_state.sub_view = BranchesSubView::Worktrees;
                let base_dir = self
                    .repo_path
                    .as_deref()
                    .and_then(|p| p.parent())
                    .map(|p| p.join("fleet-worktrees").display().to_string())
                    .unwrap_or_else(|| r"C:\dev\fleet-worktrees".into());
                self.worktree_modals.fleet_wt = FleetWorktreeModal {
                    open: true,
                    target_count: 3,
                    parent_dir: base_dir,
                    folder_prefix: "wt-".into(),
                    branch: "feat/agent-parallel".into(),
                    start_point: "HEAD".into(),
                    create_new_branch: true,
                };
            }
        }
    }

    pub fn render_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.drain_events(&ctx);

        // Sync native OS window title with currently open repository
        let desired_title = match &self.snapshot {
            Some(s) => format!("SubFlow — {}", s.repo_name),
            None => "SubFlow — Git Submodules & Foreach".to_string(),
        };
        if desired_title != self.last_window_title {
            self.last_window_title = desired_title.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(desired_title));
        }

        let mut actions = Vec::new();
        let mut bw_actions = Vec::new();
        let is_running = self.is_any_run_active();

        // Keyboard shortcuts driven by user-configurable `AppConfig.keybindings` (`ShortcutRegistry`).
        let modal_open = self.any_modal_open();
        let text_focused = ctx.egui_wants_keyboard_input();
        if let Some(shortcut_action) = poll_shortcut_action_for_tab(
            &ctx,
            &self.config.keybindings,
            text_focused,
            self.snapshot.is_some(),
            is_running,
            modal_open,
            self.palette_state.open,
            self.active_tab,
        ) {
            match shortcut_action {
                ShortcutAction::CommandPalette => {
                    if self.palette_state.open {
                        self.palette_state.open = false;
                    } else {
                        actions.push(UiAction::OpenCommandPalette);
                    }
                }
                ShortcutAction::OpenRepo => actions.push(UiAction::OpenFolderDialog),
                ShortcutAction::Refresh => actions.push(UiAction::RefreshRepo),
                ShortcutAction::Settings => actions.push(UiAction::OpenSettingsModal),
                ShortcutAction::ZoomIn => actions.push(UiAction::AdjustZoom(0.1)),
                ShortcutAction::ZoomOut => actions.push(UiAction::AdjustZoom(-0.1)),
                ShortcutAction::ZoomReset => actions.push(UiAction::ResetZoom),
                ShortcutAction::RunForeach => actions.push(UiAction::RunForeach { dry_run: false }),
                ShortcutAction::NewTab => actions.push(UiAction::NewWorkspaceTab),
                ShortcutAction::CloseTab => {
                    actions.push(UiAction::CloseWorkspaceTab(self.active_tab_idx))
                }
                ShortcutAction::NextTab => actions.push(UiAction::NextWorkspaceTab),
                ShortcutAction::TabOutput => {
                    actions.push(UiAction::SwitchTab(WorkspaceTab::ForeachOutput))
                }
                ShortcutAction::TabChanges => {
                    actions.push(UiAction::SwitchTab(WorkspaceTab::ChangesDiff))
                }
                ShortcutAction::TabHistory => {
                    actions.push(UiAction::SwitchTab(WorkspaceTab::History))
                }
                ShortcutAction::TabSync => {
                    actions.push(UiAction::SwitchTab(WorkspaceTab::PointerSync))
                }
                ShortcutAction::TabHealth => {
                    actions.push(UiAction::SwitchTab(WorkspaceTab::Health))
                }
                ShortcutAction::TabDetails => {
                    actions.push(UiAction::SwitchTab(WorkspaceTab::SubmoduleInfo))
                }
                ShortcutAction::TabBranches => {
                    actions.push(UiAction::SwitchTab(WorkspaceTab::Branches))
                }
                ShortcutAction::TabSearch => {
                    actions.push(UiAction::SwitchTab(WorkspaceTab::Search))
                }
            }
        }

        // ── Multi-Repo / Multi-Worktree Tab Bar ───────────────────────────────
        if self.tabs.len() > 1 || self.snapshot.is_some() {
            let summaries = self.build_tab_summaries();
            let tab_bar_resp = egui::Panel::top("workspace_tab_bar")
                .show_separator_line(false)
                .frame(
                    Frame::new()
                        .fill(theme::of(ui).bg_base)
                        .inner_margin(Margin::symmetric(10, 3)),
                )
                .show(ui, |ui| {
                    if let Some(tab_act) = show_workspace_tab_bar(ui, &summaries) {
                        match tab_act {
                            WorkspaceTabBarAction::Select(idx) => {
                                actions.push(UiAction::SelectWorkspaceTab(idx));
                            }
                            WorkspaceTabBarAction::Close(idx) => {
                                actions.push(UiAction::CloseWorkspaceTab(idx));
                            }
                            WorkspaceTabBarAction::NewTab => {
                                actions.push(UiAction::NewWorkspaceTab);
                            }
                        }
                    }
                });
            let r = tab_bar_resp.response.rect;
            ui.painter().line_segment(
                [
                    egui::pos2(r.left(), r.bottom()),
                    egui::pos2(r.right(), r.bottom()),
                ],
                Stroke::new(1.0, theme::of(ui).border_subtle),
            );
        }

        // ── Minimalist Top Header ─────────────────────────────────────────────
        let top_resp = egui::Panel::top("top_toolbar")
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(theme::of(ui).bg_sidebar)
                    .inner_margin(Margin::symmetric(14, 8)),
            )
            .show(ui, |ui| {
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width().max(0.0), 28.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        if let Some(tex) = &self.brand_icon {
                            ui.add(
                                egui::Image::new((tex.id(), vec2(18.0, 18.0)))
                                    .corner_radius(CornerRadius::same(4)),
                            );
                        } else {
                            status_dot(ui, theme::of(ui).accent, "");
                        }
                        ui.label(
                            RichText::new("SubFlow")
                                .size(14.5)
                                .strong()
                                .color(theme::of(ui).text_primary),
                        );

                        ui.label(RichText::new("/").color(theme::of(ui).text_muted));

                        let repo_label_full = self
                            .snapshot
                            .as_ref()
                            .map(|s| s.repo_name.clone())
                            .unwrap_or_else(|| "Open repository".into());
                        let repo_label = truncate_toolbar_label(&repo_label_full, 24);
                        let open_repo_sc = self
                            .config
                            .keybindings
                            .get(&ShortcutAction::OpenRepo)
                            .map(|c| c.display())
                            .unwrap_or_else(|| "Ctrl+O".into());
                        let settings_sc = self
                            .config
                            .keybindings
                            .get(&ShortcutAction::Settings)
                            .map(|c| c.display())
                            .unwrap_or_else(|| "Ctrl+,".into());
                        let palette_sc = self
                            .config
                            .keybindings
                            .get(&ShortcutAction::CommandPalette)
                            .map(|c| c.display())
                            .unwrap_or_else(|| "Ctrl+K".into());
                        let refresh_sc = self
                            .config
                            .keybindings
                            .get(&ShortcutAction::Refresh)
                            .map(|c| c.display())
                            .unwrap_or_else(|| "Ctrl+R".into());
                        let health_sc = self
                            .config
                            .keybindings
                            .get(&ShortcutAction::TabHealth)
                            .map(|c| c.display())
                            .unwrap_or_else(|| "Ctrl+5".into());
                        let sync_sc = self
                            .config
                            .keybindings
                            .get(&ShortcutAction::TabSync)
                            .map(|c| c.display())
                            .unwrap_or_else(|| "Ctrl+4".into());

                        dropdown_menu_button(
                            ui,
                            &repo_label,
                            theme::of(ui).text_primary,
                            13.0,
                            false,
                            |ui| {
                                ui.set_min_width(255.0);
                                if ui
                                    .button(format!("Open repository...   ({open_repo_sc})"))
                                    .clicked()
                                {
                                    actions.push(UiAction::OpenFolderDialog);
                                    ui.close();
                                }
                                if ui.button("Clone repository (with submodules)...").clicked() {
                                    actions.push(UiAction::OpenCloneModal);
                                    ui.close();
                                }
                                if ui.button("Initialize new repository...").clicked() {
                                    actions.push(UiAction::OpenInitRepoModal);
                                    ui.close();
                                }
                                if !self.config.recent_repos.is_empty() {
                                    ui.separator();
                                    section_header(ui, "RECENT");
                                    for p in &self.config.recent_repos {
                                        let name = p
                                            .file_name()
                                            .map(|n| n.to_string_lossy().into_owned())
                                            .unwrap_or_else(|| p.display().to_string());
                                        ui.horizontal(|ui| {
                                            if ui
                                                .selectable_label(
                                                    self.repo_path.as_ref() == Some(p),
                                                    name,
                                                )
                                                .on_hover_text(p.display().to_string())
                                                .clicked()
                                            {
                                                actions.push(UiAction::OpenRepo(p.clone()));
                                                ui.close();
                                            }
                                            if self.repo_path.as_ref() != Some(p)
                                                && ghost_button(
                                                    ui,
                                                    RichText::new("↗")
                                                        .size(11.0)
                                                        .color(theme::of(ui).accent),
                                                )
                                                .on_hover_text("Open repository in new tab")
                                                .clicked()
                                            {
                                                actions.push(UiAction::OpenRepoInNewTab(p.clone()));
                                                ui.close();
                                            }
                                        });
                                    }
                                }
                            },
                        );

                        // Quick Worktree Switcher & Linked-Worktree Badge
                        if self.snapshot.is_some()
                            && (self.root_worktrees.len() > 1
                                || self
                                    .root_worktrees
                                    .iter()
                                    .any(|w| w.is_current && !w.is_main))
                        {
                            let current_wt = self.root_worktrees.iter().find(|w| w.is_current);
                            let is_linked = current_wt.is_some_and(|w| !w.is_main);
                            let wt_btn_label_full = if is_linked {
                                let br = current_wt
                                    .and_then(|w| w.branch.as_deref())
                                    .unwrap_or("detached");
                                format!("wt · {br}")
                            } else {
                                format!("Worktrees ({})", self.root_worktrees.len())
                            };
                            let wt_btn_label = truncate_toolbar_label(&wt_btn_label_full, 20);
                            let wt_col = if is_linked {
                                theme::of(ui).cyan_fg
                            } else {
                                theme::of(ui).text_secondary
                            };

                            dropdown_menu_button(ui, &wt_btn_label, wt_col, 11.5, true, |ui| {
                                ui.set_min_width(275.0);
                                section_header(ui, "WORKTREES");
                                ui.add_space(4.0);
                                for wt in &self.root_worktrees {
                                    let kind_tag = if wt.is_main { "main" } else { "linked" };
                                    let br_tag = wt.branch.as_deref().unwrap_or("detached");
                                    let dirty_suffix = self
                                        .root_worktree_badges
                                        .get(&normalize_repo_key(&wt.path))
                                        .filter(|b| b.dirty_count > 0)
                                        .map(|b| format!(" ●{}", b.dirty_count))
                                        .unwrap_or_default();
                                    let lbl = format!(
                                        "{}  [{} · {}]{}",
                                        wt.folder_name(),
                                        kind_tag,
                                        br_tag,
                                        dirty_suffix
                                    );
                                    ui.horizontal(|ui| {
                                        if ui
                                            .add_enabled(
                                                !wt.prunable && !wt.is_bare,
                                                egui::Button::selectable(wt.is_current, lbl),
                                            )
                                            .on_hover_text(wt.path.display().to_string())
                                            .clicked()
                                        {
                                            if !wt.is_current {
                                                actions.push(UiAction::OpenRepo(wt.path.clone()));
                                            }
                                            ui.close();
                                        }
                                        if !wt.is_current
                                            && !wt.prunable
                                            && !wt.is_bare
                                            && ghost_button(
                                                ui,
                                                RichText::new("↗")
                                                    .size(11.0)
                                                    .color(theme::of(ui).accent),
                                            )
                                            .on_hover_text("Open worktree in new tab")
                                            .clicked()
                                        {
                                            actions
                                                .push(UiAction::OpenRepoInNewTab(wt.path.clone()));
                                            ui.close();
                                        }
                                    });
                                }
                                ui.separator();
                                if ui.button("+ Add Worktree...").clicked() {
                                    actions.push(UiAction::OpenAddWorktreeModal);
                                    ui.close();
                                }
                                if ui.button("Manage Branches & Worktrees...").clicked() {
                                    actions.push(UiAction::OpenWorktreesView);
                                    ui.close();
                                }
                            });
                        }

                        // Focused submodule breadcrumb segment
                        if self.snapshot.is_some()
                            && let FocusTarget::Submodule(sub_id) = &self.focus
                        {
                            ui.label(RichText::new("/").color(theme::of(ui).text_muted));
                            let short_sub = truncate_toolbar_label(sub_id, 22);
                            let sub_pill = egui::Button::new(
                                RichText::new(short_sub)
                                    .size(11.5)
                                    .monospace()
                                    .color(theme::of(ui).accent),
                            )
                            .fill(theme::of(ui).accent_bg)
                            .stroke(Stroke::new(1.0, theme::of(ui).accent_border))
                            .corner_radius(CornerRadius::same(theme::RADIUS_SM));
                            if ui
                                .add(sub_pill)
                                .on_hover_text(format!("{sub_id} · click to open Details"))
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                actions.push(UiAction::SwitchTab(WorkspaceTab::SubmoduleInfo));
                            }
                        }

                        // Right-aligned calm actions
                        let has_repo = self.snapshot.is_some();
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            // Settings button — crisp monochrome vector gear
                            if settings_icon_button(ui)
                                .on_hover_text(format!("Settings ({settings_sc})"))
                                .clicked()
                            {
                                actions.push(UiAction::OpenSettingsModal);
                            }

                            // Subtle Command Palette pill (matched height to toolbar controls)
                            let k_btn = egui::Button::new(
                                RichText::new(&palette_sc)
                                    .size(11.0)
                                    .monospace()
                                    .color(theme::of(ui).text_secondary),
                            )
                            .fill(theme::of(ui).bg_elevated)
                            .stroke(Stroke::new(1.0, theme::of(ui).border_strong))
                            .corner_radius(CornerRadius::same(5))
                            .min_size(vec2(0.0, 26.0));
                            if ui
                                .add(k_btn)
                                .on_hover_text(format!("Open Command Palette ({palette_sc})"))
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                actions.push(UiAction::OpenCommandPalette);
                            }

                            if has_repo {
                                if ghost_button(
                                    ui,
                                    RichText::new("Refresh")
                                        .size(12.5)
                                        .color(theme::of(ui).text_secondary),
                                )
                                .on_hover_text(format!("Rescan repository ({refresh_sc})"))
                                .clicked()
                                {
                                    actions.push(UiAction::RefreshRepo);
                                }
                                if self.loading_repo {
                                    ui.spinner();
                                }

                                dropdown_menu_button(
                                    ui,
                                    "Actions",
                                    theme::of(ui).text_secondary,
                                    12.5,
                                    false,
                                    |ui| {
                                        if ui.button("Update  (--init --recursive)").clicked() {
                                            actions.push(UiAction::UpdateAllRecursive {
                                                remote: false,
                                            });
                                            ui.close();
                                        }
                                        if ui.button("Update Remote  (--remote)").clicked() {
                                            actions.push(UiAction::UpdateAllRecursive {
                                                remote: true,
                                            });
                                            ui.close();
                                        }
                                        if ui.button("Update Shallow  (--depth 1)").clicked() {
                                            actions.push(UiAction::UpdateAllShallowRecursive);
                                            ui.close();
                                        }
                                        if ui.button("Sync Submodule URLs").clicked() {
                                            actions.push(UiAction::SyncAllRecursive);
                                            ui.close();
                                        }
                                        if ui.button("Absorb .git Dirs").clicked() {
                                            actions.push(UiAction::AbsorbGitDirs);
                                            ui.close();
                                        }
                                        ui.separator();
                                        if ui.button("+ Add Submodule...").clicked() {
                                            actions.push(UiAction::OpenAddSubmoduleModal);
                                            ui.close();
                                        }
                                        if ui.button("Manage Workflows...").clicked() {
                                            actions.push(UiAction::OpenWorkflowEditor(None));
                                            ui.close();
                                        }
                                    },
                                );

                                // Coordinated Fleet Operations menu
                                dropdown_menu_button(
                                    ui,
                                    "Fleet",
                                    theme::of(ui).text_secondary,
                                    12.5,
                                    false,
                                    |ui| {
                                        if ui.button("Branch Across Fleet...").clicked() {
                                            actions.push(UiAction::OpenFleetBranchModal);
                                            ui.close();
                                        }
                                        if ui.button("Fleet Worktrees...").clicked() {
                                            actions.push(UiAction::OpenFleetWorktreeModal);
                                            ui.close();
                                        }
                                        if ui.button("Topology & Diamond Skew...").clicked() {
                                            actions.push(UiAction::OpenTopologyView);
                                            ui.close();
                                        }
                                        if ui.button("Fleet Snapshots...").clicked() {
                                            actions.push(UiAction::OpenSnapshotsView);
                                            ui.close();
                                        }
                                        ui.separator();
                                        for op in [
                                            FleetQuickOp::FetchAll,
                                            FleetQuickOp::PullFastForward,
                                            FleetQuickOp::PushAll,
                                        ] {
                                            if ui
                                                .add_enabled(
                                                    !is_running,
                                                    egui::Button::selectable(false, op.label()),
                                                )
                                                .clicked()
                                            {
                                                actions.push(UiAction::RunFleetQuickOp(op));
                                                ui.close();
                                            }
                                        }
                                        ui.separator();
                                        for op in [
                                            FleetQuickOp::StashPush,
                                            FleetQuickOp::StashPop,
                                            FleetQuickOp::ReattachDetached,
                                        ] {
                                            if ui
                                                .add_enabled(
                                                    !is_running,
                                                    egui::Button::selectable(false, op.label()),
                                                )
                                                .clicked()
                                            {
                                                actions.push(UiAction::RunFleetQuickOp(op));
                                                ui.close();
                                            }
                                        }
                                    },
                                );
                            } else if self.loading_repo {
                                ui.spinner();
                            }

                            // Quiet health / drift status pills with tooltips & pointer cursors
                            let err_warn =
                                self.health_state.error_count() + self.health_state.warning_count();
                            if has_repo && err_warn > 0 {
                                let is_err = self.health_state.error_count() > 0;
                                let btn = egui::Button::new(
                                    RichText::new(format!("● {err_warn} health"))
                                        .size(11.5)
                                        .color(if is_err {
                                            theme::of(ui).red_fg
                                        } else {
                                            theme::of(ui).amber_fg
                                        }),
                                )
                                .fill(if is_err {
                                    theme::of(ui).red_bg
                                } else {
                                    theme::of(ui).amber_bg
                                })
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(theme::RADIUS_PILL));
                                if ui
                                    .add(btn)
                                    .on_hover_text(format!("Open Health Audit tab ({health_sc})"))
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    actions.push(UiAction::SwitchTab(WorkspaceTab::Health));
                                }
                            }

                            if let Some(snap) = &self.snapshot {
                                let drifted = snap.drifted_count();
                                if drifted > 0 {
                                    let btn = egui::Button::new(
                                        RichText::new(format!("● {drifted} drifted"))
                                            .size(11.5)
                                            .color(theme::of(ui).violet_fg),
                                    )
                                    .fill(theme::of(ui).violet_bg)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(theme::RADIUS_PILL));
                                    if ui
                                        .add(btn)
                                        .on_hover_text(format!(
                                            "Open Parent Pointer Sync tab ({sync_sc})"
                                        ))
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        actions
                                            .push(UiAction::SwitchTab(WorkspaceTab::PointerSync));
                                    }
                                }
                            }
                        });
                    },
                );
            });
        // Crisp 1px bottom border separating top toolbar from workspace
        let top_rect = top_resp.response.rect;
        ui.painter().hline(
            top_rect.x_range(),
            top_rect.bottom(),
            Stroke::new(1.0, theme::of(ui).border_subtle),
        );

        // ── Minimal Bottom Status Bar ─────────────────────────────────────────
        let bottom_resp = egui::Panel::bottom("status_bar")
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(theme::of(ui).bg_sidebar)
                    .inner_margin(Margin::symmetric(14, 5)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if let Some(snap) = &self.snapshot {
                        // Live watcher toggle indicator
                        let (live_lbl, live_col) = if !self.config.live_watch_enabled {
                            ("○ Paused", theme::of(ui).text_muted)
                        } else if self.watcher.is_some() {
                            ("● Live", theme::of(ui).green_fg)
                        } else {
                            ("○ Unavailable", theme::of(ui).amber_fg)
                        };
                        if ui
                            .add(
                                egui::Label::new(
                                    RichText::new(live_lbl).size(11.0).color(live_col),
                                )
                                .sense(Sense::click()),
                            )
                            .on_hover_text("Click to toggle automatic filesystem watching")
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            actions.push(UiAction::ToggleLiveWatch);
                        }

                        ui.label(RichText::new("·").color(theme::of(ui).text_muted));
                        let repo_path_str = snap.root_path.display().to_string();
                        if ui
                            .add(
                                egui::Label::new(
                                    RichText::new(&repo_path_str)
                                        .size(11.0)
                                        .monospace()
                                        .color(theme::of(ui).text_muted),
                                )
                                .sense(Sense::click()),
                            )
                            .on_hover_text("Click to copy repository path")
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            ui.ctx().copy_text(repo_path_str);
                            actions.push(UiAction::Notify {
                                message: "Copied repository path to clipboard.".into(),
                                is_error: false,
                            });
                        }

                        ui.label(RichText::new("·").color(theme::of(ui).text_muted));
                        ui.label(
                            RichText::new(format!(
                                "{} submodules · {} selected",
                                snap.flat_submodules.len(),
                                self.tree_state.selected_ids.len()
                            ))
                            .size(11.0)
                            .color(theme::of(ui).text_muted),
                        );

                        if self.pending_mutations > 0 {
                            ui.label(RichText::new("·").color(theme::of(ui).text_muted));
                            ui.spinner();
                            ui.label(
                                RichText::new(format!("{} running op(s)", self.pending_mutations))
                                    .size(11.0)
                                    .color(theme::of(ui).accent),
                            );
                        }
                    } else {
                        ui.label(
                            RichText::new("No repository open")
                                .size(11.0)
                                .color(theme::of(ui).text_muted),
                        );
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let legend = if self.snapshot.is_some() {
                            "Ctrl+K Palette · Ctrl+1–8 Tabs"
                        } else {
                            "Ctrl+O Open · Ctrl+K Palette"
                        };
                        ui.label(
                            RichText::new(legend)
                                .size(11.0)
                                .color(theme::of(ui).text_muted),
                        );
                    });
                });
            });
        // Crisp 1px top hairline border separating workspace from status bar
        let bottom_rect = bottom_resp.response.rect;
        ui.painter().hline(
            bottom_rect.x_range(),
            bottom_rect.top(),
            Stroke::new(1.0, theme::of(ui).border_subtle),
        );

        // ── Main Content ──────────────────────────────────────────────────────
        if self.snapshot.is_none() {
            egui::CentralPanel::default()
                .frame(Frame::new().fill(theme::of(ui).bg_base))
                .show(ui, |ui| {
                    ScrollArea::vertical()
                        .id_salt("welcome_hero_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let avail_w = ui.available_width();
                            let card_w = (avail_w - 48.0).clamp(320.0, 560.0);
                            let side_pad = ((avail_w - card_w) * 0.5).max(16.0);

                            ui.add_space((ui.available_height() * 0.12).clamp(24.0, 88.0));
                            ui.horizontal(|ui| {
                                ui.add_space(side_pad);
                                ui.allocate_ui_with_layout(
                                    vec2(card_w, 0.0),
                                    egui::Layout::top_down(egui::Align::Min),
                                    |ui| {
                                        ui.set_width(card_w);
                                        card_frame(ui)
                                            .inner_margin(Margin::same(28))
                                            .corner_radius(CornerRadius::same(theme::RADIUS_LG))
                                            .show(ui, |ui| {
                                                let inner_w = (card_w - 56.0).max(200.0);
                                                ui.set_width(inner_w);
                                                ui.vertical_centered(|ui| {
                                                    if let Some(tex) = &self.brand_icon {
                                                        ui.add(
                                                            egui::Image::new((
                                                                tex.id(),
                                                                vec2(56.0, 56.0),
                                                            ))
                                                            .corner_radius(CornerRadius::same(12)),
                                                        );
                                                        ui.add_space(12.0);
                                                    }
                                                    ui.label(
                                                        RichText::new("SubFlow")
                                                            .size(26.0)
                                                            .strong()
                                                            .color(theme::of(ui).text_primary),
                                                    );
                                                    ui.add_space(6.0);
                                                    ui.label(
                                                        RichText::new(
                                                            "Minimalist Git submodule manager & visual foreach workstation",
                                                        )
                                                        .size(13.0)
                                                        .color(theme::of(ui).text_secondary),
                                                    );
                                                });

                                                ui.add_space(22.0);

                                                // Safe, responsive 3-action row (never panics on narrow widths)
                                                let col_w = ((inner_w - 16.0) / 3.0).max(96.0);
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 8.0;
                                                    ui.allocate_ui_with_layout(
                                                        vec2(col_w, 30.0),
                                                        egui::Layout::top_down_justified(
                                                            egui::Align::Center,
                                                        ),
                                                        |ui| {
                                                            if primary_button(
                                                                ui,
                                                                "Open Repository",
                                                                true,
                                                            )
                                                            .clicked()
                                                            {
                                                                actions.push(
                                                                    UiAction::OpenFolderDialog,
                                                                );
                                                            }
                                                        },
                                                    );
                                                    ui.allocate_ui_with_layout(
                                                        vec2(col_w, 30.0),
                                                        egui::Layout::top_down_justified(
                                                            egui::Align::Center,
                                                        ),
                                                        |ui| {
                                                            if ui
                                                                .add(
                                                                    egui::Button::new(
                                                                        RichText::new(
                                                                            "Clone Repository...",
                                                                        )
                                                                        .color(theme::of(ui).text_primary),
                                                                    )
                                                                    .fill(theme::of(ui).bg_sidebar)
                                                                    .stroke(Stroke::new(
                                                                        1.0,
                                                                        theme::of(ui).border_strong,
                                                                    ))
                                                                    .corner_radius(
                                                                        CornerRadius::same(
                                                                            theme::RADIUS_SM,
                                                                        ),
                                                                    ),
                                                                )
                                                                .on_hover_cursor(
                                                                    CursorIcon::PointingHand,
                                                                )
                                                                .clicked()
                                                            {
                                                                actions
                                                                    .push(UiAction::OpenCloneModal);
                                                            }
                                                        },
                                                    );
                                                    ui.allocate_ui_with_layout(
                                                        vec2(col_w, 30.0),
                                                        egui::Layout::top_down_justified(
                                                            egui::Align::Center,
                                                        ),
                                                        |ui| {
                                                            if ghost_button(
                                                                ui,
                                                                RichText::new("Init New Repo...")
                                                                    .color(theme::of(ui).text_secondary),
                                                            )
                                                            .clicked()
                                                            {
                                                                actions.push(
                                                                    UiAction::OpenInitRepoModal,
                                                                );
                                                            }
                                                        },
                                                    );
                                                });

                                                ui.add_space(14.0);
                                                ui.horizontal(|ui| {
                                                    kbd_badge(ui, "Ctrl+O");
                                                    ui.label(
                                                        RichText::new("Open")
                                                            .size(11.5)
                                                            .color(theme::of(ui).text_muted),
                                                    );
                                                    ui.add_space(10.0);
                                                    kbd_badge(ui, "Ctrl+K");
                                                    ui.label(
                                                        RichText::new("Command Palette")
                                                            .size(11.5)
                                                            .color(theme::of(ui).text_muted),
                                                    );
                                                });

                                                if !self.config.recent_repos.is_empty() {
                                                    ui.add_space(18.0);
                                                    hairline(ui);
                                                    ui.add_space(14.0);
                                                    section_header(ui, "RECENT REPOSITORIES");
                                                    ui.add_space(8.0);

                                                    for p in &self.config.recent_repos {
                                                        let name = p
                                                            .file_name()
                                                            .map(|n| {
                                                                n.to_string_lossy().into_owned()
                                                            })
                                                            .unwrap_or_else(|| {
                                                                p.display().to_string()
                                                            });
                                                        let full_path = p.display().to_string();

                                                        let mut prepared = Frame::new()
                                                            .fill(Color32::TRANSPARENT)
                                                            .corner_radius(CornerRadius::same(
                                                                theme::RADIUS_SM,
                                                            ))
                                                            .inner_margin(Margin::symmetric(10, 7))
                                                            .begin(ui);

                                                        {
                                                            let ui = &mut prepared.content_ui;
                                                            ui.horizontal(|ui| {
                                                                let info_w =
                                                                    (ui.available_width() - 32.0)
                                                                        .max(120.0);
                                                                let open_resp = ui
                                                                    .allocate_ui_with_layout(
                                                                        vec2(info_w, 32.0),
                                                                        egui::Layout::top_down(
                                                                            egui::Align::Min,
                                                                        ),
                                                                        |ui| {
                                                                            ui.add(
                                                                                egui::Label::new(
                                                                                    RichText::new(
                                                                                        &name,
                                                                                    )
                                                                                    .strong()
                                                                                    .size(13.0)
                                                                                    .color(
                                                                                        theme::of(ui).text_primary,
                                                                                    ),
                                                                                )
                                                                                .truncate(),
                                                                            );
                                                                            ui.add(
                                                                                egui::Label::new(
                                                                                    RichText::new(
                                                                                        &full_path,
                                                                                    )
                                                                                    .monospace()
                                                                                    .size(11.0)
                                                                                    .color(
                                                                                        theme::of(ui).text_muted,
                                                                                    ),
                                                                                )
                                                                                .truncate(),
                                                                            );
                                                                        },
                                                                    )
                                                                    .response
                                                                    .interact(Sense::click())
                                                                    .on_hover_text(&full_path)
                                                                    .on_hover_cursor(
                                                                        CursorIcon::PointingHand,
                                                                    );
                                                                if open_resp.clicked() {
                                                                    actions.push(
                                                                        UiAction::OpenRepo(
                                                                            p.clone(),
                                                                        ),
                                                                    );
                                                                }

                                                                ui.with_layout(
                                                                    egui::Layout::right_to_left(
                                                                        egui::Align::Center,
                                                                    ),
                                                                    |ui| {
                                                                        if ghost_button(
                                                                            ui,
                                                                            RichText::new("×")
                                                                                .size(14.0)
                                                                                .color(
                                                                                    theme::of(ui).text_muted,
                                                                                ),
                                                                        )
                                                                        .on_hover_text(
                                                                            "Remove from recent list",
                                                                        )
                                                                        .clicked()
                                                                        {
                                                                            actions.push(
                                                                                UiAction::RemoveRecentRepo(
                                                                                    p.clone(),
                                                                                ),
                                                                            );
                                                                        }
                                                                    },
                                                                );
                                                            });
                                                        }

                                                        let rect = prepared.frame.widget_rect(
                                                            prepared.content_ui.min_rect(),
                                                        );
                                                        if ui.rect_contains_pointer(rect) {
                                                            prepared.frame.fill = theme::of(ui).bg_hover;
                                                        }
                                                        prepared.end(ui);
                                                        ui.add_space(2.0);
                                                    }
                                                }
                                            });
                                    },
                                );
                            });
                        });
                });
        } else {
            // Left Sidebar
            let repo_groups: &[SubmoduleGroup] = self
                .repo_path
                .as_deref()
                .map(|p| self.config.groups_for_repo(p))
                .unwrap_or(&[]);

            egui::Panel::left("submodule_tree_panel")
                .resizable(true)
                .default_size(295.0)
                .min_size(220.0)
                .frame(
                    Frame::new()
                        .fill(theme::of(ui).bg_sidebar)
                        .inner_margin(Margin::same(12)),
                )
                .show(ui, |ui| {
                    if let Some(snap) = &self.snapshot {
                        let tree_run_ref = if self.active_run_is_pipeline {
                            self.last_pipeline.as_ref().and_then(|pipe| {
                                let idx = self
                                    .foreach_state
                                    .selected_pipeline_step
                                    .filter(|&i| i < pipe.steps.len())
                                    .unwrap_or(
                                        pipe.active_step_idx
                                            .min(pipe.steps.len().saturating_sub(1)),
                                    );
                                pipe.steps.get(idx).map(|s| &s.foreach_state)
                            })
                        } else {
                            self.last_run.as_ref()
                        };
                        show_submodule_tree(
                            ui,
                            snap,
                            &mut self.tree_state,
                            &self.focus,
                            tree_run_ref,
                            &self.config.presets,
                            repo_groups,
                            &mut actions,
                        );
                    }
                });

            // Central Workspace
            let target_count = self.count_foreach_targets(None);
            egui::CentralPanel::default()
                .frame(
                    Frame::new()
                        .fill(theme::of(ui).bg_base)
                        .inner_margin(Margin::same(16)),
                )
                .show(ui, |ui| {
                    show_foreach_command_bar(
                        ui,
                        &mut self.foreach_state,
                        &self.config.presets,
                        &self.config.workflows,
                        &self.config.history,
                        target_count,
                        is_running,
                        &mut actions,
                    );

                    ui.add_space(12.0);

                    // Modern Underline Tab Strip
                    let drifted_count = self
                        .snapshot
                        .as_ref()
                        .map(|s| s.drifted_count())
                        .unwrap_or(0);
                    let changes_count = self.diff_state.changes.len();
                    let health_count = self.health_state.issues.len();

                    ScrollArea::horizontal()
                        .id_salt("workspace_tabs_strip")
                        .scroll_bar_visibility(
                            egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded,
                        )
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                if underline_tab(
                                    ui,
                                    self.active_tab == WorkspaceTab::ForeachOutput,
                                    "Output",
                                    None,
                                )
                                .clicked()
                                {
                                    actions.push(UiAction::SwitchTab(WorkspaceTab::ForeachOutput));
                                }
                                if underline_tab(
                                    ui,
                                    self.active_tab == WorkspaceTab::ChangesDiff,
                                    "Changes",
                                    Some(changes_count),
                                )
                                .clicked()
                                {
                                    actions.push(UiAction::SwitchTab(WorkspaceTab::ChangesDiff));
                                }
                                if underline_tab(
                                    ui,
                                    self.active_tab == WorkspaceTab::History,
                                    "History",
                                    None,
                                )
                                .clicked()
                                {
                                    actions.push(UiAction::SwitchTab(WorkspaceTab::History));
                                }
                                if underline_tab(
                                    ui,
                                    self.active_tab == WorkspaceTab::PointerSync,
                                    "Sync",
                                    Some(drifted_count),
                                )
                                .clicked()
                                {
                                    actions.push(UiAction::SwitchTab(WorkspaceTab::PointerSync));
                                }
                                if underline_tab(
                                    ui,
                                    self.active_tab == WorkspaceTab::Health,
                                    "Health",
                                    Some(health_count),
                                )
                                .clicked()
                                {
                                    actions.push(UiAction::SwitchTab(WorkspaceTab::Health));
                                }
                                if underline_tab(
                                    ui,
                                    self.active_tab == WorkspaceTab::SubmoduleInfo,
                                    "Details",
                                    None,
                                )
                                .clicked()
                                {
                                    actions.push(UiAction::SwitchTab(WorkspaceTab::SubmoduleInfo));
                                }
                                let wt_badge = if self.root_worktrees.len() > 1 {
                                    Some(self.root_worktrees.len())
                                } else {
                                    None
                                };
                                if underline_tab(
                                    ui,
                                    self.active_tab == WorkspaceTab::Branches,
                                    "Branches",
                                    wt_badge,
                                )
                                .clicked()
                                {
                                    actions.push(UiAction::SwitchTab(WorkspaceTab::Branches));
                                }
                                let search_badge = self
                                    .search_state
                                    .result
                                    .as_ref()
                                    .map(|r| r.hits.len())
                                    .filter(|&n| n > 0);
                                if underline_tab(
                                    ui,
                                    self.active_tab == WorkspaceTab::Search,
                                    "Search",
                                    search_badge,
                                )
                                .clicked()
                                {
                                    actions.push(UiAction::SwitchTab(WorkspaceTab::Search));
                                }
                            });
                        });
                    hairline(ui);
                    ui.add_space(12.0);

                    match self.active_tab {
                        WorkspaceTab::ForeachOutput => {
                            let active_ref = if self.active_run_is_pipeline {
                                self.last_pipeline.as_ref().map(ActiveRunRef::Pipeline)
                            } else {
                                self.last_run.as_ref().map(ActiveRunRef::Single)
                            };
                            show_foreach_output_tab(
                                ui,
                                &mut self.foreach_state,
                                active_ref,
                                &mut actions,
                            );
                        }
                        WorkspaceTab::ChangesDiff => {
                            let is_uninit = self.is_focused_uninitialized();
                            show_diff_panel(
                                ui,
                                &mut self.diff_state,
                                &mut self.stash_state,
                                &self.config.commit_templates,
                                is_uninit,
                                self.config.diff_syntax_highlighting,
                                &mut actions,
                            );
                        }
                        WorkspaceTab::History => {
                            let is_uninit = self.is_focused_uninitialized();
                            show_history_panel(
                                ui,
                                &mut self.history_state,
                                is_uninit,
                                self.config.diff_syntax_highlighting,
                                &mut actions,
                            );
                        }
                        WorkspaceTab::PointerSync => {
                            if let Some(snap) = &self.snapshot {
                                show_pointer_sync_panel(
                                    ui,
                                    snap,
                                    &mut self.pointer_sync_state,
                                    &mut actions,
                                );
                            }
                        }
                        WorkspaceTab::Health => {
                            show_health_panel(ui, &self.health_state, &mut actions);
                        }
                        WorkspaceTab::SubmoduleInfo => {
                            if !self.details_extras.loaded
                                && !self.details_extras.loading
                                && !self.is_focused_uninitialized()
                                && self.snapshot.is_some()
                            {
                                actions.push(UiAction::RefreshDetailsExtras);
                            }
                            if let Some(snap) = &self.snapshot {
                                show_details_panel(
                                    ui,
                                    snap,
                                    &self.focus,
                                    &self.focused_branches,
                                    &self.focused_remotes,
                                    &self.focused_tags,
                                    &mut self.details_extras,
                                    &mut actions,
                                );
                            }
                        }
                        WorkspaceTab::Branches => {
                            let is_uninit = self.is_focused_uninitialized();
                            show_branches_worktrees_panel(
                                ui,
                                &mut self.branches_state,
                                is_uninit,
                                &mut bw_actions,
                            );
                        }
                        WorkspaceTab::Search => {
                            show_search_panel(ui, &mut self.search_state, &mut actions);
                        }
                    }
                });
        }

        // Command Palette Overlay (Ctrl+K)
        show_command_palette(
            &ctx,
            &mut self.palette_state,
            self.snapshot.as_ref(),
            &self.root_worktrees,
            &self.config,
            &mut actions,
        );

        // Clone & Init Modals
        let mut clone_outcomes = Vec::new();
        show_clone_and_init_modals(
            &ctx,
            &mut self.clone_modal,
            &mut self.init_modal,
            &mut clone_outcomes,
        );
        for outcome in clone_outcomes {
            match outcome {
                CloneModalOutcome::StartClone {
                    opts,
                    large_opts,
                    auto_open,
                } => {
                    self.clone_run_id = self.clone_run_id.wrapping_add(1);
                    let run_id = self.clone_run_id;
                    self.clone_auto_open = auto_open;
                    let cancel = Arc::new(AtomicBool::new(false));
                    self.clone_cancel_flag = Some(Arc::clone(&cancel));
                    let tx = self.event_tx.clone();
                    let ctx_bg = ctx.clone();
                    thread::spawn(move || {
                        let tx_ev = tx.clone();
                        let ctx_ev = ctx_bg.clone();
                        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            clone_repository_streaming_with_large_opts(
                                &opts,
                                large_opts,
                                cancel,
                                move |ev| {
                                    let _ = tx_ev.send(AppEvent::Clone {
                                        clone_run_id: run_id,
                                        event: ev,
                                    });
                                    ctx_ev.request_repaint();
                                },
                            )
                        }));
                        let finished_res = match res {
                            Ok(r) => r.map_err(|e| e.to_string()),
                            Err(_) => Err("Internal panic during repository clone.".into()),
                        };
                        // Exclusive single owner of `CloneEvent::Finished`
                        let _ = tx.send(AppEvent::Clone {
                            clone_run_id: run_id,
                            event: CloneEvent::Finished(finished_res),
                        });
                        ctx_bg.request_repaint();
                    });
                }
                CloneModalOutcome::CancelClone => {
                    if let Some(flag) = &self.clone_cancel_flag {
                        flag.store(true, Ordering::Relaxed);
                        self.set_toast("Cancelling clone...", false);
                    }
                }
                CloneModalOutcome::InitRepo(opts) => {
                    let tx = self.event_tx.clone();
                    let ctx_bg = ctx.clone();
                    thread::spawn(move || {
                        let res =
                            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                init_repository(&opts)
                            })) {
                                Ok(r) => r.map_err(|e| e.to_string()),
                                Err(_) => Err("Internal panic during repository init.".into()),
                            };
                        let _ = tx.send(AppEvent::RepoInitialized(res));
                        ctx_bg.request_repaint();
                    });
                }
            }
        }

        // Modals
        let selected_sub_count = if self.modals.any_open() {
            self.count_foreach_targets(Some(false))
        } else {
            0
        };
        let mut outcomes = Vec::new();
        show_modals(
            &ctx,
            &mut self.modals,
            &self.config.presets,
            &self.config.workflows,
            selected_sub_count,
            &mut outcomes,
        );

        // Worktree & Upstream Modals
        let mut wt_outcomes = Vec::new();
        show_worktree_modals(
            &ctx,
            &mut self.worktree_modals,
            &self.branches_state.branches,
            &mut wt_outcomes,
        );

        // Visual Interactive Rebase Modal
        let rebase_outcome = show_rebase_modal(&ctx, &mut self.rebase_modal);
        match rebase_outcome {
            RebaseModalOutcome::StartRebase(plan) => {
                if let Some(repo) = self
                    .rebase_modal
                    .target_repo
                    .clone()
                    .or_else(|| self.focused_repo_path())
                {
                    let stacked: Vec<String> = if plan.update_refs && !plan.onto_root {
                        plan.stacked_branches
                            .iter()
                            .map(|b| b.name.clone())
                            .collect()
                    } else {
                        Vec::new()
                    };
                    self.rebase_modal.loading = true;
                    self.pending_mutations += 1;
                    self.sync_watcher_pause();
                    let repo_gen = self.repo_gen;
                    let tx = self.event_tx.clone();
                    let ctx_bg = ctx.clone();
                    thread::spawn(move || {
                        let outcome =
                            execute_interactive_rebase(&repo, &plan).map_err(|e| e.to_string());
                        let _ = tx.send(AppEvent::InteractiveRebaseFinished {
                            repo_gen,
                            outcome,
                            stacked_branches: stacked,
                        });
                        ctx_bg.request_repaint();
                    });
                }
            }
            RebaseModalOutcome::PushStack { remote, branches } => {
                if let Some(repo) = self
                    .rebase_modal
                    .target_repo
                    .clone()
                    .or_else(|| self.focused_repo_path())
                {
                    let repo_gen = self.repo_gen;
                    let tx = self.event_tx.clone();
                    let ctx_bg = ctx.clone();
                    thread::spawn(move || {
                        let results = push_stacked_branches(&repo, &remote, &branches);
                        let _ = tx.send(AppEvent::StackedPushFinished { repo_gen, results });
                        ctx_bg.request_repaint();
                    });
                }
            }
            RebaseModalOutcome::None | RebaseModalOutcome::Closed => {}
        }

        // Blame & File History Inspector Modal
        show_blame_drawer(&ctx, &mut self.blame_state, &mut actions);

        // Floating Obsidian Toast Overlay (above status bar, dismissible)
        let mut dismiss_toast = false;
        let mut toast_active = false;
        if let Some((msg, is_err, since)) = &self.toast {
            if since.elapsed().as_secs() < 6 {
                toast_active = true;
                let (stripe_col, border_col) = if *is_err {
                    (theme::of(ui).red_fg, theme::of(ui).red_border)
                } else {
                    (theme::of(ui).green_fg, theme::of(ui).border_strong)
                };
                let toast_shadow_alpha = if theme::of(ui).is_dark { 150 } else { 42 };
                egui::Area::new(Id::unique("toast_overlay"))
                    .order(Order::Foreground)
                    .interactable(true)
                    .anchor(egui::Align2::RIGHT_BOTTOM, vec2(-16.0, -36.0))
                    .show(&ctx, |ui| {
                        let resp = Frame::new()
                            .fill(theme::of(ui).bg_elevated)
                            .stroke(Stroke::new(1.0, border_col))
                            .corner_radius(CornerRadius::same(theme::RADIUS_MD))
                            .inner_margin(Margin {
                                left: 14,
                                right: 10,
                                top: 9,
                                bottom: 9,
                            })
                            .shadow(Shadow {
                                offset: [0, 8],
                                blur: 24,
                                spread: 0,
                                color: Color32::from_black_alpha(toast_shadow_alpha),
                            })
                            .show(ui, |ui| {
                                ui.set_max_width(400.0);
                                ui.horizontal(|ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(msg)
                                                .size(12.0)
                                                .color(theme::of(ui).text_primary),
                                        )
                                        .wrap(),
                                    );
                                    ui.add_space(6.0);
                                    if ghost_button(
                                        ui,
                                        RichText::new("×")
                                            .size(14.0)
                                            .color(theme::of(ui).text_muted),
                                    )
                                    .on_hover_text("Dismiss")
                                    .clicked()
                                    {
                                        dismiss_toast = true;
                                    }
                                });
                            });
                        let stripe = Rect::from_min_size(
                            egui::pos2(
                                resp.response.rect.min.x + 1.0,
                                resp.response.rect.min.y + 4.0,
                            ),
                            vec2(3.0, (resp.response.rect.height() - 8.0).max(6.0)),
                        );
                        ui.painter()
                            .rect_filled(stripe, CornerRadius::same(2), stripe_col);
                    });
            } else {
                dismiss_toast = true;
            }
        }
        if dismiss_toast {
            self.toast = None;
        }

        self.handle_actions(&ctx, actions);
        self.handle_branch_worktree_actions(&ctx, bw_actions);
        self.handle_modal_outcomes(&ctx, outcomes);
        self.handle_worktree_modal_outcomes(&ctx, wt_outcomes);

        if self.is_any_run_active() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        } else if toast_active {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::CommandPreset;
    use crate::git::ShellMode;

    fn make_test_app() -> SubFlowApp {
        let config = AppConfig::default();
        let (raw_tx, event_rx) = mpsc::channel();
        let event_tx = SessionTx {
            session_id: 1,
            tx: raw_tx,
        };
        let foreach_state = ForeachUiState::new(config.default_shell, config.default_concurrency);
        SubFlowApp {
            config,
            active_session_id: 1,
            next_session_id: 2,
            tabs: vec![TabSlot::Active(1)],
            active_tab_idx: 0,
            restoring_tabs: false,
            repo_path: Some(PathBuf::from("C:/repos/alpha")),
            pending_repo_path: None,
            pending_diff_file: None,
            snapshot: None,
            loading_repo: false,
            loading_file_diff: false,
            loading_stash_diff: false,
            loading_pointer_logs: false,
            loading_root_worktrees: false,
            loading_worktree_statuses: false,
            pending_doc_selected_lines: None,
            pending_doc_cascade_dry_run: false,
            pending_launch_intent: None,
            repo_gen: 1,
            watcher_gen: 1,
            focus_gen: 0,
            file_diff_gen: 0,
            head_msg_gen: 0,
            stash_diff_gen: 0,
            history_gen: 0,
            commit_detail_gen: 0,
            reflog_gen: 0,
            blame_gen: 0,
            compare_gen: 0,
            health_gen: 0,
            pointer_logs_gen: 0,
            conflict_gen: 0,
            worktree_status_gen: 0,
            cascade_gen: 0,
            matrix_gen: 0,
            pointer_diff_gen: 0,
            search_gen: 0,
            clone_run_id: 0,
            focus: FocusTarget::Root,
            active_tab: WorkspaceTab::ForeachOutput,
            tree_state: TreeViewState::default(),
            foreach_state,
            diff_state: DiffUiState::default(),
            stash_state: StashUiState::default(),
            history_state: HistoryUiState::default(),
            blame_state: BlameDrawerState::default(),
            health_state: HealthUiState::default(),
            pointer_sync_state: PointerSyncState::default(),
            search_state: SearchUiState::default(),
            branches_state: BranchesWorktreesUiState::default(),
            worktree_modals: WorktreeModalsState::default(),
            rebase_modal: RebaseModalState::default(),
            root_worktrees: Vec::new(),
            root_worktree_badges: HashMap::new(),
            palette_state: CommandPaletteState::default(),
            clone_modal: CloneModalState::default(),
            init_modal: InitRepoModalState::default(),
            clone_cancel_flag: None,
            clone_auto_open: true,
            modals: ModalsState::default(),
            focused_branches: Vec::new(),
            focused_remotes: Vec::new(),
            focused_tags: Vec::new(),
            details_extras: DetailsExtrasState::default(),
            last_run: None,
            last_pipeline: None,
            active_run_is_pipeline: false,
            run_is_automated_bisect: false,
            cancel_flag: None,
            cascade_running: false,
            cascade_cancel_flag: None,
            search_cancel_flag: None,
            next_run_id: 1,
            watcher: None,
            pending_mutations: 0,
            toast: None,
            brand_icon: None,
            last_window_title: String::new(),
            event_tx,
            event_rx,
        }
    }

    #[test]
    fn test_destructive_preset_confirm_not_bypassed_on_cancel_and_single_gated() {
        let ctx = Context::default();
        let mut app = make_test_app();
        app.foreach_state.command = "git reset --hard".into();
        app.foreach_state.active_preset_requires_confirm = true;

        // First RunForeach opens confirm modal without clearing active_preset_requires_confirm
        app.handle_actions(&ctx, vec![UiAction::RunForeach { dry_run: false }]);
        assert!(app.modals.confirm.open);
        assert!(matches!(
            app.modals.confirm.pending_action,
            Some(UiAction::RunForeachConfirmed { dry_run: false })
        ));
        assert!(
            app.foreach_state.active_preset_requires_confirm,
            "flag must stay armed if user cancels confirmation"
        );

        // User cancels confirmation modal -> subsequent RunForeach must STILL require confirmation
        app.modals.confirm = Default::default();
        app.handle_actions(&ctx, vec![UiAction::RunForeach { dry_run: false }]);
        assert!(app.modals.confirm.open);

        // RunPresetOnSingle with destructive preset must also gate behind confirmation modal
        app.modals.confirm = Default::default();
        let destructive = CommandPreset {
            id: "builtin-reset-clean".into(),
            name: "Reset Hard & Clean".into(),
            description: String::new(),
            command: "git reset --hard && git clean -fd".into(),
            shell: ShellMode::GitBash,
            parallel: false,
            stop_on_error: true,
            requires_confirmation: true,
            builtin: true,
        };
        app.handle_actions(
            &ctx,
            vec![UiAction::RunPresetOnSingle {
                id: "libs/core".into(),
                preset: destructive,
            }],
        );
        assert!(app.modals.confirm.open);
        assert!(matches!(
            app.modals.confirm.pending_action,
            Some(UiAction::RunPresetOnSingleConfirmed { .. })
        ));
    }

    #[test]
    fn test_composer_retained_on_error_and_cleared_on_success() {
        let ctx = Context::default();
        let mut app = make_test_app();
        app.diff_state.commit_message = "Important commit message".into();
        app.stash_state.message = "WIP stash".into();
        app.pending_mutations = 2;

        // Error outcome preserves user's commit message
        let _ = app.event_tx.send(AppEvent::OperationFinished {
            repo_gen: app.repo_gen,
            clear_composer: Some(ComposerKind::DiffCommit),
            outcome: MutationOutcome {
                message: "Commit failed: nothing to commit".into(),
                is_error: true,
                refresh_repo: false,
                refresh_diff: false,
            },
        });
        app.drain_events(&ctx);
        assert_eq!(app.diff_state.commit_message, "Important commit message");

        // Success outcome clears stash message
        let _ = app.event_tx.send(AppEvent::OperationFinished {
            repo_gen: app.repo_gen,
            clear_composer: Some(ComposerKind::StashMessage),
            outcome: MutationOutcome {
                message: "Saved stash.".into(),
                is_error: false,
                refresh_repo: false,
                refresh_diff: false,
            },
        });
        app.drain_events(&ctx);
        assert!(app.stash_state.message.is_empty());
        assert_eq!(app.pending_mutations, 0);
    }

    #[test]
    fn test_failed_open_repo_preserves_existing_repo_path() {
        let ctx = Context::default();
        let mut app = make_test_app();
        let original = app.repo_path.clone();

        // Simulate failed RepoLoaded for current repo_gen
        let _ = app.event_tx.send(AppEvent::RepoLoaded {
            repo_gen: app.repo_gen,
            result: Err("Not a Git repository".into()),
        });
        app.drain_events(&ctx);
        assert_eq!(app.repo_path, original);
    }

    #[test]
    fn test_remove_recent_repo_action_updates_list() {
        let ctx = Context::default();
        let mut app = make_test_app();
        app.config.recent_repos = vec![
            PathBuf::from(r"C:\repos\alpha"),
            PathBuf::from(r"C:\repos\beta"),
        ];

        app.handle_actions(
            &ctx,
            vec![UiAction::RemoveRecentRepo(PathBuf::from("C:/repos/alpha"))],
        );

        assert_eq!(
            app.config.recent_repos,
            vec![PathBuf::from(r"C:\repos\beta")]
        );
    }

    #[test]
    fn test_branches_tab_and_worktree_modal_gating() {
        let ctx = Context::default();
        let mut app = make_test_app();
        let root_path: PathBuf = ["repos", "alpha"].iter().collect();
        app.snapshot = Some(RepoSnapshot {
            root_path,
            repo_name: "alpha".into(),
            branch: crate::git::BranchState::Branch("main".into()),
            head_sha: "aaaaaaa".into(),
            head_subject: "init".into(),
            ahead: 0,
            behind: 0,
            staged_count: 0,
            unstaged_count: 0,
            untracked_count: 0,
            tree: Vec::new(),
            flat_submodules: Vec::new(),
        });

        assert!(!app.any_modal_open());
        app.handle_actions(&ctx, vec![UiAction::OpenWorktreesView]);
        assert_eq!(app.active_tab, WorkspaceTab::Branches);
        assert_eq!(app.branches_state.sub_view, BranchesSubView::Worktrees);

        app.handle_actions(&ctx, vec![UiAction::OpenAddWorktreeModal]);
        assert!(app.any_modal_open());
        assert_eq!(app.worktree_modals.add.repo_name, "alpha");
        assert!(app.worktree_modals.add.parent_dir.ends_with("repos"));
    }

    #[test]
    fn test_welcome_and_workspace_render_without_negative_width_panic() {
        let ctx = Context::default();
        theme::apply_obsidian_theme(&ctx);

        let run_frame = |ctx: &Context, app: &mut SubFlowApp, size: egui::Vec2| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::pos2(0.0, 0.0), size)),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                app.render_ui(ui);
            });
            out.textures_delta.clear();
        };

        // 1. Welcome screen (snapshot == None) at normal and very narrow viewport widths
        let mut app = make_test_app();
        app.config.recent_repos = vec![PathBuf::from(r"C:\repos\alpha")];
        for width in [1200.0_f32, 360.0_f32] {
            run_frame(&ctx, &mut app, vec2(width, 720.0));
        }

        // 2. Open workspace across all 7 tabs + Command Palette + Add Worktree modal
        app.snapshot = Some(RepoSnapshot {
            root_path: PathBuf::from(r"C:\repos\alpha"),
            repo_name: "alpha".into(),
            branch: crate::git::BranchState::Branch("main".into()),
            head_sha: "aaaaaaa".into(),
            head_subject: "init".into(),
            ahead: 0,
            behind: 0,
            staged_count: 0,
            unstaged_count: 0,
            untracked_count: 0,
            tree: Vec::new(),
            flat_submodules: Vec::new(),
        });
        for tab in [
            WorkspaceTab::ForeachOutput,
            WorkspaceTab::ChangesDiff,
            WorkspaceTab::History,
            WorkspaceTab::PointerSync,
            WorkspaceTab::Health,
            WorkspaceTab::SubmoduleInfo,
            WorkspaceTab::Branches,
            WorkspaceTab::Search,
        ] {
            app.active_tab = tab;
            run_frame(&ctx, &mut app, vec2(1280.0, 800.0));
        }
        app.branches_state.sub_view = BranchesSubView::Worktrees;
        app.palette_state.open_fresh();
        run_frame(&ctx, &mut app, vec2(900.0, 640.0));

        app.palette_state.open = false;
        app.open_add_worktree_modal(None);
        run_frame(&ctx, &mut app, vec2(900.0, 640.0));
    }

    fn sample_alpha_root() -> PathBuf {
        ["repos", "alpha"].iter().collect()
    }

    fn make_rich_snapshot() -> RepoSnapshot {
        let root = sample_alpha_root();
        let nested_child = crate::git::SubmoduleNode {
            id: "libs/core/nested".into(),
            name: "nested".into(),
            rel_path: PathBuf::from("libs/core/nested"),
            abs_path: root.join("libs").join("core").join("nested"),
            url: "https://example.com/nested.git".into(),
            tracked_branch: Some("main".into()),
            recorded_sha: "3333333333333333333333333333333333333333".into(),
            head_sha: Some("3333333333333333333333333333333333333333".into()),
            head_subject: Some("nested clean".into()),
            branch: crate::git::BranchState::Branch("main".into()),
            state: InitState::Clean,
            pointer_staged_in_parent: false,
            staged_count: 0,
            unstaged_count: 0,
            untracked_count: 0,
            ahead: 0,
            behind: 0,
            depth: 1,
            parent_id: Some("libs/core".into()),
            children: Vec::new(),
        };

        let core = crate::git::SubmoduleNode {
            id: "libs/core".into(),
            name: "libs/core".into(),
            rel_path: PathBuf::from("libs/core"),
            abs_path: root.join("libs").join("core"),
            url: "https://example.com/core.git".into(),
            tracked_branch: Some("main".into()),
            recorded_sha: "1111111111111111111111111111111111111111".into(),
            head_sha: Some("1111111111111111111111111111111111111111".into()),
            head_subject: Some("core dirty".into()),
            branch: crate::git::BranchState::Branch("main".into()),
            state: InitState::Clean,
            pointer_staged_in_parent: false,
            staged_count: 1,
            unstaged_count: 0,
            untracked_count: 0,
            ahead: 0,
            behind: 0,
            depth: 0,
            parent_id: None,
            children: vec![nested_child.clone()],
        };

        let ui_lib = crate::git::SubmoduleNode {
            id: "libs/ui".into(),
            name: "libs/ui".into(),
            rel_path: PathBuf::from("libs/ui"),
            abs_path: root.join("libs").join("ui"),
            url: "https://example.com/ui.git".into(),
            tracked_branch: Some("main".into()),
            recorded_sha: "2222222222222222222222222222222222222222".into(),
            head_sha: Some("9999999999999999999999999999999999999999".into()),
            head_subject: Some("ui drifted".into()),
            branch: crate::git::BranchState::Detached,
            state: InitState::PointerDrift,
            pointer_staged_in_parent: false,
            staged_count: 0,
            unstaged_count: 0,
            untracked_count: 0,
            ahead: 1,
            behind: 0,
            depth: 0,
            parent_id: None,
            children: Vec::new(),
        };

        let uninit = crate::git::SubmoduleNode {
            id: "libs/uninit".into(),
            name: "libs/uninit".into(),
            rel_path: PathBuf::from("libs/uninit"),
            abs_path: root.join("libs").join("uninit"),
            url: "https://example.com/uninit.git".into(),
            tracked_branch: None,
            recorded_sha: "4444444444444444444444444444444444444444".into(),
            head_sha: None,
            head_subject: None,
            branch: crate::git::BranchState::Unknown,
            state: InitState::Uninitialized,
            pointer_staged_in_parent: false,
            staged_count: 0,
            unstaged_count: 0,
            untracked_count: 0,
            ahead: 0,
            behind: 0,
            depth: 0,
            parent_id: None,
            children: Vec::new(),
        };

        RepoSnapshot {
            root_path: root,
            repo_name: "alpha".into(),
            branch: crate::git::BranchState::Branch("main".into()),
            head_sha: "aaaa111111111111111111111111111111111111".into(),
            head_subject: "root init".into(),
            ahead: 0,
            behind: 0,
            staged_count: 0,
            unstaged_count: 1,
            untracked_count: 0,
            tree: vec![core.clone(), ui_lib.clone(), uninit.clone()],
            flat_submodules: vec![core, nested_child, ui_lib, uninit],
        }
    }

    #[test]
    fn test_stale_generation_events_are_dropped_across_all_channels() {
        let ctx = Context::default();
        let mut app = make_test_app();
        app.snapshot = Some(make_rich_snapshot());
        app.repo_gen = 5;
        app.focus_gen = 5;
        app.file_diff_gen = 5;
        app.stash_diff_gen = 5;
        app.history_gen = 5;
        app.commit_detail_gen = 5;
        app.health_gen = 5;
        app.pointer_logs_gen = 5;
        app.clone_run_id = 5;

        app.stash_state.selected_ref = Some("stash@{0}".into());
        app.history_state.selected_sha = Some("deadbeef".into());
        app.diff_state.diff_text = "keep-diff".into();
        app.stash_state.diff_text = "keep-stash-diff".into();
        app.history_state.patch_text = "keep-patch".into();

        // Active runner & pipeline with run_id = 10
        let req = ForeachRequest {
            run_id: 10,
            command: "git status".into(),
            shell: ShellMode::DirectGit,
            targets: Vec::new(),
            mode: ExecutionMode::Sequential {
                stop_on_error: false,
            },
            dry_run: true,
        };
        app.last_run = Some(ForeachRunState::new(&req));
        let preq = PipelineRequest {
            run_id: 10,
            pipeline: empty_workflow_draft(),
            targets: Vec::new(),
            max_workers: 1,
            dry_run: true,
        };
        app.last_pipeline = Some(PipelineRunState::new(&preq));

        // Send stale events across every single generation-guarded channel
        let _ = app.event_tx.send(AppEvent::RepoLoaded {
            repo_gen: 4,
            result: Err("stale error".into()),
        });
        let _ = app.event_tx.send(AppEvent::DiffChangesLoaded {
            repo_gen: 5,
            focus_gen: 4,
            target: FocusTarget::Root,
            changes: Ok(Vec::new()),
            branches: vec!["stale-branch".into()],
        });
        let _ = app.event_tx.send(AppEvent::FileDiffLoaded {
            repo_gen: 5,
            file_diff_gen: 4,
            path: "a.rs".into(),
            staged: false,
            untracked: false,
            diff: "STALE".into(),
            parsed_diff: None,
        });
        let _ = app.event_tx.send(AppEvent::StashesLoaded {
            repo_gen: 5,
            focus_gen: 4,
            target: FocusTarget::Root,
            entries: vec![StashEntry {
                index: 9,
                reference: "stash@{9}".into(),
                message: "stale".into(),
                relative_date: "1m ago".into(),
            }],
        });
        let _ = app.event_tx.send(AppEvent::StashDiffLoaded {
            repo_gen: 5,
            stash_diff_gen: 4,
            reference: "stash@{0}".into(),
            diff: "STALE".into(),
        });
        let _ = app.event_tx.send(AppEvent::RepoMetaLoaded {
            repo_gen: 5,
            focus_gen: 4,
            target: FocusTarget::Root,
            remotes: vec![RemoteInfo {
                name: "stale".into(),
                fetch_url: "u".into(),
                push_url: "u".into(),
            }],
            tags: Vec::new(),
        });
        let _ = app.event_tx.send(AppEvent::HistoryLoaded {
            repo_gen: 5,
            history_gen: 4,
            target: FocusTarget::Root,
            graph_rows: Ok(vec![CommitGraphRow {
                commit: CommitSummary {
                    sha: "111".into(),
                    short_sha: "111".into(),
                    author: "a".into(),
                    relative_date: "now".into(),
                    subject: "stale".into(),
                    refs: Vec::new(),
                },
                parents: Vec::new(),
                lane: 0,
                color_idx: 0,
                merge_in_lanes: Vec::new(),
                outgoing_edges: Vec::new(),
                pass_through_lanes: Vec::new(),
            }]),
        });
        let _ = app.event_tx.send(AppEvent::CommitDetailsLoaded {
            repo_gen: 5,
            commit_detail_gen: 4,
            sha: "deadbeef".into(),
            files: Vec::new(),
            patch: "STALE".into(),
        });
        let _ = app.event_tx.send(AppEvent::HealthAuditLoaded {
            repo_gen: 5,
            health_gen: 4,
            issues: vec![HealthIssue {
                id: "stale-issue".into(),
                kind: crate::git::health::HealthIssueKind::DetachedHead {
                    suggested_branch: "main".into(),
                },
                severity: crate::git::health::HealthSeverity::Warning,
                submodule_id: "libs/core".into(),
                submodule_path: sample_alpha_root().join("libs").join("core"),
                parent_repo_path: sample_alpha_root(),
                rel_path_in_parent: "libs/core".into(),
                title: "stale".into(),
                detail: "stale".into(),
                fix_label: None,
                safe_for_batch_fix: false,
            }],
        });
        let _ = app.event_tx.send(AppEvent::PointerLogsLoaded {
            repo_gen: 5,
            pointer_logs_gen: 4,
            logs: HashMap::from([("libs/ui".into(), vec!["stale".into()])]),
        });
        let _ = app.event_tx.send(AppEvent::Clone {
            clone_run_id: 4,
            event: CloneEvent::Finished(Err("stale clone".into())),
        });
        let _ = app.event_tx.send(AppEvent::BranchesAndWorktreesLoaded {
            repo_gen: 5,
            focus_gen: 4,
            target: FocusTarget::Root,
            branches: vec![BranchInfo {
                name: "stale".into(),
                full_ref: "refs/heads/stale".into(),
                kind: crate::git::branch::BranchKind::Local,
                remote_name: None,
                is_current: false,
                short_sha: "111".into(),
                upstream: None,
                track: crate::git::branch::TrackStatus::default(),
                worktree_path: None,
                relative_date: "1m ago".into(),
                subject: "s".into(),
            }],
            worktrees: Vec::new(),
            op_state: RepoOpState {
                rebase_in_progress: true,
                merge_in_progress: false,
            },
        });
        let _ = app.event_tx.send(AppEvent::RootWorktreesLoaded {
            repo_gen: 4,
            worktrees: vec![WorktreeInfo {
                path: PathBuf::from(r"C:\stale"),
                head_sha: "111".into(),
                branch: None,
                is_bare: false,
                is_detached: true,
                is_main: false,
                is_current: false,
                locked: false,
                lock_reason: None,
                prunable: false,
                prunable_reason: None,
            }],
        });
        let _ = app
            .event_tx
            .send(AppEvent::Runner(RunnerEvent::RunCompleted { run_id: 9 }));
        let _ = app
            .event_tx
            .send(AppEvent::Pipeline(PipelineEvent::PipelineCompleted {
                run_id: 9,
            }));

        app.drain_events(&ctx);

        assert!(app.toast.is_none());
        assert!(app.focused_branches.is_empty());
        assert_eq!(app.diff_state.diff_text, "keep-diff");
        assert!(app.stash_state.entries.is_empty());
        assert_eq!(app.stash_state.diff_text, "keep-stash-diff");
        assert!(app.focused_remotes.is_empty());
        assert!(app.history_state.commits.is_empty());
        assert_eq!(app.history_state.patch_text, "keep-patch");
        assert!(app.health_state.issues.is_empty());
        assert!(app.pointer_sync_state.commit_logs.is_empty());
        assert!(app.clone_modal.error.is_none());
        assert!(app.branches_state.branches.is_empty());
        assert!(app.root_worktrees.is_empty());
        assert!(app.last_run.as_ref().unwrap().is_running());
        assert!(app.last_pipeline.as_ref().unwrap().is_running());
    }

    #[test]
    fn test_resolve_foreach_targets_scopes_and_nested_parent_resolution() {
        let mut app = make_test_app();
        let snap = make_rich_snapshot();
        app.snapshot = Some(snap.clone());

        // Default: no explicit selection, include_nested=true, include_root=false -> all 4 submodules
        app.tree_state.include_root_in_foreach = false;
        app.tree_state.include_nested_in_foreach = true;
        let all = app.resolve_foreach_targets(None);
        assert_eq!(all.len(), 4);

        // Exclude nested -> 3 direct submodules
        app.tree_state.include_nested_in_foreach = false;
        let direct = app.resolve_foreach_targets(None);
        assert_eq!(direct.len(), 3);
        assert!(direct.iter().all(|t| t.id != "libs/core/nested"));

        // Filtered visible (search "ui")
        app.tree_state.search = "ui".into();
        let filtered = app.resolve_foreach_targets(None);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].id, "libs/ui");
        app.tree_state.search.clear();

        // Explicit selection overrides filter
        app.tree_state.include_nested_in_foreach = true;
        app.tree_state.selected_ids.insert("libs/core".into());
        app.tree_state
            .selected_ids
            .insert("libs/core/nested".into());
        let selected = app.resolve_foreach_targets(None);
        assert_eq!(selected.len(), 2);

        // force_include_root = Some(true) prepends root with dirty flag
        let with_root = app.resolve_foreach_targets(Some(true));
        assert_eq!(with_root.len(), 3);
        assert_eq!(with_root[0].id, ".");
        assert!(with_root[0].is_dirty);

        // force_include_root = Some(false) overrides tree_state.include_root_in_foreach
        app.tree_state.include_root_in_foreach = true;
        let without_root = app.resolve_foreach_targets(Some(false));
        assert!(without_root.iter().all(|t| t.id != "."));

        // resolve_submodule_parent for direct vs nested submodule
        let (p_direct, rel_direct) =
            SubFlowApp::resolve_submodule_parent(&snap, "libs/core").unwrap();
        assert_eq!(p_direct, sample_alpha_root());
        assert_eq!(rel_direct, "libs/core");

        let (p_nested, rel_nested) =
            SubFlowApp::resolve_submodule_parent(&snap, "libs/core/nested").unwrap();
        assert_eq!(p_nested, sample_alpha_root().join("libs").join("core"));
        assert_eq!(rel_nested, "nested");
    }

    #[test]
    fn test_selection_preset_and_confirm_modal_actions() {
        let ctx = Context::default();
        let mut app = make_test_app();
        app.snapshot = Some(make_rich_snapshot());

        // SelectDirty -> only libs/core
        app.handle_actions(&ctx, vec![UiAction::SelectDirty]);
        assert_eq!(app.tree_state.selected_ids.len(), 1);
        assert!(app.tree_state.selected_ids.contains("libs/core"));

        // SelectDrifted -> only libs/ui
        app.handle_actions(&ctx, vec![UiAction::SelectDrifted]);
        assert_eq!(app.tree_state.selected_ids.len(), 1);
        assert!(app.tree_state.selected_ids.contains("libs/ui"));

        // SelectNone -> empty
        app.handle_actions(&ctx, vec![UiAction::SelectNone]);
        assert!(app.tree_state.selected_ids.is_empty());

        // SelectAllFiltered with search "core" -> libs/core & libs/core/nested
        app.tree_state.search = "core".into();
        app.handle_actions(&ctx, vec![UiAction::SelectAllFiltered]);
        assert_eq!(app.tree_state.selected_ids.len(), 2);
        app.tree_state.search.clear();

        // SelectGroup drops nonexistent IDs
        app.handle_actions(
            &ctx,
            vec![UiAction::SelectGroup(vec![
                "libs/ui".into(),
                "libs/ghost".into(),
            ])],
        );
        assert_eq!(app.tree_state.selected_ids.len(), 1);
        assert!(app.tree_state.selected_ids.contains("libs/ui"));

        // ApplyPreset updates foreach_state
        let preset = CommandPreset {
            id: "p1".into(),
            name: "Hard Reset".into(),
            description: String::new(),
            command: "git reset --hard".into(),
            shell: ShellMode::PowerShell,
            parallel: false,
            stop_on_error: true,
            requires_confirmation: true,
            builtin: false,
        };
        app.handle_actions(&ctx, vec![UiAction::ApplyPreset(preset)]);
        assert_eq!(app.foreach_state.command, "git reset --hard");
        assert_eq!(app.foreach_state.shell, ShellMode::PowerShell);
        assert!(!app.foreach_state.parallel);
        assert!(app.foreach_state.stop_on_error);
        assert!(app.foreach_state.active_preset_requires_confirm);

        // Focus libs/core and verify all 6 destructive Request* actions capture exact repo_path
        app.focus = FocusTarget::Submodule("libs/core".into());
        let expected_repo = sample_alpha_root().join("libs").join("core");

        app.handle_actions(
            &ctx,
            vec![UiAction::RequestDiscardFile {
                path: "src/lib.rs".into(),
                untracked: false,
            }],
        );
        assert!(matches!(
            &app.modals.confirm.pending_action,
            Some(UiAction::DiscardFileConfirmed { repo_path, path, untracked: false })
                if repo_path == &expected_repo && path == "src/lib.rs"
        ));

        app.handle_actions(&ctx, vec![UiAction::RequestDropStash("stash@{0}".into())]);
        assert!(matches!(
            &app.modals.confirm.pending_action,
            Some(UiAction::DropStashConfirmed { repo_path, reference })
                if repo_path == &expected_repo && reference == "stash@{0}"
        ));

        app.handle_actions(&ctx, vec![UiAction::RequestFocusedForcePush]);
        assert!(matches!(
            &app.modals.confirm.pending_action,
            Some(UiAction::FocusedPushConfirmed { repo_path, force_with_lease: true })
                if repo_path == &expected_repo
        ));

        app.handle_actions(
            &ctx,
            vec![UiAction::RequestDeleteBranch {
                branch: "old".into(),
                force: true,
            }],
        );
        assert!(matches!(
            &app.modals.confirm.pending_action,
            Some(UiAction::DeleteBranchConfirmed { repo_path, branch, force: true })
                if repo_path == &expected_repo && branch == "old"
        ));

        app.handle_actions(&ctx, vec![UiAction::RequestRemoveRemote("upstream".into())]);
        assert!(matches!(
            &app.modals.confirm.pending_action,
            Some(UiAction::RemoveRemoteConfirmed { repo_path, name })
                if repo_path == &expected_repo && name == "upstream"
        ));

        app.handle_actions(&ctx, vec![UiAction::RequestDeleteTag("v0.1.0".into())]);
        assert!(matches!(
            &app.modals.confirm.pending_action,
            Some(UiAction::DeleteTagConfirmed { repo_path, name })
                if repo_path == &expected_repo && name == "v0.1.0"
        ));
    }

    #[test]
    fn test_branch_worktree_actions_and_self_remove_guard() {
        let ctx = Context::default();
        let mut app = make_test_app();
        app.snapshot = Some(make_rich_snapshot());
        let root = sample_alpha_root();

        // RequestDeleteRemoteBranch opens confirm modal with exact repo_path
        app.handle_branch_worktree_actions(
            &ctx,
            vec![BranchWorktreeAction::RequestDeleteRemoteBranch {
                remote: "origin".into(),
                branch: "feature/old".into(),
            }],
        );
        assert!(app.modals.confirm.open);
        assert!(matches!(
            &app.modals.confirm.pending_action,
            Some(UiAction::DeleteRemoteBranchConfirmed { repo_path, remote, branch })
                if repo_path == &root && remote == "origin" && branch == "feature/old"
        ));

        // Worktree modal openers pre-fill fields cleanly
        let wt_path: PathBuf = ["repos", "alpha-wt"].iter().collect();
        app.handle_branch_worktree_actions(
            &ctx,
            vec![
                BranchWorktreeAction::OpenLockWorktreeModal(wt_path.clone()),
                BranchWorktreeAction::OpenMoveWorktreeModal(wt_path.clone()),
                BranchWorktreeAction::OpenRemoveWorktreeModal {
                    path: wt_path.clone(),
                    branch: Some("feat".into()),
                    locked: true,
                },
                BranchWorktreeAction::OpenSetUpstreamModal {
                    branch: "feat".into(),
                    current_upstream: Some("origin/feat".into()),
                },
            ],
        );
        assert!(app.worktree_modals.lock_wt.open);
        assert_eq!(app.worktree_modals.lock_wt.path, wt_path);
        assert!(app.worktree_modals.move_wt.open);
        assert_eq!(app.worktree_modals.move_wt.new_folder_name, "alpha-wt");
        assert!(app.worktree_modals.remove_wt.open);
        assert!(app.worktree_modals.remove_wt.locked);
        assert!(app.worktree_modals.set_upstream.open);
        assert_eq!(app.worktree_modals.set_upstream.upstream, "origin/feat");

        // Self-removal guard: attempting to remove the currently open repo sets error toast and does NOT spawn mutation
        let before_mutations = app.pending_mutations;
        app.handle_worktree_modal_outcomes(
            &ctx,
            vec![WorktreeModalOutcome::RemoveWorktree {
                path: PathBuf::from("repos/alpha"),
                force: false,
                force_locked: false,
            }],
        );
        assert_eq!(app.pending_mutations, before_mutations);
        let (msg, is_err, _) = app.toast.as_ref().expect("expected guard toast");
        assert!(*is_err);
        assert!(msg.contains("Switch to another worktree"));

        // WorktreeAdded event handling: Ok with warning, Ok clean, and Err
        app.pending_mutations = 3;
        let _ = app.event_tx.send(AppEvent::WorktreeAdded {
            repo_gen: app.repo_gen,
            open_after_create: false,
            open_in_new_tab: false,
            result: Ok(AddWorktreeResult {
                path: wt_path.clone(),
                submodules_initialized: false,
                warning: Some("Submodule init skipped".into()),
            }),
        });
        app.drain_events(&ctx);
        assert_eq!(app.toast.as_ref().unwrap().0, "Submodule init skipped");
        assert!(app.toast.as_ref().unwrap().1);

        let _ = app.event_tx.send(AppEvent::WorktreeAdded {
            repo_gen: app.repo_gen,
            open_after_create: false,
            open_in_new_tab: false,
            result: Ok(AddWorktreeResult {
                path: wt_path,
                submodules_initialized: true,
                warning: None,
            }),
        });
        app.drain_events(&ctx);
        assert!(
            app.toast
                .as_ref()
                .unwrap()
                .0
                .contains("submodules initialized")
        );
        assert!(!app.toast.as_ref().unwrap().1);

        let _ = app.event_tx.send(AppEvent::WorktreeAdded {
            repo_gen: app.repo_gen,
            open_after_create: false,
            open_in_new_tab: false,
            result: Err("branch already checked out".into()),
        });
        app.drain_events(&ctx);
        assert!(
            app.toast
                .as_ref()
                .unwrap()
                .0
                .contains("Add worktree failed")
        );
        assert!(app.toast.as_ref().unwrap().1);
        assert_eq!(app.pending_mutations, 0);
    }

    #[test]
    fn test_reset_state_for_repo_switch_bumps_generations_and_clears_panels() {
        let mut app = make_test_app();
        let cancel = Arc::new(AtomicBool::new(false));
        app.cancel_flag = Some(cancel.clone());
        app.focus = FocusTarget::Submodule("libs/core".into());
        app.tree_state.selected_ids.insert("libs/core".into());
        app.diff_state.diff_text = "diff".into();
        app.stash_state.diff_text = "stash".into();
        app.history_state.patch_text = "patch".into();
        app.focused_branches = vec!["main".into()];
        app.modals.confirm.open = true;
        app.worktree_modals.lock_wt.open = true;

        let gens_before = (
            app.focus_gen,
            app.file_diff_gen,
            app.stash_diff_gen,
            app.history_gen,
            app.commit_detail_gen,
            app.health_gen,
            app.pointer_logs_gen,
        );

        app.reset_state_for_repo_switch();

        assert!(cancel.load(Ordering::Relaxed));
        assert!(app.cancel_flag.is_none());
        assert_eq!(app.focus, FocusTarget::Root);
        assert!(app.tree_state.selected_ids.is_empty());
        assert!(app.diff_state.diff_text.is_empty());
        assert!(app.stash_state.diff_text.is_empty());
        assert!(app.history_state.patch_text.is_empty());
        assert!(app.focused_branches.is_empty());
        assert!(!app.modals.any_open());
        assert!(!app.worktree_modals.any_open());
        assert_eq!(app.focus_gen, gens_before.0 + 1);
        assert_eq!(app.file_diff_gen, gens_before.1 + 1);
        assert_eq!(app.stash_diff_gen, gens_before.2 + 1);
        assert_eq!(app.history_gen, gens_before.3 + 1);
        assert_eq!(app.commit_detail_gen, gens_before.4 + 1);
        assert_eq!(app.health_gen, gens_before.5 + 1);
        assert_eq!(app.pointer_logs_gen, gens_before.6 + 1);
    }

    #[test]
    fn test_watcher_triggered_respects_pause_loading_and_pending_mutations() {
        let ctx = Context::default();
        let mut app = make_test_app();
        app.repo_gen = 10;
        app.watcher_gen = 10;

        // 1. Stale watcher_gen -> ignored (repo_gen unchanged, loading_repo stays false)
        let _ = app
            .event_tx
            .send(AppEvent::WatcherTriggered { repo_gen: 9 });
        app.drain_events(&ctx);
        assert_eq!(app.repo_gen, 10);
        assert!(!app.loading_repo);

        // 2. live_watch_enabled == false -> ignored
        app.config.live_watch_enabled = false;
        let _ = app
            .event_tx
            .send(AppEvent::WatcherTriggered { repo_gen: 10 });
        app.drain_events(&ctx);
        assert_eq!(app.repo_gen, 10);
        app.config.live_watch_enabled = true;

        // 3. loading_repo == true -> ignored
        app.loading_repo = true;
        let _ = app
            .event_tx
            .send(AppEvent::WatcherTriggered { repo_gen: 10 });
        app.drain_events(&ctx);
        assert_eq!(app.repo_gen, 10);
        app.loading_repo = false;

        // 4. pending_mutations > 0 -> ignored
        app.pending_mutations = 1;
        let _ = app
            .event_tx
            .send(AppEvent::WatcherTriggered { repo_gen: 10 });
        app.drain_events(&ctx);
        assert_eq!(app.repo_gen, 10);
        app.pending_mutations = 0;

        // 5. All clear -> triggers refresh_repo (bumps repo_gen and sets loading_repo = true)
        app.repo_path = Some(PathBuf::from("nonexistent-watcher-test-repo"));
        let _ = app
            .event_tx
            .send(AppEvent::WatcherTriggered { repo_gen: 10 });
        app.drain_events(&ctx);
        assert_eq!(app.repo_gen, 11);
        assert!(app.loading_repo);

        // 6. Regression: after refresh completes (repo_gen == 11 while watcher_gen stays 10),
        // subsequent WatcherTriggered events from the same watcher MUST STILL trigger refresh!
        app.loading_repo = false;
        let _ = app
            .event_tx
            .send(AppEvent::WatcherTriggered { repo_gen: 10 });
        app.drain_events(&ctx);
        assert_eq!(app.repo_gen, 12);
        assert!(app.loading_repo);
    }

    #[test]
    fn test_is_busy_tracks_async_loading_flags_and_excludes_clone_preview() {
        let ctx = Context::default();
        let mut app = make_test_app();
        assert!(!app.is_busy());
        assert!(!app.has_snapshot());

        // clone_modal.running intentionally excluded so OpenCloneModalPreview never hangs is_busy()
        app.clone_modal.running = true;
        assert!(!app.is_busy());
        app.clone_modal.running = false;

        // File diff loading flag set -> busy; stale event keeps busy; matching event clears
        app.file_diff_gen = 3;
        app.loading_file_diff = true;
        assert!(app.is_busy());
        let _ = app.event_tx.send(AppEvent::FileDiffLoaded {
            repo_gen: app.repo_gen,
            file_diff_gen: 2,
            path: "a.rs".into(),
            staged: false,
            untracked: false,
            diff: String::new(),
            parsed_diff: None,
        });
        app.drain_events(&ctx);
        assert!(app.loading_file_diff);
        let _ = app.event_tx.send(AppEvent::FileDiffLoaded {
            repo_gen: app.repo_gen,
            file_diff_gen: 3,
            path: "a.rs".into(),
            staged: false,
            untracked: false,
            diff: "+hi".into(),
            parsed_diff: None,
        });
        app.drain_events(&ctx);
        assert!(!app.loading_file_diff);
        assert!(!app.is_busy());

        // Stash diff loading flag
        app.stash_diff_gen = 4;
        app.loading_stash_diff = true;
        assert!(app.is_busy());
        let _ = app.event_tx.send(AppEvent::StashDiffLoaded {
            repo_gen: app.repo_gen,
            stash_diff_gen: 4,
            reference: "stash@{0}".into(),
            diff: "diff".into(),
        });
        app.drain_events(&ctx);
        assert!(!app.loading_stash_diff);
        assert!(!app.is_busy());

        // Pointer logs loading flag
        app.pointer_logs_gen = 5;
        app.loading_pointer_logs = true;
        assert!(app.is_busy());
        let _ = app.event_tx.send(AppEvent::PointerLogsLoaded {
            repo_gen: app.repo_gen,
            pointer_logs_gen: 5,
            logs: HashMap::new(),
        });
        app.drain_events(&ctx);
        assert!(!app.loading_pointer_logs);
        assert!(!app.is_busy());

        // Root worktrees loading flag (single worktree clears immediately; >1 waits for statuses)
        app.loading_root_worktrees = true;
        assert!(app.is_busy());
        let _ = app.event_tx.send(AppEvent::RootWorktreesLoaded {
            repo_gen: app.repo_gen,
            worktrees: Vec::new(),
        });
        app.drain_events(&ctx);
        assert!(!app.loading_root_worktrees);
        assert!(!app.is_busy());
    }

    #[test]
    fn test_ephemeral_watcher_guard_and_set_theme_no_toast() {
        let ctx = Context::default();
        let mut app = make_test_app();
        app.config.ephemeral = true;
        app.config.live_watch_enabled = true;
        app.ensure_watcher(ctx.clone(), PathBuf::from("."));
        assert!(app.watcher.is_none());

        app.apply_doc_scene(
            &ctx,
            DocSceneCommand::SetTheme {
                mode: crate::config::ThemeMode::CrispLight,
                zoom: 1.15,
            },
        );
        assert!(app.toast.is_none(), "SetTheme must not emit a toast");
        assert_eq!(app.config.theme_mode, crate::config::ThemeMode::CrispLight);
        assert!(!app.config.dark_mode);
        assert!((app.config.ui_zoom - 1.15).abs() < 0.001);
    }

    #[test]
    fn test_multi_tab_event_routing_and_closed_tab_drop() {
        let ctx = Context::default();
        let mut app = make_test_app();
        app.config.ephemeral = true;
        app.repo_gen = 1;
        app.loading_root_worktrees = true;
        let tab0_tx = app.event_tx.clone();

        // Open tab 1 (switches active tab to index 1)
        app.new_workspace_tab();
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.active_tab_idx, 1);
        app.repo_path = Some(PathBuf::from("C:/repos/beta"));
        app.repo_gen = 7;
        app.loading_root_worktrees = true;

        // Send event tagged for background tab 0: must clear tab 0's loading flag WITHOUT touching tab 1!
        let _ = tab0_tx.send(AppEvent::RootWorktreesLoaded {
            repo_gen: 1,
            worktrees: Vec::new(),
        });
        app.drain_events(&ctx);
        assert!(
            app.loading_root_worktrees,
            "active tab 1 must be unaffected"
        );

        // Switch back to tab 0 -> its loading flag was cleared in the background
        app.select_workspace_tab(0);
        assert!(!app.loading_root_worktrees);

        // Open tab 2, capture its sender, close tab 2, then emit event -> must be dropped cleanly
        app.new_workspace_tab();
        let tab2_tx = app.event_tx.clone();
        app.repo_gen = 99;
        app.close_workspace_tab(app.active_tab_idx);
        let _ = tab2_tx.send(AppEvent::RootWorktreesLoaded {
            repo_gen: 99,
            worktrees: Vec::new(),
        });
        app.drain_events(&ctx);
        assert_eq!(app.tabs.len(), 2);
    }

    #[test]
    fn test_interactive_rebase_finished_clears_loading_and_pending_mutations() {
        let ctx = Context::default();
        let mut app = make_test_app();
        app.repo_gen = 4;

        // 1. Stacked completion clears loading & reveals post-rebase push branches
        app.rebase_modal.open = true;
        app.rebase_modal.loading = true;
        app.pending_mutations = 1;
        let _ = app.event_tx.send(AppEvent::InteractiveRebaseFinished {
            repo_gen: 4,
            outcome: Ok(RebaseExecOutcome::Completed),
            stacked_branches: vec!["feat/a".into(), "feat/b".into()],
        });
        app.drain_events(&ctx);
        assert!(!app.rebase_modal.loading);
        assert_eq!(app.pending_mutations, 0);
        assert!(app.rebase_modal.open);
        assert_eq!(
            app.rebase_modal.post_rebase_branches,
            vec!["feat/a".to_string(), "feat/b".to_string()]
        );

        // 2. Error outcome clears loading & surfaces error even after stale repo_gen
        app.rebase_modal.loading = true;
        app.pending_mutations = 1;
        let _ = app.event_tx.send(AppEvent::InteractiveRebaseFinished {
            repo_gen: app.repo_gen,
            outcome: Err("rebase failed".into()),
            stacked_branches: Vec::new(),
        });
        app.drain_events(&ctx);
        assert!(!app.rebase_modal.loading);
        assert_eq!(app.pending_mutations, 0);
        assert_eq!(app.rebase_modal.error.as_deref(), Some("rebase failed"));

        // 3. Stale repo_gen still decrements pending_mutations & clears loading
        app.rebase_modal.loading = true;
        app.pending_mutations = 1;
        let _ = app.event_tx.send(AppEvent::InteractiveRebaseFinished {
            repo_gen: 999,
            outcome: Err("stale".into()),
            stacked_branches: Vec::new(),
        });
        app.drain_events(&ctx);
        assert!(!app.rebase_modal.loading);
        assert_eq!(app.pending_mutations, 0);
    }

    #[test]
    fn test_multi_tab_close_cancels_active_run_and_clears_busy() {
        let mut app = make_test_app();
        app.config.ephemeral = true;
        let tab0_cancel = Arc::new(AtomicBool::new(false));
        app.cancel_flag = Some(tab0_cancel.clone());
        app.cascade_running = true;

        // Switching to a fresh Tab 1 isolates Tab 0's run state
        app.new_workspace_tab();
        assert_eq!(app.tabs.len(), 2);
        assert!(!app.cascade_running);
        assert!(!tab0_cancel.load(Ordering::Relaxed));

        // Closing Tab 0 cancels its background task flag cleanly and keeps Tab 1 unblocked
        app.close_workspace_tab(0);
        assert_eq!(app.tabs.len(), 1);
        assert!(tab0_cancel.load(Ordering::Relaxed));
        assert!(!app.is_busy());
    }

    #[test]
    fn test_snapshot_request_actions_route_through_confirm_modal() {
        let ctx = Context::default();
        let mut app = make_test_app();
        app.pointer_sync_state
            .snapshots
            .snapshots
            .push(FleetSnapshot {
                schema_version: 1,
                id: "snap-1".into(),
                name: "Pre-Release".into(),
                repo_key: "alpha".into(),
                created_at: "2026-12-01T00:00:00Z".into(),
                root_sha: "1111111111111111111111111111111111111111".into(),
                root_branch: Some("main".into()),
                root_dirty: false,
                submodules: Vec::new(),
            });

        app.handle_actions(
            &ctx,
            vec![UiAction::RequestRestoreFleetSnapshot("snap-1".into())],
        );
        assert!(app.modals.confirm.open);
        assert!(matches!(
            app.modals.confirm.pending_action,
            Some(UiAction::RestoreFleetSnapshot { ref snapshot_id, .. }) if snapshot_id == "snap-1"
        ));

        app.modals.confirm = Default::default();
        app.handle_actions(
            &ctx,
            vec![UiAction::RequestDeleteFleetSnapshot("snap-1".into())],
        );
        assert!(app.modals.confirm.open);
        assert!(matches!(
            app.modals.confirm.pending_action,
            Some(UiAction::DeleteFleetSnapshot(ref id)) if id == "snap-1"
        ));
    }
}
