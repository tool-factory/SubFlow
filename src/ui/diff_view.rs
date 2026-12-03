use crate::git::diff::{
    DiffHunk, InlineSpan, ParsedDiff, ParsedDiffLine, ParsedLineKind, compute_word_diff_spans,
};
use crate::ui::syntax::{SyntaxLang, merge_syntax_and_word_diff};
use crate::ui::{empty_state, ghost_button, theme};
use egui::{
    Color32, CornerRadius, CursorIcon, FontFamily, FontId, Rect, RichText, ScrollArea, Sense,
    Stroke, TextFormat, Ui, pos2, text::LayoutJob, vec2,
};
use std::collections::{HashMap, HashSet};

const MAX_SYNTAX_DIFF_LINES: usize = 8_000;

#[derive(Debug, Clone, Copy, Default)]
pub struct DiffRenderOptions<'a> {
    pub file_path: Option<&'a str>,
    pub syntax_highlight: bool,
    pub ignore_whitespace: bool,
    pub search_query: &'a str,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DiffStats {
    pub additions: usize,
    pub deletions: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiffViewMode {
    #[default]
    Unified,
    SideBySide,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffPatchAction {
    StageHunk(usize),
    UnstageHunk(usize),
    DiscardHunk(usize),
    StageSelectedLines {
        hunk_idx: usize,
        lines: HashSet<usize>,
    },
    UnstageSelectedLines {
        hunk_idx: usize,
        lines: HashSet<usize>,
    },
    DiscardSelectedLines {
        hunk_idx: usize,
        lines: HashSet<usize>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLineKind {
    Meta,
    FileHeader,
    HunkHeader,
    Addition,
    Deletion,
    Context,
}

pub fn classify_diff_line(line: &str) -> DiffLineKind {
    if line.starts_with("diff --git")
        || line.starts_with("commit ")
        || line.starts_with("Author:")
        || line.starts_with("Commit:")
        || line.starts_with("AuthorDate:")
        || line.starts_with("CommitDate:")
        || line.starts_with("index ")
    {
        DiffLineKind::Meta
    } else if line.starts_with("+++") || line.starts_with("---") {
        DiffLineKind::FileHeader
    } else if line.starts_with("@@") {
        DiffLineKind::HunkHeader
    } else if line.starts_with('+') {
        DiffLineKind::Addition
    } else if line.starts_with('-') {
        DiffLineKind::Deletion
    } else {
        DiffLineKind::Context
    }
}

pub fn compute_diff_stats(diff_text: &str) -> DiffStats {
    let mut stats = DiffStats::default();
    for line in diff_text.lines() {
        match classify_diff_line(line) {
            DiffLineKind::Addition => stats.additions += 1,
            DiffLineKind::Deletion => stats.deletions += 1,
            _ => {}
        }
    }
    stats
}

/// Shared virtualized diff renderer with full-width `+`/`-`/`@@` highlight bands,
/// 2px left gutter accent bars, and right-aligned monospace line numbers.
pub fn show_diff_view(
    ui: &mut Ui,
    id_salt: &str,
    diff_text: &str,
    empty_title: &str,
    empty_subtitle: &str,
) {
    show_diff_view_with_options(
        ui,
        id_salt,
        diff_text,
        empty_title,
        empty_subtitle,
        DiffRenderOptions::default(),
    );
}

/// Shared virtualized diff renderer with optional pure-Rust syntax highlighting and inline search highlighting.
pub fn show_diff_view_with_options(
    ui: &mut Ui,
    id_salt: &str,
    diff_text: &str,
    empty_title: &str,
    empty_subtitle: &str,
    opts: DiffRenderOptions<'_>,
) {
    if diff_text.is_empty() {
        empty_state(ui, empty_title, empty_subtitle, None);
        return;
    }

    let lines: Vec<&str> = diff_text.lines().collect();
    let row_h = 18.0;
    let gutter_w = if lines.len() >= 10_000 {
        52.0
    } else if lines.len() >= 1_000 {
        44.0
    } else {
        36.0
    };
    let code_font = FontId::new(12.0, FontFamily::Monospace);
    let gutter_font = FontId::new(10.5, FontFamily::Monospace);
    let enable_syntax = opts.syntax_highlight && lines.len() <= MAX_SYNTAX_DIFF_LINES;
    let default_lang = opts
        .file_path
        .map(SyntaxLang::from_path)
        .unwrap_or(SyntaxLang::Plain);

    ScrollArea::both()
        .id_salt(id_salt)
        .auto_shrink([false, false])
        .show_rows(ui, row_h, lines.len(), |ui, row_range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let min_row_w = ui.available_width().max(240.0);
            let p = theme::of(ui);

            // Detect current file language when diff contains multiple `diff --git` sections.
            let mut active_lang = default_lang;
            if enable_syntax && default_lang == SyntaxLang::Plain {
                for scan_idx in (0..row_range.start).rev() {
                    if let Some(rest) = lines[scan_idx].strip_prefix("+++ b/") {
                        active_lang = SyntaxLang::from_path(rest.trim());
                        break;
                    }
                }
            }

            for idx in row_range {
                let line = lines[idx];
                if enable_syntax
                    && default_lang == SyntaxLang::Plain
                    && let Some(rest) = line.strip_prefix("+++ b/")
                {
                    active_lang = SyntaxLang::from_path(rest.trim());
                }
                let kind = classify_diff_line(line);
                let (fg, bg, accent_bar) = match kind {
                    DiffLineKind::Meta => (p.accent, Color32::TRANSPARENT, None),
                    DiffLineKind::FileHeader => (p.text_muted, Color32::TRANSPARENT, None),
                    DiffLineKind::HunkHeader => (p.cyan_fg, p.cyan_diff_bg, Some(p.cyan_fg)),
                    DiffLineKind::Addition => (p.green_fg, p.green_diff_bg, Some(p.green_gutter)),
                    DiffLineKind::Deletion => (p.red_fg, p.red_diff_bg, Some(p.red_gutter)),
                    DiffLineKind::Context => (p.text_secondary, Color32::TRANSPARENT, None),
                };

                let code_galley = if matches!(
                    kind,
                    DiffLineKind::Addition | DiffLineKind::Deletion | DiffLineKind::Context
                ) && (enable_syntax || !opts.search_query.trim().is_empty())
                {
                    let (prefix, body) = match line.as_bytes().first() {
                        Some(b'+' | b'-' | b' ') => (&line[..1], &line[1..]),
                        _ => ("", line),
                    };
                    let lang = if enable_syntax {
                        active_lang
                    } else {
                        SyntaxLang::Plain
                    };
                    ui.painter().layout_job(merge_syntax_and_word_diff(
                        prefix,
                        lang,
                        body,
                        None,
                        opts.search_query,
                        p,
                        fg,
                        Color32::TRANSPARENT,
                        &code_font,
                    ))
                } else {
                    ui.painter()
                        .layout_no_wrap(line.to_string(), code_font.clone(), fg)
                };
                let row_w = min_row_w.max(gutter_w + 16.0 + code_galley.size().x + 12.0);
                let (rect, _resp) = ui.allocate_exact_size(vec2(row_w, row_h), Sense::hover());

                let painter = ui.painter();
                if bg != Color32::TRANSPARENT {
                    painter.rect_filled(rect, CornerRadius::ZERO, bg);
                }
                if let Some(bar_col) = accent_bar {
                    let bar = Rect::from_min_size(rect.min, vec2(2.0, row_h));
                    painter.rect_filled(bar, CornerRadius::ZERO, bar_col);
                }

                // Right-aligned muted line index in gutter
                let num_text = format!("{}", idx + 1);
                let num_galley =
                    painter.layout_no_wrap(num_text, gutter_font.clone(), p.text_muted);
                let num_pos = pos2(
                    rect.left() + gutter_w - num_galley.size().x - 4.0,
                    rect.center().y - num_galley.size().y * 0.5,
                );
                painter.galley(num_pos, num_galley, p.text_muted);

                // Subtle vertical gutter divider
                painter.line_segment(
                    [
                        pos2(rect.left() + gutter_w + 2.0, rect.top()),
                        pos2(rect.left() + gutter_w + 2.0, rect.bottom()),
                    ],
                    Stroke::new(1.0, p.border_subtle),
                );

                // Monospace diff content
                let code_pos = pos2(
                    rect.left() + gutter_w + 10.0,
                    rect.center().y - code_galley.size().y * 0.5,
                );
                painter.galley(code_pos, code_galley, fg);
            }
        });
}

fn build_span_layout_job(
    prefix: &str,
    spans: &[InlineSpan],
    font: &FontId,
    fg: Color32,
    emph_bg: Color32,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    if !prefix.is_empty() {
        job.append(
            prefix,
            0.0,
            TextFormat {
                font_id: font.clone(),
                color: fg,
                ..Default::default()
            },
        );
    }
    for sp in spans {
        job.append(
            &sp.text,
            0.0,
            TextFormat {
                font_id: font.clone(),
                color: fg,
                background: if sp.emphasized {
                    emph_bg
                } else {
                    Color32::TRANSPARENT
                },
                ..Default::default()
            },
        );
    }
    job
}

fn emphasize_color(base: Color32, is_dark: bool) -> Color32 {
    if is_dark {
        Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), 64)
    } else {
        Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), 56)
    }
}

