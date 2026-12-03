use crate::git::stash::StashEntry;
use crate::ui::diff_view::{self, DiffRenderOptions};
use crate::ui::{
    UiAction, copy_icon_button, empty_state, ghost_button, hairline, primary_button,
    terminal_frame, theme,
};
use egui::{
    Color32, CornerRadius, CursorIcon, Frame, Id, Key, Margin, Rect, RichText, ScrollArea, Sense,
    Stroke, Ui, vec2,
};

#[derive(Debug)]
pub struct StashUiState {
    pub entries: Vec<StashEntry>,
    pub selected_ref: Option<String>,
    pub diff_text: String,
    pub message: String,
    pub include_untracked: bool,
    pub loading: bool,
}

impl Default for StashUiState {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            selected_ref: None,
            diff_text: String::new(),
            message: String::new(),
            include_untracked: true,
            loading: false,
        }
    }
}

impl StashUiState {
    pub fn reset(&mut self) {
        self.entries.clear();
        self.selected_ref = None;
        self.diff_text.clear();
        self.loading = true;
    }
}

pub fn show_stash_panel(
    ui: &mut Ui,
    state: &mut StashUiState,
    syntax_highlight: bool,
    actions: &mut Vec<UiAction>,
) {
    // Top Save Stash composer strip with focus ring, responsive layout & Enter submit
    let msg_id = Id::unique("stash_msg_input");
    let msg_focused = ui.memory(|m| m.has_focus(msg_id));

    Frame::new()
        .fill(theme::of(ui).bg_elevated)
        .stroke(Stroke::new(
            1.0,
            if msg_focused {
                theme::of(ui).accent
            } else {
                theme::of(ui).border_subtle
            },
        ))
        .corner_radius(CornerRadius::same(theme::RADIUS_MD))
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            let mut submit = false;
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if primary_button(ui, "Save Stash", true).clicked() {
                    submit = true;
                }
                ui.checkbox(
                    &mut state.include_untracked,
                    RichText::new("Untracked (-u)")
                        .size(11.5)
                        .color(theme::of(ui).text_secondary),
                );
                let input_w = ui.available_width().max(120.0);
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut state.message)
                        .id(msg_id)
                        .frame(Frame::NONE)
                        .align(egui::Align2::LEFT_CENTER)
                        .hint_text(
                            RichText::new("Optional stash message... (Enter to save)")
                                .color(theme::of(ui).text_muted),
                        )
                        .desired_width(input_w),
                );
                if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    submit = true;
                }
            });

            if submit {
                // Intentionally keep state.message until save succeeds (preserves B8 error-retention).
                actions.push(UiAction::SaveStash {
                    message: state.message.clone(),
                    include_untracked: state.include_untracked,
                });
            }
        });

    ui.add_space(8.0);

    let available = ui.available_size();
    let left_w = (available.x * 0.36).clamp(230.0, 360.0);

    ui.horizontal_top(|ui| {
        // Left stash entries list
        ui.vertical(|ui| {
            ui.set_width(left_w);
            ScrollArea::vertical()
                .id_salt("stash_entries_list")
                .max_height(available.y)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if state.entries.is_empty() && !state.loading {
                        empty_state(
                            ui,
                            "No stashes",
                            "Save work-in-progress changes above to stash them",
                            None,
                        );
                        return;
                    }

                    for entry in &state.entries {
                        let is_sel =
                            state.selected_ref.as_deref() == Some(entry.reference.as_str());
                        let mut prepared = Frame::new()
                            .fill(if is_sel {
                                theme::of(ui).bg_selected
                            } else {
                                Color32::TRANSPARENT
                            })
                            .stroke(if is_sel {
                                Stroke::new(1.0, theme::of(ui).accent_border)
                            } else {
                                Stroke::new(1.0, Color32::TRANSPARENT)
                            })
                            .corner_radius(CornerRadius::same(theme::RADIUS_SM))
                            .inner_margin(Margin::symmetric(10, 7))
                            .begin(ui);

                        {
                            let ui = &mut prepared.content_ui;
                            // Only the header/message area is clickable to select this stash,
                            // keeping the Apply/Pop/Drop button row 100% unobstructed in z-order.
                            let header_resp = ui
                                .vertical(|ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(&entry.reference)
                                                .size(11.5)
                                                .monospace()
                                                .strong()
                                                .color(theme::of(ui).accent),
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.label(
                                                    RichText::new(&entry.relative_date)
                                                        .size(11.0)
                                                        .color(theme::of(ui).text_muted),
                                                );
                                            },
                                        );
                                    });
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&entry.message).size(12.5).color(
                                                if is_sel {
                                                    theme::of(ui).text_primary
                                                } else {
                                                    theme::of(ui).text_body
                                                },
                                            ),
                                        )
                                        .truncate(),
                                    );
                                })
                                .response
                                .interact(Sense::click())
                                .on_hover_text(&entry.message)
                                .on_hover_cursor(CursorIcon::PointingHand);
                            if header_resp.clicked() {
                                actions.push(UiAction::SelectStash(entry.reference.clone()));
                            }

                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                if ghost_button(
                                    ui,
                                    RichText::new("Apply")
                                        .size(11.0)
                                        .color(theme::of(ui).text_secondary),
                                )
                                .on_hover_text("Apply stash without dropping it")
                                .clicked()
                                {
                                    actions.push(UiAction::ApplyStash(entry.reference.clone()));
                                }
                                if ghost_button(
                                    ui,
                                    RichText::new("Pop")
                                        .size(11.0)
                                        .color(theme::of(ui).green_fg),
                                )
                                .on_hover_text("Apply stash and drop it")
                                .clicked()
                                {
                                    actions.push(UiAction::PopStash(entry.reference.clone()));
                                }
                                if ghost_button(
                                    ui,
                                    RichText::new("Worktree")
                                        .size(11.0)
                                        .color(theme::of(ui).cyan_fg),
                                )
                                .on_hover_text("Create a new worktree and apply this stash to it")
                                .clicked()
                                {
                                    actions.push(UiAction::OpenSpinOutWorktreeFromStash(
                                        entry.reference.clone(),
                                    ));
                                }
                                if ghost_button(
                                    ui,
                                    RichText::new("Drop").size(11.0).color(theme::of(ui).red_fg),
                                )
                                .on_hover_text("Permanently remove this stash")
                                .clicked()
                                {
                                    actions
                                        .push(UiAction::RequestDropStash(entry.reference.clone()));
                                }
                            });
                        }

                        let card_rect = prepared.frame.widget_rect(prepared.content_ui.min_rect());
                        if !is_sel && ui.rect_contains_pointer(card_rect) {
                            prepared.frame.fill = theme::of(ui).bg_hover;
                        }
                        let resp = prepared.end(ui);
                        if is_sel {
                            let bar = Rect::from_min_size(
                                egui::pos2(resp.rect.min.x, resp.rect.min.y + 4.0),
                                vec2(2.0, (resp.rect.height() - 8.0).max(4.0)),
                            );
                            ui.painter().rect_filled(
                                bar,
                                CornerRadius::same(1),
                                theme::of(ui).accent,
                            );
                        }
                        ui.add_space(4.0);
                    }
                });
        });

        ui.add_space(8.0);

        // Right virtualized obsidian diff preview
        let diff_w = (available.x - left_w - 30.0).max(220.0);
        let diff_h = (available.y - 22.0).max(160.0);
        ui.vertical(|ui| {
            terminal_frame(ui).show(ui, |ui| {
                ui.set_min_size(vec2(diff_w, diff_h));
                ui.set_max_size(vec2(diff_w, diff_h));

                if let Some(ref_name) = &state.selected_ref {
                    let stats = diff_view::compute_diff_stats(&state.diff_text);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(ref_name)
                                .size(12.0)
                                .monospace()
                                .strong()
                                .color(theme::of(ui).accent),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if !state.diff_text.is_empty()
                                && copy_icon_button(ui, "Copy stash diff to clipboard").clicked()
                            {
                                ui.ctx().copy_text(state.diff_text.clone());
                            }
                            if stats.deletions > 0 {
                                ui.label(
                                    RichText::new(format!("-{}", stats.deletions))
                                        .size(11.5)
                                        .monospace()
                                        .color(theme::of(ui).red_fg),
                                );
                            }
                            if stats.additions > 0 {
                                ui.label(
                                    RichText::new(format!("+{}", stats.additions))
                                        .size(11.5)
                                        .monospace()
                                        .color(theme::of(ui).green_fg),
                                );
                            }
                            if let Some(entry) =
                                state.entries.iter().find(|e| e.reference == *ref_name)
                            {
                                ui.with_layout(
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&entry.message)
                                                    .size(12.0)
                                                    .color(theme::of(ui).text_secondary),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(&entry.message);
                                    },
                                );
                            }
                        });
                    });
                    ui.add_space(6.0);
                    hairline(ui);
                    ui.add_space(4.0);
                }

                diff_view::show_diff_view_with_options(
                    ui,
                    "stash_diff_preview",
                    &state.diff_text,
                    "No stash selected",
                    "Select a stash entry on the left to inspect its diff",
                    DiffRenderOptions {
                        file_path: None,
                        syntax_highlight,
                        ignore_whitespace: false,
                        search_query: "",
                    },
                );
            });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_stash_ui_state_default_and_reset_preserves_message() {
        let mut st = StashUiState::default();
        assert!(st.include_untracked);
        st.message = "WIP draft".into();
        st.selected_ref = Some("stash@{0}".into());
        st.diff_text = "+line".into();
        st.entries.push(StashEntry {
            reference: "stash@{0}".into(),
            index: 0,
            relative_date: "now".into(),
            message: "old".into(),
        });

        st.reset();
        assert!(st.entries.is_empty());
        assert!(st.selected_ref.is_none());
        assert!(st.diff_text.is_empty());
        assert!(st.loading);
        assert_eq!(st.message, "WIP draft");
    }
}
