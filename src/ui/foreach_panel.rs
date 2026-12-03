use crate::config::{CommandPreset, HistoryEntry, WorkflowPipeline};
use crate::git::{LogStream, ShellMode};
use crate::runner::ForeachRunState;
use crate::runner::pipeline::{PipelineRunState, StepStatus};
use crate::ui::export::ExportFormat;
use crate::ui::{
    UiAction, copy_icon_button, danger_button, dropdown_menu_button, empty_state, ghost_button,
    kbd_badge, pill, primary_button, segmented_control, shell_short_label, status_dot,
    target_status_dot, target_status_pill, terminal_frame, theme,
};
use egui::{
    Color32, CornerRadius, CursorIcon, FontFamily, FontId, Frame, Margin, Rect, RichText,
    ScrollArea, Sense, Stroke, Ui, pos2, vec2,
};

/// Char-boundary-safe string truncation for UI previews (never panics on multi-byte UTF-8).
pub fn truncate_preview(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{prefix}...")
    } else {
        prefix
    }
}

fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    let n = needle.as_bytes();
    if n.is_empty() {
        return true;
    }
    let h = haystack.as_bytes();
    if n.len() > h.len() {
        return false;
    }
    h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
}

pub fn log_matches_filter(filter: &str, text: &str, target_id: Option<&str>) -> bool {
    let filter = filter.trim();
    if filter.is_empty() {
        return true;
    }
    contains_ignore_ascii_case(text, filter)
        || target_id.is_some_and(|tid| contains_ignore_ascii_case(tid, filter))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LogFilterCacheKey {
    run_id: u64,
    total_lines: usize,
    truncated_lines: usize,
    active_filter: String,
    selected_target_id: Option<String>,
    combined_mode: bool,
    step_idx: Option<usize>,
}

impl LogFilterCacheKey {
    #[allow(clippy::too_many_arguments)]
    fn matches(
        &self,
        run_id: u64,
        total_lines: usize,
        truncated_lines: usize,
        active_filter: &str,
        selected_target_id: Option<&str>,
        combined_mode: bool,
        step_idx: Option<usize>,
    ) -> bool {
        self.run_id == run_id
            && self.total_lines == total_lines
            && self.truncated_lines == truncated_lines
            && self.combined_mode == combined_mode
            && self.step_idx == step_idx
            && self.active_filter == active_filter
            && self.selected_target_id.as_deref() == selected_target_id
    }
}

#[derive(Debug, Default)]
struct MatchedIndicesCache {
    key: Option<LogFilterCacheKey>,
    indices: Vec<usize>,
}

impl MatchedIndicesCache {
    #[allow(clippy::too_many_arguments)]
    fn get_or_update_target(
        &mut self,
        run_id: u64,
        step_idx: Option<usize>,
        target_id: &str,
        lines: &std::collections::VecDeque<crate::git::LogLine>,
        truncated_lines: usize,
        active_filter: &str,
    ) -> &[usize] {
        let hit = self.key.as_ref().is_some_and(|k| {
            k.matches(
                run_id,
                lines.len(),
                truncated_lines,
                active_filter,
                Some(target_id),
                false,
                step_idx,
            )
        });
        if !hit {
            self.indices.clear();
            for (i, l) in lines.iter().enumerate() {
                if log_matches_filter(active_filter, &l.text, None) {
                    self.indices.push(i);
                }
            }
            self.key = Some(LogFilterCacheKey {
                run_id,
                total_lines: lines.len(),
                truncated_lines,
                active_filter: active_filter.to_string(),
                selected_target_id: Some(target_id.to_string()),
                combined_mode: false,
                step_idx,
            });
        }
        &self.indices
    }

    fn get_or_update_combined(
        &mut self,
        run_id: u64,
        step_idx: Option<usize>,
        combined_log: &std::collections::VecDeque<(String, crate::git::LogLine)>,
        truncated_lines: usize,
        active_filter: &str,
    ) -> &[usize] {
        let hit = self.key.as_ref().is_some_and(|k| {
            k.matches(
                run_id,
                combined_log.len(),
                truncated_lines,
                active_filter,
                None,
                true,
                step_idx,
            )
        });
        if !hit {
            self.indices.clear();
            for (i, (tid, l)) in combined_log.iter().enumerate() {
                if log_matches_filter(active_filter, &l.text, Some(tid)) {
                    self.indices.push(i);
                }
            }
            self.key = Some(LogFilterCacheKey {
                run_id,
                total_lines: combined_log.len(),
                truncated_lines,
                active_filter: active_filter.to_string(),
                selected_target_id: None,
                combined_mode: true,
                step_idx,
            });
        }
        &self.indices
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputViewMode {
    PerSubmodule,
    Combined,
}

pub enum ActiveRunRef<'a> {
    Single(&'a ForeachRunState),
    Pipeline(&'a PipelineRunState),
}

pub struct ForeachUiState {
    pub command: String,
    pub shell: ShellMode,
    pub parallel: bool,
    pub max_workers: usize,
    pub stop_on_error: bool,
    pub view_mode: OutputViewMode,
    pub selected_output_target: Option<String>,
    pub selected_pipeline_step: Option<usize>,
    pub auto_scroll: bool,
    pub log_filter: String,
    pub active_preset_requires_confirm: bool,
    matched_indices_cache: MatchedIndicesCache,
}

impl ForeachUiState {
    pub fn new(default_shell: ShellMode, default_concurrency: usize) -> Self {
        Self {
            command: "git status -sb".into(),
            shell: default_shell,
            parallel: true,
            max_workers: default_concurrency.max(1),
            stop_on_error: false,
            view_mode: OutputViewMode::PerSubmodule,
            selected_output_target: None,
            selected_pipeline_step: None,
            auto_scroll: true,
            log_filter: String::new(),
            active_preset_requires_confirm: false,
            matched_indices_cache: MatchedIndicesCache::default(),
        }
    }
}

/// Sleek Spotlight/Raycast-style single-bar command runner with focus ring & responsive layout.
#[allow(clippy::too_many_arguments)]
pub fn show_foreach_command_bar(
    ui: &mut Ui,
    state: &mut ForeachUiState,
    presets: &[CommandPreset],
    workflows: &[WorkflowPipeline],
    history: &[HistoryEntry],
    target_count: usize,
    is_running: bool,
    actions: &mut Vec<UiAction>,
) {
    let cmd_id = egui::Id::unique("foreach_cmd_input");
    let cmd_focused = ui.memory(|m| m.has_focus(cmd_id));

    Frame::new()
        .fill(theme::of(ui).bg_elevated)
        .stroke(Stroke::new(
            1.0,
            if cmd_focused {
                theme::of(ui).accent
            } else {
                theme::of(ui).border_strong
            },
        ))
        .corner_radius(CornerRadius::same(theme::RADIUS_LG))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 0.0);

                // Inline compact shell selector pill
                dropdown_menu_button(
                    ui,
                    shell_short_label(state.shell),
                    theme::of(ui).accent,
                    12.0,
                    true,
                    |ui| {
                        for m in ShellMode::ALL {
                            if ui.selectable_label(state.shell == m, m.label()).clicked() {
                                state.shell = m;
                                ui.close();
                            }
                        }
                    },
                );

                // Right-aligned controls rendered first via right_to_left so the command TextEdit
                // cleanly fills all remaining space at every viewport width without clipping!
                let bar_avail = ui.available_width();
                let confirm_reserve = if state.active_preset_requires_confirm {
                    76.0
                } else {
                    0.0
                };
                let right_reserve = 252.0 + confirm_reserve;
                let input_w = (bar_avail - right_reserve).max(140.0);

                let resp = ui.add(
                    egui::TextEdit::singleline(&mut state.command)
                        .id(cmd_id)
                        .frame(Frame::NONE)
                        .align(egui::Align2::LEFT_CENTER)
                        .font(egui::TextStyle::Monospace)
                        .hint_text(
                            RichText::new(
                                "Command across submodules  ({name}, {sm_path}, {tracked_branch})",
                            )
                            .color(theme::of(ui).text_muted),
                        )
                        .desired_width(input_w),
                );
                if resp.changed() {
                    state.active_preset_requires_confirm = false;
                }
                let ctrl_enter_focused = resp.has_focus()
                    && ui.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Enter));
                let plain_enter_submitted = resp.lost_focus()
                    && ui.input(|i| !i.modifiers.ctrl && i.key_pressed(egui::Key::Enter));
                if (ctrl_enter_focused || plain_enter_submitted) && !is_running {
                    actions.push(UiAction::RunForeach { dry_run: false });
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // Primary Run / Stop button
                    if is_running {
                        if danger_button(ui, "■ Stop").clicked() {
                            actions.push(UiAction::CancelForeach);
                        }
                    } else {
                        let enabled = target_count > 0 && !state.command.trim().is_empty();
                        if primary_button(ui, &format!("Run ({target_count})"), enabled)
                            .on_hover_text("Run across target submodules (Ctrl+Enter)")
                            .clicked()
                        {
                            actions.push(UiAction::RunForeach { dry_run: false });
                        }
                    }

                    // Compact execution options popover
                    let mode_tag = if state.parallel {
                        format!("∥×{}", state.max_workers)
                    } else {
                        "seq".into()
                    };
                    dropdown_menu_button(
                        ui,
                        &mode_tag,
                        theme::of(ui).text_secondary,
                        12.0,
                        false,
                        |ui| {
                            ui.label(
                                RichText::new("Execution Mode")
                                    .size(11.5)
                                    .color(theme::of(ui).text_muted),
                            );
                            ui.checkbox(&mut state.parallel, "Parallel execution");
                            if state.parallel {
                                ui.horizontal(|ui| {
                                    ui.label("Workers:");
                                    ui.add(
                                        egui::DragValue::new(&mut state.max_workers)
                                            .range(1..=16),
                                    );
                                });
                            } else {
                                ui.checkbox(&mut state.stop_on_error, "Stop on first error");
                            }
                            ui.separator();
                            if ui
                                .add_enabled(
                                    !is_running && target_count > 0,
                                    egui::Button::new("Dry Run (preview only)"),
                                )
                                .clicked()
                            {
                                actions.push(UiAction::RunForeach { dry_run: true });
                                ui.close();
                            }
                        },
                    );

                    // Combined Workflows, Presets & History popover
                    dropdown_menu_button(
                        ui,
                        "Presets",
                        theme::of(ui).text_secondary,
                        12.0,
                        false,
                        |ui| {
                            ui.set_min_width(275.0);

                            // Multi-step workflows
                            if !workflows.is_empty() {
                                ui.label(
                                    RichText::new("MULTI-STEP WORKFLOWS")
                                        .size(10.5)
                                        .color(theme::of(ui).violet_fg),
                                );
                                for wf in workflows {
                                    let lbl = format!("▶ {}  ({} steps)", wf.name, wf.steps.len());
                                    if ui
                                        .add_enabled(
                                            !is_running && target_count > 0,
                                            egui::Button::selectable(false, lbl),
                                        )
                                        .on_hover_text(&wf.description)
                                        .clicked()
                                    {
                                        actions.push(UiAction::RunWorkflow {
                                            pipeline: wf.clone(),
                                            dry_run: false,
                                        });
                                        ui.close();
                                    }
                                }
                                if ui.button("Manage workflows...").clicked() {
                                    actions.push(UiAction::OpenWorkflowEditor(None));
                                    ui.close();
                                }
                                ui.separator();
                            }

                            // Single-command presets
                            ui.label(
                                RichText::new("PRESETS")
                                    .size(10.5)
                                    .color(theme::of(ui).text_muted),
                            );
                            for p in presets {
                                let lbl = if p.requires_confirmation {
                                    format!("! {}", p.name)
                                } else {
                                    p.name.clone()
                                };
                                if ui
                                    .selectable_label(false, lbl)
                                    .on_hover_text(format!("{}\n{}", p.description, p.command))
                                    .clicked()
                                {
                                    actions.push(UiAction::ApplyPreset(p.clone()));
                                    ui.close();
                                }
                            }

                            ui.separator();
                            if ui.button("Save current as preset...").clicked() {
                                let draft = CommandPreset {
                                    id: format!("custom-{}", chrono::Utc::now().timestamp_millis()),
                                    name: String::new(),
                                    description: String::new(),
                                    command: state.command.clone(),
                                    shell: state.shell,
                                    parallel: state.parallel,
                                    stop_on_error: state.stop_on_error,
                                    requires_confirmation: false,
                                    builtin: false,
                                };
                                actions.push(UiAction::OpenPresetEditor(Some(draft)));
                                ui.close();
                            }
                            if ui.button("Manage presets...").clicked() {
                                actions.push(UiAction::OpenPresetEditor(None));
                                ui.close();
                            }

                            if !history.is_empty() {
                                ui.separator();
                                ui.label(
                                    RichText::new("RECENT COMMANDS")
                                        .size(10.5)
                                        .color(theme::of(ui).text_muted),
                                );
                                for h in history.iter().take(8) {
                                    let preview = truncate_preview(&h.command, 38);
                                    let lbl =
                                        format!("[{}] {}", shell_short_label(h.shell), preview);
                                    if ui
                                        .selectable_label(
                                            false,
                                            RichText::new(lbl)
                                                .size(11.5)
                                                .monospace()
                                                .color(theme::of(ui).text_secondary),
                                        )
                                        .clicked()
                                    {
                                        state.command = h.command.clone();
                                        state.shell = h.shell;
                                        state.active_preset_requires_confirm = false;
                                        ui.close();
                                    }
                                }
                            }
                        },
                    );

                    // Subtle visual badge when destructive confirmation is armed
                    if state.active_preset_requires_confirm {
                        Frame::new()
                            .fill(theme::of(ui).amber_bg)
                            .corner_radius(CornerRadius::same(theme::RADIUS_PILL))
                            .inner_margin(Margin::symmetric(7, 2))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new("! confirm")
                                        .size(10.5)
                                        .strong()
                                        .color(theme::of(ui).amber_fg),
                                )
                                .on_hover_text(
                                    "Destructive preset — confirmation will be requested before running",
                                );
                            });
                    }
                });
            });
        });
}

