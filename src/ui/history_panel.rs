use crate::git::bisect::{BisectMark, BisectStatus};
use crate::git::diff::RefDiffEntry;
use crate::git::history::{
    CommitFileEntry, CommitGraphRow, CommitSummary, HistoryFilter, ReflogEntry, ResetMode,
};
use crate::git::security::{CommitSignatureInfo, SigStatus};
use crate::git::short_sha;
use crate::ui::blame_panel::FileInspectMode;
use crate::ui::diff_view::{self, DiffRenderOptions};
use crate::ui::{
    UiAction, copy_icon_button, dropdown_menu_button, empty_state, ghost_button, hairline,
    modal_frame, modal_header, pill, primary_button, search_icon, segmented_control,
    terminal_frame, theme,
};
use egui::epaint::CubicBezierShape;
use egui::{
    Color32, CornerRadius, CursorIcon, Frame, Id, Key, Margin, Rect, RichText, ScrollArea, Sense,
    Stroke, Ui, pos2, vec2,
};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HistorySubView {
    #[default]
    Commits,
    Reflog,
    Compare,
}

#[derive(Debug, Clone)]
pub struct RefCompareState {
    pub base_ref: String,
    pub head_ref: String,
    pub three_dot: bool,
    pub files: Vec<RefDiffEntry>,
    pub selected_file: Option<String>,
    pub diff_text: String,
    pub loading: bool,
    pub pr_summary: Option<String>,
    pub pr_summary_loading: bool,
    pub pr_summary_error: Option<String>,
    pub pr_summary_open: bool,
    pub pr_copied_at: Option<std::time::Instant>,
}

impl Default for RefCompareState {
    fn default() -> Self {
        Self {
            base_ref: "HEAD~1".to_string(),
            head_ref: "HEAD".to_string(),
            three_dot: true,
            files: Vec::new(),
            selected_file: None,
            diff_text: String::new(),
            loading: false,
            pr_summary: None,
            pr_summary_loading: false,
            pr_summary_error: None,
            pr_summary_open: false,
            pr_copied_at: None,
        }
    }
}

#[derive(Debug, Default)]
pub struct HistoryUiState {
    pub target_label: String,
    pub sub_view: HistorySubView,
    pub all_branches: bool,
    pub search: String,
    pub filter_bar_open: bool,
    pub filter: HistoryFilter,
    pub bisect: BisectStatus,
    pub bisect_sync_submodules: bool,
    pub bisect_test_cmd: String,
    pub bisect_running: bool,
    pub bisect_pending_bad: Option<String>,
    pub signatures: HashMap<String, CommitSignatureInfo>,
    pub commits: Vec<CommitSummary>,
    pub graph_rows: Vec<CommitGraphRow>,
    pub cached_max_lane: usize,
    #[doc(hidden)]
    pub cached_graph_fingerprint: (usize, Option<String>, Option<String>),
    pub selected_sha: Option<String>,
    pub selected_file_filter: Option<String>,
    pub files: Vec<CommitFileEntry>,
    pub patch_text: String,
    pub loading_list: bool,
    pub loading_detail: bool,
    pub reflog: Vec<ReflogEntry>,
    pub loading_reflog: bool,
    pub compare: RefCompareState,
}

impl HistoryUiState {
    pub fn set_graph_rows(&mut self, rows: Vec<CommitGraphRow>) {
        self.graph_rows = rows;
        self.recompute_max_lane();
    }

    pub fn recompute_max_lane(&mut self) {
        self.cached_max_lane = self
            .graph_rows
            .iter()
            .map(|r| {
                let out_max = r
                    .outgoing_edges
                    .iter()
                    .map(|e| e.to_lane)
                    .max()
                    .unwrap_or(0);
                let pass_max = r
                    .pass_through_lanes
                    .iter()
                    .map(|(l, _)| *l)
                    .max()
                    .unwrap_or(0);
                r.lane.max(out_max).max(pass_max)
            })
            .max()
            .unwrap_or(0);
        self.cached_graph_fingerprint = (
            self.graph_rows.len(),
            self.graph_rows.first().map(|r| r.commit.sha.clone()),
            self.graph_rows.last().map(|r| r.commit.sha.clone()),
        );
    }

    pub fn reset_for_target(&mut self, label: String) {
        self.target_label = label;
        self.commits.clear();
        self.graph_rows.clear();
        self.cached_max_lane = 0;
        self.cached_graph_fingerprint = (0, None, None);
        self.selected_sha = None;
        self.selected_file_filter = None;
        self.files.clear();
        self.patch_text.clear();
        self.loading_list = true;
        self.loading_detail = false;
        self.reflog.clear();
        self.loading_reflog = false;
        self.bisect = BisectStatus::default();
        self.bisect_running = false;
        self.bisect_pending_bad = None;
        self.signatures.clear();
        self.compare.files.clear();
        self.compare.selected_file = None;
        self.compare.diff_text.clear();
        self.compare.loading = false;
        self.compare.pr_summary = None;
        self.compare.pr_summary_loading = false;
        self.compare.pr_summary_error = None;
        self.compare.pr_summary_open = false;
        self.compare.pr_copied_at = None;
    }
}

fn lane_color(p: &theme::ThemePalette, color_idx: usize) -> Color32 {
    let palette = [
        p.accent,
        p.green_fg,
        p.violet_fg,
        p.amber_fg,
        p.cyan_fg,
        p.red_fg,
    ];
    palette[color_idx % palette.len()]
}

