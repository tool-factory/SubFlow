use crate::git::history::{BlameLine, CommitSummary};
use crate::ui::syntax::{SyntaxLang, highlight_plain_line};
use crate::ui::{
    UiAction, empty_state, ghost_button, hairline, modal_frame, modal_header, pill,
    segmented_control, theme,
};
use chrono::{DateTime, Utc};
use egui::{
    Color32, Context, CornerRadius, CursorIcon, FontFamily, FontId, Frame, Id, Key, Margin, Modal,
    RichText, ScrollArea, Sense, Stroke, vec2,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FileInspectMode {
    #[default]
    Blame,
    FileHistory,
}

#[derive(Debug, Default)]
pub struct BlameDrawerState {
    pub open: bool,
    pub file_path: String,
    pub mode: FileInspectMode,
    pub ignore_whitespace: bool,
    pub blame_lines: Vec<BlameLine>,
    pub file_commits: Vec<CommitSummary>,
    pub loading: bool,
}

impl BlameDrawerState {
    pub fn reset(&mut self) {
        self.open = false;
        self.file_path.clear();
        self.blame_lines.clear();
        self.file_commits.clear();
        self.loading = false;
    }
}

fn format_blame_date(timestamp: i64, is_uncommitted: bool) -> String {
    if is_uncommitted || timestamp <= 0 {
        return "uncommitted".to_string();
    }
    DateTime::<Utc>::from_timestamp(timestamp, 0)
        .map(|dt| dt.format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| "-".to_string())
}

pub fn show_blame_drawer(ctx: &Context, state: &mut BlameDrawerState, actions: &mut Vec<UiAction>) {
    if !state.open {
        return;
    }

    let screen = ctx.content_rect();
    let modal_w = (screen.width() - 48.0).clamp(320.0, 960.0);
    let modal_h = (screen.height() - 64.0).clamp(260.0, 660.0);

    let mut close_requested = false;
    let resp = Modal::new(Id::unique("blame_drawer_modal"))
        .backdrop_color(theme::palette(ctx).bg_scrim)
        .frame(modal_frame(ctx))
        .show(ctx, |ui| {
            ui.set_min_width(modal_w);
            ui.set_max_width(modal_w);
            ui.set_min_height(modal_h);
            ui.set_max_height(modal_h);

            let subtitle = format!("File inspector — {}", state.file_path);
            if modal_header(ui, "Blame & File History", Some(&subtitle), true) {
                close_requested = true;
            }

            ui.horizontal_wrapped(|ui| {
                let prev_mode = state.mode;
                segmented_control(
                    ui,
                    &mut state.mode,
                    &[
                        (FileInspectMode::Blame, "Blame"),
                        (FileInspectMode::FileHistory, "File History (--follow)"),
                    ],
                );
                if state.mode != prev_mode {
                    actions.push(UiAction::SwitchBlameMode(state.mode));
                }

                if state.mode == FileInspectMode::Blame {
                    ui.add_space(6.0);
                    let mut ignore_ws = state.ignore_whitespace;
                    if ui
                        .checkbox(&mut ignore_ws, "Ignore whitespace (-w)")
                        .changed()
                    {
                        state.ignore_whitespace = ignore_ws;
                        actions.push(UiAction::ToggleBlameIgnoreWhitespace(ignore_ws));
                    }
                }

                if state.loading {
                    ui.spinner();
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ghost_button(
                        ui,
                        RichText::new("Close")
                            .size(12.0)
                            .color(theme::of(ui).text_secondary),
                    )
                    .clicked()
                    {
                        close_requested = true;
                    }
                    if !state.file_path.is_empty()
                        && ghost_button(
                            ui,
                            RichText::new("Open in Editor")
                                .size(12.0)
                                .color(theme::of(ui).accent),
                        )
                        .clicked()
                    {
                        actions.push(UiAction::OpenFileInEditor {
                            path: state.file_path.clone(),
                            line: None,
                        });
                    }
                });
            });

            ui.add_space(6.0);
            hairline(ui);
            ui.add_space(6.0);

            let body_h = (ui.available_height() - 4.0).max(140.0);
            match state.mode {
                FileInspectMode::Blame => {
                    show_blame_rows(ui, state, body_h, &mut close_requested, actions);
                }
                FileInspectMode::FileHistory => {
                    show_file_history_rows(ui, state, body_h, &mut close_requested, actions);
                }
            }
        });

    if close_requested || resp.should_close() || ctx.input(|i| i.key_pressed(Key::Escape)) {
        state.open = false;
    }
}

