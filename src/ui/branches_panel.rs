use crate::config::normalize_repo_key;
use crate::git::branch::{BranchInfo, BranchKind, RepoOpState, default_local_name_for_remote};
use crate::git::worktree::{
    WorktreeBranchHealth, WorktreeDiskReport, WorktreeInfo, WorktreeSafetyReport,
    WorktreeStatusBadge,
};
use crate::ui::{
    card_frame, copy_icon_button, danger_button, empty_state, ghost_button, hairline, pill,
    primary_button, search_icon, section_header, segmented_control, status_dot, theme,
};
use egui::{
    Color32, CornerRadius, CursorIcon, Frame, Id, Key, Margin, Rect, RichText, ScrollArea, Stroke,
    Ui, vec2,
};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BranchesSubView {
    #[default]
    Branches,
    Worktrees,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BranchFilter {
    #[default]
    All,
    Local,
    Remote,
}

#[derive(Debug, Default)]
pub struct BranchesWorktreesUiState {
    pub target_label: String,
    pub is_submodule: bool,
    pub sub_view: BranchesSubView,
    pub branch_filter: BranchFilter,
    pub search: String,
    pub branches: Vec<BranchInfo>,
    pub worktrees: Vec<WorktreeInfo>,
    pub worktree_badges: HashMap<PathBuf, WorktreeStatusBadge>,
    pub worktree_disk: HashMap<PathBuf, WorktreeDiskReport>,
    pub worktree_safety: HashMap<PathBuf, WorktreeSafetyReport>,
    pub worktree_branch_health: HashMap<PathBuf, WorktreeBranchHealth>,
    pub op_state: RepoOpState,
    pub loading_branches: bool,
    pub loading_worktrees: bool,
}

impl BranchesWorktreesUiState {
    pub fn reset_for_target(&mut self, label: String, is_submodule: bool) {
        let same = self.target_label == label && self.is_submodule == is_submodule;
        self.target_label = label;
        self.is_submodule = is_submodule;
        if !same {
            self.branches.clear();
            self.worktrees.clear();
            self.worktree_badges.clear();
            self.worktree_disk.clear();
            self.worktree_safety.clear();
            self.worktree_branch_health.clear();
            self.op_state = RepoOpState::default();
        }
        self.loading_branches = true;
        self.loading_worktrees = true;
    }
}

#[derive(Debug, Clone)]
pub enum BranchWorktreeAction {
    Refresh,
    OpenCreateBranchModal,
    CheckoutLocalBranch(String),
    CheckoutRemoteBranch {
        remote_ref: String,
        default_local_name: String,
    },
    OpenManageBranchModal(String),
    RebaseOnto(String),
    AbortRebase,
    ContinueRebase,
    MergeBranch(String),
    RequestDeleteLocalBranch {
        branch: String,
        force: bool,
    },
    RequestDeleteRemoteBranch {
        remote: String,
        branch: String,
    },
    OpenSetUpstreamModal {
        branch: String,
        current_upstream: Option<String>,
    },
    OpenAddWorktreeModal {
        preset_branch: Option<String>,
    },
    OpenWorktreeInSubFlow(PathBuf),
    OpenWorktreeInNewTab(PathBuf),
    OpenWorktreeInExplorer(PathBuf),
    OpenWorktreeInTerminal(PathBuf),
    OpenLockWorktreeModal(PathBuf),
    UnlockWorktree(PathBuf),
    OpenMoveWorktreeModal(PathBuf),
    OpenRecycleWorktreeModal {
        path: PathBuf,
        current_branch: Option<String>,
    },
    OpenFleetWorktreeModal,
    SweepMergedWorktrees,
    OpenRemoveWorktreeModal {
        path: PathBuf,
        branch: Option<String>,
        locked: bool,
    },
    PruneWorktrees,
    RepairWorktrees,
    CompareWithHead(String),
}

fn secondary_btn(ui: &mut Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(
            RichText::new(label)
                .size(11.5)
                .color(theme::of(ui).text_primary),
        )
        .fill(theme::of(ui).bg_sidebar)
        .stroke(Stroke::new(1.0, theme::of(ui).border_strong))
        .corner_radius(CornerRadius::same(theme::RADIUS_SM)),
    )
    .on_hover_cursor(CursorIcon::PointingHand)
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

pub fn branch_matches_filter(branch: &BranchInfo, filter: BranchFilter, query: &str) -> bool {
    let kind_ok = match filter {
        BranchFilter::All => true,
        BranchFilter::Local => branch.kind == BranchKind::Local,
        BranchFilter::Remote => branch.kind == BranchKind::Remote,
    };
    if !kind_ok {
        return false;
    }
    let q = query.trim();
    if q.is_empty() {
        return true;
    }
    contains_ignore_ascii_case(&branch.name, q)
        || contains_ignore_ascii_case(&branch.short_sha, q)
        || contains_ignore_ascii_case(&branch.subject, q)
        || branch
            .upstream
            .as_deref()
            .is_some_and(|u| contains_ignore_ascii_case(u, q))
        || branch
            .worktree_path
            .as_ref()
            .is_some_and(|p| contains_ignore_ascii_case(&p.to_string_lossy(), q))
}

pub fn show_branches_worktrees_panel(
    ui: &mut Ui,
    state: &mut BranchesWorktreesUiState,
    is_uninitialized: bool,
    out: &mut Vec<BranchWorktreeAction>,
) {
    if is_uninitialized {
        empty_state(
            ui,
            "Uninitialized submodule",
            "Run Update (--init) on this submodule before managing its branches or worktrees.",
            None,
        );
        return;
    }

    // In-progress rebase banner
    if state.op_state.rebase_in_progress {
        let banner = Frame::new()
            .fill(theme::of(ui).amber_bg)
            .stroke(Stroke::new(1.0, theme::of(ui).amber_fg))
            .corner_radius(CornerRadius::same(theme::RADIUS_MD))
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    status_dot(ui, theme::of(ui).amber_fg, "Rebase in progress");
                    ui.label(
                        RichText::new("Rebase in progress")
                            .strong()
                            .color(theme::of(ui).amber_fg),
                    );
                    ui.label(
                        RichText::new(
                            "Resolve conflicts in Changes, stage files, then continue or abort.",
                        )
                        .size(12.0)
                        .color(theme::of(ui).text_body),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if danger_button(ui, "Abort Rebase").clicked() {
                            out.push(BranchWorktreeAction::AbortRebase);
                        }
                        if primary_button(ui, "Continue Rebase", true).clicked() {
                            out.push(BranchWorktreeAction::ContinueRebase);
                        }
                    });
                });
            });
        let _ = banner;
        ui.add_space(8.0);
    }

    // Header strip: target + Branches | Worktrees switcher + primary actions
    let branches_lbl = if state.branches.is_empty() {
        "Branches".to_string()
    } else {
        format!("Branches ({})", state.branches.len())
    };
    let worktrees_lbl = if state.worktrees.is_empty() {
        "Worktrees".to_string()
    } else {
        format!("Worktrees ({})", state.worktrees.len())
    };

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.label(
            RichText::new(&state.target_label)
                .strong()
                .monospace()
                .color(theme::of(ui).text_primary),
        );
        if state.loading_branches || state.loading_worktrees {
            ui.spinner();
        }

        ui.add_space(8.0);
        segmented_control(
            ui,
            &mut state.sub_view,
            &[
                (BranchesSubView::Branches, branches_lbl.as_str()),
                (BranchesSubView::Worktrees, worktrees_lbl.as_str()),
            ],
        );
        ui.add_space(6.0);

        match state.sub_view {
            BranchesSubView::Branches => {
                if ghost_button(
                    ui,
                    RichText::new("Refresh")
                        .size(12.0)
                        .color(theme::of(ui).text_secondary),
                )
                .clicked()
                {
                    out.push(BranchWorktreeAction::Refresh);
                }
                if primary_button(ui, "+ New Branch", true).clicked() {
                    out.push(BranchWorktreeAction::OpenCreateBranchModal);
                }
            }
            BranchesSubView::Worktrees => {
                if ghost_button(
                    ui,
                    RichText::new("Repair")
                        .size(12.0)
                        .color(theme::of(ui).text_secondary),
                )
                .on_hover_text("Repair worktree links after manual folder moves")
                .clicked()
                {
                    out.push(BranchWorktreeAction::RepairWorktrees);
                }
                if ghost_button(
                    ui,
                    RichText::new("Prune")
                        .size(12.0)
                        .color(theme::of(ui).text_secondary),
                )
                .on_hover_text("Remove stale administrative records for deleted worktrees")
                .clicked()
                {
                    out.push(BranchWorktreeAction::PruneWorktrees);
                }
                let has_sweepable = state.worktrees.iter().any(|w| {
                    !w.is_main
                        && !w.is_current
                        && !w.locked
                        && matches!(
                            state.worktree_branch_health.get(&normalize_repo_key(&w.path)),
                            Some(
                                WorktreeBranchHealth::MergedIntoDefault
                                    | WorktreeBranchHealth::UpstreamGone
                            )
                        )
                });
                if has_sweepable
                    && ghost_button(
                        ui,
                        RichText::new("Sweep Merged")
                            .size(12.0)
                            .color(theme::of(ui).amber_fg),
                    )
                    .on_hover_text("Remove clean merged/gone linked worktrees (guarded against unpushed submodules)")
                    .clicked()
                {
                    out.push(BranchWorktreeAction::SweepMergedWorktrees);
                }
                if ghost_button(
                    ui,
                    RichText::new("Fleet Worktrees...")
                        .size(12.0)
                        .color(theme::of(ui).cyan_fg),
                )
                .on_hover_text("Batch-create linked worktrees across selected submodules")
                .clicked()
                {
                    out.push(BranchWorktreeAction::OpenFleetWorktreeModal);
                }
                if primary_button(ui, "+ Add Worktree", true).clicked() {
                    out.push(BranchWorktreeAction::OpenAddWorktreeModal {
                        preset_branch: None,
                    });
                }
            }
        }
    });

    ui.add_space(8.0);

    match state.sub_view {
        BranchesSubView::Branches => show_branches_view(ui, state, out),
        BranchesSubView::Worktrees => show_worktrees_view(ui, state, out),
    }
}

