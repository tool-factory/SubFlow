pub mod blame_panel;
pub mod branches_panel;
pub mod clone_modal;
pub mod conflict_view;
pub mod details_panel;
pub mod diff_panel;
pub mod diff_view;
pub mod export;
pub mod foreach_panel;
pub mod health_panel;
pub mod history_panel;
pub mod modals;
pub mod palette;
pub mod pointer_sync;
pub mod rebase_modal;
pub mod search_panel;
pub mod shortcuts;
pub mod snapshot_panel;
pub mod stash_panel;
pub mod syntax;
pub mod theme;
pub mod topology_view;
pub mod tree;
pub mod workspace_tabs;
pub mod worktree_modals;

use crate::config::{CommandPreset, ThemeMode, WorkflowPipeline};
use crate::git::ShellMode;
use crate::git::diff::PatchTarget;
use crate::git::fleet::FleetQuickOp;
use crate::git::health::{DiamondSkewGroup, HealthIssue};
use crate::git::history::ResetMode;
use crate::git::repo_ops::{PullStrategy, RemoteInfo};
use crate::git::snapshot::RestoreSnapshotOptions;
use crate::runner::TargetStatus;
use crate::ui::blame_panel::FileInspectMode;
use crate::ui::conflict_view::ConflictAction;
use crate::ui::diff_view::DiffPatchAction;
use crate::ui::export::ExportFormat;
use egui::{
    Color32, CornerRadius, CursorIcon, Frame, Margin, Response, RichText, Sense, Shadow, Stroke,
    Ui, vec2,
};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FocusTarget {
    Root,
    Submodule(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceTab {
    ForeachOutput,
    ChangesDiff,
    History,
    PointerSync,
    Health,
    SubmoduleInfo,
    Branches,
    Search,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeFilter {
    All,
    Dirty,
    Drift,
    Detached,
    Uninitialized,
}

impl TreeFilter {
    pub const ALL: [TreeFilter; 5] = [
        TreeFilter::All,
        TreeFilter::Dirty,
        TreeFilter::Drift,
        TreeFilter::Detached,
        TreeFilter::Uninitialized,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TreeFilter::All => "All",
            TreeFilter::Dirty => "Dirty",
            TreeFilter::Drift => "Drift",
            TreeFilter::Detached => "Detached",
            TreeFilter::Uninitialized => "Uninit",
        }
    }
}

#[derive(Debug, Clone)]
pub enum UiAction {
    OpenFolderDialog,
    OpenCloneModal,
    OpenInitRepoModal,
    OpenRepo(PathBuf),
    OpenRepoInNewTab(PathBuf),
    NewWorkspaceTab,
    CloseWorkspaceTab(usize),
    SelectWorkspaceTab(usize),
    NextWorkspaceTab,
    RefreshRepo,
    UpdateAllRecursive {
        remote: bool,
    },
    UpdateAllShallowRecursive,
    SyncAllRecursive,
    AbsorbGitDirs,
    UpdateSingleSubmodule {
        id: String,
        init: bool,
        remote: bool,
    },
    SyncSingleSubmodule(String),
    OpenAddSubmoduleModal,
    OpenDeinitSubmoduleModal {
        id: String,
    },
    OpenEditSubmoduleConfigModal {
        id: String,
        url: String,
        tracked_branch: Option<String>,
    },
    OpenMoveSubmoduleModal {
        id: String,
    },
    OpenRemoveSubmoduleModal {
        id: String,
        name: String,
    },
    OpenPresetEditor(Option<CommandPreset>),
    DeletePreset(String),
    ApplyPreset(CommandPreset),
    OpenWorkflowEditor(Option<WorkflowPipeline>),
    RunWorkflow {
        pipeline: WorkflowPipeline,
        dry_run: bool,
    },
    OpenFleetBranchModal,
    RunFleetQuickOp(FleetQuickOp),
    OpenSaveGroupModal,
    SelectGroup(Vec<String>),
    DeleteGroup(String),
    SelectAllFiltered,
    SelectNone,
    SelectDirty,
    SelectDrifted,
    Focus(FocusTarget),
    RunForeach {
        dry_run: bool,
    },
    RunForeachConfirmed {
        dry_run: bool,
    },
    RunPresetOnSingle {
        id: String,
        preset: CommandPreset,
    },
    RunPresetOnSingleConfirmed {
        id: String,
        preset: CommandPreset,
    },
    CancelForeach,
    RerunFailedOnly,
    SelectDiffFile {
        path: String,
        staged: bool,
        untracked: bool,
    },
    StageFile(String),
    UnstageFile(String),
    StageAllFiles,
    UnstageAllFiles,
    RequestDiscardFile {
        path: String,
        untracked: bool,
    },
    DiscardFileConfirmed {
        repo_path: PathBuf,
        path: String,
        untracked: bool,
    },
    ApplyDiffPatch {
        path: String,
        staged: bool,
        action: DiffPatchAction,
    },
    ApplyDiffPatchConfirmed {
        repo_path: PathBuf,
        patch: Vec<u8>,
        target: PatchTarget,
        label: String,
    },
    LoadHeadCommitMessage,
    CommitFocused {
        message: String,
        stage_pointer_in_parent: bool,
        amend: bool,
        sign: bool,
        no_verify: bool,
    },
    OpenStashesView,
    SelectStash(String),
    SaveStash {
        message: String,
        include_untracked: bool,
    },
    ApplyStash(String),
    PopStash(String),
    RequestDropStash(String),
    DropStashConfirmed {
        repo_path: PathBuf,
        reference: String,
    },
    FocusedFetch,
    FocusedPull(PullStrategy),
    FocusedPush {
        force_with_lease: bool,
    },
    FocusedPushConfirmed {
        repo_path: PathBuf,
        force_with_lease: bool,
    },
    RequestFocusedForcePush,
    OpenCreateBranchModal,
    OpenManageBranchModal {
        branch: String,
    },
    RequestDeleteBranch {
        branch: String,
        force: bool,
    },
    DeleteBranchConfirmed {
        repo_path: PathBuf,
        branch: String,
        force: bool,
    },
    OpenRemoteModal(Option<RemoteInfo>),
    RequestRemoveRemote(String),
    RemoveRemoteConfirmed {
        repo_path: PathBuf,
        name: String,
    },
    OpenCreateTagModal,
    PushTag {
        remote: String,
        name: String,
    },
    RequestDeleteTag(String),
    DeleteTagConfirmed {
        repo_path: PathBuf,
        name: String,
    },
    CheckoutBranch {
        repo_path: PathBuf,
        branch: String,
    },
    StageAndCommitPointers {
        paths: Vec<String>,
        message: String,
    },
    SearchCommitHistory(String),
    SelectCommit {
        sha: String,
        file_filter: Option<String>,
    },
    CheckoutCommit {
        sha: String,
    },
    RunHealthAudit,
    FixHealthIssue(HealthIssue),
    FixAllSafeHealthIssues,
    ToggleLiveWatch,
    OpenCommandPalette,
    OpenInExplorer(PathBuf),
    OpenInTerminal(PathBuf),
    SwitchTab(WorkspaceTab),
    OpenWorktreesView,
    OpenAddWorktreeModal,
    OpenAddWorktreeModalFor(FocusTarget),
    OpenFleetWorktreeModal,
    PruneWorktrees,
    DeleteRemoteBranchConfirmed {
        repo_path: PathBuf,
        remote: String,
        branch: String,
    },
    Notify {
        message: String,
        is_error: bool,
    },
    RemoveRecentRepo(PathBuf),
    OpenSettingsModal,
    SetThemeMode(ThemeMode),
    AdjustZoom(f32),
    ResetZoom,
    Conflict(ConflictAction),
    OpenSpinOutWorktreeFromStash(String),
    ToggleHistoryAllBranches(bool),
    CherryPickCommit {
        sha: String,
    },
    RequestRevertCommit {
        sha: String,
        is_merge: bool,
    },
    RevertCommitConfirmed {
        repo_path: PathBuf,
        sha: String,
        is_merge: bool,
    },
    RequestResetToCommit {
        sha: String,
        mode: ResetMode,
    },
    ResetToCommitConfirmed {
        repo_path: PathBuf,
        sha: String,
        mode: ResetMode,
    },
    OpenCreateBranchAt {
        start_point: String,
    },
    OpenCreateTagAt {
        target_ref: String,
    },
    RefreshReflog,
    CompareRefs {
        base_ref: String,
        head_ref: String,
        three_dot: bool,
    },
    RunRefCompare,
    SelectCompareFile(Option<String>),
    OpenFileBlame {
        path: String,
        mode: FileInspectMode,
    },
    SwitchBlameMode(FileInspectMode),
    ToggleBlameIgnoreWhitespace(bool),
    JumpToHistoryCommit {
        sha: String,
        file_filter: Option<String>,
    },
    OpenFileInEditor {
        path: String,
        line: Option<usize>,
    },
    RefreshCascadePreflight,
    RunBottomUpCascade,
    CancelBottomUpCascade,
    RefreshReleaseMatrix,
    RequestFleetTag {
        tag: String,
        message: Option<String>,
    },
    FleetTagConfirmed {
        tag: String,
        message: Option<String>,
    },
    RequestFleetPinRef {
        target_ref: String,
    },
    FleetPinRefConfirmed {
        target_ref: String,
    },
    RunPointerRefDiff,
    RunFleetSearch,
    CancelFleetSearch,
    OpenSearchHitInEditor {
        repo_path: PathBuf,
        file_path: String,
        line: usize,
    },
    ExportHealthReport(ExportFormat),
    ExportRunReport(ExportFormat),
    ExportPointerChangelog,
    OpenConflictsView,
    OpenReflogView,
    OpenPointerReleaseMatrix,
    OpenPointerCompareView,
    OpenTopologyView,
    OpenSnapshotsView,
    AlignDiamondSkew {
        group: DiamondSkewGroup,
        target_sha: String,
    },
    FreezeFleetSnapshot(String),
    SelectFleetSnapshot(String),
    RequestDeleteFleetSnapshot(String),
    DeleteFleetSnapshot(String),
    ExportFleetSnapshot(String),
    ImportFleetSnapshot,
    RequestRestoreFleetSnapshot(String),
    RestoreFleetSnapshot {
        snapshot_id: String,
        opts: RestoreSnapshotOptions,
    },
    RefreshPreFlightGate {
        include_cli_ci: bool,
    },
    SetDiffSyntaxHighlighting(bool),
    SetDiffOptions(crate::git::diff::DiffOptions),
    OpenCommitComposer,
    GeneratePrSummary {
        base_ref: String,
        head_ref: String,
    },
    ExportPrSummaryMarkdown(String),
    ApplyHistoryFilter,
    OpenInteractiveRebase {
        base_ref: Option<String>,
    },
    StartBisect {
        bad: String,
        good: String,
        sync_submodules: bool,
    },
    MarkBisect {
        mark: crate::git::bisect::BisectMark,
        sync_submodules: bool,
    },
    ResetBisect,
    RunAutomatedBisect {
        command: String,
        sync_submodules: bool,
    },
    DrillIntoSubmoduleBisect {
        submodule_path: String,
        old_sha: String,
        new_sha: String,
    },
    RefreshDetailsExtras,
    ToggleLocalHook {
        entry: crate::git::security::HookEntry,
        enable: bool,
    },
    OpenAbsPathInEditor(PathBuf),
    ApplySparseCone(Vec<String>),
    DisableSparseCheckout,
    RunGitLfsPull,
    RunGitLfsPrune,
    ExportFormatPatch {
        range_or_sha: String,
    },
    ApplyPatchFile {
        use_am: bool,
    },
    ExportGitBundle {
        rev_range: String,
    },
    InspectAndFetchBundle,
}

/// Paint a crisp 7px status dot indicator.
pub fn status_dot(ui: &mut Ui, color: Color32, tooltip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(10.0, 14.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 3.6, color);
    if !tooltip.is_empty() {
        resp.on_hover_text(tooltip)
    } else {
        resp
    }
}

/// Standard elevated card frame matching the active theme.
pub fn card_frame(ui: &Ui) -> Frame {
    let p = theme::of(ui);
    Frame::new()
        .fill(p.bg_elevated)
        .stroke(Stroke::new(1.0, p.border_subtle))
        .corner_radius(CornerRadius::same(theme::RADIUS_MD))
        .inner_margin(Margin::same(14))
}

/// Standard terminal / diff surface frame matching the active theme.
pub fn terminal_frame(ui: &Ui) -> Frame {
    let p = theme::of(ui);
    Frame::new()
        .fill(p.bg_terminal)
        .stroke(Stroke::new(1.0, p.border_subtle))
        .corner_radius(CornerRadius::same(theme::RADIUS_MD))
        .inner_margin(Margin::same(10))
}

/// Standard modal dialog frame with crisp border & elevated drop shadow matching the active theme.
pub fn modal_frame(ctx: &egui::Context) -> Frame {
    let p = theme::palette(ctx);
    let shadow_alpha = if p.is_dark { 165 } else { 48 };
    Frame::new()
        .fill(p.bg_sidebar)
        .stroke(Stroke::new(1.0, p.border_strong))
        .corner_radius(CornerRadius::same(theme::RADIUS_LG))
        .inner_margin(Margin::same(18))
        .shadow(Shadow {
            offset: [0, 12],
            blur: 32,
            spread: 0,
            color: Color32::from_black_alpha(shadow_alpha),
        })
}

/// Clamp a modal's desired width to the viewport width with comfortable outer padding.
pub fn clamped_modal_width(ctx: &egui::Context, desired: f32) -> f32 {
    (ctx.content_rect().width() - 40.0).min(desired).max(320.0)
}

/// Clamp a modal scroll body's maximum height to fit within the viewport with outer margin.
pub fn clamped_modal_max_height(ctx: &egui::Context, margin: f32) -> f32 {
    (ctx.content_rect().height() - margin).max(180.0)
}

/// Zero-allocation ASCII case-insensitive substring check.
pub fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.len() > h.len() {
        return false;
    }
    h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
}

/// Quiet uppercase section label (Linear/Zed style).
pub fn section_header(ui: &mut Ui, title: &str) {
    ui.label(
        RichText::new(title)
            .size(10.5)
            .strong()
            .color(theme::of(ui).text_muted),
    );
}

/// Compact bordered monospace keyboard shortcut badge (e.g. `Ctrl+K`, `Ctrl+Enter`).
pub fn kbd_badge(ui: &mut Ui, shortcut: &str) {
    let p = theme::of(ui);
    ui.add(
        egui::Button::new(
            RichText::new(shortcut)
                .size(10.5)
                .monospace()
                .color(p.text_muted),
        )
        .fill(p.bg_elevated)
        .stroke(Stroke::new(1.0, p.border_subtle))
        .corner_radius(CornerRadius::same(4))
        .min_size(vec2(0.0, 0.0))
        .sense(Sense::hover()),
    );
}

/// Menu dropdown button with a crisp painter-drawn vector chevron centered vertically
/// (eliminates font-metric vertical drift of Unicode `▾`/`⌄` glyphs).
pub fn dropdown_menu_button<R>(
    ui: &mut Ui,
    label: &str,
    text_color: Color32,
    font_size: f32,
    monospace: bool,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    let mut rt = RichText::new(format!("{label}    "))
        .size(font_size)
        .color(text_color);
    if monospace {
        rt = rt.monospace();
    }
    let chevron_col = if text_color == theme::of(ui).accent {
        text_color
    } else {
        theme::of(ui).text_muted
    };
    let inner = ui.menu_button(rt, add_contents);
    let rect = inner.response.rect;
    let cx = rect.right() - 10.5;
    let cy = rect.center().y + 0.5;
    let stroke = Stroke::new(1.35, chevron_col);
    let painter = ui.painter();
    painter.line_segment(
        [egui::pos2(cx - 3.0, cy - 1.5), egui::pos2(cx, cy + 1.7)],
        stroke,
    );
    painter.line_segment(
        [egui::pos2(cx, cy + 1.7), egui::pos2(cx + 3.0, cy - 1.5)],
        stroke,
    );
    inner
}

/// Crisp monochrome vector gear button (avoids Windows color-emoji `⚙` mismatch and off-center baseline).
pub fn settings_icon_button(ui: &mut Ui) -> Response {
    let p = theme::of(ui);
    let (rect, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(theme::RADIUS_SM), p.bg_hover);
    }
    let col = if resp.hovered() {
        p.text_primary
    } else {
        p.text_secondary
    };
    let c = rect.center();
    let painter = ui.painter();
    // Outer ring + inner hub
    painter.circle_stroke(c, 4.6, Stroke::new(1.5, col));
    painter.circle_stroke(c, 1.8, Stroke::new(1.2, col));
    // 8 radial gear teeth
    for i in 0..8 {
        let angle = (i as f32) * std::f32::consts::FRAC_PI_4;
        let (sin_a, cos_a) = angle.sin_cos();
        let p0 = egui::pos2(c.x + cos_a * 4.7, c.y + sin_a * 4.7);
        let p1 = egui::pos2(c.x + cos_a * 7.0, c.y + sin_a * 7.0);
        painter.line_segment([p0, p1], Stroke::new(1.8, col));
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// Crisp vector magnifying-glass search icon centered vertically inside search input rows.
pub fn search_icon(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(14.0, 16.0), Sense::hover());
    let c = egui::pos2(rect.center().x - 1.2, rect.center().y - 1.0);
    let painter = ui.painter();
    painter.circle_stroke(c, 4.2, Stroke::new(1.35, color));
    painter.line_segment(
        [
            egui::pos2(c.x + 3.0, c.y + 3.0),
            egui::pos2(c.x + 6.0, c.y + 6.0),
        ],
        Stroke::new(1.5, color),
    );
}

/// Unified centered empty state with calm typography hierarchy.
pub fn empty_state(ui: &mut Ui, title: &str, subtitle: &str, hint: Option<&str>) {
    ui.add_space(40.0);
    ui.vertical_centered(|ui| {
        ui.label(
            RichText::new(title)
                .size(15.0)
                .strong()
                .color(theme::of(ui).text_primary),
        );
        if !subtitle.is_empty() {
            ui.add_space(6.0);
            ui.label(
                RichText::new(subtitle)
                    .size(12.5)
                    .color(theme::of(ui).text_secondary),
            );
        }
        if let Some(h) = hint {
            ui.add_space(8.0);
            ui.label(
                RichText::new(h)
                    .size(11.5)
                    .monospace()
                    .color(theme::of(ui).text_muted),
            );
        }
    });
}

/// Clean obsidian pill-bar segmented control. Returns `true` if the active segment changed.
pub fn segmented_control<T: Copy + PartialEq>(
    ui: &mut Ui,
    current: &mut T,
    options: &[(T, &str)],
) -> bool {
    let mut changed = false;
    Frame::new()
        .fill(theme::of(ui).bg_elevated)
        .stroke(Stroke::new(1.0, theme::of(ui).border_subtle))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(Margin::same(2))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for &(value, label) in options {
                    let active = *current == value;
                    let resp = ui
                        .scope(|ui| {
                            let p = theme::of(ui);
                            let w = &mut ui.style_mut().visuals.widgets;
                            w.inactive.bg_fill = if active {
                                p.bg_selected
                            } else {
                                Color32::TRANSPARENT
                            };
                            w.inactive.weak_bg_fill = w.inactive.bg_fill;
                            w.inactive.bg_stroke = if active {
                                Stroke::new(1.0, p.border_strong)
                            } else {
                                Stroke::NONE
                            };
                            w.hovered.bg_fill = if active { p.bg_selected } else { p.bg_hover };
                            w.hovered.weak_bg_fill = w.hovered.bg_fill;
                            w.hovered.bg_stroke = Stroke::NONE;
                            ui.add(
                                egui::Button::new(RichText::new(label).size(12.0).color(
                                    if active {
                                        p.text_primary
                                    } else {
                                        p.text_secondary
                                    },
                                ))
                                .corner_radius(CornerRadius::same(5)),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand)
                        })
                        .inner;
                    if resp.clicked() && !active {
                        *current = value;
                        changed = true;
                    }
                }
            });
        });
    changed
}