pub fn show_history_panel(
    ui: &mut Ui,
    state: &mut HistoryUiState,
    is_uninitialized: bool,
    syntax_highlight: bool,
    actions: &mut Vec<UiAction>,
) {
    if is_uninitialized {
        empty_state(
            ui,
            "Uninitialized submodule",
            "Run Update (--init) on this submodule before browsing commit history or checking out commits.",
            None,
        );
        return;
    }

    let search_id = Id::unique("history_search_input");
    let search_focused = ui.memory(|m| m.has_focus(search_id));

    // Top bar: target label + sub-view switcher + view-specific controls
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(&state.target_label)
                .strong()
                .monospace()
                .color(theme::of(ui).text_primary),
        );

        let prev_sub = state.sub_view;
        segmented_control(
            ui,
            &mut state.sub_view,
            &[
                (HistorySubView::Commits, "Commits"),
                (HistorySubView::Reflog, "Reflog"),
                (HistorySubView::Compare, "Compare"),
            ],
        );
        if state.sub_view != prev_sub {
            match state.sub_view {
                HistorySubView::Reflog => actions.push(UiAction::RefreshReflog),
                HistorySubView::Compare => {
                    if state.compare.files.is_empty() && !state.compare.loading {
                        actions.push(UiAction::RunRefCompare);
                    }
                }
                HistorySubView::Commits => {}
            }
        }

        if state.loading_list
            || state.loading_detail
            || state.loading_reflog
            || state.compare.loading
        {
            ui.spinner();
        }

        if state.sub_view == HistorySubView::Commits {
            let mut all_b = state.all_branches;
            if ui
                .checkbox(&mut all_b, "All branches")
                .on_hover_text("Show topological graph across all refs (--all)")
                .changed()
            {
                state.all_branches = all_b;
                state.filter.all_branches = all_b;
                actions.push(UiAction::ToggleHistoryAllBranches(all_b));
            }

            let has_advanced_filters = !state.filter.author.trim().is_empty()
                || !state.filter.since.trim().is_empty()
                || !state.filter.until.trim().is_empty()
                || !state.filter.path.trim().is_empty()
                || !state.filter.pickaxe.trim().is_empty();
            let filter_lbl = if has_advanced_filters {
                "Filters ●"
            } else {
                "Filters"
            };
            let filter_col = if state.filter_bar_open || has_advanced_filters {
                theme::of(ui).accent
            } else {
                theme::of(ui).text_secondary
            };
            if ghost_button(ui, RichText::new(filter_lbl).size(11.5).color(filter_col))
                .on_hover_text("Toggle rich commit filters (Author, Date, Path, Pickaxe -S)")
                .clicked()
            {
                state.filter_bar_open = !state.filter_bar_open;
            }

            if let Some(bad_sha) = &state.bisect_pending_bad.clone() {
                pill(
                    ui,
                    &format!("Bisect Bad: {}", short_sha(bad_sha)),
                    theme::of(ui).amber_bg,
                    theme::of(ui).amber_fg,
                );
                if ghost_button(
                    ui,
                    RichText::new("×")
                        .size(11.0)
                        .color(theme::of(ui).text_muted),
                )
                .on_hover_text("Clear pending bisect bad commit")
                .clicked()
                {
                    state.bisect_pending_bad = None;
                }
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let search_w = (ui.available_width() - 48.0).clamp(110.0, 210.0);
                Frame::new()
                    .fill(theme::of(ui).bg_elevated)
                    .stroke(Stroke::new(
                        1.0,
                        if search_focused {
                            theme::of(ui).accent
                        } else {
                            theme::of(ui).border_subtle
                        },
                    ))
                    .corner_radius(CornerRadius::same(theme::RADIUS_SM))
                    .inner_margin(Margin::symmetric(8, 3))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            search_icon(
                                ui,
                                if search_focused {
                                    theme::of(ui).accent
                                } else {
                                    theme::of(ui).text_muted
                                },
                            );
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut state.search)
                                    .id(search_id)
                                    .frame(Frame::NONE)
                                    .align(egui::Align2::LEFT_CENTER)
                                    .hint_text(
                                        RichText::new("Search commits (Enter)...")
                                            .color(theme::of(ui).text_muted),
                                    )
                                    .desired_width(search_w),
                            );
                            if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                actions.push(UiAction::SearchCommitHistory(state.search.clone()));
                            }
                            if search_focused
                                && !state.search.is_empty()
                                && ui.input(|i| i.key_pressed(Key::Escape))
                            {
                                state.search.clear();
                                actions.push(UiAction::SearchCommitHistory(String::new()));
                            }
                            if !state.search.is_empty()
                                && ghost_button(
                                    ui,
                                    RichText::new("×")
                                        .size(13.0)
                                        .color(theme::of(ui).text_muted),
                                )
                                .on_hover_text("Clear search")
                                .clicked()
                            {
                                state.search.clear();
                                actions.push(UiAction::SearchCommitHistory(String::new()));
                            }
                        });
                    });
            });
        } else if state.sub_view == HistorySubView::Reflog {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ghost_button(
                    ui,
                    RichText::new("Refresh Reflog")
                        .size(12.0)
                        .color(theme::of(ui).accent),
                )
                .clicked()
                {
                    actions.push(UiAction::RefreshReflog);
                }
            });
        }
    });

    ui.add_space(6.0);

    // Visual git bisect banner (always visible while bisect is active)
    if state.bisect.active {
        show_bisect_banner(ui, state, actions);
        ui.add_space(6.0);
    }

    // Collapsible Rich History Filter Bar (Commits sub-view)
    if state.sub_view == HistorySubView::Commits && state.filter_bar_open {
        show_history_filter_bar(ui, state, actions);
        ui.add_space(6.0);
    }

    match state.sub_view {
        HistorySubView::Commits => show_commits_subview(ui, state, syntax_highlight, actions),
        HistorySubView::Reflog => show_reflog_subview(ui, state, actions),
        HistorySubView::Compare => show_compare_subview(ui, state, syntax_highlight, actions),
    }
}

fn show_history_filter_bar(ui: &mut Ui, state: &mut HistoryUiState, actions: &mut Vec<UiAction>) {
    let p = theme::of(ui);
    Frame::new()
        .fill(p.bg_elevated)
        .stroke(Stroke::new(1.0, p.border_subtle))
        .corner_radius(CornerRadius::same(theme::RADIUS_SM))
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width((ui.available_width() - 2.0).max(0.0));
            ui.horizontal_wrapped(|ui| {
                let mut trigger = false;

                ui.label(RichText::new("Author:").size(11.0).color(p.text_muted));
                let r1 = ui.add(
                    egui::TextEdit::singleline(&mut state.filter.author)
                        .desired_width(110.0)
                        .hint_text("name / email"),
                );

                ui.label(RichText::new("Since:").size(11.0).color(p.text_muted));
                let r2 = ui.add(
                    egui::TextEdit::singleline(&mut state.filter.since)
                        .desired_width(92.0)
                        .hint_text("2026-01-01"),
                );

                ui.label(RichText::new("Until:").size(11.0).color(p.text_muted));
                let r3 = ui.add(
                    egui::TextEdit::singleline(&mut state.filter.until)
                        .desired_width(92.0)
                        .hint_text("yesterday"),
                );

                ui.label(RichText::new("Path:").size(11.0).color(p.text_muted));
                let r4 = ui.add(
                    egui::TextEdit::singleline(&mut state.filter.path)
                        .desired_width(130.0)
                        .hint_text("src/ui/"),
                );

                ui.label(
                    RichText::new("Pickaxe (-S):")
                        .size(11.0)
                        .color(p.text_muted),
                );
                let r5 = ui.add(
                    egui::TextEdit::singleline(&mut state.filter.pickaxe)
                        .desired_width(120.0)
                        .hint_text("symbol / text"),
                );

                let enter = (r1.lost_focus()
                    || r2.lost_focus()
                    || r3.lost_focus()
                    || r4.lost_focus()
                    || r5.lost_focus())
                    && ui.input(|i| i.key_pressed(Key::Enter));
                if enter {
                    trigger = true;
                }

                if primary_button(ui, "Apply", true).clicked() {
                    trigger = true;
                }
                if ghost_button(
                    ui,
                    RichText::new("Clear Filters")
                        .size(11.5)
                        .color(p.text_secondary),
                )
                .clicked()
                {
                    state.search.clear();
                    state.filter = HistoryFilter {
                        all_branches: state.all_branches,
                        ..Default::default()
                    };
                    trigger = true;
                }

                if trigger {
                    state.filter.message = state.search.clone();
                    state.filter.all_branches = state.all_branches;
                    actions.push(UiAction::ApplyHistoryFilter);
                }
            });
        });
}

