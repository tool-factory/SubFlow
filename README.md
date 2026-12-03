<div align="center">

<img src="assets/icon.png" alt="SubFlow logo" width="84" height="84" />

# SubFlow

**A fast, native Rust desktop workstation for Git submodules, visual foreach workflows, Git worktrees, interactive staging, and atomic fleet releases.**

[![Version](https://img.shields.io/badge/version-0.1.0-3B5BDB?style=flat-square)](Cargo.toml)
[![Rust](https://img.shields.io/badge/rust-edition%202024-orange?style=flat-square&logo=rust)](Cargo.toml)
[![GUI](https://img.shields.io/badge/egui%20%2F%20eframe-0.37-6E8BFF?style=flat-square)](Cargo.toml)
[![Platforms](https://img.shields.io/badge/platforms-Windows%20%C2%B7%20macOS%20%C2%B7%20Linux-475569?style=flat-square)](#installation)
[![License: MIT](https://img.shields.io/badge/license-MIT-22C55E?style=flat-square)](LICENSE)

[Features](#key-features) · [Screenshots](#screenshots) · [Installation](#installation) · [CLI Usage](#cli-usage) · [Shortcuts](#keyboard-shortcuts) · [Documentation](#documentation) · [Contributing](#contributing)

<br />

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/public/screenshots/v0.1/03-workspace-overview-foreach-split-dark.png" />
  <source media="(prefers-color-scheme: light)" srcset="docs/public/screenshots/v0.1/03-workspace-overview-foreach-split-light.png" />
  <img src="docs/public/screenshots/v0.1/03-workspace-overview-foreach-split-dark.png" alt="SubFlow workspace showing multi-repo tabs, recursive submodule tree, visual foreach runner, and split streaming output" width="100%" />
</picture>

*Multi-repo workspace tabs, recursive submodule tree, Spotlight-style foreach runner, and 8 focused tabs — automatically adapting to GitHub Dark & Light themes above.*

</div>

---

## Why SubFlow?

Managing deep Git submodule hierarchies, parallel linked worktrees, and coordinated multi-repo releases from a plain terminal or generic Git GUI quickly turns brittle. **SubFlow** brings everything into one keyboard-first native Rust desktop app:

- **Zero Electron bloat** — compiles to a single native binary (`eframe` / `egui`) with instant startup and virtualized diff/log rendering.
- **System Git parity** — delegates directly to your installed `git` CLI (with `OnceLock` binary resolution caching), so your SSH keys, credential helpers, GPG/SSH signing, and `.gitconfig` work identically to the terminal.
- **Zero dotfiles in your repos** — SubFlow never writes `.subflow.json` or metadata files into your repositories. Saved `@groups`, presets, workflows, snapshots, and preferences live strictly in your OS user config directory.
- **Accessible by default** — ships with 3 WCAG AA-verified themes (**Obsidian Dark**, **Crisp Light**, **High Contrast**), live UI zoom (`80%–160%`), Command Palette (`Ctrl+K`), and customizable keyboard shortcuts.

---

## Key Features

| Area | Capabilities |
| :--- | :--- |
| **Workspace & Multi-Repo Tabs** | Recursive nested submodule tree, 5 filter pills (`All`, `Dirty`, `Drift`, `Detached`, `Uninit`), saved `@groups`, isolated multi-repo/worktree tabs (`Ctrl+T` / `Ctrl+W` / `Ctrl+Tab`), Command Palette (`Ctrl+K`), and live debounced filesystem watcher. |
| **Visual Foreach & Pipelines** | Run commands across selected submodules in parallel (`1–16` workers) or sequentially via `Direct git`, `PowerShell`, `Git Bash`, or `CMD`, with 6 template variables (`{name}`, `{sm_path}`, `{displaypath}`, `{sha1}`, `{toplevel}`, `{tracked_branch}`), Dry Run, cancellation, presets, and conditional multi-step pipelines. |
| **Diff, Staging & Composers** | Virtualized Unified & Side-by-Side diffs, zero-dependency syntax highlighting (11 languages), intra-line word diff, hunk/line staging & discard, `-w` ignore whitespace, `-U` context selector, inline `Ctrl+F` diff search, Interactive Stashes, and a **Conventional Commit Composer** modal. |
| **History, Rebase & Bisect** | Multi-branch Bezier commit graph, rich filter bar (`Author`, `Since`, `Until`, `Path`, `Pickaxe -S`), Reflog Time-Machine, Branch/Ref Compare + Markdown **PR Summary** export, **Blame (`-w`) & File History (`--follow`)**, non-TTY **Visual Interactive Rebase (`--update-refs` + Stacked Push)**, and **Visual `git bisect`** with 1-click submodule drill-down. |
| **Pointer Sync, Topology & Snapshots** | **Bottom-Up Atomic Ship Cascade** (deepest leaf → parent → root with strict preflight blockers), **Interactive Submodule Topology & Diamond-Skew Bezier DAG** with 1-click alignment, **Fleet Snapshots** (capture, diff, export/import, and preflight-safe restore), **Release Matrix**, **Pre-Flight Gate**, and **Compare Pointers**. |
| **Worktrees & Fleet Worktrees** | Full Git Worktrees lifecycle: Add (New/Existing/Detached + submodule auto-branching), Spin-Out uncommitted changes or stashes, Ignored-File Seeding (`.env`, etc. with size/symlink guards), Lock/Unlock, Move, Cache-Preserving **Recycle**, Unpushed-Submodule safety guard, **Sweep Merged**, post-create setup hooks, and batch **Fleet Worktrees**. |
| **Conflicts, Health & Fleet Search** | Dedicated **3-Way Conflict Resolver** (text `diff3`, custom `conflict-marker-size`, delete/modify, binary, and mode-`160000` gitlink conflicts), **10-Check Health Audit** with safe batch fixes, and parallel 8-worker **Fleet `git grep`** (`Ctrl+8`). |
| **Security & Large Repos** | Lazy & batch GPG/SSH commit signature badges, `-S` / `--no-verify` commit toggles, **Git Hooks Inspector**, Partial Clone filters (`blob:none`, `tree:0`), cone-mode **Sparse-Checkout** picker, **Git LFS** Pull/Prune, and `.patch` / `git am` / `.bundle` workflows. |

---

## Screenshots

### Diff Viewer, Syntax Highlighting & Conventional Commit Composer
<table>
  <tr>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/public/screenshots/v0.1/06-changes-split-word-diff-dark.png" />
        <source media="(prefers-color-scheme: light)" srcset="docs/public/screenshots/v0.1/06-changes-split-word-diff-light.png" />
        <img src="docs/public/screenshots/v0.1/06-changes-split-word-diff-dark.png" alt="Side-by-side split diff with syntax highlighting and word diff" />
      </picture>
      <p align="center"><sub>Side-by-side diff with syntax highlighting, intra-line word diff, and hunk/line staging</sub></p>
    </td>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/public/screenshots/v0.1/28-syntax-split-diff-composer-dark.png" />
        <source media="(prefers-color-scheme: light)" srcset="docs/public/screenshots/v0.1/28-syntax-split-diff-composer-light.png" />
        <img src="docs/public/screenshots/v0.1/28-syntax-split-diff-composer-dark.png" alt="Conventional Commit Composer modal" />
      </picture>
      <p align="center"><sub>Conventional Commit Composer modal with auto-scope, 50/72 lint, and trailers</sub></p>
    </td>
  </tr>
</table>

### Submodule Topology DAG & Bottom-Up Atomic Ship Cascade
<table>
  <tr>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/public/screenshots/v0.1/24-topology-diamond-graph-dark.png" />
        <source media="(prefers-color-scheme: light)" srcset="docs/public/screenshots/v0.1/24-topology-diamond-graph-light.png" />
        <img src="docs/public/screenshots/v0.1/24-topology-diamond-graph-dark.png" alt="Interactive Submodule Topology and Diamond-Skew DAG" />
      </picture>
      <p align="center"><sub>Zoomable Bezier Submodule Topology DAG with diamond-skew detection & 1-click alignment</sub></p>
    </td>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/public/screenshots/v0.1/14-sync-bottom-up-cascade-dark.png" />
        <source media="(prefers-color-scheme: light)" srcset="docs/public/screenshots/v0.1/14-sync-bottom-up-cascade-light.png" />
        <img src="docs/public/screenshots/v0.1/14-sync-bottom-up-cascade-dark.png" alt="Bottom-Up Atomic Ship Cascade" />
      </picture>
      <p align="center"><sub>Bottom-Up Atomic Ship Cascade committing & pushing leaves → parents → root</sub></p>
    </td>
  </tr>
</table>

### Visual Interactive Rebase, Bisect & Worktrees
<table>
  <tr>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/public/screenshots/v0.1/26-interactive-rebase-modal-dark.png" />
        <source media="(prefers-color-scheme: light)" srcset="docs/public/screenshots/v0.1/26-interactive-rebase-modal-light.png" />
        <img src="docs/public/screenshots/v0.1/26-interactive-rebase-modal-dark.png" alt="Visual Interactive Rebase modal with update-refs" />
      </picture>
      <p align="center"><sub>Visual Interactive Rebase with reorder, squash/reword, and <code>--update-refs</code> stacked push</sub></p>
    </td>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/public/screenshots/v0.1/19b-worktrees-list-dark.png" />
        <source media="(prefers-color-scheme: light)" srcset="docs/public/screenshots/v0.1/19b-worktrees-list-light.png" />
        <img src="docs/public/screenshots/v0.1/19b-worktrees-list-dark.png" alt="Git Worktrees manager with live status badges" />
      </picture>
      <p align="center"><sub>Git Worktrees manager with live dirty/ahead/drifted badges, spin-out, recycle, and sweep</sub></p>
    </td>
  </tr>
</table>

<details>
<summary><strong>More screenshots</strong> — Commit Graph, Visual Bisect, 3-Way Conflict Resolver, Fleet Snapshots, Command Palette & High Contrast Theme</summary>
<br />
<table>
  <tr>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/public/screenshots/v0.1/10-history-commit-graph-dark.png" />
        <source media="(prefers-color-scheme: light)" srcset="docs/public/screenshots/v0.1/10-history-commit-graph-light.png" />
        <img src="docs/public/screenshots/v0.1/10-history-commit-graph-dark.png" alt="Commit graph and history panel" />
      </picture>
      <p align="center"><sub>Multi-lane Commit Graph with signature badges & rich filters</sub></p>
    </td>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/public/screenshots/v0.1/27-bisect-submodule-drilldown-dark.png" />
        <source media="(prefers-color-scheme: light)" srcset="docs/public/screenshots/v0.1/27-bisect-submodule-drilldown-light.png" />
        <img src="docs/public/screenshots/v0.1/27-bisect-submodule-drilldown-dark.png" alt="Visual Git Bisect with submodule drill-down" />
      </picture>
      <p align="center"><sub>Visual Git Bisect banner with automated test runner & submodule drill-down</sub></p>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/public/screenshots/v0.1/09-changes-conflict-resolver-dark.png" />
        <source media="(prefers-color-scheme: light)" srcset="docs/public/screenshots/v0.1/09-changes-conflict-resolver-light.png" />
        <img src="docs/public/screenshots/v0.1/09-changes-conflict-resolver-dark.png" alt="3-Way Conflict Resolver" />
      </picture>
      <p align="center"><sub>3-Way Text, Binary & Submodule Gitlink Conflict Resolver</sub></p>
    </td>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/public/screenshots/v0.1/25-fleet-snapshots-dark.png" />
        <source media="(prefers-color-scheme: light)" srcset="docs/public/screenshots/v0.1/25-fleet-snapshots-light.png" />
        <img src="docs/public/screenshots/v0.1/25-fleet-snapshots-dark.png" alt="Fleet Snapshots manager" />
      </picture>
      <p align="center"><sub>Fleet Snapshots — freeze, diff, export/import, and restore exact fleet SHAs</sub></p>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/public/screenshots/v0.1/05-command-palette-open-dark.png" />
        <source media="(prefers-color-scheme: light)" srcset="docs/public/screenshots/v0.1/05-command-palette-open-light.png" />
        <img src="docs/public/screenshots/v0.1/05-command-palette-open-dark.png" alt="Command Palette" />
      </picture>
      <p align="center"><sub>Fuzzy Command Palette (Ctrl+K) indexing actions, submodules, presets & worktrees</sub></p>
    </td>
    <td width="50%">
      <img src="docs/public/screenshots/v0.1/23-workspace-high-contrast-hc.png" alt="High Contrast accessibility theme" />
      <p align="center"><sub>High Contrast accessibility theme alongside Obsidian Dark and Crisp Light</sub></p>
    </td>
  </tr>
</table>
</details>

---

## Installation

### Prerequisites

- **Rust** — edition `2024` (`rustc 1.85+` via [rustup](https://rustup.rs))
- **Git** — `git 2.38+` recommended (for `--update-refs` and modern worktree/submodule plumbing)

### Build from Source

```bash
cargo build --release
```

Run the compiled binary:

```powershell
# Windows (PowerShell)
.\target\release\subflow.exe C:\path\to\your-repo
```

```bash
# macOS / Linux
./target/release/subflow /path/to/your-repo
```

> **Want to explore safely first?** On Windows, generate a local multi-submodule sandbox repository with `./scripts/create-sample-repo.ps1` and open `sample-sandbox/demo-app` in SubFlow.

---

## CLI Usage

SubFlow accepts both **subcommand-first** and **flag-after-path** launch syntax so terminals, scripts, and coding agents can jump straight to any repo, tab, diff, or conflict view:

```bash
# Open a repository (or linked worktree)
subflow /path/to/repo
subflow open /path/to/repo

# Jump directly to a workspace tab or sub-view
subflow /path/to/repo --tab history
subflow /path/to/repo --tab topology
subflow /path/to/repo --tab snapshots

# Inspect a specific modified file in the Diff viewer
subflow diff /path/to/repo --file src/main.rs
subflow /path/to/repo --diff src/main.rs

# Jump straight to the 3-Way Conflict Resolver or Worktrees panel
subflow conflicts /path/to/repo
subflow /path/to/repo --conflicts
subflow worktree /path/to/repo
subflow /path/to/repo --worktrees
```

**Supported `--tab` values:** `foreach`, `changes`, `history`, `pointers`, `topology`, `snapshots`, `health`, `details`, `branches`, `worktrees`, `search`.

---

## Keyboard Shortcuts

All 19 workspace shortcuts are customizable in **Settings (`Ctrl+,`)** with live conflict detection and per-row unbind:

| Shortcut | Action |
| :--- | :--- |
| `Ctrl+K` | Open Command Palette |
| `Ctrl+O` | Open Repository Folder |
| `Ctrl+T` / `Ctrl+W` / `Ctrl+Tab` | New / Close / Next Workspace Tab |
| `Ctrl+R` | Refresh Repository & Submodules |
| `Ctrl+1` … `Ctrl+8` | Switch Tabs (`Output`, `Changes`, `History`, `Sync`, `Health`, `Details`, `Branches`, `Search`) |
| `Ctrl+Enter` | Run Foreach (on `Output`) · Commit (on `Changes`) · Commit Pointers (on `Sync`) |
| `Ctrl+F` | Inline Diff Search (on `Changes`) |
| `Ctrl+=` / `Ctrl+-` / `Ctrl+0` | Zoom In / Zoom Out / Reset Zoom (`80%–160%`) |
| `Ctrl+,` | Open Settings |

---

## Configuration & Zero-Dotfile Design

SubFlow stores all preferences, saved `@groups`, custom presets, workflows, templates, and Fleet Snapshots in your OS-standard user config directory using atomic temp-file writes:

- **Windows:** `%APPDATA%\subflow\SubFlow\config\config.json`
- **macOS:** `~/Library/Application Support/dev.subflow.SubFlow/config.json`
- **Linux:** `~/.config/subflow/config.json`

Worktree post-create setup hooks receive `SUBFLOW_WORKTREE_PATH`, `SUBFLOW_MAIN_REPO_PATH`, and `SUBFLOW_BRANCH` environment variables.

---

## Development & Testing

```bash
# Format check
cargo fmt --all -- --check

# Strict lint gate
cargo clippy --all-targets -- -D warnings

# Run all unit & integration tests
cargo test --all-targets
```

### Documentation

The full Starlight documentation site lives in [`docs/`](docs/):

```bash
npm --prefix docs ci
npm --prefix docs run dev           # Local preview server
npm --prefix docs run build:verify  # Type check, build, link check, screenshot & Pagefind verification
```

---

## Contributing

Contributions, bug reports, and feature ideas are welcome!

1. Fork the repository and create a feature branch.
2. Keep changes focused and ensure `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test --all-targets` pass cleanly.
3. Open a Pull Request describing the motivation, changes, and verification performed.

---

## License

SubFlow is open-source software licensed under the [MIT License](LICENSE).
