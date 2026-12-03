use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use subflow::config::{
    AppConfig, StepCondition, SubmoduleGroup, WorkflowPipeline, WorkflowStep, normalize_repo_key,
};
use subflow::git::{LogLine, LogStream, ShellMode};
use subflow::runner::pipeline::{PipelineEvent, PipelineRequest, PipelineRunState, StepStatus};
use subflow::runner::{
    ExecutionMode, ForeachRequest, ForeachRunState, ForeachTarget, MAX_COMBINED_LOG_LINES,
    MAX_TARGET_LOG_LINES, RunnerEvent, TargetStatus, run_foreach_blocking,
};
use subflow::watcher::{RepoWatcher, should_ignore_path};
use tempfile::TempDir;

#[test]
fn test_expand_command_single_pass_and_dot_branch_safety() {
    let target = ForeachTarget {
        id: "libs/{sha1}".into(),
        name: "pkg-{toplevel}-{sha1}".into(),
        sm_path: "libs/{name}".into(),
        abs_path: PathBuf::from("C:/repo/libs/a"),
        sha1: "deadbeef".into(),
        toplevel: PathBuf::from("C:/repo"),
        tracked_branch: Some(".".into()),
        is_dirty: false,
        is_detached: false,
    };

    let expanded = target.expand_command("echo {name} {sm_path} {tracked_branch}");
    assert_eq!(expanded, "echo pkg-{toplevel}-{sha1} libs/{name} main");
}

#[test]
fn test_foreach_log_ring_buffer_cap_and_uninitialized_guard() {
    let tmp = TempDir::new().unwrap();
    let empty_uninit = tmp.path().join("libs/uninit");
    fs::create_dir_all(&empty_uninit).unwrap();

    let target = ForeachTarget {
        id: "libs/uninit".into(),
        name: "uninit".into(),
        sm_path: "libs/uninit".into(),
        abs_path: empty_uninit,
        sha1: "0000000".into(),
        toplevel: tmp.path().to_path_buf(),
        tracked_branch: None,
        is_dirty: false,
        is_detached: false,
    };

    // Running foreach on empty dir without `.git` fails cleanly with uninitialized message
    let req = ForeachRequest {
        run_id: 1,
        command: "git status".into(),
        shell: ShellMode::DirectGit,
        targets: vec![target.clone()],
        mode: ExecutionMode::Sequential {
            stop_on_error: true,
        },
        dry_run: false,
    };
    let res = run_foreach_blocking(req.clone());
    assert!(res.targets[0].status.is_failed());
    assert!(
        res.targets[0]
            .lines
            .iter()
            .any(|l| l.text.contains("uninitialized"))
    );

    // Ring buffer caps target and combined logs cleanly on 20,000 lines
    let mut state = ForeachRunState::new(&req);
    for i in 0..20_000 {
        state.apply_event(RunnerEvent::TargetOutput {
            run_id: 1,
            target_id: "libs/uninit".into(),
            line: LogLine {
                stream: LogStream::Stdout,
                text: format!("line {i}"),
            },
        });
    }
    assert_eq!(state.targets[0].lines.len(), MAX_TARGET_LOG_LINES);
    assert_eq!(
        state.targets[0].truncated_lines,
        20_000 - MAX_TARGET_LOG_LINES
    );
    assert_eq!(state.combined_log.len(), MAX_COMBINED_LOG_LINES);
    assert_eq!(
        state.combined_truncated_lines,
        20_000 - MAX_COMBINED_LOG_LINES
    );
    assert_eq!(state.targets[0].lines.back().unwrap().text, "line 19999");
}