fn show_blame_rows(
    ui: &mut egui::Ui,
    state: &BlameDrawerState,
    body_h: f32,
    close_requested: &mut bool,
    actions: &mut Vec<UiAction>,
) {
    if state.blame_lines.is_empty() {
        if state.loading {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(
                    RichText::new("Loading blame annotations...")
                        .size(12.0)
                        .color(theme::of(ui).text_muted),
                );
            });
        } else {
            empty_state(
                ui,
                "No blame lines available",
                "This file may be untracked, empty, or binary.",
                None,
            );
        }
        return;
    }

    let p = theme::of(ui);
    let compact = ui.available_width() < 560.0;
    let row_h = 20.0;
    let total = state.blame_lines.len();

    Frame::new()
        .fill(p.bg_terminal)
        .stroke(Stroke::new(1.0, p.border_subtle))
        .corner_radius(CornerRadius::same(theme::RADIUS_MD))
        .inner_margin(Margin::same(6))
        .show(ui, |ui| {
            ScrollArea::vertical()
                .id_salt("blame_lines_scroll")
                .max_height((body_h - 14.0).max(100.0))
                .auto_shrink([false, false])
                .show_rows(ui, row_h, total, |ui, range| {
                    for idx in range {
                        let line = &state.blame_lines[idx];
                        let same_commit_as_prev =
                            idx > 0 && state.blame_lines[idx - 1].sha == line.sha;
                        let bg = if idx % 2 == 1 {
                            Color32::from_rgba_unmultiplied(
                                p.bg_hover.r(),
                                p.bg_hover.g(),
                                p.bg_hover.b(),
                                45,
                            )
                        } else {
                            Color32::TRANSPARENT
                        };

                        Frame::new().fill(bg).show(ui, |ui| {
                            ui.set_min_height(row_h);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;

                                // SHA column (clickable to jump to commit in History)
                                ui.allocate_ui(vec2(64.0, row_h), |ui| {
                                    if same_commit_as_prev {
                                        ui.label(
                                            RichText::new("·")
                                                .size(11.0)
                                                .monospace()
                                                .color(p.text_muted),
                                        );
                                    } else if line.is_uncommitted {
                                        pill(ui, "uncomm.", p.amber_bg, p.amber_fg);
                                    } else {
                                        let sha_resp = ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new(&line.short_sha)
                                                        .size(10.5)
                                                        .monospace()
                                                        .strong()
                                                        .color(p.accent),
                                                )
                                                .fill(p.bg_elevated)
                                                .stroke(Stroke::new(1.0, p.border_subtle))
                                                .corner_radius(CornerRadius::same(4))
                                                .min_size(vec2(56.0, 16.0)),
                                            )
                                            .on_hover_text(format!(
                                                "{}\n{} — Click to inspect commit in History",
                                                line.sha, line.summary
                                            ))
                                            .on_hover_cursor(CursorIcon::PointingHand);
                                        if sha_resp.clicked() {
                                            actions.push(UiAction::JumpToHistoryCommit {
                                                sha: line.sha.clone(),
                                                file_filter: Some(state.file_path.clone()),
                                            });
                                            *close_requested = true;
                                        }
                                    }
                                });

                                if !compact {
                                    // Author column
                                    ui.allocate_ui(vec2(108.0, row_h), |ui| {
                                        if !same_commit_as_prev {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&line.author)
                                                        .size(11.0)
                                                        .color(p.text_secondary),
                                                )
                                                .truncate(),
                                            )
                                            .on_hover_text(&line.author);
                                        }
                                    });

                                    // Date column
                                    ui.allocate_ui(vec2(78.0, row_h), |ui| {
                                        if !same_commit_as_prev {
                                            let date = format_blame_date(
                                                line.timestamp,
                                                line.is_uncommitted,
                                            );
                                            ui.label(
                                                RichText::new(date)
                                                    .size(10.5)
                                                    .monospace()
                                                    .color(p.text_muted),
                                            );
                                        }
                                    });
                                }

                                // Line number gutter
                                ui.allocate_ui(vec2(38.0, row_h), |ui| {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.label(
                                                RichText::new(line.line_no.to_string())
                                                    .size(10.5)
                                                    .monospace()
                                                    .color(p.text_muted),
                                            );
                                        },
                                    );
                                });

                                // Monospace code text (with pure-Rust syntax highlighting)
                                let code_w = ui.available_width().max(24.0);
                                let blame_lang = SyntaxLang::from_path(&state.file_path);
                                let blame_font = FontId::new(11.5, FontFamily::Monospace);
                                ui.allocate_ui(vec2(code_w, row_h), |ui| {
                                    let job = highlight_plain_line(
                                        blame_lang,
                                        &line.content,
                                        p,
                                        p.text_primary,
                                        &blame_font,
                                    );
                                    let hover_tip = if line.content.is_empty() {
                                        "Double-click to open line in editor".to_string()
                                    } else {
                                        format!(
                                            "{}\nDouble-click to open line in editor",
                                            line.content
                                        )
                                    };
                                    let code_resp = ui
                                        .add(egui::Label::new(job).truncate().sense(Sense::click()))
                                        .on_hover_text(hover_tip)
                                        .on_hover_cursor(CursorIcon::PointingHand);
                                    if code_resp.double_clicked() {
                                        actions.push(UiAction::OpenFileInEditor {
                                            path: state.file_path.clone(),
                                            line: Some(line.line_no),
                                        });
                                    }
                                });
                            });
                        });
                    }
                });
        });
}

