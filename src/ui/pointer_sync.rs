use crate::git::cascade::{
    CascadeOptions, CascadePreflight, CascadeStepOutcome, CiBadge, PointerRefDiff,
    PreFlightGateReport, SubmoduleReleaseRow,
};
use crate::git::fleet::FleetQuickOp;
use crate::git::health::{DiamondSkewGroup, detect_diamond_skew};
use crate::git::manage::generate_pointer_commit_message;
use crate::git::{RepoSnapshot, SubmoduleNode};
use crate::ui::snapshot_panel::{SnapshotPanelState, show_snapshot_panel};
use crate::ui::topology_view::{TopologyViewState, show_topology_view};
use crate::ui::{
    FocusTarget, UiAction, WorkspaceTab, card_frame, danger_button, empty_state, ghost_button,
    hairline, kbd_badge, pill, primary_button, section_header, segmented_control, status_dot,
    theme,
};
use egui::{
    CornerRadius, CursorIcon, Frame, Id, Key, Margin, Modifiers, RichText, ScrollArea, Sense,
    Stroke, Ui,
};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PointerSubView {
    #[default]
    DriftAndShip,
    Topology,
    Snapshots,
    ReleaseMatrix,
    ComparePointers,
}

#[derive(Debug)]
pub struct PointerSyncState {
    pub sub_view: PointerSubView,
    pub selected_paths: HashSet<String>,
    pub commit_message: String,
    pub commit_logs: HashMap<String, Vec<String>>,
    known_drifted: HashSet<String>,

    // Bottom-Up Atomic Ship Cascade
    pub cascade_preflight: Option<CascadePreflight>,
    pub cascade_options: CascadeOptions,
    pub cascade_running: bool,
    pub cascade_loading_plan: bool,
    pub cascade_outcomes: Vec<CascadeStepOutcome>,

    // Submodule Topology & Diamond Skew
    pub diamond_groups: Vec<DiamondSkewGroup>,
    pub topology: TopologyViewState,

    // Fleet Snapshots
    pub snapshots: SnapshotPanelState,

    // Release Matrix, Pre-Flight Release Gate & Bulk Fleet Tag/Pin
    pub matrix_rows: Vec<SubmoduleReleaseRow>,
    pub matrix_loading: bool,
    pub preflight_gate: Option<PreFlightGateReport>,
    pub preflight_include_ci: bool,
    pub preflight_loading: bool,
    pub bulk_tag_name: String,
    pub bulk_tag_message: String,
    pub bulk_pin_ref: String,

    // Pointer Diff Between Refs
    pub compare_base_ref: String,
    pub compare_head_ref: String,
    pub pointer_diffs: Vec<PointerRefDiff>,
    pub pointer_diff_loading: bool,
}

impl Default for PointerSyncState {
    fn default() -> Self {
        Self {
            sub_view: PointerSubView::DriftAndShip,
            selected_paths: HashSet::new(),
            commit_message: String::new(),
            commit_logs: HashMap::new(),
            known_drifted: HashSet::new(),
            cascade_preflight: None,
            cascade_options: CascadeOptions::default(),
            cascade_running: false,
            cascade_loading_plan: false,
            cascade_outcomes: Vec::new(),
            diamond_groups: Vec::new(),
            topology: TopologyViewState::default(),
            snapshots: SnapshotPanelState::default(),
            matrix_rows: Vec::new(),
            matrix_loading: false,
            preflight_gate: None,
            preflight_include_ci: false,
            preflight_loading: false,
            bulk_tag_name: String::new(),
            bulk_tag_message: String::new(),
            bulk_pin_ref: String::new(),
            compare_base_ref: "HEAD~1".to_string(),
            compare_head_ref: "HEAD".to_string(),
            pointer_diffs: Vec::new(),
            pointer_diff_loading: false,
        }
    }
}

impl PointerSyncState {
    pub fn sync_with_snapshot(&mut self, snapshot: &RepoSnapshot) {
        self.diamond_groups = detect_diamond_skew(snapshot);
        let drifted = snapshot.drifted_direct_submodules();
        let valid: HashSet<String> = drifted.iter().map(|s| s.id.clone()).collect();
        self.selected_paths.retain(|id| valid.contains(id));
        self.known_drifted.retain(|id| valid.contains(id));

        // Only auto-select newly drifted submodules so explicit user "None" survives refreshes.
        for s in &drifted {
            if self.known_drifted.insert(s.id.clone()) {
                self.selected_paths.insert(s.id.clone());
            }
        }

        if drifted.is_empty() {
            self.commit_message.clear();
        } else if self.commit_message.trim().is_empty() {
            let chosen: Vec<&SubmoduleNode> = drifted
                .iter()
                .copied()
                .filter(|s| self.selected_paths.contains(&s.id))
                .collect();
            self.commit_message = generate_pointer_commit_message(&chosen);
        }
    }
}

