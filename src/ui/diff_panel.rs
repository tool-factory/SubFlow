use crate::config::CommitTemplate;
use crate::git::FileChange;
use crate::git::composer::{CONVENTIONAL_TYPES, ConventionalCommitDraft, suggest_scope_from_paths};
use crate::git::diff::{DiffOptions, ParsedDiff};
use crate::ui::blame_panel::FileInspectMode;
use crate::ui::conflict_view::{ConflictAction, ConflictUiState, show_conflict_view};
use crate::ui::diff_view::{
    self, DiffRenderOptions, DiffStats, DiffViewMode, PreparedInteractiveDiff,
};
use crate::ui::stash_panel::{StashUiState, show_stash_panel};
use crate::ui::{
    UiAction, clamped_modal_max_height, clamped_modal_width, contains_ignore_ascii_case,
    copy_icon_button, dropdown_menu_button, empty_state, ghost_button, hairline, kbd_badge,
    modal_frame, modal_header, pill, primary_button, search_icon, segmented_control,
    terminal_frame, theme,
};
use egui::{
    Color32, ComboBox, CornerRadius, CursorIcon, Frame, Id, Key, Margin, Modifiers, Rect, RichText,
    ScrollArea, Sense, Stroke, Ui, vec2,
};
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChangesSubView {
    #[default]
    WorkingTree,
    Stashes,
    Conflicts,
}

#[doc(hidden)]
#[derive(Debug, Default)]
pub struct DiffRenderCache {
    stats_key: Option<(u64, usize, u64)>,
    stats: DiffStats,
    prepared_key: Option<(u64, usize, u64, DiffViewMode, bool)>,
    prepared: PreparedInteractiveDiff,
    search_key: Option<(u64, usize, u64)>,
    search_query: String,
    search_match_count: usize,
}

#[derive(Debug)]
pub struct DiffUiState {
    pub target_label: String,
    pub is_submodule: bool,
    pub sub_view: ChangesSubView,
    pub changes: Vec<FileChange>,
    pub selected_file: Option<(String, bool, bool)>,
    pub diff_text: String,
    pub parsed_diff: Option<ParsedDiff>,
    pub diff_rev: u64,
    pub view_mode: DiffViewMode,
    pub word_diff: bool,
    pub diff_options: DiffOptions,
    pub diff_search_open: bool,
    pub diff_search_query: String,
    pub diff_search_focus: bool,
    pub selected_lines: HashMap<usize, HashSet<usize>>,
    pub conflict: ConflictUiState,
    pub commit_message: String,
    pub composer_open: bool,
    pub composer_draft: ConventionalCommitDraft,
    pub composer_trailer_key: String,
    pub composer_trailer_val: String,
    pub stage_pointer_in_parent: bool,
    pub amend: bool,
    pub sign_commit: bool,
    pub no_verify: bool,
    pub head_is_pushed: bool,
    pub loading: bool,
    #[doc(hidden)]
    pub render_cache: DiffRenderCache,
}

impl Default for DiffUiState {
    fn default() -> Self {
        Self {
            target_label: String::new(),
            is_submodule: false,
            sub_view: ChangesSubView::WorkingTree,
            changes: Vec::new(),
            selected_file: None,
            diff_text: String::new(),
            parsed_diff: None,
            diff_rev: 0,
            view_mode: DiffViewMode::Unified,
            word_diff: true,
            diff_options: DiffOptions::default(),
            diff_search_open: false,
            diff_search_query: String::new(),
            diff_search_focus: false,
            selected_lines: HashMap::new(),
            conflict: ConflictUiState::default(),
            commit_message: String::new(),
            composer_open: false,
            composer_draft: ConventionalCommitDraft::default(),
            composer_trailer_key: String::new(),
            composer_trailer_val: String::new(),
            stage_pointer_in_parent: false,
            amend: false,
            sign_commit: false,
            no_verify: false,
            head_is_pushed: false,
            loading: false,
            render_cache: DiffRenderCache::default(),
        }
    }
}

impl DiffUiState {
    pub fn set_file_diff(
        &mut self,
        selected_file: Option<(String, bool, bool)>,
        diff_text: String,
        parsed_diff: Option<ParsedDiff>,
    ) {
        self.selected_file = selected_file;
        self.diff_text = diff_text;
        self.parsed_diff = parsed_diff;
        self.selected_lines.clear();
        self.diff_rev = self.diff_rev.wrapping_add(1);
    }

    pub fn clear_diff(&mut self) {
        self.selected_file = None;
        self.diff_text.clear();
        self.parsed_diff = None;
        self.selected_lines.clear();
        self.diff_rev = self.diff_rev.wrapping_add(1);
    }

    pub fn reset_for_target(&mut self, label: String, is_submodule: bool) {
        let same_target = self.target_label == label && self.is_submodule == is_submodule;
        self.target_label = label;
        self.is_submodule = is_submodule;
        if !same_target {
            self.changes.clear();
            self.clear_diff();
            self.conflict.reset();
            self.amend = false;
            self.head_is_pushed = false;
        }
        self.loading = true;
    }

