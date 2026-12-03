use crate::config::{
    CommandPreset, CommitTemplate, KeyChord, ShortcutAction, StepCondition, ThemeMode,
    WorkflowPipeline, WorkflowStep, default_keybindings, find_keybinding_conflicts,
};
use crate::git::ShellMode;
use crate::git::fleet::FleetBranchOp;
use crate::ui::shortcuts::egui_key_to_config_name;
use crate::ui::{
    UiAction, card_frame, danger_button, danger_button_enabled, ghost_button, hairline,
    modal_frame, modal_header, pill, primary_button, section_header, segmented_control, theme,
};
use egui::{
    Color32, ComboBox, Context, CornerRadius, CursorIcon, Event, Frame, Id, Key, Margin, Modal,
    Rect, RichText, Sense, Stroke, Ui, vec2,
};
use std::collections::HashMap;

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

fn selectable_list_row(ui: &mut Ui, label: &str, is_sel: bool) -> bool {
    let mut prepared = Frame::new()
        .fill(if is_sel {
            theme::of(ui).bg_selected
        } else {
            Color32::TRANSPARENT
        })
        .corner_radius(CornerRadius::same(theme::RADIUS_SM))
        .inner_margin(Margin::symmetric(8, 5))
        .begin(ui);

    {
        let ui = &mut prepared.content_ui;
        ui.set_width(ui.available_width().max(0.0));
        ui.add(
            egui::Label::new(RichText::new(label).size(12.5).color(if is_sel {
                theme::of(ui).text_primary
            } else {
                theme::of(ui).text_body
            }))
            .truncate(),
        );
    }

    let rect = prepared.frame.widget_rect(prepared.content_ui.min_rect());
    if !is_sel && ui.rect_contains_pointer(rect) {
        prepared.frame.fill = theme::of(ui).bg_hover;
    }
    let resp = prepared
        .end(ui)
        .interact(Sense::click())
        .on_hover_text(label)
        .on_hover_cursor(CursorIcon::PointingHand);

    if is_sel {
        let bar = Rect::from_min_size(
            egui::pos2(resp.rect.min.x, resp.rect.min.y + 3.0),
            vec2(2.0, (resp.rect.height() - 6.0).max(4.0)),
        );
        ui.painter()
            .rect_filled(bar, CornerRadius::same(1), theme::of(ui).accent);
    }
    resp.clicked()
}

#[derive(Debug, Default)]
pub struct AddSubmoduleModal {
    pub open: bool,
    pub url: String,
    pub path: String,
    pub branch: String,
}

#[derive(Debug, Default)]
pub struct RemoveSubmoduleModal {
    pub open: bool,
    pub id: String,
    pub name: String,
    pub purge_git_modules: bool,
}

#[derive(Debug)]
pub struct PresetEditorModal {
    pub open: bool,
    pub draft: CommandPreset,
    pub is_new: bool,
}

impl Default for PresetEditorModal {
    fn default() -> Self {
        Self {
            open: false,
            draft: CommandPreset {
                id: String::new(),
                name: String::new(),
                description: String::new(),
                command: String::new(),
                shell: ShellMode::DirectGit,
                parallel: true,
                stop_on_error: false,
                requires_confirmation: false,
                builtin: false,
            },
            is_new: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FleetBranchMode {
    #[default]
    CreateAndSwitch,
    SwitchExisting,
    DeleteLocal,
}

#[derive(Debug)]
pub struct FleetBranchModal {
    pub open: bool,
    pub mode: FleetBranchMode,
    pub branch: String,
    pub start_point: String,
    pub switch_if_exists: bool,
    pub force_delete: bool,
    pub include_root: bool,
}

impl Default for FleetBranchModal {
    fn default() -> Self {
        Self {
            open: false,
            mode: FleetBranchMode::CreateAndSwitch,
            branch: String::new(),
            start_point: String::new(),
            switch_if_exists: true,
            force_delete: false,
            include_root: true,
        }
    }
}

#[derive(Debug)]
pub struct WorkflowEditorModal {
    pub open: bool,
    pub draft: WorkflowPipeline,
    pub is_new: bool,
}

impl Default for WorkflowEditorModal {
    fn default() -> Self {
        Self {
            open: false,
            draft: empty_workflow_draft(),
            is_new: true,
        }
    }
}

pub fn empty_workflow_draft() -> WorkflowPipeline {
    WorkflowPipeline {
        id: format!("wf-custom-{}", chrono::Utc::now().timestamp_millis()),
        name: String::new(),
        description: String::new(),
        steps: vec![WorkflowStep {
            name: "Step 1".into(),
            command: "git fetch --all --prune".into(),
            shell: ShellMode::DirectGit,
            parallel: true,
            stop_on_error: false,
            condition: StepCondition::Always,
            continue_on_step_failure: false,
        }],
        builtin: false,
    }
}

#[derive(Debug, Default)]
pub struct DeinitSubmoduleModal {
    pub open: bool,
    pub id: String,
    pub force: bool,
}

#[derive(Debug, Default)]
pub struct EditSubmoduleConfigModal {
    pub open: bool,
    pub id: String,
    pub url: String,
    pub original_url: String,
    pub tracked_branch: String,
    pub original_branch: String,
}

#[derive(Debug, Default)]
pub struct MoveSubmoduleModal {
    pub open: bool,
    pub id: String,
    pub new_rel_path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BranchModalMode {
    #[default]
    Create,
    Manage,
}

#[derive(Debug)]
pub struct BranchActionModal {
    pub open: bool,
    pub mode: BranchModalMode,
    pub target_branch: String,
    pub new_name: String,
    pub start_point: String,
    pub checkout_after_create: bool,
    pub force_delete: bool,
}

impl Default for BranchActionModal {
    fn default() -> Self {
        Self {
            open: false,
            mode: BranchModalMode::Create,
            target_branch: String::new(),
            new_name: String::new(),
            start_point: String::new(),
            checkout_after_create: true,
            force_delete: false,
        }
    }
}

#[derive(Debug, Default)]
pub struct RemoteEditorModal {
    pub open: bool,
    pub is_edit: bool,
    pub name: String,
    pub url: String,
}

#[derive(Debug, Default)]
pub struct CreateTagModal {
    pub open: bool,
    pub name: String,
    pub message: String,
    pub target_ref: String,
}

#[derive(Debug, Default)]
pub struct SaveGroupModal {
    pub open: bool,
    pub name: String,
}

#[derive(Debug, Default)]
pub struct ConfirmModal {
    pub open: bool,
    pub title: String,
    pub message: String,
    pub pending_action: Option<UiAction>,
}

#[derive(Debug, Clone)]
pub struct SettingsDraft {
    pub theme_mode: ThemeMode,
    pub original_theme_mode: ThemeMode,
    pub ui_zoom: f32,
    pub original_ui_zoom: f32,
    pub default_shell: ShellMode,
    pub default_concurrency: usize,
    pub external_editor: String,
    pub commit_templates: Vec<CommitTemplate>,
    pub default_worktree_patterns_text: String,
    pub new_template_name: String,
    pub new_template_body: String,
    pub diff_syntax_highlighting: bool,
    pub verify_signatures_batch: bool,
    pub worktree_setup_hook_enabled: bool,
    pub worktree_setup_hook_command: String,
    pub worktree_setup_hook_shell: ShellMode,
    pub keybindings: HashMap<ShortcutAction, KeyChord>,
    pub recording_shortcut: Option<ShortcutAction>,
}

impl Default for SettingsDraft {
    fn default() -> Self {
        Self {
            theme_mode: ThemeMode::ObsidianDark,
            original_theme_mode: ThemeMode::ObsidianDark,
            ui_zoom: 1.0,
            original_ui_zoom: 1.0,
            default_shell: ShellMode::DirectGit,
            default_concurrency: 4,
            external_editor: String::new(),
            commit_templates: Vec::new(),
            default_worktree_patterns_text: String::new(),
            new_template_name: String::new(),
            new_template_body: String::new(),
            diff_syntax_highlighting: true,
            verify_signatures_batch: false,
            worktree_setup_hook_enabled: false,
            worktree_setup_hook_command: String::new(),
            worktree_setup_hook_shell: ShellMode::PowerShell,
            keybindings: default_keybindings(),
            recording_shortcut: None,
        }
    }
}

#[derive(Debug, Default)]
pub struct SettingsModal {
    pub open: bool,
    pub draft: SettingsDraft,
}

#[derive(Debug, Default)]
pub struct ModalsState {
    pub add_submodule: AddSubmoduleModal,
    pub deinit_submodule: DeinitSubmoduleModal,
    pub edit_submodule_config: EditSubmoduleConfigModal,
    pub move_submodule: MoveSubmoduleModal,
    pub remove_submodule: RemoveSubmoduleModal,
    pub preset_editor: PresetEditorModal,
    pub fleet_branch: FleetBranchModal,
    pub workflow_editor: WorkflowEditorModal,
    pub branch_action: BranchActionModal,
    pub remote_editor: RemoteEditorModal,
    pub create_tag: CreateTagModal,
    pub save_group: SaveGroupModal,
    pub confirm: ConfirmModal,
    pub settings: SettingsModal,
}

impl ModalsState {
    pub fn any_open(&self) -> bool {
        self.add_submodule.open
            || self.deinit_submodule.open
            || self.edit_submodule_config.open
            || self.move_submodule.open
            || self.remove_submodule.open
            || self.preset_editor.open
            || self.fleet_branch.open
            || self.workflow_editor.open
            || self.branch_action.open
            || self.remote_editor.open
            || self.create_tag.open
            || self.save_group.open
            || self.confirm.open
            || self.settings.open
    }

    pub fn close_all(&mut self) {
        self.add_submodule = AddSubmoduleModal::default();
        self.deinit_submodule.open = false;
        self.edit_submodule_config.open = false;
        self.move_submodule.open = false;
        self.remove_submodule.open = false;
        self.preset_editor.open = false;
        self.fleet_branch = FleetBranchModal::default();
        self.workflow_editor.open = false;
        self.branch_action.open = false;
        self.remote_editor.open = false;
        self.create_tag.open = false;
        self.save_group.open = false;
        self.confirm = ConfirmModal::default();
        self.settings.open = false;
    }
}

pub enum ModalOutcome {
    AddSubmodule {
        url: String,
        path: String,
        branch: Option<String>,
    },
    RemoveSubmodule {
        id: String,
        name: String,
        purge_git_modules: bool,
    },
    DeinitSubmodule {
        id: String,
        force: bool,
    },
    UpdateSubmoduleConfig {
        id: String,
        new_url: Option<String>,
        new_branch: Option<Option<String>>,
    },
    MoveSubmodule {
        id: String,
        new_rel_path: String,
    },
    SavePreset(CommandPreset),
    DeletePreset(String),
    ExecuteFleetBranch {
        op: FleetBranchOp,
        include_root: bool,
    },
    SaveWorkflow(WorkflowPipeline),
    DeleteWorkflow(String),
    CreateBranch {
        name: String,
        start_point: Option<String>,
        checkout: bool,
    },
    RenameBranch {
        old_name: String,
        new_name: String,
    },
    MergeBranch {
        source_branch: String,
    },
    RequestDeleteBranch {
        branch: String,
        force: bool,
    },
    SaveRemote {
        is_edit: bool,
        name: String,
        url: String,
    },
    CreateTag {
        name: String,
        message: Option<String>,
        target_ref: Option<String>,
    },
    SaveGroup(String),
    ConfirmedAction(UiAction),
    PreviewTheme {
        mode: ThemeMode,
        zoom: f32,
    },
    SaveSettings(SettingsDraft),
}

pub fn show_modals(
    ctx: &Context,
    modals: &mut ModalsState,
    existing_presets: &[CommandPreset],
    existing_workflows: &[WorkflowPipeline],
    selected_target_count: usize,
    outcomes: &mut Vec<ModalOutcome>,
) {
    // Track exact open transitions each frame for clean one-shot first-field auto-focus
    let add_sm_opened =
        modal_just_opened(ctx, Id::unique("m_add_sm_open"), modals.add_submodule.open);
    let fleet_opened = modal_just_opened(ctx, Id::unique("m_fleet_open"), modals.fleet_branch.open);
    let save_grp_opened =
        modal_just_opened(ctx, Id::unique("m_save_grp_open"), modals.save_group.open);
    let edit_cfg_opened = modal_just_opened(
        ctx,
        Id::unique("m_edit_cfg_open"),
        modals.edit_submodule_config.open,
    );
    let move_sm_opened = modal_just_opened(
        ctx,
        Id::unique("m_move_sm_open"),
        modals.move_submodule.open,
    );
    let branch_opened =
        modal_just_opened(ctx, Id::unique("m_branch_open"), modals.branch_action.open);
    let remote_opened =
        modal_just_opened(ctx, Id::unique("m_remote_open"), modals.remote_editor.open);
    let tag_opened = modal_just_opened(ctx, Id::unique("m_tag_open"), modals.create_tag.open);

    // 1. Add Submodule Modal
    if modals.add_submodule.open {
        let mut close_clicked = false;
        let mut submitted = false;
        let modal_resp = Modal::new(Id::unique("add_submodule_modal"))
            .backdrop_color(theme::palette(ctx).bg_scrim)
            .frame(modal_frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(clamped_width(ctx, 470.0));
                if modal_header(
                    ui,
                    "Add Submodule",
                    Some("Register and clone a Git submodule into this repository"),
                    true,
                ) {
                    close_clicked = true;
                }

                let can_add = !modals.add_submodule.url.trim().is_empty();
                let mut enter_pressed = false;

                egui::Grid::new("add_sm_grid")
                    .num_columns(2)
                    .spacing([14.0, 10.0])
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("Repository URL").color(theme::of(ui).text_secondary),
                        );
                        let url_resp = ui.add(
                            egui::TextEdit::singleline(&mut modals.add_submodule.url)
                                .hint_text("https://github.com/org/repo.git")
                                .desired_width(330.0),
                        );
                        if add_sm_opened {
                            url_resp.request_focus();
                        }
                        if url_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            enter_pressed = true;
                        }
                        ui.end_row();

                        ui.label(RichText::new("Local Path").color(theme::of(ui).text_secondary));
                        let p_resp = ui.add(
                            egui::TextEdit::singleline(&mut modals.add_submodule.path)
                                .hint_text("libs/my-lib (optional)")
                                .desired_width(330.0),
                        );
                        if p_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            enter_pressed = true;
                        }
                        ui.end_row();

                        ui.label(
                            RichText::new("Tracked Branch").color(theme::of(ui).text_secondary),
                        );
                        let b_resp = ui.add(
                            egui::TextEdit::singleline(&mut modals.add_submodule.branch)
                                .hint_text("main (optional)")
                                .desired_width(330.0),
                        );
                        if b_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            enter_pressed = true;
                        }
                        ui.end_row();
                    });

