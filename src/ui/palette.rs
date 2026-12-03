use crate::config::{AppConfig, ShortcutAction, ThemeMode};
use crate::git::RepoSnapshot;
use crate::git::fleet::FleetQuickOp;
use crate::git::repo_ops::PullStrategy;
use crate::git::worktree::WorktreeInfo;
use crate::ui::export::ExportFormat;
use crate::ui::{
    FocusTarget, UiAction, WorkspaceTab, ghost_button, hairline, kbd_badge, modal_frame, pill,
    search_icon, theme,
};
use egui::{
    Color32, Context, CornerRadius, CursorIcon, Frame, Id, Key, Margin, Modal, Rect, RichText,
    ScrollArea, Sense, vec2,
};

#[derive(Debug, Default)]
struct PaletteCache {
    valid: bool,
    query: String,
    snapshot_key: u64,
    matched: Vec<PaletteItem>,
    total_matched: usize,
}

#[derive(Debug, Default)]
pub struct CommandPaletteState {
    pub open: bool,
    pub query: String,
    pub selected_idx: usize,
    pub just_opened: bool,
    cache: PaletteCache,
}

impl CommandPaletteState {
    pub fn open_fresh(&mut self) {
        self.open = true;
        self.query.clear();
        self.selected_idx = 0;
        self.just_opened = true;
        self.cache.valid = false;
    }

    fn ensure_cache(
        &mut self,
        snapshot: Option<&RepoSnapshot>,
        worktrees: &[WorktreeInfo],
        config: &AppConfig,
        snapshot_key: u64,
    ) {
        if self.cache.valid
            && self.cache.snapshot_key == snapshot_key
            && self.cache.query == self.query
        {
            return;
        }

        let items = build_palette_items(snapshot, worktrees, config);
        let mut scored: Vec<(i32, PaletteItem)> = items
            .into_iter()
            .filter_map(|item| {
                let text = format!("{} {} {}", item.category, item.title, item.subtitle);
                fuzzy_score(&text, &self.query).map(|score| (score, item))
            })
            .collect();
        scored.sort_by_key(|a| std::cmp::Reverse(a.0));
        self.cache.total_matched = scored.len();
        scored.truncate(30);
        self.cache.matched = scored.into_iter().map(|(_, item)| item).collect();
        self.cache.query.clear();
        self.cache.query.push_str(&self.query);
        self.cache.snapshot_key = snapshot_key;
        self.cache.valid = true;
    }
}

#[derive(Debug)]
struct PaletteItem {
    category: &'static str,
    title: String,
    subtitle: String,
    shortcut: Option<String>,
    action: UiAction,
}

fn compute_palette_snapshot_key(
    snapshot: Option<&RepoSnapshot>,
    worktrees: &[WorktreeInfo],
    config: &AppConfig,
) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    let mut hasher = DefaultHasher::new();
    snapshot.is_some().hash(&mut hasher);
    if let Some(snap) = snapshot {
        snap.root_path.hash(&mut hasher);
        snap.repo_name.hash(&mut hasher);
        snap.head_sha.hash(&mut hasher);
        snap.branch.display().hash(&mut hasher);
        snap.flat_submodules.len().hash(&mut hasher);
        for node in &snap.flat_submodules {
            node.id.hash(&mut hasher);
            node.branch.display().hash(&mut hasher);
            node.state.label().hash(&mut hasher);
        }
    }
    worktrees.len().hash(&mut hasher);
    for wt in worktrees {
        wt.path.hash(&mut hasher);
        wt.branch.hash(&mut hasher);
        wt.is_current.hash(&mut hasher);
        wt.prunable.hash(&mut hasher);
        wt.is_bare.hash(&mut hasher);
    }
    config.diff_syntax_highlighting.hash(&mut hasher);
    config.workflows.len().hash(&mut hasher);
    for wf in &config.workflows {
        wf.id.hash(&mut hasher);
        wf.name.hash(&mut hasher);
        wf.description.hash(&mut hasher);
        wf.steps.len().hash(&mut hasher);
    }
    config.presets.len().hash(&mut hasher);
    for p in &config.presets {
        p.id.hash(&mut hasher);
        p.name.hash(&mut hasher);
        p.command.hash(&mut hasher);
    }
    config.recent_repos.len().hash(&mut hasher);
    for r in &config.recent_repos {
        r.hash(&mut hasher);
    }
    for act in [
        ShortcutAction::OpenRepo,
        ShortcutAction::NewTab,
        ShortcutAction::NextTab,
        ShortcutAction::Settings,
        ShortcutAction::ZoomReset,
        ShortcutAction::Refresh,
        ShortcutAction::TabHealth,
        ShortcutAction::TabHistory,
        ShortcutAction::TabSync,
        ShortcutAction::TabBranches,
        ShortcutAction::TabSearch,
    ] {
        config.keybindings.get(&act).hash(&mut hasher);
    }
    hasher.finish()
}