fn show_branches_view(
    ui: &mut Ui,
    state: &mut BranchesWorktreesUiState,
    out: &mut Vec<BranchWorktreeAction>,
) {
    let search_id = Id::unique("branches_search_input");
    let search_focused = ui.memory(|m| m.has_focus(search_id));

    ui.horizontal(|ui| {
        Frame::new()
            .fill(theme::of(ui).bg_elevated)
            .stroke(Stroke::new(
                1.0,
                if search_focused {
                    theme::of(ui).accent
                } else {
                    theme::of(ui).border_subtle
                },
            ))
            .corner_radius(CornerRadius::same(theme::RADIUS_SM))
            .inner_margin(Margin::symmetric(8, 3))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    search_icon(
                        ui,
                        if search_focused {
                            theme::of(ui).accent
                        } else {
                            theme::of(ui).text_muted
                        },
                    );
                    let w = (ui.available_width() - 260.0).clamp(160.0, 320.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut state.search)
                            .id(search_id)
                            .frame(Frame::NONE)
                            .align(egui::Align2::LEFT_CENTER)
                            .hint_text(
                                RichText::new("Filter branches, upstream, SHA, or worktree...")
                                    .color(theme::of(ui).text_muted),
                            )
                            .desired_width(w),
                    );
                    if search_focused
                        && !state.search.is_empty()
                        && ui.input(|i| i.key_pressed(Key::Escape))
                    {
                        state.search.clear();
                    }
                    if !state.search.is_empty()
                        && ghost_button(
                            ui,
                            RichText::new("×")
                                .size(13.0)
                                .color(theme::of(ui).text_muted),
                        )
                        .on_hover_text("Clear filter")
                        .clicked()
                    {
                        state.search.clear();
                    }
                });
            });

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            segmented_control(
                ui,
                &mut state.branch_filter,
                &[
                    (BranchFilter::All, "All"),
                    (BranchFilter::Local, "Local"),
                    (BranchFilter::Remote, "Remote"),
                ],
            );
        });
    });

    ui.add_space(8.0);

    let local: Vec<&BranchInfo> = state
        .branches
        .iter()
        .filter(|b| {
            b.kind == BranchKind::Local
                && branch_matches_filter(b, state.branch_filter, &state.search)
        })
        .collect();
    let remote: Vec<&BranchInfo> = state
        .branches
        .iter()
        .filter(|b| {
            b.kind == BranchKind::Remote
                && branch_matches_filter(b, state.branch_filter, &state.search)
        })
        .collect();

    if local.is_empty() && remote.is_empty() && !state.loading_branches {
        empty_state(
            ui,
            "No matching branches",
            if state.search.is_empty() {
                "Create a branch or fetch remotes to see branches here."
            } else {
                "Try a different filter query or switch between Local and Remote."
            },
            None,
        );
        return;
    }

    ScrollArea::vertical()
        .id_salt("branches_list_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if !local.is_empty() {
                ui.horizontal(|ui| {
                    section_header(ui, "LOCAL BRANCHES");
                    pill(
                        ui,
                        &local.len().to_string(),
                        theme::of(ui).bg_elevated,
                        theme::of(ui).text_muted,
                    );
                });
                ui.add_space(6.0);
                for b in local {
                    show_branch_row(ui, b, out);
                    ui.add_space(4.0);
                }
            }

            if !remote.is_empty() {
                if !state.branches.is_empty() {
                    ui.add_space(10.0);
                }
                ui.horizontal(|ui| {
                    section_header(ui, "REMOTE BRANCHES");
                    pill(
                        ui,
                        &remote.len().to_string(),
                        theme::of(ui).bg_elevated,
                        theme::of(ui).text_muted,
                    );
                });
                ui.add_space(6.0);
                for b in remote {
                    show_branch_row(ui, b, out);
                    ui.add_space(4.0);
                }
            }
        });
}