fn show_bisect_banner(ui: &mut Ui, state: &mut HistoryUiState, actions: &mut Vec<UiAction>) {
    let p = theme::of(ui);
    let has_culprit = state.bisect.culprit_sha.is_some();
    let (bg, border_col) = if has_culprit {
        (p.green_bg, p.green_fg)
    } else {
        (p.amber_bg, p.amber_fg)
    };

    Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0, border_col))
        .corner_radius(CornerRadius::same(theme::RADIUS_MD))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width((ui.available_width() - 2.0).max(0.0));
            ui.horizontal_wrapped(|ui| {
                if let Some(culprit) = &state.bisect.culprit_sha {
                    pill(ui, "CULPRIT FOUND", p.red_bg, p.red_fg);
                    ui.label(
                        RichText::new(short_sha(culprit))
                            .size(12.0)
                            .monospace()
                            .strong()
                            .color(p.text_primary),
                    )
                    .on_hover_text(culprit);
                } else {
                    pill(ui, "BISECT ACTIVE", p.violet_bg, p.violet_fg);
                    if let Some(cur) = &state.bisect.current_sha {
                        ui.label(
                            RichText::new(format!("Testing {}", short_sha(cur)))
                                .size(12.0)
                                .monospace()
                                .strong()
                                .color(p.text_primary),
                        )
                        .on_hover_text(cur);
                    }
                    if let Some(steps) = state.bisect.estimated_steps {
                        let rem = state
                            .bisect
                            .remaining_commits
                            .map(|n| format!("~{steps} steps ({n} commits left)"))
                            .unwrap_or_else(|| format!("~{steps} steps remaining"));
                        ui.label(RichText::new(rem).size(11.5).color(p.text_secondary));
                    }
                }

                if state.bisect_running {
                    ui.spinner();
                }

                ui.add_space(6.0);
                let sync_sm = state.bisect_sync_submodules;
                if !has_culprit {
                    if ui
                        .add_enabled(
                            !state.bisect_running,
                            egui::Button::new(RichText::new("Good").size(11.5).strong().color(p.green_fg)),
                        )
                        .clicked()
                    {
                        actions.push(UiAction::MarkBisect {
                            mark: BisectMark::Good,
                            sync_submodules: sync_sm,
                        });
                    }
                    if ui
                        .add_enabled(
                            !state.bisect_running,
                            egui::Button::new(RichText::new("Bad").size(11.5).strong().color(p.red_fg)),
                        )
                        .clicked()
                    {
                        actions.push(UiAction::MarkBisect {
                            mark: BisectMark::Bad,
                            sync_submodules: sync_sm,
                        });
                    }
                    if ui
                        .add_enabled(
                            !state.bisect_running,
                            egui::Button::new(RichText::new("Skip").size(11.5).color(p.text_secondary)),
                        )
                        .clicked()
                    {
                        actions.push(UiAction::MarkBisect {
                            mark: BisectMark::Skip,
                            sync_submodules: sync_sm,
                        });
                    }
                }

                if ui
                    .add_enabled(
                        !state.bisect_running,
                        egui::Button::new(RichText::new("Reset Bisect").size(11.5).color(p.amber_fg)),
                    )
                    .on_hover_text("End git bisect and restore original HEAD")
                    .clicked()
                {
                    actions.push(UiAction::ResetBisect);
                }

                ui.checkbox(
                    &mut state.bisect_sync_submodules,
                    RichText::new("Sync submodules on step")
                        .size(11.0)
                        .color(p.text_secondary),
                )
                .on_hover_text("Run git submodule update --recursive after each bisect checkout");
            });

            // Automated bisect runner row (when culprit not yet found)
            if !has_culprit {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("Auto-test command:")
                            .size(11.0)
                            .color(p.text_secondary),
                    );
                    let cmd_resp = ui.add(
                        egui::TextEdit::singleline(&mut state.bisect_test_cmd)
                            .desired_width(260.0)
                            .hint_text("e.g. cargo test --lib"),
                    );
                    let can_run =
                        !state.bisect_running && !state.bisect_test_cmd.trim().is_empty();
                    let enter =
                        cmd_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if primary_button(ui, "Run Test", can_run).clicked() || (enter && can_run) {
                        actions.push(UiAction::RunAutomatedBisect {
                            command: state.bisect_test_cmd.trim().to_string(),
                            sync_submodules: state.bisect_sync_submodules,
                        });
                    }
                });
            }

            // 1-click Submodule Bisect Drill-Down when the culprit commit is a gitlink bump!
            if let Some((sub_path, old_sha, new_sha)) = state.bisect.culprit_submodule_bump.clone() {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    pill(ui, "SUBMODULE POINTER BUMP", p.cyan_bg, p.cyan_fg);
                    ui.label(
                        RichText::new(format!(
                            "{sub_path}: {} → {}",
                            short_sha(&old_sha),
                            short_sha(&new_sha)
                        ))
                        .size(11.5)
                        .monospace()
                        .color(p.text_primary),
                    );
                    if primary_button(ui, "Drill into Submodule Bisect →", !state.bisect_running)
                        .on_hover_text(
                            "Focus this submodule and automatically start git bisect between the old and new pointer SHAs",
                        )
                        .clicked()
                    {
                        actions.push(UiAction::DrillIntoSubmoduleBisect {
                            submodule_path: sub_path,
                            old_sha,
                            new_sha,
                        });
                    }
                });
            }
        });
}