/// Consistent obsidian modal header with title, optional subtitle, optional close `×`, and hairline.
/// Returns `true` if the user clicked the close button.
pub fn modal_header(ui: &mut Ui, title: &str, subtitle: Option<&str>, closable: bool) -> bool {
    let mut close_clicked = false;
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(
                RichText::new(title)
                    .size(15.5)
                    .strong()
                    .color(theme::of(ui).text_primary),
            );
            if let Some(sub) = subtitle {
                ui.label(
                    RichText::new(sub)
                        .size(12.0)
                        .color(theme::of(ui).text_secondary),
                );
            }
        });
        if closable {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                if ghost_button(
                    ui,
                    RichText::new("×")
                        .size(16.0)
                        .color(theme::of(ui).text_muted),
                )
                .on_hover_text("Close (Esc)")
                .clicked()
                {
                    close_clicked = true;
                }
            });
        }
    });
    ui.add_space(10.0);
    hairline(ui);
    ui.add_space(12.0);
    close_clicked
}

/// Compact ghost copy action button with pointer cursor and tooltip.
pub fn copy_icon_button(ui: &mut Ui, tooltip: &str) -> Response {
    ghost_button(
        ui,
        RichText::new("Copy")
            .size(11.0)
            .color(theme::of(ui).text_secondary),
    )
    .on_hover_text(tooltip)
}

