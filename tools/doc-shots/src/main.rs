mod scenes;

use scenes::{RepoTarget, SceneSpec, all_scenes, theme_slug};
use serde::Serialize;
use std::collections::VecDeque;
use std::fs;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use subflow::app::SubFlowApp;
use subflow::config::{AppConfig, ThemeMode};
use subflow::doc_scene::DocSceneCommand;

const COMMAND_TIMEOUT: Duration = Duration::from_secs(20);
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(20);
const COMMAND_SETTLE_FRAMES: u8 = 1;
const SCENE_SETTLE_FRAMES: u8 = 4;

#[derive(Debug)]
struct CliArgs {
    repo: Option<PathBuf>,
    conflict_repo: Option<PathBuf>,
    out_dir: PathBuf,
    only: Option<String>,
    width: u32,
    height: u32,
    hidden: bool,
}

impl CliArgs {
    fn parse() -> Result<Self, String> {
        let mut args = std::env::args().skip(1);
        let mut repo = None;
        let mut conflict_repo = None;
        let mut out_dir = None;
        let mut only = None;
        let mut width: u32 = 1440;
        let mut height: u32 = 900;
        let mut hidden = false;

        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--repo" => {
                    let val = args
                        .next()
                        .ok_or_else(|| "--repo requires a path argument".to_string())?;
                    repo = Some(PathBuf::from(val));
                }
                "--conflict-repo" => {
                    let val = args
                        .next()
                        .ok_or_else(|| "--conflict-repo requires a path argument".to_string())?;
                    conflict_repo = Some(PathBuf::from(val));
                }
                "--out" => {
                    let val = args
                        .next()
                        .ok_or_else(|| "--out requires a directory path argument".to_string())?;
                    out_dir = Some(PathBuf::from(val));
                }
                "--only" => {
                    let val = args
                        .next()
                        .ok_or_else(|| "--only requires a substring filter".to_string())?;
                    if !val.trim().is_empty() {
                        only = Some(val);
                    }
                }
                "--width" => {
                    let val = args
                        .next()
                        .ok_or_else(|| "--width requires a positive integer".to_string())?;
                    width = val
                        .parse::<u32>()
                        .map_err(|e| format!("Invalid --width '{val}': {e}"))?;
                    if width < 640 {
                        return Err(format!("--width must be >= 640 (got {width})"));
                    }
                }
                "--height" => {
                    let val = args
                        .next()
                        .ok_or_else(|| "--height requires a positive integer".to_string())?;
                    height = val
                        .parse::<u32>()
                        .map_err(|e| format!("Invalid --height '{val}': {e}"))?;
                    if height < 480 {
                        return Err(format!("--height must be >= 480 (got {height})"));
                    }
                }
                "--hidden" => {
                    hidden = true;
                }
                "-h" | "--help" => {
                    print_usage();
                    std::process::exit(0);
                }
                other => {
                    return Err(format!("Unknown argument: {other}"));
                }
            }
        }

        let out_dir = out_dir.ok_or_else(|| "Missing required --out <dir> argument".to_string())?;
        Ok(Self {
            repo,
            conflict_repo,
            out_dir,
            only,
            width,
            height,
            hidden,
        })
    }
}

fn print_usage() {
    println!(
        "Usage: subflow-doc-shots --repo <path> --conflict-repo <path> --out <dir> [OPTIONS]\n\
         \n\
         Options:\n\
           --repo <path>           Path to deterministic demo-app fixture repository\n\
           --conflict-repo <path>  Path to deterministic demo-app-conflict repository\n\
           --out <dir>             Output directory for PNGs and shots-manifest.json\n\
           --only <substring>      Capture only scenes whose id contains <substring>\n\
           --width <u32>           Viewport width in logical points (default: 1440)\n\
           --height <u32>          Viewport height in logical points (default: 900)\n\
           --hidden                Run with hidden window (RequestPaintWhileHidden)\n\
           -h, --help              Show this help message"
    );
}