fn shortcut_for(config: &AppConfig, action: ShortcutAction) -> Option<String> {
    config.keybindings.get(&action).map(|c| c.display())
}

fn fuzzy_score(haystack: &str, query: &str) -> Option<i32> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Some(100);
    }
    let h = haystack.to_lowercase();
    if let Some(pos) = h.find(&q) {
        return Some(1000 - (pos as i32));
    }
    // Subsequence match
    let mut hi = h.chars();
    let mut matched = 0;
    for qc in q.chars() {
        if hi.any(|hc| hc == qc) {
            matched += 1;
        } else {
            return None;
        }
    }
    Some(200 + matched)
}

fn build_palette_items(
    snapshot: Option<&RepoSnapshot>,
    worktrees: &[WorktreeInfo],
    config: &AppConfig,
) -> Vec<PaletteItem> {
    let mut items: Vec<PaletteItem> = Vec::new();

    // Always-available global actions (visible on Welcome screen too)
    items.extend([
        PaletteItem {
            category: "Action",
            title: "Clone Repository (with Submodules)...".into(),
            subtitle: "git clone --recurse-submodules with live progress".into(),
            shortcut: None,
            action: UiAction::OpenCloneModal,
        },
        PaletteItem {
            category: "Action",
            title: "Initialize New Repository...".into(),
            subtitle: "Create a new Git repository with optional initial commit".into(),
            shortcut: None,
            action: UiAction::OpenInitRepoModal,
        },
        PaletteItem {
            category: "Action",
            title: "Open Repository Folder...".into(),
            subtitle: "Switch to another Git repository".into(),
            shortcut: shortcut_for(config, ShortcutAction::OpenRepo),
            action: UiAction::OpenFolderDialog,
        },
        PaletteItem {
            category: "Action",
            title: "New Workspace Tab".into(),
            subtitle: "Open a new independent repository/worktree tab".into(),
            shortcut: shortcut_for(config, ShortcutAction::NewTab),
            action: UiAction::NewWorkspaceTab,
        },
        PaletteItem {
            category: "Action",
            title: "Next Workspace Tab".into(),
            subtitle: "Cycle to the next open repository tab".into(),
            shortcut: shortcut_for(config, ShortcutAction::NextTab),
            action: UiAction::NextWorkspaceTab,
        },
        PaletteItem {
            category: "Action",
            title: "Open Settings...".into(),
            subtitle: "Theme, UI zoom, external editor, commit templates & worktrees".into(),
            shortcut: shortcut_for(config, ShortcutAction::Settings),
            action: UiAction::OpenSettingsModal,
        },
        PaletteItem {
            category: "Action",
            title: "Theme: Obsidian Dark".into(),
            subtitle: "Switch appearance to Obsidian Dark".into(),
            shortcut: None,
            action: UiAction::SetThemeMode(ThemeMode::ObsidianDark),
        },
        PaletteItem {
            category: "Action",
            title: "Theme: Crisp Light".into(),
            subtitle: "Switch appearance to Crisp Light".into(),
            shortcut: None,
            action: UiAction::SetThemeMode(ThemeMode::CrispLight),
        },
        PaletteItem {
            category: "Action",
            title: "Theme: High Contrast".into(),
            subtitle: "Switch appearance to High Contrast Dark".into(),
            shortcut: None,
            action: UiAction::SetThemeMode(ThemeMode::HighContrast),
        },
        PaletteItem {
            category: "Action",
            title: "Reset UI Zoom (100%)".into(),
            subtitle: "Restore default 100% interface scale".into(),
            shortcut: shortcut_for(config, ShortcutAction::ZoomReset),
            action: UiAction::ResetZoom,
        },
    ]);

    // Repo-dependent items (only shown when a repository is open)
    if let Some(snap) = snapshot {
        items.push(PaletteItem {
            category: "Action",
            title: "Refresh Repository".into(),
            subtitle: "Rescan submodule tree, status, and gitlinks".into(),
            shortcut: shortcut_for(config, ShortcutAction::Refresh),
            action: UiAction::RefreshRepo,
        });
        items.push(PaletteItem {
            category: "Action",
            title: if config.diff_syntax_highlighting {
                "Disable Diff Syntax Highlighting".into()
            } else {
                "Enable Diff Syntax Highlighting".into()
            },
            subtitle:
                "Toggle zero-dependency pure-Rust syntax highlighting across all diff viewers"
                    .into(),
            shortcut: None,
            action: UiAction::SetDiffSyntaxHighlighting(!config.diff_syntax_highlighting),
        });
        items.push(PaletteItem {
            category: "Action",
            title: "Open Conventional Commit Composer...".into(),
            subtitle: "Compose typed, scoped, linted Conventional Commit with trailers".into(),
            shortcut: None,
            action: UiAction::OpenCommitComposer,
        });
        items.push(PaletteItem {
            category: "Repo",
            title: "Interactive Rebase from Root (--root)...".into(),
            subtitle: "Reorder, squash, fixup, reword, or drop commits from repository root".into(),
            shortcut: None,
            action: UiAction::OpenInteractiveRebase { base_ref: None },
        });
        items.push(PaletteItem {
            category: "Repo",
            title: "Start Git Bisect on Focused Repo (History)".into(),
            subtitle: "Open Commit History to pick bad & good commits and start visual git bisect"
                .into(),
            shortcut: None,
            action: UiAction::SwitchTab(WorkspaceTab::History),
        });
        items.push(PaletteItem {
            category: "Repo",
            title: "Reset Active Git Bisect".into(),
            subtitle: "End an active git bisect session and restore HEAD".into(),
            shortcut: None,
            action: UiAction::ResetBisect,
        });
        items.push(PaletteItem {
            category: "Repo",
            title: "Apply .patch File (--3way)...".into(),
            subtitle: "Apply a unified patch file to the working tree".into(),
            shortcut: None,
            action: UiAction::ApplyPatchFile { use_am: false },
        });
        items.push(PaletteItem {
            category: "Repo",
            title: "Apply Mailbox Patch (git am --3way)...".into(),
            subtitle: "Apply format-patch series as commits".into(),
            shortcut: None,
            action: UiAction::ApplyPatchFile { use_am: true },
        });
        items.push(PaletteItem {
            category: "Repo",
            title: "Inspect & Fetch Git Bundle (.bundle)...".into(),
            subtitle: "Verify and fetch offline bundle heads into the focused repository".into(),
            shortcut: None,
            action: UiAction::InspectAndFetchBundle,
        });

        // 1. Multi-step Workflows
        for wf in &config.workflows {
            items.push(PaletteItem {
                category: "Workflow",
                title: wf.name.clone(),
                subtitle: format!("{} step(s) — {}", wf.steps.len(), wf.description),
                shortcut: None,
                action: UiAction::RunWorkflow {
                    pipeline: wf.clone(),
                    dry_run: false,
                },
            });
        }

        // 2. Presets
        for p in &config.presets {
            items.push(PaletteItem {
                category: "Preset",
                title: p.name.clone(),
                subtitle: p.command.clone(),
                shortcut: None,
                action: UiAction::ApplyPreset(p.clone()),
            });
        }

        // 3. Fleet Operations
        items.push(PaletteItem {
            category: "Fleet",
            title: "Branch Across Fleet (Create / Switch / Delete)...".into(),
            subtitle: "Coordinated branch management across selected submodules".into(),
            shortcut: None,
            action: UiAction::OpenFleetBranchModal,
        });
        for op in [
            FleetQuickOp::FetchAll,
            FleetQuickOp::PullFastForward,
            FleetQuickOp::PushAll,
            FleetQuickOp::StashPush,
            FleetQuickOp::StashPop,
            FleetQuickOp::ReattachDetached,
        ] {
            items.push(PaletteItem {
                category: "Fleet",
                title: op.label().into(),
                subtitle: "Run across selected/visible submodules".into(),
                shortcut: None,
                action: UiAction::RunFleetQuickOp(op),
            });
        }

        // 4. Submodules (Jump to)
        items.push(PaletteItem {
            category: "Repo",
            title: format!("{} (root)", snap.repo_name),
            subtitle: snap.branch.display().into(),
            shortcut: None,
            action: UiAction::Focus(FocusTarget::Root),
        });
        for node in &snap.flat_submodules {
            items.push(PaletteItem {
                category: "Submodule",
                title: node.id.clone(),
                subtitle: format!("{} · {}", node.branch.display(), node.state.label()),
                shortcut: None,
                action: UiAction::Focus(FocusTarget::Submodule(node.id.clone())),
            });
        }

        // 5. Views & Repo Actions
        items.extend([
            PaletteItem {
                category: "View",
                title: "Focused: Open Stashes".into(),
                subtitle: "Save, preview, apply, pop, or drop stashes".into(),
                shortcut: None,
                action: UiAction::OpenStashesView,
            },
            PaletteItem {
                category: "Repo",
                title: "Focused: Fetch All (--prune)".into(),
                subtitle: "Fetch remotes for currently focused repo or submodule".into(),
                shortcut: None,
                action: UiAction::FocusedFetch,
            },
            PaletteItem {
                category: "Repo",
                title: "Focused: Pull (--ff-only)".into(),
                subtitle: "Fast-forward pull for focused repo or submodule".into(),
                shortcut: None,
                action: UiAction::FocusedPull(PullStrategy::FastForwardOnly),
            },
            PaletteItem {
                category: "Repo",
                title: "Focused: Push".into(),
                subtitle: "Push focused repo (auto-sets upstream if missing)".into(),
                shortcut: None,
                action: UiAction::FocusedPush {
                    force_with_lease: false,
                },
            },
            PaletteItem {
                category: "Repo",
                title: "Focused: New Branch...".into(),
                subtitle: "Create a new branch in focused repo or submodule".into(),
                shortcut: None,
                action: UiAction::OpenCreateBranchModal,
            },
            PaletteItem {
                category: "Repo",
                title: "Focused: Create Tag...".into(),
                subtitle: "Create lightweight or annotated Git tag".into(),
                shortcut: None,
                action: UiAction::OpenCreateTagModal,
            },
            PaletteItem {
                category: "Repo",
                title: "Focused: Add Remote...".into(),
                subtitle: "Add a Git remote to the focused repository".into(),
                shortcut: None,
                action: UiAction::OpenRemoteModal(None),
            },
            PaletteItem {
                category: "View",
                title: "Open Health Audit".into(),
                subtitle: "Detect unpushed commits, URL mismatches, detached HEADs".into(),
                shortcut: shortcut_for(config, ShortcutAction::TabHealth),
                action: UiAction::SwitchTab(WorkspaceTab::Health),
            },
            PaletteItem {
                category: "View",
                title: "Open Commit History".into(),
                subtitle: "Inspect recent commits & diffs for focused repo".into(),
                shortcut: shortcut_for(config, ShortcutAction::TabHistory),
                action: UiAction::SwitchTab(WorkspaceTab::History),
            },
            PaletteItem {
                category: "View",
                title: "Open Parent Pointer Sync".into(),
                subtitle: "Stage and commit updated submodule gitlinks".into(),
                shortcut: shortcut_for(config, ShortcutAction::TabSync),
                action: UiAction::SwitchTab(WorkspaceTab::PointerSync),
            },
            PaletteItem {
                category: "View",
                title: "Open Branches & Worktrees".into(),
                subtitle: "Manage local/remote branches, rebases, and linked Git worktrees".into(),
                shortcut: shortcut_for(config, ShortcutAction::TabBranches),
                action: UiAction::SwitchTab(WorkspaceTab::Branches),
            },
            PaletteItem {
                category: "View",
                title: "Open Fleet Code Search".into(),
                subtitle: "Parallel git grep across root and all initialized submodules".into(),
                shortcut: shortcut_for(config, ShortcutAction::TabSearch),
                action: UiAction::SwitchTab(WorkspaceTab::Search),
            },
            PaletteItem {
                category: "View",
                title: "Focused: Open Merge/Rebase Conflicts".into(),
                subtitle: "Resolve 3-way text, delete/modify, and submodule pointer conflicts"
                    .into(),
                shortcut: None,
                action: UiAction::OpenConflictsView,
            },
            PaletteItem {
                category: "View",
                title: "Focused: Open Reflog Time-Machine".into(),
                subtitle: "Recover lost commits or undo hard resets using immutable SHAs".into(),
                shortcut: None,
                action: UiAction::OpenReflogView,
            },
            PaletteItem {
                category: "View",
                title: "Open Submodule Release Matrix".into(),
                subtitle: "Inspect tags, branches, ahead/behind, and bulk tag or pin fleet".into(),
                shortcut: None,
                action: UiAction::OpenPointerReleaseMatrix,
            },
            PaletteItem {
                category: "View",
                title: "Compare Submodule Pointers Between Refs".into(),
                subtitle: "Inspect gitlink diffs and commits between two commits or tags".into(),
                shortcut: None,
                action: UiAction::OpenPointerCompareView,
            },
            PaletteItem {
                category: "View",
                title: "Open Submodule Topology & Diamond Skew Graph".into(),
                subtitle: "Visual DAG of nested submodules with 1-click diamond alignment".into(),
                shortcut: None,
                action: UiAction::OpenTopologyView,
            },
            PaletteItem {
                category: "View",
                title: "Open Fleet Snapshots (Freeze / Diff / Restore)".into(),
                subtitle: "Capture and restore immutable root + submodule commit checkpoints"
                    .into(),
                shortcut: None,
                action: UiAction::OpenSnapshotsView,
            },
            PaletteItem {
                category: "Export",
                title: "Export Health Audit Report (Markdown)...".into(),
                subtitle: "Save current Health Audit findings as Markdown".into(),
                shortcut: None,
                action: UiAction::ExportHealthReport(ExportFormat::Markdown),
            },
            PaletteItem {
                category: "Export",
                title: "Export Health Audit Report (JSON)...".into(),
                subtitle: "Save current Health Audit findings as structured JSON".into(),
                shortcut: None,
                action: UiAction::ExportHealthReport(ExportFormat::Json),
            },
            PaletteItem {
                category: "Export",
                title: "Export Foreach / Pipeline Run (Markdown)...".into(),
                subtitle: "Save active run summary and logs as Markdown".into(),
                shortcut: None,
                action: UiAction::ExportRunReport(ExportFormat::Markdown),
            },
            PaletteItem {
                category: "Export",
                title: "Export Foreach / Pipeline Run (JSON)...".into(),
                subtitle: "Save active run summary and logs as structured JSON".into(),
                shortcut: None,
                action: UiAction::ExportRunReport(ExportFormat::Json),
            },
            PaletteItem {
                category: "Export",
                title: "Export Pointer Changelog (Markdown)...".into(),
                subtitle: "Save submodule pointer drift & ref comparison changelog".into(),
                shortcut: None,
                action: UiAction::ExportPointerChangelog,
            },
            PaletteItem {
                category: "Worktree",
                title: "Add Git Worktree...".into(),
                subtitle: "Create a linked worktree with optional recursive submodule init".into(),
                shortcut: None,
                action: UiAction::OpenAddWorktreeModal,
            },
            PaletteItem {
                category: "Worktree",
                title: "Fleet Batch Worktrees...".into(),
                subtitle: "Create linked worktrees across selected submodules in parallel".into(),
                shortcut: None,
                action: UiAction::OpenFleetWorktreeModal,
            },
            PaletteItem {
                category: "Worktree",
                title: "Prune Stale Worktrees".into(),
                subtitle: "git worktree prune (clean up missing worktree records)".into(),
                shortcut: None,
                action: UiAction::PruneWorktrees,
            },
            PaletteItem {
                category: "Action",
                title: "Add Submodule...".into(),
                subtitle: "Register a new Git submodule in this repository".into(),
                shortcut: None,
                action: UiAction::OpenAddSubmoduleModal,
            },
            PaletteItem {
                category: "Action",
                title: "Update All Submodules (--init --recursive)".into(),
                subtitle: "Initialize and update all nested submodules".into(),
                shortcut: None,
                action: UiAction::UpdateAllRecursive { remote: false },
            },
            PaletteItem {
                category: "Action",
                title: "Update All Shallow (--depth 1)".into(),
                subtitle: "Shallow initialize/update submodules to save bandwidth".into(),
                shortcut: None,
                action: UiAction::UpdateAllShallowRecursive,
            },
            PaletteItem {
                category: "Action",
                title: "Sync Submodule URLs".into(),
                subtitle: "git submodule sync --recursive".into(),
                shortcut: None,
                action: UiAction::SyncAllRecursive,
            },
            PaletteItem {
                category: "Action",
                title: "Absorb Submodule .git Dirs".into(),
                subtitle: "Move embedded submodule .git dirs into .git/modules/".into(),
                shortcut: None,
                action: UiAction::AbsorbGitDirs,
            },
            PaletteItem {
                category: "Action",
                title: "Manage Multi-Step Workflows...".into(),
                subtitle: "Create, edit, or delete chained foreach workflows".into(),
                shortcut: None,
                action: UiAction::OpenWorkflowEditor(None),
            },
            PaletteItem {
                category: "Action",
                title: "Toggle Live File Watcher".into(),
                subtitle: "Pause or resume automatic filesystem refresh".into(),
                shortcut: None,
                action: UiAction::ToggleLiveWatch,
            },
        ]);

        // Linked worktrees quick-switch targets
        for wt in worktrees {
            if wt.is_current || wt.prunable || wt.is_bare {
                continue;
            }
            let br = wt.branch.as_deref().unwrap_or("detached");
            items.push(PaletteItem {
                category: "Worktree",
                title: format!("Switch to worktree: {}", wt.folder_name()),
                subtitle: format!("{br} · {}", wt.path.display()),
                shortcut: None,
                action: UiAction::OpenRepo(wt.path.clone()),
            });
            items.push(PaletteItem {
                category: "Worktree",
                title: format!("Open worktree in new tab: {}", wt.folder_name()),
                subtitle: format!("{br} · {}", wt.path.display()),
                shortcut: None,
                action: UiAction::OpenRepoInNewTab(wt.path.clone()),
            });
        }
    }

    // 6. Recent repos
    for p in &config.recent_repos {
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| p.display().to_string());
        items.push(PaletteItem {
            category: "Recent",
            title: name,
            subtitle: p.display().to_string(),
            shortcut: None,
            action: UiAction::OpenRepo(p.clone()),
        });
    }

    items
}