/// Subtle rounded pill tag.
pub fn pill(ui: &mut Ui, text: &str, bg: Color32, fg: Color32) {
    Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(theme::RADIUS_PILL))
        .inner_margin(Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.0).color(fg));
        });
}

/// Primary accent CTA button (Linear/Vercel style) with crisp hover brightening.
pub fn primary_button(ui: &mut Ui, label: &str, enabled: bool) -> Response {
    ui.scope(|ui| {
        let p = theme::of(ui);
        let w = &mut ui.style_mut().visuals.widgets;
        if enabled {
            w.inactive.bg_fill = p.accent;
            w.inactive.weak_bg_fill = p.accent;
            w.inactive.bg_stroke = Stroke::NONE;
            w.hovered.bg_fill = p.accent_hover;
            w.hovered.weak_bg_fill = p.accent_hover;
            w.hovered.bg_stroke = Stroke::new(1.0, p.border_strong);
            w.active.bg_fill = p.accent;
            w.active.weak_bg_fill = p.accent;
            w.active.bg_stroke = Stroke::NONE;
        } else {
            w.inactive.bg_fill = p.bg_elevated;
            w.inactive.weak_bg_fill = p.bg_elevated;
            w.inactive.bg_stroke = Stroke::new(1.0, p.border_subtle);
        }
        let text_col = if enabled { p.accent_text } else { p.text_muted };
        let btn = egui::Button::new(RichText::new(label).strong().color(text_col))
            .corner_radius(CornerRadius::same(theme::RADIUS_SM));
        let resp = ui.add_enabled(enabled, btn);
        if enabled {
            resp.on_hover_cursor(CursorIcon::PointingHand)
        } else {
            resp
        }
    })
    .inner
}

