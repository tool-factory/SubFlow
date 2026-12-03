use crate::git::large_repo::{GitLfsInfo, PartialCloneInfo, SparseCheckoutStatus};
use crate::git::repo_ops::{PullStrategy, RemoteInfo, TagInfo};
use crate::git::security::HooksInventory;
use crate::git::{InitState, RepoSnapshot, SubmoduleNode};
use crate::ui::{
    FocusTarget, UiAction, card_frame, copy_icon_button, danger_button, dropdown_menu_button,
    empty_state, ghost_button, hairline, pill, primary_button, section_header, theme,
};
use egui::{
    Color32, ComboBox, CornerRadius, CursorIcon, Frame, Margin, RichText, ScrollArea, Stroke, Ui,
};
use std::collections::BTreeSet;
use std::path::Path;

#[derive(Debug, Default, Clone)]
pub struct DetailsExtrasState {
    pub hooks: Option<HooksInventory>,
    pub sparse: Option<SparseCheckoutStatus>,
    pub tree_dirs: Vec<String>,
    pub selected_sparse_dirs: BTreeSet<String>,
    pub partial_clone: Option<PartialCloneInfo>,
    pub lfs: Option<GitLfsInfo>,
    pub loading: bool,
    pub loaded: bool,
}

impl DetailsExtrasState {
    pub fn reset(&mut self) {
        self.hooks = None;
        self.sparse = None;
        self.tree_dirs.clear();
        self.selected_sparse_dirs.clear();
        self.partial_clone = None;
        self.lfs = None;
        self.loading = false;
        self.loaded = false;
    }
}

fn secondary_button(ui: &mut Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(
            RichText::new(label)
                .size(12.0)
                .color(theme::of(ui).text_primary),
        )
        .fill(theme::of(ui).bg_sidebar)
        .stroke(Stroke::new(1.0, theme::of(ui).border_strong))
        .corner_radius(CornerRadius::same(theme::RADIUS_SM)),
    )
    .on_hover_cursor(CursorIcon::PointingHand)
}

fn copyable_mono_value(
    ui: &mut Ui,
    display_text: &str,
    copy_value: &str,
    tooltip: &str,
    toast_label: &str,
    actions: &mut Vec<UiAction>,
) {
    ui.horizontal(|ui| {
        let max_w = (ui.available_width() - 52.0).max(120.0);
        ui.allocate_ui_with_layout(
            egui::vec2(max_w, 18.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(display_text)
                            .monospace()
                            .size(12.0)
                            .color(theme::of(ui).text_body),
                    )
                    .truncate(),
                )
                .on_hover_text(copy_value);
            },
        );
        if copy_icon_button(ui, tooltip).clicked() {
            ui.ctx().copy_text(copy_value.to_string());
            actions.push(UiAction::Notify {
                message: format!("Copied {toast_label} to clipboard."),
                is_error: false,
            });
        }
    });
}

#[allow(clippy::too_many_arguments)]
pub fn show_details_panel(
    ui: &mut Ui,
    snap: &RepoSnapshot,
    focus: &FocusTarget,
    branches: &[String],
    remotes: &[RemoteInfo],
    tags: &[TagInfo],
    extras: &mut DetailsExtrasState,
    actions: &mut Vec<UiAction>,
) {
    ScrollArea::vertical()
        .id_salt("details_tab_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| match focus {
            FocusTarget::Root => {
                show_root_overview(ui, snap, actions);
                ui.add_space(10.0);
                show_focused_repo_controls(ui, &snap.root_path, branches, remotes, tags, actions);
                ui.add_space(10.0);
                show_hooks_and_large_repo_cards(ui, extras, actions);
            }
            FocusTarget::Submodule(id) => {
                let Some(node) = snap.find_submodule(id) else {
                    empty_state(
                        ui,
                        "Submodule not found",
                        "This submodule may have been removed or relocated.",
                        None,
                    );
                    return;
                };
                show_submodule_info(ui, node, branches, actions);
                if node.state != InitState::Uninitialized {
                    ui.add_space(10.0);
                    show_focused_repo_controls(
                        ui,
                        &node.abs_path,
                        branches,
                        remotes,
                        tags,
                        actions,
                    );
                    ui.add_space(10.0);
                    show_hooks_and_large_repo_cards(ui, extras, actions);
                }
            }
        });
}

