use crate::config::{CommandPreset, SubmoduleGroup};
use crate::git::{InitState, RepoSnapshot, SubmoduleNode};
use crate::runner::{ForeachRunState, TargetStatus};
use crate::ui::{
    FocusTarget, TreeFilter, UiAction, empty_state, ghost_button, hairline, search_icon,
    status_dot, theme,
};
use egui::{
    Color32, CornerRadius, CursorIcon, Frame, Margin, Rect, RichText, ScrollArea, Sense, Stroke,
    Ui, pos2, vec2,
};
use std::collections::HashSet;

pub struct TreeViewState {
    pub search: String,
    pub filter: TreeFilter,
    pub selected_ids: HashSet<String>,
    pub include_root_in_foreach: bool,
    pub include_nested_in_foreach: bool,
    pub collapsed_ids: HashSet<String>,
}

impl Default for TreeViewState {
    fn default() -> Self {
        Self {
            search: String::new(),
            filter: TreeFilter::All,
            selected_ids: HashSet::new(),
            include_root_in_foreach: false,
            include_nested_in_foreach: true,
            collapsed_ids: HashSet::new(),
        }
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

impl TreeViewState {
    pub fn node_matches_filter(&self, node: &SubmoduleNode) -> bool {
        let q = self.search.trim();
        let search_ok = q.is_empty()
            || contains_ignore_ascii_case(&node.id, q)
            || contains_ignore_ascii_case(&node.name, q)
            || contains_ignore_ascii_case(node.branch.display(), q);
        if !search_ok {
            return false;
        }
        match self.filter {
            TreeFilter::All => true,
            TreeFilter::Dirty => node.is_dirty(),
            TreeFilter::Drift => node.is_drifted(),
            TreeFilter::Detached => node.branch.is_detached(),
            TreeFilter::Uninitialized => node.state == InitState::Uninitialized,
        }
    }

    pub fn subtree_has_match(&self, node: &SubmoduleNode) -> bool {
        self.node_matches_filter(node) || node.children.iter().any(|c| self.subtree_has_match(c))
    }
}

#[allow(clippy::too_many_arguments)]
pub fn show_submodule_tree(
    ui: &mut Ui,
    snapshot: &RepoSnapshot,
    state: &mut TreeViewState,
    focus: &FocusTarget,
    last_run: Option<&ForeachRunState>,
    presets: &[CommandPreset],
    groups: &[SubmoduleGroup],
    actions: &mut Vec<UiAction>,
) {
    // 1. Minimalist Search Input with focus ring & Esc-to-clear
    let search_id = egui::Id::unique("sidebar_submodule_search");
    let search_focused = ui.memory(|m| m.has_focus(search_id));
    Frame::new()
        .fill(theme::of(ui).bg_elevated)
        .stroke(Stroke::new(
            1.0,
            if search_focused {
                theme::of(ui).accent_border
            } else {
                theme::of(ui).border_subtle
            },
        ))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(Margin::symmetric(8, 5))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                search_icon(
                    ui,
                    if search_focused {
                        theme::of(ui).accent
                    } else {
                        theme::of(ui).text_muted
                    },
                );
                let clear_reserve = if state.search.is_empty() { 0.0 } else { 22.0 };
                let input_w = (ui.available_width() - clear_reserve).max(60.0);
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut state.search)
                        .id(search_id)
                        .frame(Frame::NONE)
                        .align(egui::Align2::LEFT_CENTER)
                        .hint_text(
                            RichText::new("Filter submodules...").color(theme::of(ui).text_muted),
                        )
                        .desired_width(input_w),
                );
                if resp.has_focus()
                    && !state.search.is_empty()
                    && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
                {
                    state.search.clear();
                }
                if !state.search.is_empty()
                    && ghost_button(ui, RichText::new("×").color(theme::of(ui).text_secondary))
                        .on_hover_text("Clear filter (Esc)")
                        .clicked()
                {
                    state.search.clear();
                }
            });
        });

    ui.add_space(theme::SPACE_SM - 2.0);

    // 2. Calm Filter Pills with active border & pointer cursor
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        for f in TreeFilter::ALL {
            let count = match f {
                TreeFilter::All => snapshot.flat_submodules.len(),
                TreeFilter::Dirty => snapshot.dirty_count(),
                TreeFilter::Drift => snapshot.drifted_count(),
                TreeFilter::Detached => snapshot
                    .flat_submodules
                    .iter()
                    .filter(|s| s.branch.is_detached())
                    .count(),
                TreeFilter::Uninitialized => snapshot
                    .flat_submodules
                    .iter()
                    .filter(|s| s.state == InitState::Uninitialized)
                    .count(),
            };
            let active = state.filter == f;
            let text = if count > 0 || f == TreeFilter::All {
                format!("{} {count}", f.label())
            } else {
                f.label().to_string()
            };
            let fill = if active {
                theme::of(ui).accent_bg
            } else {
                Color32::TRANSPARENT
            };
            let stroke = if active {
                Stroke::new(1.0, theme::of(ui).accent_border)
            } else {
                Stroke::NONE
            };
            let fg = if active {
                theme::of(ui).accent
            } else if count == 0 && f != TreeFilter::All {
                theme::of(ui).text_muted
            } else {
                theme::of(ui).text_secondary
            };
            let btn = egui::Button::new(RichText::new(text).size(11.5).color(fg))
                .fill(fill)
                .stroke(stroke)
                .corner_radius(CornerRadius::same(theme::RADIUS_PILL));
            if ui
                .add(btn)
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                state.filter = f;
            }
        }
    });

    ui.add_space(6.0);
    hairline(ui);
    ui.add_space(6.0);

    // 3. Root repo row with PreparedFrame hover, left focus accent bar & context menu
    let root_focused = matches!(focus, FocusTarget::Root);
    let root_changes = snapshot.staged_count + snapshot.unstaged_count + snapshot.untracked_count;

    let mut root_prep = Frame::new()
        .fill(if root_focused {
            theme::of(ui).bg_selected
        } else {
            Color32::TRANSPARENT
        })
        .corner_radius(CornerRadius::same(theme::RADIUS_SM))
        .inner_margin(Margin::symmetric(8, 6))
        .begin(ui);

    let mut root_clicked = false;
    root_prep.content_ui.horizontal(|ui| {
        status_dot(
            ui,
            if root_changes > 0 {
                theme::of(ui).amber_fg
            } else {
                theme::of(ui).accent
            },
            "Root repository",
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let br_resp = ui
                .add(
                    egui::Label::new(
                        RichText::new(snapshot.branch.display())
                            .size(11.5)
                            .monospace()
                            .color(theme::of(ui).text_muted),
                    )
                    .sense(Sense::click()),
                )
                .on_hover_cursor(CursorIcon::PointingHand);
            if br_resp.clicked() {
                root_clicked = true;
            }
            if root_changes > 0 {
                ui.label(
                    RichText::new(format!("M{root_changes}"))
                        .size(11.0)
                        .monospace()
                        .color(theme::of(ui).amber_fg),
                );
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let name_resp = ui
                    .add(
                        egui::Label::new(
                            RichText::new(&snapshot.repo_name)
                                .strong()
                                .color(theme::of(ui).text_primary),
                        )
                        .truncate()
                        .sense(Sense::click()),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(&snapshot.repo_name);
                if name_resp.clicked() {
                    root_clicked = true;
                }
            });
        });
    });

    let root_rect = root_prep.frame.widget_rect(root_prep.content_ui.min_rect());
    let root_hovered = ui.rect_contains_pointer(root_rect);
    if !root_focused && root_hovered {
        root_prep.frame.fill = theme::of(ui).bg_hover;
    }
    let root_resp = root_prep.end(ui);
    if root_focused {
        let bar = Rect::from_min_size(
            pos2(root_resp.rect.left(), root_resp.rect.top() + 4.0),
            vec2(2.0, (root_resp.rect.height() - 8.0).max(6.0)),
        );
        ui.painter()
            .rect_filled(bar, CornerRadius::same(1), theme::of(ui).accent);
    }
    if root_resp
        .interact(Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
        || root_clicked
    {
        actions.push(UiAction::Focus(FocusTarget::Root));
    }
    root_resp.container_context_menu(|ui| {
        ui.label(
            RichText::new(&snapshot.repo_name)
                .strong()
                .color(theme::of(ui).text_primary),
        );
        ui.separator();
        if ui.button("Refresh Repository").clicked() {
            actions.push(UiAction::RefreshRepo);
            ui.close();
        }
        if ui.button("Sync All Submodule URLs").clicked() {
            actions.push(UiAction::SyncAllRecursive);
            ui.close();
        }
        ui.separator();
        if ui.button("Branches & Worktrees...").clicked() {
            actions.push(UiAction::Focus(FocusTarget::Root));
            actions.push(UiAction::SwitchTab(crate::ui::WorkspaceTab::Branches));
            ui.close();
        }
        if ui.button("+ Add Worktree...").clicked() {
            actions.push(UiAction::OpenAddWorktreeModalFor(FocusTarget::Root));
            ui.close();
        }
        ui.separator();
        if ui.button("Open in Explorer").clicked() {
            actions.push(UiAction::OpenInExplorer(snapshot.root_path.clone()));
            ui.close();
        }
        if ui.button("Open in Terminal").clicked() {
            actions.push(UiAction::OpenInTerminal(snapshot.root_path.clone()));
            ui.close();
        }
    });

    ui.add_space(4.0);

    // 4. Quiet Local Groups + Selection & Scope Footer anchored dynamically at bottom
    //    (allocated via Panel::bottom BEFORE the tree ScrollArea so footer controls never clip)
    let has_group_row = !groups.is_empty() || !state.selected_ids.is_empty();
    egui::Panel::bottom("tree_sidebar_footer")
        .frame(Frame::NONE.inner_margin(Margin {
            left: 0,
            right: 0,
            top: 4,
            bottom: 0,
        }))
        .show_separator_line(false)
        .show(ui, |ui| {
            hairline(ui);
            ui.add_space(5.0);

            if has_group_row {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(4.0, 3.0);
                    for g in groups {
                        let btn = egui::Button::new(
                            RichText::new(format!("@{}", g.name))
                                .size(11.0)
                                .color(theme::of(ui).violet_fg),
                        )
                        .fill(theme::of(ui).violet_bg)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(theme::RADIUS_PILL));
                        let r = ui
                            .add(btn)
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(format!(
                                "Select {} submodule(s) (right-click to delete)",
                                g.member_ids.len()
                            ));
                        if r.clicked() {
                            actions.push(UiAction::SelectGroup(g.member_ids.clone()));
                        }
                        r.context_menu(|ui| {
                            if ui
                                .button(
                                    RichText::new(format!("Delete @{}", g.name))
                                        .color(theme::of(ui).red_fg),
                                )
                                .clicked()
                            {
                                actions.push(UiAction::DeleteGroup(g.name.clone()));
                                ui.close();
                            }
                        });
                    }
                    if !state.selected_ids.is_empty() {
                        let save_btn = egui::Button::new(
                            RichText::new("+ group")
                                .size(11.0)
                                .color(theme::of(ui).text_secondary),
                        )
                        .fill(theme::of(ui).bg_elevated)
                        .stroke(Stroke::new(1.0, theme::of(ui).border_subtle))
                        .corner_radius(CornerRadius::same(theme::RADIUS_PILL));
                        if ui
                            .add(save_btn)
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            actions.push(UiAction::OpenSaveGroupModal);
                        }
                    }
                });
                ui.add_space(4.0);
            }

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
                ui.label(
                    RichText::new("Select:")
                        .size(11.0)
                        .color(theme::of(ui).text_muted),
                );
                for (lbl, act) in [
                    ("All", UiAction::SelectAllFiltered),
                    ("None", UiAction::SelectNone),
                    ("Dirty", UiAction::SelectDirty),
                    ("Drift", UiAction::SelectDrifted),
                ] {
                    if ghost_button(
                        ui,
                        RichText::new(lbl)
                            .size(11.0)
                            .color(theme::of(ui).text_secondary),
                    )
                    .clicked()
                    {
                        actions.push(act);
                    }
                }
            });

            ui.horizontal(|ui| {
                ui.checkbox(
                    &mut state.include_root_in_foreach,
                    RichText::new("Include root")
                        .size(11.5)
                        .color(theme::of(ui).text_secondary),
                );
                ui.checkbox(
                    &mut state.include_nested_in_foreach,
                    RichText::new("Nested")
                        .size(11.5)
                        .color(theme::of(ui).text_secondary),
                );
            });
        });

    // 5. Scrollable Minimalist Submodule Tree filling remaining vertical space cleanly
    ScrollArea::vertical()
        .id_salt("submodule_tree_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if snapshot.tree.is_empty() {
                empty_state(
                    ui,
                    "No submodules",
                    "Use Actions → Add Submodule to register one.",
                    None,
                );
                return;
            }

            let mut any_visible = false;
            for node in &snapshot.tree {
                if state.subtree_has_match(node) {
                    any_visible = true;
                    render_node(ui, node, state, focus, last_run, presets, actions);
                }
            }

            if !any_visible {
                empty_state(
                    ui,
                    "No matching submodules",
                    "Clear the search query or switch the filter pill above.",
                    None,
                );
            }
        });
}