    fn current_diff_key(&self) -> (u64, usize, u64) {
        let mut hasher = DefaultHasher::new();
        let bytes = self.diff_text.as_bytes();
        bytes.len().hash(&mut hasher);
        (bytes.as_ptr() as usize).hash(&mut hasher);
        if bytes.len() <= 256 {
            bytes.hash(&mut hasher);
        } else {
            bytes[..128].hash(&mut hasher);
            let mid = bytes.len() / 2;
            bytes[mid - 32..mid + 32].hash(&mut hasher);
            bytes[bytes.len() - 128..].hash(&mut hasher);
        }
        if let Some(parsed) = self.parsed_diff.as_ref() {
            true.hash(&mut hasher);
            parsed.hunks.len().hash(&mut hasher);
            parsed.is_binary.hash(&mut hasher);
            parsed.is_new_file.hash(&mut hasher);
            parsed.is_deleted_file.hash(&mut hasher);
            if let Some(first) = parsed.hunks.first() {
                first.header.hash(&mut hasher);
                first.lines.len().hash(&mut hasher);
            }
            if let Some(last) = parsed.hunks.last() {
                last.header.hash(&mut hasher);
                last.lines.len().hash(&mut hasher);
            }
        } else {
            false.hash(&mut hasher);
        }
        (self.diff_rev, bytes.len(), hasher.finish())
    }

    fn cached_diff_stats(&mut self) -> DiffStats {
        let key = self.current_diff_key();
        if self.render_cache.stats_key != Some(key) {
            self.render_cache.stats = diff_view::compute_diff_stats(&self.diff_text);
            self.render_cache.stats_key = Some(key);
        }
        self.render_cache.stats
    }

    fn cached_search_match_count(&mut self) -> usize {
        let query = self.diff_search_query.trim();
        if query.is_empty() {
            return 0;
        }
        let key = self.current_diff_key();
        if self.render_cache.search_key != Some(key) || self.render_cache.search_query != query {
            self.render_cache.search_match_count =
                count_diff_search_matches(&self.diff_text, query);
            self.render_cache.search_key = Some(key);
            self.render_cache.search_query.clear();
            self.render_cache.search_query.push_str(query);
        }
        self.render_cache.search_match_count
    }

    fn ensure_prepared_interactive_diff(&mut self) {
        let Some(parsed) = self.parsed_diff.as_ref() else {
            if self.render_cache.prepared_key.is_some() {
                self.render_cache.prepared = PreparedInteractiveDiff::default();
                self.render_cache.prepared_key = None;
            }
            return;
        };
        let (rev, len, fp) = self.current_diff_key();
        let key = (rev, len, fp, self.view_mode, self.word_diff);
        if self.render_cache.prepared_key != Some(key) {
            self.render_cache.prepared =
                PreparedInteractiveDiff::build(parsed, self.view_mode, self.word_diff);
            self.render_cache.prepared_key = Some(key);
        }
    }

    /// Resolve the next file to view after reloading changes for the same target:
    /// keeps the currently viewed `(path, staged)` file, or follows the same `path`
    /// into the opposite staged/unstaged bucket (e.g. after staging/unstaging),
    /// falling back to the first available change.
    pub fn resolve_next_selection(
        &self,
        new_changes: &[FileChange],
    ) -> Option<(String, bool, bool)> {
        if let Some((prev_path, prev_staged, _)) = &self.selected_file {
            // 1. Exact same bucket
            if let Some(ch) = new_changes.iter().find(|c| {
                &c.path == prev_path
                    && if *prev_staged {
                        c.is_staged()
                    } else {
                        c.is_unstaged() || c.is_untracked()
                    }
            }) {
                return Some((
                    ch.path.clone(),
                    *prev_staged,
                    !*prev_staged && ch.is_untracked(),
                ));
            }
            // 2. Opposite bucket (e.g. user clicked Stage or Unstage on the selected file)
            if let Some(ch) = new_changes.iter().find(|c| &c.path == prev_path) {
                let staged = if *prev_staged {
                    !(ch.is_unstaged() || ch.is_untracked()) && ch.is_staged()
                } else {
                    ch.is_staged()
                };
                let untracked = !staged && ch.is_untracked();
                return Some((ch.path.clone(), staged, untracked));
            }
        }
        new_changes.first().map(|first| {
            let staged = first.is_staged();
            let untracked = !staged && first.is_untracked();
            (first.path.clone(), staged, untracked)
        })
    }
}

fn count_diff_search_matches(diff_text: &str, query: &str) -> usize {
    let needle = query.trim();
    if needle.is_empty() || !contains_ignore_ascii_case(diff_text, needle) {
        return 0;
    }
    let hay = diff_text.as_bytes();
    let n = needle.as_bytes();
    let mut count = 0usize;
    let mut i = 0usize;
    while i + n.len() <= hay.len() {
        if hay[i..i + n.len()].eq_ignore_ascii_case(n) {
            count += 1;
            i += n.len();
        } else {
            i += 1;
        }
    }
    count
}