fn show_root_overview(ui: &mut Ui, snap: &RepoSnapshot, actions: &mut Vec<UiAction>) {
    card_frame(ui)
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(&snap.repo_name)
                        .size(16.0)
                        .strong()
                        .color(theme::of(ui).text_primary),
                );
                pill(
                    ui,
                    "Root Repository",
                    theme::of(ui).accent_bg,
                    theme::of(ui).accent,
                );
            });
            ui.add_space(12.0);

            let path_str = snap.root_path.display().to_string();
            let head_display = format!(
                "{}  {}",
                crate::git::short_sha(&snap.head_sha),
                snap.head_subject
            );

            egui::Grid::new("root_info_grid")
                .num_columns(2)
                .spacing([22.0, 10.0])
                .show(ui, |ui| {
                    ui.label(RichText::new("Path").color(theme::of(ui).text_muted));
                    copyable_mono_value(
                        ui,
                        &path_str,
                        &path_str,
                        "Copy repository path",
                        "repository path",
                        actions,
                    );
                    ui.end_row();

                    ui.label(RichText::new("Branch").color(theme::of(ui).text_muted));
                    ui.label(
                        RichText::new(snap.branch.display())
                            .monospace()
                            .color(theme::of(ui).text_primary),
                    );
                    ui.end_row();

                    ui.label(RichText::new("HEAD").color(theme::of(ui).text_muted));
                    copyable_mono_value(
                        ui,
                        &head_display,
                        &snap.head_sha,
                        "Copy full HEAD SHA",
                        "HEAD SHA",
                        actions,
                    );
                    ui.end_row();

                    ui.label(RichText::new("Summary").color(theme::of(ui).text_muted));
                    ui.label(
                        RichText::new(format!(
                            "{} submodules · {} dirty · {} drifted",
                            snap.flat_submodules.len(),
                            snap.dirty_count(),
                            snap.drifted_count()
                        ))
                        .color(theme::of(ui).text_secondary),
                    );
                    ui.end_row();
                });

            ui.add_space(14.0);
            hairline(ui);
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if secondary_button(ui, "Open in Explorer").clicked() {
                    actions.push(UiAction::OpenInExplorer(snap.root_path.clone()));
                }
                if secondary_button(ui, "Open in Terminal").clicked() {
                    actions.push(UiAction::OpenInTerminal(snap.root_path.clone()));
                }
            });
        });
}

