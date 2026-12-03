use crate::git::clone::{
    CloneEvent, CloneOptions, InitRepoOptions, LargeRepoCloneOptions, PartialCloneFilter,
    derive_repo_folder_name, is_local_path_url,
};
use crate::git::cmd::validate_single_folder_name;
use crate::git::{LogLine, LogStream};
use crate::ui::{
    copy_icon_button, danger_button, ghost_button, hairline, modal_frame, modal_header, pill,
    primary_button, section_header, terminal_frame, theme,
};
use egui::{ComboBox, Context, CursorIcon, Id, Key, Modal, RichText, ScrollArea};
use std::path::PathBuf;

const MAX_CLONE_LOGS: usize = 300;

fn clamped_width(ctx: &Context, desired: f32) -> f32 {
    (ctx.content_rect().width() - 40.0).min(desired).max(320.0)
}

fn clamped_scroll_height(ctx: &Context) -> f32 {
    (ctx.content_rect().height() - 160.0).max(180.0)
}

fn modal_just_opened(ctx: &Context, id: Id, is_open: bool) -> bool {
    ctx.data_mut(|d| {
        let was_open = d.get_temp::<bool>(id).unwrap_or(false);
        if was_open != is_open {
            d.insert_temp(id, is_open);
        }
        !was_open && is_open
    })
}

#[derive(Debug)]
pub struct CloneModalState {
    pub open: bool,
    pub url: String,
    pub parent_dir: String,
    pub folder_name: String,
    pub folder_name_edited: bool,
    pub recurse_submodules: bool,
    pub shallow_clone: bool,
    pub shallow_submodules: bool,
    pub partial_filter: PartialCloneFilter,
    pub also_filter_submodules: bool,
    pub sparse_checkout: bool,
    pub branch: String,
    pub jobs: usize,
    pub auto_open: bool,
    pub allow_file_protocol: bool,
    pub is_local_url: bool,
    pub allow_file_protocol_edited: bool,

    pub running: bool,
    pub stage: String,
    pub percent: Option<u8>,
    pub current_submodule: Option<String>,
    pub logs: Vec<LogLine>,
    pub error: Option<String>,
}

impl Default for CloneModalState {
    fn default() -> Self {
        Self {
            open: false,
            url: String::new(),
            parent_dir: String::new(),
            folder_name: String::new(),
            folder_name_edited: false,
            recurse_submodules: true,
            shallow_clone: false,
            shallow_submodules: false,
            partial_filter: PartialCloneFilter::None,
            also_filter_submodules: false,
            sparse_checkout: false,
            branch: String::new(),
            jobs: 4,
            auto_open: true,
            allow_file_protocol: false,
            is_local_url: false,
            allow_file_protocol_edited: false,
            running: false,
            stage: String::new(),
            percent: None,
            current_submodule: None,
            logs: Vec::new(),
            error: None,
        }
    }
}

impl CloneModalState {
    pub fn open_fresh(&mut self, default_parent: Option<PathBuf>) {
        if self.running {
            self.open = true;
            return;
        }
        *self = Self::default();
        self.open = true;
        if let Some(dir) = default_parent {
            self.parent_dir = dir.display().to_string();
        }
    }

    pub fn begin_run(&mut self) {
        self.running = true;
        self.stage = "Starting clone...".into();
        self.percent = None;
        self.current_submodule = None;
        self.logs.clear();
        self.error = None;
    }

    pub fn apply_event(&mut self, event: &CloneEvent) {
        match event {
            CloneEvent::Log(line) => {
                if self.logs.len() >= MAX_CLONE_LOGS {
                    self.logs.remove(0);
                }
                self.logs.push(line.clone());
            }
            CloneEvent::Progress {
                stage,
                percent,
                current_submodule,
            } => {
                self.stage = stage.clone();
                if percent.is_some() {
                    self.percent = *percent;
                }
                if current_submodule.is_some() {
                    self.current_submodule = current_submodule.clone();
                }
            }
            CloneEvent::Finished(Ok(_)) => {
                self.running = false;
                self.percent = Some(100);
                self.stage = "Clone completed.".into();
                self.open = false;
            }
            CloneEvent::Finished(Err(err)) => {
                self.running = false;
                self.stage = "Clone failed".into();
                self.error = Some(err.clone());
            }
        }
    }
}