/// Pair adjacent deletion & addition runs inside a hunk for synchronized Side-by-Side display
/// and intra-line word-diff comparison.
fn pair_hunk_lines(hunk: &DiffHunk) -> Vec<(Option<usize>, Option<usize>)> {
    let mut rows = Vec::new();
    let mut i = 0;
    let lines = &hunk.lines;
    while i < lines.len() {
        match lines[i].kind {
            ParsedLineKind::Context => {
                rows.push((Some(i), Some(i)));
                i += 1;
            }
            ParsedLineKind::Deletion => {
                let del_start = i;
                while i < lines.len() && lines[i].kind == ParsedLineKind::Deletion {
                    i += 1;
                }
                let del_end = i;
                let add_start = i;
                while i < lines.len() && lines[i].kind == ParsedLineKind::Addition {
                    i += 1;
                }
                let add_end = i;
                let count = (del_end - del_start).max(add_end - add_start);
                for k in 0..count {
                    let left = if del_start + k < del_end {
                        Some(del_start + k)
                    } else {
                        None
                    };
                    let right = if add_start + k < add_end {
                        Some(add_start + k)
                    } else {
                        None
                    };
                    rows.push((left, right));
                }
            }
            ParsedLineKind::Addition => {
                rows.push((None, Some(i)));
                i += 1;
            }
        }
    }
    rows
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InteractiveDiffRow {
    HunkHeader(usize),
    UnifiedLine(usize, usize),
    SplitRow(usize, Option<usize>, Option<usize>),
}

#[derive(Debug, Clone, Default)]
pub struct PreparedInteractiveDiff {
    pub rows: Vec<InteractiveDiffRow>,
    pub hunk_word_diffs: Vec<HashMap<usize, Vec<InlineSpan>>>,
}

impl PreparedInteractiveDiff {
    /// Precompute flattened virtualized rows and intra-line word diffs once per diff/mode change,
    /// pairing side-by-side lines at most once per hunk.
    pub fn build(parsed: &ParsedDiff, mode: DiffViewMode, word_diff: bool) -> Self {
        let mut rows = Vec::new();
        let mut hunk_word_diffs = Vec::with_capacity(parsed.hunks.len());

        for (hunk_pos, hunk) in parsed.hunks.iter().enumerate() {
            rows.push(InteractiveDiffRow::HunkHeader(hunk_pos));

            let need_pairs = word_diff || mode == DiffViewMode::SideBySide;
            let pairs = if need_pairs {
                pair_hunk_lines(hunk)
            } else {
                Vec::new()
            };

            let word_map = if word_diff {
                compute_hunk_word_diffs_from_pairs(hunk, &pairs)
            } else {
                HashMap::new()
            };
            hunk_word_diffs.push(word_map);

            match mode {
                DiffViewMode::Unified => {
                    for line_idx in 0..hunk.lines.len() {
                        rows.push(InteractiveDiffRow::UnifiedLine(hunk_pos, line_idx));
                    }
                }
                DiffViewMode::SideBySide => {
                    for (left_idx, right_idx) in pairs {
                        rows.push(InteractiveDiffRow::SplitRow(hunk_pos, left_idx, right_idx));
                    }
                }
            }
        }

        Self {
            rows,
            hunk_word_diffs,
        }
    }
}

fn compute_hunk_word_diffs_from_pairs(
    hunk: &DiffHunk,
    pairs: &[(Option<usize>, Option<usize>)],
) -> HashMap<usize, Vec<InlineSpan>> {
    let mut map = HashMap::new();
    for &(left, right) in pairs {
        if let (Some(li), Some(ri)) = (left, right)
            && li != ri
        {
            let (old_spans, new_spans) =
                compute_word_diff_spans(&hunk.lines[li].text, &hunk.lines[ri].text);
            map.insert(li, old_spans);
            map.insert(ri, new_spans);
        }
    }
    map
}

#[allow(clippy::too_many_arguments)]
fn show_hunk_action_bar(
    ui: &mut Ui,
    avail_w: f32,
    row_h: f32,
    hunk: &DiffHunk,
    is_staged: bool,
    allow_line_select: bool,
    ignore_whitespace: bool,
    selected_set: &mut HashSet<usize>,
    emitted: &mut Option<DiffPatchAction>,
) {
    const WS_DISABLED_TIP: &str =
        "Disable Ignore Whitespace (-w) to stage or discard hunks/lines safely";
    let p = theme::of(ui);
    ui.allocate_ui(vec2(avail_w, row_h), |ui| {
        egui::Frame::new()
            .fill(p.cyan_diff_bg)
            .stroke(Stroke::new(1.0, p.border_subtle))
            .inner_margin(egui::Margin::symmetric(8, 2))
            .show(ui, |ui| {
                ui.set_width(ui.available_width().max(0.0));
                ui.spacing_mut().button_padding = vec2(5.0, 1.0);
                ui.spacing_mut().interact_size.y = 16.0;
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !is_staged {
                        let resp = ui
                            .add_enabled_ui(!ignore_whitespace, |ui| {
                                ghost_button(
                                    ui,
                                    RichText::new("Discard Hunk").size(11.0).color(p.red_fg),
                                )
                            })
                            .inner
                            .on_hover_text(if ignore_whitespace {
                                WS_DISABLED_TIP
                            } else {
                                "Discard this hunk from the working tree"
                            })
                            .on_disabled_hover_text(WS_DISABLED_TIP);
                        if !ignore_whitespace && resp.clicked() {
                            *emitted = Some(DiffPatchAction::DiscardHunk(hunk.index));
                        }
                    }

                    let hunk_btn_lbl = if is_staged {
                        "Unstage Hunk"
                    } else {
                        "Stage Hunk"
                    };
                    let hunk_btn_col = if is_staged { p.amber_fg } else { p.green_fg };
                    let hunk_resp = ui
                        .add_enabled_ui(!ignore_whitespace, |ui| {
                            ghost_button(
                                ui,
                                RichText::new(hunk_btn_lbl)
                                    .size(11.0)
                                    .strong()
                                    .color(hunk_btn_col),
                            )
                        })
                        .inner
                        .on_disabled_hover_text(WS_DISABLED_TIP);
                    if !ignore_whitespace && hunk_resp.clicked() {
                        *emitted = Some(if is_staged {
                            DiffPatchAction::UnstageHunk(hunk.index)
                        } else {
                            DiffPatchAction::StageHunk(hunk.index)
                        });
                    }

                    if allow_line_select && !selected_set.is_empty() {
                        let count = selected_set.len();
                        if !is_staged {
                            let resp = ui
                                .add_enabled_ui(!ignore_whitespace, |ui| {
                                    ghost_button(
                                        ui,
                                        RichText::new(format!("Discard {count} line(s)"))
                                            .size(11.0)
                                            .color(p.red_fg),
                                    )
                                })
                                .inner
                                .on_disabled_hover_text(WS_DISABLED_TIP);
                            if !ignore_whitespace && resp.clicked() {
                                *emitted = Some(DiffPatchAction::DiscardSelectedLines {
                                    hunk_idx: hunk.index,
                                    lines: selected_set.clone(),
                                });
                            }
                        }

                        let sel_lbl = if is_staged {
                            format!("Unstage {count} line(s)")
                        } else {
                            format!("Stage {count} line(s)")
                        };
                        let sel_resp = ui
                            .add_enabled_ui(!ignore_whitespace, |ui| {
                                ghost_button(
                                    ui,
                                    RichText::new(sel_lbl).size(11.0).strong().color(p.accent),
                                )
                            })
                            .inner
                            .on_disabled_hover_text(WS_DISABLED_TIP);
                        if !ignore_whitespace && sel_resp.clicked() {
                            *emitted = Some(if is_staged {
                                DiffPatchAction::UnstageSelectedLines {
                                    hunk_idx: hunk.index,
                                    lines: selected_set.clone(),
                                }
                            } else {
                                DiffPatchAction::StageSelectedLines {
                                    hunk_idx: hunk.index,
                                    lines: selected_set.clone(),
                                }
                            });
                        }

                        if ghost_button(ui, RichText::new("Clear").size(10.5).color(p.text_muted))
                            .clicked()
                        {
                            selected_set.clear();
                        }
                    }

                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&hunk.header)
                                    .size(11.5)
                                    .monospace()
                                    .color(p.cyan_fg),
                            )
                            .truncate(),
                        )
                        .on_hover_text(&hunk.header);
                    });
                });
            });
    });
}

