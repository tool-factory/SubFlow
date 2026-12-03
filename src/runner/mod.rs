pub mod pipeline;

use crate::git::cmd::{build_shell_command, spawn_streaming};
use crate::git::{LogLine, LogStream, ShellMode, SubmoduleNode};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

pub const MAX_TARGET_LOG_LINES: usize = 5_000;
pub const MAX_COMBINED_LOG_LINES: usize = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionMode {
    Sequential { stop_on_error: bool },
    Parallel { max_workers: usize },
}

#[derive(Debug, Clone)]
pub struct ForeachTarget {
    pub id: String,
    pub name: String,
    pub sm_path: String,
    pub abs_path: PathBuf,
    pub sha1: String,
    pub toplevel: PathBuf,
    pub tracked_branch: Option<String>,
    pub is_dirty: bool,
    pub is_detached: bool,
}

impl ForeachTarget {
    pub fn from_submodule(root_path: &Path, node: &SubmoduleNode) -> Self {
        Self {
            id: node.id.clone(),
            name: node.name.clone(),
            sm_path: node.id.clone(),
            abs_path: node.abs_path.clone(),
            sha1: node
                .head_sha
                .clone()
                .unwrap_or_else(|| node.recorded_sha.clone()),
            toplevel: root_path.to_path_buf(),
            tracked_branch: node.tracked_branch.clone(),
            is_dirty: node.is_dirty(),
            is_detached: node.branch.is_detached(),
        }
    }

    pub fn from_root(root_path: &Path, repo_name: &str, head_sha: &str) -> Self {
        Self {
            id: ".".to_string(),
            name: format!("{repo_name} (root)"),
            sm_path: ".".to_string(),
            abs_path: root_path.to_path_buf(),
            sha1: head_sha.to_string(),
            toplevel: root_path.to_path_buf(),
            tracked_branch: None,
            is_dirty: false,
            is_detached: false,
        }
    }

    pub fn with_root_flags(mut self, is_dirty: bool, is_detached: bool) -> Self {
        self.is_dirty = is_dirty;
        self.is_detached = is_detached;
        self
    }

    fn resolved_tracked_branch(&self) -> &str {
        match self.tracked_branch.as_deref().map(str::trim) {
            Some(b) if !b.is_empty() && b != "." => b,
            _ => "main",
        }
    }

    pub fn env_vars(&self) -> HashMap<String, String> {
        let mut env = HashMap::new();
        env.insert("name".into(), self.name.clone());
        env.insert("sm_path".into(), self.sm_path.clone());
        env.insert("displaypath".into(), self.sm_path.clone());
        env.insert("sha1".into(), self.sha1.clone());
        env.insert(
            "toplevel".into(),
            self.toplevel.to_string_lossy().into_owned(),
        );
        env.insert(
            "tracked_branch".into(),
            self.resolved_tracked_branch().to_string(),
        );
        env
    }

    /// Expand convenience template tokens like `{sm_path}`, `{name}`, `{sha1}`, `{tracked_branch}`
    /// in a single left-to-right pass so values containing `{...}` are never double-expanded.
    pub fn expand_command(&self, template: &str) -> String {
        let branch = self.resolved_tracked_branch();
        let toplevel = self.toplevel.to_string_lossy();
        let tokens: [(&str, &str); 6] = [
            ("{name}", self.name.as_str()),
            ("{sm_path}", self.sm_path.as_str()),
            ("{displaypath}", self.sm_path.as_str()),
            ("{sha1}", self.sha1.as_str()),
            ("{toplevel}", toplevel.as_ref()),
            ("{tracked_branch}", branch),
        ];

        let mut out = String::with_capacity(template.len());
        let mut rest = template;
        while !rest.is_empty() {
            if let Some(brace_pos) = rest.find('{') {
                out.push_str(&rest[..brace_pos]);
                rest = &rest[brace_pos..];

                let mut matched = false;
                for (pat, val) in tokens {
                    if let Some(after) = rest.strip_prefix(pat) {
                        out.push_str(val);
                        rest = after;
                        matched = true;
                        break;
                    }
                }
                if !matched {
                    out.push('{');
                    rest = &rest[1..];
                }
            } else {
                out.push_str(rest);
                break;
            }
        }
        out
    }
}