                ui.add_space(14.0);
                hairline(ui);
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if primary_button(ui, "Add Submodule", can_add).clicked()
                        || (enter_pressed && can_add)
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
            let branch = modals.add_submodule.branch.trim().to_string();
            outcomes.push(ModalOutcome::AddSubmodule {
                url: modals.add_submodule.url.trim().to_string(),
                path: modals.add_submodule.path.trim().to_string(),
                branch: if branch.is_empty() {
                    None
                } else {
                    Some(branch)
                },
            });
            modals.add_submodule = AddSubmoduleModal::default();
        } else if close_clicked || modal_resp.should_close() {
            modals.add_submodule = AddSubmoduleModal::default();
        }
    }

    // 2. Remove Submodule Modal
    if modals.remove_submodule.open {
        let mut close_clicked = false;
        let mut confirmed = false;
        let modal_resp = Modal::new(Id::unique("remove_submodule_modal"))
            .backdrop_color(theme::palette(ctx).bg_scrim)
            .frame(modal_frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(clamped_width(ctx, 440.0));
                if modal_header(
                    ui,
                    "Remove Submodule",
                    Some("This removes the submodule entry from .gitmodules and working tree"),
                    true,
                ) {
                    close_clicked = true;
                }

                ui.label(
                    RichText::new(format!(
                        "Deinitialize and remove '{}' from this repository?",
                        modals.remove_submodule.id
                    ))
                    .color(theme::of(ui).text_primary),
                );
                ui.add_space(10.0);
                ui.checkbox(
                    &mut modals.remove_submodule.purge_git_modules,
                    RichText::new("Purge cached .git/modules directory")
                        .color(theme::of(ui).text_secondary),
                );

                ui.add_space(14.0);
                hairline(ui);
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if danger_button(ui, "Remove").clicked() {
                        confirmed = true;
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

        if confirmed {
            outcomes.push(ModalOutcome::RemoveSubmodule {
                id: modals.remove_submodule.id.clone(),
                name: modals.remove_submodule.name.clone(),
                purge_git_modules: modals.remove_submodule.purge_git_modules,
            });
            modals.remove_submodule.open = false;
        } else if close_clicked || modal_resp.should_close() {
            modals.remove_submodule.open = false;
        }
    }

    // 3. Preset Manager / Editor Modal
    if modals.preset_editor.open {
        let mut close_clicked = false;
        let mut save_clicked = false;
        let mut delete_id: Option<String> = None;

        let modal_resp = Modal::new(Id::unique("preset_editor_modal"))
            .backdrop_color(theme::palette(ctx).bg_scrim)
            .frame(modal_frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(clamped_width(ctx, 640.0));
                if modal_header(
                    ui,
                    "Foreach Presets",
                    Some("Create and manage reusable commands for submodule execution"),
                    true,
                ) {
                    close_clicked = true;
                }

                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(185.0);
                        section_header(ui, "SAVED PRESETS");
                        ui.add_space(6.0);
                        egui::ScrollArea::vertical()
                            .id_salt("preset_mgr_list")
                            .max_height(240.0)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                for p in existing_presets {
                                    let is_sel = modals.preset_editor.draft.id == p.id;
                                    if selectable_list_row(ui, &p.name, is_sel) {
                                        modals.preset_editor.draft = p.clone();
                                        modals.preset_editor.is_new = false;
                                    }
                                }
                            });
                        ui.add_space(8.0);
                        if ghost_button(
                            ui,
                            RichText::new("+ New Preset").color(theme::of(ui).accent),
                        )
                        .clicked()
                        {
                            modals.preset_editor.draft = CommandPreset {
                                id: format!("custom-{}", chrono::Utc::now().timestamp_millis()),
                                name: String::new(),
                                description: String::new(),
                                command: String::new(),
                                shell: ShellMode::DirectGit,
                                parallel: true,
                                stop_on_error: false,
                                requires_confirmation: false,
                                builtin: false,
                            };
                            modals.preset_editor.is_new = true;
                        }
                    });

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(8.0);

                    ui.vertical(|ui| {
                        egui::Grid::new("preset_form_grid")
                            .num_columns(2)
                            .spacing([12.0, 8.0])
                            .show(ui, |ui| {
                                ui.label(RichText::new("Name").color(theme::of(ui).text_secondary));
                                ui.add(
                                    egui::TextEdit::singleline(
                                        &mut modals.preset_editor.draft.name,
                                    )
                                    .hint_text("e.g. Pull All Branches")
                                    .desired_width(310.0),
                                );
                                ui.end_row();

                                ui.label(
                                    RichText::new("Description")
                                        .color(theme::of(ui).text_secondary),
                                );
                                ui.add(
                                    egui::TextEdit::singleline(
                                        &mut modals.preset_editor.draft.description,
                                    )
                                    .hint_text("Short description")
                                    .desired_width(310.0),
                                );
                                ui.end_row();

                                ui.label(
                                    RichText::new("Shell").color(theme::of(ui).text_secondary),
                                );
                                ComboBox::from_id_salt("preset_shell_combo")
                                    .selected_text(modals.preset_editor.draft.shell.label())
                                    .show_ui(ui, |ui| {
                                        for m in ShellMode::ALL {
                                            ui.selectable_value(
                                                &mut modals.preset_editor.draft.shell,
                                                m,
                                                m.label(),
                                            );
                                        }
                                    });
                                ui.end_row();

                                ui.label(
                                    RichText::new("Command").color(theme::of(ui).text_secondary),
                                );
                                ui.add(
                                    egui::TextEdit::multiline(
                                        &mut modals.preset_editor.draft.command,
                                    )
                                    .font(egui::TextStyle::Monospace)
                                    .desired_rows(3)
                                    .desired_width(310.0),
                                );
                                ui.end_row();
                            });

                        ui.add_space(8.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.checkbox(&mut modals.preset_editor.draft.parallel, "Parallel");
                            if !modals.preset_editor.draft.parallel {
                                ui.checkbox(
                                    &mut modals.preset_editor.draft.stop_on_error,
                                    "Stop on error",
                                );
                            }
                            ui.checkbox(
                                &mut modals.preset_editor.draft.requires_confirmation,
                                "Confirm before run",
                            );
                        });
                    });
                });

                ui.add_space(14.0);
                hairline(ui);
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let valid = !modals.preset_editor.draft.name.trim().is_empty()
                        && !modals.preset_editor.draft.command.trim().is_empty();
                    if primary_button(ui, "Save Preset", valid).clicked() {
                        save_clicked = true;
                    }
                    if !modals.preset_editor.is_new && danger_button(ui, "Delete").clicked() {
                        delete_id = Some(modals.preset_editor.draft.id.clone());
                    }
                    if ghost_button(
                        ui,
                        RichText::new("Close").color(theme::of(ui).text_secondary),
                    )
                    .clicked()
                    {
                        close_clicked = true;
                    }
                });
            });

        if save_clicked {
            let mut p = modals.preset_editor.draft.clone();
            if p.id.is_empty() {
                p.id = format!("custom-{}", chrono::Utc::now().timestamp_millis());
            }
            outcomes.push(ModalOutcome::SavePreset(p));
            modals.preset_editor.open = false;
        } else if let Some(id) = delete_id {
            outcomes.push(ModalOutcome::DeletePreset(id));
            modals.preset_editor.draft = PresetEditorModal::default().draft;
            modals.preset_editor.is_new = true;
        } else if close_clicked || modal_resp.should_close() {
            modals.preset_editor.open = false;
        }
    }

    // 4. Coordinated Fleet Branch Modal
    if modals.fleet_branch.open {
        let mut close_clicked = false;
        let mut submit = false;
        let modal_resp = Modal::new(Id::unique("fleet_branch_modal"))
            .backdrop_color(theme::palette(ctx).bg_scrim)
            .frame(modal_frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(clamped_width(ctx, 480.0));
                if modal_header(
                    ui,
                    "Branch Across Fleet",
                    Some("Coordinated branch creation, switching, or deletion across submodules"),
                    true,
                ) {
                    close_clicked = true;
                }

                segmented_control(
                    ui,
                    &mut modals.fleet_branch.mode,
                    &[
                        (FleetBranchMode::CreateAndSwitch, "Create & Switch"),
                        (FleetBranchMode::SwitchExisting, "Switch Existing"),
                        (FleetBranchMode::DeleteLocal, "Delete Local"),
                    ],
                );

                ui.add_space(12.0);
                let has_targets = selected_target_count > 0 || modals.fleet_branch.include_root;
                let valid = !modals.fleet_branch.branch.trim().is_empty() && has_targets;
                let mut enter_pressed = false;

                egui::Grid::new("fleet_branch_grid")
                    .num_columns(2)
                    .spacing([14.0, 8.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Branch Name").color(theme::of(ui).text_secondary));
                        let br_resp = ui.add(
                            egui::TextEdit::singleline(&mut modals.fleet_branch.branch)
                                .hint_text("feature/my-branch")
                                .desired_width(330.0),
                        );
                        if fleet_opened {
                            br_resp.request_focus();
                        }
                        if br_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            enter_pressed = true;
                        }
                        ui.end_row();

                        if modals.fleet_branch.mode == FleetBranchMode::CreateAndSwitch {
                            ui.label(
                                RichText::new("Start Point").color(theme::of(ui).text_secondary),
                            );
                            let sp_resp = ui.add(
                                egui::TextEdit::singleline(&mut modals.fleet_branch.start_point)
                                    .hint_text("optional (defaults to current HEAD)")
                                    .desired_width(330.0),
                            );
                            if sp_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                enter_pressed = true;
                            }
                            ui.end_row();
                        }
                    });

                ui.add_space(10.0);
                ui.checkbox(
                    &mut modals.fleet_branch.include_root,
                    "Also apply to root repository",
                );
                if modals.fleet_branch.mode == FleetBranchMode::CreateAndSwitch {
                    ui.checkbox(
                        &mut modals.fleet_branch.switch_if_exists,
                        "Switch cleanly if branch already exists",
                    );
                } else if modals.fleet_branch.mode == FleetBranchMode::DeleteLocal {
                    ui.checkbox(
                        &mut modals.fleet_branch.force_delete,
                        RichText::new("Force delete (-D)").color(theme::of(ui).red_fg),
                    );
                }

                ui.add_space(8.0);
                ui.label(
                    RichText::new(format!(
                        "Targets: {selected_target_count} submodule(s){}",
                        if modals.fleet_branch.include_root {
                            " + root repo"
                        } else {
                            ""
                        }
                    ))
                    .size(11.5)
                    .color(theme::of(ui).text_muted),
                );

                ui.add_space(14.0);
                hairline(ui);
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = match modals.fleet_branch.mode {
                        FleetBranchMode::CreateAndSwitch => "Create & Switch",
                        FleetBranchMode::SwitchExisting => "Switch Fleet",
                        FleetBranchMode::DeleteLocal => "Delete Branch",
                    };
                    if modals.fleet_branch.mode == FleetBranchMode::DeleteLocal {
                        if danger_button_enabled(ui, label, valid).clicked() {
                            submit = true;
                        }
                    } else if primary_button(ui, label, valid).clicked() || (enter_pressed && valid)
                    {
                        submit = true;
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

        if submit {
            let branch = modals.fleet_branch.branch.trim().to_string();
            let op = match modals.fleet_branch.mode {
                FleetBranchMode::CreateAndSwitch => FleetBranchOp::CreateAndSwitch {
                    branch,
                    start_point: {
                        let sp = modals.fleet_branch.start_point.trim().to_string();
                        if sp.is_empty() { None } else { Some(sp) }
                    },
                    switch_if_exists: modals.fleet_branch.switch_if_exists,
                },
                FleetBranchMode::SwitchExisting => FleetBranchOp::SwitchExisting { branch },
                FleetBranchMode::DeleteLocal => FleetBranchOp::DeleteLocal {
                    branch,
                    force: modals.fleet_branch.force_delete,
                },
            };
            outcomes.push(ModalOutcome::ExecuteFleetBranch {
                op,
                include_root: modals.fleet_branch.include_root,
            });
            modals.fleet_branch = FleetBranchModal::default();
        } else if close_clicked || modal_resp.should_close() {
            modals.fleet_branch = FleetBranchModal::default();
        }
    }

    // 5. Multi-Step Workflow Editor Modal
    if modals.workflow_editor.open {
        let mut close_clicked = false;
        let mut save_clicked = false;
        let mut delete_id: Option<String> = None;

        let modal_resp = Modal::new(Id::unique("workflow_editor_modal"))
            .backdrop_color(theme::palette(ctx).bg_scrim)
            .frame(modal_frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(clamped_width(ctx, 760.0));
                if modal_header(
                    ui,
                    "Multi-Step Workflows",
                    Some("Chain conditional foreach steps into repeatable pipelines"),
                    true,
                ) {
                    close_clicked = true;
                }

                ui.horizontal_top(|ui| {
                    // Left workflow list
                    ui.vertical(|ui| {
                        ui.set_width(185.0);
                        section_header(ui, "WORKFLOWS");
                        ui.add_space(6.0);
                        egui::ScrollArea::vertical()
                            .id_salt("wf_mgr_list")
                            .max_height(310.0)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                for wf in existing_workflows {
                                    let is_sel = modals.workflow_editor.draft.id == wf.id;
                                    if selectable_list_row(ui, &wf.name, is_sel) {
                                        modals.workflow_editor.draft = wf.clone();
                                        modals.workflow_editor.is_new = false;
                                    }
                                }
                            });
                        ui.add_space(8.0);
                        if ghost_button(
                            ui,
                            RichText::new("+ New Workflow").color(theme::of(ui).accent),
                        )
                        .clicked()
                        {
                            modals.workflow_editor.draft = empty_workflow_draft();
                            modals.workflow_editor.is_new = true;
                        }
                    });

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(8.0);

                    // Right step builder
                    ui.vertical(|ui| {
                        egui::Grid::new("wf_meta_grid")
                            .num_columns(2)
                            .spacing([12.0, 6.0])
                            .show(ui, |ui| {
                                ui.label(RichText::new("Name").color(theme::of(ui).text_secondary));
                                ui.add(
                                    egui::TextEdit::singleline(
                                        &mut modals.workflow_editor.draft.name,
                                    )
                                    .hint_text("e.g. Sync & Verify Fleet")
                                    .desired_width(430.0),
                                );
                                ui.end_row();

                                ui.label(
                                    RichText::new("Description")
                                        .color(theme::of(ui).text_secondary),
                                );
                                ui.add(
                                    egui::TextEdit::singleline(
                                        &mut modals.workflow_editor.draft.description,
                                    )
                                    .hint_text("What this pipeline does")
                                    .desired_width(430.0),
                                );
                                ui.end_row();
                            });

                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            section_header(ui, "ORDERED STEPS");
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ghost_button(
                                        ui,
                                        RichText::new("+ Add Step").color(theme::of(ui).accent),
                                    )
                                    .clicked()
                                    {
                                        let n = modals.workflow_editor.draft.steps.len() + 1;
                                        modals.workflow_editor.draft.steps.push(WorkflowStep {
                                            name: format!("Step {n}"),
                                            command: "git status -sb".into(),
                                            shell: ShellMode::DirectGit,
                                            parallel: true,
                                            stop_on_error: false,
                                            condition: StepCondition::Always,
                                            continue_on_step_failure: false,
                                        });
                                    }
                                },
                            );
                        });
                        ui.add_space(4.0);

                        let mut remove_idx: Option<usize> = None;
                        let mut swap_pair: Option<(usize, usize)> = None;
                        let step_len = modals.workflow_editor.draft.steps.len();

                        egui::ScrollArea::vertical()
                            .id_salt("wf_steps_scroll")
                            .max_height(260.0)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                for (idx, step) in
                                    modals.workflow_editor.draft.steps.iter_mut().enumerate()
                                {
                                    card_frame(ui)
                                        .inner_margin(Margin::same(10))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new(format!("#{}", idx + 1))
                                                        .monospace()
                                                        .strong()
                                                        .color(theme::of(ui).accent),
                                                );
                                                ui.add(
                                                    egui::TextEdit::singleline(&mut step.name)
                                                        .hint_text("Step name")
                                                        .desired_width(155.0),
                                                );
                                                ComboBox::from_id_salt(format!("wf_cond_{idx}"))
                                                    .selected_text(step.condition.label())
                                                    .width(105.0)
                                                    .show_ui(ui, |ui| {
                                                        for c in StepCondition::ALL {
                                                            ui.selectable_value(
                                                                &mut step.condition,
                                                                c,
                                                                c.label(),
                                                            );
                                                        }
                                                    });
                                                ComboBox::from_id_salt(format!("wf_shell_{idx}"))
                                                    .selected_text(step.shell.label())
                                                    .width(95.0)
                                                    .show_ui(ui, |ui| {
                                                        for m in ShellMode::ALL {
                                                            ui.selectable_value(
                                                                &mut step.shell,
                                                                m,
                                                                m.label(),
                                                            );
                                                        }
                                                    });
                                                if idx > 0
                                                    && ghost_button(ui, "↑")
                                                        .on_hover_text("Move step up")
                                                        .clicked()
                                                {
                                                    swap_pair = Some((idx - 1, idx));
                                                }
                                                if idx + 1 < step_len
                                                    && ghost_button(ui, "↓")
                                                        .on_hover_text("Move step down")
                                                        .clicked()
                                                {
                                                    swap_pair = Some((idx, idx + 1));
                                                }
                                                if step_len > 1
                                                    && ghost_button(
                                                        ui,
                                                        RichText::new("×")
                                                            .color(theme::of(ui).red_fg),
                                                    )
                                                    .on_hover_text("Remove step")
                                                    .clicked()
                                                {
                                                    remove_idx = Some(idx);
                                                }
                                            });
                                            ui.add_space(6.0);
                                            ui.add(
                                                egui::TextEdit::singleline(&mut step.command)
                                                    .font(egui::TextStyle::Monospace)
                                                    .desired_width(500.0),
                                            );
                                            ui.add_space(4.0);
                                            ui.horizontal(|ui| {
                                                ui.checkbox(&mut step.parallel, "Parallel");
                                                if !step.parallel {
                                                    ui.checkbox(
                                                        &mut step.stop_on_error,
                                                        "Stop on error",
                                                    );
                                                }
                                                ui.checkbox(
                                                    &mut step.continue_on_step_failure,
                                                    "Continue workflow if step fails",
                                                );
                                            });
                                        });
                                    ui.add_space(6.0);
                                }
                            });

                        if let Some((a, b)) = swap_pair {
                            modals.workflow_editor.draft.steps.swap(a, b);
                        }
                        if let Some(i) = remove_idx {
                            modals.workflow_editor.draft.steps.remove(i);
                        }
                    });
                });

                ui.add_space(14.0);
                hairline(ui);
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let valid = !modals.workflow_editor.draft.name.trim().is_empty()
                        && !modals.workflow_editor.draft.steps.is_empty()
                        && modals
                            .workflow_editor
                            .draft
                            .steps
                            .iter()
                            .all(|s| !s.command.trim().is_empty());
                    if primary_button(ui, "Save Workflow", valid).clicked() {
                        save_clicked = true;
                    }
                    if !modals.workflow_editor.is_new && danger_button(ui, "Delete").clicked() {
                        delete_id = Some(modals.workflow_editor.draft.id.clone());
                    }
                    if ghost_button(
                        ui,
                        RichText::new("Close").color(theme::of(ui).text_secondary),
                    )
                    .clicked()
                    {
                        close_clicked = true;
                    }
                });
            });

        if save_clicked {
            let mut wf = modals.workflow_editor.draft.clone();
            if wf.id.is_empty() {
                wf.id = format!("wf-custom-{}", chrono::Utc::now().timestamp_millis());
            }
            outcomes.push(ModalOutcome::SaveWorkflow(wf));
            modals.workflow_editor.open = false;
        } else if let Some(id) = delete_id {
            outcomes.push(ModalOutcome::DeleteWorkflow(id));
            modals.workflow_editor.draft = empty_workflow_draft();
            modals.workflow_editor.is_new = true;
        } else if close_clicked || modal_resp.should_close() {
            modals.workflow_editor.open = false;
        }
    }

    // 6. Save Local Submodule Group Modal
    if modals.save_group.open {
        let mut close_clicked = false;
        let mut submit = false;
        let modal_resp = Modal::new(Id::unique("save_group_modal"))
            .backdrop_color(theme::palette(ctx).bg_scrim)
            .frame(modal_frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(clamped_width(ctx, 400.0));
                if modal_header(
                    ui,
                    "Save Submodule Group",
                    Some("Stored locally in SubFlow preferences (zero files written to repo)"),
                    true,
                ) {
                    close_clicked = true;
                }

                ui.label(
                    RichText::new("Group name for currently selected submodules:")
                        .color(theme::of(ui).text_secondary),
                );
                ui.add_space(6.0);
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut modals.save_group.name)
                        .hint_text("e.g. backend, ui, sdk")
                        .desired_width(ui.available_width()),
                );
                if save_grp_opened {
                    resp.request_focus();
                }
                if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    submit = true;
                }

                ui.add_space(14.0);
                hairline(ui);
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let valid = !modals.save_group.name.trim().is_empty();
                    if primary_button(ui, "Save Group", valid).clicked() {
                        submit = true;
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

        if submit && !modals.save_group.name.trim().is_empty() {
            outcomes.push(ModalOutcome::SaveGroup(
                modals.save_group.name.trim().to_string(),
            ));
            modals.save_group = SaveGroupModal::default();
        } else if close_clicked || modal_resp.should_close() {
            modals.save_group.open = false;
        }
    }

    // 7. Deinit Submodule Modal
    if modals.deinit_submodule.open {
        let mut close_clicked = false;
        let mut confirmed = false;
        let modal_resp = Modal::new(Id::unique("deinit_submodule_modal"))
            .backdrop_color(theme::palette(ctx).bg_scrim)
            .frame(modal_frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(clamped_width(ctx, 450.0));
                if modal_header(
                    ui,
                    "Deinitialize Submodule",
                    Some("Clears the working directory while keeping it registered in .gitmodules"),
                    true,
                ) {
                    close_clicked = true;
                }

                ui.label(
                    RichText::new(format!("Deinitialize '{}'?", modals.deinit_submodule.id))
                        .color(theme::of(ui).text_primary),
                );
                ui.add_space(10.0);
                ui.checkbox(
                    &mut modals.deinit_submodule.force,
                    RichText::new("Force (-f, discards local uncommitted changes)")
                        .color(theme::of(ui).amber_fg),
                );

                ui.add_space(14.0);
                hairline(ui);
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if danger_button(ui, "Deinit").clicked() {
                        confirmed = true;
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

        if confirmed {
            outcomes.push(ModalOutcome::DeinitSubmodule {
                id: modals.deinit_submodule.id.clone(),
                force: modals.deinit_submodule.force,
            });
            modals.deinit_submodule.open = false;
        } else if close_clicked || modal_resp.should_close() {
            modals.deinit_submodule.open = false;
        }
    }

    // 8. Edit Submodule Tracking Branch & URL Modal
    if modals.edit_submodule_config.open {
        let mut close_clicked = false;
        let mut submitted = false;
        let modal_resp = Modal::new(Id::unique("edit_submodule_config_modal"))
            .backdrop_color(theme::palette(ctx).bg_scrim)
            .frame(modal_frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(clamped_width(ctx, 490.0));
                let sub_id = modals.edit_submodule_config.id.clone();
                if modal_header(ui, "Edit Submodule Config", Some(&sub_id), true) {
                    close_clicked = true;
                }

                let valid = !modals.edit_submodule_config.url.trim().is_empty();
                let mut enter_pressed = false;

                egui::Grid::new("edit_sm_cfg_grid")
                    .num_columns(2)
                    .spacing([14.0, 8.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Remote URL").color(theme::of(ui).text_secondary));
                        let url_resp = ui.add(
                            egui::TextEdit::singleline(&mut modals.edit_submodule_config.url)
                                .desired_width(355.0),
                        );
                        if edit_cfg_opened {
                            url_resp.request_focus();
                        }
                        if url_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            enter_pressed = true;
                        }
                        ui.end_row();

                        ui.label(
                            RichText::new("Tracked Branch").color(theme::of(ui).text_secondary),
                        );
                        let br_resp = ui.add(
                            egui::TextEdit::singleline(
                                &mut modals.edit_submodule_config.tracked_branch,
                            )
                            .hint_text("leave blank to track pinned commit (--default)")
                            .desired_width(355.0),
                        );
                        if br_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            enter_pressed = true;
                        }
                        ui.end_row();
                    });

                ui.add_space(14.0);
                hairline(ui);
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if primary_button(ui, "Apply & Sync", valid).clicked()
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
            let new_url_trimmed = modals.edit_submodule_config.url.trim().to_string();
            let new_url = if new_url_trimmed != modals.edit_submodule_config.original_url.trim() {
                Some(new_url_trimmed)
            } else {
                None
            };
            let new_branch_trimmed = modals
                .edit_submodule_config
                .tracked_branch
                .trim()
                .to_string();
            let new_branch =
                if new_branch_trimmed != modals.edit_submodule_config.original_branch.trim() {
                    Some(if new_branch_trimmed.is_empty() {
                        None
                    } else {
                        Some(new_branch_trimmed)
                    })
                } else {
                    None
                };
            outcomes.push(ModalOutcome::UpdateSubmoduleConfig {
                id: modals.edit_submodule_config.id.clone(),
                new_url,
                new_branch,
            });
            modals.edit_submodule_config.open = false;
        } else if close_clicked || modal_resp.should_close() {
            modals.edit_submodule_config.open = false;
        }
    }

    // 9. Move / Relocate Submodule Modal
    if modals.move_submodule.open {
        let mut close_clicked = false;
        let mut submitted = false;
        let modal_resp = Modal::new(Id::unique("move_submodule_modal"))
            .backdrop_color(theme::palette(ctx).bg_scrim)
            .frame(modal_frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(clamped_width(ctx, 460.0));
                let cur = format!("Current path: {}", modals.move_submodule.id);
                if modal_header(ui, "Move / Relocate Submodule", Some(&cur), true) {
                    close_clicked = true;
                }

                let valid = !modals.move_submodule.new_rel_path.trim().is_empty();
                let mut enter_pressed = false;

                egui::Grid::new("move_sm_grid")
                    .num_columns(2)
                    .spacing([14.0, 8.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("New path").color(theme::of(ui).text_secondary));
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut modals.move_submodule.new_rel_path)
                                .hint_text("e.g. packages/my-lib")
                                .desired_width(340.0),
                        );
                        if move_sm_opened {
                            resp.request_focus();
                        }
                        if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            enter_pressed = true;
                        }
                        ui.end_row();
                    });

                ui.add_space(14.0);
                hairline(ui);
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if primary_button(ui, "Move Submodule", valid).clicked()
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
            outcomes.push(ModalOutcome::MoveSubmodule {
                id: modals.move_submodule.id.clone(),
                new_rel_path: modals.move_submodule.new_rel_path.trim().to_string(),
            });
            modals.move_submodule.open = false;
        } else if close_clicked || modal_resp.should_close() {
            modals.move_submodule.open = false;
        }
    }

    // 10. Focused Branch Action Modal (Create / Rename / Merge / Delete)
    if modals.branch_action.open {
        let mut close_clicked = false;
        let mut created = false;
        let mut renamed = false;
        let mut merged = false;
        let mut delete_requested = false;

        let modal_resp = Modal::new(Id::unique("branch_action_modal"))
            .backdrop_color(theme::palette(ctx).bg_scrim)
            .frame(modal_frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(clamped_width(ctx, 460.0));
                match modals.branch_action.mode {
                    BranchModalMode::Create => {
                        if modal_header(
                            ui,
                            "Create Branch",
                            Some("Create a new local branch in the focused repository"),
                            true,
                        ) {
                            close_clicked = true;
                        }

                        let valid = !modals.branch_action.new_name.trim().is_empty();
                        let mut enter_pressed = false;

                        egui::Grid::new("create_branch_grid")
                            .num_columns(2)
                            .spacing([14.0, 8.0])
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new("Branch Name")
                                        .color(theme::of(ui).text_secondary),
                                );
                                let br_resp = ui.add(
                                    egui::TextEdit::singleline(&mut modals.branch_action.new_name)
                                        .hint_text("feature/my-change")
                                        .desired_width(320.0),
                                );
                                if branch_opened {
                                    br_resp.request_focus();
                                }
                                if br_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                    enter_pressed = true;
                                }
                                ui.end_row();

                                ui.label(
                                    RichText::new("Start Point")
                                        .color(theme::of(ui).text_secondary),
                                );
                                let sp_resp = ui.add(
                                    egui::TextEdit::singleline(
                                        &mut modals.branch_action.start_point,
                                    )
                                    .hint_text("optional (defaults to HEAD)")
                                    .desired_width(320.0),
                                );
                                if sp_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                    enter_pressed = true;
                                }
                                ui.end_row();
                            });
                        ui.add_space(8.0);
                        ui.checkbox(
                            &mut modals.branch_action.checkout_after_create,
                            "Checkout immediately after creating",
                        );

                        ui.add_space(14.0);
                        hairline(ui);
                        ui.add_space(10.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if primary_button(ui, "Create Branch", valid).clicked()
                                || (enter_pressed && valid)
                            {
                                created = true;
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
                    }
                    BranchModalMode::Manage => {
                        let sub = format!("Branch: {}", modals.branch_action.target_branch);
                        if modal_header(ui, "Manage Branch", Some(&sub), true) {
                            close_clicked = true;
                        }

                        let can_rename = !modals.branch_action.new_name.trim().is_empty()
                            && modals.branch_action.new_name.trim()
                                != modals.branch_action.target_branch.trim();
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Rename to").color(theme::of(ui).text_secondary),
                            );
                            let rn_resp = ui.add(
                                egui::TextEdit::singleline(&mut modals.branch_action.new_name)
                                    .desired_width(270.0),
                            );
                            if branch_opened {
                                rn_resp.request_focus();
                            }
                            if primary_button(ui, "Rename", can_rename).clicked()
                                || (rn_resp.lost_focus()
                                    && ui.input(|i| i.key_pressed(Key::Enter))
                                    && can_rename)
                            {
                                renamed = true;
                            }
                        });
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Merge into current HEAD")
                                            .color(theme::of(ui).text_primary),
                                    )
                                    .fill(theme::of(ui).bg_elevated)
                                    .stroke(Stroke::new(1.0, theme::of(ui).border_strong))
                                    .corner_radius(CornerRadius::same(theme::RADIUS_SM)),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                merged = true;
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if danger_button(ui, "Delete Branch").clicked() {
                                        delete_requested = true;
                                    }
                                    ui.checkbox(
                                        &mut modals.branch_action.force_delete,
                                        RichText::new("Force (-D)").color(theme::of(ui).red_fg),
                                    );
                                },
                            );
                        });
                        ui.add_space(14.0);
                        hairline(ui);
                        ui.add_space(10.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ghost_button(
                                ui,
                                RichText::new("Close").color(theme::of(ui).text_secondary),
                            )
                            .clicked()
                            {
                                close_clicked = true;
                            }
                        });
                    }
                }
            });

        if created {
            let sp = modals.branch_action.start_point.trim().to_string();
            outcomes.push(ModalOutcome::CreateBranch {
                name: modals.branch_action.new_name.trim().to_string(),
                start_point: if sp.is_empty() { None } else { Some(sp) },
                checkout: modals.branch_action.checkout_after_create,
            });
            modals.branch_action.open = false;
        } else if renamed {
            outcomes.push(ModalOutcome::RenameBranch {
                old_name: modals.branch_action.target_branch.clone(),
                new_name: modals.branch_action.new_name.trim().to_string(),
            });
            modals.branch_action.open = false;
        } else if merged {
            outcomes.push(ModalOutcome::MergeBranch {
                source_branch: modals.branch_action.target_branch.clone(),
            });
            modals.branch_action.open = false;
        } else if delete_requested {
            outcomes.push(ModalOutcome::RequestDeleteBranch {
                branch: modals.branch_action.target_branch.clone(),
                force: modals.branch_action.force_delete,
            });
            modals.branch_action.open = false;
        } else if close_clicked || modal_resp.should_close() {
            modals.branch_action.open = false;
        }
    }

    // 11. Remote Editor Modal
    if modals.remote_editor.open {
        let mut close_clicked = false;
        let mut submitted = false;
        let title = if modals.remote_editor.is_edit {
            "Edit Remote URL"
        } else {
            "Add Remote"
        };
        let modal_resp = Modal::new(Id::unique("remote_editor_modal"))
            .backdrop_color(theme::palette(ctx).bg_scrim)
            .frame(modal_frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(clamped_width(ctx, 460.0));
                if modal_header(
                    ui,
                    title,
                    Some("Configure remote fetch/push URL for the focused repository"),
                    true,
                ) {
                    close_clicked = true;
                }

                let valid = !modals.remote_editor.name.trim().is_empty()
                    && !modals.remote_editor.url.trim().is_empty();
                let mut enter_pressed = false;

                egui::Grid::new("remote_editor_grid")
                    .num_columns(2)
                    .spacing([14.0, 8.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Name").color(theme::of(ui).text_secondary));
                        let name_resp = ui.add_enabled(
                            !modals.remote_editor.is_edit,
                            egui::TextEdit::singleline(&mut modals.remote_editor.name)
                                .hint_text("origin")
                                .desired_width(355.0),
                        );
                        if remote_opened && !modals.remote_editor.is_edit {
                            name_resp.request_focus();
                        }
                        if name_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            enter_pressed = true;
                        }
                        ui.end_row();

                        ui.label(RichText::new("URL").color(theme::of(ui).text_secondary));
                        let url_resp = ui.add(
                            egui::TextEdit::singleline(&mut modals.remote_editor.url)
                                .hint_text("https://github.com/org/repo.git")
                                .desired_width(355.0),
                        );
                        if remote_opened && modals.remote_editor.is_edit {
                            url_resp.request_focus();
                        }
                        if url_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            enter_pressed = true;
                        }
                        ui.end_row();
                    });

                ui.add_space(14.0);
                hairline(ui);
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if primary_button(ui, "Save Remote", valid).clicked()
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
            outcomes.push(ModalOutcome::SaveRemote {
                is_edit: modals.remote_editor.is_edit,
                name: modals.remote_editor.name.trim().to_string(),
                url: modals.remote_editor.url.trim().to_string(),
            });
            modals.remote_editor.open = false;
        } else if close_clicked || modal_resp.should_close() {
            modals.remote_editor.open = false;
        }
    }

    // 12. Create Tag Modal
    if modals.create_tag.open {
        let mut close_clicked = false;
        let mut submitted = false;
        let modal_resp = Modal::new(Id::unique("create_tag_modal"))
            .backdrop_color(theme::palette(ctx).bg_scrim)
            .frame(modal_frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(clamped_width(ctx, 460.0));
                if modal_header(
                    ui,
                    "Create Git Tag",
                    Some("Create a lightweight or annotated tag in the focused repository"),
                    true,
                ) {
                    close_clicked = true;
                }

                let valid = !modals.create_tag.name.trim().is_empty();
                let mut enter_pressed = false;

                egui::Grid::new("create_tag_grid")
                    .num_columns(2)
                    .spacing([14.0, 8.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Tag Name").color(theme::of(ui).text_secondary));
                        let name_resp = ui.add(
                            egui::TextEdit::singleline(&mut modals.create_tag.name)
                                .hint_text("v1.0.0")
                                .desired_width(330.0),
                        );
                        if tag_opened {
                            name_resp.request_focus();
                        }
                        if name_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            enter_pressed = true;
                        }
                        ui.end_row();

                        ui.label(RichText::new("Annotation").color(theme::of(ui).text_secondary));
                        let msg_resp = ui.add(
                            egui::TextEdit::singleline(&mut modals.create_tag.message)
                                .hint_text("optional (leave blank for lightweight tag)")
                                .desired_width(330.0),
                        );
                        if msg_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            enter_pressed = true;
                        }
                        ui.end_row();

                        ui.label(RichText::new("Target Ref").color(theme::of(ui).text_secondary));
                        let ref_resp = ui.add(
                            egui::TextEdit::singleline(&mut modals.create_tag.target_ref)
                                .hint_text("optional (defaults to HEAD)")
                                .desired_width(330.0),
                        );
                        if ref_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            enter_pressed = true;
                        }
                        ui.end_row();
                    });

                ui.add_space(14.0);
                hairline(ui);
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if primary_button(ui, "Create Tag", valid).clicked() || (enter_pressed && valid)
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
            let msg = modals.create_tag.message.trim().to_string();
            let target = modals.create_tag.target_ref.trim().to_string();
            outcomes.push(ModalOutcome::CreateTag {
                name: modals.create_tag.name.trim().to_string(),
                message: if msg.is_empty() { None } else { Some(msg) },
                target_ref: if target.is_empty() {
                    None
                } else {
                    Some(target)
                },
            });
            modals.create_tag = CreateTagModal::default();
        } else if close_clicked || modal_resp.should_close() {
            modals.create_tag.open = false;
        }
    }

    // 13. Generic Confirmation Modal
    if modals.confirm.open {
        let mut close_clicked = false;
        let mut confirmed = false;
        let modal_resp = Modal::new(Id::unique("generic_confirm_modal"))
            .backdrop_color(theme::palette(ctx).bg_scrim)
            .frame(modal_frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(clamped_width(ctx, 430.0));
                ui.horizontal(|ui| {
                    pill(ui, "Confirm", theme::of(ui).red_bg, theme::of(ui).red_fg);
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(&modals.confirm.title)
                            .size(15.0)
                            .strong()
                            .color(theme::of(ui).text_primary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ghost_button(
                            ui,
                            RichText::new("×")
                                .size(16.0)
                                .color(theme::of(ui).text_muted),
                        )
                        .on_hover_text("Cancel (Esc)")
                        .clicked()
                        {
                            close_clicked = true;
                        }
                    });
                });
                ui.add_space(10.0);
                hairline(ui);
                ui.add_space(12.0);

                ui.label(RichText::new(&modals.confirm.message).color(theme::of(ui).text_body));

                ui.add_space(16.0);
                hairline(ui);
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if danger_button(ui, "Proceed").clicked() {
                        confirmed = true;
                    }
                    ui.add_space(4.0);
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

        if confirmed {
            if let Some(act) = modals.confirm.pending_action.take() {
                outcomes.push(ModalOutcome::ConfirmedAction(act));
            }
            modals.confirm.open = false;
        } else if close_clicked || modal_resp.should_close() {
            modals.confirm.open = false;
            modals.confirm.pending_action = None;
        }
    }

    // 14. Unified Settings Modal
    if modals.settings.open {
        let mut close_clicked = false;
        let mut save_clicked = false;
        let mut preview_changed = false;
        let was_recording = modals.settings.draft.recording_shortcut.is_some();

        let modal_resp = Modal::new(Id::unique("settings_modal"))
            .backdrop_color(theme::palette(ctx).bg_scrim)
            .frame(modal_frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(clamped_width(ctx, 580.0));
                if modal_header(
                    ui,
                    "Settings",
                    Some("Appearance, zoom, default runner, external editor, commit templates & worktrees"),
                    true,
                ) {
                    close_clicked = true;
                }

                egui::ScrollArea::vertical()
                    .id_salt("settings_modal_scroll")
                    .max_height(clamped_scroll_height(ctx))
                    .show(ui, |ui| {
                        // Appearance & Zoom
                        section_header(ui, "APPEARANCE & ZOOM");
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Theme").color(theme::of(ui).text_secondary),
                            );
                            let mut mode = modals.settings.draft.theme_mode;
                            if segmented_control(
                                ui,
                                &mut mode,
                                &[
                                    (ThemeMode::ObsidianDark, "Obsidian Dark"),
                                    (ThemeMode::CrispLight, "Crisp Light"),
                                    (ThemeMode::HighContrast, "High Contrast"),
                                ],
                            ) {
                                modals.settings.draft.theme_mode = mode;
                                preview_changed = true;
                            }
                        });
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("UI Zoom").color(theme::of(ui).text_secondary),
                            );
                            let slider = ui.add(
                                egui::Slider::new(&mut modals.settings.draft.ui_zoom, 0.8..=1.6)
                                    .step_by(0.05)
                                    .custom_formatter(|v, _| format!("{:.0}%", v * 100.0)),
                            );
                            if slider.changed() {
                                preview_changed = true;
                            }
                            if ghost_button(
                                ui,
                                RichText::new("Reset 100%")
                                    .size(11.5)
                                    .color(theme::of(ui).text_secondary),
                            )
                            .clicked()
                            {
                                modals.settings.draft.ui_zoom = 1.0;
                                preview_changed = true;
                            }
                        });

                        ui.add_space(12.0);
                        hairline(ui);
                        ui.add_space(10.0);

                        // Runner Defaults & External Editor
                        section_header(ui, "RUNNER & EXTERNAL EDITOR");
                        ui.add_space(6.0);
                        egui::Grid::new("settings_runner_grid")
                            .num_columns(2)
                            .spacing([14.0, 8.0])
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new("Default Shell")
                                        .color(theme::of(ui).text_secondary),
                                );
                                ComboBox::from_id_salt("settings_shell_combo")
                                    .selected_text(modals.settings.draft.default_shell.label())
                                    .show_ui(ui, |ui| {
                                        for s in ShellMode::ALL {
                                            ui.selectable_value(
                                                &mut modals.settings.draft.default_shell,
                                                s,
                                                s.label(),
                                            );
                                        }
                                    });
                                ui.end_row();

                                ui.label(
                                    RichText::new("Max Concurrency")
                                        .color(theme::of(ui).text_secondary),
                                );
                                ui.add(
                                    egui::Slider::new(
                                        &mut modals.settings.draft.default_concurrency,
                                        1..=16,
                                    ),
                                );
                                ui.end_row();

                                ui.label(
                                    RichText::new("External Editor")
                                        .color(theme::of(ui).text_secondary),
                                );
                                ui.add(
                                    egui::TextEdit::singleline(
                                        &mut modals.settings.draft.external_editor,
                                    )
                                    .hint_text(r#"code --goto "{file}:{line}""#)
                                    .desired_width(370.0),
                                );
                                ui.end_row();

                                ui.label("");
                                ui.horizontal_wrapped(|ui| {
                                        for (lbl, cmd) in [
                                            ("VS Code", r#"code --goto "{file}:{line}""#),
                                            ("Cursor", r#"cursor --goto "{file}:{line}""#),
                                            ("Sublime", r#"subl "{file}:{line}""#),
                                            ("Notepad++", r#"notepad++ -n{line} "{file}""#),
                                        ] {
                                            if ghost_button(
                                                ui,
                                                RichText::new(lbl)
                                                    .size(11.0)
                                                    .color(theme::of(ui).accent),
                                            )
                                            .clicked()
                                            {
                                                modals.settings.draft.external_editor = cmd.into();
                                            }
                                        }
                                    });
                                ui.end_row();
                            });

                        ui.add_space(12.0);
                        hairline(ui);
                        ui.add_space(10.0);

                        // Commit Templates
                        section_header(ui, "COMMIT TEMPLATES");
                        ui.add_space(6.0);
                        let mut remove_idx: Option<usize> = None;
                        for (idx, tpl) in modals.settings.draft.commit_templates.iter().enumerate() {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ghost_button(
                                        ui,
                                        RichText::new("Remove")
                                            .size(11.0)
                                            .color(theme::of(ui).red_fg),
                                    )
                                    .clicked()
                                    {
                                        remove_idx = Some(idx);
                                    }
                                    ui.with_layout(
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            ui.label(
                                                RichText::new(&tpl.name)
                                                    .strong()
                                                    .size(12.0)
                                                    .color(theme::of(ui).text_primary),
                                            );
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&tpl.body)
                                                        .monospace()
                                                        .size(11.5)
                                                        .color(theme::of(ui).text_muted),
                                                )
                                                .truncate(),
                                            )
                                            .on_hover_text(&tpl.body);
                                        },
                                    );
                                },
                            );
                        }
                        if let Some(idx) = remove_idx {
                            modals.settings.draft.commit_templates.remove(idx);
                        }
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(
                                    &mut modals.settings.draft.new_template_name,
                                )
                                .hint_text("Template name")
                                .desired_width(150.0),
                            );
                            ui.add(
                                egui::TextEdit::singleline(
                                    &mut modals.settings.draft.new_template_body,
                                )
                                .hint_text("Commit text (e.g. refactor: )")
                                .desired_width(280.0),
                            );
                            let can_add = !modals.settings.draft.new_template_name.trim().is_empty()
                                && !modals.settings.draft.new_template_body.trim().is_empty();
                            if primary_button(ui, "Add", can_add).clicked() {
                                let name = modals.settings.draft.new_template_name.trim().to_string();
                                let body = modals.settings.draft.new_template_body.clone();
                                modals.settings.draft.commit_templates.push(CommitTemplate {
                                    id: format!(
                                        "tpl-{}",
                                        chrono::Utc::now().timestamp_millis()
                                    ),
                                    name,
                                    body,
                                });
                                modals.settings.draft.new_template_name.clear();
                                modals.settings.draft.new_template_body.clear();
                            }
                        });

                        ui.add_space(12.0);
                        hairline(ui);
                        ui.add_space(10.0);

                        // Default Worktree Copy Patterns
                        section_header(ui, "DEFAULT WORKTREE SEEDING PATTERNS");
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(
                                "Relative ignored files copied into new worktrees (one per line; symlinks & build dirs are always skipped).",
                            )
                            .size(11.5)
                            .color(theme::of(ui).text_muted),
                        );
                        ui.add_space(4.0);
                        ui.add(
                            egui::TextEdit::multiline(
                                &mut modals.settings.draft.default_worktree_patterns_text,
                            )
                            .desired_rows(3)
                            .desired_width(f32::INFINITY)
                            .font(egui::TextStyle::Monospace),
                        );

                        ui.add_space(12.0);
                        hairline(ui);
                        ui.add_space(10.0);

                        // Diff & Signatures
                        section_header(ui, "DIFF & COMMIT SIGNATURES");
                        ui.add_space(6.0);
                        ui.checkbox(
                            &mut modals.settings.draft.diff_syntax_highlighting,
                            "Enable syntax highlighting in Diff, Blame, Stash & History viewers",
                        );
                        ui.checkbox(
                            &mut modals.settings.draft.verify_signatures_batch,
                            "Batch-verify commit signatures in History list (opt-in)",
                        );
                        ui.label(
                            RichText::new(
                                "Note: On Windows, GPG verification can add ~80–150ms per commit. Lazy on-select verification is always enabled.",
                            )
                            .size(11.0)
                            .color(theme::of(ui).text_muted),
                        );

                        ui.add_space(12.0);
                        hairline(ui);
                        ui.add_space(10.0);

                        // Per-Repo Worktree Post-Create Setup Hook
                        section_header(ui, "WORKTREE POST-CREATE SETUP HOOK (CURRENT REPO)");
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.checkbox(
                                &mut modals.settings.draft.worktree_setup_hook_enabled,
                                "Enable hook after creating worktrees",
                            );
                            ComboBox::from_id_salt("settings_wt_hook_shell")
                                .selected_text(
                                    modals.settings.draft.worktree_setup_hook_shell.label(),
                                )
                                .width(115.0)
                                .show_ui(ui, |ui| {
                                    for sh in [
                                        ShellMode::PowerShell,
                                        ShellMode::Cmd,
                                        ShellMode::GitBash,
                                        ShellMode::DirectGit,
                                    ] {
                                        ui.selectable_value(
                                            &mut modals.settings.draft.worktree_setup_hook_shell,
                                            sh,
                                            sh.label(),
                                        );
                                    }
                                });
                        });
                        ui.add_space(4.0);
                        ui.add(
                            egui::TextEdit::singleline(
                                &mut modals.settings.draft.worktree_setup_hook_command,
                            )
                            .hint_text("e.g. npm ci  or  cargo fetch  (env: SUBFLOW_WORKTREE_PATH, SUBFLOW_MAIN_REPO_PATH, SUBFLOW_BRANCH)")
                            .desired_width(f32::INFINITY)
                            .font(egui::TextStyle::Monospace),
                        );

                        ui.add_space(12.0);
                        hairline(ui);
                        ui.add_space(10.0);

                        // Keyboard Shortcuts Recorder
                        ui.horizontal(|ui| {
                            section_header(ui, "KEYBOARD SHORTCUTS");
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ghost_button(
                                        ui,
                                        RichText::new("Reset Defaults")
                                            .size(11.0)
                                            .color(theme::of(ui).amber_fg),
                                    )
                                    .clicked()
                                    {
                                        modals.settings.draft.keybindings = default_keybindings();
                                        modals.settings.draft.recording_shortcut = None;
                                    }
                                },
                            );
                        });
                        ui.add_space(4.0);

                        // Capture key press if currently recording a shortcut
                        if let Some(target_action) = modals.settings.draft.recording_shortcut {
                            let mut captured: Option<Option<KeyChord>> = None;
                            ui.ctx().input(|i| {
                                for ev in &i.events {
                                    if let Event::Key {
                                        key,
                                        pressed: true,
                                        modifiers,
                                        ..
                                    } = ev
                                    {
                                        if *key == Key::Escape {
                                            captured = Some(None);
                                            break;
                                        }
                                        let key_name = egui_key_to_config_name(*key);
                                        captured = Some(Some(KeyChord {
                                            ctrl: modifiers.ctrl || modifiers.command,
                                            alt: modifiers.alt,
                                            shift: modifiers.shift,
                                            key: key_name,
                                        }));
                                        break;
                                    }
                                }
                            });
                            if let Some(maybe_chord) = captured {
                                if let Some(chord) = maybe_chord {
                                    modals.settings.draft.keybindings.insert(target_action, chord);
                                }
                                modals.settings.draft.recording_shortcut = None;
                            }
                        }

                        // Live conflict warning
                        let conflicts =
                            find_keybinding_conflicts(&modals.settings.draft.keybindings);
                        if !conflicts.is_empty() {
                            Frame::new()
                                .fill(theme::of(ui).amber_bg)
                                .stroke(Stroke::new(1.0, theme::of(ui).amber_fg))
                                .corner_radius(CornerRadius::same(theme::RADIUS_SM))
                                .inner_margin(Margin::symmetric(8, 5))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width().max(0.0));
                                    for (a, b, chord) in &conflicts {
                                        ui.label(
                                            RichText::new(format!(
                                                "Conflict on {}: {} vs {}",
                                                chord.display(),
                                                a.label(),
                                                b.label()
                                            ))
                                            .size(11.0)
                                            .color(theme::of(ui).amber_fg),
                                        );
                                    }
                                });
                            ui.add_space(6.0);
                        }

                        for action in ShortcutAction::ALL {
                            let is_rec =
                                modals.settings.draft.recording_shortcut == Some(action);
                            let is_bound =
                                modals.settings.draft.keybindings.contains_key(&action);
                            let chord_text = if is_rec {
                                "Press new key combo (Esc cancels)...".to_string()
                            } else {
                                modals
                                    .settings
                                    .draft
                                    .keybindings
                                    .get(&action)
                                    .map(|c| c.display())
                                    .unwrap_or_else(|| "Unbound".to_string())
                            };
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(action.label())
                                        .size(12.0)
                                        .color(theme::of(ui).text_body),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let unbind_resp = ui
                                            .add_enabled(
                                                is_bound,
                                                egui::Button::new(
                                                    RichText::new("×").size(11.5).color(
                                                        if is_bound {
                                                            theme::of(ui).text_muted
                                                        } else {
                                                            theme::of(ui).border_strong
                                                        },
                                                    ),
                                                )
                                                .fill(Color32::TRANSPARENT)
                                                .stroke(Stroke::NONE)
                                                .min_size(vec2(20.0, 20.0)),
                                            )
                                            .on_hover_text("Unbind shortcut")
                                            .on_disabled_hover_text("Shortcut is already unbound");
                                        if is_bound {
                                            let unbind_resp =
                                                unbind_resp.on_hover_cursor(CursorIcon::PointingHand);
                                            if unbind_resp.clicked() {
                                                modals.settings.draft.keybindings.remove(&action);
                                                if is_rec {
                                                    modals.settings.draft.recording_shortcut = None;
                                                }
                                            }
                                        }

                                        let btn_fill = if is_rec {
                                            theme::of(ui).accent_bg
                                        } else {
                                            theme::of(ui).bg_elevated
                                        };
                                        let btn_fg = if is_rec {
                                            theme::of(ui).accent
                                        } else {
                                            theme::of(ui).text_primary
                                        };
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new(&chord_text)
                                                        .size(11.0)
                                                        .monospace()
                                                        .color(btn_fg),
                                                )
                                                .fill(btn_fill)
                                                .stroke(Stroke::new(
                                                    1.0,
                                                    if is_rec {
                                                        theme::of(ui).accent
                                                    } else {
                                                        theme::of(ui).border_subtle
                                                    },
                                                ))
                                                .corner_radius(CornerRadius::same(
                                                    theme::RADIUS_SM,
                                                )),
                                            )
                                            .on_hover_cursor(CursorIcon::PointingHand)
                                            .clicked()
                                        {
                                            modals.settings.draft.recording_shortcut =
                                                if is_rec { None } else { Some(action) };
                                        }
                                    },
                                );
                            });
                            ui.add_space(2.0);
                        }
                    });

                ui.add_space(12.0);
                hairline(ui);
                ui.add_space(10.0);
                let has_shortcut_conflicts =
                    !find_keybinding_conflicts(&modals.settings.draft.keybindings).is_empty();
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if primary_button(ui, "Save Settings", !has_shortcut_conflicts)
                        .on_disabled_hover_text(
                            "Resolve conflicting keyboard shortcuts before saving settings",
                        )
                        .clicked()
                    {
                        save_clicked = true;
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

        if preview_changed {
            outcomes.push(ModalOutcome::PreviewTheme {
                mode: modals.settings.draft.theme_mode,
                zoom: modals.settings.draft.ui_zoom,
            });
        }
        if save_clicked {
            outcomes.push(ModalOutcome::SaveSettings(modals.settings.draft.clone()));
            modals.settings.open = false;
        } else if close_clicked || (modal_resp.should_close() && !was_recording) {
            // Restore original theme & zoom if the user cancelled after live previewing
            if modals.settings.draft.theme_mode != modals.settings.draft.original_theme_mode
                || (modals.settings.draft.ui_zoom - modals.settings.draft.original_ui_zoom).abs()
                    > 0.001
            {
                outcomes.push(ModalOutcome::PreviewTheme {
                    mode: modals.settings.draft.original_theme_mode,
                    zoom: modals.settings.draft.original_ui_zoom,
                });
            }
            modals.settings.open = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_modals_state_any_open_all_14_modals() {
        let mut m = ModalsState::default();
        assert!(!m.any_open());

        let setters: [fn(&mut ModalsState, bool); 14] = [
            |s, v| s.add_submodule.open = v,
            |s, v| s.deinit_submodule.open = v,
            |s, v| s.edit_submodule_config.open = v,
            |s, v| s.move_submodule.open = v,
            |s, v| s.remove_submodule.open = v,
            |s, v| s.preset_editor.open = v,
            |s, v| s.fleet_branch.open = v,
            |s, v| s.workflow_editor.open = v,
            |s, v| s.branch_action.open = v,
            |s, v| s.remote_editor.open = v,
            |s, v| s.create_tag.open = v,
            |s, v| s.save_group.open = v,
            |s, v| s.confirm.open = v,
            |s, v| s.settings.open = v,
        ];

        for set in setters {
            set(&mut m, true);
            assert!(m.any_open());
            set(&mut m, false);
            assert!(!m.any_open());
        }
    }

    #[test]
    fn test_modals_state_close_all_resets_fields() {
        let mut m = ModalsState::default();
        m.add_submodule.open = true;
        m.add_submodule.url = "https://example.com/lib.git".into();
        m.add_submodule.path = "libs/lib".into();
        m.add_submodule.branch = "main".into();
        m.deinit_submodule.open = true;
        m.edit_submodule_config.open = true;
        m.move_submodule.open = true;
        m.remove_submodule.open = true;
        m.preset_editor.open = true;
        m.fleet_branch.open = true;
        m.fleet_branch.mode = FleetBranchMode::DeleteLocal;
        m.fleet_branch.branch = "feature/old".into();
        m.workflow_editor.open = true;
        m.branch_action.open = true;
        m.remote_editor.open = true;
        m.create_tag.open = true;
        m.save_group.open = true;
        m.confirm.open = true;
        m.confirm.pending_action = Some(UiAction::RefreshRepo);

        assert!(m.any_open());
        m.close_all();

        assert!(!m.any_open());
        assert!(m.add_submodule.url.is_empty());
        assert!(m.add_submodule.path.is_empty());
        assert!(m.fleet_branch.branch.is_empty());
        assert_eq!(m.fleet_branch.mode, FleetBranchMode::CreateAndSwitch);
        assert!(m.confirm.pending_action.is_none());
    }

    #[test]
    fn test_empty_workflow_draft_defaults() {
        let wf = empty_workflow_draft();
        assert!(wf.id.starts_with("wf-custom-"));
        assert!(!wf.builtin);
        assert!(wf.name.is_empty());
        assert_eq!(wf.steps.len(), 1);
        assert_eq!(wf.steps[0].name, "Step 1");
        assert_eq!(wf.steps[0].shell, ShellMode::DirectGit);
        assert_eq!(wf.steps[0].condition, StepCondition::Always);
        assert!(wf.steps[0].parallel);
        assert!(!wf.steps[0].continue_on_step_failure);
    }
}
