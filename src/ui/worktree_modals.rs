use crate::git::branch::{BranchInfo, BranchKind};
use crate::git::cmd::validate_single_folder_name;
use crate::git::worktree::{
    AddWorktreeOptions, SubmoduleBranchPolicy, WorktreeAddMode, WorktreeSafetyReport,
    derive_worktree_folder_name,
};
use crate::ui::{
    danger_button_enabled, ghost_button, hairline, modal_frame, modal_header, pill, primary_button,
    segmented_control, theme,
};
use egui::{
    ComboBox, Context, CornerRadius, CursorIcon, Frame, Id, Key, Margin, Modal, RichText,
    ScrollArea, Stroke,
};
use std::path::PathBuf;

fn clamped_width(ctx: &Context, desired: f32) -> f32 {
    (ctx.content_rect().width() - 40.0).min(desired).max(320.0)
}

fn clamped_scroll_height(ctx: &Context) -> f32 {
    (ctx.content_rect().height() - 160.0).max(180.0)
}

fn modal_just_opened(ctx: &Context, id: Id, is_open: bool) -> bool {
    ctx.data_mut(|d| {
        let was_open = d.get_temp::<bool>(id).unwrap_or(false);
        if was_open != is_open {
            d.insert_temp(id, is_open);
        }
        !was_open && is_open
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AddWorktreeModeKind {
    #[default]
    NewBranch,
    ExistingBranch,
    DetachedHead,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SubmoduleBranchPolicyKind {
    #[default]
    LeaveDetached,
    AttachTrackedBranch,
    CreateMatchingBranch,
}

#[derive(Debug)]
pub struct AddWorktreeModal {
    pub open: bool,
    pub repo_name: String,
    pub parent_dir: String,
    pub folder_name: String,
    pub folder_name_edited: bool,
    pub mode_kind: AddWorktreeModeKind,
    pub branch_name: String,
    pub start_point: String,
    pub track_upstream: bool,
    pub init_submodules: bool,
    pub submodule_policy_kind: SubmoduleBranchPolicyKind,
    pub allow_file_protocol: bool,
    pub open_after_create: bool,
    pub open_in_new_tab: bool,
    pub run_setup_hook: bool,
    pub setup_hook_preview: Option<String>,
    pub copy_ignored_files: bool,
    pub copy_patterns_text: String,
    pub move_uncommitted_changes: bool,
    pub include_untracked_in_move: bool,
    pub from_stash_ref: Option<String>,
}

impl Default for AddWorktreeModal {
    fn default() -> Self {
        Self {
            open: false,
            repo_name: String::new(),
            parent_dir: String::new(),
            folder_name: String::new(),
            folder_name_edited: false,
            mode_kind: AddWorktreeModeKind::NewBranch,
            branch_name: String::new(),
            start_point: String::new(),
            track_upstream: false,
            init_submodules: true,
            submodule_policy_kind: SubmoduleBranchPolicyKind::LeaveDetached,
            allow_file_protocol: false,
            open_after_create: true,
            open_in_new_tab: true,
            run_setup_hook: true,
            setup_hook_preview: None,
            copy_ignored_files: false,
            copy_patterns_text: String::new(),
            move_uncommitted_changes: false,
            include_untracked_in_move: true,
            from_stash_ref: None,
        }
    }
}

#[derive(Debug, Default)]
pub struct MoveWorktreeModal {
    pub open: bool,
    pub source_path: PathBuf,
    pub new_parent_dir: String,
    pub new_folder_name: String,
}

#[derive(Debug, Default)]
pub struct LockWorktreeModal {
    pub open: bool,
    pub path: PathBuf,
    pub reason: String,
}

#[derive(Debug, Default)]
pub struct RemoveWorktreeModal {
    pub open: bool,
    pub path: PathBuf,
    pub branch: Option<String>,
    pub locked: bool,
    pub force: bool,
    pub safety_report: Option<WorktreeSafetyReport>,
}

#[derive(Debug, Default)]
pub struct SetUpstreamModal {
    pub open: bool,
    pub branch: String,
    pub upstream: String,
}

#[derive(Debug, Default)]
pub struct RecycleWorktreeModal {
    pub open: bool,
    pub path: PathBuf,
    pub current_branch: Option<String>,
    pub new_branch: String,
    pub start_point: String,
}

#[derive(Debug)]
pub struct FleetWorktreeModal {
    pub open: bool,
    pub target_count: usize,
    pub parent_dir: String,
    pub folder_prefix: String,
    pub branch: String,
    pub start_point: String,
    pub create_new_branch: bool,
}

impl Default for FleetWorktreeModal {
    fn default() -> Self {
        Self {
            open: false,
            target_count: 0,
            parent_dir: String::new(),
            folder_prefix: String::new(),
            branch: String::new(),
            start_point: String::new(),
            create_new_branch: true,
        }
    }
}

#[derive(Debug, Default)]
pub struct WorktreeModalsState {
    pub target_repo: Option<PathBuf>,
    pub add: AddWorktreeModal,
    pub move_wt: MoveWorktreeModal,
    pub lock_wt: LockWorktreeModal,
    pub remove_wt: RemoveWorktreeModal,
    pub set_upstream: SetUpstreamModal,
    pub recycle_wt: RecycleWorktreeModal,
    pub fleet_wt: FleetWorktreeModal,
}

impl WorktreeModalsState {
    pub fn any_open(&self) -> bool {
        self.add.open
            || self.move_wt.open
            || self.lock_wt.open
            || self.remove_wt.open
            || self.set_upstream.open
            || self.recycle_wt.open
            || self.fleet_wt.open
    }

    pub fn close_all(&mut self) {
        self.target_repo = None;
        self.add = AddWorktreeModal::default();
        self.move_wt = MoveWorktreeModal::default();
        self.lock_wt = LockWorktreeModal::default();
        self.remove_wt = RemoveWorktreeModal::default();
        self.set_upstream = SetUpstreamModal::default();
        self.recycle_wt = RecycleWorktreeModal::default();
        self.fleet_wt = FleetWorktreeModal::default();
    }
}

pub enum WorktreeModalOutcome {
    AddWorktree {
        opts: AddWorktreeOptions,
        open_after_create: bool,
        open_in_new_tab: bool,
        copy_patterns: Vec<String>,
        submodule_policy: SubmoduleBranchPolicy,
        run_setup_hook: bool,
    },
    SpinOutWorktree {
        opts: AddWorktreeOptions,
        open_after_create: bool,
        open_in_new_tab: bool,
        copy_patterns: Vec<String>,
        include_untracked: bool,
        from_stash_ref: Option<String>,
        submodule_policy: SubmoduleBranchPolicy,
        run_setup_hook: bool,
    },
    MoveWorktree {
        source_path: PathBuf,
        new_parent: PathBuf,
        new_folder_name: String,
    },
    LockWorktree {
        path: PathBuf,
        reason: Option<String>,
    },
    RemoveWorktree {
        path: PathBuf,
        force: bool,
        force_locked: bool,
    },
    SetUpstream {
        branch: String,
        upstream: Option<String>,
    },
    RecycleWorktree {
        path: PathBuf,
        new_branch: String,
        start_point: Option<String>,
    },
    FleetWorktreeAdd {
        parent_dir: PathBuf,
        folder_prefix: String,
        branch: String,
        start_point: Option<String>,
        create_new_branch: bool,
    },
}

pub fn show_worktree_modals(
    ctx: &Context,
    modals: &mut WorktreeModalsState,
    existing_branches: &[BranchInfo],
    outcomes: &mut Vec<WorktreeModalOutcome>,
) {
    let add_opened = modal_just_opened(ctx, Id::unique("wt_add_open"), modals.add.open);
    let move_opened = modal_just_opened(ctx, Id::unique("wt_move_open"), modals.move_wt.open);
    let lock_opened = modal_just_opened(ctx, Id::unique("wt_lock_open"), modals.lock_wt.open);
    let up_opened = modal_just_opened(
        ctx,
        Id::unique("wt_upstream_open"),
        modals.set_upstream.open,
    );

    // 1. Add Worktree Modal
    if modals.add.open {
        let mut close_clicked = false;
        let mut submitted = false;

        let modal_resp = Modal::new(Id::unique("add_worktree_modal"))
            .backdrop_color(theme::palette(ctx).bg_scrim)
            .frame(modal_frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(clamped_width(ctx, 540.0));
                if modal_header(
                    ui,
                    "Add Git Worktree",
                    Some("Create a linked working tree to work on another branch in parallel"),
                    true,
                ) {
                    close_clicked = true;
                }

                let mut enter_pressed = false;
                ScrollArea::vertical()
                    .id_salt("add_worktree_modal_scroll")
                    .max_height(clamped_scroll_height(ctx))
                    .show(ui, |ui| {
                        let mode_changed = segmented_control(
                            ui,
                            &mut modals.add.mode_kind,
                            &[
                                (AddWorktreeModeKind::NewBranch, "New Branch"),
                                (AddWorktreeModeKind::ExistingBranch, "Existing Branch"),
                                (AddWorktreeModeKind::DetachedHead, "Detached HEAD"),
                            ],
                        );
                        if mode_changed
                            && modals.add.mode_kind == AddWorktreeModeKind::DetachedHead
                            && !modals.add.folder_name_edited
                        {
                            modals.add.folder_name =
                                derive_worktree_folder_name(&modals.add.repo_name, "detached");
                        }

                        ui.add_space(12.0);

                        let available_local: Vec<&BranchInfo> = existing_branches
                            .iter()
                            .filter(|b| b.kind == BranchKind::Local && b.worktree_path.is_none())
                            .collect();

                        egui::Grid::new("add_wt_grid")
                            .num_columns(2)
                            .spacing([14.0, 8.0])
                            .show(ui, |ui| {
                                match modals.add.mode_kind {
                                    AddWorktreeModeKind::NewBranch => {
                                        ui.label(
                                            RichText::new("Branch Name")
                                                .color(theme::of(ui).text_secondary),
                                        );
                                        let br_resp = ui.add(
                                            egui::TextEdit::singleline(&mut modals.add.branch_name)
                                                .hint_text("feature/my-worktree")
                                                .desired_width(370.0),
                                        );
                                        if add_opened {
                                            br_resp.request_focus();
                                        }
                                        if br_resp.lost_focus()
                                            && ui.input(|i| i.key_pressed(Key::Enter))
                                        {
                                            enter_pressed = true;
                                        }
                                        if br_resp.changed() && !modals.add.folder_name_edited {
                                            modals.add.folder_name = derive_worktree_folder_name(
                                                &modals.add.repo_name,
                                                &modals.add.branch_name,
                                            );
                                        }
                                        ui.end_row();

                                        ui.label(
                                            RichText::new("Start Point")
                                                .color(theme::of(ui).text_secondary),
                                        );
                                        let sp_resp = ui.add(
                                            egui::TextEdit::singleline(&mut modals.add.start_point)
                                                .hint_text(
                                                    "optional (defaults to HEAD, e.g. origin/main)",
                                                )
                                                .desired_width(370.0),
                                        );
                                        if sp_resp.lost_focus()
                                            && ui.input(|i| i.key_pressed(Key::Enter))
                                        {
                                            enter_pressed = true;
                                        }
                                        ui.end_row();
                                    }
                                    AddWorktreeModeKind::ExistingBranch => {
                                        ui.label(
                                            RichText::new("Branch")
                                                .color(theme::of(ui).text_secondary),
                                        );
                                        ui.vertical(|ui| {
                                            let selected = if modals.add.branch_name.is_empty() {
                                                "Select available local branch..."
                                            } else {
                                                modals.add.branch_name.as_str()
                                            };
                                            ComboBox::from_id_salt("add_wt_existing_branch_combo")
                                                .width(370.0)
                                                .selected_text(selected)
                                                .show_ui(ui, |ui| {
                                                    if available_local.is_empty() {
                                                        ui.label(
                                                            RichText::new(
                                                                "All local branches are checked out in worktrees",
                                                            )
                                                            .size(11.5)
                                                            .color(theme::of(ui).text_muted),
                                                        );
                                                    }
                                                    for b in &available_local {
                                                        if ui
                                                            .selectable_label(
                                                                modals.add.branch_name == b.name,
                                                                &b.name,
                                                            )
                                                            .clicked()
                                                        {
                                                            modals.add.branch_name = b.name.clone();
                                                            if !modals.add.folder_name_edited {
                                                                modals.add.folder_name =
                                                                    derive_worktree_folder_name(
                                                                        &modals.add.repo_name,
                                                                        &b.name,
                                                                    );
                                                            }
                                                        }
                                                    }
                                                });
                                            ui.label(
                                                RichText::new(
                                                    "Branches already checked out in another worktree are excluded by Git.",
                                                )
                                                .size(11.0)
                                                .color(theme::of(ui).text_muted),
                                            );
                                        });
                                        ui.end_row();
                                    }
                                    AddWorktreeModeKind::DetachedHead => {
                                        ui.label(
                                            RichText::new("Commit / Ref")
                                                .color(theme::of(ui).text_secondary),
                                        );
                                        let ref_resp = ui.add(
                                            egui::TextEdit::singleline(&mut modals.add.start_point)
                                                .hint_text("optional (defaults to current HEAD)")
                                                .desired_width(370.0),
                                        );
                                        if add_opened {
                                            ref_resp.request_focus();
                                        }
                                        if ref_resp.lost_focus()
                                            && ui.input(|i| i.key_pressed(Key::Enter))
                                        {
                                            enter_pressed = true;
                                        }
                                        if ref_resp.changed() && !modals.add.folder_name_edited {
                                            let suffix = if modals.add.start_point.trim().is_empty()
                                            {
                                                "detached"
                                            } else {
                                                modals.add.start_point.as_str()
                                            };
                                            modals.add.folder_name = derive_worktree_folder_name(
                                                &modals.add.repo_name,
                                                suffix,
                                            );
                                        }
                                        ui.end_row();
                                    }
                                }

                                ui.label(
                                    RichText::new("Parent Folder")
                                        .color(theme::of(ui).text_secondary),
                                );
                                ui.horizontal(|ui| {
                                    let parent_resp = ui.add(
                                        egui::TextEdit::singleline(&mut modals.add.parent_dir)
                                            .hint_text(r"C:\dev\repos")
                                            .desired_width(292.0),
                                    );
                                    if parent_resp.lost_focus()
                                        && ui.input(|i| i.key_pressed(Key::Enter))
                                    {
                                        enter_pressed = true;
                                    }
                                    if ui
                                        .button("Browse...")
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .clicked()
                                        && let Some(dir) = rfd::FileDialog::new().pick_folder()
                                    {
                                        modals.add.parent_dir = dir.display().to_string();
                                    }
                                });
                                ui.end_row();

                                ui.label(
                                    RichText::new("Folder Name")
                                        .color(theme::of(ui).text_secondary),
                                );
                                let fn_resp = ui.add(
                                    egui::TextEdit::singleline(&mut modals.add.folder_name)
                                        .hint_text("auto-derived sibling folder")
                                        .desired_width(370.0),
                                );
                                if fn_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                    enter_pressed = true;
                                }
                                if fn_resp.changed() {
                                    modals.add.folder_name_edited =
                                        !modals.add.folder_name.trim().is_empty();
                                }
                                ui.end_row();
                            });

                        let folder_err = if !modals.add.folder_name.trim().is_empty() {
                            validate_single_folder_name(
                                &modals.add.folder_name,
                                "Worktree folder name",
                            )
                            .err()
                            .map(|e| e.to_string())
                        } else {
                            None
                        };
                        if let Some(err) = &folder_err {
                            ui.add_space(4.0);
                            ui.label(RichText::new(err).size(11.5).color(theme::of(ui).red_fg));
                        } else if !modals.add.parent_dir.trim().is_empty()
                            && !modals.add.folder_name.trim().is_empty()
                        {
                            let preview = PathBuf::from(modals.add.parent_dir.trim())
                                .join(modals.add.folder_name.trim());
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(format!("Target: {}", preview.display()))
                                    .size(11.0)
                                    .monospace()
                                    .color(theme::of(ui).text_muted),
                            );
                        }

                        ui.add_space(10.0);
                        if modals.add.mode_kind == AddWorktreeModeKind::NewBranch
                            && !modals.add.start_point.trim().is_empty()
                        {
                            ui.checkbox(
                                &mut modals.add.track_upstream,
                                "Set upstream tracking (--track)",
                            );
                        }
                        ui.checkbox(
                            &mut modals.add.init_submodules,
                            "Initialize submodules inside new worktree (--init --recursive)",
                        );
                        if modals.add.init_submodules {
                            ui.indent("wt_sub_policy_indent", |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("Submodule branches:")
                                            .size(11.5)
                                            .color(theme::of(ui).text_secondary),
                                    );
                                    segmented_control(
                                        ui,
                                        &mut modals.add.submodule_policy_kind,
                                        &[
                                            (SubmoduleBranchPolicyKind::LeaveDetached, "Detached"),
                                            (
                                                SubmoduleBranchPolicyKind::AttachTrackedBranch,
                                                "Tracked",
                                            ),
                                            (
                                                SubmoduleBranchPolicyKind::CreateMatchingBranch,
                                                "Match Branch",
                                            ),
                                        ],
                                    );
                                });
                                ui.checkbox(
                                    &mut modals.add.allow_file_protocol,
                                    RichText::new("Allow local file:// submodules")
                                        .size(11.5)
                                        .color(theme::of(ui).text_secondary),
                                );
                            });
                        }
                        ui.horizontal(|ui| {
                            ui.checkbox(
                                &mut modals.add.open_after_create,
                                "Open new worktree in SubFlow",
                            );
                            if modals.add.open_after_create {
                                ui.checkbox(&mut modals.add.open_in_new_tab, "in new tab");
                            }
                        });
                        if let Some(preview) = &modals.add.setup_hook_preview {
                            ui.horizontal(|ui| {
                                ui.checkbox(
                                    &mut modals.add.run_setup_hook,
                                    "Run post-create setup hook:",
                                );
                                ui.label(
                                    RichText::new(preview)
                                        .size(11.0)
                                        .monospace()
                                        .color(theme::of(ui).cyan_fg),
                                );
                            });
                        }

                        ui.add_space(6.0);
                        if let Some(stash_ref) = &modals.add.from_stash_ref {
                            pill(
                                ui,
                                &format!("Will apply {stash_ref} in new worktree"),
                                theme::of(ui).violet_bg,
                                theme::of(ui).violet_fg,
                            );
                        } else {
                            ui.checkbox(
                                &mut modals.add.move_uncommitted_changes,
                                "Move uncommitted changes to this worktree (spin-out)",
                            );
                            if modals.add.move_uncommitted_changes {
                                ui.checkbox(
                                    &mut modals.add.include_untracked_in_move,
                                    RichText::new("Include untracked files when moving changes")
                                        .size(11.5)
                                        .color(theme::of(ui).text_secondary),
                                );
                            }
                        }

                        ui.checkbox(
                            &mut modals.add.copy_ignored_files,
                            "Seed local ignored files (.env, IDE settings) into new worktree",
                        );
                        if modals.add.copy_ignored_files {
                            ui.add(
                                egui::TextEdit::multiline(&mut modals.add.copy_patterns_text)
                                    .hint_text(".env\n.env.local\n.vscode/settings.json")
                                    .desired_rows(2)
                                    .desired_width(500.0)
                                    .font(egui::TextStyle::Monospace),
                            );
                        }
                    });

                ui.add_space(14.0);
                hairline(ui);
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let folder_ok = validate_single_folder_name(
                        &modals.add.folder_name,
                        "Worktree folder name",
                    )
                    .is_ok();
                    let mode_ok = match modals.add.mode_kind {
                        AddWorktreeModeKind::NewBranch | AddWorktreeModeKind::ExistingBranch => {
                            !modals.add.branch_name.trim().is_empty()
                        }
                        AddWorktreeModeKind::DetachedHead => true,
                    };
                    let valid =
                        !modals.add.parent_dir.trim().is_empty() && folder_ok && mode_ok;
                    if primary_button(ui, "Create Worktree", valid).clicked()
                        || (enter_pressed && valid)
                    {
                        submitted = true;
                    }
                    if ghost_button(ui, RichText::new("Cancel").color(theme::of(ui).text_secondary))
                        .clicked()
                    {
                        close_clicked = true;
                    }
                });
            });

        if submitted {
            let start_pt = {
                let s = modals.add.start_point.trim().to_string();
                if s.is_empty() { None } else { Some(s) }
            };
            let mode = match modals.add.mode_kind {
                AddWorktreeModeKind::NewBranch => WorktreeAddMode::NewBranch {
                    branch: modals.add.branch_name.trim().to_string(),
                    start_point: start_pt,
                    track: modals.add.track_upstream,
                },
                AddWorktreeModeKind::ExistingBranch => WorktreeAddMode::ExistingBranch {
                    branch: modals.add.branch_name.trim().to_string(),
                },
                AddWorktreeModeKind::DetachedHead => WorktreeAddMode::DetachedHead {
                    commit_ish: start_pt,
                },
            };
            let opts = AddWorktreeOptions {
                parent_dir: PathBuf::from(modals.add.parent_dir.trim()),
                folder_name: modals.add.folder_name.trim().to_string(),
                mode,
                init_submodules: modals.add.init_submodules,
                allow_file_protocol: modals.add.allow_file_protocol,
            };
            let copy_patterns: Vec<String> = if modals.add.copy_ignored_files {
                modals
                    .add
                    .copy_patterns_text
                    .lines()
                    .flat_map(|l| l.split(','))
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            } else {
                Vec::new()
            };
            let submodule_policy = if !modals.add.init_submodules {
                SubmoduleBranchPolicy::LeaveDetached
            } else {
                match modals.add.submodule_policy_kind {
                    SubmoduleBranchPolicyKind::LeaveDetached => {
                        SubmoduleBranchPolicy::LeaveDetached
                    }
                    SubmoduleBranchPolicyKind::AttachTrackedBranch => {
                        SubmoduleBranchPolicy::AttachTrackedBranch
                    }
                    SubmoduleBranchPolicyKind::CreateMatchingBranch => {
                        let br = modals.add.branch_name.trim().to_string();
                        if br.is_empty() {
                            SubmoduleBranchPolicy::AttachTrackedBranch
                        } else {
                            SubmoduleBranchPolicy::CreateMatchingBranch {
                                branch: br,
                                switch_if_exists: true,
                                only_ids: None,
                            }
                        }
                    }
                }
            };
            let run_setup_hook =
                modals.add.run_setup_hook && modals.add.setup_hook_preview.is_some();
            if modals.add.move_uncommitted_changes || modals.add.from_stash_ref.is_some() {
                outcomes.push(WorktreeModalOutcome::SpinOutWorktree {
                    opts,
                    open_after_create: modals.add.open_after_create,
                    open_in_new_tab: modals.add.open_in_new_tab,
                    copy_patterns,
                    include_untracked: modals.add.include_untracked_in_move,
                    from_stash_ref: modals.add.from_stash_ref.clone(),
                    submodule_policy,
                    run_setup_hook,
                });
            } else {
                outcomes.push(WorktreeModalOutcome::AddWorktree {
                    opts,
                    open_after_create: modals.add.open_after_create,
                    open_in_new_tab: modals.add.open_in_new_tab,
                    copy_patterns,
                    submodule_policy,
                    run_setup_hook,
                });
            }
            modals.add = AddWorktreeModal::default();
        } else if close_clicked || modal_resp.should_close() {
            modals.add = AddWorktreeModal::default();
        }
    }

    // 2. Move Worktree Modal
    if modals.move_wt.open {
        let mut close_clicked = false;
        let mut submitted = false;
        let cur_str = modals.move_wt.source_path.display().to_string();

        let modal_resp = Modal::new(Id::unique("move_worktree_modal"))
            .backdrop_color(theme::palette(ctx).bg_scrim)
            .frame(modal_frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(clamped_width(ctx, 490.0));
                if modal_header(ui, "Move Worktree", Some(&cur_str), true) {
                    close_clicked = true;
                }

                let folder_ok =
                    validate_single_folder_name(&modals.move_wt.new_folder_name, "New folder name")
                        .is_ok();
                let valid = !modals.move_wt.new_parent_dir.trim().is_empty() && folder_ok;
                let mut enter_pressed = false;

                egui::Grid::new("move_wt_grid")
                    .num_columns(2)
                    .spacing([14.0, 8.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("New Parent").color(theme::of(ui).text_secondary));
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut modals.move_wt.new_parent_dir)
                                    .desired_width(270.0),
                            );
                            if ui
                                .button("Browse...")
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                                && let Some(dir) = rfd::FileDialog::new().pick_folder()
                            {
                                modals.move_wt.new_parent_dir = dir.display().to_string();
                            }
                        });
                        ui.end_row();

                        ui.label(RichText::new("New Folder").color(theme::of(ui).text_secondary));
                        let fn_resp = ui.add(
                            egui::TextEdit::singleline(&mut modals.move_wt.new_folder_name)
                                .desired_width(345.0),
                        );
                        if move_opened {
                            fn_resp.request_focus();
                        }
                        if fn_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            enter_pressed = true;
                        }
                        ui.end_row();
                    });

                if !modals.move_wt.new_folder_name.trim().is_empty()
                    && let Err(e) = validate_single_folder_name(
                        &modals.move_wt.new_folder_name,
                        "New folder name",
                    )
                {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(e.to_string())
                            .size(11.5)
                            .color(theme::of(ui).red_fg),
                    );
                }

                ui.add_space(14.0);
                hairline(ui);
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if primary_button(ui, "Move Worktree", valid).clicked()
                        || (enter_pressed && valid)
                    {
                        submitted = true;
                    }
                    if ghost_button(
                        ui,
                        RichText::new("Cancel").color(theme::of(ui).text_secondary),
                    )
                    .clicked()
                    {
                        close_clicked = true;
                    }
                });
            });

        if submitted {
            outcomes.push(WorktreeModalOutcome::MoveWorktree {
                source_path: modals.move_wt.source_path.clone(),
                new_parent: PathBuf::from(modals.move_wt.new_parent_dir.trim()),
                new_folder_name: modals.move_wt.new_folder_name.trim().to_string(),
            });
            modals.move_wt = MoveWorktreeModal::default();
        } else if close_clicked || modal_resp.should_close() {
            modals.move_wt = MoveWorktreeModal::default();
        }
    }

    // 3. Lock Worktree Modal
    if modals.lock_wt.open {
        let mut close_clicked = false;
        let mut submitted = false;
        let wt_str = modals.lock_wt.path.display().to_string();

        let modal_resp = Modal::new(Id::unique("lock_worktree_modal"))
            .backdrop_color(theme::palette(ctx).bg_scrim)
            .frame(modal_frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(clamped_width(ctx, 440.0));
                if modal_header(ui, "Lock Worktree", Some(&wt_str), true) {
                    close_clicked = true;
                }

                ui.label(
                    RichText::new("Optional lock reason (prevents pruning or accidental removal):")
                        .color(theme::of(ui).text_secondary),
                );
                ui.add_space(6.0);
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut modals.lock_wt.reason)
                        .hint_text("e.g. Mounted on external drive / WIP release")
                        .desired_width(ui.available_width()),
                );
                if lock_opened {
                    resp.request_focus();
                }
                if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    submitted = true;
                }

                ui.add_space(14.0);
                hairline(ui);
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if primary_button(ui, "Lock Worktree", true).clicked() {
                        submitted = true;
                    }
                    if ghost_button(
                        ui,
                        RichText::new("Cancel").color(theme::of(ui).text_secondary),
                    )
                    .clicked()
                    {
                        close_clicked = true;
                    }
                });
            });

        if submitted {
            let reason = {
                let r = modals.lock_wt.reason.trim().to_string();
                if r.is_empty() { None } else { Some(r) }
            };
            outcomes.push(WorktreeModalOutcome::LockWorktree {
                path: modals.lock_wt.path.clone(),
                reason,
            });
            modals.lock_wt = LockWorktreeModal::default();
        } else if close_clicked || modal_resp.should_close() {
            modals.lock_wt = LockWorktreeModal::default();
        }
    }

    // 4. Remove Worktree Modal
    if modals.remove_wt.open {
        let mut close_clicked = false;
        let mut confirmed = false;
        let wt_str = modals.remove_wt.path.display().to_string();

        let modal_resp = Modal::new(Id::unique("remove_worktree_modal"))
            .backdrop_color(theme::palette(ctx).bg_scrim)
            .frame(modal_frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(clamped_width(ctx, 460.0));
                if modal_header(ui, "Remove Worktree", Some(&wt_str), true) {
                    close_clicked = true;
                }

                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Remove linked worktree directory and unregister it from Git?")
                            .color(theme::of(ui).text_body),
                    );
                });
                if let Some(br) = &modals.remove_wt.branch {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Branch:").size(12.0).color(theme::of(ui).text_muted));
                        pill(ui, br, theme::of(ui).green_bg, theme::of(ui).green_fg);
                        ui.label(
                            RichText::new("(branch itself is kept)")
                                .size(11.5)
                                .color(theme::of(ui).text_muted),
                        );
                    });
                }
                if modals.remove_wt.locked {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        pill(ui, "Locked", theme::of(ui).violet_bg, theme::of(ui).violet_fg);
                        ui.label(
                            RichText::new(
                                "This worktree is locked. Enable Force below (or unlock it first).",
                            )
                            .size(11.5)
                            .color(theme::of(ui).amber_fg),
                        );
                    });
                }

                let has_unpushed_risk = modals
                    .remove_wt
                    .safety_report
                    .as_ref()
                    .is_some_and(WorktreeSafetyReport::has_risk);
                if let Some(safety) = &modals.remove_wt.safety_report
                    && safety.has_risk()
                {
                    ui.add_space(8.0);
                    Frame::new()
                        .fill(theme::of(ui).red_bg)
                        .stroke(Stroke::new(1.0, theme::of(ui).red_border))
                        .corner_radius(CornerRadius::same(theme::RADIUS_SM))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(
                                    "DATA-LOSS WARNING: Per-worktree submodules contain unpushed or uncommitted work",
                                )
                                .size(12.0)
                                .strong()
                                .color(theme::of(ui).red_fg),
                            );
                            for (sub_id, cnt) in &safety.unpushed_submodules {
                                ui.label(
                                    RichText::new(format!(
                                        "• {sub_id}: {cnt} unpushed commit(s) will be permanently deleted"
                                    ))
                                    .size(11.5)
                                    .monospace()
                                    .color(theme::of(ui).text_primary),
                                );
                            }
                            for (sub_id, cnt) in &safety.dirty_submodules {
                                ui.label(
                                    RichText::new(format!(
                                        "• {sub_id}: {cnt} uncommitted change(s)"
                                    ))
                                    .size(11.5)
                                    .monospace()
                                    .color(theme::of(ui).amber_fg),
                                );
                            }
                        });
                }

                ui.add_space(10.0);
                let force_lbl = if modals.remove_wt.locked {
                    "Force remove (-f -f, overrides lock and discards uncommitted/unpushed submodule work)"
                } else {
                    "Force remove (--force, discards uncommitted & unpushed submodule work)"
                };
                ui.checkbox(
                    &mut modals.remove_wt.force,
                    RichText::new(force_lbl).color(theme::of(ui).amber_fg),
                );

                ui.add_space(14.0);
                hairline(ui);
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let can_remove =
                        (!modals.remove_wt.locked && !has_unpushed_risk) || modals.remove_wt.force;
                    if danger_button_enabled(ui, "Remove Worktree", can_remove).clicked() {
                        confirmed = true;
                    }
                    if ghost_button(ui, RichText::new("Cancel").color(theme::of(ui).text_secondary))
                        .clicked()
                    {
                        close_clicked = true;
                    }
                });
            });

        if confirmed {
            let force_locked = modals.remove_wt.locked && modals.remove_wt.force;
            outcomes.push(WorktreeModalOutcome::RemoveWorktree {
                path: modals.remove_wt.path.clone(),
                force: modals.remove_wt.force,
                force_locked,
            });
            modals.remove_wt = RemoveWorktreeModal::default();
        } else if close_clicked || modal_resp.should_close() {
            modals.remove_wt = RemoveWorktreeModal::default();
        }
    }

    // 5. Set Upstream Modal
    if modals.set_upstream.open {
        let mut close_clicked = false;
        let mut submitted = false;
        let mut unset_clicked = false;
        let sub = format!("Local branch: {}", modals.set_upstream.branch);

        let modal_resp = Modal::new(Id::unique("set_upstream_modal"))
            .backdrop_color(theme::palette(ctx).bg_scrim)
            .frame(modal_frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(clamped_width(ctx, 460.0));
                if modal_header(ui, "Configure Upstream Branch", Some(&sub), true) {
                    close_clicked = true;
                }

                let remote_branches: Vec<&BranchInfo> = existing_branches
                    .iter()
                    .filter(|b| b.kind == BranchKind::Remote)
                    .collect();

                let mut enter_pressed = false;
                egui::Grid::new("set_upstream_grid")
                    .num_columns(2)
                    .spacing([14.0, 8.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Upstream Ref").color(theme::of(ui).text_secondary));
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut modals.set_upstream.upstream)
                                .hint_text("origin/main")
                                .desired_width(325.0),
                        );
                        if up_opened {
                            resp.request_focus();
                        }
                        if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            enter_pressed = true;
                        }
                        ui.end_row();

                        if !remote_branches.is_empty() {
                            ui.label(
                                RichText::new("Quick Pick").color(theme::of(ui).text_secondary),
                            );
                            ComboBox::from_id_salt("set_upstream_remote_combo")
                                .width(325.0)
                                .selected_text("Choose remote branch...")
                                .show_ui(ui, |ui| {
                                    for rb in &remote_branches {
                                        if ui
                                            .selectable_label(
                                                modals.set_upstream.upstream == rb.name,
                                                &rb.name,
                                            )
                                            .clicked()
                                        {
                                            modals.set_upstream.upstream = rb.name.clone();
                                        }
                                    }
                                });
                            ui.end_row();
                        }
                    });

                ui.add_space(14.0);
                hairline(ui);
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ghost_button(
                        ui,
                        RichText::new("Unset Upstream").color(theme::of(ui).amber_fg),
                    )
                    .clicked()
                    {
                        unset_clicked = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let valid = !modals.set_upstream.upstream.trim().is_empty();
                        if primary_button(ui, "Save Upstream", valid).clicked()
                            || (enter_pressed && valid)
                        {
                            submitted = true;
                        }
                        if ghost_button(
                            ui,
                            RichText::new("Cancel").color(theme::of(ui).text_secondary),
                        )
                        .clicked()
                        {
                            close_clicked = true;
                        }
                    });
                });
            });

        if unset_clicked {
            outcomes.push(WorktreeModalOutcome::SetUpstream {
                branch: modals.set_upstream.branch.clone(),
                upstream: None,
            });
            modals.set_upstream = SetUpstreamModal::default();
        } else if submitted {
            outcomes.push(WorktreeModalOutcome::SetUpstream {
                branch: modals.set_upstream.branch.clone(),
                upstream: Some(modals.set_upstream.upstream.trim().to_string()),
            });
            modals.set_upstream = SetUpstreamModal::default();
        } else if close_clicked || modal_resp.should_close() {
            modals.set_upstream = SetUpstreamModal::default();
        }
    }

    // 6. Recycle Worktree Modal
    let recycle_opened =
        modal_just_opened(ctx, Id::unique("wt_recycle_open"), modals.recycle_wt.open);
    if modals.recycle_wt.open {
        let mut close_clicked = false;
        let mut submitted = false;
        let wt_str = modals.recycle_wt.path.display().to_string();

        let modal_resp = Modal::new(Id::unique("recycle_worktree_modal"))
            .backdrop_color(theme::palette(ctx).bg_scrim)
            .frame(modal_frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(clamped_width(ctx, 470.0));
                if modal_header(
                    ui,
                    "Recycle Worktree (Keep Warm Caches)",
                    Some(&wt_str),
                    true,
                ) {
                    close_clicked = true;
                }
                ui.label(
                    RichText::new(
                        "Switches this clean linked worktree to a fresh branch while preserving ignored build caches (target/, node_modules/).",
                    )
                    .size(12.0)
                    .color(theme::of(ui).text_secondary),
                );
                ui.add_space(10.0);
                let mut enter_pressed = false;
                egui::Grid::new("recycle_wt_grid")
                    .num_columns(2)
                    .spacing([12.0, 8.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("New Branch").color(theme::of(ui).text_secondary));
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut modals.recycle_wt.new_branch)
                                .hint_text("feat/next-task")
                                .desired_width(330.0),
                        );
                        if recycle_opened {
                            resp.request_focus();
                        }
                        if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            enter_pressed = true;
                        }
                        ui.end_row();

                        ui.label(RichText::new("Start Point").color(theme::of(ui).text_secondary));
                        ui.add(
                            egui::TextEdit::singleline(&mut modals.recycle_wt.start_point)
                                .hint_text("optional (defaults to current HEAD, e.g. origin/main)")
                                .desired_width(330.0),
                        );
                        ui.end_row();
                    });

                ui.add_space(14.0);
                hairline(ui);
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let valid = !modals.recycle_wt.new_branch.trim().is_empty();
                    if primary_button(ui, "Recycle Worktree", valid).clicked()
                        || (enter_pressed && valid)
                    {
                        submitted = true;
                    }
                    if ghost_button(ui, RichText::new("Cancel").color(theme::of(ui).text_secondary))
                        .clicked()
                    {
                        close_clicked = true;
                    }
                });
            });

        if submitted {
            let sp = {
                let s = modals.recycle_wt.start_point.trim().to_string();
                if s.is_empty() { None } else { Some(s) }
            };
            outcomes.push(WorktreeModalOutcome::RecycleWorktree {
                path: modals.recycle_wt.path.clone(),
                new_branch: modals.recycle_wt.new_branch.trim().to_string(),
                start_point: sp,
            });
            modals.recycle_wt = RecycleWorktreeModal::default();
        } else if close_clicked || modal_resp.should_close() {
            modals.recycle_wt = RecycleWorktreeModal::default();
        }
    }

    // 7. Batch Fleet Worktree Modal
    let fleet_opened = modal_just_opened(ctx, Id::unique("wt_fleet_open"), modals.fleet_wt.open);
    if modals.fleet_wt.open {
        let mut close_clicked = false;
        let mut submitted = false;
        let sub = format!(
            "Create independent linked worktrees across {} target(s)",
            modals.fleet_wt.target_count
        );

        let modal_resp = Modal::new(Id::unique("fleet_worktree_modal"))
            .backdrop_color(theme::palette(ctx).bg_scrim)
            .frame(modal_frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(clamped_width(ctx, 510.0));
                if modal_header(ui, "Fleet Batch Worktrees", Some(&sub), true) {
                    close_clicked = true;
                }
                let mut enter_pressed = false;
                egui::Grid::new("fleet_wt_grid")
                    .num_columns(2)
                    .spacing([12.0, 8.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Branch Name").color(theme::of(ui).text_secondary));
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut modals.fleet_wt.branch)
                                .hint_text("feat/fleet-sprint")
                                .desired_width(345.0),
                        );
                        if fleet_opened {
                            resp.request_focus();
                        }
                        if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            enter_pressed = true;
                        }
                        ui.end_row();

                        ui.label(
                            RichText::new("Parent Folder").color(theme::of(ui).text_secondary),
                        );
                        ui.horizontal(|ui| {
                            let parent_resp = ui.add(
                                egui::TextEdit::singleline(&mut modals.fleet_wt.parent_dir)
                                    .hint_text(r"C:\dev\worktrees")
                                    .desired_width(268.0),
                            );
                            if parent_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                enter_pressed = true;
                            }
                            if ui.button("Browse...").clicked()
                                && let Some(dir) = rfd::FileDialog::new().pick_folder()
                            {
                                modals.fleet_wt.parent_dir = dir.display().to_string();
                            }
                        });
                        ui.end_row();

                        ui.label(
                            RichText::new("Folder Prefix").color(theme::of(ui).text_secondary),
                        );
                        let prefix_resp = ui.add(
                            egui::TextEdit::singleline(&mut modals.fleet_wt.folder_prefix)
                                .hint_text("optional (e.g. sprint42)")
                                .desired_width(345.0),
                        );
                        if prefix_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            enter_pressed = true;
                        }
                        ui.end_row();

                        ui.label(RichText::new("Start Point").color(theme::of(ui).text_secondary));
                        let sp_resp = ui.add(
                            egui::TextEdit::singleline(&mut modals.fleet_wt.start_point)
                                .hint_text("optional (defaults to HEAD)")
                                .desired_width(345.0),
                        );
                        if sp_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            enter_pressed = true;
                        }
                        ui.end_row();
                    });
                ui.add_space(6.0);
                ui.checkbox(
                    &mut modals.fleet_wt.create_new_branch,
                    "Create new branch (-b) in each target (uncheck to attach existing branch)",
                );

                ui.add_space(14.0);
                hairline(ui);
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let valid = !modals.fleet_wt.branch.trim().is_empty()
                        && !modals.fleet_wt.parent_dir.trim().is_empty()
                        && modals.fleet_wt.target_count > 0;
                    if primary_button(ui, "Create Fleet Worktrees", valid).clicked()
                        || (enter_pressed && valid)
                    {
                        submitted = true;
                    }
                    if ghost_button(
                        ui,
                        RichText::new("Cancel").color(theme::of(ui).text_secondary),
                    )
                    .clicked()
                    {
                        close_clicked = true;
                    }
                });
            });

        if submitted {
            let sp = {
                let s = modals.fleet_wt.start_point.trim().to_string();
                if s.is_empty() { None } else { Some(s) }
            };
            outcomes.push(WorktreeModalOutcome::FleetWorktreeAdd {
                parent_dir: PathBuf::from(modals.fleet_wt.parent_dir.trim()),
                folder_prefix: modals.fleet_wt.folder_prefix.trim().to_string(),
                branch: modals.fleet_wt.branch.trim().to_string(),
                start_point: sp,
                create_new_branch: modals.fleet_wt.create_new_branch,
            });
            modals.fleet_wt = FleetWorktreeModal::default();
        } else if close_clicked || modal_resp.should_close() {
            modals.fleet_wt = FleetWorktreeModal::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_worktree_modals_state_any_open_and_close_all() {
        let mut m = WorktreeModalsState::default();
        assert!(!m.any_open());

        let setters: [fn(&mut WorktreeModalsState, bool); 7] = [
            |s, v| s.add.open = v,
            |s, v| s.move_wt.open = v,
            |s, v| s.lock_wt.open = v,
            |s, v| s.remove_wt.open = v,
            |s, v| s.set_upstream.open = v,
            |s, v| s.recycle_wt.open = v,
            |s, v| s.fleet_wt.open = v,
        ];

        for set in setters {
            set(&mut m, true);
            assert!(m.any_open());
            set(&mut m, false);
            assert!(!m.any_open());
        }

        m.add.open = true;
        m.add.branch_name = "feat/wt".into();
        m.add.mode_kind = AddWorktreeModeKind::DetachedHead;
        m.move_wt.open = true;
        m.move_wt.new_folder_name = "renamed".into();
        m.lock_wt.open = true;
        m.lock_wt.reason = "usb drive".into();
        m.remove_wt.open = true;
        m.remove_wt.locked = true;
        m.set_upstream.open = true;
        m.set_upstream.upstream = "origin/main".into();

        m.close_all();
        assert!(!m.any_open());
        assert!(m.add.branch_name.is_empty());
        assert_eq!(m.add.mode_kind, AddWorktreeModeKind::NewBranch);
        assert!(m.move_wt.new_folder_name.is_empty());
        assert!(m.lock_wt.reason.is_empty());
        assert!(!m.remove_wt.locked);
        assert!(m.set_upstream.upstream.is_empty());
    }

    #[test]
    fn test_add_worktree_modal_defaults() {
        let m = AddWorktreeModal::default();
        assert!(!m.open);
        assert_eq!(m.mode_kind, AddWorktreeModeKind::NewBranch);
        assert!(m.init_submodules);
        assert!(m.open_after_create);
        assert!(!m.allow_file_protocol);
        assert!(!m.folder_name_edited);
    }
}