#[derive(Debug, Clone)]
pub struct ForeachRequest {
    pub run_id: u64,
    pub command: String,
    pub shell: ShellMode,
    pub targets: Vec<ForeachTarget>,
    pub mode: ExecutionMode,
    pub dry_run: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetStatus {
    Queued,
    Running,
    Succeeded,
    Failed(i32),
    Cancelled,
    Skipped,
}

impl TargetStatus {
    pub fn label(self) -> String {
        match self {
            TargetStatus::Queued => "Queued".into(),
            TargetStatus::Running => "Running".into(),
            TargetStatus::Succeeded => "OK (0)".into(),
            TargetStatus::Failed(code) => format!("Failed ({code})"),
            TargetStatus::Cancelled => "Cancelled".into(),
            TargetStatus::Skipped => "Skipped".into(),
        }
    }

    pub fn is_failed(self) -> bool {
        matches!(self, TargetStatus::Failed(_))
    }

    pub fn is_terminal(self) -> bool {
        !matches!(self, TargetStatus::Queued | TargetStatus::Running)
    }
}

#[derive(Debug, Clone)]
pub struct TargetRunResult {
    pub target: ForeachTarget,
    pub status: TargetStatus,
    pub started_at: Option<Instant>,
    pub duration: Option<Duration>,
    pub lines: VecDeque<LogLine>,
    pub truncated_lines: usize,
}

#[derive(Debug, Clone)]
pub enum RunnerEvent {
    TargetStarted {
        run_id: u64,
        target_id: String,
    },
    TargetOutput {
        run_id: u64,
        target_id: String,
        line: LogLine,
    },
    TargetFinished {
        run_id: u64,
        target_id: String,
        status: TargetStatus,
        duration: Duration,
    },
    RunCompleted {
        run_id: u64,
    },
}

#[derive(Debug, Clone)]
pub struct ForeachRunState {
    pub run_id: u64,
    pub command: String,
    pub shell: ShellMode,
    pub mode: ExecutionMode,
    pub dry_run: bool,
    pub started_at: Instant,
    pub finished_at: Option<Instant>,
    pub targets: Vec<TargetRunResult>,
    pub combined_log: VecDeque<(String, LogLine)>,
    pub combined_truncated_lines: usize,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct RunCounts {
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    pub running: usize,
    pub queued: usize,
    pub skipped_or_cancelled: usize,
}

impl ForeachRunState {
    pub fn new(req: &ForeachRequest) -> Self {
        let targets = req
            .targets
            .iter()
            .cloned()
            .map(|target| TargetRunResult {
                target,
                status: TargetStatus::Queued,
                started_at: None,
                duration: None,
                lines: VecDeque::new(),
                truncated_lines: 0,
            })
            .collect();

        Self {
            run_id: req.run_id,
            command: req.command.clone(),
            shell: req.shell,
            mode: req.mode,
            dry_run: req.dry_run,
            started_at: Instant::now(),
            finished_at: None,
            targets,
            combined_log: VecDeque::new(),
            combined_truncated_lines: 0,
        }
    }

    pub fn is_running(&self) -> bool {
        self.finished_at.is_none()
    }

    pub fn elapsed(&self) -> Duration {
        match self.finished_at {
            Some(end) => end.saturating_duration_since(self.started_at),
            None => self.started_at.elapsed(),
        }
    }

    pub fn counts(&self) -> RunCounts {
        let mut c = RunCounts {
            total: self.targets.len(),
            ..Default::default()
        };
        for t in &self.targets {
            match t.status {
                TargetStatus::Queued => c.queued += 1,
                TargetStatus::Running => c.running += 1,
                TargetStatus::Succeeded => c.passed += 1,
                TargetStatus::Failed(_) => c.failed += 1,
                TargetStatus::Cancelled | TargetStatus::Skipped => c.skipped_or_cancelled += 1,
            }
        }
        c
    }

    pub fn status_for(&self, target_id: &str) -> Option<TargetStatus> {
        self.targets
            .iter()
            .find(|t| t.target.id == target_id)
            .map(|t| t.status)
    }

    pub fn failed_targets(&self) -> Vec<ForeachTarget> {
        self.targets
            .iter()
            .filter(|t| t.status.is_failed())
            .map(|t| t.target.clone())
            .collect()
    }