#[derive(Debug, Clone, Serialize)]
struct ManifestShot {
    id: String,
    theme: String,
    file: String,
    width: u32,
    height: u32,
    bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
struct ShotsManifest {
    shots: Vec<ManifestShot>,
}

struct ShotJob {
    id: &'static str,
    repo: RepoTarget,
    theme: ThemeMode,
    commands: Vec<DocSceneCommand>,
}

enum HarnessPhase {
    /// Prepare the command queue for the next `(scene, theme)` job.
    PrepareShot { job_idx: usize },
    /// Dispatch ONE `DocSceneCommand` at a time.
    ApplyCommand {
        job_idx: usize,
        pending_cmds: VecDeque<DocSceneCommand>,
    },
    /// Wait until `!app.is_busy()` (plus 1 settle frame) before dispatching the next command.
    WaitCommandIdle {
        job_idx: usize,
        pending_cmds: VecDeque<DocSceneCommand>,
        started_at: Instant,
        idle_frames: u8,
    },
    /// Render clean idle frames so font galleys, scrollbars, and layouts stabilize.
    WaitSceneSettle { job_idx: usize, remaining: u8 },
    /// Request an `eframe` viewport screenshot for the current settled frame.
    RequestCapture { job_idx: usize },
    /// Wait for the screenshot callback to deliver `Arc<ColorImage>` and encode PNG.
    WaitCapture {
        job_idx: usize,
        rx: Receiver<Arc<egui::ColorImage>>,
        requested_at: Instant,
    },
    /// Write `shots-manifest.json` and close the viewport.
    Done,
}

struct DocShotHarness {
    app: SubFlowApp,
    jobs: Vec<ShotJob>,
    repo_path: Option<PathBuf>,
    conflict_repo_path: Option<PathBuf>,
    out_dir: PathBuf,
    hidden: bool,
    closing: bool,
    current_repo: RepoTarget,
    phase: HarnessPhase,
    captured: Vec<ManifestShot>,
    fatal_error: Arc<Mutex<Option<String>>>,
}

impl DocShotHarness {
    fn new(
        cc: &eframe::CreationContext<'_>,
        args: &CliArgs,
        jobs: Vec<ShotJob>,
        fatal_error: Arc<Mutex<Option<String>>>,
    ) -> Self {
        // Seed clean, machine-independent recent repositories for 01-welcome-hero.
        let config = AppConfig {
            ephemeral: true,
            live_watch_enabled: false,
            theme_mode: ThemeMode::ObsidianDark,
            dark_mode: true,
            ui_zoom: 1.0,
            recent_repos: vec![
                PathBuf::from(r"C:\dev\workspaces\demo-app"),
                PathBuf::from(r"C:\dev\workspaces\platform-sdk"),
                PathBuf::from(r"C:\dev\workspaces\cloud-runtime"),
            ],
            ..AppConfig::default()
        };

        let app = SubFlowApp::new_ephemeral(cc, None, config);
        let initial_phase = if jobs.is_empty() {
            HarnessPhase::Done
        } else {
            HarnessPhase::PrepareShot { job_idx: 0 }
        };

        Self {
            app,
            jobs,
            repo_path: args.repo.clone(),
            conflict_repo_path: args.conflict_repo.clone(),
            out_dir: args.out_dir.clone(),
            hidden: args.hidden,
            closing: false,
            current_repo: RepoTarget::Welcome,
            phase: initial_phase,
            captured: Vec::new(),
            fatal_error,
        }
    }

    fn build_command_queue(&mut self, job_idx: usize) -> Result<VecDeque<DocSceneCommand>, String> {
        let job = &self.jobs[job_idx];
        let mut queue = VecDeque::with_capacity(job.commands.len() + 3);
        queue.push_back(DocSceneCommand::CloseOverlays);
        queue.push_back(DocSceneCommand::SetTheme {
            mode: job.theme,
            zoom: 1.0,
        });

        if self.current_repo != job.repo {
            match job.repo {
                RepoTarget::Welcome => {
                    queue.push_back(DocSceneCommand::OpenRepo(None));
                }
                RepoTarget::MainRepo => {
                    let path = self.repo_path.clone().ok_or_else(|| {
                        format!(
                            "Scene '{}' requires --repo <path>, but none was supplied",
                            job.id
                        )
                    })?;
                    queue.push_back(DocSceneCommand::OpenRepo(Some(path)));
                }
                RepoTarget::ConflictRepo => {
                    let path = self.conflict_repo_path.clone().ok_or_else(|| {
                        format!(
                            "Scene '{}' requires --conflict-repo <path>, but none was supplied",
                            job.id
                        )
                    })?;
                    queue.push_back(DocSceneCommand::OpenRepo(Some(path)));
                }
            }
            self.current_repo = job.repo;
        }

        for cmd in &job.commands {
            queue.push_back(cmd.clone());
        }

        Ok(queue)
    }

