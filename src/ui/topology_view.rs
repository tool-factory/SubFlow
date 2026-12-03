use crate::git::health::DiamondSkewGroup;
use crate::git::{BranchState, InitState, RepoSnapshot, short_sha};
use crate::ui::{
    FocusTarget, UiAction, card_frame, ghost_button, hairline, pill, primary_button,
    section_header, theme,
};
use egui::{
    Align2, Color32, CornerRadius, CursorIcon, FontId, Margin, Pos2, Rect, RichText, Sense, Stroke,
    Ui, Vec2, epaint::CubicBezierShape, pos2, vec2,
};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone)]
pub struct TopologyViewState {
    pub zoom: f32,
    pub pan: Vec2,
    pub selected_align_sha: HashMap<String, String>,
}

impl Default for TopologyViewState {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            pan: vec2(24.0, 24.0),
            selected_align_sha: HashMap::new(),
        }
    }
}

struct GraphNode {
    id: String,
    parent_id: Option<String>,
    label: String,
    branch_label: String,
    sha_short: String,
    depth: usize,
    is_dirty: bool,
    is_drifted: bool,
    is_conflict: bool,
    is_uninit: bool,
    is_skewed: bool,
}

fn truncate_tail_chars(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    if max_chars == 0 {
        return String::new();
    }
    if max_chars == 1 {
        return "…".to_string();
    }
    let keep = max_chars - 1;
    let tail: String = s.chars().skip(count - keep).collect();
    format!("…{tail}")
}