fn show_submodule_info(
    ui: &mut Ui,
    node: &SubmoduleNode,
    branches: &[String],
    actions: &mut Vec<UiAction>,
) {
    card_frame(ui)
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(&node.id)
                        .size(16.0)
                        .strong()
                        .monospace()
                        .color(theme::of(ui).text_primary),
                );
                let (bg, fg) = match node.state {
                    InitState::Clean => (theme::of(ui).green_bg, theme::of(ui).green_fg),
                    InitState::PointerDrift => (theme::of(ui).violet_bg, theme::of(ui).violet_fg),
                    InitState::Uninitialized => (theme::of(ui).bg_hover, theme::of(ui).text_muted),
                    InitState::MergeConflict => (theme::of(ui).red_bg, theme::of(ui).red_fg),
                };
                pill(ui, node.state.label(), bg, fg);
            });

            ui.add_space(12.0);

            let abs_path_str = node.abs_path.display().to_string();

            egui::Grid::new("sm_info_grid")
                .num_columns(2)
                .spacing([22.0, 10.0])
                .show(ui, |ui| {
                    ui.label(RichText::new("Name").color(theme::of(ui).text_muted));
                    ui.label(
                        RichText::new(&node.name)
                            .monospace()
                            .color(theme::of(ui).text_body),
                    );
                    ui.end_row();

                    ui.label(RichText::new("Path").color(theme::of(ui).text_muted));
                    copyable_mono_value(
                        ui,
                        &abs_path_str,
                        &abs_path_str,
                        "Copy submodule path",
                        "submodule path",
                        actions,
                    );
                    ui.end_row();

                    ui.label(RichText::new("Remote URL").color(theme::of(ui).text_muted));
                    if node.url.is_empty() {
                        ui.label(
                            RichText::new("—")
                                .monospace()
                                .color(theme::of(ui).text_muted),
                        );
                    } else {
                        copyable_mono_value(
                            ui,
                            &node.url,
                            &node.url,
                            "Copy remote URL",
                            "remote URL",
                            actions,
                        );
                    }
                    ui.end_row();

                    ui.label(RichText::new("Tracked Branch").color(theme::of(ui).text_muted));
                    ui.label(
                        RichText::new(
                            node.tracked_branch
                                .as_deref()
                                .unwrap_or("— (pinned commit)"),
                        )
                        .monospace()
                        .color(theme::of(ui).text_body),
                    );
                    ui.end_row();

                    ui.label(RichText::new("Parent Gitlink").color(theme::of(ui).text_muted));
                    if node.recorded_sha.is_empty() {
                        ui.label(
                            RichText::new("—")
                                .monospace()
                                .color(theme::of(ui).text_muted),
                        );
                    } else {
                        copyable_mono_value(
                            ui,
                            node.short_recorded_sha(),
                            &node.recorded_sha,
                            "Copy full recorded gitlink SHA",
                            "parent gitlink SHA",
                            actions,
                        );
                    }
                    ui.end_row();

                    ui.label(RichText::new("Checked-out HEAD").color(theme::of(ui).text_muted));
                    match (&node.head_sha, &node.head_subject) {
                        (Some(h), Some(s)) => {
                            let disp = format!("{}  {s}", crate::git::short_sha(h));
                            copyable_mono_value(
                                ui,
                                &disp,
                                h,
                                "Copy full HEAD SHA",
                                "HEAD SHA",
                                actions,
                            );
                        }
                        (Some(h), None) => {
                            copyable_mono_value(
                                ui,
                                crate::git::short_sha(h),
                                h,
                                "Copy full HEAD SHA",
                                "HEAD SHA",
                                actions,
                            );
                        }
                        _ => {
                            ui.label(
                                RichText::new("(uninitialized)")
                                    .monospace()
                                    .color(theme::of(ui).text_muted),
                            );
                        }
                    }
                    ui.end_row();

                    ui.label(RichText::new("Branch").color(theme::of(ui).text_muted));
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(node.branch.display())
                                .monospace()
                                .color(theme::of(ui).text_primary),
                        );
                        if !branches.is_empty() {
                            ComboBox::from_id_salt("info_checkout_branch")
                                .selected_text(
                                    RichText::new("Switch...").color(theme::of(ui).text_secondary),
                                )
                                .show_ui(ui, |ui| {
                                    for b in branches {
                                        if ui.selectable_label(false, b).clicked() {
                                            actions.push(UiAction::CheckoutBranch {
                                                repo_path: node.abs_path.clone(),
                                                branch: b.clone(),
                                            });
                                        }
                                    }
                                });
                        }
                    });
                    ui.end_row();
                });

            ui.add_space(14.0);
            hairline(ui);
            ui.add_space(12.0);

            ui.horizontal_wrapped(|ui| {
                if primary_button(ui, "Update (--init)", true).clicked() {
                    actions.push(UiAction::UpdateSingleSubmodule {
                        id: node.id.clone(),
                        init: true,
                        remote: false,
                    });
                }
                if secondary_button(ui, "Update (--remote)").clicked() {
                    actions.push(UiAction::UpdateSingleSubmodule {
                        id: node.id.clone(),
                        init: true,
                        remote: true,
                    });
                }
                if secondary_button(ui, "Sync URL").clicked() {
                    actions.push(UiAction::SyncSingleSubmodule(node.id.clone()));
                }
                if secondary_button(ui, "Edit Config...").clicked() {
                    actions.push(UiAction::OpenEditSubmoduleConfigModal {
                        id: node.id.clone(),
                        url: node.url.clone(),
                        tracked_branch: node.tracked_branch.clone(),
                    });
                }
                if secondary_button(ui, "Move...").clicked() {
                    actions.push(UiAction::OpenMoveSubmoduleModal {
                        id: node.id.clone(),
                    });
                }
                if node.state != InitState::Uninitialized
                    && secondary_button(ui, "Deinit...").clicked()
                {
                    actions.push(UiAction::OpenDeinitSubmoduleModal {
                        id: node.id.clone(),
                    });
                }
                if ghost_button(
                    ui,
                    RichText::new("Explorer").color(theme::of(ui).text_secondary),
                )
                .clicked()
                {
                    actions.push(UiAction::OpenInExplorer(node.abs_path.clone()));
                }
                if ghost_button(
                    ui,
                    RichText::new("Terminal").color(theme::of(ui).text_secondary),
                )
                .clicked()
                {
                    actions.push(UiAction::OpenInTerminal(node.abs_path.clone()));
                }
            });

            if node.parent_id.is_none() {
                ui.add_space(12.0);
                hairline(ui);
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Danger zone · deinitialize and remove from .gitmodules")
                            .size(11.5)
                            .color(theme::of(ui).text_muted),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if danger_button(ui, "Remove Submodule").clicked() {
                            actions.push(UiAction::OpenRemoveSubmoduleModal {
                                id: node.id.clone(),
                                name: node.name.clone(),
                            });
                        }
                    });
                });
            }
        });
}