fn show_branch_row(ui: &mut Ui, b: &BranchInfo, out: &mut Vec<BranchWorktreeAction>) {
    let checked_out_elsewhere =
        b.kind == BranchKind::Local && !b.is_current && b.worktree_path.is_some();

    let mut prepared = Frame::new()
        .fill(if b.is_current {
            theme::of(ui).bg_selected
        } else {
            theme::of(ui).bg_elevated
        })
        .stroke(Stroke::new(
            1.0,
            if b.is_current {
                theme::of(ui).accent_border
            } else {
                theme::of(ui).border_subtle
            },
        ))
        .corner_radius(CornerRadius::same(theme::RADIUS_SM))
        .inner_margin(Margin {
            left: 12,
            right: 10,
            top: 8,
            bottom: 8,
        })
        .begin(ui);

    {
        let ui = &mut prepared.content_ui;
        ui.horizontal(|ui| {
            if b.is_current {
                status_dot(ui, theme::of(ui).accent, "Current HEAD branch");
            } else if b.kind == BranchKind::Remote {
                status_dot(ui, theme::of(ui).cyan_fg, "Remote tracking branch");
            } else if checked_out_elsewhere {
                status_dot(
                    ui,
                    theme::of(ui).violet_fg,
                    "Checked out in another worktree",
                );
            } else {
                status_dot(ui, theme::of(ui).text_muted, "Local branch");
            }

            ui.label(
                RichText::new(&b.name)
                    .strong()
                    .monospace()
                    .color(if b.is_current {
                        theme::of(ui).text_primary
                    } else {
                        theme::of(ui).text_body
                    }),
            );

            ui.label(
                RichText::new(&b.short_sha)
                    .size(11.0)
                    .monospace()
                    .color(theme::of(ui).text_muted),
            );

            if b.is_current {
                pill(ui, "HEAD", theme::of(ui).accent_bg, theme::of(ui).accent);
            }

            if let Some(up) = &b.upstream {
                let mut badge = up.clone();
                if b.track.ahead > 0 || b.track.behind > 0 {
                    badge.push_str(&format!("  ↑{} ↓{}", b.track.ahead, b.track.behind));
                }
                if b.track.gone {
                    badge.push_str("  gone");
                }
                let (bg, fg) = if b.track.gone {
                    (theme::of(ui).red_bg, theme::of(ui).red_fg)
                } else if b.track.ahead > 0 || b.track.behind > 0 {
                    (theme::of(ui).amber_bg, theme::of(ui).amber_fg)
                } else {
                    (theme::of(ui).bg_sidebar, theme::of(ui).text_secondary)
                };
                pill(ui, &badge, bg, fg);
            }

            if checked_out_elsewhere && let Some(wt_path) = &b.worktree_path {
                let wt_name = wt_path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "worktree".into());
                Frame::new()
                    .fill(theme::of(ui).violet_bg)
                    .corner_radius(CornerRadius::same(theme::RADIUS_PILL))
                    .inner_margin(Margin::symmetric(7, 2))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(format!("wt: {wt_name}"))
                                .size(11.0)
                                .monospace()
                                .color(theme::of(ui).violet_fg),
                        );
                    })
                    .response
                    .on_hover_text(format!("Checked out in worktree:\n{}", wt_path.display()));
            }

            ui.with_layout(
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| match b.kind {
                    BranchKind::Local => {
                        if !b.is_current
                            && ghost_button(
                                ui,
                                RichText::new("Compare")
                                    .size(11.5)
                                    .color(theme::of(ui).accent),
                            )
                            .on_hover_text("Compare this branch against HEAD")
                            .clicked()
                        {
                            out.push(BranchWorktreeAction::CompareWithHead(b.name.clone()));
                        }

                        if ghost_button(
                            ui,
                            RichText::new("Manage")
                                .size(11.5)
                                .color(theme::of(ui).text_secondary),
                        )
                        .on_hover_text("Rename, merge, or delete branch")
                        .clicked()
                        {
                            out.push(BranchWorktreeAction::OpenManageBranchModal(b.name.clone()));
                        }

                        if b.is_current {
                            if ghost_button(
                                ui,
                                RichText::new("Upstream")
                                    .size(11.5)
                                    .color(theme::of(ui).text_secondary),
                            )
                            .on_hover_text("Set or unset upstream tracking branch")
                            .clicked()
                            {
                                out.push(BranchWorktreeAction::OpenSetUpstreamModal {
                                    branch: b.name.clone(),
                                    current_upstream: b.upstream.clone(),
                                });
                            }
                        } else if let Some(wt_path) = &b.worktree_path {
                            if secondary_btn(ui, "Open Worktree")
                                .on_hover_text(format!(
                                    "Git forbids double-checkout. Open '{}' in SubFlow instead.",
                                    wt_path.display()
                                ))
                                .clicked()
                            {
                                out.push(BranchWorktreeAction::OpenWorktreeInSubFlow(
                                    wt_path.clone(),
                                ));
                            }
                        } else {
                            if ghost_button(
                                ui,
                                RichText::new("+ Worktree")
                                    .size(11.5)
                                    .color(theme::of(ui).cyan_fg),
                            )
                            .on_hover_text(
                                "Create a new linked worktree checked out on this branch",
                            )
                            .clicked()
                            {
                                out.push(BranchWorktreeAction::OpenAddWorktreeModal {
                                    preset_branch: Some(b.name.clone()),
                                });
                            }
                            if ghost_button(
                                ui,
                                RichText::new("Merge")
                                    .size(11.5)
                                    .color(theme::of(ui).text_secondary),
                            )
                            .on_hover_text("Merge this branch into current HEAD")
                            .clicked()
                            {
                                out.push(BranchWorktreeAction::MergeBranch(b.name.clone()));
                            }
                            if ghost_button(
                                ui,
                                RichText::new("Rebase")
                                    .size(11.5)
                                    .color(theme::of(ui).text_secondary),
                            )
                            .on_hover_text("Rebase current HEAD onto this branch")
                            .clicked()
                            {
                                out.push(BranchWorktreeAction::RebaseOnto(b.name.clone()));
                            }
                            if secondary_btn(ui, "Checkout").clicked() {
                                out.push(BranchWorktreeAction::CheckoutLocalBranch(b.name.clone()));
                            }
                        }
                    }
                    BranchKind::Remote => {
                        if ghost_button(
                            ui,
                            RichText::new("Compare")
                                .size(11.5)
                                .color(theme::of(ui).accent),
                        )
                        .on_hover_text("Compare this remote branch against HEAD")
                        .clicked()
                        {
                            out.push(BranchWorktreeAction::CompareWithHead(b.name.clone()));
                        }
                        if let Some(rem) = &b.remote_name {
                            let bare_branch = default_local_name_for_remote(&b.name);
                            if ghost_button(
                                ui,
                                RichText::new("Delete Remote")
                                    .size(11.5)
                                    .color(theme::of(ui).red_fg),
                            )
                            .on_hover_text(format!("Delete '{bare_branch}' on remote '{rem}'"))
                            .clicked()
                            {
                                out.push(BranchWorktreeAction::RequestDeleteRemoteBranch {
                                    remote: rem.clone(),
                                    branch: bare_branch,
                                });
                            }
                        }
                        if secondary_btn(ui, "Checkout & Track")
                            .on_hover_text("Create a local tracking branch for this remote ref")
                            .clicked()
                        {
                            out.push(BranchWorktreeAction::CheckoutRemoteBranch {
                                remote_ref: b.name.clone(),
                                default_local_name: default_local_name_for_remote(&b.name),
                            });
                        }
                    }
                },
            );
        });

        ui.add_space(3.0);
        ui.horizontal(|ui| {
            ui.add_space(16.0);
            ui.label(
                RichText::new(&b.relative_date)
                    .size(11.0)
                    .color(theme::of(ui).text_muted),
            );
            if !b.subject.is_empty() {
                ui.label(
                    RichText::new("·")
                        .size(11.0)
                        .color(theme::of(ui).text_muted),
                );
                ui.add(
                    egui::Label::new(
                        RichText::new(&b.subject)
                            .size(11.5)
                            .color(theme::of(ui).text_secondary),
                    )
                    .truncate(),
                )
                .on_hover_text(&b.subject);
            }
        });
    }

    let rect = prepared.frame.widget_rect(prepared.content_ui.min_rect());
    if !b.is_current && ui.rect_contains_pointer(rect) {
        prepared.frame.fill = theme::of(ui).bg_hover;
        prepared.frame.stroke = Stroke::new(1.0, theme::of(ui).border_strong);
    }
    let resp = prepared.end(ui);

    if b.is_current {
        let bar = Rect::from_min_size(
            egui::pos2(resp.rect.min.x + 1.0, resp.rect.min.y + 4.0),
            vec2(2.5, (resp.rect.height() - 8.0).max(4.0)),
        );
        ui.painter()
            .rect_filled(bar, CornerRadius::same(1), theme::of(ui).accent);
    }
}