fn node_status_visual(ui: &Ui, node: &SubmoduleNode) -> (Color32, String) {
    let p = theme::of(ui);
    if node.state == InitState::Uninitialized {
        return (p.text_muted, "Uninitialized submodule".into());
    }
    if node.state == InitState::MergeConflict {
        return (p.red_fg, "Merge conflict".into());
    }
    if node.is_dirty() && node.is_drifted() {
        return (
            p.amber_fg,
            format!(
                "Dirty ({} changes) & Pointer Drift ({} → {})",
                node.total_changes(),
                node.short_recorded_sha(),
                node.short_head_sha()
            ),
        );
    }
    if node.is_dirty() {
        return (
            p.amber_fg,
            format!("Dirty: {} uncommitted change(s)", node.total_changes()),
        );
    }
    if node.is_drifted() {
        return (
            p.violet_fg,
            format!(
                "Pointer Drift: {} → {}",
                node.short_recorded_sha(),
                node.short_head_sha()
            ),
        );
    }
    if node.branch.is_detached() {
        return (
            p.cyan_fg,
            format!("Detached HEAD @ {}", node.short_head_sha()),
        );
    }
    (p.green_fg, "Synced & clean".into())
}

fn render_node(
    ui: &mut Ui,
    node: &SubmoduleNode,
    state: &mut TreeViewState,
    focus: &FocusTarget,
    last_run: Option<&ForeachRunState>,
    presets: &[CommandPreset],
    actions: &mut Vec<UiAction>,
) {
    let is_focused = matches!(focus, FocusTarget::Submodule(id) if id == &node.id);
    let has_children = !node.children.is_empty();
    let is_collapsed = state.collapsed_ids.contains(&node.id);

    let (dot_color, dot_tip) = node_status_visual(ui, node);
    let hover_summary = format!(
        "{}\nBranch: {} · Status: {}",
        node.id,
        node.branch.display(),
        dot_tip
    );

    // Use Frame::begin (Prepared) so hover tint paints cleanly behind children with ZERO
    // z-order click-stealing over the collapse chevron or checkbox!
    let mut prepared = Frame::new()
        .fill(if is_focused {
            theme::of(ui).bg_selected
        } else {
            Color32::TRANSPARENT
        })
        .corner_radius(CornerRadius::same(theme::RADIUS_SM))
        .inner_margin(Margin::symmetric(6, 5))
        .begin(ui);

    let mut focus_clicked = false;

    prepared.content_ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 0.0);

        if node.depth > 0 {
            ui.add_space((node.depth as f32) * 14.0);
        }

        // Minimal chevron for nested children
        if has_children {
            let glyph = if is_collapsed { "›" } else { "▾" };
            if ui
                .add(
                    egui::Label::new(
                        RichText::new(glyph)
                            .size(13.0)
                            .color(theme::of(ui).text_muted),
                    )
                    .sense(Sense::click()),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                if is_collapsed {
                    state.collapsed_ids.remove(&node.id);
                } else {
                    state.collapsed_ids.insert(node.id.clone());
                }
            }
        } else {
            ui.add_space(10.0);
        }

        // Target selection checkbox
        let mut checked = state.selected_ids.contains(&node.id);
        if ui.checkbox(&mut checked, "").changed() {
            if checked {
                state.selected_ids.insert(node.id.clone());
            } else {
                state.selected_ids.remove(&node.id);
            }
        }

        // Clean colored status dot
        status_dot(ui, dot_color, &dot_tip);

        // Clean display name
        let display_name = if node.depth == 0 {
            node.id.as_str()
        } else {
            node.id
                .rsplit_once('/')
                .map(|(_, tail)| tail)
                .unwrap_or(&node.id)
        };

        let name_color = if node.state == InitState::Uninitialized {
            theme::of(ui).text_muted
        } else if is_focused {
            theme::of(ui).text_primary
        } else {
            theme::of(ui).text_body
        };

        // Right-aligned concise status meta + last foreach icon rendered FIRST so long
        // submodule names truncate cleanly without clipping badges off-screen
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if let Some(run_st) = last_run.and_then(|r| r.status_for(&node.id)) {
                let (glyph, col) = match run_st {
                    TargetStatus::Queued => ("·", theme::of(ui).text_muted),
                    TargetStatus::Running => ("…", theme::of(ui).accent),
                    TargetStatus::Succeeded => ("✓", theme::of(ui).green_fg),
                    TargetStatus::Failed(_) => ("×", theme::of(ui).red_fg),
                    TargetStatus::Cancelled | TargetStatus::Skipped => {
                        ("—", theme::of(ui).amber_fg)
                    }
                };
                ui.label(RichText::new(glyph).strong().color(col))
                    .on_hover_text(format!("Last run: {}", run_st.label()));
            }

            // Single concise right-aligned tag (also clickable to focus row)
            let (meta_text, meta_color) = if node.state == InitState::Uninitialized {
                ("uninit".to_string(), theme::of(ui).text_muted)
            } else if node.state == InitState::MergeConflict {
                ("conflict".to_string(), theme::of(ui).red_fg)
            } else if node.is_dirty() {
                (format!("M{}", node.total_changes()), theme::of(ui).amber_fg)
            } else if node.is_drifted() {
                ("drift".to_string(), theme::of(ui).violet_fg)
            } else if node.branch.is_detached() {
                (node.short_head_sha().to_string(), theme::of(ui).cyan_fg)
            } else {
                (node.branch.display().to_string(), theme::of(ui).text_muted)
            };

            if ui
                .add(
                    egui::Label::new(
                        RichText::new(meta_text)
                            .size(11.0)
                            .monospace()
                            .color(meta_color),
                    )
                    .sense(Sense::click()),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                focus_clicked = true;
            }

            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let name_resp = ui
                    .add(
                        egui::Label::new(RichText::new(display_name).color(name_color))
                            .truncate()
                            .sense(Sense::click()),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(&hover_summary);
                if name_resp.clicked() {
                    focus_clicked = true;
                }
            });
        });
    });

    let row_rect = prepared.frame.widget_rect(prepared.content_ui.min_rect());
    if !is_focused && ui.rect_contains_pointer(row_rect) {
        prepared.frame.fill = theme::of(ui).bg_hover;
    }
    let resp = prepared.end(ui);

    // Paint subtle 1px vertical hierarchy guide lines for nested submodules
    if node.depth > 0 {
        for lvl in 0..node.depth {
            let x = resp.rect.left() + 11.0 + (lvl as f32) * 14.0;
            ui.painter().line_segment(
                [pos2(x, resp.rect.top()), pos2(x, resp.rect.bottom())],
                Stroke::new(1.0, theme::of(ui).border_subtle),
            );
        }
    }

    // Crisp 2px left focus bar
    if is_focused {
        let bar = Rect::from_min_size(
            pos2(resp.rect.left(), resp.rect.top() + 4.0),
            vec2(2.0, (resp.rect.height() - 8.0).max(6.0)),
        );
        ui.painter()
            .rect_filled(bar, CornerRadius::same(1), theme::of(ui).accent);
    }

    if focus_clicked {
        actions.push(UiAction::Focus(FocusTarget::Submodule(node.id.clone())));
    }

    // Context menu on the container row (Frame::begin uses Sense::hover, so container_context_menu is required)
    resp.container_context_menu(|ui| {
        ui.label(
            RichText::new(&node.id)
                .strong()
                .color(theme::of(ui).text_primary),
        );
        ui.separator();
        if ui.button("Update (--init)").clicked() {
            actions.push(UiAction::UpdateSingleSubmodule {
                id: node.id.clone(),
                init: true,
                remote: false,
            });
            ui.close();
        }
        if ui.button("Update (--remote)").clicked() {
            actions.push(UiAction::UpdateSingleSubmodule {
                id: node.id.clone(),
                init: true,
                remote: true,
            });
            ui.close();
        }
        if ui.button("Sync URL").clicked() {
            actions.push(UiAction::SyncSingleSubmodule(node.id.clone()));
            ui.close();
        }
        if ui.button("Edit Tracking / URL...").clicked() {
            actions.push(UiAction::OpenEditSubmoduleConfigModal {
                id: node.id.clone(),
                url: node.url.clone(),
                tracked_branch: node.tracked_branch.clone(),
            });
            ui.close();
        }
        if ui.button("Move / Relocate...").clicked() {
            actions.push(UiAction::OpenMoveSubmoduleModal {
                id: node.id.clone(),
            });
            ui.close();
        }
        if node.state != InitState::Uninitialized && ui.button("Deinit...").clicked() {
            actions.push(UiAction::OpenDeinitSubmoduleModal {
                id: node.id.clone(),
            });
            ui.close();
        }
        if node.state != InitState::Uninitialized {
            ui.separator();
            if ui.button("Branches & Worktrees...").clicked() {
                actions.push(UiAction::Focus(FocusTarget::Submodule(node.id.clone())));
                actions.push(UiAction::SwitchTab(crate::ui::WorkspaceTab::Branches));
                ui.close();
            }
            if ui.button("+ Add Worktree...").clicked() {
                actions.push(UiAction::OpenAddWorktreeModalFor(FocusTarget::Submodule(
                    node.id.clone(),
                )));
                ui.close();
            }
        }
        ui.separator();
        ui.menu_button("Run Preset Here", |ui| {
            for p in presets {
                if ui.button(&p.name).clicked() {
                    actions.push(UiAction::RunPresetOnSingle {
                        id: node.id.clone(),
                        preset: p.clone(),
                    });
                    ui.close();
                }
            }
        });
        ui.separator();
        if ui.button("Open in Explorer").clicked() {
            actions.push(UiAction::OpenInExplorer(node.abs_path.clone()));
            ui.close();
        }
        if ui.button("Open in Terminal").clicked() {
            actions.push(UiAction::OpenInTerminal(node.abs_path.clone()));
            ui.close();
        }
        if node.parent_id.is_none() {
            ui.separator();
            if ui
                .button(RichText::new("Remove Submodule...").color(theme::of(ui).red_fg))
                .clicked()
            {
                actions.push(UiAction::OpenRemoveSubmoduleModal {
                    id: node.id.clone(),
                    name: node.name.clone(),
                });
                ui.close();
            }
        }
    });

    // Render nested children
    if has_children && !is_collapsed {
        for child in &node.children {
            if state.subtree_has_match(child) {
                render_node(ui, child, state, focus, last_run, presets, actions);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::BranchState;
    use std::path::PathBuf;

    fn node(
        id: &str,
        branch: BranchState,
        state: InitState,
        dirty: usize,
        children: Vec<SubmoduleNode>,
    ) -> SubmoduleNode {
        SubmoduleNode {
            id: id.into(),
            name: id.into(),
            rel_path: PathBuf::from(id),
            abs_path: PathBuf::from(format!("/repo/{id}")),
            parent_id: None,
            depth: 0,
            url: String::new(),
            tracked_branch: None,
            state,
            recorded_sha: "1111111".into(),
            head_sha: Some("1111111".into()),
            head_subject: None,
            branch,
            ahead: 0,
            behind: 0,
            staged_count: dirty,
            unstaged_count: 0,
            untracked_count: 0,
            pointer_staged_in_parent: false,
            children,
        }
    }

    #[test]
    fn test_tree_filters_search_and_nested_subtree_visibility() {
        let dirty_child = node(
            "libs/outer/inner",
            BranchState::Detached,
            InitState::PointerDrift,
            2,
            Vec::new(),
        );
        let clean_parent = node(
            "libs/outer",
            BranchState::Branch("main".into()),
            InitState::Clean,
            0,
            vec![dirty_child],
        );
        let uninit = node(
            "libs/uninit",
            BranchState::Unknown,
            InitState::Uninitialized,
            0,
            Vec::new(),
        );

        let mut st = TreeViewState {
            filter: TreeFilter::Dirty,
            ..Default::default()
        };
        assert!(!st.node_matches_filter(&clean_parent));
        assert!(
            st.subtree_has_match(&clean_parent),
            "parent stays visible when child matches"
        );

        st.filter = TreeFilter::Drift;
        assert!(st.subtree_has_match(&clean_parent));

        st.filter = TreeFilter::Detached;
        assert!(st.subtree_has_match(&clean_parent));

        st.filter = TreeFilter::Uninitialized;
        assert!(st.node_matches_filter(&uninit));
        assert!(!st.subtree_has_match(&clean_parent));

        st.filter = TreeFilter::All;
        st.search = "INNER".into();
        assert!(!st.node_matches_filter(&clean_parent));
        assert!(st.subtree_has_match(&clean_parent));
    }
}