fn show_file_history_rows(
    ui: &mut egui::Ui,
    state: &BlameDrawerState,
    body_h: f32,
    close_requested: &mut bool,
    actions: &mut Vec<UiAction>,
) {
    if state.file_commits.is_empty() {
        if state.loading {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(
                    RichText::new("Loading file history (--follow)...")
                        .size(12.0)
                        .color(theme::of(ui).text_muted),
                );
            });
        } else {
            empty_state(
                ui,
                "No commits found for this file",
                "This file has not been committed yet.",
                None,
            );
        }
        return;
    }

    let p = theme::of(ui);
    let row_h = 46.0;
    let total = state.file_commits.len();

    ScrollArea::vertical()
        .id_salt("blame_file_history_scroll")
        .max_height(body_h)
        .auto_shrink([false, false])
        .show_rows(ui, row_h, total, |ui, range| {
            for idx in range {
                let c = &state.file_commits[idx];
                let mut prepared = Frame::new()
                    .fill(p.bg_elevated)
                    .stroke(Stroke::new(1.0, p.border_subtle))
                    .corner_radius(CornerRadius::same(theme::RADIUS_SM))
                    .inner_margin(Margin::symmetric(10, 5))
                    .begin(ui);

                {
                    let ui = &mut prepared.content_ui;
                    ui.set_width((ui.available_width() - 4.0).max(0.0));
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(&c.short_sha)
                                .size(11.5)
                                .monospace()
                                .strong()
                                .color(p.accent),
                        );
                        for r in c.refs.iter().take(2) {
                            pill(ui, r, p.violet_bg, p.violet_fg);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(&c.relative_date)
                                    .size(11.0)
                                    .color(p.text_muted),
                            );
                        });
                    });
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&c.subject).size(12.0).color(p.text_primary),
                            )
                            .truncate(),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(&c.author).size(11.0).color(p.text_muted));
                        });
                    });
                }

                let rect = prepared.frame.widget_rect(prepared.content_ui.min_rect());
                if ui.rect_contains_pointer(rect) {
                    prepared.frame.fill = p.bg_hover;
                }
                let resp = prepared
                    .end(ui)
                    .interact(Sense::click())
                    .on_hover_text(format!("{}\nClick to inspect in History", c.subject))
                    .on_hover_cursor(CursorIcon::PointingHand);
                if resp.clicked() {
                    actions.push(UiAction::JumpToHistoryCommit {
                        sha: c.sha.clone(),
                        file_filter: Some(state.file_path.clone()),
                    });
                    *close_requested = true;
                }
                ui.add_space(4.0);
            }
        });
}