pub fn show_command_palette(
    ctx: &Context,
    state: &mut CommandPaletteState,
    snapshot: Option<&RepoSnapshot>,
    worktrees: &[WorktreeInfo],
    config: &AppConfig,
    actions: &mut Vec<UiAction>,
) {
    if !state.open {
        return;
    }

    let snapshot_key = compute_palette_snapshot_key(snapshot, worktrees, config);
    state.ensure_cache(snapshot, worktrees, config, snapshot_key);
    let matched_len = state.cache.matched.len();

    if matched_len == 0 {
        state.selected_idx = 0;
    } else if state.selected_idx >= matched_len {
        state.selected_idx = matched_len - 1;
    }

    // Keyboard navigation
    let mut nav_by_keyboard = false;
    if ctx.input(|i| i.key_pressed(Key::ArrowDown)) && matched_len > 0 {
        state.selected_idx = (state.selected_idx + 1) % matched_len;
        nav_by_keyboard = true;
    }
    if ctx.input(|i| i.key_pressed(Key::ArrowUp)) && matched_len > 0 {
        state.selected_idx = if state.selected_idx == 0 {
            matched_len - 1
        } else {
            state.selected_idx - 1
        };
        nav_by_keyboard = true;
    }
    let pointer_moved = ctx.input(|i| i.pointer.delta().length_sq() > 0.0);

    let enter_pressed = ctx.input(|i| i.key_pressed(Key::Enter));
    let mut chosen_action: Option<UiAction> = None;

    let modal_id = Id::unique("command_palette_modal");
    let modal_resp = Modal::new(modal_id)
        .area(Modal::default_area(modal_id).anchor(egui::Align2::CENTER_TOP, vec2(0.0, 68.0)))
        .backdrop_color(theme::palette(ctx).bg_scrim)
        .frame(modal_frame(ctx).inner_margin(Margin::same(14)))
        .show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 40.0).clamp(320.0, 560.0));

            // Search input row with glyph + clear button
            ui.horizontal(|ui| {
                search_icon(ui, theme::of(ui).accent);
                ui.add_space(2.0);
                let input_w = (ui.available_width()
                    - if state.query.is_empty() { 4.0 } else { 28.0 })
                .max(120.0);
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut state.query)
                        .frame(Frame::NONE)
                        .align(egui::Align2::LEFT_CENTER)
                        .hint_text(
                            RichText::new("Type a command, submodule, workflow, or preset...")
                                .size(14.5)
                                .color(theme::of(ui).text_muted),
                        )
                        .font(egui::FontId::new(14.5, egui::FontFamily::Proportional))
                        .desired_width(input_w),
                );
                if state.just_opened {
                    resp.request_focus();
                    state.just_opened = false;
                }
                if resp.changed() {
                    state.selected_idx = 0;
                    state.ensure_cache(snapshot, worktrees, config, snapshot_key);
                }
                if !state.query.is_empty()
                    && ghost_button(
                        ui,
                        RichText::new("×")
                            .size(14.0)
                            .color(theme::of(ui).text_muted),
                    )
                    .on_hover_text("Clear query")
                    .clicked()
                {
                    state.query.clear();
                    state.selected_idx = 0;
                    state.ensure_cache(snapshot, worktrees, config, snapshot_key);
                }
            });

            let total_matched = state.cache.total_matched;
            let matched = &state.cache.matched;

            ui.add_space(8.0);
            hairline(ui);
            ui.add_space(6.0);

            ScrollArea::vertical()
                .id_salt("palette_results_scroll")
                .max_height((ctx.content_rect().height() - 220.0).clamp(160.0, 350.0))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if matched.is_empty() {
                        ui.add_space(24.0);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new("No matching commands")
                                    .size(13.0)
                                    .color(theme::of(ui).text_muted),
                            );
                        });
                        return;
                    }

                    for (idx, item) in matched.iter().enumerate() {
                        let is_sel = idx == state.selected_idx;
                        let mut prepared = Frame::new()
                            .fill(if is_sel {
                                theme::of(ui).bg_selected
                            } else {
                                Color32::TRANSPARENT
                            })
                            .corner_radius(CornerRadius::same(theme::RADIUS_SM))
                            .inner_margin(Margin::symmetric(10, 7))
                            .begin(ui);

                        {
                            let ui = &mut prepared.content_ui;
                            ui.horizontal(|ui| {
                                let (pbg, pfg) = match item.category {
                                    "Workflow" => {
                                        (theme::of(ui).violet_bg, theme::of(ui).violet_fg)
                                    }
                                    "Fleet" | "Worktree" => {
                                        (theme::of(ui).cyan_bg, theme::of(ui).cyan_fg)
                                    }
                                    "Preset" => (theme::of(ui).accent_bg, theme::of(ui).accent),
                                    "Submodule" => (theme::of(ui).green_bg, theme::of(ui).green_fg),
                                    _ => (theme::of(ui).bg_elevated, theme::of(ui).text_secondary),
                                };
                                pill(ui, item.category, pbg, pfg);
                                ui.label(
                                    RichText::new(&item.title)
                                        .strong()
                                        .color(theme::of(ui).text_primary),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if let Some(sc) = item.shortcut.as_deref() {
                                            kbd_badge(ui, sc);
                                            ui.add_space(4.0);
                                        }
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&item.subtitle)
                                                    .size(11.5)
                                                    .color(theme::of(ui).text_muted),
                                            )
                                            .truncate(),
                                        );
                                    },
                                );
                            });
                        }

                        let row_rect = prepared.frame.widget_rect(prepared.content_ui.min_rect());
                        if !is_sel && ui.rect_contains_pointer(row_rect) {
                            prepared.frame.fill = theme::of(ui).bg_hover;
                        }
                        let resp = prepared.end(ui);

                        if is_sel {
                            let bar = Rect::from_min_size(
                                egui::pos2(resp.rect.min.x, resp.rect.min.y + 4.0),
                                vec2(2.0, (resp.rect.height() - 8.0).max(4.0)),
                            );
                            ui.painter().rect_filled(
                                bar,
                                CornerRadius::same(1),
                                theme::of(ui).accent,
                            );
                        }

                        if is_sel && nav_by_keyboard {
                            resp.scroll_to_me(None);
                        }

                        let interact = resp
                            .interact(Sense::click())
                            .on_hover_cursor(CursorIcon::PointingHand);
                        if interact.hovered() && pointer_moved && !nav_by_keyboard {
                            state.selected_idx = idx;
                        }
                        if interact.clicked() {
                            chosen_action = Some(item.action.clone());
                        }
                    }
                });

            ui.add_space(6.0);
            hairline(ui);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                kbd_badge(ui, "↑↓");
                ui.label(
                    RichText::new("navigate")
                        .size(11.0)
                        .color(theme::of(ui).text_muted),
                );
                ui.add_space(6.0);
                kbd_badge(ui, "Enter");
                ui.label(
                    RichText::new("run")
                        .size(11.0)
                        .color(theme::of(ui).text_muted),
                );
                ui.add_space(6.0);
                kbd_badge(ui, "Esc");
                ui.label(
                    RichText::new("close")
                        .size(11.0)
                        .color(theme::of(ui).text_muted),
                );

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let count_lbl = if total_matched > matched.len() {
                        format!("{} of {} results", matched.len(), total_matched)
                    } else if total_matched == 1 {
                        "1 result".to_string()
                    } else {
                        format!("{total_matched} results")
                    };
                    ui.label(
                        RichText::new(count_lbl)
                            .size(11.0)
                            .color(theme::of(ui).text_muted),
                    );
                });
            });
        });

    if enter_pressed
        && chosen_action.is_none()
        && let Some(item) = state.cache.matched.get(state.selected_idx)
    {
        chosen_action = Some(item.action.clone());
    }

    if let Some(act) = chosen_action {
        actions.push(act);
        state.open = false;
    } else if modal_resp.should_close() {
        state.open = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_fuzzy_score_ranking_and_open_fresh() {
        assert_eq!(fuzzy_score("Open Health Audit", ""), Some(100));
        let prefix = fuzzy_score("Open Health Audit", "open").unwrap();
        let mid_sub = fuzzy_score("Open Health Audit", "health").unwrap();
        let subseq = fuzzy_score("Open Health Audit", "oha").unwrap();
        assert!(prefix > mid_sub);
        assert!(mid_sub > subseq);
        assert!(fuzzy_score("Open Health Audit", "zzz").is_none());

        let mut st = CommandPaletteState {
            open: false,
            query: "stale".into(),
            selected_idx: 5,
            just_opened: false,
            cache: PaletteCache::default(),
        };
        st.open_fresh();
        assert!(st.open);
        assert!(st.query.is_empty());
        assert_eq!(st.selected_idx, 0);
        assert!(st.just_opened);
    }
}