pub fn show_diff_panel(
    ui: &mut Ui,
    state: &mut DiffUiState,
    stash_state: &mut StashUiState,
    commit_templates: &[CommitTemplate],
    is_uninitialized: bool,
    syntax_highlight: bool,
    actions: &mut Vec<UiAction>,
) {
    if is_uninitialized {
        empty_state(
            ui,
            "Uninitialized submodule",
            "Run Update (--init) on this submodule before inspecting working-tree changes or stashes.",
            None,
        );
        return;
    }

    // Minimal header with Working Tree | Stashes segmented switcher
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(&state.target_label)
                .strong()
                .monospace()
                .color(theme::of(ui).text_primary),
        );
        if state.loading || stash_state.loading {
            ui.spinner();
        }

        ui.add_space(8.0);
        let stashes_lbl = if stash_state.entries.is_empty() {
            "Stashes".to_string()
        } else {
            format!("Stashes ({})", stash_state.entries.len())
        };
        let conflicts_lbl = if state.conflict.unmerged_files.is_empty() {
            "Conflicts".to_string()
        } else {
            format!("Conflicts ({})", state.conflict.unmerged_files.len())
        };
        segmented_control(
            ui,
            &mut state.sub_view,
            &[
                (ChangesSubView::WorkingTree, "Working Tree"),
                (ChangesSubView::Stashes, stashes_lbl.as_str()),
                (ChangesSubView::Conflicts, conflicts_lbl.as_str()),
            ],
        );

        if state.sub_view == ChangesSubView::WorkingTree {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                dropdown_menu_button(
                    ui,
                    "Patch / Bundle",
                    theme::of(ui).text_secondary,
                    11.5,
                    false,
                    |ui| {
                        if ui.button("Apply .patch (--3way)...").clicked() {
                            actions.push(UiAction::ApplyPatchFile { use_am: false });
                            ui.close();
                        }
                        if ui.button("Apply Mailbox (git am --3way)...").clicked() {
                            actions.push(UiAction::ApplyPatchFile { use_am: true });
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Inspect & Fetch .bundle...").clicked() {
                            actions.push(UiAction::InspectAndFetchBundle);
                            ui.close();
                        }
                    },
                );
                if ghost_button(
                    ui,
                    RichText::new("Unstage all")
                        .size(12.0)
                        .color(theme::of(ui).text_secondary),
                )
                .clicked()
                {
                    actions.push(UiAction::UnstageAllFiles);
                }
                if ghost_button(
                    ui,
                    RichText::new("Stage all")
                        .size(12.0)
                        .color(theme::of(ui).accent),
                )
                .clicked()
                {
                    actions.push(UiAction::StageAllFiles);
                }
            });
        }
    });

    ui.add_space(6.0);

    if state.sub_view == ChangesSubView::Stashes {
        show_stash_panel(ui, stash_state, syntax_highlight, actions);
        return;
    }
    if state.sub_view == ChangesSubView::Conflicts {
        let mut c_actions: Vec<ConflictAction> = Vec::new();
        show_conflict_view(ui, &mut state.conflict, &mut c_actions);
        for ca in c_actions {
            actions.push(UiAction::Conflict(ca));
        }
        return;
    }

    // Inline Ctrl+F opens and focuses the diff search box in Working Tree view
    if ui
        .ctx()
        .input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F))
    {
        state.diff_search_open = true;
        state.diff_search_focus = true;
    }

    let available = ui.available_size();
    let commit_height = if state.is_submodule { 132.0 } else { 118.0 };
    let body_height = (available.y - commit_height).max(160.0);
    let left_width = (available.x * 0.30).clamp(210.0, 320.0);

    // Main split: clean file list + virtualized obsidian diff surface
    ui.allocate_ui(vec2(available.x.max(0.0), body_height), |ui| {
        ui.horizontal_top(|ui| {
            // File changes list
            ui.vertical(|ui| {
                ui.set_width(left_width);
                ScrollArea::vertical()
                    .id_salt("diff_file_list")
                    .max_height(body_height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let staged: Vec<&FileChange> =
                            state.changes.iter().filter(|c| c.is_staged()).collect();
                        let unstaged: Vec<&FileChange> = state
                            .changes
                            .iter()
                            .filter(|c| c.is_unstaged() || c.is_untracked())
                            .collect();

                        if staged.is_empty() && unstaged.is_empty() {
                            empty_state(
                                ui,
                                "Working tree clean",
                                "No staged or unstaged changes",
                                None,
                            );
                            return;
                        }

                        if !staged.is_empty() {
                            ui.label(
                                RichText::new(format!("STAGED  {}", staged.len()))
                                    .size(10.5)
                                    .strong()
                                    .color(theme::of(ui).green_fg),
                            );
                            ui.add_space(4.0);
                            for ch in staged {
                                let is_sel = state
                                    .selected_file
                                    .as_ref()
                                    .is_some_and(|(p, s, _)| p == &ch.path && *s);
                                let mut prepared = Frame::new()
                                    .fill(if is_sel {
                                        theme::of(ui).bg_selected
                                    } else {
                                        Color32::TRANSPARENT
                                    })
                                    .corner_radius(CornerRadius::same(theme::RADIUS_SM))
                                    .inner_margin(Margin::symmetric(8, 4))
                                    .begin(ui);

                                {
                                    let ui = &mut prepared.content_ui;
                                    ui.horizontal(|ui| {
                                        let code = ch
                                            .index_status
                                            .as_ref()
                                            .map(|k| k.short_code())
                                            .unwrap_or("M");
                                        ui.label(
                                            RichText::new(code)
                                                .size(11.5)
                                                .monospace()
                                                .strong()
                                                .color(theme::of(ui).green_fg),
                                        );
                                        let lbl = ui
                                            .add(
                                                egui::Label::new(
                                                    RichText::new(&ch.path).size(12.5).color(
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
                                            .on_hover_text(&ch.path)
                                            .on_hover_cursor(CursorIcon::PointingHand);
                                        if lbl.clicked() {
                                            actions.push(UiAction::SelectDiffFile {
                                                path: ch.path.clone(),
                                                staged: true,
                                                untracked: false,
                                            });
                                        }
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ghost_button(
                                                    ui,
                                                    RichText::new("−")
                                                        .color(theme::of(ui).text_secondary),
                                                )
                                                .on_hover_text("Unstage")
                                                .clicked()
                                                {
                                                    actions.push(UiAction::UnstageFile(
                                                        ch.path.clone(),
                                                    ));
                                                }
                                                if ghost_button(
                                                    ui,
                                                    RichText::new("B")
                                                        .size(10.5)
                                                        .monospace()
                                                        .color(theme::of(ui).text_muted),
                                                )
                                                .on_hover_text("Blame file")
                                                .clicked()
                                                {
                                                    actions.push(UiAction::OpenFileBlame {
                                                        path: ch.path.clone(),
                                                        mode: FileInspectMode::Blame,
                                                    });
                                                }
                                                if ghost_button(
                                                    ui,
                                                    RichText::new("H")
                                                        .size(10.5)
                                                        .monospace()
                                                        .color(theme::of(ui).text_muted),
                                                )
                                                .on_hover_text("File history (--follow)")
                                                .clicked()
                                                {
                                                    actions.push(UiAction::OpenFileBlame {
                                                        path: ch.path.clone(),
                                                        mode: FileInspectMode::FileHistory,
                                                    });
                                                }
                                            },
                                        );
                                    });
                                }

                                let row_rect =
                                    prepared.frame.widget_rect(prepared.content_ui.min_rect());
                                if !is_sel && ui.rect_contains_pointer(row_rect) {
                                    prepared.frame.fill = theme::of(ui).bg_hover;
                                }
                                let resp = prepared.end(ui);
                                if is_sel {
                                    let bar = Rect::from_min_size(
                                        egui::pos2(resp.rect.min.x, resp.rect.min.y + 3.0),
                                        vec2(2.0, (resp.rect.height() - 6.0).max(4.0)),
                                    );
                                    ui.painter().rect_filled(
                                        bar,
                                        CornerRadius::same(1),
                                        theme::of(ui).accent,
                                    );
                                }
                            }
                            ui.add_space(10.0);
                        }

                        if !unstaged.is_empty() {
                            ui.label(
                                RichText::new(format!("CHANGES  {}", unstaged.len()))
                                    .size(10.5)
                                    .strong()
                                    .color(theme::of(ui).amber_fg),
                            );
                            ui.add_space(4.0);
                            for ch in unstaged {
                                let is_untracked = ch.is_untracked();
                                let is_sel = state
                                    .selected_file
                                    .as_ref()
                                    .is_some_and(|(p, s, _)| p == &ch.path && !*s);
                                let status_col = if is_untracked {
                                    theme::of(ui).cyan_fg
                                } else {
                                    theme::of(ui).amber_fg
                                };
                                let mut prepared = Frame::new()
                                    .fill(if is_sel {
                                        theme::of(ui).bg_selected
                                    } else {
                                        Color32::TRANSPARENT
                                    })
                                    .corner_radius(CornerRadius::same(theme::RADIUS_SM))
                                    .inner_margin(Margin::symmetric(8, 4))
                                    .begin(ui);

                                {
                                    let ui = &mut prepared.content_ui;
                                    ui.horizontal(|ui| {
                                        let code = ch
                                            .worktree_status
                                            .as_ref()
                                            .map(|k| k.short_code())
                                            .unwrap_or("M");
                                        ui.label(
                                            RichText::new(code)
                                                .size(11.5)
                                                .monospace()
                                                .strong()
                                                .color(status_col),
                                        );
                                        let lbl = ui
                                            .add(
                                                egui::Label::new(
                                                    RichText::new(&ch.path).size(12.5).color(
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
                                            .on_hover_text(&ch.path)
                                            .on_hover_cursor(CursorIcon::PointingHand);
                                        if lbl.clicked() {
                                            actions.push(UiAction::SelectDiffFile {
                                                path: ch.path.clone(),
                                                staged: false,
                                                untracked: is_untracked,
                                            });
                                        }
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ghost_button(
                                                    ui,
                                                    RichText::new("+").color(theme::of(ui).green_fg),
                                                )
                                                .on_hover_text("Stage")
                                                .clicked()
                                                {
                                                    actions.push(UiAction::StageFile(
                                                        ch.path.clone(),
                                                    ));
                                                }
                                                if ghost_button(
                                                    ui,
                                                    RichText::new("×").color(theme::of(ui).text_muted),
                                                )
                                                .on_hover_text("Discard changes")
                                                .clicked()
                                                {
                                                    actions.push(UiAction::RequestDiscardFile {
                                                        path: ch.path.clone(),
                                                        untracked: is_untracked,
                                                    });
                                                }
                                                if !is_untracked {
                                                    if ghost_button(
                                                        ui,
                                                        RichText::new("B")
                                                            .size(10.5)
                                                            .monospace()
                                                            .color(theme::of(ui).text_muted),
                                                    )
                                                    .on_hover_text("Blame file")
                                                    .clicked()
                                                    {
                                                        actions.push(UiAction::OpenFileBlame {
                                                            path: ch.path.clone(),
                                                            mode: FileInspectMode::Blame,
                                                        });
                                                    }
                                                    if ghost_button(
                                                        ui,
                                                        RichText::new("H")
                                                            .size(10.5)
                                                            .monospace()
                                                            .color(theme::of(ui).text_muted),
                                                    )
                                                    .on_hover_text("File history (--follow)")
                                                    .clicked()
                                                    {
                                                        actions.push(UiAction::OpenFileBlame {
                                                            path: ch.path.clone(),
                                                            mode: FileInspectMode::FileHistory,
                                                        });
                                                    }
                                                }
                                            },
                                        );
                                    });
                                }

                                let row_rect =
                                    prepared.frame.widget_rect(prepared.content_ui.min_rect());
                                if !is_sel && ui.rect_contains_pointer(row_rect) {
                                    prepared.frame.fill = theme::of(ui).bg_hover;
                                }
                                let resp = prepared.end(ui);
                                if is_sel {
                                    let bar = Rect::from_min_size(
                                        egui::pos2(resp.rect.min.x, resp.rect.min.y + 3.0),
                                        vec2(2.0, (resp.rect.height() - 6.0).max(4.0)),
                                    );
                                    ui.painter().rect_filled(
                                        bar,
                                        CornerRadius::same(1),
                                        theme::of(ui).accent,
                                    );
                                }
                            }
                        }
                    });
            });

            ui.add_space(8.0);

            // Unified virtualized diff surface
            let diff_w = (available.x - left_width - 30.0).max(220.0);
            ui.vertical(|ui| {
                terminal_frame(ui).show(ui, |ui| {
                    ui.set_min_size(vec2(diff_w, (body_height - 22.0).max(140.0)));
                    ui.set_max_size(vec2(diff_w, (body_height - 22.0).max(140.0)));

                let selected_meta = state.selected_file.clone();
                if let Some((sel_path, is_staged, is_untracked)) = &selected_meta {
                    let stats = state.cached_diff_stats();
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(sel_path)
                                    .size(12.0)
                                    .monospace()
                                    .strong()
                                    .color(theme::of(ui).text_primary),
                            )
                            .truncate(),
                        )
                        .on_hover_text(sel_path);

                        if *is_staged {
                            pill(ui, "Staged", theme::of(ui).green_bg, theme::of(ui).green_fg);
                        } else if *is_untracked {
                            pill(ui, "Untracked", theme::of(ui).cyan_bg, theme::of(ui).cyan_fg);
                        } else {
                            pill(ui, "Unstaged", theme::of(ui).amber_bg, theme::of(ui).amber_fg);
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if !state.diff_text.is_empty()
                                && copy_icon_button(ui, "Copy diff to clipboard").clicked()
                            {
                                ui.ctx().copy_text(state.diff_text.clone());
                            }
                            if !*is_untracked {
                                if ghost_button(
                                    ui,
                                    RichText::new("History")
                                        .size(11.0)
                                        .color(theme::of(ui).violet_fg),
                                )
                                .on_hover_text("Open file commit history (--follow)")
                                .clicked()
                                {
                                    actions.push(UiAction::OpenFileBlame {
                                        path: sel_path.clone(),
                                        mode: FileInspectMode::FileHistory,
                                    });
                                }
                                if ghost_button(
                                    ui,
                                    RichText::new("Blame")
                                        .size(11.0)
                                        .color(theme::of(ui).accent),
                                )
                                .on_hover_text("Open line-by-line git blame")
                                .clicked()
                                {
                                    actions.push(UiAction::OpenFileBlame {
                                        path: sel_path.clone(),
                                        mode: FileInspectMode::Blame,
                                    });
                                }
                            }
                            if !*is_untracked && state.parsed_diff.is_some() {
                                ui.checkbox(
                                    &mut state.word_diff,
                                    RichText::new("Word")
                                        .size(11.0)
                                        .color(theme::of(ui).text_secondary),
                                )
                                .on_hover_text("Highlight intra-line word changes");
                                segmented_control(
                                    ui,
                                    &mut state.view_mode,
                                    &[
                                        (DiffViewMode::Unified, "Unified"),
                                        (DiffViewMode::SideBySide, "Split"),
                                    ],
                                );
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

                    // Secondary compact diff toolbar: Syntax, Ignore WS (-w), Context lines, Inline Search (Ctrl+F)
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        let p = theme::of(ui);
                        let mut syn = syntax_highlight;
                        if ui
                            .checkbox(
                                &mut syn,
                                RichText::new("Syntax").size(11.0).color(p.text_secondary),
                            )
                            .on_hover_text("Toggle zero-dependency pure-Rust syntax highlighting")
                            .changed()
                        {
                            actions.push(UiAction::SetDiffSyntaxHighlighting(syn));
                        }

                        if !*is_untracked {
                            let mut ignore_ws = state.diff_options.ignore_whitespace;
                            if ui
                                .checkbox(
                                    &mut ignore_ws,
                                    RichText::new("Ignore WS (-w)")
                                        .size(11.0)
                                        .color(p.text_secondary),
                                )
                                .on_hover_text(
                                    "Ignore whitespace changes (disables hunk/line staging while active)",
                                )
                                .changed()
                            {
                                state.diff_options.ignore_whitespace = ignore_ws;
                                actions.push(UiAction::SetDiffOptions(state.diff_options));
                            }

                            let ctx_label = match state.diff_options.context_lines {
                                3 => "Context: 3",
                                10 => "Context: 10",
                                _ => "Context: Full",
                            };
                            let prev_ctx = state.diff_options.context_lines;
                            ComboBox::from_id_salt("diff_context_lines_combo")
                                .selected_text(
                                    RichText::new(ctx_label)
                                        .size(11.0)
                                        .color(p.text_secondary),
                                )
                                .width(92.0)
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut state.diff_options.context_lines,
                                        3,
                                        "3 lines (default)",
                                    );
                                    ui.selectable_value(
                                        &mut state.diff_options.context_lines,
                                        10,
                                        "10 lines",
                                    );
                                    ui.selectable_value(
                                        &mut state.diff_options.context_lines,
                                        99_999,
                                        "Full file",
                                    );
                                });
                            if state.diff_options.context_lines != prev_ctx {
                                actions.push(UiAction::SetDiffOptions(state.diff_options));
                            }
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if state.diff_search_open || !state.diff_search_query.is_empty() {
                                if ghost_button(
                                    ui,
                                    RichText::new("×").size(12.0).color(p.text_muted),
                                )
                                .on_hover_text("Clear & close diff search")
                                .clicked()
                                {
                                    state.diff_search_query.clear();
                                    state.diff_search_open = false;
                                }
                                if !state.diff_search_query.trim().is_empty() {
                                    let matches = state.cached_search_match_count();
                                    let (bg, fg) = if matches > 0 {
                                        (p.cyan_bg, p.cyan_fg)
                                    } else {
                                        (p.amber_bg, p.amber_fg)
                                    };
                                    pill(
                                        ui,
                                        &if matches == 1 {
                                            "1 match".to_string()
                                        } else {
                                            format!("{matches} matches")
                                        },
                                        bg,
                                        fg,
                                    );
                                }
                                let search_id = Id::unique("diff_inline_search_input");
                                let search_resp = ui.add(
                                    egui::TextEdit::singleline(&mut state.diff_search_query)
                                        .id(search_id)
                                        .desired_width(140.0)
                                        .hint_text("Find in diff..."),
                                );
                                if state.diff_search_focus {
                                    search_resp.request_focus();
                                    state.diff_search_focus = false;
                                }
                                search_icon(ui, p.text_muted);
                            } else if ghost_button(
                                ui,
                                RichText::new("Find (Ctrl+F)")
                                    .size(11.0)
                                    .color(p.text_muted),
                            )
                            .on_hover_text("Search inside this diff (Ctrl+F)")
                            .clicked()
                            {
                                state.diff_search_open = true;
                                state.diff_search_focus = true;
                            }
                        });
                    });

                    ui.add_space(6.0);
                    hairline(ui);
                    ui.add_space(4.0);
                }

                if let Some((sel_path, is_staged, is_untracked)) = &selected_meta
                    && !*is_untracked
                    && state.parsed_diff.is_some()
                {
                    state.ensure_prepared_interactive_diff();
                    let render_opts = DiffRenderOptions {
                        file_path: Some(sel_path.as_str()),
                        syntax_highlight,
                        ignore_whitespace: state.diff_options.ignore_whitespace,
                        search_query: state.diff_search_query.trim(),
                    };
                    if let Some(parsed) = state.parsed_diff.as_ref()
                        && let Some(patch_action) = diff_view::show_interactive_diff_view_cached(
                            ui,
                            "diff_content_view_interactive",
                            parsed,
                            &state.render_cache.prepared,
                            state.view_mode,
                            *is_staged,
                            &mut state.selected_lines,
                            render_opts,
                        )
                    {
                        actions.push(UiAction::ApplyDiffPatch {
                            path: sel_path.clone(),
                            staged: *is_staged,
                            action: patch_action,
                        });
                    }
                } else {
                    let render_opts = DiffRenderOptions {
                        file_path: selected_meta.as_ref().map(|(p, _, _)| p.as_str()),
                        syntax_highlight,
                        ignore_whitespace: state.diff_options.ignore_whitespace,
                        search_query: state.diff_search_query.trim(),
                    };
                    diff_view::show_diff_view_with_options(
                        ui,
                        "diff_content_view",
                        &state.diff_text,
                        "No file selected",
                        "Select a file from the left to inspect its diff",
                        render_opts,
                    );
                }
                });
            });
        });
    });

    ui.add_space(8.0);

    // Sleek commit composer card with amend, templates, focus ring, Ctrl+Enter submit & subject counter
    let has_staged = state.changes.iter().any(|c| c.is_staged());
    let can_commit = (has_staged || state.amend) && !state.commit_message.trim().is_empty();
    let commit_input_id = Id::unique("diff_commit_msg_input");
    let commit_focused = ui.memory(|m| m.has_focus(commit_input_id));

    let ctrl_enter = !state.composer_open
        && can_commit
        && ui
            .ctx()
            .input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter));

    let first_line_chars = state
        .commit_message
        .lines()
        .next()
        .map(|l| l.chars().count())
        .unwrap_or(0);

    Frame::new()
        .fill(theme::of(ui).bg_elevated)
        .stroke(Stroke::new(
            1.0,
            if commit_focused {
                theme::of(ui).accent
            } else {
                theme::of(ui).border_subtle
            },
        ))
        .corner_radius(CornerRadius::same(theme::RADIUS_MD))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            let mut do_commit = ctrl_enter;
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    let msg_w = (ui.available_width() - 180.0).max(200.0);
                    ui.add(
                        egui::TextEdit::multiline(&mut state.commit_message)
                            .id(commit_input_id)
                            .frame(Frame::NONE)
                            .hint_text(
                                RichText::new("Write a commit message...")
                                    .color(theme::of(ui).text_muted),
                            )
                            .desired_rows(2)
                            .desired_width(msg_w),
                    );
                    ui.horizontal_wrapped(|ui| {
                        let prev_amend = state.amend;
                        ui.checkbox(
                            &mut state.amend,
                            RichText::new("Amend")
                                .size(11.5)
                                .color(theme::of(ui).text_secondary),
                        )
                        .on_hover_text("Amend the latest commit on HEAD");
                        if state.amend && !prev_amend {
                            actions.push(UiAction::LoadHeadCommitMessage);
                        }
                        if state.amend && state.head_is_pushed {
                            pill(
                                ui,
                                "HEAD already pushed",
                                theme::of(ui).amber_bg,
                                theme::of(ui).amber_fg,
                            );
                        }

                        ui.checkbox(
                            &mut state.sign_commit,
                            RichText::new("Sign (-S)")
                                .size(11.5)
                                .color(theme::of(ui).text_secondary),
                        )
                        .on_hover_text(
                            "Sign this commit using configured GPG/SSH signing key (-S)",
                        );

                        let nv_col = if state.no_verify {
                            theme::of(ui).amber_fg
                        } else {
                            theme::of(ui).text_secondary
                        };
                        ui.checkbox(
                            &mut state.no_verify,
                            RichText::new("--no-verify").size(11.5).color(nv_col),
                        )
                        .on_hover_text("Bypass pre-commit and commit-msg hooks (--no-verify)");
                        if state.no_verify {
                            pill(
                                ui,
                                "Hooks bypassed",
                                theme::of(ui).amber_bg,
                                theme::of(ui).amber_fg,
                            );
                        }

                        if ghost_button(
                            ui,
                            RichText::new("Compose...")
                                .size(11.0)
                                .color(theme::of(ui).accent),
                        )
                        .on_hover_text(
                            "Open Conventional Commit Composer (auto-scope, lint, trailers)",
                        )
                        .clicked()
                        {
                            state.composer_open = !state.composer_open;
                            if state.composer_open && state.composer_draft.scope.is_empty() {
                                let staged_paths: Vec<String> = state
                                    .changes
                                    .iter()
                                    .filter(|c| c.is_staged())
                                    .map(|c| c.path.clone())
                                    .collect();
                                let sub_hint = if state.is_submodule {
                                    Some(state.target_label.as_str())
                                } else {
                                    None
                                };
                                state.composer_draft.scope =
                                    suggest_scope_from_paths(&staged_paths, sub_hint);
                            }
                        }

                        if !commit_templates.is_empty() {
                            ComboBox::from_id_salt("diff_commit_template_combo")
                                .selected_text(
                                    RichText::new("Templates")
                                        .size(11.0)
                                        .color(theme::of(ui).text_secondary),
                                )
                                .width(105.0)
                                .show_ui(ui, |ui| {
                                    for tpl in commit_templates {
                                        if ui.selectable_label(false, &tpl.name).clicked() {
                                            state.commit_message = tpl.body.clone();
                                        }
                                    }
                                });
                        }

                        if state.is_submodule {
                            ui.checkbox(
                                &mut state.stage_pointer_in_parent,
                                RichText::new("Also stage pointer in parent")
                                    .size(11.5)
                                    .color(theme::of(ui).text_secondary),
                            );
                        }
                        let counter_col = if first_line_chars > 72 {
                            theme::of(ui).amber_fg
                        } else {
                            theme::of(ui).text_muted
                        };
                        ui.label(
                            RichText::new(format!("{first_line_chars}/72"))
                                .size(11.0)
                                .monospace()
                                .color(counter_col),
                        )
                        .on_hover_text("Recommended Git commit subject line length (<= 72 chars)");
                    });
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let btn_label = if state.amend { "Amend" } else { "Commit" };
                    if primary_button(ui, btn_label, can_commit)
                        .on_hover_text(if !has_staged && !state.amend {
                            "Stage at least one file or check Amend first"
                        } else {
                            "Commit changes (Ctrl+Enter)"
                        })
                        .clicked()
                    {
                        do_commit = true;
                    }
                    kbd_badge(ui, "Ctrl+Enter");
                });
            });

            if do_commit && can_commit {
                actions.push(UiAction::CommitFocused {
                    message: state.commit_message.clone(),
                    stage_pointer_in_parent: state.is_submodule && state.stage_pointer_in_parent,
                    amend: state.amend,
                    sign: state.sign_commit,
                    no_verify: state.no_verify,
                });
            }
        });

    if state.composer_open {
        show_conventional_composer_window(ui.ctx(), state);
    }
}