fn show_commits_subview(
    ui: &mut Ui,
    state: &mut HistoryUiState,
    syntax_highlight: bool,
    actions: &mut Vec<UiAction>,
) {
    let available = ui.available_size();
    let left_w = (available.x * 0.40)
        .clamp(210.0, 440.0)
        .min((available.x - 180.0).max(160.0));
    let right_w = (available.x - left_w - 30.0).max(160.0);
    let right_h = (available.y - 22.0).max(140.0);

    // Build fallback view if only `state.commits` was populated (e.g. legacy tests)
    let use_graph_rows = !state.graph_rows.is_empty();
    let total_rows = if use_graph_rows {
        state.graph_rows.len()
    } else {
        state.commits.len()
    };

    ui.horizontal_top(|ui| {
        // Left commit graph list (virtualized)
        ui.vertical(|ui| {
            ui.set_width(left_w.max(0.0));

            if total_rows == 0 && !state.loading_list {
                empty_state(
                    ui,
                    "No commits found",
                    if state.search.is_empty() {
                        "This repository has no commits yet"
                    } else {
                        "Try a different search query or clear the filter"
                    },
                    None,
                );
                return;
            }

            let max_lane_seen = if use_graph_rows {
                let fp_matches = state.cached_graph_fingerprint.0 == state.graph_rows.len()
                    && state.cached_graph_fingerprint.1.as_deref()
                        == state.graph_rows.first().map(|r| r.commit.sha.as_str())
                    && state.cached_graph_fingerprint.2.as_deref()
                        == state.graph_rows.last().map(|r| r.commit.sha.as_str());
                if !fp_matches {
                    state.recompute_max_lane();
                }
                state.cached_max_lane
            } else {
                0
            };
            const MAX_LANES: usize = 6;
            const LANE_STEP: f32 = 13.0;
            let visible_lanes = (max_lane_seen + 1).clamp(1, MAX_LANES);
            let graph_w = ((visible_lanes as f32) * LANE_STEP + 14.0)
                .min((left_w * 0.36).max(24.0))
                .max(24.0);
            let row_h = 60.0;

            ScrollArea::vertical()
                .id_salt("history_commit_list")
                .max_height(available.y.max(120.0))
                .auto_shrink([false, false])
                .show_rows(ui, row_h, total_rows, |ui, range| {
                    let p = theme::of(ui);
                    for idx in range {
                        let (commit, parents, lane, color_idx, merge_in, outgoing, pass_through) =
                            if use_graph_rows {
                                let r = &state.graph_rows[idx];
                                (
                                    &r.commit,
                                    r.parents.as_slice(),
                                    r.lane,
                                    r.color_idx,
                                    r.merge_in_lanes.as_slice(),
                                    r.outgoing_edges.as_slice(),
                                    r.pass_through_lanes.as_slice(),
                                )
                            } else {
                                let c = &state.commits[idx];
                                (c, &[][..], 0usize, 0usize, &[][..], &[][..], &[][..])
                            };

                        let is_sel = state.selected_sha.as_deref() == Some(&commit.sha);
                        let is_merge = parents.len() > 1;
                        let is_head = commit.refs.iter().any(|r| r.starts_with("HEAD"));
                        let has_incoming = if use_graph_rows && idx > 0 {
                            let prev = &state.graph_rows[idx - 1];
                            prev.outgoing_edges.iter().any(|e| e.to_lane == lane)
                                || prev.pass_through_lanes.iter().any(|(l, _)| *l == lane)
                        } else {
                            !use_graph_rows && idx > 0
                        };

                        let row_w = ui.available_width().max(1.0);
                        let (row_rect, resp) =
                            ui.allocate_exact_size(vec2(row_w, row_h), Sense::click());

                        let bg = if is_sel {
                            p.bg_selected
                        } else if resp.hovered() {
                            p.bg_hover
                        } else {
                            Color32::TRANSPARENT
                        };
                        if bg != Color32::TRANSPARENT {
                            ui.painter().rect_filled(
                                row_rect,
                                CornerRadius::same(theme::RADIUS_SM),
                                bg,
                            );
                        }
                        if is_sel {
                            let bar = Rect::from_min_size(
                                pos2(row_rect.min.x, row_rect.min.y + 4.0),
                                vec2(2.0, (row_rect.height() - 8.0).max(4.0)),
                            );
                            ui.painter()
                                .rect_filled(bar, CornerRadius::same(1), p.accent);
                        }

                        // Paint graph lanes inside `graph_rect`
                        let graph_rect = Rect::from_min_size(row_rect.min, vec2(graph_w, row_h));
                        let painter = ui.painter().with_clip_rect(graph_rect);
                        let top_y = graph_rect.min.y;
                        let bot_y = graph_rect.max.y;
                        let cy = graph_rect.center().y;
                        let lane_x = |l: usize| -> f32 {
                            graph_rect.min.x + 11.0 + (l.min(MAX_LANES - 1) as f32) * LANE_STEP
                        };

                        // 1. Pass-through vertical rails
                        for &(pl, pc) in pass_through {
                            let x = lane_x(pl);
                            painter.line_segment(
                                [pos2(x, top_y), pos2(x, bot_y)],
                                Stroke::new(2.0, lane_color(p, pc)),
                            );
                        }

                        // 2. Incoming top rail into commit node
                        let node_x = lane_x(lane);
                        let node_col = lane_color(p, color_idx);
                        if has_incoming {
                            painter.line_segment(
                                [pos2(node_x, top_y), pos2(node_x, cy)],
                                Stroke::new(2.0, node_col),
                            );
                        }

                        // 3. Merge-in Bezier curves from extra lanes into commit node
                        for &(from_l, mc) in merge_in {
                            let fx = lane_x(from_l);
                            let stroke = Stroke::new(2.0, lane_color(p, mc));
                            painter.add(CubicBezierShape::from_points_stroke(
                                [
                                    pos2(fx, top_y),
                                    pos2(fx, cy),
                                    pos2(node_x, top_y + row_h * 0.3),
                                    pos2(node_x, cy),
                                ],
                                false,
                                Color32::TRANSPARENT,
                                stroke,
                            ));
                        }

                        // 4. Outgoing edges to parents
                        if use_graph_rows {
                            for edge in outgoing {
                                let fx = lane_x(edge.from_lane);
                                let tx = lane_x(edge.to_lane);
                                let stroke = Stroke::new(2.0, lane_color(p, edge.color_idx));
                                if edge.from_lane == edge.to_lane {
                                    painter.line_segment([pos2(fx, cy), pos2(tx, bot_y)], stroke);
                                } else {
                                    painter.add(CubicBezierShape::from_points_stroke(
                                        [
                                            pos2(fx, cy),
                                            pos2(fx, bot_y - 4.0),
                                            pos2(tx, cy + 4.0),
                                            pos2(tx, bot_y),
                                        ],
                                        false,
                                        Color32::TRANSPARENT,
                                        stroke,
                                    ));
                                }
                            }
                        } else if idx + 1 < total_rows {
                            painter.line_segment(
                                [pos2(node_x, cy), pos2(node_x, bot_y)],
                                Stroke::new(2.0, node_col),
                            );
                        }

                        // 5. Commit node circle (distinct HEAD ring & merge hollow ring)
                        let center = pos2(node_x, cy);
                        if is_head {
                            painter.circle_stroke(center, 6.2, Stroke::new(2.0, p.text_primary));
                            painter.circle_filled(center, 4.0, node_col);
                        } else if is_merge {
                            painter.circle_filled(center, 5.2, node_col);
                            painter.circle_filled(center, 2.3, p.bg_base);
                        } else {
                            painter.circle_filled(center, 4.2, node_col);
                            painter.circle_stroke(center, 4.2, Stroke::new(1.0, p.bg_base));
                        }

                        // Commit metadata to the right of the graph lanes
                        let text_rect = Rect::from_min_max(
                            pos2(row_rect.min.x + graph_w + 4.0, row_rect.min.y + 4.0),
                            pos2(row_rect.max.x - 8.0, row_rect.max.y - 4.0),
                        );
                        if text_rect.width() > 20.0 {
                            let mut child_ui = ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(text_rect)
                                    .layout(egui::Layout::top_down(egui::Align::LEFT)),
                            );
                            child_ui.spacing_mut().item_spacing.y = 1.0;
                            child_ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(&commit.short_sha)
                                        .size(11.0)
                                        .monospace()
                                        .strong()
                                        .color(p.accent),
                                );
                                for r in commit.refs.iter().take(2) {
                                    let (bg, fg) = if r.starts_with("HEAD") {
                                        (p.green_bg, p.green_fg)
                                    } else if r.starts_with("tag:") {
                                        (p.amber_bg, p.amber_fg)
                                    } else {
                                        (p.violet_bg, p.violet_fg)
                                    };
                                    pill(ui, r, bg, fg);
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(
                                            RichText::new(&commit.relative_date)
                                                .size(10.5)
                                                .color(p.text_muted),
                                        );
                                    },
                                );
                            });
                            child_ui.add(
                                egui::Label::new(
                                    RichText::new(&commit.subject).size(12.0).color(if is_sel {
                                        p.text_primary
                                    } else {
                                        p.text_body
                                    }),
                                )
                                .truncate(),
                            );
                            child_ui.label(
                                RichText::new(&commit.author)
                                    .size(10.5)
                                    .color(p.text_muted),
                            );
                        }

                        let resp = resp
                            .on_hover_text(format!(
                                "{}\n{} · {} ({})",
                                commit.subject, commit.author, commit.relative_date, commit.short_sha
                            ))
                            .on_hover_cursor(CursorIcon::PointingHand);

                        let sha_clone = commit.sha.clone();
                        if resp.clicked() {
                            state.selected_file_filter = None;
                            actions.push(UiAction::SelectCommit {
                                sha: sha_clone.clone(),
                                file_filter: None,
                            });
                        }

                        resp.context_menu(|ui| {
                            if ui.button("Checkout SHA (detached HEAD)").clicked() {
                                actions.push(UiAction::CheckoutCommit {
                                    sha: sha_clone.clone(),
                                });
                                ui.close();
                            }
                            if ui.button("Cherry-Pick Commit").clicked() {
                                actions.push(UiAction::CherryPickCommit {
                                    sha: sha_clone.clone(),
                                });
                                ui.close();
                            }
                            let revert_lbl = if is_merge {
                                "Revert Merge Commit (-m 1)..."
                            } else {
                                "Revert Commit..."
                            };
                            if ui.button(revert_lbl).clicked() {
                                actions.push(UiAction::RequestRevertCommit {
                                    sha: sha_clone.clone(),
                                    is_merge,
                                });
                                ui.close();
                            }
                            ui.separator();
                            if ui.button("Reset Soft (--soft)...").clicked() {
                                actions.push(UiAction::RequestResetToCommit {
                                    sha: sha_clone.clone(),
                                    mode: ResetMode::Soft,
                                });
                                ui.close();
                            }
                            if ui.button("Reset Mixed (--mixed)...").clicked() {
                                actions.push(UiAction::RequestResetToCommit {
                                    sha: sha_clone.clone(),
                                    mode: ResetMode::Mixed,
                                });
                                ui.close();
                            }
                            if ui.button("Reset Hard (--hard)...").clicked() {
                                actions.push(UiAction::RequestResetToCommit {
                                    sha: sha_clone.clone(),
                                    mode: ResetMode::Hard,
                                });
                                ui.close();
                            }
                            ui.separator();
                            if ui.button("Create Branch Here...").clicked() {
                                actions.push(UiAction::OpenCreateBranchAt {
                                    start_point: sha_clone.clone(),
                                });
                                ui.close();
                            }
                            if ui.button("Create Tag Here...").clicked() {
                                actions.push(UiAction::OpenCreateTagAt {
                                    target_ref: sha_clone.clone(),
                                });
                                ui.close();
                            }
                            if ui.button("Compare with HEAD").clicked() {
                                actions.push(UiAction::CompareRefs {
                                    base_ref: sha_clone.clone(),
                                    head_ref: "HEAD".to_string(),
                                    three_dot: true,
                                });
                                ui.close();
                            }
                            ui.separator();
                            if ui.button("Interactive Rebase from Here...").clicked() {
                                actions.push(UiAction::OpenInteractiveRebase {
                                    base_ref: Some(sha_clone.clone()),
                                });
                                ui.close();
                            }
                            if ui.button("Interactive Rebase from Root...").clicked() {
                                actions.push(UiAction::OpenInteractiveRebase { base_ref: None });
                                ui.close();
                            }
                            ui.separator();
                            if let Some(pending_bad) = state.bisect_pending_bad.clone() {
                                let lbl = format!(
                                    "Start Bisect (Bad: {}, Good: here)",
                                    short_sha(&pending_bad)
                                );
                                if ui.button(lbl).clicked() {
                                    state.bisect_pending_bad = None;
                                    actions.push(UiAction::StartBisect {
                                        bad: pending_bad,
                                        good: sha_clone.clone(),
                                        sync_submodules: state.bisect_sync_submodules,
                                    });
                                    ui.close();
                                }
                            } else if ui.button("Start Bisect (Bad: HEAD, Good: here)").clicked() {
                                actions.push(UiAction::StartBisect {
                                    bad: "HEAD".to_string(),
                                    good: sha_clone.clone(),
                                    sync_submodules: state.bisect_sync_submodules,
                                });
                                ui.close();
                            }
                            if ui.button("Mark as Bisect Bad (pick Good next)").clicked() {
                                state.bisect_pending_bad = Some(sha_clone.clone());
                                ui.close();
                            }
                            ui.separator();
                            if ui.button("Export .patch...").clicked() {
                                actions.push(UiAction::ExportFormatPatch {
                                    range_or_sha: sha_clone.clone(),
                                });
                                ui.close();
                            }
                            if ui.button("Export .bundle (up to here)...").clicked() {
                                actions.push(UiAction::ExportGitBundle {
                                    rev_range: sha_clone.clone(),
                                });
                                ui.close();
                            }
                            if ui.button("Copy Full SHA").clicked() {
                                ui.ctx().copy_text(sha_clone.clone());
                                ui.close();
                            }
                        });
                    }
                });
        });

        ui.add_space(8.0);

        // Right detail + power ops action bar + virtualized diff surface
        ui.vertical(|ui| {
            terminal_frame(ui).show(ui, |ui| {
                ui.set_min_size(vec2(right_w, right_h));
                ui.set_max_size(vec2(right_w, right_h));

            let Some(sha) = state.selected_sha.clone() else {
                empty_state(
                    ui,
                    "No commit selected",
                    "Select a commit on the left to inspect changed files, graph lineage, and actions",
                    None,
                );
                return;
            };

            let graph_row = state.graph_rows.iter().find(|r| r.commit.sha == sha);
            let summary = graph_row
                .map(|r| &r.commit)
                .or_else(|| state.commits.iter().find(|c| c.sha == sha));
            let is_merge = graph_row.is_some_and(|r| r.parents.len() > 1);
            let stats = diff_view::compute_diff_stats(&state.patch_text);

            // Clean metadata banner
            ui.horizontal_wrapped(|ui| {
                if let Some(c) = summary {
                    ui.add(
                        egui::Label::new(
                            RichText::new(&c.subject)
                                .size(13.0)
                                .strong()
                                .color(theme::of(ui).text_primary),
                        )
                        .truncate(),
                    )
                    .on_hover_text(&c.subject);
                    for r in c.refs.iter().take(3) {
                        pill(ui, r, theme::of(ui).violet_bg, theme::of(ui).violet_fg);
                    }
                    if is_merge {
                        pill(ui, "merge", theme::of(ui).cyan_bg, theme::of(ui).cyan_fg);
                    }
                } else {
                    ui.label(
                        RichText::new(&sha)
                            .size(12.0)
                            .monospace()
                            .strong()
                            .color(theme::of(ui).accent),
                    );
                }
            });

            ui.horizontal_wrapped(|ui| {
                let short = summary.map(|c| c.short_sha.as_str()).unwrap_or(&sha);
                ui.label(
                    RichText::new(short)
                        .size(11.5)
                        .monospace()
                        .color(theme::of(ui).accent),
                )
                .on_hover_text(&sha);
                if let Some(c) = summary {
                    ui.label(
                        RichText::new(format!("· {} · {}", c.author, c.relative_date))
                            .size(11.5)
                            .color(theme::of(ui).text_muted),
                    );
                }
                if let Some(sig) = state.signatures.get(&sha) {
                    let p = theme::of(ui);
                    let (bg, fg, badge) = match sig.status {
                        SigStatus::Good => (p.green_bg, p.green_fg, "✓ Verified"),
                        SigStatus::Bad | SigStatus::RevokedKey => {
                            (p.red_bg, p.red_fg, sig.status.label())
                        }
                        SigStatus::Unsigned => (p.bg_elevated, p.text_muted, "Unsigned"),
                        _ => (p.amber_bg, p.amber_fg, sig.status.label()),
                    };
                    let mut tip = format!("Status: {}", sig.status.label());
                    if !sig.signer.is_empty() {
                        tip.push_str(&format!("\nSigner: {}", sig.signer));
                    }
                    if !sig.key_id.is_empty() {
                        tip.push_str(&format!("\nKey ID: {}", sig.key_id));
                    }
                    if let Some(hint) = &sig.ssh_setup_hint {
                        tip.push_str(&format!("\nTip: {hint}"));
                    }
                    Frame::new()
                        .fill(bg)
                        .corner_radius(CornerRadius::same(theme::RADIUS_PILL))
                        .inner_margin(Margin::symmetric(7, 2))
                        .show(ui, |ui| {
                            ui.label(RichText::new(badge).size(10.5).strong().color(fg))
                                .on_hover_text(tip);
                        });
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !state.patch_text.is_empty()
                        && copy_icon_button(ui, "Copy patch to clipboard").clicked()
                    {
                        ui.ctx().copy_text(state.patch_text.clone());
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
                });
            });

            ui.add_space(4.0);

            // Commit Power Ops Action Bar
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if ghost_button(
                    ui,
                    RichText::new("Checkout")
                        .size(11.5)
                        .color(theme::of(ui).amber_fg),
                )
                .on_hover_text("Checkout this commit (detached HEAD)")
                .clicked()
                {
                    actions.push(UiAction::CheckoutCommit { sha: sha.clone() });
                }
                if ghost_button(
                    ui,
                    RichText::new("Cherry-Pick")
                        .size(11.5)
                        .color(theme::of(ui).accent),
                )
                .on_hover_text("Apply this commit onto current HEAD")
                .clicked()
                {
                    actions.push(UiAction::CherryPickCommit { sha: sha.clone() });
                }
                if ghost_button(
                    ui,
                    RichText::new("Revert")
                        .size(11.5)
                        .color(theme::of(ui).red_fg),
                )
                .on_hover_text(if is_merge {
                    "Revert merge commit using mainline parent (-m 1)"
                } else {
                    "Create a new commit reverting this commit"
                })
                .clicked()
                {
                    actions.push(UiAction::RequestRevertCommit {
                        sha: sha.clone(),
                        is_merge,
                    });
                }

                dropdown_menu_button(ui, "Reset", theme::of(ui).red_fg, 11.5, false, |ui| {
                        if ui.button("Soft (--soft, keep staged)").clicked() {
                            actions.push(UiAction::RequestResetToCommit {
                                sha: sha.clone(),
                                mode: ResetMode::Soft,
                            });
                            ui.close();
                        }
                        if ui.button("Mixed (--mixed, keep working tree)").clicked() {
                            actions.push(UiAction::RequestResetToCommit {
                                sha: sha.clone(),
                                mode: ResetMode::Mixed,
                            });
                            ui.close();
                        }
                        if ui.button("Hard (--hard, discard all changes)").clicked() {
                            actions.push(UiAction::RequestResetToCommit {
                                sha: sha.clone(),
                                mode: ResetMode::Hard,
                            });
                            ui.close();
                        }
                    },
                );

                if ghost_button(
                    ui,
                    RichText::new("Branch Here")
                        .size(11.5)
                        .color(theme::of(ui).green_fg),
                )
                .on_hover_text("Create a new branch starting at this commit")
                .clicked()
                {
                    actions.push(UiAction::OpenCreateBranchAt {
                        start_point: sha.clone(),
                    });
                }
                if ghost_button(
                    ui,
                    RichText::new("Tag Here")
                        .size(11.5)
                        .color(theme::of(ui).violet_fg),
                )
                .on_hover_text("Create a tag pointing to this commit")
                .clicked()
                {
                    actions.push(UiAction::OpenCreateTagAt {
                        target_ref: sha.clone(),
                    });
                }
                if ghost_button(
                    ui,
                    RichText::new("Compare w/ HEAD")
                        .size(11.5)
                        .color(theme::of(ui).cyan_fg),
                )
                .on_hover_text("Compare this commit against HEAD")
                .clicked()
                {
                    actions.push(UiAction::CompareRefs {
                        base_ref: sha.clone(),
                        head_ref: "HEAD".to_string(),
                        three_dot: true,
                    });
                }
                if ghost_button(
                    ui,
                    RichText::new("Rebase...")
                        .size(11.5)
                        .color(theme::of(ui).violet_fg),
                )
                .on_hover_text("Open visual interactive rebase starting from this commit")
                .clicked()
                {
                    actions.push(UiAction::OpenInteractiveRebase {
                        base_ref: Some(sha.clone()),
                    });
                }
                let bisect_tip = if let Some(pending_bad) = &state.bisect_pending_bad {
                    format!(
                        "Start git bisect (Bad: {}, Good: {})",
                        short_sha(pending_bad),
                        short_sha(&sha)
                    )
                } else {
                    format!("Start git bisect (Bad: HEAD, Good: {})", short_sha(&sha))
                };
                if ghost_button(
                    ui,
                    RichText::new("Bisect")
                        .size(11.5)
                        .color(theme::of(ui).amber_fg),
                )
                .on_hover_text(bisect_tip)
                .clicked()
                {
                    let bad = state
                        .bisect_pending_bad
                        .take()
                        .unwrap_or_else(|| "HEAD".to_string());
                    actions.push(UiAction::StartBisect {
                        bad,
                        good: sha.clone(),
                        sync_submodules: state.bisect_sync_submodules,
                    });
                }
                if ghost_button(
                    ui,
                    RichText::new("Copy SHA")
                        .size(11.5)
                        .color(theme::of(ui).text_secondary),
                )
                .on_hover_text(&sha)
                .clicked()
                {
                    ui.ctx().copy_text(sha.clone());
                }
            });

            // Changed files chip bar (bounded height so 50+ file commits never push diff off-screen)
            if !state.files.is_empty() {
                ui.add_space(6.0);
                hairline(ui);
                ui.add_space(6.0);
                ScrollArea::vertical()
                    .id_salt("history_files_chips")
                    .max_height(88.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            let all_active = state.selected_file_filter.is_none();
                            if ui
                                .selectable_label(
                                    all_active,
                                    RichText::new(format!("All files ({})", state.files.len()))
                                        .size(11.5),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                state.selected_file_filter = None;
                                actions.push(UiAction::SelectCommit {
                                    sha: sha.clone(),
                                    file_filter: None,
                                });
                            }
                            for f in &state.files {
                                let active =
                                    state.selected_file_filter.as_deref() == Some(&f.path);
                                let lbl = format!("{} {}", f.status, f.path);
                                let chip = ui
                                    .selectable_label(
                                        active,
                                        RichText::new(lbl).size(11.5).monospace(),
                                    )
                                    .on_hover_text(format!(
                                        "{}\nClick to filter diff · Right-click for Blame / File History",
                                        f.path
                                    ))
                                    .on_hover_cursor(CursorIcon::PointingHand);
                                if chip.clicked() {
                                    state.selected_file_filter = Some(f.path.clone());
                                    actions.push(UiAction::SelectCommit {
                                        sha: sha.clone(),
                                        file_filter: Some(f.path.clone()),
                                    });
                                }
                                let fpath = f.path.clone();
                                chip.context_menu(|ui| {
                                    if ui.button("Blame File").clicked() {
                                        actions.push(UiAction::OpenFileBlame {
                                            path: fpath.clone(),
                                            mode: FileInspectMode::Blame,
                                        });
                                        ui.close();
                                    }
                                    if ui.button("File History (--follow)").clicked() {
                                        actions.push(UiAction::OpenFileBlame {
                                            path: fpath.clone(),
                                            mode: FileInspectMode::FileHistory,
                                        });
                                        ui.close();
                                    }
                                    if ui.button("Open in Editor").clicked() {
                                        actions.push(UiAction::OpenFileInEditor {
                                            path: fpath.clone(),
                                            line: None,
                                        });
                                        ui.close();
                                    }
                                });
                            }
                        });
                    });

                if let Some(sel_file) = state.selected_file_filter.clone() {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(&sel_file)
                                .size(11.0)
                                .monospace()
                                .color(theme::of(ui).text_muted),
                        );
                        if ghost_button(
                            ui,
                            RichText::new("Blame")
                                .size(11.0)
                                .color(theme::of(ui).accent),
                        )
                        .clicked()
                        {
                            actions.push(UiAction::OpenFileBlame {
                                path: sel_file.clone(),
                                mode: FileInspectMode::Blame,
                            });
                        }
                        if ghost_button(
                            ui,
                            RichText::new("File History")
                                .size(11.0)
                                .color(theme::of(ui).violet_fg),
                        )
                        .clicked()
                        {
                            actions.push(UiAction::OpenFileBlame {
                                path: sel_file.clone(),
                                mode: FileInspectMode::FileHistory,
                            });
                        }
                    });
                }
            }

            ui.add_space(6.0);
            hairline(ui);
            ui.add_space(4.0);

            diff_view::show_diff_view_with_options(
                ui,
                "history_patch_view",
                &state.patch_text,
                "Empty patch",
                "No textual diff available for this commit or file filter",
                DiffRenderOptions {
                    file_path: state.selected_file_filter.as_deref(),
                    syntax_highlight,
                    ignore_whitespace: false,
                    search_query: "",
                },
            );
            });
        });
    });
}