pub fn show_foreach_output_tab(
    ui: &mut Ui,
    state: &mut ForeachUiState,
    active_run: Option<ActiveRunRef<'_>>,
    actions: &mut Vec<UiAction>,
) {
    let Some(active_run) = active_run else {
        empty_state(
            ui,
            "Ready to run across submodules",
            "Pick a workflow or preset above, enter any command, or press Ctrl+K to search actions.",
            None,
        );
        ui.add_space(14.0);
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new("CLICK TO INSERT TEMPLATE VARIABLE")
                    .size(10.0)
                    .strong()
                    .color(theme::of(ui).text_muted),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let vars = [
                    ("{name}", "Submodule logical name"),
                    ("{sm_path}", "Submodule relative path"),
                    ("{sha1}", "Current commit SHA"),
                    ("{toplevel}", "Root repository path"),
                    ("{tracked_branch}", "Tracked branch in .gitmodules"),
                ];
                let approx_w = 430.0;
                let pad = ((ui.available_width() - approx_w) * 0.5).max(0.0);
                ui.add_space(pad);
                for (tok, tip) in vars {
                    let btn = egui::Button::new(
                        RichText::new(tok)
                            .size(11.5)
                            .monospace()
                            .color(theme::of(ui).text_secondary),
                    )
                    .fill(theme::of(ui).bg_elevated)
                    .stroke(Stroke::new(1.0, theme::of(ui).border_subtle))
                    .corner_radius(CornerRadius::same(theme::RADIUS_SM));
                    if ui
                        .add(btn)
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(format!("{tip} — click to append to command"))
                        .clicked()
                    {
                        if !state.command.is_empty() && !state.command.ends_with(' ') {
                            state.command.push(' ');
                        }
                        state.command.push_str(tok);
                        state.active_preset_requires_confirm = false;
                    }
                }
            });

            ui.add_space(16.0);
            ui.horizontal(|ui| {
                let hint_w = 240.0;
                let pad = ((ui.available_width() - hint_w) * 0.5).max(0.0);
                ui.add_space(pad);
                kbd_badge(ui, "Ctrl+Enter");
                ui.label(
                    RichText::new("Run")
                        .size(11.5)
                        .color(theme::of(ui).text_muted),
                );
                ui.add_space(12.0);
                kbd_badge(ui, "Ctrl+K");
                ui.label(
                    RichText::new("Command Palette")
                        .size(11.5)
                        .color(theme::of(ui).text_muted),
                );
            });
        });
        return;
    };

    match active_run {
        ActiveRunRef::Single(run) => {
            show_single_run_output(ui, state, run, None, None, actions);
        }
        ActiveRunRef::Pipeline(pipe) => {
            // Horizontal Workflow Stepper Strip
            let selected_idx = state
                .selected_pipeline_step
                .filter(|&i| i < pipe.steps.len())
                .unwrap_or(pipe.active_step_idx.min(pipe.steps.len().saturating_sub(1)));

            Frame::new()
                .fill(theme::of(ui).bg_elevated)
                .stroke(Stroke::new(1.0, theme::of(ui).border_subtle))
                .corner_radius(CornerRadius::same(theme::RADIUS_MD))
                .inner_margin(Margin::symmetric(10, 7))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        pill(
                            ui,
                            &pipe.pipeline_name,
                            theme::of(ui).violet_bg,
                            theme::of(ui).violet_fg,
                        );
                        ui.label(
                            RichText::new(format!("{:.2}s", pipe.elapsed().as_secs_f32()))
                                .size(11.5)
                                .monospace()
                                .color(theme::of(ui).text_muted),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.menu_button(
                                RichText::new("Export ▾")
                                    .size(11.5)
                                    .color(theme::of(ui).text_secondary),
                                |ui| {
                                    if ui.button("Export Markdown (.md)...").clicked() {
                                        actions.push(UiAction::ExportRunReport(
                                            ExportFormat::Markdown,
                                        ));
                                        ui.close();
                                    }
                                    if ui.button("Export JSON (.json)...").clicked() {
                                        actions.push(UiAction::ExportRunReport(ExportFormat::Json));
                                        ui.close();
                                    }
                                },
                            );
                            if ghost_button(
                                ui,
                                RichText::new("Copy all steps")
                                    .size(11.5)
                                    .color(theme::of(ui).text_secondary),
                            )
                            .clicked()
                            {
                                ui.ctx().copy_text(pipe.format_all_logs());
                            }
                        });
                    });
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        for (idx, st) in pipe.steps.iter().enumerate() {
                            if idx > 0 {
                                ui.label(RichText::new("›").color(theme::of(ui).text_muted));
                            }
                            let is_sel = idx == selected_idx;
                            let dot_col = match st.status {
                                StepStatus::Pending => theme::of(ui).text_muted,
                                StepStatus::Running => theme::of(ui).accent,
                                StepStatus::Succeeded => theme::of(ui).green_fg,
                                StepStatus::Failed => theme::of(ui).red_fg,
                                StepStatus::Skipped | StepStatus::Cancelled => {
                                    theme::of(ui).amber_fg
                                }
                            };
                            let c = st.foreach_state.counts();

                            let mut step_prep = Frame::new()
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
                                .inner_margin(Margin::symmetric(8, 4))
                                .begin(ui);

                            let mut step_clicked = false;
                            step_prep.content_ui.horizontal(|ui| {
                                status_dot(ui, dot_col, st.status.label());
                                let lbl = format!("{}. {}", idx + 1, st.step.name);
                                let r = ui
                                    .add(
                                        egui::Label::new(RichText::new(lbl).size(12.0).color(
                                            if is_sel {
                                                theme::of(ui).text_primary
                                            } else {
                                                theme::of(ui).text_secondary
                                            },
                                        ))
                                        .sense(Sense::click()),
                                    )
                                    .on_hover_cursor(CursorIcon::PointingHand);
                                if r.clicked() {
                                    step_clicked = true;
                                }
                                if c.total > 0 {
                                    ui.label(
                                        RichText::new(format!("{}/{}", c.passed, c.total))
                                            .size(10.5)
                                            .monospace()
                                            .color(theme::of(ui).text_muted),
                                    );
                                }
                            });

                            let step_rect =
                                step_prep.frame.widget_rect(step_prep.content_ui.min_rect());
                            if !is_sel && ui.rect_contains_pointer(step_rect) {
                                step_prep.frame.fill = theme::of(ui).bg_hover;
                                step_prep.frame.stroke =
                                    Stroke::new(1.0, theme::of(ui).border_subtle);
                            }
                            let _ = step_prep.end(ui);
                            if step_clicked {
                                state.selected_pipeline_step = Some(idx);
                            }
                        }
                    });
                });

            ui.add_space(8.0);

            if let Some(step_state) = pipe.steps.get(selected_idx) {
                let cond_note = format!(
                    "Condition: {} · Command: {}",
                    step_state.step.condition.label(),
                    step_state.step.command
                );
                show_single_run_output(
                    ui,
                    state,
                    &step_state.foreach_state,
                    Some(&cond_note),
                    Some(selected_idx),
                    actions,
                );
            }
        }
    }
}