/// Subtle ghost button (transparent at rest, tinted on hover) with pointer cursor.
pub fn ghost_button(ui: &mut Ui, label: impl Into<egui::WidgetText>) -> Response {
    ui.add(
        egui::Button::new(label)
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(theme::RADIUS_SM)),
    )
    .on_hover_cursor(CursorIcon::PointingHand)
}

/// Danger tinted button.
pub fn danger_button(ui: &mut Ui, label: &str) -> Response {
    danger_button_enabled(ui, label, true)
}

/// Danger tinted button with explicit enabled/disabled state and crisp hover state.
pub fn danger_button_enabled(ui: &mut Ui, label: &str, enabled: bool) -> Response {
    ui.scope(|ui| {
        let p = theme::of(ui);
        let w = &mut ui.style_mut().visuals.widgets;
        if enabled {
            w.inactive.bg_fill = p.red_bg;
            w.inactive.weak_bg_fill = p.red_bg;
            w.inactive.bg_stroke = Stroke::new(1.0, p.red_border);
            w.hovered.bg_fill = p.red_hover_bg;
            w.hovered.weak_bg_fill = p.red_hover_bg;
            w.hovered.bg_stroke = Stroke::new(1.0, p.red_fg);
            w.active.bg_fill = p.red_bg;
            w.active.weak_bg_fill = p.red_bg;
            w.active.bg_stroke = Stroke::new(1.0, p.red_fg);
        } else {
            w.inactive.bg_fill = p.bg_elevated;
            w.inactive.weak_bg_fill = p.bg_elevated;
            w.inactive.bg_stroke = Stroke::new(1.0, p.border_subtle);
        }
        let text_col = if enabled { p.red_fg } else { p.text_muted };
        let btn = egui::Button::new(RichText::new(label).strong().color(text_col))
            .corner_radius(CornerRadius::same(theme::RADIUS_SM));
        let resp = ui.add_enabled(enabled, btn);
        if enabled {
            resp.on_hover_cursor(CursorIcon::PointingHand)
        } else {
            resp
        }
    })
    .inner
}