/// Interactive diff viewer supporting Unified & Side-by-Side modes, true old/new line numbers,
/// intra-line word-diff highlighting, per-hunk actions, and per-line selection checkboxes.
pub fn show_interactive_diff_view(
    ui: &mut Ui,
    id_salt: &str,
    parsed: &ParsedDiff,
    mode: DiffViewMode,
    is_staged: bool,
    selected_lines: &mut HashMap<usize, HashSet<usize>>,
    word_diff: bool,
) -> Option<DiffPatchAction> {
    show_interactive_diff_view_with_options(
        ui,
        id_salt,
        parsed,
        mode,
        is_staged,
        selected_lines,
        word_diff,
        DiffRenderOptions::default(),
    )
}

/// Interactive diff viewer with optional syntax highlighting, `-w` safety disabling, and inline search highlight.
#[allow(clippy::too_many_arguments)]
pub fn show_interactive_diff_view_with_options(
    ui: &mut Ui,
    id_salt: &str,
    parsed: &ParsedDiff,
    mode: DiffViewMode,
    is_staged: bool,
    selected_lines: &mut HashMap<usize, HashSet<usize>>,
    word_diff: bool,
    opts: DiffRenderOptions<'_>,
) -> Option<DiffPatchAction> {
    if parsed.is_binary || parsed.hunks.is_empty() {
        let empty = PreparedInteractiveDiff::default();
        return show_interactive_diff_view_cached(
            ui,
            id_salt,
            parsed,
            &empty,
            mode,
            is_staged,
            selected_lines,
            opts,
        );
    }
    let prepared = PreparedInteractiveDiff::build(parsed, mode, word_diff);
    show_interactive_diff_view_cached(
        ui,
        id_salt,
        parsed,
        &prepared,
        mode,
        is_staged,
        selected_lines,
        opts,
    )
}

