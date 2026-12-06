use crate::git::ShellMode;
use chrono::{DateTime, Utc};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};

const MAX_RECENT_REPOS: usize = 15;
const MAX_HISTORY_ENTRIES: usize = 50;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandPreset {
    pub id: String,
    pub name: String,
    pub description: String,
    pub command: String,
    pub shell: ShellMode,
    pub parallel: bool,
    pub stop_on_error: bool,
    pub requires_confirmation: bool,
    #[serde(default)]
    pub builtin: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum StepCondition {
    #[default]
    Always,
    CleanOnly,
    DirtyOnly,
    DetachedOnly,
}

impl StepCondition {
    pub const ALL: [StepCondition; 4] = [
        StepCondition::Always,
        StepCondition::CleanOnly,
        StepCondition::DirtyOnly,
        StepCondition::DetachedOnly,
    ];

    pub fn label(self) -> &'static str {
        match self {
            StepCondition::Always => "Always",
            StepCondition::CleanOnly => "Clean only",
            StepCondition::DirtyOnly => "Dirty only",
            StepCondition::DetachedOnly => "Detached only",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowStep {
    pub name: String,
    pub command: String,
    pub shell: ShellMode,
    pub parallel: bool,
    pub stop_on_error: bool,
    #[serde(default)]
    pub condition: StepCondition,
    #[serde(default)]
    pub continue_on_step_failure: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowPipeline {
    pub id: String,
    pub name: String,
    pub description: String,
    pub steps: Vec<WorkflowStep>,
    #[serde(default)]
    pub builtin: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubmoduleGroup {
    pub name: String,
    pub member_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub command: String,
    pub shell: ShellMode,
    pub timestamp: DateTime<Utc>,
    pub target_count: usize,
}

fn default_shell() -> ShellMode {
    ShellMode::DirectGit
}

fn default_concurrency() -> usize {
    4
}

fn default_true() -> bool {
    true
}

#[cfg(windows)]
fn expand_windows_short_path(path: &Path) -> Option<PathBuf> {
    if !path.to_string_lossy().contains('~') {
        return None;
    }
    if let Ok(canon) = std::fs::canonicalize(path) {
        return Some(canon);
    }
    // Fall back to canonicalizing the nearest existing ancestor (e.g., deleted/prunable worktree inside %TEMP%).
    let mut tail = Vec::new();
    let mut cur = path;
    while let Some(name) = cur.file_name() {
        tail.push(name.to_os_string());
        let Some(parent) = cur.parent() else {
            break;
        };
        if let Ok(mut canon) = std::fs::canonicalize(parent) {
            for comp in tail.into_iter().rev() {
                canon.push(comp);
            }
            return Some(canon);
        }
        cur = parent;
    }
    None
}

/// Produce a canonical repo lookup key (stripping `\\?\` verbatim prefixes, normalizing separators
/// and trailing slashes, expanding Windows 8.3 short names when `~` is present, and lowercasing on Windows).
pub fn normalize_repo_key(path: &Path) -> PathBuf {
    #[cfg(windows)]
    let expanded = expand_windows_short_path(path);
    #[cfg(windows)]
    let effective = expanded.as_deref().unwrap_or(path);
    #[cfg(not(windows))]
    let effective = path;

    let raw = effective.to_string_lossy();
    let stripped = raw
        .strip_prefix(r"\\?\")
        .or_else(|| raw.strip_prefix("//?/"))
        .unwrap_or(&raw);

    #[cfg(windows)]
    {
        let mut s = stripped.replace('/', "\\");
        while s.len() > 3 && s.ends_with('\\') {
            s.pop();
        }
        PathBuf::from(s.to_ascii_lowercase())
    }
    #[cfg(not(windows))]
    {
        let mut s = stripped.replace('\\', "/");
        while s.len() > 1 && s.ends_with('/') {
            s.pop();
        }
        #[cfg(target_os = "macos")]
        if let Some(rest) = s.strip_prefix("/private/")
            && (rest == "var"
                || rest.starts_with("var/")
                || rest == "tmp"
                || rest.starts_with("tmp/")
                || rest == "etc"
                || rest.starts_with("etc/"))
        {
            s = format!("/{rest}");
        }
        PathBuf::from(s)
    }
}

fn clean_display_repo_path(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    let stripped = raw
        .strip_prefix(r"\\?\")
        .or_else(|| raw.strip_prefix("//?/"))
        .unwrap_or(&raw);
    #[cfg(windows)]
    {
        let mut s = stripped.replace('/', "\\");
        while s.len() > 3 && s.ends_with('\\') {
            s.pop();
        }
        PathBuf::from(s)
    }
    #[cfg(not(windows))]
    {
        let mut s = stripped.replace('\\', "/");
        while s.len() > 1 && s.ends_with('/') {
            s.pop();
        }
        #[cfg(target_os = "macos")]
        if let Some(rest) = s.strip_prefix("/private/")
            && (rest == "var"
                || rest.starts_with("var/")
                || rest == "tmp"
                || rest.starts_with("tmp/")
                || rest == "etc"
                || rest.starts_with("etc/"))
        {
            s = format!("/{rest}");
        }
        PathBuf::from(s)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ThemeMode {
    #[default]
    ObsidianDark,
    CrispLight,
    HighContrast,
}

impl ThemeMode {
    pub const ALL: [ThemeMode; 3] = [
        ThemeMode::ObsidianDark,
        ThemeMode::CrispLight,
        ThemeMode::HighContrast,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ThemeMode::ObsidianDark => "Obsidian Dark",
            ThemeMode::CrispLight => "Crisp Light",
            ThemeMode::HighContrast => "High Contrast",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitTemplate {
    pub id: String,
    pub name: String,
    pub body: String,
}

pub fn default_commit_templates() -> Vec<CommitTemplate> {
    vec![
        CommitTemplate {
            id: "tpl-feat".into(),
            name: "Feature (Conventional)".into(),
            body: "feat: ".into(),
        },
        CommitTemplate {
            id: "tpl-fix".into(),
            name: "Bug Fix (Conventional)".into(),
            body: "fix: ".into(),
        },
        CommitTemplate {
            id: "tpl-bump".into(),
            name: "Submodule Pointer Bump".into(),
            body: "chore(submodules): update submodule pointers".into(),
        },
    ]
}

fn default_ui_zoom() -> f32 {
    1.0
}

pub fn default_worktree_copy_patterns() -> Vec<String> {
    vec![
        ".env".into(),
        ".env.local".into(),
        ".vscode/settings.json".into(),
    ]
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeSetupHook {
    pub command: String,
    pub shell: ShellMode,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ShortcutAction {
    OpenRepo,
    CommandPalette,
    Refresh,
    Settings,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    RunForeach,
    NewTab,
    CloseTab,
    NextTab,
    TabOutput,
    TabChanges,
    TabHistory,
    TabSync,
    TabHealth,
    TabDetails,
    TabBranches,
    TabSearch,
}

impl ShortcutAction {
    pub const ALL: [ShortcutAction; 19] = [
        ShortcutAction::OpenRepo,
        ShortcutAction::CommandPalette,
        ShortcutAction::Refresh,
        ShortcutAction::Settings,
        ShortcutAction::ZoomIn,
        ShortcutAction::ZoomOut,
        ShortcutAction::ZoomReset,
        ShortcutAction::RunForeach,
        ShortcutAction::NewTab,
        ShortcutAction::CloseTab,
        ShortcutAction::NextTab,
        ShortcutAction::TabOutput,
        ShortcutAction::TabChanges,
        ShortcutAction::TabHistory,
        ShortcutAction::TabSync,
        ShortcutAction::TabHealth,
        ShortcutAction::TabDetails,
        ShortcutAction::TabBranches,
        ShortcutAction::TabSearch,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ShortcutAction::OpenRepo => "Open Repository",
            ShortcutAction::CommandPalette => "Command Palette",
            ShortcutAction::Refresh => "Refresh Snapshot",
            ShortcutAction::Settings => "Open Settings",
            ShortcutAction::ZoomIn => "Zoom In",
            ShortcutAction::ZoomOut => "Zoom Out",
            ShortcutAction::ZoomReset => "Reset Zoom",
            ShortcutAction::RunForeach => "Run Foreach Command",
            ShortcutAction::NewTab => "New Workspace Tab",
            ShortcutAction::CloseTab => "Close Workspace Tab",
            ShortcutAction::NextTab => "Next Workspace Tab",
            ShortcutAction::TabOutput => "Switch to Output Tab",
            ShortcutAction::TabChanges => "Switch to Changes Tab",
            ShortcutAction::TabHistory => "Switch to History Tab",
            ShortcutAction::TabSync => "Switch to Sync Tab",
            ShortcutAction::TabHealth => "Switch to Health Tab",
            ShortcutAction::TabDetails => "Switch to Details Tab",
            ShortcutAction::TabBranches => "Switch to Branches Tab",
            ShortcutAction::TabSearch => "Switch to Search Tab",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct KeyChord {
    #[serde(default)]
    pub ctrl: bool,
    #[serde(default)]
    pub shift: bool,
    #[serde(default)]
    pub alt: bool,
    pub key: String,
}

impl KeyChord {
    pub fn new(ctrl: bool, shift: bool, alt: bool, key: impl Into<String>) -> Self {
        Self {
            ctrl,
            shift,
            alt,
            key: key.into(),
        }
    }

    pub fn display(&self) -> String {
        let mut parts: Vec<&str> = Vec::new();
        if self.ctrl {
            parts.push("Ctrl");
        }
        if self.shift {
            parts.push("Shift");
        }
        if self.alt {
            parts.push("Alt");
        }
        let key_disp = match self.key.as_str() {
            "Comma" => ",",
            "Plus" => "+",
            "Minus" => "-",
            "Equals" => "=",
            other => other,
        };
        parts.push(key_disp);
        parts.join("+")
    }

    /// Normalized tuple used for case-insensitive conflict detection.
    pub fn normalized_key(&self) -> (bool, bool, bool, String) {
        let k = match self.key.trim().to_ascii_lowercase().as_str() {
            "," | "comma" => "comma".to_string(),
            "+" | "plus" => "plus".to_string(),
            "-" | "minus" => "minus".to_string(),
            "=" | "equals" => "equals".to_string(),
            other => other.to_string(),
        };
        (self.ctrl, self.shift, self.alt, k)
    }
}

pub fn default_keybindings() -> HashMap<ShortcutAction, KeyChord> {
    use ShortcutAction::*;
    HashMap::from([
        (OpenRepo, KeyChord::new(true, false, false, "O")),
        (CommandPalette, KeyChord::new(true, false, false, "K")),
        (Refresh, KeyChord::new(true, false, false, "R")),
        (Settings, KeyChord::new(true, false, false, "Comma")),
        (ZoomIn, KeyChord::new(true, false, false, "Plus")),
        (ZoomOut, KeyChord::new(true, false, false, "Minus")),
        (ZoomReset, KeyChord::new(true, false, false, "0")),
        (RunForeach, KeyChord::new(true, false, false, "Enter")),
        (NewTab, KeyChord::new(true, false, false, "T")),
        (CloseTab, KeyChord::new(true, false, false, "W")),
        (NextTab, KeyChord::new(true, false, false, "Tab")),
        (TabOutput, KeyChord::new(true, false, false, "1")),
        (TabChanges, KeyChord::new(true, false, false, "2")),
        (TabHistory, KeyChord::new(true, false, false, "3")),
        (TabSync, KeyChord::new(true, false, false, "4")),
        (TabHealth, KeyChord::new(true, false, false, "5")),
        (TabDetails, KeyChord::new(true, false, false, "6")),
        (TabBranches, KeyChord::new(true, false, false, "7")),
        (TabSearch, KeyChord::new(true, false, false, "8")),
    ])
}

/// Detect duplicate key chords assigned to more than one `ShortcutAction`.
pub fn find_keybinding_conflicts(
    bindings: &HashMap<ShortcutAction, KeyChord>,
) -> Vec<(ShortcutAction, ShortcutAction, KeyChord)> {
    let mut seen: HashMap<(bool, bool, bool, String), (ShortcutAction, KeyChord)> = HashMap::new();
    let mut conflicts = Vec::new();
    for action in ShortcutAction::ALL {
        if let Some(chord) = bindings.get(&action) {
            let norm = chord.normalized_key();
            if norm.3.is_empty() {
                continue;
            }
            if let Some((first_action, _)) = seen.get(&norm) {
                conflicts.push((*first_action, action, chord.clone()));
            } else {
                seen.insert(norm, (action, chord.clone()));
            }
        }
    }
    conflicts
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub recent_repos: Vec<PathBuf>,
    #[serde(default)]
    pub presets: Vec<CommandPreset>,
    #[serde(default)]
    pub workflows: Vec<WorkflowPipeline>,
    #[serde(default)]
    pub repo_groups: HashMap<PathBuf, Vec<SubmoduleGroup>>,
    #[serde(default)]
    pub history: Vec<HistoryEntry>,
    #[serde(default = "default_shell")]
    pub default_shell: ShellMode,
    #[serde(default = "default_concurrency")]
    pub default_concurrency: usize,
    #[serde(default = "default_true")]
    pub dark_mode: bool,
    #[serde(default)]
    pub theme_mode: ThemeMode,
    #[serde(default = "default_ui_zoom")]
    pub ui_zoom: f32,
    #[serde(default = "default_commit_templates")]
    pub commit_templates: Vec<CommitTemplate>,
    #[serde(default)]
    pub external_editor: String,
    #[serde(default)]
    pub worktree_copy_patterns: HashMap<PathBuf, Vec<String>>,
    #[serde(default = "default_worktree_copy_patterns")]
    pub default_worktree_copy_patterns: Vec<String>,
    #[serde(default = "default_true")]
    pub live_watch_enabled: bool,
    #[serde(default)]
    pub dismissed_builtins: HashSet<String>,
    #[serde(default)]
    pub worktree_setup_hooks: HashMap<PathBuf, WorktreeSetupHook>,
    #[serde(default = "default_keybindings")]
    pub keybindings: HashMap<ShortcutAction, KeyChord>,
    #[serde(default)]
    pub open_tabs: Vec<PathBuf>,
    #[serde(default)]
    pub active_tab_index: usize,
    #[serde(default)]
    pub verify_signatures_batch: bool,
    #[serde(default = "default_true")]
    pub diff_syntax_highlighting: bool,
    /// When `true`, `AppConfig::save()` is a no-op and background filesystem watchers are disabled.
    /// Used for hermetic screenshot automation and tests.
    #[serde(skip)]
    pub ephemeral: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            recent_repos: Vec::new(),
            presets: default_presets(),
            workflows: default_workflows(),
            repo_groups: HashMap::new(),
            history: Vec::new(),
            default_shell: ShellMode::DirectGit,
            default_concurrency: 4,
            dark_mode: true,
            theme_mode: ThemeMode::ObsidianDark,
            ui_zoom: 1.0,
            commit_templates: default_commit_templates(),
            external_editor: String::new(),
            worktree_copy_patterns: HashMap::new(),
            default_worktree_copy_patterns: default_worktree_copy_patterns(),
            live_watch_enabled: true,
            dismissed_builtins: HashSet::new(),
            worktree_setup_hooks: HashMap::new(),
            keybindings: default_keybindings(),
            open_tabs: Vec::new(),
            active_tab_index: 0,
            verify_signatures_batch: false,
            diff_syntax_highlighting: true,
            ephemeral: false,
        }
    }
}

pub fn default_presets() -> Vec<CommandPreset> {
    vec![
        CommandPreset {
            id: "builtin-fetch".into(),
            name: "Fetch All (--prune)".into(),
            description: "Fetch all remotes and prune deleted remote branches.".into(),
            command: "git fetch --all --prune".into(),
            shell: ShellMode::DirectGit,
            parallel: true,
            stop_on_error: false,
            requires_confirmation: false,
            builtin: true,
        },
        CommandPreset {
            id: "builtin-status".into(),
            name: "Short Status".into(),
            description: "Show concise branch and working-tree status.".into(),
            command: "git status -sb".into(),
            shell: ShellMode::DirectGit,
            parallel: true,
            stop_on_error: false,
            requires_confirmation: false,
            builtin: true,
        },
        CommandPreset {
            id: "builtin-checkout-pull".into(),
            name: "Checkout Tracked Branch & Pull".into(),
            description: "Checks out the branch tracked in .gitmodules (or main) and pulls latest."
                .into(),
            command: "git checkout {tracked_branch} && git pull --ff-only".into(),
            shell: ShellMode::GitBash,
            parallel: false,
            stop_on_error: true,
            requires_confirmation: false,
            builtin: true,
        },
        CommandPreset {
            id: "builtin-pull-ff".into(),
            name: "Pull (Fast-Forward Only)".into(),
            description: "Pull updates only when a fast-forward merge is possible.".into(),
            command: "git pull --ff-only".into(),
            shell: ShellMode::DirectGit,
            parallel: true,
            stop_on_error: false,
            requires_confirmation: false,
            builtin: true,
        },
        CommandPreset {
            id: "builtin-last-commit".into(),
            name: "Last Commit Summary".into(),
            description: "Print the latest commit hash, refs, and subject.".into(),
            command: "git log -1 --oneline --decorate".into(),
            shell: ShellMode::DirectGit,
            parallel: true,
            stop_on_error: false,
            requires_confirmation: false,
            builtin: true,
        },
        CommandPreset {
            id: "builtin-reset-clean".into(),
            name: "Reset Hard & Clean".into(),
            description: "DESTRUCTIVE: Discard all local modifications and untracked files.".into(),
            command: "git reset --hard && git clean -fd".into(),
            shell: ShellMode::GitBash,
            parallel: false,
            stop_on_error: true,
            requires_confirmation: true,
            builtin: true,
        },
    ]
}

pub fn default_workflows() -> Vec<WorkflowPipeline> {
    vec![
        WorkflowPipeline {
            id: "wf-sync-tracked".into(),
            name: "Sync Tracked Branches".into(),
            description: "Fetch all remotes, switch clean submodules to their tracked branch, and fast-forward pull.".into(),
            steps: vec![
                WorkflowStep {
                    name: "Fetch remotes".into(),
                    command: "git fetch --all --prune".into(),
                    shell: ShellMode::DirectGit,
                    parallel: true,
                    stop_on_error: false,
                    condition: StepCondition::Always,
                    continue_on_step_failure: false,
                },
                WorkflowStep {
                    name: "Checkout tracked branch".into(),
                    command: "git checkout {tracked_branch}".into(),
                    shell: ShellMode::DirectGit,
                    parallel: true,
                    stop_on_error: false,
                    condition: StepCondition::CleanOnly,
                    continue_on_step_failure: true,
                },
                WorkflowStep {
                    name: "Pull fast-forward".into(),
                    command: "git pull --ff-only".into(),
                    shell: ShellMode::DirectGit,
                    parallel: true,
                    stop_on_error: false,
                    condition: StepCondition::CleanOnly,
                    continue_on_step_failure: false,
                },
            ],
            builtin: true,
        },
        WorkflowPipeline {
            id: "wf-safe-stash-refresh".into(),
            name: "Safe Refresh with Stash".into(),
            description: "Stash dirty submodules, fetch & pull fast-forward across targets, then pop stashes.".into(),
            steps: vec![
                WorkflowStep {
                    name: "Stash dirty changes".into(),
                    command: "git stash push -u -m subflow-auto-stash".into(),
                    shell: ShellMode::DirectGit,
                    parallel: true,
                    stop_on_error: false,
                    condition: StepCondition::DirtyOnly,
                    continue_on_step_failure: false,
                },
                WorkflowStep {
                    name: "Fetch & pull".into(),
                    command: "git fetch --all --prune && git pull --ff-only".into(),
                    shell: ShellMode::GitBash,
                    parallel: true,
                    stop_on_error: false,
                    condition: StepCondition::Always,
                    continue_on_step_failure: true,
                },
                WorkflowStep {
                    name: "Restore stashes".into(),
                    command: "git stash pop".into(),
                    shell: ShellMode::DirectGit,
                    parallel: true,
                    stop_on_error: false,
                    condition: StepCondition::DirtyOnly,
                    continue_on_step_failure: false,
                },
            ],
            builtin: true,
        },
        WorkflowPipeline {
            id: "wf-reattach-fleet".into(),
            name: "Re-attach Detached Fleet".into(),
            description: "Fetch remotes and re-attach all detached submodules to their tracked branch.".into(),
            steps: vec![
                WorkflowStep {
                    name: "Fetch remotes".into(),
                    command: "git fetch --all --prune".into(),
                    shell: ShellMode::DirectGit,
                    parallel: true,
                    stop_on_error: false,
                    condition: StepCondition::Always,
                    continue_on_step_failure: false,
                },
                WorkflowStep {
                    name: "Re-attach detached HEADs".into(),
                    command: "git checkout {tracked_branch}".into(),
                    shell: ShellMode::DirectGit,
                    parallel: true,
                    stop_on_error: false,
                    condition: StepCondition::DetachedOnly,
                    continue_on_step_failure: false,
                },
            ],
            builtin: true,
        },
    ]
}

impl AppConfig {
    pub fn config_path() -> Option<PathBuf> {
        ProjectDirs::from("dev", "subflow", "SubFlow")
            .map(|dirs| dirs.config_dir().join("config.json"))
    }

    pub fn snapshots_dir() -> Option<PathBuf> {
        ProjectDirs::from("dev", "subflow", "SubFlow")
            .map(|dirs| dirs.config_dir().join("snapshots"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::config_path() else {
            return Self::default();
        };
        Self::load_from(&path)
    }

    pub fn load_from(path: &Path) -> Self {
        let Ok(content) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        let raw_value: serde_json::Value = match serde_json::from_str(&content) {
            Ok(val) => val,
            Err(_) => {
                // Preserve corrupt config file before returning defaults so user data isn't silently lost.
                let ts = Utc::now().format("%Y%m%d%H%M%S");
                let backup = PathBuf::from(format!("{}.corrupt.{ts}.bak", path.display()));
                let _ = std::fs::copy(path, backup);
                return Self::default();
            }
        };
        let has_explicit_theme_mode = raw_value
            .as_object()
            .is_some_and(|obj| obj.contains_key("theme_mode"));

        let mut cfg: Self = match serde_json::from_value(raw_value) {
            Ok(parsed) => parsed,
            Err(_) => {
                let ts = Utc::now().format("%Y%m%d%H%M%S");
                let backup = PathBuf::from(format!("{}.corrupt.{ts}.bak", path.display()));
                let _ = std::fs::copy(path, backup);
                return Self::default();
            }
        };

        // Migrate legacy v2 configs where `theme_mode` was absent and `dark_mode == false`.
        if !has_explicit_theme_mode && !cfg.dark_mode {
            cfg.theme_mode = ThemeMode::CrispLight;
        }
        cfg.ui_zoom = if cfg.ui_zoom.is_finite() {
            cfg.ui_zoom.clamp(0.8, 1.6)
        } else {
            1.0
        };

        // Merge any newly added built-in presets/workflows that the user hasn't explicitly dismissed.
        for dp in default_presets() {
            if !cfg.dismissed_builtins.contains(&dp.id)
                && !cfg.presets.iter().any(|p| p.id == dp.id)
            {
                cfg.presets.push(dp);
            }
        }
        for dw in default_workflows() {
            if !cfg.dismissed_builtins.contains(&dw.id)
                && !cfg.workflows.iter().any(|w| w.id == dw.id)
            {
                cfg.workflows.push(dw);
            }
        }

        // Normalize loaded `repo_groups` keys so Windows separator/casing variants match cleanly.
        let old_groups = std::mem::take(&mut cfg.repo_groups);
        for (k, groups) in old_groups {
            let norm_key = normalize_repo_key(&k);
            let entry = cfg.repo_groups.entry(norm_key).or_default();
            for g in groups {
                if let Some(existing) = entry
                    .iter_mut()
                    .find(|eg| eg.name.eq_ignore_ascii_case(&g.name))
                {
                    *existing = g;
                } else {
                    entry.push(g);
                }
            }
        }

        // Deduplicate recent_repos by normalized key while keeping clean display paths.
        let mut seen_keys = HashSet::new();
        let mut deduped = Vec::with_capacity(cfg.recent_repos.len());
        for p in cfg.recent_repos.drain(..) {
            let key = normalize_repo_key(&p);
            if seen_keys.insert(key) {
                deduped.push(clean_display_repo_path(&p));
            }
        }
        cfg.recent_repos = deduped;

        // Normalize loaded `worktree_copy_patterns` keys so Windows separator/casing variants match.
        let old_wt_patterns = std::mem::take(&mut cfg.worktree_copy_patterns);
        for (k, patterns) in old_wt_patterns {
            let norm_key = normalize_repo_key(&k);
            cfg.worktree_copy_patterns.insert(norm_key, patterns);
        }

        // Normalize loaded `worktree_setup_hooks` keys so Windows separator/casing variants match.
        let old_wt_hooks = std::mem::take(&mut cfg.worktree_setup_hooks);
        for (k, hook) in old_wt_hooks {
            let norm_key = normalize_repo_key(&k);
            cfg.worktree_setup_hooks.insert(norm_key, hook);
        }

        // Normalize & deduplicate `open_tabs` while preserving order and clamping `active_tab_index`.
        let mut seen_tab_keys = HashSet::new();
        let mut deduped_tabs = Vec::with_capacity(cfg.open_tabs.len());
        for p in cfg.open_tabs.drain(..) {
            let key = normalize_repo_key(&p);
            if seen_tab_keys.insert(key) {
                deduped_tabs.push(clean_display_repo_path(&p));
            }
        }
        cfg.open_tabs = deduped_tabs;
        if cfg.open_tabs.is_empty() {
            cfg.active_tab_index = 0;
        } else if cfg.active_tab_index >= cfg.open_tabs.len() {
            cfg.active_tab_index = cfg.open_tabs.len() - 1;
        }

        // Backfill any newly added `ShortcutAction` defaults when loading older configs.
        for (action, chord) in default_keybindings() {
            cfg.keybindings.entry(action).or_insert(chord);
        }

        if cfg.default_concurrency == 0 {
            cfg.default_concurrency = 4;
        }
        cfg
    }

    pub fn save(&self) {
        #[cfg(not(test))]
        {
            if self.ephemeral {
                return;
            }
            if let Some(path) = Self::config_path() {
                let _ = self.save_to(&path);
            }
        }
    }

    /// Atomically write config JSON via a sibling temp file + `sync_all` + `rename`.
    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        let tmp_name = format!(
            "{}.tmp.{}.{}",
            path.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("config.json"),
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap_or(0)
        );
        let tmp_path = path.with_file_name(tmp_name);

        let write_res = (|| -> std::io::Result<()> {
            let mut file = std::fs::File::create(&tmp_path)?;
            file.write_all(json.as_bytes())?;
            file.sync_all()?;
            Ok(())
        })();

        if let Err(e) = write_res {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(e);
        }

        if let Err(rename_err) = std::fs::rename(&tmp_path, path) {
            #[cfg(windows)]
            {
                // On Windows, `rename` can fail if destination exists on older filesystems; replace safely.
                if path.exists() {
                    let _ = std::fs::remove_file(path);
                    if std::fs::rename(&tmp_path, path).is_ok() {
                        return Ok(());
                    }
                }
            }
            let _ = std::fs::remove_file(&tmp_path);
            return Err(rename_err);
        }
        Ok(())
    }

    pub fn push_recent_repo(&mut self, repo: PathBuf) {
        let target_key = normalize_repo_key(&repo);
        let display = clean_display_repo_path(&repo);
        self.recent_repos
            .retain(|p| normalize_repo_key(p) != target_key);
        self.recent_repos.insert(0, display);
        self.recent_repos.truncate(MAX_RECENT_REPOS);
        self.save();
    }

    pub fn remove_recent_repo(&mut self, repo: &Path) {
        let target_key = normalize_repo_key(repo);
        let before = self.recent_repos.len();
        self.recent_repos
            .retain(|p| normalize_repo_key(p) != target_key);
        if self.recent_repos.len() != before {
            self.save();
        }
    }

    pub fn push_history(&mut self, command: String, shell: ShellMode, target_count: usize) {
        let trimmed = command.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        self.history
            .retain(|h| !(h.command == trimmed && h.shell == shell));
        self.history.insert(
            0,
            HistoryEntry {
                command: trimmed,
                shell,
                timestamp: Utc::now(),
                target_count,
            },
        );
        self.history.truncate(MAX_HISTORY_ENTRIES);
        self.save();
    }

    pub fn upsert_preset(&mut self, preset: CommandPreset) {
        self.dismissed_builtins.remove(&preset.id);
        if let Some(existing) = self.presets.iter_mut().find(|p| p.id == preset.id) {
            *existing = preset;
        } else {
            self.presets.push(preset);
        }
        self.save();
    }

    pub fn delete_preset(&mut self, id: &str) {
        let is_builtin = self.presets.iter().any(|p| p.id == id && p.builtin)
            || default_presets().iter().any(|p| p.id == id);
        if is_builtin {
            self.dismissed_builtins.insert(id.to_string());
        }
        self.presets.retain(|p| p.id != id);
        self.save();
    }

    pub fn upsert_workflow(&mut self, wf: WorkflowPipeline) {
        self.dismissed_builtins.remove(&wf.id);
        if let Some(existing) = self.workflows.iter_mut().find(|w| w.id == wf.id) {
            *existing = wf;
        } else {
            self.workflows.push(wf);
        }
        self.save();
    }

    pub fn delete_workflow(&mut self, id: &str) {
        let is_builtin = self.workflows.iter().any(|w| w.id == id && w.builtin)
            || default_workflows().iter().any(|w| w.id == id);
        if is_builtin {
            self.dismissed_builtins.insert(id.to_string());
        }
        self.workflows.retain(|w| w.id != id);
        self.save();
    }

    pub fn groups_for_repo(&self, repo_root: &Path) -> &[SubmoduleGroup] {
        let key = normalize_repo_key(repo_root);
        self.repo_groups
            .get(&key)
            .or_else(|| self.repo_groups.get(repo_root))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn upsert_group(&mut self, repo_root: &Path, group: SubmoduleGroup) {
        let key = normalize_repo_key(repo_root);
        let list = self.repo_groups.entry(key).or_default();
        if let Some(existing) = list
            .iter_mut()
            .find(|g| g.name.eq_ignore_ascii_case(&group.name))
        {
            *existing = group;
        } else {
            list.push(group);
        }
        self.save();
    }

    pub fn delete_group(&mut self, repo_root: &Path, name: &str) {
        let key = normalize_repo_key(repo_root);
        if let Some(list) = self.repo_groups.get_mut(&key) {
            list.retain(|g| !g.name.eq_ignore_ascii_case(name));
            if list.is_empty() {
                self.repo_groups.remove(&key);
            }
        }
        self.save();
    }

    pub fn set_theme_mode(&mut self, mode: ThemeMode) {
        self.theme_mode = mode;
        self.dark_mode = !matches!(mode, ThemeMode::CrispLight);
        self.save();
    }

    pub fn set_ui_zoom(&mut self, zoom: f32) {
        let clamped = if zoom.is_finite() {
            zoom.clamp(0.8, 1.6)
        } else {
            1.0
        };
        // Round to 2 decimal places to avoid floating-point drift on repeated +/- steps.
        self.ui_zoom = (clamped * 100.0).round() / 100.0;
        self.save();
    }

    pub fn upsert_commit_template(&mut self, tpl: CommitTemplate) {
        if let Some(existing) = self.commit_templates.iter_mut().find(|t| t.id == tpl.id) {
            *existing = tpl;
        } else {
            self.commit_templates.push(tpl);
        }
        self.save();
    }

    pub fn delete_commit_template(&mut self, id: &str) {
        self.commit_templates.retain(|t| t.id != id);
        self.save();
    }

    pub fn worktree_patterns_for(&self, repo_root: &Path) -> Vec<String> {
        let key = normalize_repo_key(repo_root);
        self.worktree_copy_patterns
            .get(&key)
            .or_else(|| self.worktree_copy_patterns.get(repo_root))
            .cloned()
            .unwrap_or_else(|| self.default_worktree_copy_patterns.clone())
    }

    pub fn set_worktree_patterns_for(&mut self, repo_root: &Path, patterns: Vec<String>) {
        let key = normalize_repo_key(repo_root);
        let cleaned: Vec<String> = patterns
            .into_iter()
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect();
        self.worktree_copy_patterns.insert(key, cleaned);
        self.save();
    }

    pub fn worktree_setup_hook_for(&self, repo_root: &Path) -> Option<&WorktreeSetupHook> {
        let key = normalize_repo_key(repo_root);
        self.worktree_setup_hooks
            .get(&key)
            .or_else(|| self.worktree_setup_hooks.get(repo_root))
    }

    pub fn set_worktree_setup_hook(&mut self, repo_root: &Path, hook: Option<WorktreeSetupHook>) {
        let key = normalize_repo_key(repo_root);
        match hook {
            Some(h) if !h.command.trim().is_empty() => {
                self.worktree_setup_hooks.insert(key, h);
            }
            _ => {
                self.worktree_setup_hooks.remove(&key);
            }
        }
        self.save();
    }

    pub fn set_keybinding(&mut self, action: ShortcutAction, chord: KeyChord) {
        self.keybindings.insert(action, chord);
        self.save();
    }

    pub fn reset_keybindings(&mut self) {
        self.keybindings = default_keybindings();
        self.save();
    }

    pub fn set_open_tabs(&mut self, tabs: Vec<PathBuf>, active_index: usize) {
        let mut seen = HashSet::new();
        let mut cleaned = Vec::with_capacity(tabs.len());
        for tab in tabs {
            let key = normalize_repo_key(&tab);
            if seen.insert(key) {
                cleaned.push(clean_display_repo_path(&tab));
            }
        }
        self.open_tabs = cleaned;
        self.active_tab_index = if self.open_tabs.is_empty() {
            0
        } else {
            active_index.min(self.open_tabs.len() - 1)
        };
        self.save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_remove_recent_repo_matches_normalized_key() {
        let mut cfg = AppConfig {
            recent_repos: vec![
                PathBuf::from(r"C:\dev\alpha"),
                PathBuf::from(r"C:\dev\beta"),
            ],
            ..Default::default()
        };
        // Match using forward slashes (and case-insensitive on Windows)
        let target = PathBuf::from("C:/dev/alpha");
        cfg.remove_recent_repo(&target);
        assert_eq!(cfg.recent_repos, vec![PathBuf::from(r"C:\dev\beta")]);
    }

    #[test]
    fn test_recent_repo_and_history_dedup_and_caps() {
        let mut cfg = AppConfig::default();
        for i in 0..(MAX_RECENT_REPOS + 5) {
            cfg.push_recent_repo(PathBuf::from(format!(r"C:\dev\repo-{i}")));
        }
        assert_eq!(cfg.recent_repos.len(), MAX_RECENT_REPOS);
        // Pushing an existing entry moves it to front without growing length
        cfg.push_recent_repo(PathBuf::from("C:/dev/repo-10"));
        assert_eq!(cfg.recent_repos.len(), MAX_RECENT_REPOS);
        assert!(cfg.recent_repos[0].ends_with("repo-10"));

        // History ignores blank, deduplicates same (cmd, shell), preserves different shells
        cfg.push_history("   ".into(), ShellMode::DirectGit, 1);
        assert!(cfg.history.is_empty());
        cfg.push_history("git status".into(), ShellMode::DirectGit, 2);
        cfg.push_history("git status".into(), ShellMode::PowerShell, 2);
        cfg.push_history("git status".into(), ShellMode::DirectGit, 4);
        assert_eq!(cfg.history.len(), 2);
        assert_eq!(cfg.history[0].shell, ShellMode::DirectGit);
        assert_eq!(cfg.history[0].target_count, 4);
    }

    #[test]
    fn test_presets_workflows_groups_and_save_load_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.json");
        let mut cfg = AppConfig::default();

        // Deleting a builtin marks it dismissed; re-upserting clears dismissal
        let builtin_id = cfg.presets[0].id.clone();
        let builtin_copy = cfg.presets[0].clone();
        cfg.delete_preset(&builtin_id);
        assert!(cfg.dismissed_builtins.contains(&builtin_id));

        let custom_preset = CommandPreset {
            id: "custom-1".into(),
            name: "Custom".into(),
            description: "desc".into(),
            command: "git status".into(),
            shell: ShellMode::DirectGit,
            parallel: true,
            stop_on_error: false,
            requires_confirmation: false,
            builtin: false,
        };
        cfg.upsert_preset(custom_preset.clone());
        cfg.delete_preset("custom-1");
        assert!(!cfg.dismissed_builtins.contains("custom-1"));

        // Re-upsert dismissed builtin clears dismissed flag
        cfg.upsert_preset(builtin_copy);
        assert!(!cfg.dismissed_builtins.contains(&builtin_id));

        // Workflow dismiss + custom upsert
        let wf_builtin_id = cfg.workflows[0].id.clone();
        cfg.delete_workflow(&wf_builtin_id);
        assert!(cfg.dismissed_builtins.contains(&wf_builtin_id));

        // Local groups case-insensitive upsert/delete & Windows key normalization
        let repo = PathBuf::from(r"C:\Repos\MyApp");
        cfg.upsert_group(
            &repo,
            SubmoduleGroup {
                name: "Backend".into(),
                member_ids: vec!["libs/api".into()],
            },
        );
        cfg.upsert_group(
            Path::new("C:/Repos/MyApp"),
            SubmoduleGroup {
                name: "backend".into(),
                member_ids: vec!["libs/api".into(), "libs/db".into()],
            },
        );
        assert_eq!(cfg.groups_for_repo(&repo).len(), 1);
        assert_eq!(cfg.groups_for_repo(&repo)[0].member_ids.len(), 2);

        // Save/load round-trip preserves dismissed workflow & groups
        cfg.save_to(&path).unwrap();
        let loaded = AppConfig::load_from(&path);
        assert!(!loaded.workflows.iter().any(|w| w.id == wf_builtin_id));
        assert_eq!(loaded.groups_for_repo(&repo).len(), 1);

        cfg.delete_group(&repo, "BACKEND");
        assert!(cfg.groups_for_repo(&repo).is_empty());
        assert!(cfg.repo_groups.is_empty());
    }

    #[test]
    fn test_v3_config_theme_migration_zoom_templates_and_worktree_patterns() {
        let tmp = tempfile::tempdir().unwrap();

        // 1. Legacy v2 JSON with dark_mode=false and NO theme_mode migrates to CrispLight
        let legacy_path = tmp.path().join("legacy.json");
        std::fs::write(&legacy_path, r#"{"dark_mode": false, "ui_zoom": 5.0}"#).unwrap();
        let migrated = AppConfig::load_from(&legacy_path);
        assert_eq!(migrated.theme_mode, ThemeMode::CrispLight);
        assert!((migrated.ui_zoom - 1.6).abs() < f32::EPSILON);

        // 2. Explicit theme_mode=ObsidianDark is preserved even if dark_mode=false in file
        let explicit_path = tmp.path().join("explicit.json");
        std::fs::write(
            &explicit_path,
            r#"{"dark_mode": false, "theme_mode": "ObsidianDark", "ui_zoom": 0.2}"#,
        )
        .unwrap();
        let explicit = AppConfig::load_from(&explicit_path);
        assert_eq!(explicit.theme_mode, ThemeMode::ObsidianDark);
        assert!((explicit.ui_zoom - 0.8).abs() < f32::EPSILON);

        // 3. set_theme_mode keeps dark_mode in sync + templates & worktree patterns round-trip
        let mut cfg = AppConfig::default();
        cfg.set_theme_mode(ThemeMode::CrispLight);
        assert!(!cfg.dark_mode);
        cfg.set_theme_mode(ThemeMode::HighContrast);
        assert!(cfg.dark_mode);
        cfg.set_ui_zoom(1.25);
        assert!((cfg.ui_zoom - 1.25).abs() < f32::EPSILON);

        cfg.upsert_commit_template(CommitTemplate {
            id: "custom-tpl".into(),
            name: "Docs".into(),
            body: "docs: ".into(),
        });
        let repo = PathBuf::from(r"C:\Repos\Alpha");
        cfg.set_worktree_patterns_for(&repo, vec![".env".into(), "  ".into(), "local.toml".into()]);

        let roundtrip_path = tmp.path().join("v3.json");
        cfg.save_to(&roundtrip_path).unwrap();
        let loaded = AppConfig::load_from(&roundtrip_path);
        assert_eq!(loaded.theme_mode, ThemeMode::HighContrast);
        assert!(loaded.commit_templates.iter().any(|t| t.id == "custom-tpl"));
        assert_eq!(
            loaded.worktree_patterns_for(Path::new("C:/Repos/Alpha")),
            vec![".env".to_string(), "local.toml".to_string()]
        );

        cfg.delete_commit_template("custom-tpl");
        assert!(!cfg.commit_templates.iter().any(|t| t.id == "custom-tpl"));
    }

    #[test]
    fn test_v4_config_defaults_backfill_hooks_tabs_and_conflicts() {
        let tmp = tempfile::tempdir().unwrap();

        // 1. Existing v3 config JSON deserializes with v4 defaults and backfills all shortcuts
        let v3_path = tmp.path().join("v3_only.json");
        std::fs::write(
            &v3_path,
            r#"{"dark_mode": true, "theme_mode": "ObsidianDark", "keybindings": {"CommandPalette": {"ctrl": true, "shift": true, "alt": false, "key": "P"}}}"#,
        )
        .unwrap();
        let loaded = AppConfig::load_from(&v3_path);
        assert!(!loaded.verify_signatures_batch);
        assert!(loaded.diff_syntax_highlighting);
        assert_eq!(loaded.keybindings.len(), ShortcutAction::ALL.len());
        assert_eq!(
            loaded
                .keybindings
                .get(&ShortcutAction::CommandPalette)
                .map(KeyChord::display)
                .as_deref(),
            Some("Ctrl+Shift+P")
        );
        assert_eq!(
            loaded
                .keybindings
                .get(&ShortcutAction::NewTab)
                .map(KeyChord::display)
                .as_deref(),
            Some("Ctrl+T")
        );

        // 2. Conflict detection catches duplicate normalized chords
        let mut cfg = AppConfig::default();
        assert!(find_keybinding_conflicts(&cfg.keybindings).is_empty());
        cfg.set_keybinding(
            ShortcutAction::Refresh,
            KeyChord::new(true, false, false, "k"),
        );
        let conflicts = find_keybinding_conflicts(&cfg.keybindings);
        assert_eq!(conflicts.len(), 1);
        cfg.reset_keybindings();
        assert!(find_keybinding_conflicts(&cfg.keybindings).is_empty());

        // 3. Worktree setup hook & open_tabs normalize Windows separator/casing variants
        let repo = PathBuf::from(r"C:\Repos\Beta");
        cfg.set_worktree_setup_hook(
            &repo,
            Some(WorktreeSetupHook {
                command: "cargo fetch".into(),
                shell: ShellMode::PowerShell,
                enabled: true,
            }),
        );
        cfg.set_open_tabs(
            vec![
                PathBuf::from(r"C:\Repos\Beta"),
                PathBuf::from("C:/Repos/Beta/"),
                PathBuf::from(r"C:\Repos\Gamma"),
            ],
            5,
        );
        assert_eq!(cfg.open_tabs.len(), 2);
        assert_eq!(cfg.active_tab_index, 1);

        let v4_path = tmp.path().join("v4.json");
        cfg.save_to(&v4_path).unwrap();
        let reloaded = AppConfig::load_from(&v4_path);
        assert_eq!(
            reloaded
                .worktree_setup_hook_for(Path::new("C:/Repos/Beta"))
                .map(|h| h.command.as_str()),
            Some("cargo fetch")
        );
        assert_eq!(reloaded.open_tabs.len(), 2);
        assert_eq!(reloaded.active_tab_index, 1);
        if let Some(cfg_path) = AppConfig::config_path() {
            assert_eq!(
                AppConfig::snapshots_dir(),
                cfg_path.parent().map(|p| p.join("snapshots"))
            );
        }
    }

    #[test]
    fn test_normalize_repo_key_expands_windows_short_paths_and_handles_missing() {
        let missing = PathBuf::from("nonexistent_dir~1").join("sub_repo");
        let norm_missing = normalize_repo_key(&missing);
        assert!(norm_missing.to_string_lossy().contains("sub_repo"));

        #[cfg(windows)]
        {
            let short = Path::new(r"C:\PROGRA~1");
            let long = Path::new(r"C:\Program Files");
            if short.exists() && long.exists() {
                assert_eq!(normalize_repo_key(short), normalize_repo_key(long));
                assert_eq!(
                    normalize_repo_key(&short.join("deleted_child_wt")),
                    normalize_repo_key(&long.join("deleted_child_wt"))
                );
            }
        }
    }
}