fn show_reflog_subview(ui: &mut Ui, state: &HistoryUiState, actions: &mut Vec<UiAction>) {
    let p = theme::of(ui);
    ui.label(
        RichText::new(
            "Reflog Time-Machine — rescue lost commits or undo hard resets. Recovery actions strictly reference immutable commit SHAs.",
        )
        .size(11.5)
        .color(p.text_muted),
    );
    ui.add_space(6.0);

    if state.reflog.is_empty() && !state.loading_reflog {
        empty_state(
            ui,
            "No reflog entries",
            "No HEAD reflog entries were found for this repository.",
            None,
        );
        return;
    }

    let avail_h = ui.available_height().max(140.0);
    let row_h = 44.0;
    let total = state.reflog.len();

    ScrollArea::vertical()
        .id_salt("history_reflog_list")
        .max_height(avail_h)
        .auto_shrink([false, false])
        .show_rows(ui, row_h, total, |ui, range| {
            for idx in range {
                let entry = &state.reflog[idx];
                Frame::new()
                    .fill(p.bg_elevated)
                    .stroke(Stroke::new(1.0, p.border_subtle))
                    .corner_radius(CornerRadius::same(theme::RADIUS_SM))
                    .inner_margin(Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_width((ui.available_width() - 4.0).max(0.0));
                        ui.horizontal(|ui| {
                            pill(ui, &entry.selector, p.violet_bg, p.violet_fg);
                            ui.label(
                                RichText::new(&entry.short_sha)
                                    .size(11.5)
                                    .monospace()
                                    .strong()
                                    .color(p.accent),
                            )
                            .on_hover_text(&entry.sha);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&entry.action)
                                        .size(12.0)
                                        .color(p.text_primary),
                                )
                                .truncate(),
                            )
                            .on_hover_text(format!(
                                "{}\n{} ({})",
                                entry.action, entry.iso_date, entry.sha
                            ));

                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.menu_button(
                                        RichText::new("Reset ▾").size(11.5).color(p.red_fg),
                                        |ui| {
                                            if ui.button("Soft (--soft)...").clicked() {
                                                actions.push(UiAction::RequestResetToCommit {
                                                    sha: entry.sha.clone(),
                                                    mode: ResetMode::Soft,
                                                });
                                                ui.close();
                                            }
                                            if ui.button("Mixed (--mixed)...").clicked() {
                                                actions.push(UiAction::RequestResetToCommit {
                                                    sha: entry.sha.clone(),
                                                    mode: ResetMode::Mixed,
                                                });
                                                ui.close();
                                            }
                                            if ui.button("Hard (--hard)...").clicked() {
                                                actions.push(UiAction::RequestResetToCommit {
                                                    sha: entry.sha.clone(),
                                                    mode: ResetMode::Hard,
                                                });
                                                ui.close();
                                            }
                                        },
                                    );
                                    if ghost_button(
                                        ui,
                                        RichText::new("Checkout").size(11.5).color(p.amber_fg),
                                    )
                                    .on_hover_text(format!("Checkout {}", entry.sha))
                                    .clicked()
                                    {
                                        actions.push(UiAction::CheckoutCommit {
                                            sha: entry.sha.clone(),
                                        });
                                    }
                                    if ghost_button(
                                        ui,
                                        RichText::new("Rescue Branch").size(11.5).color(p.green_fg),
                                    )
                                    .on_hover_text(format!(
                                        "Create a new branch at immutable SHA {}",
                                        entry.sha
                                    ))
                                    .clicked()
                                    {
                                        actions.push(UiAction::OpenCreateBranchAt {
                                            start_point: entry.sha.clone(),
                                        });
                                    }
                                    ui.label(
                                        RichText::new(&entry.relative_date)
                                            .size(10.5)
                                            .color(p.text_muted),
                                    );
                                },
                            );
                        });
                    });
                ui.add_space(4.0);
            }
        });
}