    pub fn apply_event(&mut self, event: RunnerEvent) {
        match event {
            RunnerEvent::TargetStarted { run_id, target_id } if run_id == self.run_id => {
                if let Some(t) = self.targets.iter_mut().find(|t| t.target.id == target_id) {
                    t.status = TargetStatus::Running;
                    t.started_at = Some(Instant::now());
                }
            }
            RunnerEvent::TargetOutput {
                run_id,
                target_id,
                line,
            } if run_id == self.run_id => {
                if let Some(t) = self.targets.iter_mut().find(|t| t.target.id == target_id) {
                    if t.lines.len() >= MAX_TARGET_LOG_LINES {
                        t.lines.pop_front();
                        t.truncated_lines += 1;
                    }
                    t.lines.push_back(line.clone());
                }
                if self.combined_log.len() >= MAX_COMBINED_LOG_LINES {
                    self.combined_log.pop_front();
                    self.combined_truncated_lines += 1;
                }
                self.combined_log.push_back((target_id, line));
            }
            RunnerEvent::TargetFinished {
                run_id,
                target_id,
                status,
                duration,
            } if run_id == self.run_id => {
                if let Some(t) = self.targets.iter_mut().find(|t| t.target.id == target_id) {
                    t.status = status;
                    t.duration = Some(duration);
                }
            }
            RunnerEvent::RunCompleted { run_id } if run_id == self.run_id => {
                self.finished_at = Some(Instant::now());
            }
            _ => {}
        }
    }

    pub fn format_all_logs(&self) -> String {
        let mut out = String::new();
        for t in &self.targets {
            out.push_str(&format!("=== {} [{}] ===\n", t.target.id, t.status.label()));
            if t.truncated_lines > 0 {
                out.push_str(&format!(
                    "... ({} earlier line(s) truncated) ...\n",
                    t.truncated_lines
                ));
            }
            for line in &t.lines {
                out.push_str(&line.text);
                out.push('\n');
            }
            out.push('\n');
        }
        out
    }
}

/// Spawn a `foreach` run on background threads, forwarding events via `emit`.
/// Returns an `Arc<AtomicBool>` cancellation handle.
pub fn start_foreach<F>(req: ForeachRequest, emit: F) -> Arc<AtomicBool>
where
    F: Fn(RunnerEvent) + Send + Sync + 'static,
{
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let cancel_clone = Arc::clone(&cancel_flag);
    let emit = Arc::new(emit);

    thread::spawn(move || {
        execute_foreach(req, cancel_clone, emit);
    });

    cancel_flag
}

/// Execute a `foreach` request synchronously and return the completed `ForeachRunState`.
pub fn run_foreach_blocking(req: ForeachRequest) -> ForeachRunState {
    let mut state = ForeachRunState::new(&req);
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    execute_foreach(
        req,
        cancel,
        Arc::new(move |ev| {
            let _ = tx.send(ev);
        }),
    );
    while let Ok(ev) = rx.recv() {
        state.apply_event(ev);
    }
    state
}

pub(crate) fn execute_foreach<F>(req: ForeachRequest, cancel_flag: Arc<AtomicBool>, emit: Arc<F>)
where
    F: Fn(RunnerEvent) + Send + Sync + 'static,
{
    let run_id = req.run_id;

    match req.mode {
        ExecutionMode::Sequential { stop_on_error } => {
            let mut halted_by_error = false;
            for target in req.targets {
                if cancel_flag.load(Ordering::Relaxed) {
                    emit(RunnerEvent::TargetFinished {
                        run_id,
                        target_id: target.id,
                        status: TargetStatus::Cancelled,
                        duration: Duration::ZERO,
                    });
                    continue;
                }
                if halted_by_error {
                    emit(RunnerEvent::TargetFinished {
                        run_id,
                        target_id: target.id,
                        status: TargetStatus::Skipped,
                        duration: Duration::ZERO,
                    });
                    continue;
                }

                let status = run_single_target_guarded(
                    run_id,
                    &target,
                    &req.command,
                    req.shell,
                    req.dry_run,
                    Arc::clone(&cancel_flag),
                    Arc::clone(&emit),
                );
                if stop_on_error && status.is_failed() {
                    halted_by_error = true;
                }
            }
        }
        ExecutionMode::Parallel { max_workers } => {
            let worker_count = max_workers.max(1).min(req.targets.len().max(1));
            let queue = Arc::new(Mutex::new(VecDeque::from(req.targets)));
            let mut handles = Vec::with_capacity(worker_count);

            for _ in 0..worker_count {
                let queue = Arc::clone(&queue);
                let cancel = Arc::clone(&cancel_flag);
                let emit = Arc::clone(&emit);
                let command = req.command.clone();
                let shell = req.shell;
                let dry_run = req.dry_run;

                handles.push(thread::spawn(move || {
                    loop {
                        let next = {
                            let mut q = queue.lock().unwrap_or_else(|e| e.into_inner());
                            q.pop_front()
                        };
                        let Some(target) = next else { break };

                        if cancel.load(Ordering::Relaxed) {
                            emit(RunnerEvent::TargetFinished {
                                run_id,
                                target_id: target.id,
                                status: TargetStatus::Cancelled,
                                duration: Duration::ZERO,
                            });
                            continue;
                        }

                        let _ = run_single_target_guarded(
                            run_id,
                            &target,
                            &command,
                            shell,
                            dry_run,
                            Arc::clone(&cancel),
                            Arc::clone(&emit),
                        );
                    }
                }));
            }

            for h in handles {
                let _ = h.join();
            }
        }
    }

    emit(RunnerEvent::RunCompleted { run_id });
}

fn run_single_target_guarded<F>(
    run_id: u64,
    target: &ForeachTarget,
    command_template: &str,
    shell: ShellMode,
    dry_run: bool,
    cancel_flag: Arc<AtomicBool>,
    emit: Arc<F>,
) -> TargetStatus
where
    F: Fn(RunnerEvent) + Send + Sync + 'static,
{
    let emit_panic = Arc::clone(&emit);
    let target_id = target.id.clone();
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run_single_target(
            run_id,
            target,
            command_template,
            shell,
            dry_run,
            cancel_flag,
            emit,
        )
    })) {
        Ok(status) => status,
        Err(_) => {
            emit_panic(RunnerEvent::TargetOutput {
                run_id,
                target_id: target_id.clone(),
                line: LogLine {
                    stream: LogStream::Stderr,
                    text: "Internal worker panic while executing target".into(),
                },
            });
            let status = TargetStatus::Failed(-1);
            emit_panic(RunnerEvent::TargetFinished {
                run_id,
                target_id,
                status,
                duration: Duration::ZERO,
            });
            status
        }
    }
}

