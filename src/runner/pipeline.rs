use crate::config::{StepCondition, WorkflowPipeline, WorkflowStep};
use crate::runner::{
    ExecutionMode, ForeachRequest, ForeachRunState, ForeachTarget, RunnerEvent, TargetStatus,
    execute_foreach,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepStatus {
    Pending,
    Running,
    Succeeded,
    Failed,
    Skipped,
    Cancelled,
}

impl StepStatus {
    pub fn label(self) -> &'static str {
        match self {
            StepStatus::Pending => "Pending",
            StepStatus::Running => "Running",
            StepStatus::Succeeded => "OK",
            StepStatus::Failed => "Failed",
            StepStatus::Skipped => "Skipped",
            StepStatus::Cancelled => "Cancelled",
        }
    }
}

#[derive(Debug, Clone)]
pub struct PipelineRequest {
    pub run_id: u64,
    pub pipeline: WorkflowPipeline,
    pub targets: Vec<ForeachTarget>,
    pub max_workers: usize,
    pub dry_run: bool,
}

#[derive(Debug, Clone)]
pub struct StepRunState {
    pub step: WorkflowStep,
    pub status: StepStatus,
    pub foreach_state: ForeachRunState,
}

#[derive(Debug, Clone)]
pub struct PipelineRunState {
    pub run_id: u64,
    pub pipeline_name: String,
    pub dry_run: bool,
    pub started_at: Instant,
    pub finished_at: Option<Instant>,
    pub active_step_idx: usize,
    pub steps: Vec<StepRunState>,
}

#[derive(Debug, Clone)]
pub enum PipelineEvent {
    StepStarted {
        run_id: u64,
        step_idx: usize,
    },
    StepRunnerEvent {
        run_id: u64,
        step_idx: usize,
        event: RunnerEvent,
    },
    StepFinished {
        run_id: u64,
        step_idx: usize,
        status: StepStatus,
    },
    PipelineCompleted {
        run_id: u64,
    },
}

pub fn filter_targets_for_condition(
    targets: &[ForeachTarget],
    condition: StepCondition,
) -> Vec<ForeachTarget> {
    targets
        .iter()
        .filter(|t| match condition {
            StepCondition::Always => true,
            StepCondition::CleanOnly => !t.is_dirty,
            StepCondition::DirtyOnly => t.is_dirty,
            StepCondition::DetachedOnly => t.is_detached,
        })
        .cloned()
        .collect()
}

fn step_request(req: &PipelineRequest, step_idx: usize, step: &WorkflowStep) -> ForeachRequest {
    let step_targets = filter_targets_for_condition(&req.targets, step.condition);
    let mode = if step.parallel {
        ExecutionMode::Parallel {
            max_workers: req.max_workers.max(1),
        }
    } else {
        ExecutionMode::Sequential {
            stop_on_error: step.stop_on_error,
        }
    };
    ForeachRequest {
        run_id: step_run_id(req.run_id, step_idx),
        command: step.command.clone(),
        shell: step.shell,
        targets: step_targets,
        mode,
        dry_run: req.dry_run,
    }
}

fn step_run_id(pipeline_run_id: u64, step_idx: usize) -> u64 {
    pipeline_run_id
        .saturating_mul(1000)
        .saturating_add(step_idx as u64)
}