    fn fail_and_close(&mut self, ctx: &egui::Context, message: String) {
        eprintln!("[doc-shots] ERROR: {message}");
        if let Ok(mut guard) = self.fatal_error.lock()
            && guard.is_none()
        {
            *guard = Some(message);
        }
        self.closing = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn write_png_and_record(
        &mut self,
        job_idx: usize,
        image: &egui::ColorImage,
    ) -> Result<ManifestShot, String> {
        let job = &self.jobs[job_idx];
        let [w, h] = image.size;
        let width = u32::try_from(w).map_err(|_| format!("Invalid screenshot width: {w}"))?;
        let height = u32::try_from(h).map_err(|_| format!("Invalid screenshot height: {h}"))?;
        if width == 0 || height == 0 {
            return Err(format!(
                "Screenshot for '{}' ({}) had zero dimensions ({width}x{height})",
                job.id,
                theme_slug(job.theme)
            ));
        }

        // Convert to opaque RGB bytes for deterministic, compact PNGs.
        let mut rgb = Vec::with_capacity(image.pixels.len() * 3);
        for pixel in &image.pixels {
            let [r, g, b, _a] = pixel.to_array();
            rgb.extend_from_slice(&[r, g, b]);
        }

        let mut png_bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png_bytes, width, height);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_compression(png::Compression::High);
            encoder.set_filter(png::Filter::Adaptive);
            let mut writer = encoder
                .write_header()
                .map_err(|e| format!("PNG header error for '{}': {e}", job.id))?;
            writer
                .write_image_data(&rgb)
                .map_err(|e| format!("PNG encode error for '{}': {e}", job.id))?;
        }

        let slug = theme_slug(job.theme);
        let file = format!("{}-{slug}.png", job.id);
        let full_path = self.out_dir.join(&file);
        fs::write(&full_path, &png_bytes)
            .map_err(|e| format!("Failed writing {}: {e}", full_path.display()))?;

        let shot = ManifestShot {
            id: job.id.to_string(),
            theme: slug.to_string(),
            file,
            width,
            height,
            bytes: png_bytes.len() as u64,
        };
        println!(
            "[doc-shots] ({}/{}) captured {} ({}x{}, {} bytes)",
            job_idx + 1,
            self.jobs.len(),
            shot.file,
            shot.width,
            shot.height,
            shot.bytes
        );
        self.captured.push(shot.clone());
        Ok(shot)
    }

    fn write_manifest(&self) -> Result<(), String> {
        let manifest = ShotsManifest {
            shots: self.captured.clone(),
        };
        let json = serde_json::to_string_pretty(&manifest)
            .map_err(|e| format!("Failed to serialize shots-manifest.json: {e}"))?;
        let manifest_path = self.out_dir.join("shots-manifest.json");
        fs::write(&manifest_path, json)
            .map_err(|e| format!("Failed writing {}: {e}", manifest_path.display()))?;
        println!(
            "[doc-shots] Wrote manifest with {} shot(s) to {}",
            self.captured.len(),
            manifest_path.display()
        );
        Ok(())
    }

