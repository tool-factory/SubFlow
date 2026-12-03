use crate::ui::theme;
use egui::{
    Color32, CornerRadius, CursorIcon, Frame, Margin, Rect, RichText, ScrollArea, Sense, Stroke,
    Ui, pos2, vec2,
};

#[derive(Debug, Clone)]
pub struct WorkspaceTabSummary {
    pub session_id: u64,
    pub title: String,
    pub path_tooltip: String,
    pub is_linked_worktree: bool,
    pub is_dirty: bool,
    pub is_active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceTabBarAction {
    Select(usize),
    Close(usize),
    NewTab,
}

/// Sleek 28px obsidian Workspace Tab Bar rendered above the top toolbar for multi-repo / multi-worktree sessions.
pub fn show_workspace_tab_bar(
    ui: &mut Ui,
    tabs: &[WorkspaceTabSummary],
) -> Option<WorkspaceTabBarAction> {
    let mut action = None;
    let p = theme::of(ui);

    ui.allocate_ui_with_layout(
        vec2(ui.available_width().max(0.0), 26.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;

            let max_scroll_w = (ui.available_width() - 30.0).max(60.0);
            ScrollArea::horizontal()
                .id_salt("workspace_tabs_scroll")
                .max_width(max_scroll_w)
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for (idx, tab) in tabs.iter().enumerate() {
                            let fill = if tab.is_active {
                                p.bg_elevated
                            } else {
                                Color32::TRANSPARENT
                            };
                            let stroke = if tab.is_active {
                                Stroke::new(1.0, p.border_strong)
                            } else {
                                Stroke::NONE
                            };
                            let frame_resp = Frame::new()
                                .fill(fill)
                                .stroke(stroke)
                                .corner_radius(CornerRadius::same(5))
                                .inner_margin(Margin::symmetric(8, 3))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 5.0;
                                        if tab.is_linked_worktree {
                                            let (dot_rect, _) = ui.allocate_exact_size(
                                                vec2(6.0, 6.0),
                                                Sense::hover(),
                                            );
                                            ui.painter().circle_filled(
                                                dot_rect.center(),
                                                3.0,
                                                p.cyan_fg,
                                            );
                                        }
                                        let title_col = if tab.is_active {
                                            p.text_primary
                                        } else {
                                            p.text_secondary
                                        };
                                        let lbl_resp = ui
                                            .scope(|ui| {
                                                ui.set_max_width(180.0);
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&tab.title)
                                                            .size(11.5)
                                                            .strong()
                                                            .color(title_col),
                                                    )
                                                    .truncate()
                                                    .sense(Sense::click()),
                                                )
                                            })
                                            .inner
                                            .on_hover_text(&tab.path_tooltip)
                                            .on_hover_cursor(CursorIcon::PointingHand);
                                        if lbl_resp.clicked() {
                                            action = Some(WorkspaceTabBarAction::Select(idx));
                                        } else if tabs.len() > 1 && lbl_resp.middle_clicked() {
                                            action = Some(WorkspaceTabBarAction::Close(idx));
                                        }
                                        if tab.is_dirty {
                                            let (dot_rect, _) = ui.allocate_exact_size(
                                                vec2(6.0, 6.0),
                                                Sense::hover(),
                                            );
                                            ui.painter().circle_filled(
                                                dot_rect.center(),
                                                2.5,
                                                p.amber_fg,
                                            );
                                        }
                                        if tabs.len() > 1 {
                                            let close_resp = ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new("×")
                                                            .size(11.0)
                                                            .color(p.text_muted),
                                                    )
                                                    .frame(false)
                                                    .min_size(vec2(14.0, 14.0)),
                                                )
                                                .on_hover_text("Close tab (Ctrl+W)")
                                                .on_hover_cursor(CursorIcon::PointingHand);
                                            if close_resp.clicked() {
                                                action = Some(WorkspaceTabBarAction::Close(idx));
                                            }
                                        }
                                    });
                                });

                            let rect = frame_resp.response.rect;
                            if tab.is_active {
                                let accent_bar = Rect::from_min_max(
                                    pos2(rect.left() + 4.0, rect.bottom() - 2.0),
                                    pos2(rect.right() - 4.0, rect.bottom()),
                                );
                                ui.painter().rect_filled(
                                    accent_bar,
                                    CornerRadius::same(1),
                                    p.accent,
                                );
                            }
                        }
                    });
                });

            let new_btn = ui
                .add(
                    egui::Button::new(
                        RichText::new("+")
                            .size(13.0)
                            .strong()
                            .color(p.text_secondary),
                    )
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::new(1.0, p.border_subtle))
                    .corner_radius(CornerRadius::same(5))
                    .min_size(vec2(22.0, 20.0)),
                )
                .on_hover_text("New workspace tab (Ctrl+T)")
                .on_hover_cursor(CursorIcon::PointingHand);
            if new_btn.clicked() {
                action = Some(WorkspaceTabBarAction::NewTab);
            }
        },
    );

    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ThemeMode;
    use egui::{Context, RawInput};

    fn sample_tabs() -> Vec<WorkspaceTabSummary> {
        vec![
            WorkspaceTabSummary {
                session_id: 1,
                title: "SubFlow".to_string(),
                path_tooltip: "f:/Source/SubFlow".to_string(),
                is_linked_worktree: true,
                is_dirty: true,
                is_active: true,
            },
            WorkspaceTabSummary {
                session_id: 2,
                title: "extremely-long-repository-name-that-must-truncate-cleanly-within-the-tab-bar-budget"
                    .to_string(),
                path_tooltip: "f:/Source/extremely-long-repository-name".to_string(),
                is_linked_worktree: true,
                is_dirty: true,
                is_active: false,
            },
        ]
    }

    fn assert_renders_in_theme(mode: ThemeMode) {
        let tabs = sample_tabs();
        let ctx = Context::default();
        theme::apply_theme(&ctx, mode, 1.0);

        let mut captured_action = None;
        let mut output = ctx.run_ui(RawInput::default(), |ui| {
            captured_action = show_workspace_tab_bar(ui, &tabs);
        });
        output.textures_delta.clear();

        assert_eq!(captured_action, None);
        assert!(
            !output.shapes.is_empty(),
            "Expected painted shapes for mode {mode:?}"
        );
    }

    #[test]
    fn test_workspace_tab_bar_renders_obsidian_dark() {
        assert_renders_in_theme(ThemeMode::ObsidianDark);
    }

    #[test]
    fn test_workspace_tab_bar_renders_crisp_light() {
        assert_renders_in_theme(ThemeMode::CrispLight);
    }
}