pub fn show_pointer_sync_panel(
    ui: &mut Ui,
    snapshot: &RepoSnapshot,
    state: &mut PointerSyncState,
    actions: &mut Vec<UiAction>,
) {
    let p = theme::of(ui);

    // Top sub-view switcher + Export Changelog button
    ui.horizontal_wrapped(|ui| {
        let prev = state.sub_view;
        segmented_control(
            ui,
            &mut state.sub_view,
            &[
                (PointerSubView::DriftAndShip, "Drift & Ship"),
                (PointerSubView::Topology, "Topology"),
                (PointerSubView::Snapshots, "Snapshots"),
                (PointerSubView::ReleaseMatrix, "Release Matrix"),
                (PointerSubView::ComparePointers, "Compare"),
            ],
        );
        if state.sub_view != prev {
            match state.sub_view {
                PointerSubView::DriftAndShip => actions.push(UiAction::RefreshCascadePreflight),
                PointerSubView::Topology => {}
                PointerSubView::Snapshots => actions.push(UiAction::OpenSnapshotsView),
                PointerSubView::ReleaseMatrix => {
                    actions.push(UiAction::RefreshReleaseMatrix);
                    actions.push(UiAction::RefreshPreFlightGate {
                        include_cli_ci: state.preflight_include_ci,
                    });
                }
                PointerSubView::ComparePointers => {
                    if state.pointer_diffs.is_empty() && !state.pointer_diff_loading {
                        actions.push(UiAction::RunPointerRefDiff);
                    }
                }
            }
        }

        if state.cascade_loading_plan
            || state.cascade_running
            || state.matrix_loading
            || state.preflight_loading
            || state.snapshots.loading
            || state.pointer_diff_loading
        {
            ui.spinner();
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ghost_button(
                ui,
                RichText::new("Export Changelog...")
                    .size(11.5)
                    .color(p.accent),
            )
            .on_hover_text("Save submodule pointer changelog as Markdown")
            .clicked()
            {
                actions.push(UiAction::ExportPointerChangelog);
            }
        });
    });

    ui.add_space(6.0);
    hairline(ui);
    ui.add_space(6.0);

    match state.sub_view {
        PointerSubView::DriftAndShip => show_drift_and_ship(ui, snapshot, state, actions),
        PointerSubView::Topology => {
            show_topology_view(
                ui,
                snapshot,
                &state.diamond_groups,
                &mut state.topology,
                actions,
            );
        }
        PointerSubView::Snapshots => show_snapshot_panel(ui, &mut state.snapshots, actions),
        PointerSubView::ReleaseMatrix => show_release_matrix(ui, state, actions),
        PointerSubView::ComparePointers => show_compare_pointers(ui, state, actions),
    }
}