fn run_single_target<F>(
    run_id: u64,
    target: &ForeachTarget,
    command_template: &str,
    shell: ShellMode,
    dry_run: bool,
    cancel_flag: Arc<AtomicBool>,
    emit: Arc<F>,
) -> TargetStatus
where
    F: Fn(RunnerEvent) + Send + Sync + 'static,
{
    let target_id = target.id.clone();
    let started = Instant::now();

    emit(RunnerEvent::TargetStarted {
        run_id,
        target_id: target_id.clone(),
    });

    // Guard against uninitialized submodules: Git creates an empty folder without `.git`,
    // and running Git inside it would traverse up to the parent repository!
    if !target.abs_path.join(".git").exists() {
        emit(RunnerEvent::TargetOutput {
            run_id,
            target_id: target_id.clone(),
            line: LogLine {
                stream: LogStream::Stderr,
                text: format!(
                    "Submodule is uninitialized (missing .git marker): {}",
                    target.abs_path.display()
                ),
            },
        });
        let status = TargetStatus::Failed(-1);
        emit(RunnerEvent::TargetFinished {
            run_id,
            target_id,
            status,
            duration: started.elapsed(),
        });
        return status;
    }

    let expanded = target.expand_command(command_template);
    let env_vars = target.env_vars();

    if dry_run {
        let preview = match build_shell_command(&target.abs_path, shell, &expanded, &env_vars) {
            Ok((_, p)) => p,
            Err(e) => format!("ERROR: {e}"),
        };
        emit(RunnerEvent::TargetOutput {
            run_id,
            target_id: target_id.clone(),
            line: LogLine {
                stream: LogStream::System,
                text: format!("[DRY RUN] cwd: {}", target.abs_path.display()),
            },
        });
        emit(RunnerEvent::TargetOutput {
            run_id,
            target_id: target_id.clone(),
            line: LogLine {
                stream: LogStream::System,
                text: format!("[DRY RUN] cmd: {preview}"),
            },
        });
        let status = TargetStatus::Succeeded;
        emit(RunnerEvent::TargetFinished {
            run_id,
            target_id,
            status,
            duration: started.elapsed(),
        });
        return status;
    }

    let emit_line = Arc::clone(&emit);
    let tid_line = target_id.clone();
    let res = spawn_streaming(
        &target.abs_path,
        shell,
        &expanded,
        &env_vars,
        Arc::clone(&cancel_flag),
        move |line| {
            emit_line(RunnerEvent::TargetOutput {
                run_id,
                target_id: tid_line.clone(),
                line,
            });
        },
    );

    let status = match res {
        Ok(Some(0)) => TargetStatus::Succeeded,
        Ok(Some(code)) => TargetStatus::Failed(code),
        Ok(None) => {
            if cancel_flag.load(Ordering::Relaxed) {
                TargetStatus::Cancelled
            } else {
                TargetStatus::Failed(-1)
            }
        }
        Err(err) => {
            emit(RunnerEvent::TargetOutput {
                run_id,
                target_id: target_id.clone(),
                line: LogLine {
                    stream: LogStream::Stderr,
                    text: format!("Failed to launch command: {err}"),
                },
            });
            TargetStatus::Failed(-1)
        }
    };

    emit(RunnerEvent::TargetFinished {
        run_id,
        target_id,
        status,
        duration: started.elapsed(),
    });
    status
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::{BranchState, InitState};

    fn make_target(id: &str, name: &str, tracked: Option<&str>) -> ForeachTarget {
        ForeachTarget {
            id: id.into(),
            name: name.into(),
            sm_path: id.into(),
            abs_path: PathBuf::from(format!("/repo/{id}")),
            sha1: "deadbeef".into(),
            toplevel: PathBuf::from("/repo"),
            tracked_branch: tracked.map(ToOwned::to_owned),
            is_dirty: false,
            is_detached: false,
        }
    }

    #[test]
    fn test_target_builders_env_vars_and_expand_command_edge_cases() {
        let node = SubmoduleNode {
            id: "libs/core".into(),
            name: "core-{sha1}".into(),
            rel_path: PathBuf::from("libs/core"),
            abs_path: PathBuf::from("/repo/libs/core"),
            parent_id: None,
            depth: 0,
            url: String::new(),
            tracked_branch: Some(".".into()),
            state: InitState::Clean,
            recorded_sha: "1111111".into(),
            head_sha: None,
            head_subject: None,
            branch: BranchState::Detached,
            ahead: 0,
            behind: 0,
            staged_count: 1,
            unstaged_count: 0,
            untracked_count: 0,
            pointer_staged_in_parent: false,
            children: Vec::new(),
        };
        let t = ForeachTarget::from_submodule(Path::new("/repo"), &node);
        assert_eq!(
            t.sha1, "1111111",
            "falls back to recorded_sha when head_sha is None"
        );
        assert!(t.is_dirty && t.is_detached);
        let env = t.env_vars();
        assert_eq!(env.get("tracked_branch").map(String::as_str), Some("main"));
        // Single-pass expansion must NOT double-expand `{sha1}` inside `name`
        let expanded = t.expand_command(
            "echo {name} {sm_path} {displaypath} {sha1} {tracked_branch} {unknown} {",
        );
        assert_eq!(
            expanded,
            "echo core-{sha1} libs/core libs/core 1111111 main {unknown} {"
        );

        let root = ForeachTarget::from_root(Path::new("/repo"), "app", "abc1234")
            .with_root_flags(true, false);
        assert_eq!(root.id, ".");
        assert!(root.is_dirty && !root.is_detached);
    }

    #[test]
    fn test_foreach_run_state_lifecycle_and_ring_buffer_caps() {
        let req = ForeachRequest {
            run_id: 42,
            command: "git status".into(),
            shell: ShellMode::DirectGit,
            targets: vec![
                make_target("a", "a", Some("main")),
                make_target("b", "b", None),
            ],
            mode: ExecutionMode::Parallel { max_workers: 2 },
            dry_run: false,
        };
        let mut st = ForeachRunState::new(&req);
        assert!(st.is_running());

        st.apply_event(RunnerEvent::TargetStarted {
            run_id: 42,
            target_id: "a".into(),
        });
        for i in 0..(MAX_TARGET_LOG_LINES + 25) {
            st.apply_event(RunnerEvent::TargetOutput {
                run_id: 42,
                target_id: "a".into(),
                line: LogLine {
                    stream: LogStream::Stdout,
                    text: format!("line-{i}"),
                },
            });
        }
        assert_eq!(st.targets[0].lines.len(), MAX_TARGET_LOG_LINES);
        assert_eq!(st.targets[0].truncated_lines, 25);
        assert_eq!(st.targets[0].lines.front().unwrap().text, "line-25");
        assert_eq!(
            st.targets[0].lines.back().unwrap().text,
            format!("line-{}", MAX_TARGET_LOG_LINES + 24)
        );

        for i in 0..(MAX_COMBINED_LOG_LINES + 10) {
            st.apply_event(RunnerEvent::TargetOutput {
                run_id: 42,
                target_id: "b".into(),
                line: LogLine {
                    stream: LogStream::Stderr,
                    text: format!("c-{i}"),
                },
            });
        }
        assert_eq!(st.combined_log.len(), MAX_COMBINED_LOG_LINES);

        st.apply_event(RunnerEvent::TargetFinished {
            run_id: 42,
            target_id: "a".into(),
            status: TargetStatus::Succeeded,
            duration: Duration::from_millis(12),
        });
        st.apply_event(RunnerEvent::TargetFinished {
            run_id: 42,
            target_id: "b".into(),
            status: TargetStatus::Failed(1),
            duration: Duration::from_millis(20),
        });
        st.apply_event(RunnerEvent::RunCompleted { run_id: 42 });

        assert!(!st.is_running());
        let counts = st.counts();
        assert_eq!(counts.passed, 1);
        assert_eq!(counts.failed, 1);
    }

    #[test]
    fn test_execute_foreach_dry_run_and_precancelled() {
        let tmp = tempfile::tempdir().unwrap();
        let sub_dir = tmp.path().join("libs").join("a");
        std::fs::create_dir_all(sub_dir.join(".git")).unwrap();
        let mut t = make_target("libs/a", "a", Some("dev"));
        t.abs_path = sub_dir;

        let req = ForeachRequest {
            run_id: 7,
            command: "git checkout {tracked_branch}".into(),
            shell: ShellMode::DirectGit,
            targets: vec![t.clone()],
            mode: ExecutionMode::Sequential {
                stop_on_error: true,
            },
            dry_run: true,
        };
        let mut st = ForeachRunState::new(&req);
        let events = Arc::new(Mutex::new(Vec::new()));
        let ev_cb = Arc::clone(&events);
        execute_foreach(
            req,
            Arc::new(AtomicBool::new(false)),
            Arc::new(move |e| {
                ev_cb.lock().unwrap().push(e);
            }),
        );
        for ev in events.lock().unwrap().drain(..) {
            st.apply_event(ev);
        }
        assert!(!st.is_running());
        assert_eq!(st.targets[0].status, TargetStatus::Succeeded);
        assert!(
            st.targets[0]
                .lines
                .iter()
                .any(|l| l.text.contains("git checkout dev"))
        );

        // Pre-cancelled run marks target Cancelled without spawning
        let req2 = ForeachRequest {
            run_id: 8,
            command: "git status".into(),
            shell: ShellMode::DirectGit,
            targets: vec![t],
            mode: ExecutionMode::Sequential {
                stop_on_error: false,
            },
            dry_run: false,
        };
        let mut st2 = ForeachRunState::new(&req2);
        let events2 = Arc::new(Mutex::new(Vec::new()));
        let ev_cb2 = Arc::clone(&events2);
        execute_foreach(
            req2,
            Arc::new(AtomicBool::new(true)),
            Arc::new(move |e| {
                ev_cb2.lock().unwrap().push(e);
            }),
        );
        for ev in events2.lock().unwrap().drain(..) {
            st2.apply_event(ev);
        }
        assert!(!st2.is_running());
        assert_eq!(st2.targets[0].status, TargetStatus::Cancelled);
    }
}
