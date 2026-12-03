use crate::git::rebase::{InteractiveRebasePlan, RebaseAction};
use crate::ui::{
    ghost_button, hairline, modal_frame, modal_header, pill, primary_button, terminal_frame, theme,
};
use egui::{
    ComboBox, Context, CornerRadius, Frame, Id, Margin, Modal, RichText, ScrollArea, Stroke, pos2,
    vec2,
};
use std::path::PathBuf;

fn clamped_width(ctx: &Context, desired: f32) -> f32 {
    (ctx.content_rect().width() - 40.0).min(desired).max(320.0)
}

#[derive(Debug, Clone)]
pub struct RebaseModalState {
    pub open: bool,
    pub loading: bool,
    pub error: Option<String>,
    pub plan: Option<InteractiveRebasePlan>,
    pub editing_idx: Option<usize>,
    pub post_rebase_branches: Vec<String>,
    pub push_remote: String,
    pub push_in_progress: bool,
    pub push_results: Vec<(String, Result<(), String>)>,
    pub target_repo: Option<PathBuf>,
}

impl Default for RebaseModalState {
    fn default() -> Self {
        Self {
            open: false,
            loading: false,
            error: None,
            plan: None,
            editing_idx: None,
            post_rebase_branches: Vec::new(),
            push_remote: "origin".to_string(),
            push_in_progress: false,
            push_results: Vec::new(),
            target_repo: None,
        }
    }
}

impl RebaseModalState {
    pub fn open_loading(&mut self) {
        self.open = true;
        self.loading = true;
        self.error = None;
        self.plan = None;
        self.editing_idx = None;
        self.post_rebase_branches.clear();
        self.push_in_progress = false;
        self.push_results.clear();
    }

    pub fn close(&mut self) {
        self.open = false;
        self.loading = false;
        self.editing_idx = None;
    }
}

#[derive(Debug, Clone)]
pub enum RebaseModalOutcome {
    None,
    Closed,
    StartRebase(InteractiveRebasePlan),
    PushStack {
        remote: String,
        branches: Vec<String>,
    },
}