/// Interactive zoom/pan `egui::Painter` DAG canvas visualizing root -> direct -> nested submodules
/// and highlighting Diamond-Dependency Version Skew with 1-click alignment.
pub fn show_topology_view(
    ui: &mut Ui,
    snapshot: &RepoSnapshot,
    diamond_groups: &[DiamondSkewGroup],
    state: &mut TopologyViewState,
    actions: &mut Vec<UiAction>,
) {
    let p = theme::of(ui);

    // Top controls strip
    ui.horizontal_wrapped(|ui| {
        section_header(ui, "SUBMODULE TOPOLOGY DAG");
        pill(
            ui,
            &format!("{} node(s)", snapshot.flat_submodules.len() + 1),
            p.bg_elevated,
            p.text_secondary,
        );
        if !diamond_groups.is_empty() {
            pill(
                ui,
                &format!("⚠ {} diamond skew group(s)", diamond_groups.len()),
                p.amber_bg,
                p.amber_fg,
            );
        } else {
            pill(ui, "No diamond skew", p.green_bg, p.green_fg);
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ghost_button(
                ui,
                RichText::new("Reset View")
                    .size(11.5)
                    .color(p.text_secondary),
            )
            .clicked()
            {
                state.zoom = 1.0;
                state.pan = vec2(24.0, 24.0);
            }
            if ghost_button(
                ui,
                RichText::new("+")
                    .size(12.0)
                    .strong()
                    .color(p.text_secondary),
            )
            .on_hover_text("Zoom in")
            .clicked()
            {
                state.zoom = (state.zoom * 1.15).clamp(0.45, 2.2);
            }
            if ghost_button(
                ui,
                RichText::new("-")
                    .size(12.0)
                    .strong()
                    .color(p.text_secondary),
            )
            .on_hover_text("Zoom out")
            .clicked()
            {
                state.zoom = (state.zoom / 1.15).clamp(0.45, 2.2);
            }
            ui.label(
                RichText::new(format!("{}%", (state.zoom * 100.0).round() as i32))
                    .size(11.0)
                    .monospace()
                    .color(p.text_muted),
            );
        });
    });

    ui.add_space(6.0);

    // Diamond Skew Alignment Drawer (shown when >= 1 skewed diamond group exists)
    if !diamond_groups.is_empty() {
        card_frame(ui)
            .fill(p.bg_elevated)
            .stroke(Stroke::new(1.0, p.amber_fg))
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                section_header(ui, "DIAMOND DEPENDENCY SKEW — 1-CLICK ALIGN");
                ui.add_space(4.0);
                for (g_idx, group) in diamond_groups.iter().enumerate() {
                    let chosen_sha = state
                        .selected_align_sha
                        .entry(group.canonical_url.clone())
                        .or_insert_with(|| {
                            group
                                .pins
                                .first()
                                .map(|pin| {
                                    if !pin.head_sha.is_empty() {
                                        pin.head_sha.clone()
                                    } else {
                                        pin.recorded_sha.clone()
                                    }
                                })
                                .unwrap_or_default()
                        });

                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(&group.canonical_url)
                                .size(11.5)
                                .monospace()
                                .strong()
                                .color(p.amber_fg),
                        );
                        ui.label(RichText::new("→").size(11.5).color(p.text_muted));
                        egui::ComboBox::from_id_salt(("diamond_align_sha", g_idx))
                            .width(190.0)
                            .selected_text(short_sha(chosen_sha))
                            .show_ui(ui, |ui| {
                                let mut seen = HashSet::new();
                                for pin in &group.pins {
                                    let sha = if !pin.head_sha.is_empty() {
                                        &pin.head_sha
                                    } else {
                                        &pin.recorded_sha
                                    };
                                    if !sha.is_empty() && seen.insert(sha.clone()) {
                                        let lbl =
                                            format!("{} ({})", short_sha(sha), pin.submodule_id);
                                        ui.selectable_value(chosen_sha, sha.clone(), lbl);
                                    }
                                }
                            });
                        let can_align = !chosen_sha.trim().is_empty();
                        if primary_button(ui, "Align Diamond", can_align)
                            .on_hover_text(
                                "Checkout target commit across every divergent instance & stage parent gitlinks",
                            )
                            .clicked()
                        {
                            actions.push(UiAction::AlignDiamondSkew {
                                group: group.clone(),
                                target_sha: chosen_sha.clone(),
                            });
                        }
                    });
                    if g_idx + 1 < diamond_groups.len() {
                        ui.add_space(4.0);
                        hairline(ui);
                        ui.add_space(4.0);
                    }
                }
            });
        ui.add_space(8.0);
    }

    // Build layered node list
    let skewed_ids: HashSet<&str> = diamond_groups
        .iter()
        .flat_map(|g| g.pins.iter().map(|pin| pin.submodule_id.as_str()))
        .collect();

    let mut nodes: Vec<GraphNode> = Vec::with_capacity(snapshot.flat_submodules.len() + 1);
    nodes.push(GraphNode {
        id: ".".into(),
        parent_id: None,
        label: snapshot.repo_name.clone(),
        branch_label: match &snapshot.branch {
            BranchState::Branch(b) => b.clone(),
            BranchState::Detached => "detached".into(),
            BranchState::Unknown => "?".into(),
        },
        sha_short: short_sha(&snapshot.head_sha).to_string(),
        depth: 0,
        is_dirty: snapshot.staged_count > 0
            || snapshot.unstaged_count > 0
            || snapshot.untracked_count > 0,
        is_drifted: false,
        is_conflict: false,
        is_uninit: false,
        is_skewed: false,
    });

    for sm in &snapshot.flat_submodules {
        nodes.push(GraphNode {
            id: sm.id.clone(),
            parent_id: Some(sm.parent_id.clone().unwrap_or_else(|| ".".into())),
            label: sm.id.clone(),
            branch_label: match &sm.branch {
                BranchState::Branch(b) => b.clone(),
                BranchState::Detached => "detached".into(),
                BranchState::Unknown => "uninit".into(),
            },
            sha_short: sm.short_head_sha().to_string(),
            depth: sm.depth + 1,
            is_dirty: sm.is_dirty(),
            is_drifted: sm.is_drifted(),
            is_conflict: sm.state == InitState::MergeConflict,
            is_uninit: sm.state == InitState::Uninitialized,
            is_skewed: skewed_ids.contains(sm.id.as_str()),
        });
    }

    // Group node indices by depth column
    let mut columns: HashMap<usize, Vec<usize>> = HashMap::new();
    for (idx, n) in nodes.iter().enumerate() {
        columns.entry(n.depth).or_default().push(idx);
    }

    let canvas_h = ui.available_height().max(260.0);
    let canvas_w = ui.available_width().max(240.0);
    let (canvas_rect, resp) =
        ui.allocate_exact_size(vec2(canvas_w, canvas_h), Sense::click_and_drag());

    if resp.dragged() {
        state.pan += resp.drag_delta();
    }
    if resp.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll.abs() > 0.1 {
            let factor = if scroll > 0.0 { 1.1 } else { 0.91 };
            state.zoom = (state.zoom * factor).clamp(0.45, 2.2);
        }
    }

    let painter = ui.painter().with_clip_rect(canvas_rect);
    painter.rect_filled(
        canvas_rect,
        CornerRadius::same(theme::RADIUS_MD),
        p.bg_terminal,
    );
    painter.rect_stroke(
        canvas_rect,
        CornerRadius::same(theme::RADIUS_MD),
        Stroke::new(1.0, p.border_subtle),
        egui::StrokeKind::Inside,
    );

    let zoom = state.zoom;
    let node_w = 196.0 * zoom;
    let node_h = 56.0 * zoom;
    let col_gap = 250.0 * zoom;
    let row_gap = 78.0 * zoom;

    // Compute screen rects for each node
    let mut rect_by_id: HashMap<String, Rect> = HashMap::new();
    let mut rects: Vec<Rect> = vec![Rect::NOTHING; nodes.len()];
    for (depth, indices) in &columns {
        for (row_idx, &node_idx) in indices.iter().enumerate() {
            let x = canvas_rect.left() + state.pan.x + (*depth as f32) * col_gap;
            let y = canvas_rect.top() + state.pan.y + (row_idx as f32) * row_gap;
            let r = Rect::from_min_size(pos2(x, y), vec2(node_w, node_h));
            rects[node_idx] = r;
            rect_by_id.insert(nodes[node_idx].id.clone(), r);
        }
    }

    // 1. Draw hierarchy edges (parent right-center -> child left-center)
    for (idx, node) in nodes.iter().enumerate() {
        let Some(pid) = node.parent_id.as_deref() else {
            continue;
        };
        let Some(parent_rect) = rect_by_id.get(pid) else {
            continue;
        };
        let child_rect = rects[idx];
        let start = pos2(parent_rect.right(), parent_rect.center().y);
        let end = pos2(child_rect.left(), child_rect.center().y);
        let dx = ((end.x - start.x) * 0.45).max(24.0 * zoom);
        let stroke_col = if node.is_conflict {
            p.red_fg
        } else if node.is_drifted {
            p.violet_fg
        } else {
            p.border_strong
        };
        let bezier = CubicBezierShape::from_points_stroke(
            [
                start,
                pos2(start.x + dx, start.y),
                pos2(end.x - dx, end.y),
                end,
            ],
            false,
            Color32::TRANSPARENT,
            Stroke::new((1.5 * zoom).max(1.0), stroke_col),
        );
        painter.add(bezier);
    }

    // 2. Draw diamond skew arcs between divergent instances sharing the same canonical URL
    for group in diamond_groups {
        let pin_rects: Vec<Rect> = group
            .pins
            .iter()
            .filter_map(|pin| rect_by_id.get(&pin.submodule_id).copied())
            .collect();
        for pair in pin_rects.windows(2) {
            let a = pos2(pair[0].center().x, pair[0].bottom());
            let b = pos2(pair[1].center().x, pair[1].top());
            let mid_x = a.x.max(b.x) + 38.0 * zoom;
            let bezier = CubicBezierShape::from_points_stroke(
                [
                    a,
                    pos2(mid_x, a.y + 18.0 * zoom),
                    pos2(mid_x, b.y - 18.0 * zoom),
                    b,
                ],
                false,
                Color32::TRANSPARENT,
                Stroke::new((2.0 * zoom).max(1.2), p.amber_fg),
            );
            painter.add(bezier);
        }
    }

    // 3. Draw clickable node cards
    let pointer_pos: Option<Pos2> = ui.ctx().pointer_hover_pos();
    let clicked_pos = if resp.clicked() {
        resp.interact_pointer_pos()
    } else {
        None
    };

    for (idx, node) in nodes.iter().enumerate() {
        let r = rects[idx];
        let hovered = pointer_pos.is_some_and(|pt| r.contains(pt));
        if hovered {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let border_col = if node.is_conflict {
            p.red_fg
        } else if node.is_skewed {
            p.amber_fg
        } else if node.is_drifted {
            p.violet_fg
        } else if hovered {
            p.accent
        } else {
            p.border_strong
        };
        let fill_col = if hovered { p.bg_hover } else { p.bg_elevated };

        painter.rect_filled(r, CornerRadius::same(theme::RADIUS_SM), fill_col);
        painter.rect_stroke(
            r,
            CornerRadius::same(theme::RADIUS_SM),
            Stroke::new(if node.is_skewed { 1.8 } else { 1.0 }, border_col),
            egui::StrokeKind::Inside,
        );

        let dot_col = if node.is_conflict {
            p.red_fg
        } else if node.is_uninit {
            p.text_muted
        } else if node.is_dirty || node.is_skewed {
            p.amber_fg
        } else if node.is_drifted {
            p.violet_fg
        } else {
            p.green_fg
        };
        painter.circle_filled(
            pos2(r.left() + 12.0 * zoom, r.top() + 18.0 * zoom),
            (4.0 * zoom).max(2.5),
            dot_col,
        );

        let title_font = FontId::proportional((12.0 * zoom).clamp(8.5, 18.0));
        let sub_font = FontId::monospace((10.5 * zoom).clamp(7.5, 15.0));
        let display_label = truncate_tail_chars(&node.label, 22);
        let node_painter =
            painter.with_clip_rect(r.shrink2(vec2(6.0, 2.0)).intersect(painter.clip_rect()));
        node_painter.text(
            pos2(r.left() + 22.0 * zoom, r.top() + 18.0 * zoom),
            Align2::LEFT_CENTER,
            display_label,
            title_font,
            p.text_primary,
        );

        let meta = format!("{} · {}", node.branch_label, node.sha_short);
        node_painter.text(
            pos2(r.left() + 12.0 * zoom, r.bottom() - 15.0 * zoom),
            Align2::LEFT_CENTER,
            meta,
            sub_font,
            p.text_secondary,
        );

        if clicked_pos.is_some_and(|pt| r.contains(pt)) {
            if node.id == "." {
                actions.push(UiAction::Focus(FocusTarget::Root));
            } else {
                actions.push(UiAction::Focus(FocusTarget::Submodule(node.id.clone())));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_truncate_tail_chars_multibyte_utf8_no_panic() {
        // Short ASCII stays unchanged
        assert_eq!(truncate_tail_chars("libs/core", 22), "libs/core");

        // Accented UTF-8 (> 22 bytes, > 22 chars)
        let accented = "dépôt/bibliothèque/réseau/modèle_avancé";
        let out_accented = truncate_tail_chars(accented, 22);
        assert!(out_accented.starts_with('…'));
        assert_eq!(out_accented.chars().count(), 22);
        assert!(out_accented.ends_with("modèle_avancé"));

        // CJK (> 22 bytes even when <= 22 chars, and > 22 chars)
        let cjk_short = "日本語モジュール構成"; // 30 bytes, 10 chars
        assert!(cjk_short.len() > 22);
        assert_eq!(truncate_tail_chars(cjk_short, 22), cjk_short);

        let cjk_long = "日本語のサブモジュール管理システム設定ファイルパス一覧確認";
        let out_cjk = truncate_tail_chars(cjk_long, 22);
        assert!(out_cjk.starts_with('…'));
        assert_eq!(out_cjk.chars().count(), 22);

        // Emoji (> 22 bytes)
        let emoji_short = "🚀🔥✨🎯📦🧩"; // 24 bytes, 6 chars
        assert!(emoji_short.len() > 22);
        assert_eq!(truncate_tail_chars(emoji_short, 22), emoji_short);

        let emoji_long = "🚀".repeat(25);
        let out_emoji = truncate_tail_chars(&emoji_long, 22);
        assert!(out_emoji.starts_with('…'));
        assert_eq!(out_emoji.chars().count(), 22);
    }
}