fn show_worktrees_view(
    ui: &mut Ui,
    state: &BranchesWorktreesUiState,
    out: &mut Vec<BranchWorktreeAction>,
) {
    if state.worktrees.is_empty() && !state.loading_worktrees {
        empty_state(
            ui,
            "No worktrees discovered",
            "Create a linked worktree to work on multiple branches simultaneously without stashing.",
            None,
        );
        return;
    }

    ScrollArea::vertical()
        .id_salt("worktrees_list_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for wt in &state.worktrees {
                let accent_col = if wt.prunable {
                    theme::of(ui).amber_fg
                } else if wt.is_current {
                    theme::of(ui).accent
                } else if wt.locked {
                    theme::of(ui).violet_fg
                } else {
                    theme::of(ui).border_strong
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
                    // Row 1: folder name + semantic pills + short SHA
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(wt.folder_name())
                                .size(13.5)
                                .strong()
                                .color(theme::of(ui).text_primary),
                        );

                        if wt.is_current {
                            pill(ui, "Current", theme::of(ui).accent_bg, theme::of(ui).accent);
                        }
                        if wt.is_main {
                            pill(ui, "Main", theme::of(ui).bg_sidebar, theme::of(ui).text_secondary);
                        } else {
                            pill(ui, "Linked", theme::of(ui).cyan_bg, theme::of(ui).cyan_fg);
                        }
                        if let Some(br) = &wt.branch {
                            pill(ui, br, theme::of(ui).green_bg, theme::of(ui).green_fg);
                        } else if wt.is_detached {
                            pill(ui, "Detached HEAD", theme::of(ui).amber_bg, theme::of(ui).amber_fg);
                        } else if wt.is_bare {
                            pill(ui, "Bare", theme::of(ui).bg_sidebar, theme::of(ui).text_muted);
                        }
                        if wt.locked {
                            let tip = wt
                                .lock_reason
                                .as_deref()
                                .unwrap_or("Locked against pruning/removal");
                            Frame::new()
                                .fill(theme::of(ui).violet_bg)
                                .corner_radius(CornerRadius::same(theme::RADIUS_PILL))
                                .inner_margin(Margin::symmetric(7, 2))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new("Locked")
                                            .size(11.0)
                                            .color(theme::of(ui).violet_fg),
                                    );
                                })
                                .response
                                .on_hover_text(tip);
                        }
                        if wt.prunable {
                            let tip = wt
                                .prunable_reason
                                .as_deref()
                                .unwrap_or("Directory missing on disk — run Prune");
                            Frame::new()
                                .fill(theme::of(ui).amber_bg)
                                .corner_radius(CornerRadius::same(theme::RADIUS_PILL))
                                .inner_margin(Margin::symmetric(7, 2))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new("Prunable")
                                            .size(11.0)
                                            .color(theme::of(ui).amber_fg),
                                    );
                                })
                                .response
                                .on_hover_text(tip);
                        }

                        // Live worktree status, disk, branch-health & unpushed-submodule safety badges
                        let wt_key = normalize_repo_key(&wt.path);
                        if let Some(badge) = state.worktree_badges.get(&wt_key) {
                            if badge.dirty_count > 0 {
                                pill(
                                    ui,
                                    &format!("● {}", badge.dirty_count),
                                    theme::of(ui).amber_bg,
                                    theme::of(ui).amber_fg,
                                );
                            }
                            if badge.ahead > 0 || badge.behind > 0 {
                                pill(
                                    ui,
                                    &format!("↑{} ↓{}", badge.ahead, badge.behind),
                                    theme::of(ui).bg_sidebar,
                                    theme::of(ui).text_secondary,
                                );
                            }
                            if badge.drifted_submodules > 0 {
                                pill(
                                    ui,
                                    &format!("↕ {} sub", badge.drifted_submodules),
                                    theme::of(ui).violet_bg,
                                    theme::of(ui).violet_fg,
                                );
                            }
                        }
                        if let Some(disk) = state.worktree_disk.get(&wt_key)
                            && disk.total_bytes > 0
                        {
                            let mb = disk.total_bytes as f64 / (1024.0 * 1024.0);
                            let lbl = if mb >= 1024.0 {
                                format!("{:.1} GB", mb / 1024.0)
                            } else if mb >= 1.0 {
                                format!("{mb:.0} MB")
                            } else {
                                format!("{} KB", (disk.total_bytes / 1024).max(1))
                            };
                            let tip = if disk.heavy_dirs.is_empty() {
                                format!("Estimated disk footprint: {lbl}")
                            } else {
                                let top = disk
                                    .heavy_dirs
                                    .iter()
                                    .map(|(n, b)| format!("{n}: {:.1} MB", *b as f64 / (1024.0 * 1024.0)))
                                    .collect::<Vec<_>>()
                                    .join("\n");
                                format!("Top folders:\n{top}")
                            };
                            Frame::new()
                                .fill(theme::of(ui).bg_sidebar)
                                .corner_radius(CornerRadius::same(theme::RADIUS_PILL))
                                .inner_margin(Margin::symmetric(7, 2))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(lbl)
                                            .size(10.5)
                                            .monospace()
                                            .color(theme::of(ui).text_muted),
                                    );
                                })
                                .response
                                .on_hover_text(tip);
                        }
                        if let Some(health) = state.worktree_branch_health.get(&wt_key) {
                            match health {
                                WorktreeBranchHealth::MergedIntoDefault => {
                                    pill(ui, "Merged", theme::of(ui).green_bg, theme::of(ui).green_fg);
                                }
                                WorktreeBranchHealth::UpstreamGone => {
                                    pill(ui, "Upstream Gone", theme::of(ui).amber_bg, theme::of(ui).amber_fg);
                                }
                                WorktreeBranchHealth::Active => {}
                            }
                        }
                        if let Some(safety) = state.worktree_safety.get(&wt_key)
                            && safety.total_unpushed_commits > 0
                        {
                            pill(
                                ui,
                                &format!("⚠ {} unpushed sub", safety.total_unpushed_commits),
                                theme::of(ui).red_bg,
                                theme::of(ui).red_fg,
                            );
                        }

                        if !wt.head_sha.is_empty() {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        RichText::new(crate::git::short_sha(&wt.head_sha))
                                            .size(11.5)
                                            .monospace()
                                            .color(theme::of(ui).text_muted),
                                    )
                                    .on_hover_text(&wt.head_sha);
                                },
                            );
                        }
                    });

                    // Row 2: copyable full path
                    ui.add_space(4.0);
                    let path_str = wt.path.display().to_string();
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&path_str)
                                    .size(11.5)
                                    .monospace()
                                    .color(theme::of(ui).text_muted),
                            )
                            .truncate(),
                        )
                        .on_hover_text(&path_str);
                        if copy_icon_button(ui, "Copy worktree path").clicked() {
                            ui.ctx().copy_text(path_str);
                        }
                    });

                    if let Some(reason) = &wt.lock_reason {
                        ui.add_space(3.0);
                        ui.label(
                            RichText::new(format!("Lock reason: {reason}"))
                                .size(11.5)
                                .color(theme::of(ui).violet_fg),
                        );
                    }

                    ui.add_space(8.0);
                    hairline(ui);
                    ui.add_space(6.0);

                    // Row 3: action strip
                    ui.horizontal_wrapped(|ui| {
                        if !wt.is_current && !wt.prunable && !wt.is_bare {
                            if primary_button(ui, "Open in SubFlow", true).clicked() {
                                out.push(BranchWorktreeAction::OpenWorktreeInSubFlow(wt.path.clone()));
                            }
                            if secondary_btn(ui, "Open in New Tab").clicked() {
                                out.push(BranchWorktreeAction::OpenWorktreeInNewTab(wt.path.clone()));
                            }
                        }

                        if !wt.prunable {
                            if ghost_button(
                                ui,
                                RichText::new("Explorer")
                                    .size(11.5)
                                    .color(theme::of(ui).text_secondary),
                            )
                            .clicked()
                            {
                                out.push(BranchWorktreeAction::OpenWorktreeInExplorer(
                                    wt.path.clone(),
                                ));
                            }
                            if ghost_button(
                                ui,
                                RichText::new("Terminal")
                                    .size(11.5)
                                    .color(theme::of(ui).text_secondary),
                            )
                            .clicked()
                            {
                                out.push(BranchWorktreeAction::OpenWorktreeInTerminal(
                                    wt.path.clone(),
                                ));
                            }
                        }

                        if !wt.is_main {
                            if wt.locked {
                                if ghost_button(
                                    ui,
                                    RichText::new("Unlock")
                                        .size(11.5)
                                        .color(theme::of(ui).violet_fg),
                                )
                                .clicked()
                                {
                                    out.push(BranchWorktreeAction::UnlockWorktree(wt.path.clone()));
                                }
                            } else if !wt.prunable
                                && ghost_button(
                                    ui,
                                    RichText::new("Lock")
                                        .size(11.5)
                                        .color(theme::of(ui).text_secondary),
                                )
                                .clicked()
                            {
                                out.push(BranchWorktreeAction::OpenLockWorktreeModal(
                                    wt.path.clone(),
                                ));
                            }

                            if !wt.prunable
                                && !wt.is_current
                                && !wt.locked
                                && ghost_button(
                                    ui,
                                    RichText::new("Recycle...")
                                        .size(11.5)
                                        .color(theme::of(ui).cyan_fg),
                                )
                                .on_hover_text("Switch clean worktree to a fresh branch while preserving build caches")
                                .clicked()
                            {
                                out.push(BranchWorktreeAction::OpenRecycleWorktreeModal {
                                    path: wt.path.clone(),
                                    current_branch: wt.branch.clone(),
                                });
                            }

                            if !wt.prunable
                                && !wt.is_current
                                && ghost_button(
                                    ui,
                                    RichText::new("Move...")
                                        .size(11.5)
                                        .color(theme::of(ui).text_secondary),
                                )
                                .clicked()
                            {
                                out.push(BranchWorktreeAction::OpenMoveWorktreeModal(
                                    wt.path.clone(),
                                ));
                            }

                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let can_remove = !wt.is_current;
                                    let resp = ui.add_enabled(
                                        can_remove,
                                        egui::Button::new(
                                            RichText::new("Remove...").size(11.5).color(
                                                if can_remove {
                                                    theme::of(ui).red_fg
                                                } else {
                                                    theme::of(ui).text_muted
                                                },
                                            ),
                                        )
                                        .fill(Color32::TRANSPARENT)
                                        .stroke(Stroke::NONE)
                                        .corner_radius(CornerRadius::same(theme::RADIUS_SM)),
                                    );
                                    let resp = if can_remove {
                                        resp.on_hover_cursor(CursorIcon::PointingHand)
                                            .on_hover_text("Remove this linked worktree")
                                    } else {
                                        resp.on_disabled_hover_text(
                                            "Switch to another worktree before removing the active worktree",
                                        )
                                    };
                                    if resp.clicked() {
                                        out.push(BranchWorktreeAction::OpenRemoveWorktreeModal {
                                            path: wt.path.clone(),
                                            branch: wt.branch.clone(),
                                            locked: wt.locked,
                                        });
                                    }
                                },
                            );
                        }
                    });
                }

                let rect = prepared.frame.widget_rect(prepared.content_ui.min_rect());
                if ui.rect_contains_pointer(rect) {
                    prepared.frame.stroke = Stroke::new(1.0, theme::of(ui).border_strong);
                }
                let resp = prepared.end(ui);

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
    use crate::git::branch::TrackStatus;

    fn sample_branch(name: &str, kind: BranchKind, subject: &str) -> BranchInfo {
        BranchInfo {
            name: name.into(),
            full_ref: if kind == BranchKind::Local {
                format!("refs/heads/{name}")
            } else {
                format!("refs/remotes/{name}")
            },
            kind,
            remote_name: if kind == BranchKind::Remote {
                Some("origin".into())
            } else {
                None
            },
            is_current: name == "main",
            short_sha: "abc1234".into(),
            upstream: Some("origin/main".into()),
            track: TrackStatus::default(),
            worktree_path: None,
            relative_date: "1 hour ago".into(),
            subject: subject.into(),
        }
    }

    #[test]
    fn test_branch_matches_filter_local_remote_and_query() {
        let local = sample_branch("feature/worktrees", BranchKind::Local, "Add worktree UI");
        let remote = sample_branch("origin/release-v2", BranchKind::Remote, "Cut v2");

        assert!(branch_matches_filter(&local, BranchFilter::All, ""));
        assert!(branch_matches_filter(
            &local,
            BranchFilter::Local,
            "worktree"
        ));
        assert!(!branch_matches_filter(&local, BranchFilter::Remote, ""));
        assert!(branch_matches_filter(&remote, BranchFilter::Remote, "v2"));
        assert!(!branch_matches_filter(&remote, BranchFilter::Local, "v2"));
        assert!(!branch_matches_filter(
            &local,
            BranchFilter::All,
            "nonexistent"
        ));
    }
}