fn show_conventional_composer_window(ctx: &egui::Context, state: &mut DiffUiState) {
    let mut should_close = false;
    let p = theme::palette(ctx);
    let modal_w = clamped_modal_width(ctx, 520.0);
    let max_body_h = clamped_modal_max_height(ctx, 210.0);

    let modal_resp = egui::Modal::new(Id::unique("conventional_commit_composer_modal"))
        .backdrop_color(p.bg_scrim)
        .frame(modal_frame(ctx))
        .show(ctx, |ui| {
            ui.set_width(modal_w);
            if modal_header(
                ui,
                "Conventional Commit Composer",
                Some("Deterministic type, scope, breaking flag, 50/72 lint & trailers"),
                true,
            ) {
                should_close = true;
            }

            let preview = state.composer_draft.format_conventional_commit();
            ScrollArea::vertical()
                .id_salt("conventional_commit_composer_scroll")
                .max_height(max_body_h)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    // Type pills
                    ui.label(
                        RichText::new("TYPE")
                            .size(10.5)
                            .strong()
                            .color(p.text_muted),
                    );
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        for &kind in CONVENTIONAL_TYPES {
                            let selected = state.composer_draft.kind == kind;
                            let fill = if selected { p.accent } else { p.bg_elevated };
                            let fg = if selected {
                                p.accent_text
                            } else {
                                p.text_secondary
                            };
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(kind).size(11.5).monospace().color(fg),
                                    )
                                    .fill(fill)
                                    .stroke(Stroke::new(
                                        1.0,
                                        if selected { p.accent } else { p.border_subtle },
                                    ))
                                    .corner_radius(CornerRadius::same(theme::RADIUS_PILL)),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                state.composer_draft.kind = kind;
                            }
                        }
                    });

                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Scope:").size(12.0).color(p.text_secondary));
                        ui.add(
                            egui::TextEdit::singleline(&mut state.composer_draft.scope)
                                .desired_width(160.0)
                                .hint_text("e.g. ui, worktree, api"),
                        );
                        if ghost_button(
                            ui,
                            RichText::new("Auto-suggest").size(11.0).color(p.cyan_fg),
                        )
                        .on_hover_text("Infer scope from staged file paths or active submodule")
                        .clicked()
                        {
                            let staged_paths: Vec<String> = state
                                .changes
                                .iter()
                                .filter(|c| c.is_staged())
                                .map(|c| c.path.clone())
                                .collect();
                            let sub_hint = if state.is_submodule {
                                Some(state.target_label.as_str())
                            } else {
                                None
                            };
                            state.composer_draft.scope =
                                suggest_scope_from_paths(&staged_paths, sub_hint);
                        }
                        let breaking_col = if state.composer_draft.breaking {
                            p.red_fg
                        } else {
                            p.text_secondary
                        };
                        ui.checkbox(
                            &mut state.composer_draft.breaking,
                            RichText::new("Breaking (!)").size(11.5).color(breaking_col),
                        );
                    });

                    ui.add_space(8.0);
                    ui.label(RichText::new("Subject:").size(12.0).color(p.text_secondary));
                    ui.add(
                        egui::TextEdit::singleline(&mut state.composer_draft.subject)
                            .desired_width(f32::INFINITY)
                            .hint_text("add syntax highlighting and diff controls"),
                    );

                    // Live lint warnings
                    let warnings = state.composer_draft.lint_subject();
                    if !warnings.is_empty() {
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            for w in &warnings {
                                pill(ui, w, p.amber_bg, p.amber_fg);
                            }
                        });
                    }

                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("Body (optional):")
                            .size(12.0)
                            .color(p.text_secondary),
                    );
                    ui.add(
                        egui::TextEdit::multiline(&mut state.composer_draft.body)
                            .desired_rows(3)
                            .desired_width(f32::INFINITY)
                            .hint_text("Explain why this change is needed..."),
                    );

                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("Trailers (Co-authored-by, Refs, Signed-off-by):")
                            .size(12.0)
                            .color(p.text_secondary),
                    );
                    let mut remove_idx: Option<usize> = None;
                    for (idx, (k, v)) in state.composer_draft.trailers.iter().enumerate() {
                        ui.horizontal(|ui| {
                            pill(ui, &format!("{k}: {v}"), p.bg_elevated, p.text_body);
                            if ghost_button(ui, RichText::new("×").size(11.5).color(p.red_fg))
                                .clicked()
                            {
                                remove_idx = Some(idx);
                            }
                        });
                    }
                    if let Some(idx) = remove_idx {
                        state.composer_draft.trailers.remove(idx);
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut state.composer_trailer_key)
                                .desired_width(130.0)
                                .hint_text("Co-authored-by"),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut state.composer_trailer_val)
                                .desired_width(220.0)
                                .hint_text("Name <email@example.com>"),
                        );
                        let can_add = !state.composer_trailer_key.trim().is_empty()
                            && !state.composer_trailer_val.trim().is_empty();
                        if ui
                            .add_enabled(can_add, egui::Button::new("+ Add"))
                            .clicked()
                        {
                            state.composer_draft.trailers.push((
                                state.composer_trailer_key.trim().to_string(),
                                state.composer_trailer_val.trim().to_string(),
                            ));
                            state.composer_trailer_key.clear();
                            state.composer_trailer_val.clear();
                        }
                    });

                    // Preview
                    ui.add_space(8.0);
                    terminal_frame(ui).show(ui, |ui| {
                        ui.set_width(ui.available_width().max(0.0));
                        ui.label(
                            RichText::new(&preview)
                                .size(11.5)
                                .monospace()
                                .color(p.text_body),
                        );
                    });
                });

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let can_insert = !state.composer_draft.subject.trim().is_empty();
                    if primary_button(ui, "Insert into Commit Box", can_insert).clicked() {
                        state.commit_message = state.composer_draft.format_conventional_commit();
                        should_close = true;
                    }
                    if ghost_button(ui, RichText::new("Cancel").color(p.text_secondary)).clicked() {
                        should_close = true;
                    }
                });
            });
        });

    if should_close || modal_resp.should_close() {
        state.composer_open = false;
    }
}

