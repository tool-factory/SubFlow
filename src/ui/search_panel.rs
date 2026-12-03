use crate::git::search::SearchResult;
use crate::ui::blame_panel::FileInspectMode;
use crate::ui::{
    FocusTarget, UiAction, WorkspaceTab, card_frame, danger_button, empty_state, ghost_button,
    hairline, pill, primary_button, search_icon, theme,
};
use egui::{
    CornerRadius, CursorIcon, Frame, Id, Key, Margin, RichText, ScrollArea, Sense, Stroke, Ui,
};
use std::collections::BTreeMap;

#[derive(Debug)]
pub struct SearchUiState {
    pub query: String,
    pub case_insensitive: bool,
    pub regex: bool,
    pub scope_selected_only: bool,
    pub running: bool,
    pub result: Option<SearchResult>,
}

impl Default for SearchUiState {
    fn default() -> Self {
        Self {
            query: String::new(),
            case_insensitive: true,
            regex: false,
            scope_selected_only: false,
            running: false,
            result: None,
        }
    }
}

pub fn show_search_panel(ui: &mut Ui, state: &mut SearchUiState, actions: &mut Vec<UiAction>) {
    let p = theme::of(ui);
    let input_id = Id::unique("fleet_search_query_input");
    let focused = ui.memory(|m| m.has_focus(input_id));

    // Search Bar + Options
    ui.horizontal_wrapped(|ui| {
        let input_w = (ui.available_width() - 360.0).clamp(160.0, 420.0);
        Frame::new()
            .fill(p.bg_elevated)
            .stroke(Stroke::new(
                1.0,
                if focused { p.accent } else { p.border_subtle },
            ))
            .corner_radius(CornerRadius::same(theme::RADIUS_SM))
            .inner_margin(Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    search_icon(ui, if focused { p.accent } else { p.text_muted });
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut state.query)
                            .id(input_id)
                            .frame(Frame::NONE)
                            .align(egui::Align2::LEFT_CENTER)
                            .hint_text(
                                RichText::new("Search code across root & submodules (Enter)...")
                                    .color(p.text_muted),
                            )
                            .desired_width(input_w),
                    );
                    if resp.lost_focus()
                        && ui.input(|i| i.key_pressed(Key::Enter))
                        && !state.query.trim().is_empty()
                    {
                        actions.push(UiAction::RunFleetSearch);
                    }
                    if !state.query.is_empty()
                        && ghost_button(ui, RichText::new("×").size(13.0).color(p.text_muted))
                            .on_hover_text("Clear search query")
                            .clicked()
                    {
                        state.query.clear();
                    }
                });
            });

        let mut match_case = !state.case_insensitive;
        if ui
            .checkbox(&mut match_case, "Case")
            .on_hover_text("Match exact letter case (disable -i)")
            .changed()
        {
            state.case_insensitive = !match_case;
        }
        ui.checkbox(&mut state.regex, "Regex")
            .on_hover_text("Use extended regular expressions (-E)");
        ui.checkbox(&mut state.scope_selected_only, "Selected Only")
            .on_hover_text("Search only checked submodules in the sidebar");

        let can_search = !state.query.trim().is_empty() && !state.running;
        if primary_button(ui, "Search", can_search).clicked() {
            actions.push(UiAction::RunFleetSearch);
        }

        if state.running {
            ui.spinner();
            if danger_button(ui, "Cancel").clicked() {
                actions.push(UiAction::CancelFleetSearch);
            }
        }
    });

    ui.add_space(6.0);
    hairline(ui);
    ui.add_space(6.0);

    let Some(res) = &state.result else {
        if state.running {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(
                    RichText::new("Searching across initialized repositories...")
                        .size(12.0)
                        .color(p.text_muted),
                );
            });
        } else {
            empty_state(
                ui,
                "Fleet-wide Code Search",
                "Search across the root repository and every initialized submodule in parallel via git grep.",
                None,
            );
        }
        return;
    };

    // Group hits by target_id preserving deterministic order
    let mut grouped: BTreeMap<&str, Vec<&crate::git::search::SearchHit>> = BTreeMap::new();
    for hit in &res.hits {
        grouped.entry(&hit.target_id).or_default().push(hit);
    }

    // Summary strip
    ui.horizontal_wrapped(|ui| {
        pill(
            ui,
            &format!("{} hit(s) in {} repo(s)", res.hits.len(), grouped.len()),
            p.accent_bg,
            p.accent,
        );
        if res.cancelled {
            pill(ui, "cancelled", p.amber_bg, p.amber_fg);
        }
        if !res.truncated_repos.is_empty() {
            pill(
                ui,
                &format!("{} repo(s) truncated", res.truncated_repos.len()),
                p.amber_bg,
                p.amber_fg,
            );
            ui.label(
                RichText::new(format!("({})", res.truncated_repos.join(", ")))
                    .size(10.5)
                    .color(p.text_muted),
            );
        }
        if !res.errors.is_empty() {
            pill(
                ui,
                &format!("{} error(s)", res.errors.len()),
                p.red_bg,
                p.red_fg,
            );
        }
    });

    if !res.errors.is_empty() {
        ui.add_space(4.0);
        for (tid, err) in &res.errors {
            ui.label(
                RichText::new(format!("[{tid}] {err}"))
                    .size(11.0)
                    .color(p.red_fg),
            );
        }
    }

    ui.add_space(6.0);

    if res.hits.is_empty() {
        empty_state(
            ui,
            "No matches found",
            if res.cancelled {
                "Search was cancelled before any matches were found."
            } else {
                "Try broadening your query, toggling Case sensitivity, or expanding scope."
            },
            None,
        );
        return;
    }

    ScrollArea::vertical()
        .id_salt("fleet_search_results")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for (target_id, hits) in grouped {
                let focus_target = if target_id == "." {
                    FocusTarget::Root
                } else {
                    FocusTarget::Submodule(target_id.to_string())
                };
                let label = if target_id == "." {
                    ". (root)".to_string()
                } else {
                    target_id.to_string()
                };

                card_frame(ui)
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(&label)
                                    .size(12.5)
                                    .strong()
                                    .monospace()
                                    .color(p.text_primary),
                            );
                            pill(
                                ui,
                                &format!("{} match(es)", hits.len()),
                                p.bg_hover,
                                p.text_secondary,
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ghost_button(
                                        ui,
                                        RichText::new("Focus Repo →").size(11.5).color(p.accent),
                                    )
                                    .clicked()
                                    {
                                        actions.push(UiAction::Focus(focus_target.clone()));
                                        actions
                                            .push(UiAction::SwitchTab(WorkspaceTab::ChangesDiff));
                                    }
                                },
                            );
                        });

                        ui.add_space(4.0);
                        for hit in hits {
                            let loc = format!("{}:{}:{}", hit.file_path, hit.line_no, hit.col_no);
                            ui.horizontal(|ui| {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ghost_button(
                                            ui,
                                            RichText::new("Editor")
                                                .size(10.5)
                                                .color(p.text_secondary),
                                        )
                                        .clicked()
                                        {
                                            actions.push(UiAction::OpenSearchHitInEditor {
                                                repo_path: hit.repo_path.clone(),
                                                file_path: hit.file_path.clone(),
                                                line: hit.line_no,
                                            });
                                        }
                                        if ghost_button(
                                            ui,
                                            RichText::new("Blame").size(10.5).color(p.accent),
                                        )
                                        .clicked()
                                        {
                                            actions.push(UiAction::Focus(focus_target.clone()));
                                            actions.push(UiAction::OpenFileBlame {
                                                path: hit.file_path.clone(),
                                                mode: FileInspectMode::Blame,
                                            });
                                        }

                                        ui.with_layout(
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                let loc_resp = ui
                                                    .add(
                                                        egui::Label::new(
                                                            RichText::new(&loc)
                                                                .size(11.0)
                                                                .monospace()
                                                                .color(p.cyan_fg),
                                                        )
                                                        .sense(Sense::click()),
                                                    )
                                                    .on_hover_text(
                                                        "Click to open in external editor",
                                                    )
                                                    .on_hover_cursor(CursorIcon::PointingHand);
                                                if loc_resp.clicked() {
                                                    actions.push(UiAction::OpenSearchHitInEditor {
                                                        repo_path: hit.repo_path.clone(),
                                                        file_path: hit.file_path.clone(),
                                                        line: hit.line_no,
                                                    });
                                                }

                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(hit.line_text.trim())
                                                            .size(11.5)
                                                            .monospace()
                                                            .color(p.text_body),
                                                    )
                                                    .truncate(),
                                                )
                                                .on_hover_text(&hit.line_text);
                                            },
                                        );
                                    },
                                );
                            });
                        }
                    });
                ui.add_space(6.0);
            }
        });
}