/// Virtualized interactive diff viewer consuming precomputed `PreparedInteractiveDiff` rows and word diffs.
#[allow(clippy::too_many_arguments)]
pub fn show_interactive_diff_view_cached(
    ui: &mut Ui,
    id_salt: &str,
    parsed: &ParsedDiff,
    prepared: &PreparedInteractiveDiff,
    mode: DiffViewMode,
    is_staged: bool,
    selected_lines: &mut HashMap<usize, HashSet<usize>>,
    opts: DiffRenderOptions<'_>,
) -> Option<DiffPatchAction> {
    let _ = mode;
    if parsed.is_binary {
        empty_state(
            ui,
            "Binary file diff",
            "Hunk and line staging is unavailable for binary files. Use file-level Stage / Unstage.",
            None,
        );
        return None;
    }
    if parsed.hunks.is_empty() || prepared.rows.is_empty() {
        empty_state(
            ui,
            "No textual hunks",
            "This file has metadata/mode changes or an empty diff.",
            None,
        );
        return None;
    }

    let allow_line_select = !parsed.is_binary
        && !parsed.is_new_file
        && !parsed.is_deleted_file
        && !opts.ignore_whitespace;
    let total_lines: usize = parsed.hunks.iter().map(|h| h.lines.len()).sum();
    let active_lang = if opts.syntax_highlight && total_lines <= MAX_SYNTAX_DIFF_LINES {
        opts.file_path
            .map(SyntaxLang::from_path)
            .unwrap_or(SyntaxLang::Plain)
    } else {
        SyntaxLang::Plain
    };
    let use_rich_job = active_lang != SyntaxLang::Plain || !opts.search_query.trim().is_empty();
    let mut emitted: Option<DiffPatchAction> = None;
    let code_font = FontId::new(12.0, FontFamily::Monospace);
    let gutter_font = FontId::new(10.5, FontFamily::Monospace);
    let row_h = 20.0;
    let empty_word_map: HashMap<usize, Vec<InlineSpan>> = HashMap::new();

    ScrollArea::both()
        .id_salt(id_salt)
        .auto_shrink([false, false])
        .show_rows(ui, row_h, prepared.rows.len(), |ui, row_range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let p = theme::of(ui);
            let avail_w = ui.available_width().max(260.0);
            let add_emph = emphasize_color(p.green_gutter, p.is_dark);
            let del_emph = emphasize_color(p.red_gutter, p.is_dark);
            let check_w = if allow_line_select { 18.0 } else { 4.0 };
            let unified_num_w = 38.0;
            let gutter_total = check_w + unified_num_w * 2.0 + 10.0;
            let half_w = ((avail_w - 2.0) * 0.5).max(120.0);
            let sbs_num_w = 36.0;

            for row_idx in row_range {
                match prepared.rows[row_idx] {
                    InteractiveDiffRow::HunkHeader(hunk_pos) => {
                        let Some(hunk) = parsed.hunks.get(hunk_pos) else {
                            continue;
                        };
                        let sel_set = selected_lines.entry(hunk.index).or_default();
                        show_hunk_action_bar(
                            ui,
                            avail_w,
                            row_h,
                            hunk,
                            is_staged,
                            allow_line_select,
                            opts.ignore_whitespace,
                            sel_set,
                            &mut emitted,
                        );
                    }
                    InteractiveDiffRow::UnifiedLine(hunk_pos, line_idx) => {
                        let Some(hunk) = parsed.hunks.get(hunk_pos) else {
                            continue;
                        };
                        let Some(line) = hunk.lines.get(line_idx) else {
                            continue;
                        };
                        let word_map = prepared
                            .hunk_word_diffs
                            .get(hunk_pos)
                            .unwrap_or(&empty_word_map);
                        let sel_set = selected_lines.entry(hunk.index).or_default();

                        let is_selectable = allow_line_select
                            && matches!(
                                line.kind,
                                ParsedLineKind::Addition | ParsedLineKind::Deletion
                            );
                        let is_checked = sel_set.contains(&line_idx);
                        let (prefix, fg, bg, bar_col, emph_bg) = match line.kind {
                            ParsedLineKind::Addition => (
                                "+",
                                p.green_fg,
                                if is_checked {
                                    p.accent_bg
                                } else {
                                    p.green_diff_bg
                                },
                                Some(p.green_gutter),
                                add_emph,
                            ),
                            ParsedLineKind::Deletion => (
                                "-",
                                p.red_fg,
                                if is_checked {
                                    p.accent_bg
                                } else {
                                    p.red_diff_bg
                                },
                                Some(p.red_gutter),
                                del_emph,
                            ),
                            ParsedLineKind::Context => (
                                " ",
                                p.text_secondary,
                                Color32::TRANSPARENT,
                                None,
                                Color32::TRANSPARENT,
                            ),
                        };

                        let galley = if use_rich_job {
                            ui.painter().layout_job(merge_syntax_and_word_diff(
                                prefix,
                                active_lang,
                                &line.text,
                                word_map.get(&line_idx).map(Vec::as_slice),
                                opts.search_query,
                                p,
                                fg,
                                emph_bg,
                                &code_font,
                            ))
                        } else if let Some(spans) = word_map.get(&line_idx) {
                            ui.painter().layout_job(build_span_layout_job(
                                prefix, spans, &code_font, fg, emph_bg,
                            ))
                        } else {
                            ui.painter().layout_no_wrap(
                                format!("{prefix}{}", line.text),
                                code_font.clone(),
                                fg,
                            )
                        };

                        let row_w = avail_w.max(gutter_total + galley.size().x + 16.0);
                        let sense = if is_selectable {
                            Sense::click()
                        } else {
                            Sense::hover()
                        };
                        let (rect, resp) = ui.allocate_exact_size(vec2(row_w, row_h), sense);
                        if is_selectable {
                            let resp = resp
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text(
                                    "Click to select line for partial stage/unstage/discard",
                                );
                            if resp.clicked() {
                                if is_checked {
                                    sel_set.remove(&line_idx);
                                } else {
                                    sel_set.insert(line_idx);
                                }
                            }
                        }

                        let painter = ui.painter();
                        if bg != Color32::TRANSPARENT {
                            painter.rect_filled(rect, CornerRadius::ZERO, bg);
                        }
                        if let Some(bc) = bar_col {
                            painter.rect_filled(
                                Rect::from_min_size(rect.min, vec2(2.0, row_h)),
                                CornerRadius::ZERO,
                                if is_checked { p.accent } else { bc },
                            );
                        }

                        if is_selectable {
                            let box_rect = Rect::from_center_size(
                                pos2(rect.left() + 10.0, rect.center().y),
                                vec2(10.0, 10.0),
                            );
                            painter.rect_stroke(
                                box_rect,
                                CornerRadius::same(2),
                                Stroke::new(
                                    1.0,
                                    if is_checked {
                                        p.accent
                                    } else {
                                        p.border_strong
                                    },
                                ),
                                egui::StrokeKind::Inside,
                            );
                            if is_checked {
                                painter.rect_filled(
                                    box_rect.shrink(2.0),
                                    CornerRadius::same(1),
                                    p.accent,
                                );
                            }
                        }

                        // Old & new line numbers
                        if let Some(old_n) = line.old_lineno {
                            let g = painter.layout_no_wrap(
                                old_n.to_string(),
                                gutter_font.clone(),
                                p.text_muted,
                            );
                            painter.galley(
                                pos2(
                                    rect.left() + check_w + unified_num_w - g.size().x - 4.0,
                                    rect.center().y - g.size().y * 0.5,
                                ),
                                g,
                                p.text_muted,
                            );
                        }
                        if let Some(new_n) = line.new_lineno {
                            let g = painter.layout_no_wrap(
                                new_n.to_string(),
                                gutter_font.clone(),
                                p.text_muted,
                            );
                            painter.galley(
                                pos2(
                                    rect.left() + check_w + unified_num_w * 2.0 - g.size().x - 4.0,
                                    rect.center().y - g.size().y * 0.5,
                                ),
                                g,
                                p.text_muted,
                            );
                        }

                        painter.line_segment(
                            [
                                pos2(rect.left() + gutter_total - 4.0, rect.top()),
                                pos2(rect.left() + gutter_total - 4.0, rect.bottom()),
                            ],
                            Stroke::new(1.0, p.border_subtle),
                        );

                        painter.galley(
                            pos2(
                                rect.left() + gutter_total + 4.0,
                                rect.center().y - galley.size().y * 0.5,
                            ),
                            galley,
                            fg,
                        );
                    }
                    InteractiveDiffRow::SplitRow(hunk_pos, left_idx, right_idx) => {
                        let Some(hunk) = parsed.hunks.get(hunk_pos) else {
                            continue;
                        };
                        let word_map = prepared
                            .hunk_word_diffs
                            .get(hunk_pos)
                            .unwrap_or(&empty_word_map);
                        let sel_set = selected_lines.entry(hunk.index).or_default();

                        let (row_rect, _) =
                            ui.allocate_exact_size(vec2(half_w * 2.0 + 2.0, row_h), Sense::hover());

                        let left_rect = Rect::from_min_size(row_rect.min, vec2(half_w, row_h));
                        let right_rect = Rect::from_min_size(
                            pos2(row_rect.left() + half_w + 2.0, row_rect.top()),
                            vec2(half_w, row_h),
                        );

                        // Paint left (old) cell
                        paint_side_by_side_cell(
                            ui,
                            hunk.index,
                            left_rect,
                            left_idx.and_then(|idx| hunk.lines.get(idx).map(|l| (idx, l))),
                            false,
                            allow_line_select,
                            sel_set,
                            word_map,
                            sbs_num_w,
                            &code_font,
                            &gutter_font,
                            del_emph,
                            active_lang,
                            opts.search_query,
                            use_rich_job,
                        );

                        // Center divider
                        ui.painter().line_segment(
                            [
                                pos2(row_rect.left() + half_w + 1.0, row_rect.top()),
                                pos2(row_rect.left() + half_w + 1.0, row_rect.bottom()),
                            ],
                            Stroke::new(1.0, p.border_strong),
                        );

                        // Paint right (new) cell
                        paint_side_by_side_cell(
                            ui,
                            hunk.index,
                            right_rect,
                            right_idx.and_then(|idx| hunk.lines.get(idx).map(|l| (idx, l))),
                            true,
                            allow_line_select,
                            sel_set,
                            word_map,
                            sbs_num_w,
                            &code_font,
                            &gutter_font,
                            add_emph,
                            active_lang,
                            opts.search_query,
                            use_rich_job,
                        );
                    }
                }
            }
        });

    emitted
}