fn show_focused_repo_controls(
    ui: &mut Ui,
    repo_path: &Path,
    branches: &[String],
    remotes: &[RemoteInfo],
    tags: &[TagInfo],
    actions: &mut Vec<UiAction>,
) {
    // 1. Sync & Branches Card
    card_frame(ui).show(ui, |ui| {
        ui.horizontal(|ui| {
            section_header(ui, "SYNC & BRANCHES");
            if !branches.is_empty() {
                pill(
                    ui,
                    &branches.len().to_string(),
                    theme::of(ui).bg_sidebar,
                    theme::of(ui).text_muted,
                );
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ghost_button(
                    ui,
                    RichText::new("Branches & Worktrees →")
                        .size(11.5)
                        .color(theme::of(ui).accent),
                )
                .on_hover_text("Open full Branches & Worktrees workspace (Ctrl+7)")
                .clicked()
                {
                    actions.push(UiAction::SwitchTab(crate::ui::WorkspaceTab::Branches));
                }
            });
        });
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            if secondary_button(ui, "Fetch").clicked() {
                actions.push(UiAction::FocusedFetch);
            }
            dropdown_menu_button(ui, "Pull", theme::of(ui).text_primary, 12.5, false, |ui| {
                for strat in [
                    PullStrategy::FastForwardOnly,
                    PullStrategy::Rebase,
                    PullStrategy::Merge,
                ] {
                    if ui.button(strat.label()).clicked() {
                        actions.push(UiAction::FocusedPull(strat));
                        ui.close();
                    }
                }
            });
            if primary_button(ui, "Push", true).clicked() {
                actions.push(UiAction::FocusedPush {
                    force_with_lease: false,
                });
            }
            if ghost_button(
                ui,
                RichText::new("Force Push")
                    .size(12.0)
                    .color(theme::of(ui).amber_fg),
            )
            .on_hover_text("git push --force-with-lease (requires confirmation)")
            .clicked()
            {
                actions.push(UiAction::RequestFocusedForcePush);
            }

            ui.separator();

            if !branches.is_empty() {
                ComboBox::from_id_salt("focused_switch_branch_combo")
                    .selected_text(
                        RichText::new("Switch branch...").color(theme::of(ui).text_secondary),
                    )
                    .show_ui(ui, |ui| {
                        for b in branches {
                            if ui.selectable_label(false, b).clicked() {
                                actions.push(UiAction::CheckoutBranch {
                                    repo_path: repo_path.to_path_buf(),
                                    branch: b.clone(),
                                });
                            }
                        }
                    });
            }
            if secondary_button(ui, "+ New Branch").clicked() {
                actions.push(UiAction::OpenCreateBranchModal);
            }
            if !branches.is_empty() {
                dropdown_menu_button(
                    ui,
                    "Manage Branch",
                    theme::of(ui).text_primary,
                    12.5,
                    false,
                    |ui| {
                        for b in branches {
                            if ui.button(b).clicked() {
                                actions.push(UiAction::OpenManageBranchModal { branch: b.clone() });
                                ui.close();
                            }
                        }
                    },
                );
            }
        });
    });

    ui.add_space(10.0);

    // 2. Remotes Card
    card_frame(ui).show(ui, |ui| {
        ui.horizontal(|ui| {
            section_header(ui, "REMOTES");
            pill(
                ui,
                &remotes.len().to_string(),
                theme::of(ui).bg_sidebar,
                theme::of(ui).text_muted,
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ghost_button(
                    ui,
                    RichText::new("+ Add Remote")
                        .size(11.5)
                        .color(theme::of(ui).accent),
                )
                .clicked()
                {
                    actions.push(UiAction::OpenRemoteModal(None));
                }
            });
        });
        ui.add_space(6.0);
        if remotes.is_empty() {
            ui.label(
                RichText::new("No remotes configured")
                    .size(12.0)
                    .color(theme::of(ui).text_muted),
            );
        } else {
            for r in remotes {
                let mut prepared = Frame::new()
                    .fill(Color32::TRANSPARENT)
                    .corner_radius(CornerRadius::same(theme::RADIUS_SM))
                    .inner_margin(Margin::symmetric(6, 4))
                    .begin(ui);
                {
                    let ui = &mut prepared.content_ui;
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(&r.name)
                                .strong()
                                .monospace()
                                .color(theme::of(ui).accent),
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new(&r.fetch_url)
                                    .size(12.0)
                                    .monospace()
                                    .color(theme::of(ui).text_body),
                            )
                            .truncate(),
                        )
                        .on_hover_text(&r.fetch_url);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ghost_button(
                                ui,
                                RichText::new("Remove")
                                    .size(11.0)
                                    .color(theme::of(ui).red_fg),
                            )
                            .clicked()
                            {
                                actions.push(UiAction::RequestRemoveRemote(r.name.clone()));
                            }
                            if ghost_button(
                                ui,
                                RichText::new("Edit")
                                    .size(11.0)
                                    .color(theme::of(ui).text_secondary),
                            )
                            .clicked()
                            {
                                actions.push(UiAction::OpenRemoteModal(Some(r.clone())));
                            }
                            if copy_icon_button(ui, "Copy remote URL").clicked() {
                                ui.ctx().copy_text(r.fetch_url.clone());
                                actions.push(UiAction::Notify {
                                    message: format!(
                                        "Copied remote '{}' URL to clipboard.",
                                        r.name
                                    ),
                                    is_error: false,
                                });
                            }
                        });
                    });
                }
                let rect = prepared.frame.widget_rect(prepared.content_ui.min_rect());
                if ui.rect_contains_pointer(rect) {
                    prepared.frame.fill = theme::of(ui).bg_hover;
                }
                prepared.end(ui);
            }
        }
    });

    ui.add_space(10.0);

    // 3. Tags Card
    let default_remote = remotes
        .iter()
        .find(|r| r.name == "origin")
        .or_else(|| remotes.first())
        .map(|r| r.name.clone());

    card_frame(ui).show(ui, |ui| {
        ui.horizontal(|ui| {
            section_header(ui, "TAGS");
            pill(
                ui,
                &tags.len().to_string(),
                theme::of(ui).bg_sidebar,
                theme::of(ui).text_muted,
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ghost_button(
                    ui,
                    RichText::new("+ New Tag")
                        .size(11.5)
                        .color(theme::of(ui).accent),
                )
                .clicked()
                {
                    actions.push(UiAction::OpenCreateTagModal);
                }
            });
        });
        ui.add_space(6.0);
        if tags.is_empty() {
            ui.label(
                RichText::new("No tags yet")
                    .size(12.0)
                    .color(theme::of(ui).text_muted),
            );
        } else {
            for t in tags.iter().take(20) {
                let mut prepared = Frame::new()
                    .fill(Color32::TRANSPARENT)
                    .corner_radius(CornerRadius::same(theme::RADIUS_SM))
                    .inner_margin(Margin::symmetric(6, 4))
                    .begin(ui);
                {
                    let ui = &mut prepared.content_ui;
                    ui.horizontal(|ui| {
                        pill(
                            ui,
                            &t.name,
                            theme::of(ui).violet_bg,
                            theme::of(ui).violet_fg,
                        );
                        ui.label(
                            RichText::new(&t.short_sha)
                                .size(11.5)
                                .monospace()
                                .color(theme::of(ui).text_muted),
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new(&t.subject)
                                    .size(12.0)
                                    .color(theme::of(ui).text_body),
                            )
                            .truncate(),
                        )
                        .on_hover_text(&t.subject);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ghost_button(
                                ui,
                                RichText::new("Delete")
                                    .size(11.0)
                                    .color(theme::of(ui).red_fg),
                            )
                            .clicked()
                            {
                                actions.push(UiAction::RequestDeleteTag(t.name.clone()));
                            }
                            if let Some(rem) = &default_remote
                                && ghost_button(
                                    ui,
                                    RichText::new("Push").size(11.0).color(theme::of(ui).accent),
                                )
                                .clicked()
                            {
                                actions.push(UiAction::PushTag {
                                    remote: rem.clone(),
                                    name: t.name.clone(),
                                });
                            }
                        });
                    });
                }
                let rect = prepared.frame.widget_rect(prepared.content_ui.min_rect());
                if ui.rect_contains_pointer(rect) {
                    prepared.frame.fill = theme::of(ui).bg_hover;
                }
                prepared.end(ui);
            }
            if tags.len() > 20 {
                ui.add_space(6.0);
                ui.label(
                    RichText::new(format!("… and {} more tag(s)", tags.len() - 20))
                        .size(11.5)
                        .color(theme::of(ui).text_muted),
                );
            }
        }
    });
}