fn show_drift_and_ship(
    ui: &mut Ui,
    snapshot: &RepoSnapshot,
    state: &mut PointerSyncState,
    actions: &mut Vec<UiAction>,
) {
    let direct_drifted = snapshot.drifted_direct_submodules();
    let nested_drifted: Vec<&SubmoduleNode> = snapshot
        .flat_submodules
        .iter()
        .filter(|s| s.parent_id.is_some() && s.is_drifted())
        .collect();

    let chosen: Vec<&SubmoduleNode> = direct_drifted
        .iter()
        .copied()
        .filter(|s| state.selected_paths.contains(&s.id))
        .collect();

    // Anchor bottom commit composer only when direct drifted pointers exist
    if !direct_drifted.is_empty() {
        let composer_id = Id::unique("pointer_sync_msg_input");
        let composer_focused = ui.memory(|m| m.has_focus(composer_id));
        let can_commit = !chosen.is_empty() && !state.commit_message.trim().is_empty();
        let ctrl_enter = composer_focused
            && can_commit
            && ui
                .ctx()
                .input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter));

        egui::Panel::bottom("pointer_sync_composer")
            .frame(Frame::NONE.inner_margin(Margin {
                left: 0,
                right: 0,
                top: 8,
                bottom: 0,
            }))
            .show_separator_line(false)
            .show(ui, |ui| {
                let mut do_commit = ctrl_enter;
                Frame::new()
                    .fill(theme::of(ui).bg_elevated)
                    .stroke(Stroke::new(
                        1.0,
                        if composer_focused {
                            theme::of(ui).accent
                        } else {
                            theme::of(ui).border_subtle
                        },
                    ))
                    .corner_radius(CornerRadius::same(theme::RADIUS_MD))
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let msg_w = (ui.available_width() - 280.0).max(120.0);
                            ui.add(
                                egui::TextEdit::multiline(&mut state.commit_message)
                                    .id(composer_id)
                                    .frame(Frame::NONE)
                                    .hint_text(
                                        RichText::new(
                                            "Parent commit message for updated submodule pointers...",
                                        )
                                        .color(theme::of(ui).text_muted),
                                    )
                                    .desired_rows(3)
                                    .desired_width(msg_w),
                            );

                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if primary_button(
                                        ui,
                                        &format!("Commit ({})", chosen.len()),
                                        can_commit,
                                    )
                                    .on_hover_text(
                                        "Stage and commit selected pointers (Ctrl+Enter)",
                                    )
                                    .clicked()
                                    {
                                        do_commit = true;
                                    }
                                    kbd_badge(ui, "Ctrl+Enter");

                                    if ghost_button(
                                        ui,
                                        RichText::new("Auto-fill")
                                            .size(12.0)
                                            .color(theme::of(ui).text_secondary),
                                    )
                                    .on_hover_text(
                                        "Generate commit message from selected pointers",
                                    )
                                    .clicked()
                                    {
                                        state.commit_message =
                                            generate_pointer_commit_message(&chosen);
                                    }
                                },
                            );
                        });
                    });

                if do_commit && can_commit {
                    let paths = chosen.iter().map(|s| s.id.clone()).collect();
                    actions.push(UiAction::StageAndCommitPointers {
                        paths,
                        message: state.commit_message.clone(),
                    });
                }
            });
    }

    ScrollArea::vertical()
        .id_salt("pointer_sync_list")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // Section 1: Bottom-Up Atomic Ship Cascade
            show_cascade_section(ui, state, actions);

            ui.add_space(12.0);
            hairline(ui);
            ui.add_space(10.0);

            // Section 2: Existing Working-Tree Pointer Drift UI
            if direct_drifted.is_empty() && nested_drifted.is_empty() {
                empty_state(
                    ui,
                    "All submodule pointers are in sync",
                    "Every submodule checkout matches the commit recorded in its parent repository.",
                    None,
                );
                return;
            }

            if !direct_drifted.is_empty() {
                ui.horizontal(|ui| {
                    section_header(ui, "DRIFTED SUBMODULES");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ghost_button(
                            ui,
                            RichText::new("None").size(11.5).color(theme::of(ui).text_muted),
                        )
                        .clicked()
                        {
                            state.selected_paths.clear();
                        }
                        if ghost_button(
                            ui,
                            RichText::new("Select all")
                                .size(11.5)
                                .color(theme::of(ui).text_secondary),
                        )
                        .clicked()
                        {
                            for s in &direct_drifted {
                                state.selected_paths.insert(s.id.clone());
                            }
                        }
                    });
                });
                ui.add_space(6.0);

                for node in &direct_drifted {
                    let mut checked = state.selected_paths.contains(&node.id);
                    let mut prepared = card_frame(ui)
                        .inner_margin(Margin::symmetric(12, 10))
                        .begin(ui);

                    {
                        let ui = &mut prepared.content_ui;
                        ui.horizontal_wrapped(|ui| {
                            if ui.checkbox(&mut checked, "").changed() {
                                if checked {
                                    state.selected_paths.insert(node.id.clone());
                                } else {
                                    state.selected_paths.remove(&node.id);
                                }
                            }
                            status_dot(ui, theme::of(ui).violet_fg, "Pointer drift");
                            ui.label(
                                RichText::new(&node.id)
                                    .strong()
                                    .monospace()
                                    .color(theme::of(ui).text_primary),
                            );
                            let sha_range = format!(
                                "{}..{}",
                                node.short_recorded_sha(),
                                node.short_head_sha()
                            );
                            let range_pill = Frame::new()
                                .fill(theme::of(ui).violet_bg)
                                .corner_radius(CornerRadius::same(theme::RADIUS_PILL))
                                .inner_margin(Margin::symmetric(7, 2))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "{} → {}",
                                            node.short_recorded_sha(),
                                            node.short_head_sha()
                                        ))
                                        .size(11.0)
                                        .monospace()
                                        .color(theme::of(ui).violet_fg),
                                    );
                                })
                                .response
                                .interact(Sense::click())
                                .on_hover_text(format!("Click to copy {sha_range}"))
                                .on_hover_cursor(CursorIcon::PointingHand);
                            if range_pill.clicked() {
                                ui.ctx().copy_text(sha_range);
                            }

                            if node.pointer_staged_in_parent {
                                pill(ui, "staged", theme::of(ui).green_bg, theme::of(ui).green_fg);
                            }
                            if node.is_dirty() {
                                pill(
                                    ui,
                                    &format!("{} dirty", node.total_changes()),
                                    theme::of(ui).amber_bg,
                                    theme::of(ui).amber_fg,
                                );
                            }
                        });

                        if let Some(subj) = &node.head_subject {
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(subj)
                                    .size(12.0)
                                    .color(theme::of(ui).text_secondary),
                            );
                        }

                        if let Some(logs) = state.commit_logs.get(&node.id)
                            && !logs.is_empty()
                        {
                            ui.add_space(4.0);
                            egui::CollapsingHeader::new(
                                RichText::new(format!("{} new commit(s)", logs.len()))
                                    .size(11.5)
                                    .color(theme::of(ui).text_muted),
                            )
                            .id_salt(format!("ptr_log_{}", node.id))
                            .show(ui, |ui| {
                                for line in logs {
                                    ui.label(
                                        RichText::new(line)
                                            .size(11.5)
                                            .monospace()
                                            .color(theme::of(ui).text_secondary),
                                    );
                                }
                            });
                        }
                    }

                    let card_rect =
                        prepared.frame.widget_rect(prepared.content_ui.min_rect());
                    if ui.rect_contains_pointer(card_rect) {
                        prepared.frame.stroke = Stroke::new(1.0, theme::of(ui).border_strong);
                    }
                    prepared.end(ui);
                    ui.add_space(6.0);
                }
            }

            if !nested_drifted.is_empty() {
                ui.add_space(10.0);
                ui.label(
                    RichText::new("NESTED DRIFT  (commit inside parent submodule first)")
                        .size(10.5)
                        .strong()
                        .color(theme::of(ui).amber_fg),
                );
                ui.add_space(4.0);
                for node in nested_drifted {
                    card_frame(ui)
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(&node.id)
                                        .monospace()
                                        .color(theme::of(ui).text_primary),
                                );
                                pill(
                                    ui,
                                    &format!(
                                        "{} → {}",
                                        node.short_recorded_sha(),
                                        node.short_head_sha()
                                    ),
                                    theme::of(ui).violet_bg,
                                    theme::of(ui).violet_fg,
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if let Some(parent_id) = &node.parent_id
                                            && ghost_button(
                                                ui,
                                                RichText::new(format!("Inspect {parent_id} →"))
                                                    .size(12.0)
                                                    .color(theme::of(ui).accent),
                                            )
                                            .clicked()
                                        {
                                            actions.push(UiAction::Focus(FocusTarget::Submodule(
                                                parent_id.clone(),
                                            )));
                                            actions.push(UiAction::SwitchTab(
                                                WorkspaceTab::ChangesDiff,
                                            ));
                                        }
                                    },
                                );
                            });
                        });
                    ui.add_space(4.0);
                }
            }
        });
}