#[allow(clippy::too_many_arguments)]
fn paint_side_by_side_cell(
    ui: &mut Ui,
    hunk_idx: usize,
    rect: Rect,
    entry: Option<(usize, &ParsedDiffLine)>,
    is_right: bool,
    allow_line_select: bool,
    sel_set: &mut HashSet<usize>,
    word_map: &HashMap<usize, Vec<InlineSpan>>,
    num_w: f32,
    code_font: &FontId,
    gutter_font: &FontId,
    emph_bg: Color32,
    active_lang: SyntaxLang,
    search_query: &str,
    use_rich_job: bool,
) {
    let p = theme::of(ui);
    let Some((line_idx, line)) = entry else {
        ui.painter()
            .rect_filled(rect, CornerRadius::ZERO, p.bg_sidebar);
        return;
    };

    let is_selectable = allow_line_select
        && matches!(
            line.kind,
            ParsedLineKind::Addition | ParsedLineKind::Deletion
        );
    let is_checked = sel_set.contains(&line_idx);
    if is_selectable {
        let resp = ui
            .interact(
                rect,
                ui.scope_id()
                    .with(("sbs_cell", hunk_idx, is_right, line_idx)),
                Sense::click(),
            )
            .on_hover_cursor(CursorIcon::PointingHand);
        if resp.clicked() {
            if is_checked {
                sel_set.remove(&line_idx);
            } else {
                sel_set.insert(line_idx);
            }
        }
    }

    let (fg, bg, bar) = match line.kind {
        ParsedLineKind::Addition => (
            p.green_fg,
            if is_checked {
                p.accent_bg
            } else {
                p.green_diff_bg
            },
            Some(p.green_gutter),
        ),
        ParsedLineKind::Deletion => (
            p.red_fg,
            if is_checked {
                p.accent_bg
            } else {
                p.red_diff_bg
            },
            Some(p.red_gutter),
        ),
        ParsedLineKind::Context => (p.text_secondary, Color32::TRANSPARENT, None),
    };

    let painter = ui.painter().with_clip_rect(rect);
    if bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, CornerRadius::ZERO, bg);
    }
    if let Some(bc) = bar {
        painter.rect_filled(
            Rect::from_min_size(rect.min, vec2(2.0, rect.height())),
            CornerRadius::ZERO,
            if is_checked { p.accent } else { bc },
        );
    }

    let lineno = if is_right {
        line.new_lineno
    } else {
        line.old_lineno
    };
    if let Some(n) = lineno {
        let g = painter.layout_no_wrap(n.to_string(), gutter_font.clone(), p.text_muted);
        painter.galley(
            pos2(
                rect.left() + num_w - g.size().x - 4.0,
                rect.center().y - g.size().y * 0.5,
            ),
            g,
            p.text_muted,
        );
    }
    painter.line_segment(
        [
            pos2(rect.left() + num_w + 1.0, rect.top()),
            pos2(rect.left() + num_w + 1.0, rect.bottom()),
        ],
        Stroke::new(1.0, p.border_subtle),
    );

    let galley = if use_rich_job {
        painter.layout_job(merge_syntax_and_word_diff(
            "",
            active_lang,
            &line.text,
            word_map.get(&line_idx).map(Vec::as_slice),
            search_query,
            p,
            fg,
            emph_bg,
            code_font,
        ))
    } else if let Some(spans) = word_map.get(&line_idx) {
        painter.layout_job(build_span_layout_job("", spans, code_font, fg, emph_bg))
    } else {
        painter.layout_no_wrap(line.text.clone(), code_font.clone(), fg)
    };
    painter.galley(
        pos2(
            rect.left() + num_w + 6.0,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        fg,
    );
}