fn show_compare_subview(
    ui: &mut Ui,
    state: &mut HistoryUiState,
    syntax_highlight: bool,
    actions: &mut Vec<UiAction>,
) {
    let p = theme::of(ui);

    // Ref comparison controls bar
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Base:").size(11.5).color(p.text_secondary));
        let base_resp = ui.add(
            egui::TextEdit::singleline(&mut state.compare.base_ref)
                .desired_width(130.0)
                .hint_text("HEAD~1 / branch / SHA"),
        );

        let mode_lbl = if state.compare.three_dot {
            "... (3-dot)"
        } else {
            ".. (2-dot)"
        };
        if ghost_button(ui, RichText::new(mode_lbl).size(11.5).monospace().color(p.cyan_fg))
            .on_hover_text(if state.compare.three_dot {
                "3-dot: changes on Head since merge-base with Base. Click to switch to 2-dot."
            } else {
                "2-dot: direct diff between Base and Head trees. Click to switch to 3-dot."
            })
            .clicked()
        {
            state.compare.three_dot = !state.compare.three_dot;
            actions.push(UiAction::RunRefCompare);
        }

        ui.label(RichText::new("Head:").size(11.5).color(p.text_secondary));
        let head_resp = ui.add(
            egui::TextEdit::singleline(&mut state.compare.head_ref)
                .desired_width(130.0)
                .hint_text("HEAD / branch / SHA"),
        );

        if ghost_button(ui, RichText::new("⇄").size(12.5).color(p.text_secondary))
            .on_hover_text("Swap Base and Head refs")
            .clicked()
        {
            std::mem::swap(&mut state.compare.base_ref, &mut state.compare.head_ref);
            actions.push(UiAction::RunRefCompare);
        }

        let enter_pressed = (base_resp.lost_focus() || head_resp.lost_focus())
            && ui.input(|i| i.key_pressed(Key::Enter));
        let can_run =
            !state.compare.base_ref.trim().is_empty() && !state.compare.head_ref.trim().is_empty();
        if primary_button(ui, "Compare", can_run).clicked() || (enter_pressed && can_run) {
            actions.push(UiAction::RunRefCompare);
        }

        if ghost_button(
            ui,
            RichText::new("Generate PR Summary")
                .size(11.5)
                .color(if can_run { p.violet_fg } else { p.text_muted }),
        )
        .on_hover_text(
            "Generate a deterministic Markdown PR/Release summary grouped by Conventional Commits + submodule pointers",
        )
        .clicked()
            && can_run
        {
            state.compare.pr_summary_open = true;
            state.compare.pr_summary_loading = true;
            state.compare.pr_summary_error = None;
            actions.push(UiAction::GeneratePrSummary {
                base_ref: state.compare.base_ref.trim().to_string(),
                head_ref: state.compare.head_ref.trim().to_string(),
            });
        }

        if ghost_button(
            ui,
            RichText::new("Export .patch...")
                .size(11.5)
                .color(if can_run { p.text_secondary } else { p.text_muted }),
        )
        .on_hover_text("Export Base..Head commits as a .patch file (git format-patch)")
        .clicked()
            && can_run
        {
            actions.push(UiAction::ExportFormatPatch {
                range_or_sha: format!(
                    "{}..{}",
                    state.compare.base_ref.trim(),
                    state.compare.head_ref.trim()
                ),
            });
        }

        if ghost_button(
            ui,
            RichText::new("Export .bundle...")
                .size(11.5)
                .color(if can_run { p.text_secondary } else { p.text_muted }),
        )
        .on_hover_text("Export Base..Head as an offline Git bundle")
        .clicked()
            && can_run
        {
            actions.push(UiAction::ExportGitBundle {
                rev_range: format!(
                    "{}..{}",
                    state.compare.base_ref.trim(),
                    state.compare.head_ref.trim()
                ),
            });
        }
    });

    ui.add_space(6.0);

    let available = ui.available_size();
    let left_w = (available.x * 0.30)
        .clamp(180.0, 320.0)
        .min((available.x - 180.0).max(150.0));
    let right_w = (available.x - left_w - 30.0).max(160.0);
    let body_h = (available.y - 22.0).max(140.0);

    ui.horizontal_top(|ui| {
        // Left changed files list
        ui.vertical(|ui| {
            ui.set_width(left_w.max(0.0));
            ScrollArea::vertical()
                .id_salt("history_compare_files")
                .max_height(available.y.max(120.0))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if state.compare.files.is_empty() && !state.compare.loading {
                        empty_state(
                            ui,
                            "No differences",
                            "Enter two refs above and click Compare to inspect differences.",
                            None,
                        );
                        return;
                    }

                    let all_active = state.compare.selected_file.is_none();
                    if ui
                        .selectable_label(
                            all_active,
                            RichText::new(format!("All files ({})", state.compare.files.len()))
                                .size(12.0)
                                .strong(),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        state.compare.selected_file = None;
                        actions.push(UiAction::SelectCompareFile(None));
                    }
                    ui.add_space(4.0);

                    for entry in &state.compare.files {
                        let active = state.compare.selected_file.as_deref() == Some(&entry.path);
                        let code_color = match entry.status.chars().next() {
                            Some('A') => p.green_fg,
                            Some('D') => p.red_fg,
                            Some('R') | Some('C') => p.violet_fg,
                            _ => p.amber_fg,
                        };
                        let hover = format!("{} {}", entry.status, entry.path);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(&entry.status)
                                    .size(11.0)
                                    .monospace()
                                    .strong()
                                    .color(code_color),
                            );
                            let resp = ui
                                .add(
                                    egui::Label::new(
                                        RichText::new(&entry.path).size(12.0).color(if active {
                                            p.accent
                                        } else {
                                            p.text_body
                                        }),
                                    )
                                    .truncate()
                                    .sense(Sense::click()),
                                )
                                .on_hover_text(&hover)
                                .on_hover_cursor(CursorIcon::PointingHand);
                            if resp.clicked() {
                                state.compare.selected_file = Some(entry.path.clone());
                                actions.push(UiAction::SelectCompareFile(Some(entry.path.clone())));
                            }
                        });
                    }
                });
        });

        ui.add_space(8.0);

        // Right diff surface
        ui.vertical(|ui| {
            terminal_frame(ui).show(ui, |ui| {
                ui.set_min_size(vec2(right_w, body_h));
                ui.set_max_size(vec2(right_w, body_h));

                diff_view::show_diff_view_with_options(
                    ui,
                    "history_compare_diff_view",
                    &state.compare.diff_text,
                    "No diff output",
                    "Select a file or run Compare to inspect differences between refs",
                    DiffRenderOptions {
                        file_path: state.compare.selected_file.as_deref(),
                        syntax_highlight,
                        ignore_whitespace: false,
                        search_query: "",
                    },
                );
            });
        });
    });

    if state.compare.pr_summary_open {
        show_pr_summary_window(ui.ctx(), state, actions);
    }
}

