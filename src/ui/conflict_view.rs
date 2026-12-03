use crate::git::branch::ActiveGitOp;
use crate::git::conflict::{
    ConflictChoice, ConflictKind, ConflictSegment, ThreeWayBlobs, UnmergedFile,
    render_resolved_content,
};
use crate::ui::{
    card_frame, danger_button, empty_state, ghost_button, hairline, pill, primary_button,
    section_header, terminal_frame, theme,
};
use egui::{
    Color32, CornerRadius, CursorIcon, Frame, Margin, Rect, RichText, ScrollArea, Sense, Stroke,
    Ui, vec2,
};
use std::collections::HashMap;

#[derive(Debug, Default)]
pub struct ConflictUiState {
    pub unmerged_files: Vec<UnmergedFile>,
    pub active_op: ActiveGitOp,
    pub selected_path: Option<String>,
    pub blobs: Option<ThreeWayBlobs>,
    pub segments: Vec<ConflictSegment>,
    pub uses_crlf: bool,
    pub choices: HashMap<usize, ConflictChoice>,
    pub loading: bool,
}

impl ConflictUiState {
    pub fn reset(&mut self) {
        self.unmerged_files.clear();
        self.active_op = ActiveGitOp::None;
        self.selected_path = None;
        self.blobs = None;
        self.segments.clear();
        self.uses_crlf = false;
        self.choices.clear();
        self.loading = false;
    }

    pub fn selected_file(&self) -> Option<&UnmergedFile> {
        let sel = self.selected_path.as_deref()?;
        self.unmerged_files.iter().find(|f| f.path == sel)
    }
}

#[derive(Debug, Clone)]
pub enum ConflictAction {
    SelectFile(String),
    ResolveWholeFile {
        file: UnmergedFile,
        choose_ours: bool,
    },
    SaveResolvedContent {
        path: String,
        content: String,
        mark_resolved: bool,
    },
    ResolveSubmodulePointer {
        file: UnmergedFile,
        sha: String,
    },
    OpenInEditor(String),
    AbortActiveOp(ActiveGitOp),
    ContinueActiveOp(ActiveGitOp),
    SkipActiveOp(ActiveGitOp),
}