#[derive(Debug)]
pub struct InitRepoModalState {
    pub open: bool,
    pub target_dir: String,
    pub default_branch: String,
    pub create_initial_commit: bool,
    pub readme_title: String,
}

impl Default for InitRepoModalState {
    fn default() -> Self {
        Self {
            open: false,
            target_dir: String::new(),
            default_branch: "main".into(),
            create_initial_commit: true,
            readme_title: String::new(),
        }
    }
}

impl InitRepoModalState {
    pub fn open_fresh(&mut self) {
        *self = Self::default();
        self.open = true;
    }
}

pub enum CloneModalOutcome {
    StartClone {
        opts: CloneOptions,
        large_opts: LargeRepoCloneOptions,
        auto_open: bool,
    },
    CancelClone,
    InitRepo(InitRepoOptions),
}

pub fn show_clone_and_init_modals(
    ctx: &Context,
    clone_state: &mut CloneModalState,
    init_state: &mut InitRepoModalState,
    outcomes: &mut Vec<CloneModalOutcome>,
) {
    let clone_just_opened =
        modal_just_opened(ctx, Id::unique("clone_modal_was_open"), clone_state.open);
    let init_just_opened =
        modal_just_opened(ctx, Id::unique("init_modal_was_open"), init_state.open);

    // 1. Clone Repository Modal
    if clone_state.open {
        let mut close_clicked = false;
        let mut start_clicked = false;
        let mut cancel_clicked = false;

        let modal_resp = Modal::new(Id::unique("clone_repo_modal"))
            .backdrop_color(theme::palette(ctx).bg_scrim)
            .frame(modal_frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(clamped_width(ctx, 580.0));

                if modal_header(
                    ui,
                    "Clone Repository",
                    Some("Clone a repository and optionally recurse into all submodules"),
                    !clone_state.running,
                ) {
                    close_clicked = true;
                }

                let mut enter_pressed = false;
                ScrollArea::vertical()
                    .id_salt("clone_modal_scroll")
                    .max_height(clamped_scroll_height(ctx))
                    .show(ui, |ui| {
                        ui.add_enabled_ui(!clone_state.running, |ui| {
                            egui::Grid::new("clone_repo_grid")
                                .num_columns(2)
                                .spacing([14.0, 8.0])
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new("Repository URL")
                                            .color(theme::of(ui).text_secondary),
                                    );
                                    let url_resp = ui.add(
                                        egui::TextEdit::singleline(&mut clone_state.url)
                                            .hint_text("https://github.com/org/repo.git")
                                            .desired_width(410.0),
                                    );
                                    if clone_just_opened {
                                        url_resp.request_focus();
                                    }
                                    if url_resp.lost_focus()
                                        && ui.input(|i| i.key_pressed(Key::Enter))
                                    {
                                        enter_pressed = true;
                                    }
                                    if url_resp.changed() {
                                        if !clone_state.folder_name_edited {
                                            clone_state.folder_name =
                                                derive_repo_folder_name(&clone_state.url);
                                        }
                                        clone_state.is_local_url =
                                            is_local_path_url(&clone_state.url);
                                        if !clone_state.allow_file_protocol_edited {
                                            clone_state.allow_file_protocol =
                                                clone_state.is_local_url;
                                        }
                                    }
                                    ui.end_row();

                                    ui.label(
                                        RichText::new("Parent Folder")
                                            .color(theme::of(ui).text_secondary),
                                    );
                                    ui.horizontal(|ui| {
                                        let parent_resp = ui.add(
                                            egui::TextEdit::singleline(&mut clone_state.parent_dir)
                                                .hint_text(r"C:\dev\repos")
                                                .desired_width(332.0),
                                        );
                                        if parent_resp.lost_focus()
                                            && ui.input(|i| i.key_pressed(Key::Enter))
                                        {
                                            enter_pressed = true;
                                        }
                                        if ui
                                            .button("Browse...")
                                            .on_hover_cursor(CursorIcon::PointingHand)
                                            .clicked()
                                            && let Some(dir) = rfd::FileDialog::new().pick_folder()
                                        {
                                            clone_state.parent_dir = dir.display().to_string();
                                        }
                                    });
                                    ui.end_row();

                                    ui.label(
                                        RichText::new("Folder Name")
                                            .color(theme::of(ui).text_secondary),
                                    );
                                    let fn_resp = ui.add(
                                        egui::TextEdit::singleline(&mut clone_state.folder_name)
                                            .hint_text("auto-derived from URL")
                                            .desired_width(410.0),
                                    );
                                    if fn_resp.lost_focus()
                                        && ui.input(|i| i.key_pressed(Key::Enter))
                                    {
                                        enter_pressed = true;
                                    }
                                    if fn_resp.changed() {
                                        clone_state.folder_name_edited =
                                            !clone_state.folder_name.trim().is_empty();
                                    }
                                    ui.end_row();

                                    ui.label(
                                        RichText::new("Branch").color(theme::of(ui).text_secondary),
                                    );
                                    ui.horizontal(|ui| {
                                        let branch_resp = ui.add(
                                            egui::TextEdit::singleline(&mut clone_state.branch)
                                                .hint_text("default remote branch (optional)")
                                                .desired_width(250.0),
                                        );
                                        if branch_resp.lost_focus()
                                            && ui.input(|i| i.key_pressed(Key::Enter))
                                        {
                                            enter_pressed = true;
                                        }
                                        ui.label(
                                            RichText::new("Jobs:").color(theme::of(ui).text_muted),
                                        );
                                        ui.add(
                                            egui::DragValue::new(&mut clone_state.jobs)
                                                .range(1..=16),
                                        )
                                        .on_hover_text("Parallel submodule clone jobs (-j)");
                                    });
                                    ui.end_row();
                                });

                            ui.add_space(10.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.checkbox(
                                    &mut clone_state.recurse_submodules,
                                    "Recurse submodules (--recurse-submodules)",
                                );
                                ui.checkbox(&mut clone_state.shallow_clone, "Shallow (--depth 1)");
                                if clone_state.recurse_submodules {
                                    ui.checkbox(
                                        &mut clone_state.shallow_submodules,
                                        "Shallow submodules",
                                    );
                                }
                            });
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new("Partial Clone:")
                                        .size(11.5)
                                        .color(theme::of(ui).text_secondary),
                                );
                                ComboBox::from_id_salt("clone_partial_filter_combo")
                                    .selected_text(
                                        RichText::new(clone_state.partial_filter.label())
                                            .size(11.5),
                                    )
                                    .width(205.0)
                                    .show_ui(ui, |ui| {
                                        for f in PartialCloneFilter::ALL {
                                            ui.selectable_value(
                                                &mut clone_state.partial_filter,
                                                f,
                                                f.label(),
                                            );
                                        }
                                    });
                                if clone_state.recurse_submodules
                                    && clone_state.partial_filter != PartialCloneFilter::None
                                {
                                    ui.checkbox(
                                        &mut clone_state.also_filter_submodules,
                                        "Also filter submodules",
                                    );
                                }
                                ui.checkbox(&mut clone_state.sparse_checkout, "Sparse (--sparse)")
                                    .on_hover_text(
                                        "Initialize cone-mode sparse checkout during clone",
                                    );
                            });
                            ui.horizontal(|ui| {
                                ui.checkbox(
                                    &mut clone_state.auto_open,
                                    "Open repository automatically when done",
                                );
                                if clone_state.is_local_url
                                    && ui
                                        .checkbox(
                                            &mut clone_state.allow_file_protocol,
                                            RichText::new("Allow local file:// submodules")
                                                .size(11.5)
                                                .color(theme::of(ui).text_secondary),
                                        )
                                        .changed()
                                {
                                    clone_state.allow_file_protocol_edited = true;
                                }
                            });

                            let folder_err = if !clone_state.folder_name.trim().is_empty() {
                                validate_single_folder_name(&clone_state.folder_name, "Folder name")
                                    .err()
                                    .map(|e| e.to_string())
                            } else {
                                None
                            };
                            if let Some(err_msg) = &folder_err {
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(err_msg)
                                        .size(11.5)
                                        .color(theme::of(ui).red_fg),
                                );
                            }
                        });

                        // Live progress + terminal output while cloning (or if error occurred)
                        if clone_state.running
                            || !clone_state.logs.is_empty()
                            || clone_state.error.is_some()
                        {
                            ui.add_space(12.0);
                            ui.horizontal(|ui| {
                                if clone_state.running {
                                    ui.spinner();
                                }
                                ui.label(
                                    RichText::new(&clone_state.stage)
                                        .size(12.0)
                                        .strong()
                                        .color(theme::of(ui).text_primary),
                                );
                                if let Some(p) = clone_state.percent {
                                    pill(
                                        ui,
                                        &format!("{p}%"),
                                        theme::of(ui).accent_bg,
                                        theme::of(ui).accent,
                                    );
                                }
                                if let Some(sub) = &clone_state.current_submodule {
                                    pill(ui, sub, theme::of(ui).violet_bg, theme::of(ui).violet_fg);
                                }
                            });

                            if clone_state.running {
                                ui.add_space(6.0);
                                let frac = clone_state
                                    .percent
                                    .map(|p| (p as f32) / 100.0)
                                    .unwrap_or(0.0);
                                let bar = egui::ProgressBar::new(frac)
                                    .desired_width(ui.available_width())
                                    .fill(theme::of(ui).accent)
                                    .animate(clone_state.percent.is_none());
                                ui.add(bar);
                            }

                            if let Some(err) = &clone_state.error {
                                ui.add_space(6.0);
                                ui.label(RichText::new(err).size(12.0).color(theme::of(ui).red_fg));
                            }

                            if !clone_state.logs.is_empty() {
                                ui.add_space(8.0);
                                ui.horizontal(|ui| {
                                    section_header(ui, "CLONE OUTPUT");
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if copy_icon_button(ui, "Copy clone logs to clipboard")
                                                .clicked()
                                            {
                                                let all: String = clone_state
                                                    .logs
                                                    .iter()
                                                    .map(|l| l.text.as_str())
                                                    .collect::<Vec<_>>()
                                                    .join("\n");
                                                ui.ctx().copy_text(all);
                                            }
                                        },
                                    );
                                });
                                ui.add_space(4.0);
                                terminal_frame(ui).show(ui, |ui| {
                                    ScrollArea::vertical()
                                        .id_salt("clone_progress_logs")
                                        .max_height(150.0)
                                        .stick_to_bottom(true)
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| {
                                            for line in &clone_state.logs {
                                                let color = match line.stream {
                                                    LogStream::Stdout => theme::of(ui).text_primary,
                                                    LogStream::Stderr => {
                                                        theme::of(ui).text_secondary
                                                    }
                                                    LogStream::System => theme::of(ui).accent,
                                                };
                                                ui.label(
                                                    RichText::new(&line.text)
                                                        .monospace()
                                                        .size(11.5)
                                                        .color(color),
                                                );
                                            }
                                        });
                                });
                            }
                        }
                    });

                ui.add_space(14.0);
                hairline(ui);
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if clone_state.running {
                        if danger_button(ui, "Cancel Clone").clicked() {
                            cancel_clicked = true;
                        }
                    } else {
                        let folder_ok =
                            validate_single_folder_name(&clone_state.folder_name, "Folder name")
                                .is_ok();
                        let valid = !clone_state.url.trim().is_empty()
                            && !clone_state.parent_dir.trim().is_empty()
                            && folder_ok;
                        if primary_button(ui, "Clone Repository", valid).clicked()
                            || (enter_pressed && valid)
                        {
                            start_clicked = true;
                        }
                        if ghost_button(
                            ui,
                            RichText::new("Close").color(theme::of(ui).text_secondary),
                        )
                        .clicked()
                        {
                            close_clicked = true;
                        }
                    }
                });
            });

        if start_clicked {
            let branch = clone_state.branch.trim().to_string();
            let opts = CloneOptions {
                url: clone_state.url.trim().to_string(),
                parent_dir: PathBuf::from(clone_state.parent_dir.trim()),
                folder_name: clone_state.folder_name.trim().to_string(),
                recurse_submodules: clone_state.recurse_submodules,
                shallow_clone: clone_state.shallow_clone,
                shallow_submodules: clone_state.shallow_submodules,
                branch: if branch.is_empty() {
                    None
                } else {
                    Some(branch)
                },
                jobs: clone_state.jobs.max(1),
                allow_file_protocol: clone_state.allow_file_protocol,
            };
            let large_opts = LargeRepoCloneOptions {
                partial_filter: clone_state.partial_filter,
                sparse: clone_state.sparse_checkout,
                also_filter_submodules: clone_state.also_filter_submodules,
            };
            clone_state.begin_run();
            outcomes.push(CloneModalOutcome::StartClone {
                opts,
                large_opts,
                auto_open: clone_state.auto_open,
            });
        } else if cancel_clicked {
            outcomes.push(CloneModalOutcome::CancelClone);
        } else if (close_clicked || modal_resp.should_close()) && !clone_state.running {
            clone_state.open = false;
        }
    }

    // 2. Initialize New Repository Modal
    if init_state.open {
        let mut close_clicked = false;
        let mut submitted = false;

        let modal_resp = Modal::new(Id::unique("init_repo_modal"))
            .backdrop_color(theme::palette(ctx).bg_scrim)
            .frame(modal_frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(clamped_width(ctx, 520.0));

                if modal_header(
                    ui,
                    "Initialize New Git Repository",
                    Some("Create a new local Git repository ready for submodules"),
                    true,
                ) {
                    close_clicked = true;
                }

                let valid = !init_state.target_dir.trim().is_empty();
                let mut enter_pressed = false;

                egui::Grid::new("init_repo_grid")
                    .num_columns(2)
                    .spacing([14.0, 8.0])
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("Target Folder").color(theme::of(ui).text_secondary),
                        );
                        ui.horizontal(|ui| {
                            let dir_resp = ui.add(
                                egui::TextEdit::singleline(&mut init_state.target_dir)
                                    .hint_text(r"C:\dev\my-new-project")
                                    .desired_width(300.0),
                            );
                            if init_just_opened {
                                dir_resp.request_focus();
                            }
                            if dir_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                enter_pressed = true;
                            }
                            if ui
                                .button("Browse...")
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                                && let Some(dir) = rfd::FileDialog::new().pick_folder()
                            {
                                init_state.target_dir = dir.display().to_string();
                            }
                        });
                        ui.end_row();

                        ui.label(
                            RichText::new("Default Branch").color(theme::of(ui).text_secondary),
                        );
                        let br_resp = ui.add(
                            egui::TextEdit::singleline(&mut init_state.default_branch)
                                .desired_width(180.0),
                        );
                        if br_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            enter_pressed = true;
                        }
                        ui.end_row();

                        if init_state.create_initial_commit {
                            ui.label(
                                RichText::new("README Title").color(theme::of(ui).text_secondary),
                            );
                            let rm_resp = ui.add(
                                egui::TextEdit::singleline(&mut init_state.readme_title)
                                    .hint_text("optional (defaults to folder name)")
                                    .desired_width(300.0),
                            );
                            if rm_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                enter_pressed = true;
                            }
                            ui.end_row();
                        }
                    });

                ui.add_space(10.0);
                ui.checkbox(
                    &mut init_state.create_initial_commit,
                    "Create README.md & initial commit",
                );

                ui.add_space(14.0);
                hairline(ui);
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if primary_button(ui, "Initialize Repository", valid).clicked()
                        || (enter_pressed && valid)
                    {
                        submitted = true;
                    }
                    if ghost_button(
                        ui,
                        RichText::new("Cancel").color(theme::of(ui).text_secondary),
                    )
                    .clicked()
                    {
                        close_clicked = true;
                    }
                });
            });

        if submitted {
            let title = init_state.readme_title.trim().to_string();
            outcomes.push(CloneModalOutcome::InitRepo(InitRepoOptions {
                target_dir: PathBuf::from(init_state.target_dir.trim()),
                default_branch: init_state.default_branch.trim().to_string(),
                create_initial_commit: init_state.create_initial_commit,
                readme_title: if title.is_empty() { None } else { Some(title) },
                author_override: None,
            }));
            init_state.open = false;
        } else if close_clicked || modal_resp.should_close() {
            init_state.open = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clone_modal_state_events_log_cap_and_open_fresh_while_running() {
        let mut st = CloneModalState::default();
        st.open_fresh(Some(PathBuf::from(r"C:\dev")));
        assert!(st.open);
        assert_eq!(st.parent_dir, r"C:\dev");

        st.begin_run();
        assert!(st.running);

        // open_fresh while running must preserve in-flight state
        st.open = false;
        st.open_fresh(Some(PathBuf::from(r"C:\other")));
        assert!(st.open);
        assert!(st.running);
        assert_eq!(st.parent_dir, r"C:\dev");

        // Log cap enforced at MAX_CLONE_LOGS
        for i in 0..(MAX_CLONE_LOGS + 15) {
            st.apply_event(&CloneEvent::Log(LogLine {
                stream: LogStream::Stdout,
                text: format!("log-{i}"),
            }));
        }
        assert_eq!(st.logs.len(), MAX_CLONE_LOGS);
        assert_eq!(st.logs[0].text, "log-15");

        // Progress preserves prior percent/submodule when incoming fields are None
        st.apply_event(&CloneEvent::Progress {
            stage: "Receiving objects".into(),
            percent: Some(42),
            current_submodule: Some("libs/core".into()),
        });
        st.apply_event(&CloneEvent::Progress {
            stage: "Resolving deltas".into(),
            percent: None,
            current_submodule: None,
        });
        assert_eq!(st.percent, Some(42));
        assert_eq!(st.current_submodule.as_deref(), Some("libs/core"));

        // Error keeps modal open
        st.apply_event(&CloneEvent::Finished(Err("network failed".into())));
        assert!(!st.running);
        assert!(st.open);
        assert_eq!(st.error.as_deref(), Some("network failed"));

        // Success closes modal cleanly
        st.begin_run();
        st.apply_event(&CloneEvent::Finished(Ok(PathBuf::from(r"C:\dev\repo"))));
        assert!(!st.running);
        assert!(!st.open);
        assert_eq!(st.percent, Some(100));

        let mut init = InitRepoModalState {
            target_dir: "stale".into(),
            ..Default::default()
        };
        init.open_fresh();
        assert!(init.open);
        assert!(init.target_dir.is_empty());
        assert_eq!(init.default_branch, "main");
        assert!(init.create_initial_commit);
    }
}