fn show_cascade_section(ui: &mut Ui, state: &mut PointerSyncState, actions: &mut Vec<UiAction>) {
    let p = theme::of(ui);
    card_frame(ui)
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                section_header(ui, "BOTTOM-UP ATOMIC SHIP CASCADE");
                ui.label(
                    RichText::new("Leaves (max depth) → Parents → Root (depth 0)")
                        .size(11.0)
                        .color(p.text_muted),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ghost_button(
                        ui,
                        RichText::new("Refresh Plan")
                            .size(11.5)
                            .color(p.text_secondary),
                    )
                    .clicked()
                    {
                        actions.push(UiAction::RefreshCascadePreflight);
                    }
                });
            });

            ui.add_space(6.0);

            // Cascade Options
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(
                    &mut state.cascade_options.auto_commit_dirty,
                    "Auto-commit dirty",
                );
                ui.checkbox(
                    &mut state.cascade_options.commit_parent_pointers,
                    "Commit parent pointers",
                );
                ui.checkbox(&mut state.cascade_options.push_each, "Push each");
                ui.checkbox(&mut state.cascade_options.dry_run, "Dry Run");
            });

            if state.cascade_options.auto_commit_dirty {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Dirty commit message:")
                            .size(11.5)
                            .color(p.text_secondary),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut state.cascade_options.dirty_commit_message)
                            .desired_width((ui.available_width() - 160.0).clamp(120.0, 360.0)),
                    );
                });
            }

            ui.add_space(6.0);

            let (plan_len, blockers, has_detached_blocker) = match &state.cascade_preflight {
                Some(pre) => {
                    let b = pre.blockers_for(state.cascade_options.push_each);
                    let detached = pre.items.iter().any(|it| it.is_detached);
                    (pre.items.len(), b, detached)
                }
                None => (0, Vec::new(), false),
            };

            if !blockers.is_empty() {
                Frame::new()
                    .fill(p.red_bg)
                    .stroke(Stroke::new(1.0, p.red_border))
                    .corner_radius(CornerRadius::same(theme::RADIUS_SM))
                    .inner_margin(Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "{} preflight blocker(s) must be resolved before shipping:",
                                    blockers.len()
                                ))
                                .size(11.5)
                                .strong()
                                .color(p.red_fg),
                            );
                            if has_detached_blocker
                                && ghost_button(
                                    ui,
                                    RichText::new("Reattach Detached Fleet")
                                        .size(11.5)
                                        .strong()
                                        .color(p.accent),
                                )
                                .clicked()
                            {
                                actions.push(UiAction::RunFleetQuickOp(
                                    FleetQuickOp::ReattachDetached,
                                ));
                            }
                        });
                        for b in &blockers {
                            ui.label(RichText::new(format!("• {b}")).size(11.0).color(p.red_fg));
                        }
                    });
                ui.add_space(6.0);
            }

            if let Some(pre) = &state.cascade_preflight {
                if !pre.items.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        for (idx, item) in pre.items.iter().enumerate() {
                            if idx > 0 {
                                ui.label(RichText::new("→").size(11.0).color(p.text_muted));
                            }
                            let label = if item.id == "." {
                                format!("root (d{})", item.depth)
                            } else {
                                format!("{} (d{})", item.id, item.depth)
                            };
                            let (bg, fg) = if item.is_detached || item.is_uninitialized {
                                (p.red_bg, p.red_fg)
                            } else if item.is_dirty || item.is_drifted {
                                (p.amber_bg, p.amber_fg)
                            } else {
                                (p.bg_hover, p.text_secondary)
                            };
                            pill(ui, &label, bg, fg);
                        }
                    });
                    ui.add_space(6.0);
                }
            } else if !state.cascade_loading_plan {
                ui.label(
                    RichText::new("Click 'Refresh Plan' to compute the bottom-up ship order.")
                        .size(11.5)
                        .color(p.text_muted),
                );
                ui.add_space(4.0);
            }

            // Action buttons
            ui.horizontal(|ui| {
                let can_run = !state.cascade_running && blockers.is_empty() && plan_len > 0;
                let btn_lbl = if state.cascade_options.dry_run {
                    "Run Cascade (Dry Run)"
                } else {
                    "Ship Cascade"
                };
                if primary_button(ui, btn_lbl, can_run).clicked() {
                    actions.push(UiAction::RunBottomUpCascade);
                }
                if state.cascade_running && danger_button(ui, "Cancel Cascade").clicked() {
                    actions.push(UiAction::CancelBottomUpCascade);
                }
            });

            // Live / completed outcomes
            if !state.cascade_outcomes.is_empty() {
                ui.add_space(6.0);
                for out in &state.cascade_outcomes {
                    ui.horizontal_wrapped(|ui| {
                        let (bg, fg, tag) = if out.success {
                            (p.green_bg, p.green_fg, "OK")
                        } else {
                            (p.red_bg, p.red_fg, "FAIL")
                        };
                        pill(ui, tag, bg, fg);
                        ui.label(
                            RichText::new(format!("{} (d{})", out.id, out.depth))
                                .size(11.5)
                                .monospace()
                                .strong()
                                .color(p.text_primary),
                        );
                        ui.label(
                            RichText::new(&out.summary)
                                .size(11.5)
                                .color(if out.success {
                                    p.text_secondary
                                } else {
                                    p.red_fg
                                }),
                        );
                    });
                }
            }
        });
}