fn show_single_run_output(
    ui: &mut Ui,
    state: &mut ForeachUiState,
    run: &ForeachRunState,
    step_note: Option<&str>,
    step_idx: Option<usize>,
    actions: &mut Vec<UiAction>,
) {
    let counts = run.counts();
    let elapsed_s = run.elapsed().as_secs_f32();

    // Minimal summary & controls strip
    ui.horizontal(|ui| {
        if run.dry_run {
            pill(ui, "dry run", theme::of(ui).accent_bg, theme::of(ui).accent);
        }
        pill(
            ui,
            &format!("{} / {} ok", counts.passed, counts.total),
            theme::of(ui).green_bg,
            theme::of(ui).green_fg,
        );
        if counts.failed > 0 {
            pill(
                ui,
                &format!("{} failed", counts.failed),
                theme::of(ui).red_bg,
                theme::of(ui).red_fg,
            );
        }
        if counts.running > 0 {
            pill(
                ui,
                &format!("{} running", counts.running),
                theme::of(ui).accent_bg,
                theme::of(ui).accent,
            );
        }
        ui.label(
            RichText::new(format!("{elapsed_s:.2}s"))
                .size(11.5)
                .monospace()
                .color(theme::of(ui).text_muted),
        );

        ui.add_space(6.0);

        segmented_control(
            ui,
            &mut state.view_mode,
            &[
                (OutputViewMode::PerSubmodule, "Split"),
                (OutputViewMode::Combined, "Combined"),
            ],
        );

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.menu_button(
                RichText::new("Export ▾")
                    .size(11.5)
                    .color(theme::of(ui).text_secondary),
                |ui| {
                    if ui.button("Export Markdown (.md)...").clicked() {
                        actions.push(UiAction::ExportRunReport(ExportFormat::Markdown));
                        ui.close();
                    }
                    if ui.button("Export JSON (.json)...").clicked() {
                        actions.push(UiAction::ExportRunReport(ExportFormat::Json));
                        ui.close();
                    }
                },
            );
            // Filter logs input with clear `×` button
            Frame::new()
                .fill(theme::of(ui).bg_elevated)
                .stroke(Stroke::new(1.0, theme::of(ui).border_subtle))
                .corner_radius(CornerRadius::same(theme::RADIUS_SM))
                .inner_margin(Margin::symmetric(7, 3))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        let clear_w = if state.log_filter.is_empty() {
                            0.0
                        } else {
                            18.0
                        };
                        ui.add(
                            egui::TextEdit::singleline(&mut state.log_filter)
                                .frame(Frame::NONE)
                                .align(egui::Align2::LEFT_CENTER)
                                .hint_text(
                                    RichText::new("Filter logs...").color(theme::of(ui).text_muted),
                                )
                                .desired_width(132.0 - clear_w),
                        );
                        if !state.log_filter.is_empty()
                            && ghost_button(
                                ui,
                                RichText::new("×")
                                    .size(12.0)
                                    .color(theme::of(ui).text_muted),
                            )
                            .on_hover_text("Clear log filter")
                            .clicked()
                        {
                            state.log_filter.clear();
                        }
                    });
                });

            // Auto-scroll toggle pill
            let scroll_btn = egui::Button::new(RichText::new("Auto-scroll").size(11.5).color(
                if state.auto_scroll {
                    theme::of(ui).accent
                } else {
                    theme::of(ui).text_muted
                },
            ))
            .fill(if state.auto_scroll {
                theme::of(ui).accent_bg
            } else {
                Color32::TRANSPARENT
            })
            .stroke(if state.auto_scroll {
                Stroke::new(1.0, theme::of(ui).accent_border)
            } else {
                Stroke::new(1.0, theme::of(ui).border_subtle)
            })
            .corner_radius(CornerRadius::same(theme::RADIUS_SM));
            if ui
                .add(scroll_btn)
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text("Automatically follow new output lines")
                .clicked()
            {
                state.auto_scroll = !state.auto_scroll;
            }

            if copy_icon_button(ui, "Copy all target logs to clipboard").clicked() {
                ui.ctx().copy_text(run.format_all_logs());
            }

            if step_note.is_none()
                && !run.is_running()
                && counts.failed > 0
                && ghost_button(
                    ui,
                    RichText::new(format!("Rerun failed ({})", counts.failed))
                        .color(theme::of(ui).amber_fg),
                )
                .clicked()
            {
                actions.push(UiAction::RerunFailedOnly);
            }
        });
    });

    if let Some(note) = step_note {
        ui.add_space(3.0);
        ui.label(
            RichText::new(note)
                .size(11.5)
                .monospace()
                .color(theme::of(ui).text_muted),
        );
    }

    ui.add_space(8.0);

    if run.targets.is_empty() {
        empty_state(
            ui,
            "Step skipped",
            "No submodules matched this step's condition.",
            None,
        );
        return;
    }

    let code_font = FontId::new(12.0, FontFamily::Monospace);
    let gutter_font = FontId::new(10.5, FontFamily::Monospace);
    let row_h = 18.0;

    match state.view_mode {
        OutputViewMode::PerSubmodule => {
            if state
                .selected_output_target
                .as_deref()
                .is_none_or(|id| !run.targets.iter().any(|t| t.target.id == id))
            {
                state.selected_output_target = run.targets.first().map(|t| t.target.id.clone());
            }

            let available = ui.available_size();
            let list_width = (available.x * 0.27).clamp(180.0, 260.0);

            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(list_width);
                    ScrollArea::vertical()
                        .id_salt("foreach_target_list")
                        .max_height(available.y)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for tr in &run.targets {
                                let is_sel =
                                    state.selected_output_target.as_deref() == Some(&tr.target.id);
                                let mut row_prep = Frame::new()
                                    .fill(if is_sel {
                                        theme::of(ui).bg_selected
                                    } else {
                                        Color32::TRANSPARENT
                                    })
                                    .corner_radius(CornerRadius::same(theme::RADIUS_SM))
                                    .inner_margin(Margin::symmetric(8, 6))
                                    .begin(ui);

                                let mut clicked = false;
                                row_prep.content_ui.horizontal(|ui| {
                                    target_status_dot(ui, tr.status);
                                    let lbl = ui
                                        .add(
                                            egui::Label::new(
                                                RichText::new(&tr.target.id).size(12.5).color(
                                                    if is_sel {
                                                        theme::of(ui).text_primary
                                                    } else {
                                                        theme::of(ui).text_body
                                                    },
                                                ),
                                            )
                                            .truncate()
                                            .sense(Sense::click()),
                                        )
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_text(&tr.target.id);
                                    if lbl.clicked() {
                                        clicked = true;
                                    }
                                    if let Some(dur) = tr.duration {
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui
                                                    .add(
                                                        egui::Label::new(
                                                            RichText::new(format!(
                                                                "{:.1}s",
                                                                dur.as_secs_f32()
                                                            ))
                                                            .size(11.0)
                                                            .monospace()
                                                            .color(theme::of(ui).text_muted),
                                                        )
                                                        .sense(Sense::click()),
                                                    )
                                                    .on_hover_cursor(CursorIcon::PointingHand)
                                                    .clicked()
                                                {
                                                    clicked = true;
                                                }
                                            },
                                        );
                                    }
                                });

                                let rect =
                                    row_prep.frame.widget_rect(row_prep.content_ui.min_rect());
                                if !is_sel && ui.rect_contains_pointer(rect) {
                                    row_prep.frame.fill = theme::of(ui).bg_hover;
                                }
                                let resp = row_prep.end(ui);
                                if is_sel {
                                    let bar = Rect::from_min_size(
                                        pos2(resp.rect.left(), resp.rect.top() + 4.0),
                                        vec2(2.0, (resp.rect.height() - 8.0).max(6.0)),
                                    );
                                    ui.painter().rect_filled(
                                        bar,
                                        CornerRadius::same(1),
                                        theme::of(ui).accent,
                                    );
                                }
                                if clicked {
                                    state.selected_output_target = Some(tr.target.id.clone());
                                }
                            }
                        });
                });

                ui.add_space(6.0);

                ui.vertical(|ui| {
                    terminal_frame(ui).show(ui, |ui| {
                        ui.set_min_size(vec2(
                            (available.x - list_width - 36.0).max(200.0),
                            (available.y - 26.0).max(160.0),
                        ));
                        if let Some(sel_id) = state.selected_output_target.as_deref()
                            && let Some(tr) = run.targets.iter().find(|t| t.target.id == sel_id)
                        {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(&tr.target.id)
                                        .strong()
                                        .monospace()
                                        .color(theme::of(ui).text_primary),
                                );
                                target_status_pill(ui, tr.status);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(tr.target.abs_path.display().to_string())
                                            .size(11.5)
                                            .color(theme::of(ui).text_muted),
                                    )
                                    .truncate(),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if copy_icon_button(ui, "Copy this target's output")
                                            .clicked()
                                        {
                                            let single = tr
                                                .lines
                                                .iter()
                                                .map(|l| l.text.as_str())
                                                .collect::<Vec<_>>()
                                                .join("\n");
                                            ui.ctx().copy_text(single);
                                        }
                                    },
                                );
                            });
                            ui.add_space(6.0);
                            crate::ui::hairline(ui);
                            ui.add_space(6.0);

                            if tr.truncated_lines > 0 {
                                ui.label(
                                    RichText::new(format!(
                                        "… {} earlier line(s) truncated",
                                        tr.truncated_lines
                                    ))
                                    .monospace()
                                    .size(11.5)
                                    .color(theme::of(ui).amber_fg),
                                );
                                ui.add_space(4.0);
                            }

                            let auto_scroll = state.auto_scroll;
                            let active_filter = state.log_filter.trim();
                            let matched_indices = state.matched_indices_cache.get_or_update_target(
                                run.run_id,
                                step_idx,
                                sel_id,
                                &tr.lines,
                                tr.truncated_lines,
                                active_filter,
                            );

                            if matched_indices.is_empty() {
                                ui.label(
                                    RichText::new(if tr.lines.is_empty() {
                                        "(no output)"
                                    } else {
                                        "(no lines match filter)"
                                    })
                                    .monospace()
                                    .color(theme::of(ui).text_muted),
                                );
                            } else {
                                let gutter_w = 38.0;
                                ScrollArea::both()
                                    .id_salt("foreach_single_log")
                                    .stick_to_bottom(auto_scroll)
                                    .auto_shrink([false, false])
                                    .show_rows(ui, row_h, matched_indices.len(), |ui, range| {
                                        ui.spacing_mut().item_spacing.y = 0.0;
                                        let min_w = ui.available_width().max(200.0);
                                        for row_i in range {
                                            let orig_idx = matched_indices[row_i];
                                            let line = &tr.lines[orig_idx];
                                            let color = match line.stream {
                                                LogStream::Stdout => theme::of(ui).text_primary,
                                                LogStream::Stderr => theme::of(ui).red_fg,
                                                LogStream::System => theme::of(ui).accent,
                                            };
                                            let galley = ui.painter().layout_no_wrap(
                                                line.text.clone(),
                                                code_font.clone(),
                                                color,
                                            );
                                            let w =
                                                min_w.max(gutter_w + 14.0 + galley.size().x + 8.0);
                                            let (rect, _) = ui.allocate_exact_size(
                                                vec2(w, row_h),
                                                Sense::hover(),
                                            );
                                            let p = ui.painter();
                                            let num_g = p.layout_no_wrap(
                                                format!("{}", tr.truncated_lines + orig_idx + 1),
                                                gutter_font.clone(),
                                                theme::of(ui).text_muted,
                                            );
                                            p.galley(
                                                pos2(
                                                    rect.left() + gutter_w - num_g.size().x - 4.0,
                                                    rect.center().y - num_g.size().y * 0.5,
                                                ),
                                                num_g,
                                                theme::of(ui).text_muted,
                                            );
                                            p.galley(
                                                pos2(
                                                    rect.left() + gutter_w + 8.0,
                                                    rect.center().y - galley.size().y * 0.5,
                                                ),
                                                galley,
                                                color,
                                            );
                                        }
                                    });
                            }
                        }
                    });
                });
            });
        }
        OutputViewMode::Combined => {
            terminal_frame(ui).show(ui, |ui| {
                if run.combined_truncated_lines > 0 {
                    ui.label(
                        RichText::new(format!(
                            "… {} earlier line(s) truncated",
                            run.combined_truncated_lines
                        ))
                        .monospace()
                        .size(11.5)
                        .color(theme::of(ui).amber_fg),
                    );
                    ui.add_space(4.0);
                }

                let auto_scroll = state.auto_scroll;
                let active_filter = state.log_filter.trim();
                let matched_indices = state.matched_indices_cache.get_or_update_combined(
                    run.run_id,
                    step_idx,
                    &run.combined_log,
                    run.combined_truncated_lines,
                    active_filter,
                );

                if matched_indices.is_empty() {
                    ui.label(
                        RichText::new(if run.combined_log.is_empty() {
                            "(no output)"
                        } else {
                            "(no lines match filter)"
                        })
                        .monospace()
                        .color(theme::of(ui).text_muted),
                    );
                } else {
                    ScrollArea::both()
                        .id_salt("foreach_combined_log")
                        .stick_to_bottom(auto_scroll)
                        .auto_shrink([false, false])
                        .show_rows(ui, row_h, matched_indices.len(), |ui, range| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            let min_w = ui.available_width().max(240.0);
                            for row_i in range {
                                let (tid, line) = &run.combined_log[matched_indices[row_i]];
                                let tag_text = format!("[{tid}]");
                                let color = match line.stream {
                                    LogStream::Stdout => theme::of(ui).text_primary,
                                    LogStream::Stderr => theme::of(ui).red_fg,
                                    LogStream::System => theme::of(ui).amber_fg,
                                };
                                let tag_g = ui.painter().layout_no_wrap(
                                    tag_text,
                                    code_font.clone(),
                                    theme::of(ui).accent,
                                );
                                let text_g = ui.painter().layout_no_wrap(
                                    line.text.clone(),
                                    code_font.clone(),
                                    color,
                                );
                                let tag_w = tag_g.size().x.max(96.0);
                                let w = min_w.max(tag_w + 12.0 + text_g.size().x + 8.0);
                                let (rect, _) =
                                    ui.allocate_exact_size(vec2(w, row_h), Sense::hover());
                                let p = ui.painter();
                                p.galley(
                                    pos2(rect.left() + 2.0, rect.center().y - tag_g.size().y * 0.5),
                                    tag_g,
                                    theme::of(ui).accent,
                                );
                                p.galley(
                                    pos2(
                                        rect.left() + tag_w + 10.0,
                                        rect.center().y - text_g.size().y * 0.5,
                                    ),
                                    text_g,
                                    color,
                                );
                            }
                        });
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{MatchedIndicesCache, log_matches_filter, truncate_preview};
    use crate::git::{LogLine, LogStream};
    use std::collections::VecDeque;

    #[test]
    fn test_truncate_preview_utf8_safe() {
        assert_eq!(truncate_preview("git status", 38), "git status");
        let emdash = "git commit -m \"hello — world with extra text beyond limit\"";
        let t = truncate_preview(emdash, 22);
        assert!(t.ends_with("..."));
        assert_eq!(t.chars().count(), 25);

        let emojis = "🚀🚀🚀🚀🚀";
        assert_eq!(truncate_preview(emojis, 3), "🚀🚀🚀...");

        let cjk = "日本語のコマンドテストです";
        assert_eq!(truncate_preview(cjk, 4), "日本語の...");
    }

    #[test]
    fn test_log_matches_filter() {
        assert!(log_matches_filter("", "anything", None));
        assert!(log_matches_filter("warn", "Warning: detached HEAD", None));
        assert!(log_matches_filter("WARN", "Warning: detached HEAD", None));
        assert!(!log_matches_filter("error", "Warning: detached HEAD", None));
        assert!(log_matches_filter("CORE", "clean", Some("libs/core")));
    }

    #[test]
    fn test_matched_indices_cache_hits_and_invalidates() {
        let mut cache = MatchedIndicesCache::default();
        let mut lines = VecDeque::new();
        lines.push_back(LogLine {
            stream: LogStream::Stdout,
            text: "ok line".into(),
        });
        lines.push_back(LogLine {
            stream: LogStream::Stderr,
            text: "Warning: something".into(),
        });

        assert_eq!(
            cache.get_or_update_target(1, None, "libs/a", &lines, 0, "warn"),
            &[1]
        );
        // Same key reuses cached slice
        assert_eq!(
            cache.get_or_update_target(1, None, "libs/a", &lines, 0, "warn"),
            &[1]
        );
        // Changing filter invalidates cache
        assert_eq!(
            cache.get_or_update_target(1, None, "libs/a", &lines, 0, ""),
            &[0, 1]
        );
        // Adding a line invalidates cache
        lines.push_back(LogLine {
            stream: LogStream::Stderr,
            text: "WARNING again".into(),
        });
        assert_eq!(
            cache.get_or_update_target(1, None, "libs/a", &lines, 0, "warn"),
            &[1, 2]
        );
    }
}