#[cfg(test)]
mod tests {
    use super::{
        DiffLineKind, DiffStats, DiffViewMode, InteractiveDiffRow, PreparedInteractiveDiff,
        classify_diff_line, compute_diff_stats,
    };
    use crate::git::diff::parse_unified_diff_bytes;

    #[test]
    fn test_classify_diff_line_all_kinds() {
        assert_eq!(
            classify_diff_line("diff --git a/src/lib.rs b/src/lib.rs"),
            DiffLineKind::Meta
        );
        assert_eq!(classify_diff_line("commit abcdef123"), DiffLineKind::Meta);
        assert_eq!(
            classify_diff_line("--- a/src/lib.rs"),
            DiffLineKind::FileHeader
        );
        assert_eq!(
            classify_diff_line("+++ b/src/lib.rs"),
            DiffLineKind::FileHeader
        );
        assert_eq!(
            classify_diff_line("@@ -10,4 +10,6 @@"),
            DiffLineKind::HunkHeader
        );
        assert_eq!(classify_diff_line("+let x = 1;"), DiffLineKind::Addition);
        assert_eq!(classify_diff_line("-let x = 0;"), DiffLineKind::Deletion);
        assert_eq!(classify_diff_line(" let y = 2;"), DiffLineKind::Context);
    }