    fn advance_state_machine(&mut self, ctx: &egui::Context) {
        if self.closing {
            return;
        }

        let current_phase = std::mem::replace(&mut self.phase, HarnessPhase::Done);
        match current_phase {
            HarnessPhase::PrepareShot { job_idx } => {
                if job_idx >= self.jobs.len() {
                    self.phase = HarnessPhase::Done;
                    ctx.request_repaint();
                    return;
                }
                match self.build_command_queue(job_idx) {
                    Ok(pending_cmds) => {
                        self.phase = HarnessPhase::ApplyCommand {
                            job_idx,
                            pending_cmds,
                        };
                        ctx.request_repaint();
                    }
                    Err(err) => self.fail_and_close(ctx, err),
                }
            }
            HarnessPhase::ApplyCommand {
                job_idx,
                mut pending_cmds,
            } => {
                if let Some(cmd) = pending_cmds.pop_front() {
                    self.app.apply_doc_scene(ctx, cmd);
                    self.phase = HarnessPhase::WaitCommandIdle {
                        job_idx,
                        pending_cmds,
                        started_at: Instant::now(),
                        idle_frames: 0,
                    };
                    ctx.request_repaint();
                } else {
                    self.phase = HarnessPhase::WaitSceneSettle {
                        job_idx,
                        remaining: SCENE_SETTLE_FRAMES,
                    };
                    ctx.request_repaint();
                }
            }
            HarnessPhase::WaitCommandIdle {
                job_idx,
                pending_cmds,
                started_at,
                idle_frames,
            } => {
                if self.app.is_busy() {
                    if started_at.elapsed() > COMMAND_TIMEOUT {
                        let job = &self.jobs[job_idx];
                        self.fail_and_close(
                            ctx,
                            format!(
                                "Timed out after {}s waiting for scene '{}' ({}) command to become idle",
                                COMMAND_TIMEOUT.as_secs(),
                                job.id,
                                theme_slug(job.theme)
                            ),
                        );
                        return;
                    }
                    self.phase = HarnessPhase::WaitCommandIdle {
                        job_idx,
                        pending_cmds,
                        started_at,
                        idle_frames: 0,
                    };
                    ctx.request_repaint();
                } else if idle_frames < COMMAND_SETTLE_FRAMES {
                    self.phase = HarnessPhase::WaitCommandIdle {
                        job_idx,
                        pending_cmds,
                        started_at,
                        idle_frames: idle_frames + 1,
                    };
                    ctx.request_repaint();
                } else if pending_cmds.is_empty() {
                    self.phase = HarnessPhase::WaitSceneSettle {
                        job_idx,
                        remaining: SCENE_SETTLE_FRAMES,
                    };
                    ctx.request_repaint();
                } else {
                    self.phase = HarnessPhase::ApplyCommand {
                        job_idx,
                        pending_cmds,
                    };
                    ctx.request_repaint();
                }
            }
            HarnessPhase::WaitSceneSettle { job_idx, remaining } => {
                if self.app.is_busy() {
                    // A late async task became active; wait cleanly for it before settling.
                    self.phase = HarnessPhase::WaitCommandIdle {
                        job_idx,
                        pending_cmds: VecDeque::new(),
                        started_at: Instant::now(),
                        idle_frames: 0,
                    };
                    ctx.request_repaint();
                } else if remaining > 1 {
                    self.phase = HarnessPhase::WaitSceneSettle {
                        job_idx,
                        remaining: remaining - 1,
                    };
                    ctx.request_repaint();
                } else {
                    self.phase = HarnessPhase::RequestCapture { job_idx };
                    ctx.request_repaint();
                }
            }
            HarnessPhase::RequestCapture { job_idx } => {
                let (tx, rx) = mpsc::channel::<Arc<egui::ColorImage>>();
                let ctx_cb = ctx.clone();
                ctx.request_screenshot(move |img| {
                    let _ = tx.send(img);
                    ctx_cb.request_repaint();
                });
                self.phase = HarnessPhase::WaitCapture {
                    job_idx,
                    rx,
                    requested_at: Instant::now(),
                };
                ctx.request_repaint();
            }
            HarnessPhase::WaitCapture {
                job_idx,
                rx,
                requested_at,
            } => match rx.try_recv() {
                Ok(image) => match self.write_png_and_record(job_idx, &image) {
                    Ok(_) => {
                        let next_idx = job_idx + 1;
                        if next_idx < self.jobs.len() {
                            self.phase = HarnessPhase::PrepareShot { job_idx: next_idx };
                        } else {
                            self.phase = HarnessPhase::Done;
                        }
                        ctx.request_repaint();
                    }
                    Err(err) => self.fail_and_close(ctx, err),
                },
                Err(TryRecvError::Empty) => {
                    if requested_at.elapsed() > CAPTURE_TIMEOUT {
                        let job = &self.jobs[job_idx];
                        self.fail_and_close(
                            ctx,
                            format!(
                                "Timed out after {}s waiting for screenshot callback on '{}' ({})",
                                CAPTURE_TIMEOUT.as_secs(),
                                job.id,
                                theme_slug(job.theme)
                            ),
                        );
                        return;
                    }
                    self.phase = HarnessPhase::WaitCapture {
                        job_idx,
                        rx,
                        requested_at,
                    };
                    ctx.request_repaint();
                }
                Err(TryRecvError::Disconnected) => {
                    let job = &self.jobs[job_idx];
                    self.fail_and_close(
                        ctx,
                        format!(
                            "Screenshot channel disconnected before capturing '{}' ({})",
                            job.id,
                            theme_slug(job.theme)
                        ),
                    );
                }
            },
            HarnessPhase::Done => {
                if let Err(err) = self.write_manifest() {
                    self.fail_and_close(ctx, err);
                    return;
                }
                self.closing = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}

impl eframe::App for DocShotHarness {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.hidden && !self.closing {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
            ctx.request_repaint();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        eframe::App::ui(&mut self.app, ui, frame);
        let ctx = ui.ctx().clone();
        self.advance_state_machine(&ctx);
    }
}

fn expand_jobs(scenes: &[SceneSpec]) -> Vec<ShotJob> {
    let mut jobs = Vec::new();
    for scene in scenes {
        for &theme in scene.themes {
            jobs.push(ShotJob {
                id: scene.id,
                repo: scene.repo,
                theme,
                commands: scene.commands.clone(),
            });
        }
    }
    jobs
}

fn main() {
    let args = match CliArgs::parse() {
        Ok(a) => a,
        Err(err) => {
            eprintln!("[doc-shots] {err}");
            print_usage();
            std::process::exit(2);
        }
    };

    let all = all_scenes();
    let selected: Vec<SceneSpec> = match &args.only {
        Some(filter) => {
            let needle = filter.to_ascii_lowercase();
            all.into_iter()
                .filter(|s| s.id.to_ascii_lowercase().contains(&needle))
                .collect()
        }
        None => all,
    };

    if selected.is_empty() {
        eprintln!(
            "[doc-shots] --only '{}' matched 0 scenes.",
            args.only.as_deref().unwrap_or("")
        );
        std::process::exit(2);
    }

    if selected.iter().any(|s| s.repo == RepoTarget::MainRepo) {
        match &args.repo {
            Some(p) if p.exists() => {}
            Some(p) => {
                eprintln!("[doc-shots] --repo path does not exist: {}", p.display());
                std::process::exit(2);
            }
            None => {
                eprintln!("[doc-shots] Selected scenes require --repo <path>");
                std::process::exit(2);
            }
        }
    }

    if selected.iter().any(|s| s.repo == RepoTarget::ConflictRepo) {
        match &args.conflict_repo {
            Some(p) if p.exists() => {}
            Some(p) => {
                eprintln!(
                    "[doc-shots] --conflict-repo path does not exist: {}",
                    p.display()
                );
                std::process::exit(2);
            }
            None => {
                eprintln!("[doc-shots] Selected scenes require --conflict-repo <path>");
                std::process::exit(2);
            }
        }
    }

    if let Err(err) = fs::create_dir_all(&args.out_dir) {
        eprintln!(
            "[doc-shots] Failed to create output directory {}: {err}",
            args.out_dir.display()
        );
        std::process::exit(1);
    }

    let jobs = expand_jobs(&selected);
    let expected_count = jobs.len();
    println!(
        "[doc-shots] Capturing {} shot(s) across {} scene(s) into {} ({}x{}, hidden={})",
        expected_count,
        selected.len(),
        args.out_dir.display(),
        args.width,
        args.height,
        args.hidden
    );

    let viewport = egui::ViewportBuilder::default()
        .with_title("SubFlow Doc-Shots Capture")
        .with_inner_size([args.width as f32, args.height as f32])
        .with_min_inner_size([640.0, 480.0])
        .with_resizable(false)
        .with_visible(!args.hidden);

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    let fatal_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let fatal_clone = Arc::clone(&fatal_error);

    let run_result = eframe::run_native(
        "SubFlow Doc-Shots",
        options,
        Box::new(move |cc| Ok(Box::new(DocShotHarness::new(cc, &args, jobs, fatal_clone)))),
    );

    if let Err(err) = run_result {
        eprintln!("[doc-shots] eframe exited with error: {err}");
        std::process::exit(1);
    }

    if let Ok(guard) = fatal_error.lock()
        && let Some(msg) = guard.as_ref()
    {
        eprintln!("[doc-shots] Capture failed: {msg}");
        std::process::exit(1);
    }
}