#[test]
fn test_pipeline_skipped_step_finalizes_timers_and_targets() {
    let target = ForeachTarget {
        id: "libs/a".into(),
        name: "a".into(),
        sm_path: "libs/a".into(),
        abs_path: PathBuf::from("/tmp/a"),
        sha1: "abc".into(),
        toplevel: PathBuf::from("/tmp"),
        tracked_branch: None,
        is_dirty: false,
        is_detached: false,
    };
    let req = PipelineRequest {
        run_id: 7,
        pipeline: WorkflowPipeline {
            id: "p".into(),
            name: "Test Pipe".into(),
            description: String::new(),
            steps: vec![
                WorkflowStep {
                    name: "Step 1".into(),
                    command: "git status".into(),
                    shell: ShellMode::DirectGit,
                    parallel: false,
                    stop_on_error: true,
                    condition: StepCondition::Always,
                    continue_on_step_failure: false,
                },
                WorkflowStep {
                    name: "Step 2".into(),
                    command: "git status".into(),
                    shell: ShellMode::DirectGit,
                    parallel: false,
                    stop_on_error: true,
                    condition: StepCondition::Always,
                    continue_on_step_failure: false,
                },
            ],
            builtin: false,
        },
        targets: vec![target],
        max_workers: 2,
        dry_run: false,
    };

    let mut state = PipelineRunState::new(&req);
    state.apply_event(PipelineEvent::StepStarted {
        run_id: 7,
        step_idx: 0,
    });
    state.apply_event(PipelineEvent::StepFinished {
        run_id: 7,
        step_idx: 0,
        status: StepStatus::Failed,
    });
    state.apply_event(PipelineEvent::StepFinished {
        run_id: 7,
        step_idx: 1,
        status: StepStatus::Skipped,
    });
    state.apply_event(PipelineEvent::PipelineCompleted { run_id: 7 });

    assert!(!state.is_running());
    assert!(!state.steps[1].foreach_state.is_running());
    assert!(state.steps[1].foreach_state.finished_at.is_some());
    assert_eq!(state.steps[1].foreach_state.elapsed(), Duration::ZERO);
    assert_eq!(
        state.steps[1].foreach_state.targets[0].status,
        TargetStatus::Skipped
    );
}

#[test]
fn test_watcher_deep_git_ignore_src_bin_and_drop_safety() {
    assert!(should_ignore_path(Path::new(
        "repo/.git/modules/libs/core/objects/ab/cdef"
    )));
    assert!(should_ignore_path(Path::new(
        "repo/.git/modules/a/modules/b/logs/HEAD"
    )));
    assert!(should_ignore_path(Path::new("repo/.git/FETCH_HEAD")));
    assert!(should_ignore_path(Path::new(
        "repo/.git/modules/core/FETCH_HEAD"
    )));
    assert!(
        !should_ignore_path(Path::new("repo/src/bin/tool.rs")),
        "src/bin/ Rust binaries must NOT be ignored"
    );
    assert!(should_ignore_path(Path::new("repo/bin/Debug/app.dll")));

    // Live watcher behavior: fires on real edits, suppresses when paused, ignores .git/objects, and stops on Drop
    let tmp = TempDir::new().unwrap();
    let objects_dir = tmp.path().join(".git").join("objects");
    fs::create_dir_all(&objects_dir).unwrap();
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_cb = Arc::clone(&hits);
    let watcher = RepoWatcher::start(tmp.path().to_path_buf(), move || {
        hits_cb.fetch_add(1, Ordering::SeqCst);
        let _ = tx.send(());
    })
    .unwrap();

    // 1. Burst of edits on tracked files fires debounced callback
    for i in 0..3 {
        fs::write(tmp.path().join(format!("edit_{i}.txt")), format!("v{i}")).unwrap();
    }
    rx.recv_timeout(Duration::from_secs(4))
        .expect("live watcher must fire callback after file edit");
    // Drain any trailing event from the initial burst
    while rx.recv_timeout(Duration::from_millis(100)).is_ok() {}

    // 2. Ignored `.git/objects` edits do not trigger extra callbacks
    fs::write(objects_dir.join("dummy_obj"), "ignored").unwrap();
    assert!(
        rx.recv_timeout(Duration::from_millis(900)).is_err(),
        "ignored .git/objects write must not trigger watcher callback"
    );

    // 3. Paused watcher suppresses callbacks, and Drop never fires after drop
    watcher.set_paused(true);
    fs::write(tmp.path().join("paused_edit.txt"), "1").unwrap();
    assert!(
        rx.recv_timeout(Duration::from_millis(900)).is_err(),
        "paused watcher must not trigger callback"
    );
    drop(watcher);
    let count_at_drop = hits.load(Ordering::SeqCst);
    assert!(
        rx.recv_timeout(Duration::from_millis(750)).is_err(),
        "dropped watcher must not fire"
    );
    assert_eq!(
        hits.load(Ordering::SeqCst),
        count_at_drop,
        "watcher must never invoke callback after Drop"
    );
}