fn show_release_matrix(ui: &mut Ui, state: &mut PointerSyncState, actions: &mut Vec<UiAction>) {
    let p = theme::of(ui);

    // Pre-Flight Release Readiness Gate Strip
    card_frame(ui)
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                section_header(ui, "PRE-FLIGHT RELEASE READINESS GATE");
                if let Some(gate) = &state.preflight_gate {
                    if gate.all_green {
                        pill(ui, "READY TO SHIP", p.green_bg, p.green_fg);
                    } else {
                        pill(
                            ui,
                            &format!("{} blocker(s)", gate.blockers.len()),
                            p.amber_bg,
                            p.amber_fg,
                        );
                    }
                }
                if ui
                    .checkbox(&mut state.preflight_include_ci, "Probe gh CLI CI")
                    .on_hover_text("Optional local GitHub CLI PR check probe (skipped offline)")
                    .changed()
                {
                    actions.push(UiAction::RefreshPreFlightGate {
                        include_cli_ci: state.preflight_include_ci,
                    });
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let gate_ok = state.preflight_gate.as_ref().is_none_or(|g| g.all_green);
                    if primary_button(ui, "Proceed to Ship Cascade →", gate_ok)
                        .on_hover_text(
                            "Switch to Drift & Ship Cascade once pre-flight checks are green",
                        )
                        .clicked()
                    {
                        state.sub_view = PointerSubView::DriftAndShip;
                        actions.push(UiAction::RefreshCascadePreflight);
                    }
                    if ghost_button(
                        ui,
                        RichText::new("Re-check Gate")
                            .size(11.5)
                            .color(p.text_secondary),
                    )
                    .clicked()
                    {
                        actions.push(UiAction::RefreshPreFlightGate {
                            include_cli_ci: state.preflight_include_ci,
                        });
                    }
                });
            });

            if let Some(gate) = &state.preflight_gate {
                ui.add_space(6.0);
                ScrollArea::vertical()
                    .id_salt("preflight_gate_scroll")
                    .max_height(180.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        egui::Grid::new(Id::unique("preflight_gate_grid"))
                            .striped(true)
                            .spacing([12.0, 4.0])
                            .show(ui, |ui| {
                                for hdr in
                                    ["Repo", "Clean", "Branch", "Remote Sync", "Diamond", "CI"]
                                {
                                    ui.label(
                                        RichText::new(hdr).size(10.5).strong().color(p.text_muted),
                                    );
                                }
                                ui.end_row();
                                for row in &gate.rows {
                                    let label = if row.id == "." {
                                        "(root)"
                                    } else {
                                        row.id.as_str()
                                    };
                                    ui.label(
                                        RichText::new(label)
                                            .size(11.0)
                                            .monospace()
                                            .color(p.text_primary),
                                    );
                                    if row.clean {
                                        pill(ui, "OK", p.green_bg, p.green_fg);
                                    } else {
                                        pill(ui, "Dirty", p.amber_bg, p.amber_fg);
                                    }
                                    if row.branch_ok {
                                        pill(ui, "OK", p.green_bg, p.green_fg);
                                    } else {
                                        pill(ui, "Detached", p.amber_bg, p.amber_fg);
                                    }
                                    if row.remote_synced {
                                        pill(ui, "Synced", p.green_bg, p.green_fg);
                                    } else {
                                        pill(ui, "Ahead/Drift", p.violet_bg, p.violet_fg);
                                    }
                                    if row.diamond_ok {
                                        pill(ui, "Aligned", p.green_bg, p.green_fg);
                                    } else {
                                        pill(ui, "Skewed", p.red_bg, p.red_fg);
                                    }
                                    match row.ci_status {
                                        Some(CiBadge::Passing) => {
                                            pill(ui, "Pass", p.green_bg, p.green_fg)
                                        }
                                        Some(CiBadge::Failing) => {
                                            pill(ui, "Fail", p.red_bg, p.red_fg)
                                        }
                                        Some(CiBadge::Pending) => {
                                            pill(ui, "Pending", p.amber_bg, p.amber_fg)
                                        }
                                        Some(CiBadge::Unknown) | None => {
                                            ui.label(
                                                RichText::new("—").size(10.5).color(p.text_muted),
                                            );
                                        }
                                    }
                                    ui.end_row();
                                }
                            });
                    });
            }
        });

    ui.add_space(8.0);

    // Bulk Tag & Bulk Pin controls
    card_frame(ui)
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                section_header(ui, "BULK FLEET RELEASE OPS");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ghost_button(
                        ui,
                        RichText::new("Refresh Matrix")
                            .size(11.5)
                            .color(p.text_secondary),
                    )
                    .clicked()
                    {
                        actions.push(UiAction::RefreshReleaseMatrix);
                    }
                });
            });
            ui.add_space(6.0);

            // Bulk Tag Fleet
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Tag:").size(11.5).color(p.text_secondary));
                ui.add(
                    egui::TextEdit::singleline(&mut state.bulk_tag_name)
                        .desired_width(120.0)
                        .hint_text("v1.2.0"),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut state.bulk_tag_message)
                        .desired_width(170.0)
                        .hint_text("Optional annotated message"),
                );
                let can_tag = !state.bulk_tag_name.trim().is_empty();
                if primary_button(ui, "Bulk Tag Fleet", can_tag).clicked() {
                    let msg = state.bulk_tag_message.trim();
                    actions.push(UiAction::RequestFleetTag {
                        tag: state.bulk_tag_name.trim().to_string(),
                        message: if msg.is_empty() {
                            None
                        } else {
                            Some(msg.to_string())
                        },
                    });
                }
            });

            ui.add_space(4.0);

            // Bulk Pin to Ref/Tag
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Pin Ref:").size(11.5).color(p.text_secondary));
                ui.add(
                    egui::TextEdit::singleline(&mut state.bulk_pin_ref)
                        .desired_width(160.0)
                        .hint_text("tag / branch / SHA"),
                );
                let can_pin = !state.bulk_pin_ref.trim().is_empty();
                if primary_button(ui, "Bulk Pin to Ref/Tag", can_pin).clicked() {
                    actions.push(UiAction::RequestFleetPinRef {
                        target_ref: state.bulk_pin_ref.trim().to_string(),
                    });
                }
            });
        });

    ui.add_space(8.0);

    if state.matrix_rows.is_empty() && !state.matrix_loading {
        empty_state(
            ui,
            "No initialized submodules in Release Matrix",
            "Click 'Refresh Matrix' to collect branch, HEAD SHA, nearest tag, and ahead/behind counts.",
            None,
        );
        return;
    }

    ScrollArea::both()
        .id_salt("release_matrix_table")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Grid::new(Id::unique("release_matrix_grid"))
                .striped(true)
                .spacing([14.0, 6.0])
                .show(ui, |ui| {
                    for hdr in [
                        "Submodule",
                        "Depth",
                        "Branch",
                        "HEAD SHA",
                        "Nearest Tag",
                        "Ahead/Behind",
                        "Dirty",
                    ] {
                        ui.label(RichText::new(hdr).size(11.0).strong().color(p.text_muted));
                    }
                    ui.end_row();

                    for row in &state.matrix_rows {
                        ui.label(
                            RichText::new(&row.id)
                                .size(11.5)
                                .monospace()
                                .strong()
                                .color(p.text_primary),
                        );
                        ui.label(
                            RichText::new(format!("d{}", row.depth))
                                .size(11.0)
                                .monospace()
                                .color(p.text_muted),
                        );
                        ui.label(
                            RichText::new(&row.current_branch)
                                .size(11.5)
                                .color(p.text_body),
                        );
                        ui.label(
                            RichText::new(&row.head_short)
                                .size(11.5)
                                .monospace()
                                .color(p.accent),
                        );
                        if let Some(tag) = &row.nearest_tag {
                            pill(ui, tag, p.violet_bg, p.violet_fg);
                        } else {
                            ui.label(RichText::new("—").size(11.0).color(p.text_muted));
                        }
                        ui.label(
                            RichText::new(format!("↑{} ↓{}", row.ahead, row.behind))
                                .size(11.0)
                                .monospace()
                                .color(if row.ahead > 0 || row.behind > 0 {
                                    p.cyan_fg
                                } else {
                                    p.text_muted
                                }),
                        );
                        if row.dirty {
                            pill(ui, "dirty", p.amber_bg, p.amber_fg);
                        } else {
                            pill(ui, "clean", p.green_bg, p.green_fg);
                        }
                        ui.end_row();
                    }
                });
        });
}

