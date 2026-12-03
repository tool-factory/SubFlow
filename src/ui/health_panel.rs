use crate::git::health::{HealthIssue, HealthIssueKind, HealthSeverity};
use crate::ui::export::ExportFormat;
use crate::ui::{
    FocusTarget, UiAction, WorkspaceTab, card_frame, dropdown_menu_button, empty_state,
    ghost_button, pill, primary_button, status_dot, theme,
};
use egui::{CornerRadius, CursorIcon, Margin, Rect, RichText, ScrollArea, Stroke, Ui, vec2};

#[derive(Debug, Default)]
pub struct HealthUiState {
    pub issues: Vec<HealthIssue>,
    pub scanning: bool,
}

impl HealthUiState {
    pub fn error_count(&self) -> usize {
        self.issues
            .iter()
            .filter(|i| i.severity == HealthSeverity::Error)
            .count()
    }

    pub fn warning_count(&self) -> usize {
        self.issues
            .iter()
            .filter(|i| i.severity == HealthSeverity::Warning)
            .count()
    }

    pub fn safe_fixable_count(&self) -> usize {
        self.issues.iter().filter(|i| i.safe_for_batch_fix).count()
    }
}

pub fn show_health_panel(ui: &mut Ui, state: &HealthUiState, actions: &mut Vec<UiAction>) {
    let errors = state.error_count();
    let warnings = state.warning_count();
    let info = state.issues.len().saturating_sub(errors + warnings);
    let safe_fixable = state.safe_fixable_count();

    ui.horizontal(|ui| {
        if errors > 0 {
            pill(ui, &format!("{errors} error(s)"), theme::of(ui).red_bg, theme::of(ui).red_fg);
        }
        if warnings > 0 {
            pill(
                ui,
                &format!("{warnings} warning(s)"),
                theme::of(ui).amber_bg,
                theme::of(ui).amber_fg,
            );
        }
        if info > 0 {
            pill(ui, &format!("{info} info"), theme::of(ui).cyan_bg, theme::of(ui).cyan_fg);
        }
        if state.scanning {
            ui.spinner();
            ui.label(
                RichText::new("Scanning submodules...")
                    .size(12.0)
                    .color(theme::of(ui).text_muted),
            );
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if safe_fixable > 0
                && primary_button(
                    ui,
                    &format!("Fix All Safe ({safe_fixable})"),
                    !state.scanning,
                )
                .on_hover_text(
                    "Safely fix non-destructive issues (sync URLs, init uninitialized, checkout tracked branch on clean detached submodules)",
                )
                .clicked()
            {
                actions.push(UiAction::FixAllSafeHealthIssues);
            }

            if ghost_button(
                ui,
                RichText::new("Re-scan")
                    .size(12.0)
                    .color(theme::of(ui).text_secondary),
            )
            .clicked()
            {
                actions.push(UiAction::RunHealthAudit);
            }

            dropdown_menu_button(ui, "Export", theme::of(ui).text_secondary, 12.0, false, |ui| {
                    if ui.button("Export Markdown (.md)...").clicked() {
                        actions.push(UiAction::ExportHealthReport(ExportFormat::Markdown));
                        ui.close();
                    }
                    if ui.button("Export JSON (.json)...").clicked() {
                        actions.push(UiAction::ExportHealthReport(ExportFormat::Json));
                        ui.close();
                    }
                },
            );
        });
    });

    ui.add_space(10.0);

    if state.issues.is_empty() {
        if state.scanning {
            ui.add_space(56.0);
            ui.vertical_centered(|ui| {
                ui.spinner();
                ui.add_space(10.0);
                ui.label(
                    RichText::new("Running submodule health audit...")
                        .size(13.5)
                        .color(theme::of(ui).text_secondary),
                );
            });
        } else {
            empty_state(
                ui,
                "All submodules are healthy",
                "No unpushed commits, URL mismatches, detached HEADs, or uninitialized submodules detected.",
                None,
            );
        }
        return;
    }

    ScrollArea::vertical()
        .id_salt("health_issues_list")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for issue in &state.issues {
                let (accent_col, sev_bg, sev_fg) = match issue.severity {
                    HealthSeverity::Error => (
                        theme::of(ui).red_fg,
                        theme::of(ui).red_bg,
                        theme::of(ui).red_fg,
                    ),
                    HealthSeverity::Warning => (
                        theme::of(ui).amber_fg,
                        theme::of(ui).amber_bg,
                        theme::of(ui).amber_fg,
                    ),
                    HealthSeverity::Info => (
                        theme::of(ui).cyan_fg,
                        theme::of(ui).cyan_bg,
                        theme::of(ui).cyan_fg,
                    ),
                };

                let mut prepared = card_frame(ui)
                    .inner_margin(Margin {
                        left: 16,
                        right: 14,
                        top: 10,
                        bottom: 10,
                    })
                    .begin(ui);

                {
                    let ui = &mut prepared.content_ui;
                    // Top row: status dot + severity pill + truncated submodule ID on left,
                    // right-aligned fix & Inspect buttons rendered first so long IDs never clip them
                    ui.horizontal(|ui| {
                        status_dot(ui, accent_col, issue.severity.label());
                        pill(ui, issue.severity.label(), sev_bg, sev_fg);

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if let Some(lbl) = &issue.fix_label {
                                let clicked = match &issue.kind {
                                    HealthIssueKind::DriftedPointer { .. } => {
                                        let r = ghost_button(
                                            ui,
                                            RichText::new(lbl)
                                                .size(12.0)
                                                .color(theme::of(ui).violet_fg),
                                        );
                                        if r.clicked() {
                                            actions.push(UiAction::SwitchTab(
                                                WorkspaceTab::PointerSync,
                                            ));
                                        }
                                        false
                                    }
                                    HealthIssueKind::DiamondVersionSkew { .. } => {
                                        let r = ghost_button(
                                            ui,
                                            RichText::new(lbl)
                                                .size(12.0)
                                                .color(theme::of(ui).amber_fg),
                                        );
                                        if r.clicked() {
                                            actions.push(UiAction::OpenTopologyView);
                                        }
                                        false
                                    }
                                    _ => ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(lbl)
                                                    .size(12.0)
                                                    .color(theme::of(ui).text_primary),
                                            )
                                            .fill(theme::of(ui).bg_sidebar)
                                            .stroke(Stroke::new(1.0, theme::of(ui).border_strong))
                                            .corner_radius(CornerRadius::same(theme::RADIUS_SM)),
                                        )
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .clicked(),
                                };
                                if clicked {
                                    actions.push(UiAction::FixHealthIssue(issue.clone()));
                                }
                            }

                            if ghost_button(
                                ui,
                                RichText::new("Inspect")
                                    .size(11.5)
                                    .color(theme::of(ui).text_secondary),
                            )
                            .clicked()
                            {
                                let focus_target = if issue.submodule_id == "(root)" {
                                    FocusTarget::Root
                                } else {
                                    FocusTarget::Submodule(issue.submodule_id.clone())
                                };
                                actions.push(UiAction::Focus(focus_target));
                                match &issue.kind {
                                    HealthIssueKind::DirtySubmodule { .. }
                                    | HealthIssueKind::MergeConflict => {
                                        actions
                                            .push(UiAction::SwitchTab(WorkspaceTab::ChangesDiff));
                                    }
                                    HealthIssueKind::PrunableWorktree { .. } => {
                                        actions.push(UiAction::OpenWorktreesView);
                                    }
                                    _ => {
                                        actions
                                            .push(UiAction::SwitchTab(WorkspaceTab::SubmoduleInfo));
                                    }
                                }
                            }

                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&issue.submodule_id)
                                                .strong()
                                                .monospace()
                                                .color(theme::of(ui).text_primary),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(&issue.submodule_id);
                                },
                            );
                        });
                    });

                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(&issue.title)
                            .size(12.5)
                            .strong()
                            .color(theme::of(ui).text_primary),
                    );
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(&issue.detail)
                            .size(12.0)
                            .color(theme::of(ui).text_secondary),
                    );
                }

                let card_rect = prepared.frame.widget_rect(prepared.content_ui.min_rect());
                if ui.rect_contains_pointer(card_rect) {
                    prepared.frame.stroke = Stroke::new(1.0, theme::of(ui).border_strong);
                }
                let resp = prepared.end(ui);

                // Crisp 3px semantic left-accent stripe for instant visual triage
                let stripe = Rect::from_min_size(
                    egui::pos2(resp.rect.min.x + 1.0, resp.rect.min.y + 4.0),
                    vec2(3.0, (resp.rect.height() - 8.0).max(6.0)),
                );
                ui.painter()
                    .rect_filled(stripe, CornerRadius::same(2), accent_col);

                ui.add_space(6.0);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn issue(sev: HealthSeverity, safe: bool) -> HealthIssue {
        HealthIssue {
            id: "id".into(),
            submodule_id: "libs/a".into(),
            submodule_path: PathBuf::from("/repo/libs/a"),
            parent_repo_path: PathBuf::from("/repo"),
            rel_path_in_parent: "libs/a".into(),
            severity: sev,
            title: "t".into(),
            detail: "d".into(),
            fix_label: Some("Fix".into()),
            safe_for_batch_fix: safe,
            kind: HealthIssueKind::UninitializedSubmodule,
        }
    }

    #[test]
    fn test_health_ui_state_counts() {
        let st = HealthUiState {
            issues: vec![
                issue(HealthSeverity::Error, false),
                issue(HealthSeverity::Warning, true),
                issue(HealthSeverity::Warning, true),
                issue(HealthSeverity::Info, false),
            ],
            scanning: false,
        };
        assert_eq!(st.error_count(), 1);
        assert_eq!(st.warning_count(), 2);
        assert_eq!(st.safe_fixable_count(), 2);
    }
}