pub fn show_conflict_view(ui: &mut Ui, state: &mut ConflictUiState, out: &mut Vec<ConflictAction>) {
    let p = theme::of(ui);

    // 1. Active Git operation banner (Merge / Rebase / Cherry-Pick / Revert)
    if let Some(op_label) = state.active_op.label() {
        Frame::new()
            .fill(p.amber_bg)
            .stroke(Stroke::new(1.0, p.amber_fg))
            .corner_radius(CornerRadius::same(theme::RADIUS_MD))
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{op_label} in progress"))
                            .strong()
                            .color(p.amber_fg),
                    );
                    let remaining = state.unmerged_files.len();
                    let status_msg = if remaining == 0 {
                        "All conflicts resolved — ready to continue.".to_string()
                    } else {
                        format!("{remaining} unmerged file(s) remaining.")
                    };
                    ui.label(RichText::new(status_msg).size(12.0).color(p.text_body));

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if matches!(
                            state.active_op,
                            ActiveGitOp::Merge
                                | ActiveGitOp::Rebase
                                | ActiveGitOp::Am
                                | ActiveGitOp::CherryPick
                                | ActiveGitOp::Revert
                        ) {
                            if danger_button(ui, &format!("Abort {op_label}")).clicked() {
                                out.push(ConflictAction::AbortActiveOp(state.active_op));
                            }
                            if state.active_op == ActiveGitOp::Am
                                && ghost_button(
                                    ui,
                                    RichText::new("Skip Patch").size(12.0).color(p.amber_fg),
                                )
                                .on_hover_text("Skip the current conflicting patch (git am --skip)")
                                .clicked()
                            {
                                out.push(ConflictAction::SkipActiveOp(ActiveGitOp::Am));
                            }
                            if primary_button(ui, &format!("Continue {op_label}"), remaining == 0)
                                .clicked()
                            {
                                out.push(ConflictAction::ContinueActiveOp(state.active_op));
                            }
                        }
                    });
                });
            });
        ui.add_space(8.0);
    }

    if state.unmerged_files.is_empty() {
        empty_state(
            ui,
            "No merge conflicts",
            "All index stages are clean. Conflicts appear here during merge, rebase, cherry-pick, or revert.",
            None,
        );
        return;
    }

    // Rebase swaps stage 2 ("ours" = onto/upstream) and stage 3 ("theirs" = replayed commit)
    let (ours_title, theirs_title) = if state.active_op == ActiveGitOp::Rebase {
        ("Upstream / Onto (Stage 2)", "Replayed Commit (Stage 3)")
    } else {
        ("Ours / HEAD (Stage 2)", "Theirs / Incoming (Stage 3)")
    };

    let available = ui.available_size();
    let left_w = (available.x * 0.28).clamp(190.0, 290.0);
    let body_h = available.y.max(220.0);

    ui.allocate_ui(vec2(available.x.max(0.0), body_h), |ui| {
        ui.horizontal_top(|ui| {
            // Left: unmerged files checklist
            ui.vertical(|ui| {
                ui.set_width(left_w);
                section_header(
                    ui,
                    &format!("UNMERGED FILES ({})", state.unmerged_files.len()),
                );
                ui.add_space(6.0);
                ScrollArea::vertical()
                    .id_salt("conflict_files_list")
                    .max_height((body_h - 28.0).max(120.0))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let files_snapshot = state.unmerged_files.clone();
                        for file in &files_snapshot {
                            let is_sel = state.selected_path.as_deref() == Some(file.path.as_str());
                            let mut prepared = Frame::new()
                                .fill(if is_sel {
                                    p.bg_selected
                                } else {
                                    Color32::TRANSPARENT
                                })
                                .corner_radius(CornerRadius::same(theme::RADIUS_SM))
                                .inner_margin(Margin::symmetric(8, 6))
                                .begin(ui);
                            {
                                let ui = &mut prepared.content_ui;
                                ui.set_width(ui.available_width().max(0.0));
                                ui.horizontal(|ui| {
                                    let (bg, fg) = if file.is_submodule {
                                        (p.violet_bg, p.violet_fg)
                                    } else {
                                        (p.red_bg, p.red_fg)
                                    };
                                    pill(ui, file.kind.label(), bg, fg);
                                });
                                ui.add_space(2.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&file.path)
                                            .size(12.0)
                                            .monospace()
                                            .color(if is_sel {
                                                p.text_primary
                                            } else {
                                                p.text_body
                                            }),
                                    )
                                    .truncate(),
                                );
                            }
                            let row_rect =
                                prepared.frame.widget_rect(prepared.content_ui.min_rect());
                            if !is_sel && ui.rect_contains_pointer(row_rect) {
                                prepared.frame.fill = p.bg_hover;
                            }
                            let resp = prepared
                                .end(ui)
                                .interact(Sense::click())
                                .on_hover_text(&file.path)
                                .on_hover_cursor(CursorIcon::PointingHand);
                            if is_sel {
                                let bar = Rect::from_min_size(
                                    egui::pos2(resp.rect.min.x, resp.rect.min.y + 3.0),
                                    vec2(2.0, (resp.rect.height() - 6.0).max(4.0)),
                                );
                                ui.painter().rect_filled(bar, CornerRadius::same(1), p.accent);
                            }
                            if resp.clicked() {
                                out.push(ConflictAction::SelectFile(file.path.clone()));
                            }
                        }
                    });
            });

            ui.add_space(8.0);

            // Right: structured conflict resolver
            let right_w = (available.x - left_w - 28.0).max(240.0);
            ui.vertical(|ui| {
                terminal_frame(ui).show(ui, |ui| {
                    ui.set_min_size(vec2(right_w, (body_h - 22.0).max(160.0)));
                    ui.set_max_size(vec2(right_w, (body_h - 22.0).max(160.0)));

                let Some(file) = state.selected_file().cloned() else {
                    empty_state(
                        ui,
                        "Select a conflicted file",
                        "Choose an unmerged file on the left to inspect stages and resolve conflicts.",
                        None,
                    );
                    return;
                };

                // Header bar: conflicted file path + kind pill on row 1, whole-file resolution
                // actions wrapped cleanly on row 2 so long paths never collide or clip.
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if state.loading {
                            ui.spinner();
                        }
                        pill(ui, file.kind.label(), p.red_bg, p.red_fg);
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&file.path)
                                        .size(12.5)
                                        .monospace()
                                        .strong()
                                        .color(p.text_primary),
                                )
                                .truncate(),
                            )
                            .on_hover_text(&file.path);
                        });
                    });
                });
                if !file.is_submodule {
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        if ghost_button(
                            ui,
                            RichText::new(format!("Use {ours_title}"))
                                .size(11.0)
                                .color(p.green_fg),
                        )
                        .clicked()
                        {
                            out.push(ConflictAction::ResolveWholeFile {
                                file: file.clone(),
                                choose_ours: true,
                            });
                        }
                        if ghost_button(
                            ui,
                            RichText::new(format!("Use {theirs_title}"))
                                .size(11.0)
                                .color(p.cyan_fg),
                        )
                        .clicked()
                        {
                            out.push(ConflictAction::ResolveWholeFile {
                                file: file.clone(),
                                choose_ours: false,
                            });
                        }
                        if ghost_button(
                            ui,
                            RichText::new("Open in Editor")
                                .size(11.5)
                                .color(p.accent),
                        )
                        .clicked()
                        {
                            out.push(ConflictAction::OpenInEditor(file.path.clone()));
                        }
                    });
                }
                ui.add_space(6.0);
                hairline(ui);
                ui.add_space(8.0);

                // Case A: Submodule mode-160000 pointer conflict
                if file.kind == ConflictKind::SubmodulePointer {
                    card_frame(ui).show(ui, |ui| {
                        ui.label(
                            RichText::new("Submodule Gitlink Pointer Conflict (mode 160000)")
                                .strong()
                                .color(p.violet_fg),
                        );
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(
                                "Choose which submodule commit SHA to check out and stage in the parent repository.",
                            )
                            .size(12.0)
                            .color(p.text_secondary),
                        );
                        ui.add_space(8.0);
                        egui::Grid::new("sm_conflict_grid")
                            .num_columns(3)
                            .spacing([12.0, 6.0])
                            .show(ui, |ui| {
                                if let Some(base) = &file.base_sha {
                                    ui.label(RichText::new("Base (Stage 1)").color(p.text_muted));
                                    ui.label(RichText::new(crate::git::short_sha(base)).monospace());
                                    ui.label("");
                                    ui.end_row();
                                }
                                if let Some(ours) = &file.ours_sha {
                                    ui.label(RichText::new(ours_title).color(p.green_fg));
                                    ui.label(RichText::new(crate::git::short_sha(ours)).monospace());
                                    if primary_button(ui, "Use Ours SHA", true).clicked() {
                                        out.push(ConflictAction::ResolveSubmodulePointer {
                                            file: file.clone(),
                                            sha: ours.clone(),
                                        });
                                    }
                                    ui.end_row();
                                }
                                if let Some(theirs) = &file.theirs_sha {
                                    ui.label(RichText::new(theirs_title).color(p.cyan_fg));
                                    ui.label(
                                        RichText::new(crate::git::short_sha(theirs)).monospace(),
                                    );
                                    if primary_button(ui, "Use Theirs SHA", true).clicked() {
                                        out.push(ConflictAction::ResolveSubmodulePointer {
                                            file: file.clone(),
                                            sha: theirs.clone(),
                                        });
                                    }
                                    ui.end_row();
                                }
                            });
                    });
                    return;
                }

                // Case B: Delete / Modify conflicts
                if matches!(
                    file.kind,
                    ConflictKind::DeletedByTheirs
                        | ConflictKind::DeletedByOurs
                        | ConflictKind::BothDeleted
                ) {
                    card_frame(ui).show(ui, |ui| {
                        ui.label(
                            RichText::new(format!("File Tree Conflict: {}", file.kind.label()))
                                .strong()
                                .color(p.amber_fg),
                        );
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(
                                "One side modified this file while the other deleted it. Choose whether to keep the surviving version or delete the file via `git rm`.",
                            )
                            .size(12.0)
                            .color(p.text_secondary),
                        );
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            let ours_deletes = matches!(
                                file.kind,
                                ConflictKind::DeletedByOurs | ConflictKind::BothDeleted
                            );
                            let theirs_deletes = matches!(
                                file.kind,
                                ConflictKind::DeletedByTheirs | ConflictKind::BothDeleted
                            );
                            let ours_btn = if ours_deletes {
                                format!("Delete File ({ours_title})")
                            } else {
                                format!("Keep ({ours_title})")
                            };
                            let theirs_btn = if theirs_deletes {
                                format!("Delete File ({theirs_title})")
                            } else {
                                format!("Keep ({theirs_title})")
                            };
                            if primary_button(ui, &ours_btn, true).clicked() {
                                out.push(ConflictAction::ResolveWholeFile {
                                    file: file.clone(),
                                    choose_ours: true,
                                });
                            }
                            if primary_button(ui, &theirs_btn, true).clicked() {
                                out.push(ConflictAction::ResolveWholeFile {
                                    file: file.clone(),
                                    choose_ours: false,
                                });
                            }
                        });
                    });
                    return;
                }

                // Case C: Binary conflict
                if state.blobs.as_ref().is_some_and(|b| b.is_binary) {
                    card_frame(ui).show(ui, |ui| {
                        ui.label(
                            RichText::new("Binary file conflict")
                                .strong()
                                .color(p.amber_fg),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("Inline block merging is unavailable for binary files. Choose either whole side above.")
                                .size(12.0)
                                .color(p.text_secondary),
                        );
                    });
                    return;
                }

                // Case D: Structured per-hunk text conflict resolver
                let conflict_count = state
                    .segments
                    .iter()
                    .filter(|s| matches!(s, ConflictSegment::Conflict(_)))
                    .count();
                let (rendered_preview, unresolved_count) =
                    render_resolved_content(&state.segments, &state.choices, state.uses_crlf);

                ui.horizontal(|ui| {
                    let msg = if conflict_count == 0 {
                        "No conflict markers remain in working file.".to_string()
                    } else if unresolved_count == 0 {
                        format!("All {conflict_count} conflict block(s) resolved.")
                    } else {
                        format!("{unresolved_count} of {conflict_count} block(s) unresolved")
                    };
                    ui.label(
                        RichText::new(msg).size(12.0).color(if unresolved_count == 0 {
                            p.green_fg
                        } else {
                            p.amber_fg
                        }),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if primary_button(ui, "Save & Mark Resolved", unresolved_count == 0)
                            .on_hover_text("Write resolved file and run `git add`")
                            .clicked()
                        {
                            out.push(ConflictAction::SaveResolvedContent {
                                path: file.path.clone(),
                                content: rendered_preview.clone(),
                                mark_resolved: true,
                            });
                        }
                    });
                });
                ui.add_space(6.0);

                ScrollArea::vertical()
                    .id_salt("conflict_blocks_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for seg in &state.segments {
                            match seg {
                                ConflictSegment::Clean(text) => {
                                    let preview: String =
                                        text.lines().take(6).collect::<Vec<_>>().join("\n");
                                    if !preview.is_empty() {
                                        ui.label(
                                            RichText::new(preview)
                                                .size(11.5)
                                                .monospace()
                                                .color(p.text_muted),
                                        );
                                    }
                                }
                                ConflictSegment::Conflict(block) => {
                                    let chosen = state.choices.get(&block.index).copied();
                                    let border = if chosen.is_some() {
                                        p.green_gutter
                                    } else {
                                        p.amber_fg
                                    };
                                    Frame::new()
                                        .fill(p.bg_elevated)
                                        .stroke(Stroke::new(1.0, border))
                                        .corner_radius(CornerRadius::same(theme::RADIUS_MD))
                                        .inner_margin(Margin::same(10))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width().max(0.0));
                                            ui.horizontal_wrapped(|ui| {
                                                ui.label(
                                                    RichText::new(format!(
                                                        "Conflict #{}",
                                                        block.index + 1
                                                    ))
                                                    .strong()
                                                    .color(if chosen.is_some() {
                                                        p.green_fg
                                                    } else {
                                                        p.amber_fg
                                                    }),
                                                );
                                                for (choice, lbl, col) in [
                                                    (ConflictChoice::Ours, ours_title, p.green_fg),
                                                    (ConflictChoice::Theirs, theirs_title, p.cyan_fg),
                                                    (
                                                        ConflictChoice::BothOursFirst,
                                                        "Both (Ours + Theirs)",
                                                        p.violet_fg,
                                                    ),
                                                    (
                                                        ConflictChoice::BothTheirsFirst,
                                                        "Both (Theirs + Ours)",
                                                        p.violet_fg,
                                                    ),
                                                ] {
                                                    let active = chosen == Some(choice);
                                                    let btn = egui::Button::new(
                                                        RichText::new(lbl).size(11.0).color(
                                                            if active { p.accent_text } else { col },
                                                        ),
                                                    )
                                                    .fill(if active {
                                                        p.accent
                                                    } else {
                                                        p.bg_sidebar
                                                    })
                                                    .stroke(Stroke::new(
                                                        1.0,
                                                        if active {
                                                            p.accent
                                                        } else {
                                                            p.border_subtle
                                                        },
                                                    ))
                                                    .corner_radius(CornerRadius::same(
                                                        theme::RADIUS_SM,
                                                    ));
                                                    if ui
                                                        .add(btn)
                                                        .on_hover_cursor(CursorIcon::PointingHand)
                                                        .clicked()
                                                    {
                                                        state.choices.insert(block.index, choice);
                                                    }
                                                }
                                            });

                                            ui.add_space(6.0);
                                            let half_w = ((ui.available_width() - 12.0) * 0.5)
                                                .max(100.0);
                                            ui.horizontal_top(|ui| {
                                                Frame::new()
                                                    .fill(p.green_diff_bg)
                                                    .corner_radius(CornerRadius::same(4))
                                                    .inner_margin(Margin::same(6))
                                                    .show(ui, |ui| {
                                                        ui.set_width(half_w);
                                                        ui.label(
                                                            RichText::new(ours_title)
                                                                .size(10.5)
                                                                .strong()
                                                                .color(p.green_fg),
                                                        );
                                                        ui.label(
                                                            RichText::new(&block.ours)
                                                                .size(11.5)
                                                                .monospace()
                                                                .color(p.text_primary),
                                                        );
                                                    });
                                                ui.add_space(4.0);
                                                Frame::new()
                                                    .fill(p.cyan_diff_bg)
                                                    .corner_radius(CornerRadius::same(4))
                                                    .inner_margin(Margin::same(6))
                                                    .show(ui, |ui| {
                                                        ui.set_width(half_w);
                                                        ui.label(
                                                            RichText::new(theirs_title)
                                                                .size(10.5)
                                                                .strong()
                                                                .color(p.cyan_fg),
                                                        );
                                                        ui.label(
                                                            RichText::new(&block.theirs)
                                                                .size(11.5)
                                                                .monospace()
                                                                .color(p.text_primary),
                                                        );
                                                    });
                                            });
                                            if let Some(base) = &block.base {
                                                ui.add_space(4.0);
                                                egui::CollapsingHeader::new(
                                                    RichText::new("Common Ancestor (Base / Stage 1)")
                                                        .size(11.0)
                                                        .color(p.text_muted),
                                                )
                                                .id_salt(("conflict_base", block.index))
                                                .show(ui, |ui| {
                                                    ui.label(
                                                        RichText::new(base)
                                                            .size(11.0)
                                                            .monospace()
                                                            .color(p.text_secondary),
                                                    );
                                                });
                                            }
                                        });
                                    ui.add_space(6.0);
                                }
                            }
                        }
                    });
                });
            });
        });
    });
}