impl PipelineRunState {
    pub fn new(req: &PipelineRequest) -> Self {
        let steps = req
            .pipeline
            .steps
            .iter()
            .enumerate()
            .map(|(idx, step)| {
                let sreq = step_request(req, idx, step);
                StepRunState {
                    step: step.clone(),
                    status: StepStatus::Pending,
                    foreach_state: ForeachRunState::new(&sreq),
                }
            })
            .collect();

        Self {
            run_id: req.run_id,
            pipeline_name: req.pipeline.name.clone(),
            dry_run: req.dry_run,
            started_at: Instant::now(),
            finished_at: None,
            active_step_idx: 0,
            steps,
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

    pub fn apply_event(&mut self, event: PipelineEvent) {
        match event {
            PipelineEvent::StepStarted { run_id, step_idx } if run_id == self.run_id => {
                if let Some(st) = self.steps.get_mut(step_idx) {
                    st.status = StepStatus::Running;
                    st.foreach_state.started_at = Instant::now();
                    st.foreach_state.finished_at = None;
                    self.active_step_idx = step_idx;
                }
            }
            PipelineEvent::StepRunnerEvent {
                run_id,
                step_idx,
                event,
            } if run_id == self.run_id => {
                if let Some(st) = self.steps.get_mut(step_idx) {
                    st.foreach_state.apply_event(event);
                }
            }
            PipelineEvent::StepFinished {
                run_id,
                step_idx,
                status,
            } if run_id == self.run_id => {
                if let Some(st) = self.steps.get_mut(step_idx) {
                    let never_started = st.status == StepStatus::Pending;
                    st.status = status;

                    let fallback_target_status = if status == StepStatus::Cancelled {
                        TargetStatus::Cancelled
                    } else {
                        TargetStatus::Skipped
                    };
                    for target in &mut st.foreach_state.targets {
                        if target.status == TargetStatus::Queued {
                            target.status = fallback_target_status;
                        }
                    }

                    if st.foreach_state.finished_at.is_none() {
                        st.foreach_state.finished_at = Some(if never_started {
                            st.foreach_state.started_at
                        } else {
                            Instant::now()
                        });
                    }
                }
            }
            PipelineEvent::PipelineCompleted { run_id } if run_id == self.run_id => {
                self.finished_at = Some(Instant::now());
            }
            _ => {}
        }
    }

    pub fn format_all_logs(&self) -> String {
        let mut out = format!("=== Workflow: {} ===\n\n", self.pipeline_name);
        for (idx, st) in self.steps.iter().enumerate() {
            out.push_str(&format!(
                "--- Step {}: {} [{}] ---\n",
                idx + 1,
                st.step.name,
                st.status.label()
            ));
            out.push_str(&st.foreach_state.format_all_logs());
            out.push('\n');
        }
        out
    }
}

/// Spawn a multi-step workflow pipeline on a background thread.
pub fn start_pipeline<F>(req: PipelineRequest, emit: F) -> Arc<AtomicBool>
where
    F: Fn(PipelineEvent) + Send + Sync + 'static,
{
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_clone = Arc::clone(&cancel);
    let emit = Arc::new(emit);

    thread::spawn(move || {
        execute_pipeline(req, cancel_clone, emit);
    });

    cancel
}

/// Execute a multi-step pipeline synchronously (ideal for automated integration tests).
pub fn run_pipeline_blocking(req: PipelineRequest) -> PipelineRunState {
    let mut state = PipelineRunState::new(&req);
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    execute_pipeline(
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

fn execute_pipeline<F>(req: PipelineRequest, cancel_flag: Arc<AtomicBool>, emit: Arc<F>)
where
    F: Fn(PipelineEvent) + Send + Sync + 'static,
{
    let run_id = req.run_id;
    let mut halted = false;

    for (idx, step) in req.pipeline.steps.iter().enumerate() {
        if cancel_flag.load(Ordering::Relaxed) {
            emit(PipelineEvent::StepFinished {
                run_id,
                step_idx: idx,
                status: StepStatus::Cancelled,
            });
            continue;
        }
        if halted {
            emit(PipelineEvent::StepFinished {
                run_id,
                step_idx: idx,
                status: StepStatus::Skipped,
            });
            continue;
        }

        let sreq = step_request(&req, idx, step);
        if sreq.targets.is_empty() {
            emit(PipelineEvent::StepFinished {
                run_id,
                step_idx: idx,
                status: StepStatus::Skipped,
            });
            continue;
        }

        emit(PipelineEvent::StepStarted {
            run_id,
            step_idx: idx,
        });

        let any_failed = Arc::new(AtomicBool::new(false));
        let any_failed_cb = Arc::clone(&any_failed);
        let emit_step = Arc::clone(&emit);

        execute_foreach(
            sreq,
            Arc::clone(&cancel_flag),
            Arc::new(move |rev| {
                if let RunnerEvent::TargetFinished { status, .. } = &rev
                    && status.is_failed()
                {
                    any_failed_cb.store(true, Ordering::Relaxed);
                }
                emit_step(PipelineEvent::StepRunnerEvent {
                    run_id,
                    step_idx: idx,
                    event: rev,
                });
            }),
        );

        let step_status = if cancel_flag.load(Ordering::Relaxed) {
            StepStatus::Cancelled
        } else if any_failed.load(Ordering::Relaxed) {
            if !step.continue_on_step_failure {
                halted = true;
            }
            StepStatus::Failed
        } else {
            StepStatus::Succeeded
        };

        emit(PipelineEvent::StepFinished {
            run_id,
            step_idx: idx,
            status: step_status,
        });
    }

    emit(PipelineEvent::PipelineCompleted { run_id });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::ShellMode;
    use std::path::PathBuf;
    use std::sync::Mutex;

    fn sample_target(id: &str, dirty: bool, detached: bool) -> ForeachTarget {
        ForeachTarget {
            id: id.into(),
            name: id.into(),
            sm_path: id.into(),
            abs_path: PathBuf::from(format!("/repo/{id}")),
            sha1: "aaaaaaa".into(),
            toplevel: PathBuf::from("/repo"),
            tracked_branch: Some("main".into()),
            is_dirty: dirty,
            is_detached: detached,
        }
    }

    fn sample_step(name: &str, condition: StepCondition) -> WorkflowStep {
        WorkflowStep {
            name: name.into(),
            command: "git status -sb".into(),
            shell: ShellMode::DirectGit,
            parallel: true,
            stop_on_error: false,
            condition,
            continue_on_step_failure: false,
        }
    }

    #[test]
    fn test_step_status_labels_and_condition_filtering() {
        assert_eq!(StepStatus::Pending.label(), "Pending");
        assert_eq!(StepStatus::Running.label(), "Running");
        assert_eq!(StepStatus::Succeeded.label(), "OK");
        assert_eq!(StepStatus::Failed.label(), "Failed");
        assert_eq!(StepStatus::Skipped.label(), "Skipped");
        assert_eq!(StepStatus::Cancelled.label(), "Cancelled");

        let targets = vec![
            sample_target("clean", false, false),
            sample_target("dirty", true, false),
            sample_target("detached", false, true),
        ];
        assert_eq!(
            filter_targets_for_condition(&targets, StepCondition::Always).len(),
            3
        );
        assert_eq!(
            filter_targets_for_condition(&targets, StepCondition::CleanOnly).len(),
            2
        );
        assert_eq!(
            filter_targets_for_condition(&targets, StepCondition::DirtyOnly).len(),
            1
        );
        assert_eq!(
            filter_targets_for_condition(&targets, StepCondition::DetachedOnly).len(),
            1
        );
    }

    #[test]
    fn test_execute_pipeline_dry_run_skips_empty_condition_and_handles_cancel() {
        let tmp = tempfile::tempdir().unwrap();
        let clean_dir = tmp.path().join("clean");
        std::fs::create_dir_all(clean_dir.join(".git")).unwrap();
        let mut clean_target = sample_target("clean", false, false);
        clean_target.abs_path = clean_dir;

        let pipeline = WorkflowPipeline {
            id: "wf-test".into(),
            name: "Test Pipeline".into(),
            description: String::new(),
            steps: vec![
                sample_step("Always Step", StepCondition::Always),
                sample_step("Dirty Only Step", StepCondition::DirtyOnly),
            ],
            builtin: false,
        };
        let req = PipelineRequest {
            run_id: 10,
            pipeline: pipeline.clone(),
            targets: vec![clean_target.clone()],
            max_workers: 2,
            dry_run: true,
        };

        let mut st = PipelineRunState::new(&req);
        let events = Arc::new(Mutex::new(Vec::new()));
        let cb = Arc::clone(&events);
        execute_pipeline(
            req,
            Arc::new(AtomicBool::new(false)),
            Arc::new(move |e| {
                cb.lock().unwrap().push(e);
            }),
        );
        for ev in events.lock().unwrap().drain(..) {
            st.apply_event(ev);
        }
        assert!(!st.is_running());
        assert_eq!(st.steps[0].status, StepStatus::Succeeded);
        assert_eq!(st.steps[1].status, StepStatus::Skipped);

        // Pre-cancelled pipeline cancels all steps cleanly
        let req2 = PipelineRequest {
            run_id: 11,
            pipeline,
            targets: vec![clean_target],
            max_workers: 2,
            dry_run: false,
        };
        let mut st2 = PipelineRunState::new(&req2);
        let events2 = Arc::new(Mutex::new(Vec::new()));
        let cb2 = Arc::clone(&events2);
        execute_pipeline(
            req2,
            Arc::new(AtomicBool::new(true)),
            Arc::new(move |e| {
                cb2.lock().unwrap().push(e);
            }),
        );
        for ev in events2.lock().unwrap().drain(..) {
            st2.apply_event(ev);
        }
        assert!(!st2.is_running());
        assert_eq!(st2.steps[0].status, StepStatus::Cancelled);
        assert_eq!(st2.steps[1].status, StepStatus::Cancelled);
    }
}