pub fn show_rebase_modal(ctx: &Context, state: &mut RebaseModalState) -> RebaseModalOutcome {
    if !state.open {
        return RebaseModalOutcome::None;
    }

    let mut outcome = RebaseModalOutcome::None;
    let p = theme::palette(ctx);

    let modal_resp = Modal::new(Id::unique("interactive_rebase_modal"))
        .backdrop_color(p.bg_scrim)
        .frame(modal_frame(ctx))
        .show(ctx, |ui| {
            ui.set_width(clamped_width(ctx, 720.0));

            let subtitle = if let Some(plan) = &state.plan {
                if plan.onto_root {
                    format!("Rebasing from repository root (--root) · {} commits", plan.items.len())
                } else {
                    format!("Rebasing {}..HEAD · {} commits", plan.base_ref, plan.items.len())
                }
            } else if !state.post_rebase_branches.is_empty() {
                "Stacked branches updated — ready to push with --force-with-lease".to_string()
            } else {
                "Reorder, squash, fixup, reword, drop, or edit commits".to_string()
            };

            if modal_header(
                ui,
                "Visual Interactive Rebase",
                Some(&subtitle),
                !state.loading && !state.push_in_progress,
            ) {
                state.close();
                outcome = RebaseModalOutcome::Closed;
                return;
            }

            if state.loading {
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        RichText::new("Building interactive rebase plan and scanning stacked refs...")
                            .size(12.5)
                            .color(p.text_secondary),
                    );
                });
                ui.add_space(16.0);
                return;
            }

            if let Some(err) = &state.error {
                Frame::new()
                    .fill(p.red_bg)
                    .stroke(Stroke::new(1.0, p.red_fg))
                    .corner_radius(CornerRadius::same(theme::RADIUS_SM))
                    .inner_margin(Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width().max(0.0));
                        ui.label(RichText::new(err).size(12.0).color(p.red_fg));
                    });
                ui.add_space(8.0);
            }

            // Post-rebase stacked push view
            if state.plan.is_none() && !state.post_rebase_branches.is_empty() {
                Frame::new()
                    .fill(p.green_bg)
                    .stroke(Stroke::new(1.0, p.green_fg))
                    .corner_radius(CornerRadius::same(theme::RADIUS_SM))
                    .inner_margin(Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width().max(0.0));
                        ui.label(
                            RichText::new(
                                "Interactive rebase completed cleanly! Push updated stacked branches with --force-with-lease:",
                            )
                            .size(12.0)
                            .strong()
                            .color(p.green_fg),
                        );
                    });

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Remote:").size(12.0).color(p.text_secondary));
                    ui.add(
                        egui::TextEdit::singleline(&mut state.push_remote)
                            .desired_width(140.0)
                            .hint_text("origin"),
                    );
                    if state.push_in_progress {
                        ui.spinner();
                    }
                });

                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    for br in &state.post_rebase_branches {
                        pill(ui, br, p.violet_bg, p.violet_fg);
                    }
                });

                if !state.push_results.is_empty() {
                    ui.add_space(8.0);
                    terminal_frame(ui).show(ui, |ui| {
                        ui.set_width(ui.available_width().max(0.0));
                        for (br, res) in &state.push_results {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(br)
                                        .size(11.5)
                                        .monospace()
                                        .strong()
                                        .color(p.text_primary),
                                );
                                match res {
                                    Ok(()) => pill(ui, "Pushed", p.green_bg, p.green_fg),
                                    Err(e) => {
                                        pill(ui, "Failed", p.red_bg, p.red_fg);
                                        ui.label(RichText::new(e).size(11.0).color(p.red_fg));
                                    }
                                }
                            });
                        }
                    });
                }

                ui.add_space(12.0);
                hairline(ui);
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let can_push = !state.push_in_progress
                            && !state.push_remote.trim().is_empty()
                            && !state.post_rebase_branches.is_empty();
                        if primary_button(ui, "Push Stack (--force-with-lease)", can_push).clicked() {
                            state.push_in_progress = true;
                            outcome = RebaseModalOutcome::PushStack {
                                remote: state.push_remote.trim().to_string(),
                                branches: state.post_rebase_branches.clone(),
                            };
                        }
                        if ghost_button(ui, RichText::new("Done").color(p.text_secondary)).clicked() {
                            state.close();
                            outcome = RebaseModalOutcome::Closed;
                        }
                    });
                });
                return;
            }

            let Some(plan) = state.plan.as_mut() else {
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ghost_button(ui, RichText::new("Close").color(p.text_secondary)).clicked() {
                            state.close();
                            outcome = RebaseModalOutcome::Closed;
                        }
                    });
                });
                return;
            };

            // Locked worktree branch warning
            if !plan.locked_worktree_branches.is_empty() {
                Frame::new()
                    .fill(p.red_bg)
                    .stroke(Stroke::new(1.0, p.red_fg))
                    .corner_radius(CornerRadius::same(theme::RADIUS_SM))
                    .inner_margin(Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width().max(0.0));
                        ui.label(
                            RichText::new(format!(
                                "Worktree lock warning: {} checked out in another linked worktree. Disable --update-refs or switch those worktrees first.",
                                plan.locked_worktree_branches.join(", ")
                            ))
                            .size(11.5)
                            .strong()
                            .color(p.red_fg),
                        );
                    });
                ui.add_space(8.0);
            }

            // Options row + stacked branch pills
            ui.horizontal_wrapped(|ui| {
                let update_refs_enabled = !plan.onto_root;
                if plan.onto_root {
                    plan.update_refs = false;
                }
                ui.add_enabled_ui(update_refs_enabled, |ui| {
                    ui.checkbox(
                        &mut plan.update_refs,
                        RichText::new("Update stacked branches (--update-refs)")
                            .size(12.0)
                            .color(p.text_body),
                    )
                    .on_hover_text("Automatically move stacked intermediate branch refs during rebase")
                    .on_disabled_hover_text("--update-refs is unavailable when rebasing from --root");
                });

                ui.add_space(8.0);
                ui.checkbox(
                    &mut plan.autostash,
                    RichText::new("Autostash (--autostash)")
                        .size(12.0)
                        .color(p.text_body),
                )
                .on_hover_text("Automatically stash dirty working-tree changes before rebase and pop after");
            });

            if !plan.stacked_branches.is_empty() {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("Stacked refs:")
                            .size(11.0)
                            .color(p.text_muted),
                    );
                    for sb in &plan.stacked_branches {
                        pill(ui, &sb.name, p.violet_bg, p.violet_fg);
                    }
                });
            }

            ui.add_space(8.0);
            hairline(ui);
            ui.add_space(6.0);

            if plan.items.is_empty() {
                ui.label(
                    RichText::new("No commits in the selected rebase range.")
                        .size(12.5)
                        .color(p.text_muted),
                );
            } else {
                ui.label(
                    RichText::new("COMMITS TO REPLAY (OLDEST -> NEWEST)")
                        .size(10.5)
                        .strong()
                        .color(p.text_muted),
                );
                ui.add_space(4.0);

                let mut swap_req: Option<(usize, usize)> = None;
                let total = plan.items.len();

                ScrollArea::vertical()
                    .id_salt("interactive_rebase_rows_scroll")
                    .max_height((ctx.content_rect().height() - 280.0).clamp(140.0, 340.0))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for (idx, item) in plan.items.iter_mut().enumerate() {
                            let (row_fill, accent_bar) = match item.action {
                                RebaseAction::Drop => (p.red_diff_bg, Some(p.red_fg)),
                                RebaseAction::Squash | RebaseAction::Fixup => {
                                    (p.violet_bg, Some(p.violet_fg))
                                }
                                RebaseAction::Reword | RebaseAction::Edit => {
                                    (p.amber_bg, Some(p.amber_fg))
                                }
                                RebaseAction::Pick => (p.bg_elevated, None),
                            };

                            let row_resp = Frame::new()
                                .fill(row_fill)
                                .stroke(Stroke::new(1.0, p.border_subtle))
                                .corner_radius(CornerRadius::same(theme::RADIUS_SM))
                                .inner_margin(Margin {
                                    left: if accent_bar.is_some() { 11 } else { 8 },
                                    right: 8,
                                    top: 6,
                                    bottom: 6,
                                })
                                .show(ui, |ui| {
                                    ui.set_width((ui.available_width() - 4.0).max(0.0));
                                    ui.horizontal(|ui| {
                                        // Reorder arrows
                                        let can_up = idx > 0;
                                        let can_down = idx + 1 < total;
                                        if ui
                                            .add_enabled(can_up, egui::Button::new("↑").min_size(vec2(22.0, 20.0)))
                                            .on_hover_text("Move commit earlier")
                                            .clicked()
                                        {
                                            swap_req = Some((idx, idx - 1));
                                        }
                                        if ui
                                            .add_enabled(can_down, egui::Button::new("↓").min_size(vec2(22.0, 20.0)))
                                            .on_hover_text("Move commit later")
                                            .clicked()
                                        {
                                            swap_req = Some((idx, idx + 1));
                                        }

                                        // Action ComboBox
                                        ComboBox::from_id_salt(format!("rebase_action_row_{idx}"))
                                            .selected_text(
                                                RichText::new(item.action.label())
                                                    .size(11.5)
                                                    .strong(),
                                            )
                                            .width(82.0)
                                            .show_ui(ui, |ui| {
                                                for act in RebaseAction::ALL {
                                                    ui.selectable_value(
                                                        &mut item.action,
                                                        act,
                                                        act.label(),
                                                    );
                                                }
                                            });

                                        ui.label(
                                            RichText::new(&item.short_sha)
                                                .size(11.5)
                                                .monospace()
                                                .strong()
                                                .color(p.accent),
                                        )
                                        .on_hover_text(&item.sha);

                                        if item.is_merge {
                                            pill(ui, "merge", p.amber_bg, p.amber_fg);
                                        }

                                        for r in item.refs.iter().take(2) {
                                            pill(ui, r, p.violet_bg, p.violet_fg);
                                        }

                                        // Place right-side controls before the truncated subject label so Edit msg never clips
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if matches!(
                                                    item.action,
                                                    RebaseAction::Reword | RebaseAction::Squash
                                                ) {
                                                    let is_editing = state.editing_idx == Some(idx);
                                                    let lbl = if is_editing {
                                                        "Hide msg"
                                                    } else if item.edited_message.is_some() {
                                                        "Edit msg ✓"
                                                    } else {
                                                        "Edit msg"
                                                    };
                                                    if ghost_button(
                                                        ui,
                                                        RichText::new(lbl)
                                                            .size(11.0)
                                                            .color(p.accent),
                                                    )
                                                    .clicked()
                                                    {
                                                        if is_editing {
                                                            state.editing_idx = None;
                                                        } else {
                                                            if item.edited_message.is_none() {
                                                                item.edited_message =
                                                                    Some(item.subject.clone());
                                                            }
                                                            state.editing_idx = Some(idx);
                                                        }
                                                    }
                                                }

                                                ui.with_layout(
                                                    egui::Layout::left_to_right(
                                                        egui::Align::Center,
                                                    ),
                                                    |ui| {
                                                        let subj_col =
                                                            if item.action == RebaseAction::Drop {
                                                                p.text_muted
                                                            } else {
                                                                p.text_primary
                                                            };
                                                        ui.add(
                                                            egui::Label::new(
                                                                RichText::new(&item.subject)
                                                                    .size(12.0)
                                                                    .color(subj_col),
                                                            )
                                                            .truncate(),
                                                        )
                                                        .on_hover_text(format!(
                                                            "{} — {}",
                                                            item.subject, item.author
                                                        ));
                                                    },
                                                );
                                            },
                                        );
                                    });

                                    // Inline message editor for Reword / Squash
                                    if state.editing_idx == Some(idx)
                                        && matches!(
                                            item.action,
                                            RebaseAction::Reword | RebaseAction::Squash
                                        )
                                    {
                                        ui.add_space(4.0);
                                        let buf = item
                                            .edited_message
                                            .get_or_insert_with(|| item.subject.clone());
                                        ui.add(
                                            egui::TextEdit::multiline(buf)
                                                .desired_rows(2)
                                                .desired_width(f32::INFINITY)
                                                .hint_text("Enter new commit message..."),
                                        );
                                    }
                                });
                            if let Some(bar_col) = accent_bar {
                                let rect = row_resp.response.rect;
                                let bar = egui::Rect::from_min_size(
                                    pos2(rect.min.x + 1.0, rect.min.y + 3.0),
                                    vec2(3.0, (rect.height() - 6.0).max(4.0)),
                                );
                                ui.painter()
                                    .rect_filled(bar, CornerRadius::same(1), bar_col);
                            }
                            ui.add_space(4.0);
                        }
                    });

                if let Some((a, b)) = swap_req {
                    plan.items.swap(a, b);
                    if state.editing_idx == Some(a) {
                        state.editing_idx = Some(b);
                    } else if state.editing_idx == Some(b) {
                        state.editing_idx = Some(a);
                    }
                }
            }

            ui.add_space(10.0);
            hairline(ui);
            ui.add_space(10.0);

            let blocked_by_worktree_lock = plan.update_refs
                && !plan.onto_root
                && !plan.locked_worktree_branches.is_empty();
            let can_start = !plan.items.is_empty() && !blocked_by_worktree_lock;
            let plan_clone = plan.clone();

            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if primary_button(ui, "Start Rebase", can_start)
                        .on_disabled_hover_text(if blocked_by_worktree_lock {
                            "Disable --update-refs or release locked worktree branches first"
                        } else {
                            "No commits to rebase"
                        })
                        .clicked()
                    {
                        outcome = RebaseModalOutcome::StartRebase(plan_clone);
                    }
                    if ghost_button(ui, RichText::new("Cancel").color(p.text_secondary)).clicked() {
                        state.close();
                        outcome = RebaseModalOutcome::Closed;
                    }
                });
            });
        });

    if matches!(outcome, RebaseModalOutcome::None)
        && modal_resp.should_close()
        && !state.loading
        && !state.push_in_progress
    {
        state.close();
        outcome = RebaseModalOutcome::Closed;
    }

    outcome
}