#[cfg(test)]
mod tests {
    use super::DiffUiState;
    use crate::git::{ChangeKind, FileChange};

    #[test]
    fn test_resolve_next_selection_preserves_file_across_stage_and_unstage() {
        let mut st = DiffUiState::default();
        st.reset_for_target("repo (root)".into(), false);
        st.selected_file = Some(("b.txt".into(), false, false));

        // After staging b.txt, it moves from unstaged to staged — selection follows b.txt!
        let changes_after_stage = vec![
            FileChange {
                path: "a.txt".into(),
                orig_path: None,
                index_status: None,
                worktree_status: Some(ChangeKind::Modified),
            },
            FileChange {
                path: "b.txt".into(),
                orig_path: None,
                index_status: Some(ChangeKind::Modified),
                worktree_status: None,
            },
        ];
        assert_eq!(
            st.resolve_next_selection(&changes_after_stage),
            Some(("b.txt".into(), true, false))
        );

        // Reloading same target must NOT wipe selected_file
        st.selected_file = Some(("b.txt".into(), true, false));
        st.reset_for_target("repo (root)".into(), false);
        assert_eq!(st.selected_file, Some(("b.txt".into(), true, false)));

        // Unstaging b.txt moves it back to unstaged — selection follows b.txt!
        let changes_after_unstage = vec![
            FileChange {
                path: "a.txt".into(),
                orig_path: None,
                index_status: None,
                worktree_status: Some(ChangeKind::Modified),
            },
            FileChange {
                path: "b.txt".into(),
                orig_path: None,
                index_status: None,
                worktree_status: Some(ChangeKind::Modified),
            },
        ];
        assert_eq!(
            st.resolve_next_selection(&changes_after_unstage),
            Some(("b.txt".into(), false, false))
        );

        // If b.txt is committed/disappears, fall back cleanly to first remaining file
        let remaining = vec![FileChange {
            path: "a.txt".into(),
            orig_path: None,
            index_status: None,
            worktree_status: Some(ChangeKind::Modified),
        }];
        assert_eq!(
            st.resolve_next_selection(&remaining),
            Some(("a.txt".into(), false, false))
        );
    }
}