/// Modern underline tab button (active tab shows crisp 2px indigo bar at bottom + subtle count badge).
pub fn underline_tab(ui: &mut Ui, active: bool, label: &str, count: Option<usize>) -> Response {
    let badge_text = count.filter(|&n| n > 0).map(|n| n.to_string());

    let label_font = egui::FontId::new(13.0, egui::FontFamily::Proportional);
    let badge_font = egui::FontId::new(10.5, egui::FontFamily::Monospace);

    let p = theme::of(ui);
    let label_galley =
        ui.painter()
            .layout_no_wrap(label.to_string(), label_font, Color32::PLACEHOLDER);
    let label_size = label_galley.size();

    let (pill_bg, pill_fg) = if active {
        (p.accent_bg, p.accent)
    } else {
        (p.bg_elevated, p.text_secondary)
    };
    let badge_galley = badge_text.map(|b| ui.painter().layout_no_wrap(b, badge_font, pill_fg));

    let badge_w = badge_galley
        .as_ref()
        .map(|g| g.size().x + 12.0 + 6.0)
        .unwrap_or(0.0);
    let desired = vec2(label_size.x + badge_w + 18.0, 32.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);

    if resp.hovered() && !active {
        let hover_rect = rect.shrink2(vec2(1.0, 3.0));
        ui.painter()
            .rect_filled(hover_rect, CornerRadius::same(theme::RADIUS_SM), p.bg_hover);
    }

    let final_color = if active || resp.hovered() {
        p.text_primary
    } else {
        p.text_secondary
    };
    let text_pos = egui::pos2(rect.left() + 9.0, rect.center().y - label_size.y * 0.5);
    ui.painter().galley(text_pos, label_galley, final_color);

    if let Some(b_galley) = badge_galley {
        let b_sz = b_galley.size();
        let pill_w = b_sz.x + 10.0;
        let pill_h = (b_sz.y + 4.0).max(16.0);
        let pill_min = egui::pos2(
            rect.left() + 9.0 + label_size.x + 6.0,
            rect.center().y - pill_h * 0.5,
        );
        let pill_rect = egui::Rect::from_min_size(pill_min, vec2(pill_w, pill_h));
        ui.painter()
            .rect_filled(pill_rect, CornerRadius::same(8), pill_bg);
        let b_pos = egui::pos2(
            pill_rect.center().x - b_sz.x * 0.5,
            pill_rect.center().y - b_sz.y * 0.5,
        );
        ui.painter().galley(b_pos, b_galley, pill_fg);
    }

    if active {
        let bar = egui::Rect::from_min_max(
            egui::pos2(rect.left() + 6.0, rect.bottom() - 2.0),
            egui::pos2(rect.right() - 6.0, rect.bottom()),
        );
        ui.painter()
            .rect_filled(bar, CornerRadius::same(1), p.accent);
    }

    resp
}