fn show_pr_summary_window(
    ctx: &egui::Context,
    state: &mut HistoryUiState,
    actions: &mut Vec<UiAction>,
) {
    let mut should_close = false;
    let p = theme::palette(ctx);
    let modal_w = (ctx.content_rect().width() - 40.0).clamp(320.0, 600.0);
    let scroll_h = (ctx.content_rect().height() - 220.0).clamp(160.0, 360.0);

    let modal_resp = egui::Modal::new(egui::Id::unique("pr_release_summary_modal"))
        .backdrop_color(theme::palette(ctx).bg_scrim)
        .frame(modal_frame(ctx))
        .show(ctx, |ui| {
            ui.set_width(modal_w);
            let sub = format!(
                "{} → {}",
                state.compare.base_ref.trim(),
                state.compare.head_ref.trim()
            );
            if modal_header(ui, "PR & Release Summary (Markdown)", Some(&sub), true) {
                should_close = true;
            }

            if state.compare.pr_summary_loading {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        RichText::new("Generating deterministic Markdown summary...")
                            .size(12.0)
                            .color(p.text_secondary),
                    );
                });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ghost_button(
                            ui,
                            RichText::new("Close").size(12.0).color(p.text_secondary),
                        )
                        .clicked()
                        {
                            should_close = true;
                        }
                    });
                });
            } else if let Some(err) = &state.compare.pr_summary_error {
                pill(ui, err, p.red_bg, p.red_fg);
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ghost_button(
                            ui,
                            RichText::new("Close").size(12.0).color(p.text_secondary),
                        )
                        .clicked()
                        {
                            should_close = true;
                        }
                    });
                });
            } else if let Some(md) = &state.compare.pr_summary {
                let inner_w = (modal_w - 28.0).max(260.0);
                terminal_frame(ui).show(ui, |ui| {
                    ui.set_min_size(vec2(inner_w, scroll_h.min(260.0)));
                    ScrollArea::vertical()
                        .id_salt("pr_summary_md_scroll")
                        .max_height(scroll_h)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.add(
                                egui::TextEdit::multiline(&mut md.clone())
                                    .frame(Frame::NONE)
                                    .font(egui::TextStyle::Monospace)
                                    .desired_width(f32::INFINITY)
                                    .interactive(false),
                            );
                        });
                });

                let recently_copied = state
                    .compare
                    .pr_copied_at
                    .is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(2));
                if recently_copied {
                    ctx.request_repaint_after(std::time::Duration::from_millis(250));
                }

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if recently_copied {
                        pill(ui, "Copied!", p.green_bg, p.green_fg);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if primary_button(
                            ui,
                            if recently_copied {
                                "Copied!"
                            } else {
                                "Copy Markdown"
                            },
                            true,
                        )
                        .clicked()
                        {
                            ctx.copy_text(md.clone());
                            state.compare.pr_copied_at = Some(std::time::Instant::now());
                        }
                        if ghost_button(
                            ui,
                            RichText::new("Export .md...").size(12.0).color(p.accent),
                        )
                        .clicked()
                        {
                            actions.push(UiAction::ExportPrSummaryMarkdown(md.clone()));
                        }
                        if ghost_button(
                            ui,
                            RichText::new("Close").size(12.0).color(p.text_secondary),
                        )
                        .clicked()
                        {
                            should_close = true;
                        }
                    });
                });
            }
        });

    if should_close || modal_resp.should_close() {
        state.compare.pr_summary_open = false;
        state.compare.pr_copied_at = None;
    }
}