    #[test]
    fn test_compute_diff_stats_ignores_file_headers() {
        let diff = "\
diff --git a/foo.rs b/foo.rs
index 111..222 100644
--- a/foo.rs
+++ b/foo.rs
@@ -1,3 +1,4 @@
 fn main() {
-    old_call();
+    new_call();
+    extra();
 }
";
        assert_eq!(
            compute_diff_stats(diff),
            DiffStats {
                additions: 2,
                deletions: 1
            }
        );
    }

    #[test]
    fn test_prepared_interactive_diff_unified_and_split() {
        let diff = "\
diff --git a/foo.rs b/foo.rs
index 111..222 100644
--- a/foo.rs
+++ b/foo.rs
@@ -1,3 +1,4 @@
 fn main() {
-    old_call();
+    new_call();
+    extra();
 }
";
        let parsed = parse_unified_diff_bytes(diff.as_bytes());
        assert_eq!(parsed.hunks.len(), 1);

        let unified = PreparedInteractiveDiff::build(&parsed, DiffViewMode::Unified, true);
        assert_eq!(
            unified.rows,
            vec![
                InteractiveDiffRow::HunkHeader(0),
                InteractiveDiffRow::UnifiedLine(0, 0),
                InteractiveDiffRow::UnifiedLine(0, 1),
                InteractiveDiffRow::UnifiedLine(0, 2),
                InteractiveDiffRow::UnifiedLine(0, 3),
                InteractiveDiffRow::UnifiedLine(0, 4),
            ]
        );
        assert_eq!(unified.hunk_word_diffs.len(), 1);
        assert!(unified.hunk_word_diffs[0].contains_key(&1));
        assert!(unified.hunk_word_diffs[0].contains_key(&2));

        let split = PreparedInteractiveDiff::build(&parsed, DiffViewMode::SideBySide, false);
        assert_eq!(
            split.rows,
            vec![
                InteractiveDiffRow::HunkHeader(0),
                InteractiveDiffRow::SplitRow(0, Some(0), Some(0)),
                InteractiveDiffRow::SplitRow(0, Some(1), Some(2)),
                InteractiveDiffRow::SplitRow(0, None, Some(3)),
                InteractiveDiffRow::SplitRow(0, Some(4), Some(4)),
            ]
        );
        assert!(split.hunk_word_diffs[0].is_empty());
    }
}
