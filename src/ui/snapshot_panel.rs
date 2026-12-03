use crate::git::short_sha;
use crate::git::snapshot::{
    FleetSnapshot, FleetSnapshotDiff, RestoreSnapshotOptions, SnapshotEntryDiffStatus,
};
use crate::ui::{
    UiAction, card_frame, danger_button, empty_state, ghost_button, hairline, pill, primary_button,
    section_header, theme,
};
use egui::{CornerRadius, Frame, Id, Margin, RichText, ScrollArea, Stroke, Ui};

#[derive(Debug, Default)]
pub struct SnapshotPanelState {
    pub new_snapshot_name: String,
    pub snapshots: Vec<FleetSnapshot>,
    pub selected_snapshot_id: Option<String>,
    pub active_diff: Option<FleetSnapshotDiff>,
    pub restore_opts: RestoreSnapshotOptions,
    pub loading: bool,
}

/// Fleet Snapshots panel: freeze immutable root+submodule commit trees, diff against live workspace,
/// export/import JSON, and restore safely with dirty-tree & missing-object guards.
pub fn show_snapshot_panel(
    ui: &mut Ui,
    state: &mut SnapshotPanelState,
    actions: &mut Vec<UiAction>,
) {
    let p = theme::of(ui);

    // Top freeze & import bar
    card_frame(ui)
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                section_header(ui, "FLEET SNAPSHOTS");
                ui.add_space(6.0);
                ui.add(
                    egui::TextEdit::singleline(&mut state.new_snapshot_name)
                        .hint_text("Snapshot name (e.g. Pre-Release v4.0)")
                        .desired_width(240.0),
                );
                if primary_button(ui, "Freeze Snapshot", true)
                    .on_hover_text("Save current root + all submodule SHAs to OS user config (zero repo dotfiles)")
                    .clicked()
                {
                    let name = state.new_snapshot_name.trim().to_string();
                    actions.push(UiAction::FreezeFleetSnapshot(name));
                    state.new_snapshot_name.clear();
                }
                if ghost_button(ui, RichText::new("Import JSON...").size(11.5).color(p.accent))
                    .clicked()
                {
                    actions.push(UiAction::ImportFleetSnapshot);
                }
                if state.loading {
                    ui.spinner();
                }
            });
        });

    ui.add_space(8.0);

    if state.snapshots.is_empty() && !state.loading {
        empty_state(
            ui,
            "No Fleet Snapshots saved yet",
            "Click 'Freeze Snapshot' to capture an immutable checkpoint of root + all submodules without touching your repository.",
            None,
        );
        return;
    }

    let avail_w = ui.available_width().max(240.0);
    let left_w = (avail_w * 0.34).clamp(180.0, 300.0);

    ui.horizontal_top(|ui| {
        // Left list of saved snapshots
        ui.vertical(|ui| {
            ui.set_width(left_w);
            ScrollArea::vertical()
                .id_salt("fleet_snapshots_list")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for snap in &state.snapshots {
                        let is_sel = state.selected_snapshot_id.as_deref() == Some(snap.id.as_str());
                        let fill = if is_sel { p.bg_selected } else { p.bg_elevated };
                        let stroke = if is_sel {
                            Stroke::new(1.0, p.accent_border)
                        } else {
                            Stroke::new(1.0, p.border_subtle)
                        };
                        Frame::new()
                            .fill(fill)
                            .stroke(stroke)
                            .corner_radius(CornerRadius::same(theme::RADIUS_SM))
                            .inner_margin(Margin::same(8))
                            .show(ui, |ui| {
                                ui.set_width((left_w - 20.0).max(120.0));
                                ui.horizontal(|ui| {
                                    if ui
                                        .selectable_label(
                                            is_sel,
                                            RichText::new(&snap.name)
                                                .size(12.0)
                                                .strong()
                                                .color(p.text_primary),
                                        )
                                        .clicked()
                                    {
                                        actions.push(UiAction::SelectFleetSnapshot(snap.id.clone()));
                                    }
                                });
                                ui.label(
                                    RichText::new(format!(
                                        "{} · {} sub(s)",
                                        short_sha(&snap.root_sha),
                                        snap.submodules.len()
                                    ))
                                    .size(10.5)
                                    .monospace()
                                    .color(p.text_muted),
                                );
                                ui.horizontal(|ui| {
                                    if ghost_button(
                                        ui,
                                        RichText::new("Export JSON").size(10.5).color(p.accent),
                                    )
                                    .clicked()
                                    {
                                        actions.push(UiAction::ExportFleetSnapshot(snap.id.clone()));
                                    }
                                    if ghost_button(
                                        ui,
                                        RichText::new("Delete").size(10.5).color(p.red_fg),
                                    )
                                    .clicked()
                                    {
                                        actions.push(UiAction::RequestDeleteFleetSnapshot(
                                            snap.id.clone(),
                                        ));
                                    }
                                });
                            });
                        ui.add_space(6.0);
                    }
                });
        });

        ui.add_space(8.0);

        // Right diff & restore pane
        ui.vertical(|ui| {
            let right_w = ui.available_width().max(180.0);
            ui.set_width(right_w);

            let Some(diff) = &state.active_diff else {
                empty_state(
                    ui,
                    "Select a snapshot",
                    "Pick a saved snapshot on the left to inspect drift against your live workspace and restore.",
                    None,
                );
                return;
            };

            card_frame(ui)
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(&diff.snapshot_name)
                                .size(13.0)
                                .strong()
                                .color(p.text_primary),
                        );
                        pill(
                            ui,
                            &format!("{} drifted", diff.drifted_count),
                            if diff.drifted_count > 0 { p.violet_bg } else { p.green_bg },
                            if diff.drifted_count > 0 { p.violet_fg } else { p.green_fg },
                        );
                        if diff.dirty_count > 0 {
                            pill(ui, &format!("{} dirty", diff.dirty_count), p.amber_bg, p.amber_fg);
                        }
                        if diff.missing_count > 0 {
                            pill(
                                ui,
                                &format!("{} missing", diff.missing_count),
                                p.red_bg,
                                p.red_fg,
                            );
                        }
                    });

                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.checkbox(
                            &mut state.restore_opts.use_recorded_sha,
                            "Use Recorded Gitlink SHAs",
                        );
                        ui.checkbox(&mut state.restore_opts.auto_stash, "Auto-stash dirty");
                        ui.checkbox(&mut state.restore_opts.fetch_missing, "Fetch missing");
                        let snap_id = diff.snapshot_id.clone();
                        if danger_button(ui, "Restore Snapshot")
                            .on_hover_text("Checkout root and submodules top-down to this frozen snapshot")
                            .clicked()
                        {
                            actions.push(UiAction::RequestRestoreFleetSnapshot(snap_id));
                        }
                    });
                });

            ui.add_space(6.0);
            hairline(ui);
            ui.add_space(6.0);

            ScrollArea::both()
                .id_salt("fleet_snapshot_diff_table")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::Grid::new(Id::unique("snapshot_diff_grid"))
                        .striped(true)
                        .spacing([14.0, 6.0])
                        .show(ui, |ui| {
                            for hdr in ["Repository", "Frozen SHA", "Live SHA", "Status"] {
                                ui.label(
                                    RichText::new(hdr)
                                        .size(11.0)
                                        .strong()
                                        .color(p.text_muted),
                                );
                            }
                            ui.end_row();

                            // Root row
                            ui.label(
                                RichText::new("(root)")
                                    .size(11.5)
                                    .monospace()
                                    .strong()
                                    .color(p.text_primary),
                            );
                            let root_saved_lbl = ui.label(
                                RichText::new(if diff.root_saved_sha.is_empty() {
                                    "—"
                                } else {
                                    short_sha(&diff.root_saved_sha)
                                })
                                .size(11.0)
                                .monospace()
                                .color(if diff.root_saved_sha.is_empty() {
                                    p.text_muted
                                } else {
                                    p.text_secondary
                                }),
                            );
                            if !diff.root_saved_sha.is_empty() {
                                root_saved_lbl.on_hover_text(&diff.root_saved_sha);
                            }
                            let root_live_lbl = ui.label(
                                RichText::new(if diff.root_live_sha.is_empty() {
                                    "—"
                                } else {
                                    short_sha(&diff.root_live_sha)
                                })
                                .size(11.0)
                                .monospace()
                                .color(if diff.root_live_sha.is_empty() {
                                    p.text_muted
                                } else {
                                    p.accent
                                }),
                            );
                            if !diff.root_live_sha.is_empty() {
                                root_live_lbl.on_hover_text(&diff.root_live_sha);
                            }
                            render_status_pill(ui, &diff.root_status);
                            ui.end_row();

                            for entry in &diff.entries {
                                ui.label(
                                    RichText::new(&entry.id)
                                        .size(11.5)
                                        .monospace()
                                        .color(p.text_primary),
                                );
                                ui.label(
                                    RichText::new(
                                        entry
                                            .saved_sha
                                            .as_deref()
                                            .map(short_sha)
                                            .unwrap_or("—"),
                                    )
                                    .size(11.0)
                                    .monospace()
                                    .color(p.text_secondary),
                                );
                                ui.label(
                                    RichText::new(
                                        entry.live_sha.as_deref().map(short_sha).unwrap_or("—"),
                                    )
                                    .size(11.0)
                                    .monospace()
                                    .color(p.accent),
                                );
                                render_status_pill(ui, &entry.status);
                                ui.end_row();
                            }
                        });
                });
        });
    });
}

fn render_status_pill(ui: &mut Ui, status: &SnapshotEntryDiffStatus) {
    let p = theme::of(ui);
    match status {
        SnapshotEntryDiffStatus::Matched => pill(ui, "Matched", p.green_bg, p.green_fg),
        SnapshotEntryDiffStatus::Drifted { ahead, behind } => {
            pill(
                ui,
                &format!("Drifted (+{ahead} -{behind})"),
                p.violet_bg,
                p.violet_fg,
            );
        }
        SnapshotEntryDiffStatus::BranchChanged { .. } => {
            pill(ui, "Branch Changed", p.cyan_bg, p.cyan_fg);
        }
        SnapshotEntryDiffStatus::Added => pill(ui, "Added", p.cyan_bg, p.cyan_fg),
        SnapshotEntryDiffStatus::Removed => pill(ui, "Removed", p.amber_bg, p.amber_fg),
        SnapshotEntryDiffStatus::Dirty => pill(ui, "Dirty", p.amber_bg, p.amber_fg),
        SnapshotEntryDiffStatus::MissingObject => pill(ui, "Missing Commit", p.red_bg, p.red_fg),
    }
}