/// Compact 1px horizontal hairline divider.
pub fn hairline(ui: &mut Ui) {
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width().max(0.0), 1.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::ZERO, theme::of(ui).border_subtle);
}

pub fn target_status_dot(ui: &mut Ui, status: TargetStatus) {
    let (color, tip) = match status {
        TargetStatus::Queued => (theme::of(ui).text_muted, "Queued"),
        TargetStatus::Running => (theme::of(ui).accent, "Running"),
        TargetStatus::Succeeded => (theme::of(ui).green_fg, "Succeeded (0)"),
        TargetStatus::Failed(_) => (theme::of(ui).red_fg, "Failed"),
        TargetStatus::Cancelled => (theme::of(ui).amber_fg, "Cancelled"),
        TargetStatus::Skipped => (theme::of(ui).text_muted, "Skipped"),
    };
    status_dot(ui, color, tip);
}

pub fn target_status_pill(ui: &mut Ui, status: TargetStatus) {
    match status {
        TargetStatus::Queued => pill(
            ui,
            "queued",
            theme::of(ui).bg_elevated,
            theme::of(ui).text_muted,
        ),
        TargetStatus::Running => pill(ui, "running", theme::of(ui).accent_bg, theme::of(ui).accent),
        TargetStatus::Succeeded => pill(ui, "ok", theme::of(ui).green_bg, theme::of(ui).green_fg),
        TargetStatus::Failed(code) => pill(
            ui,
            &format!("exit {code}"),
            theme::of(ui).red_bg,
            theme::of(ui).red_fg,
        ),
        TargetStatus::Cancelled => pill(
            ui,
            "cancelled",
            theme::of(ui).amber_bg,
            theme::of(ui).amber_fg,
        ),
        TargetStatus::Skipped => pill(
            ui,
            "skipped",
            theme::of(ui).bg_elevated,
            theme::of(ui).text_muted,
        ),
    }
}

pub fn shell_short_label(shell: ShellMode) -> &'static str {
    match shell {
        ShellMode::DirectGit => "git",
        ShellMode::PowerShell => "pwsh",
        ShellMode::GitBash => "sh",
        ShellMode::Cmd => "cmd",
    }
}