fn show_hooks_and_large_repo_cards(
    ui: &mut Ui,
    extras: &mut DetailsExtrasState,
    actions: &mut Vec<UiAction>,
) {
    let p = theme::of(ui);

    // 1. Collapsible Git Hooks Inspector Card
    card_frame(ui).show(ui, |ui| {
        ui.set_width((ui.available_width() - 4.0).max(0.0));
        ui.horizontal(|ui| {
            section_header(ui, "GIT HOOKS INSPECTOR");
            if extras.loading {
                ui.spinner();
            }
            if let Some(inv) = &extras.hooks {
                if inv.is_repo_tracked {
                    pill(ui, "Repo-Tracked (Read-Only)", p.amber_bg, p.amber_fg);
                } else {
                    pill(ui, "Local .git/hooks", p.bg_sidebar, p.text_secondary);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ghost_button(ui, RichText::new("Refresh").size(11.5).color(p.accent)).clicked() {
                    actions.push(UiAction::RefreshDetailsExtras);
                }
            });
        });

        egui::CollapsingHeader::new(
            RichText::new("Inspect configured hooks & toggle local hooks")
                .size(12.0)
                .color(p.text_secondary),
        )
        .id_salt("details_git_hooks_collapse")
        .default_open(true)
        .show(ui, |ui| {
            let Some(inv) = &extras.hooks else {
                ui.label(
                    RichText::new("Click Refresh to inspect Git hooks for this target.")
                        .size(11.5)
                        .color(p.text_muted),
                );
                return;
            };
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!("Hooks Dir: {}", inv.effective_dir.display()))
                        .size(11.0)
                        .monospace()
                        .color(p.text_muted),
                );
                if let Some(origin) = &inv.core_hooks_path_origin {
                    pill(
                        ui,
                        &format!("core.hooksPath ({origin})"),
                        p.cyan_bg,
                        p.cyan_fg,
                    );
                }
            });
            ui.add_space(6.0);

            let active_or_disabled: Vec<_> = inv.entries.iter().filter(|e| !e.is_sample).collect();
            let sample_count = inv.entries.len().saturating_sub(active_or_disabled.len());

            if active_or_disabled.is_empty() {
                ui.label(
                    RichText::new(format!(
                        "No active custom hooks found ({sample_count} .sample templates present)."
                    ))
                    .size(11.5)
                    .color(p.text_muted),
                );
            } else {
                for entry in active_or_disabled {
                    Frame::new()
                        .fill(p.bg_sidebar)
                        .stroke(Stroke::new(1.0, p.border_subtle))
                        .corner_radius(CornerRadius::same(theme::RADIUS_SM))
                        .inner_margin(Margin::symmetric(8, 5))
                        .show(ui, |ui| {
                            ui.set_width((ui.available_width() - 4.0).max(0.0));
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(&entry.name)
                                        .size(12.0)
                                        .monospace()
                                        .strong()
                                        .color(p.text_primary),
                                );
                                if entry.enabled {
                                    pill(ui, "Enabled", p.green_bg, p.green_fg);
                                } else {
                                    pill(ui, "Disabled", p.bg_elevated, p.text_muted);
                                }
                                if let Some(shebang) = &entry.shebang {
                                    pill(ui, shebang, p.violet_bg, p.violet_fg);
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ghost_button(
                                            ui,
                                            RichText::new("Open in Editor")
                                                .size(11.0)
                                                .color(p.accent),
                                        )
                                        .on_hover_text(entry.path.display().to_string())
                                        .clicked()
                                        {
                                            actions.push(UiAction::OpenAbsPathInEditor(
                                                entry.path.clone(),
                                            ));
                                        }
                                        if !entry.is_repo_tracked_hooks_path {
                                            let toggle_lbl =
                                                if entry.enabled { "Disable" } else { "Enable" };
                                            let toggle_col = if entry.enabled {
                                                p.amber_fg
                                            } else {
                                                p.green_fg
                                            };
                                            if ghost_button(
                                                ui,
                                                RichText::new(toggle_lbl)
                                                    .size(11.0)
                                                    .color(toggle_col),
                                            )
                                            .clicked()
                                            {
                                                actions.push(UiAction::ToggleLocalHook {
                                                    entry: entry.clone(),
                                                    enable: !entry.enabled,
                                                });
                                            }
                                        }
                                    },
                                );
                            });
                        });
                    ui.add_space(4.0);
                }
            }
        });
    });

    ui.add_space(10.0);

    // 2. Collapsible Sparse-Checkout, Partial Clone & Git LFS Card
    card_frame(ui).show(ui, |ui| {
        ui.set_width((ui.available_width() - 4.0).max(0.0));
        ui.horizontal_wrapped(|ui| {
            section_header(ui, "SPARSE-CHECKOUT, PARTIAL CLONE & LFS");
            if let Some(pc) = &extras.partial_clone
                && pc.is_partial_clone
            {
                let lbl = pc
                    .filter
                    .as_deref()
                    .map(|f| format!("Partial Clone ({f})"))
                    .unwrap_or_else(|| "Partial Clone (promisor)".to_string());
                pill(ui, &lbl, p.cyan_bg, p.cyan_fg);
            }
            if let Some(sp) = &extras.sparse
                && sp.enabled
            {
                pill(
                    ui,
                    if sp.cone_mode {
                        "Sparse (Cone)"
                    } else {
                        "Sparse"
                    },
                    p.violet_bg,
                    p.violet_fg,
                );
            }
            if let Some(lfs) = &extras.lfs
                && lfs.uses_lfs_attributes
            {
                if lfs.binary_installed {
                    pill(
                        ui,
                        &format!("Git LFS ({} tracked)", lfs.tracked_files.len()),
                        p.green_bg,
                        p.green_fg,
                    );
                } else {
                    pill(ui, "Git LFS Missing!", p.red_bg, p.red_fg);
                }
            }
        });

        egui::CollapsingHeader::new(
            RichText::new("Cone directory picker & Git LFS maintenance")
                .size(12.0)
                .color(p.text_secondary),
        )
        .id_salt("details_sparse_lfs_collapse")
        .default_open(false)
        .show(ui, |ui| {
            // Sparse-checkout cone picker
            if let Some(sp) = &extras.sparse {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(if sp.enabled {
                            format!("Active cone patterns: {}", sp.patterns.join(", "))
                        } else {
                            "Sparse checkout is disabled (full working tree checked out).".into()
                        })
                        .size(11.5)
                        .color(p.text_secondary),
                    );
                });
                ui.add_space(4.0);
                if !extras.tree_dirs.is_empty() {
                    ui.label(
                        RichText::new("Select top-level directories to include in cone mode:")
                            .size(11.0)
                            .color(p.text_muted),
                    );
                    ui.horizontal_wrapped(|ui| {
                        for dir in &extras.tree_dirs {
                            let mut checked = extras.selected_sparse_dirs.contains(dir);
                            if ui.checkbox(&mut checked, dir).changed() {
                                if checked {
                                    extras.selected_sparse_dirs.insert(dir.clone());
                                } else {
                                    extras.selected_sparse_dirs.remove(dir);
                                }
                            }
                        }
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let dirs: Vec<String> =
                            extras.selected_sparse_dirs.iter().cloned().collect();
                        if primary_button(ui, "Apply Cone", !dirs.is_empty()).clicked() {
                            actions.push(UiAction::ApplySparseCone(dirs));
                        }
                        if sp.enabled
                            && ghost_button(
                                ui,
                                RichText::new("Disable Sparse").size(11.5).color(p.amber_fg),
                            )
                            .clicked()
                        {
                            actions.push(UiAction::DisableSparseCheckout);
                        }
                    });
                }
            } else {
                ui.label(
                    RichText::new("Click Refresh above to inspect sparse-checkout & LFS status.")
                        .size(11.5)
                        .color(p.text_muted),
                );
            }

            if let Some(lfs) = &extras.lfs {
                ui.add_space(8.0);
                hairline(ui);
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    let ver = lfs
                        .version
                        .as_deref()
                        .unwrap_or("git-lfs binary not installed");
                    ui.label(
                        RichText::new(format!(
                            "Git LFS: {ver} · {} tracked file(s)",
                            lfs.tracked_files.len()
                        ))
                        .size(11.5)
                        .color(p.text_secondary),
                    );
                    if lfs.binary_installed {
                        if ghost_button(ui, RichText::new("LFS Pull").size(11.5).color(p.accent))
                            .clicked()
                        {
                            actions.push(UiAction::RunGitLfsPull);
                        }
                        if ghost_button(ui, RichText::new("LFS Prune").size(11.5).color(p.amber_fg))
                            .clicked()
                        {
                            actions.push(UiAction::RunGitLfsPrune);
                        }
                    }
                });
            }
        });
    });
}