fn show_compare_pointers(ui: &mut Ui, state: &mut PointerSyncState, actions: &mut Vec<UiAction>) {
    let p = theme::of(ui);

    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new("Base Ref:")
                .size(11.5)
                .color(p.text_secondary),
        );
        let b_resp = ui.add(
            egui::TextEdit::singleline(&mut state.compare_base_ref)
                .desired_width(130.0)
                .hint_text("HEAD~1"),
        );
        ui.label(
            RichText::new("Head Ref:")
                .size(11.5)
                .color(p.text_secondary),
        );
        let h_resp = ui.add(
            egui::TextEdit::singleline(&mut state.compare_head_ref)
                .desired_width(130.0)
                .hint_text("HEAD"),
        );
        let enter =
            (b_resp.lost_focus() || h_resp.lost_focus()) && ui.input(|i| i.key_pressed(Key::Enter));
        let can_cmp =
            !state.compare_base_ref.trim().is_empty() && !state.compare_head_ref.trim().is_empty();
        if primary_button(ui, "Compare Pointers", can_cmp).clicked() || (enter && can_cmp) {
            actions.push(UiAction::RunPointerRefDiff);
        }
    });

    ui.add_space(8.0);

    if state.pointer_diffs.is_empty() && !state.pointer_diff_loading {
        empty_state(
            ui,
            "No submodule pointer changes",
            "No gitlink pointer changes were found between the specified refs.",
            None,
        );
        return;
    }

    ScrollArea::vertical()
        .id_salt("pointer_ref_diff_list")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for diff in &state.pointer_diffs {
                card_frame(ui)
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(&diff.submodule_path)
                                    .size(12.5)
                                    .strong()
                                    .monospace()
                                    .color(p.text_primary),
                            );
                            pill(
                                ui,
                                &format!("{} → {}", diff.old_sha, diff.new_sha),
                                p.violet_bg,
                                p.violet_fg,
                            );
                            if diff.is_rewind {
                                pill(ui, "rewind", p.amber_bg, p.amber_fg);
                            }
                            if diff.commits_missing {
                                pill(ui, "commits not present", p.red_bg, p.red_fg);
                            }
                        });

                        if !diff.commits.is_empty() {
                            ui.add_space(4.0);
                            egui::CollapsingHeader::new(
                                RichText::new(format!("{} commit(s)", diff.commits.len()))
                                    .size(11.5)
                                    .color(p.text_muted),
                            )
                            .default_open(true)
                            .id_salt(format!("ptr_cmp_{}", diff.submodule_path))
                            .show(ui, |ui| {
                                for line in &diff.commits {
                                    ui.label(
                                        RichText::new(line)
                                            .size(11.5)
                                            .monospace()
                                            .color(p.text_secondary),
                                    );
                                }
                            });
                        }
                    });
                ui.add_space(6.0);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::PointerSyncState;
    use crate::git::{BranchState, InitState, RepoSnapshot, SubmoduleNode};
    use std::path::PathBuf;

    fn make_node(id: &str, drifted: bool) -> SubmoduleNode {
        SubmoduleNode {
            id: id.into(),
            name: id.into(),
            rel_path: PathBuf::from(id),
            abs_path: PathBuf::from(format!("/repo/{id}")),
            parent_id: None,
            depth: 0,
            url: String::new(),
            tracked_branch: None,
            state: if drifted {
                InitState::PointerDrift
            } else {
                InitState::Clean
            },
            recorded_sha: "1111111".into(),
            head_sha: Some(if drifted { "2222222" } else { "1111111" }.into()),
            head_subject: None,
            branch: BranchState::Branch("main".into()),
            ahead: 0,
            behind: 0,
            staged_count: 0,
            unstaged_count: 0,
            untracked_count: 0,
            pointer_staged_in_parent: false,
            children: Vec::new(),
        }
    }

    fn make_snapshot(nodes: Vec<SubmoduleNode>) -> RepoSnapshot {
        RepoSnapshot {
            root_path: PathBuf::from("/repo"),
            repo_name: "repo".into(),
            branch: BranchState::Branch("main".into()),
            head_sha: "aaaaaaa".into(),
            head_subject: "init".into(),
            ahead: 0,
            behind: 0,
            staged_count: 0,
            unstaged_count: 0,
            untracked_count: 0,
            tree: nodes.clone(),
            flat_submodules: nodes,
        }
    }

    #[test]
    fn test_pointer_sync_preserves_explicit_none_and_clears_when_synced() {
        let mut st = PointerSyncState::default();
        let snap1 = make_snapshot(vec![make_node("libs/a", true)]);
        st.sync_with_snapshot(&snap1);
        assert!(st.selected_paths.contains("libs/a"));
        assert!(!st.commit_message.is_empty());

        // User explicitly clicks "None"
        st.selected_paths.clear();
        // Background refresh fires with same drifted submodule -> must NOT re-select libs/a
        st.sync_with_snapshot(&snap1);
        assert!(st.selected_paths.is_empty());

        // New drifted submodule libs/b appears -> only libs/b auto-selects
        let snap2 = make_snapshot(vec![make_node("libs/a", true), make_node("libs/b", true)]);
        st.sync_with_snapshot(&snap2);
        assert!(!st.selected_paths.contains("libs/a"));
        assert!(st.selected_paths.contains("libs/b"));

        // Drift resolves -> commit_message clears cleanly
        let snap3 = make_snapshot(vec![make_node("libs/a", false), make_node("libs/b", false)]);
        st.sync_with_snapshot(&snap3);
        assert!(st.selected_paths.is_empty());
        assert!(st.commit_message.is_empty());
    }
}