#[test]
fn test_config_corrupt_backup_partial_json_windows_keys_and_dismissed_builtins() {
    let tmp = TempDir::new().unwrap();
    let cfg_path = tmp.path().join("config.json");

    // 1. Corrupt JSON creates `.corrupt.<ts>.bak` and returns defaults
    fs::write(&cfg_path, "{ not valid json !!!").unwrap();
    let loaded_corrupt = AppConfig::load_from(&cfg_path);
    assert!(!loaded_corrupt.presets.is_empty());
    let has_bak = fs::read_dir(tmp.path())
        .unwrap()
        .flatten()
        .any(|e| e.file_name().to_string_lossy().contains(".corrupt."));
    assert!(has_bak, "corrupt config must be backed up");

    // 2. Partial JSON preserves existing fields via #[serde(default)]
    fs::write(
        &cfg_path,
        r#"{"default_concurrency": 8, "live_watch_enabled": false}"#,
    )
    .unwrap();
    let partial = AppConfig::load_from(&cfg_path);
    assert_eq!(partial.default_concurrency, 8);
    assert!(!partial.live_watch_enabled);
    assert!(!partial.presets.is_empty());

    // 3. Built-in deletion stays dismissed across reload, while non-dismissed built-ins still merge
    let mut cfg = AppConfig::default();
    let first_builtin_id = cfg.presets[0].id.clone();
    cfg.delete_preset(&first_builtin_id);
    cfg.save_to(&cfg_path).unwrap();
    let reloaded = AppConfig::load_from(&cfg_path);
    assert!(
        !reloaded.presets.iter().any(|p| p.id == first_builtin_id),
        "deleted built-in preset must not resurrect on reload"
    );
    assert!(reloaded.dismissed_builtins.contains(&first_builtin_id));

    // 4. Windows path normalization deduplicates recent_repos and matches repo_groups
    let mut cfg2 = AppConfig::default();
    cfg2.upsert_group(
        Path::new(r"C:\Dev\MyRepo\"),
        SubmoduleGroup {
            name: "core".into(),
            member_ids: vec!["libs/a".into()],
        },
    );
    #[cfg(windows)]
    {
        assert_eq!(
            normalize_repo_key(Path::new(r"\\?\C:\Dev\MyRepo\")),
            normalize_repo_key(Path::new("c:/dev/myrepo"))
        );
        assert_eq!(cfg2.groups_for_repo(Path::new("c:/dev/myrepo")).len(), 1);
        assert_eq!(
            cfg2.groups_for_repo(Path::new(r"\\?\C:\Dev\MyRepo")).len(),
            1
        );
    }
    #[cfg(not(windows))]
    {
        assert_eq!(
            normalize_repo_key(Path::new("/tmp/myrepo/")),
            normalize_repo_key(Path::new("/tmp/myrepo"))
        );
    }
    cfg2.push_recent_repo(PathBuf::from(r"C:\Dev\MyRepo\"));
    cfg2.push_recent_repo(PathBuf::from("c:/dev/myrepo"));
    cfg2.push_recent_repo(PathBuf::from(r"\\?\C:\Dev\MyRepo"));
    #[cfg(windows)]
    assert_eq!(
        cfg2.recent_repos.len(),
        1,
        "Windows path variants must deduplicate in recent_repos: {:?}",
        cfg2.recent_repos
    );
}
