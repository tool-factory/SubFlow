use crate::git::cmd::{normalize_windows_path, run_git_readonly, run_git_readonly_checked};
use crate::git::{BranchState, GitError, InitState, RepoSnapshot, SubmoduleNode};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

fn bounded_worker_count(task_count: usize) -> usize {
    let max_workers = thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, 8);
    task_count.min(max_workers)
}

#[derive(Debug, Default, Clone)]
struct GitmodulesEntry {
    name: String,
    path: String,
    url: String,
    branch: Option<String>,
}

#[derive(Debug, Default, Clone)]
struct RepoProbe {
    branch: BranchState,
    head_sha: Option<String>,
    head_subject: Option<String>,
    ahead: u32,
    behind: u32,
    staged_count: usize,
    unstaged_count: usize,
    untracked_count: usize,
}

/// Discover the root Git repository and recursively scan all submodules (including nested ones).
pub fn discover_repo(path: &Path) -> Result<RepoSnapshot, GitError> {
    let root_str = match run_git_readonly_checked(path, ["rev-parse", "--show-toplevel"]) {
        Ok(s) => s,
        Err(GitError::CommandFailed { .. }) => return Err(GitError::NotARepo(path.to_path_buf())),
        Err(other) => return Err(other),
    };
    let root_path = normalize_windows_path(Path::new(root_str.trim()));
    let repo_name = root_path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| root_path.display().to_string());

    let root_probe = probe_repo(&root_path);
    let tree = discover_children(&root_path, "", None, 0, false)?;

    let mut flat_submodules = Vec::new();
    flatten_tree(&tree, &mut flat_submodules);

    Ok(RepoSnapshot {
        root_path,
        repo_name,
        branch: root_probe.branch,
        head_sha: root_probe.head_sha.unwrap_or_default(),
        head_subject: root_probe.head_subject.unwrap_or_default(),
        ahead: root_probe.ahead,
        behind: root_probe.behind,
        staged_count: root_probe.staged_count,
        unstaged_count: root_probe.unstaged_count,
        untracked_count: root_probe.untracked_count,
        tree,
        flat_submodules,
    })
}

fn flatten_tree(nodes: &[SubmoduleNode], out: &mut Vec<SubmoduleNode>) {
    for node in nodes {
        out.push(node.clone());
        flatten_tree(&node.children, out);
    }
}

fn normalize_rel(s: &str) -> String {
    let replaced = s.trim().replace('\\', "/");
    replaced
        .split('/')
        .filter(|seg| !seg.is_empty() && *seg != ".")
        .collect::<Vec<_>>()
        .join("/")
}

/// Parse `.gitmodules` inside `repo_dir` via `git config --file .gitmodules --list`.
fn parse_gitmodules(repo_dir: &Path) -> Vec<GitmodulesEntry> {
    let gm_path = repo_dir.join(".gitmodules");
    if !gm_path.is_file() {
        return Vec::new();
    }

    let Ok(out) = run_git_readonly(repo_dir, ["config", "--file", ".gitmodules", "--list"]) else {
        return Vec::new();
    };
    if !out.success() {
        return Vec::new();
    }

    let mut order: Vec<String> = Vec::new();
    let mut map: HashMap<String, GitmodulesEntry> = HashMap::new();

    for line in out.stdout.lines() {
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let Some(rest) = key.strip_prefix("submodule.") else {
            continue;
        };
        let Some((name, field)) = rest.rsplit_once('.') else {
            continue;
        };

        let entry = map.entry(name.to_string()).or_insert_with(|| {
            order.push(name.to_string());
            GitmodulesEntry {
                name: name.to_string(),
                ..Default::default()
            }
        });

        match field {
            "path" => entry.path = normalize_rel(val),
            "url" => entry.url = val.trim().to_string(),
            "branch" => {
                let b = val.trim();
                if !b.is_empty() {
                    entry.branch = Some(b.to_string());
                }
            }
            _ => {}
        }
    }

    order
        .into_iter()
        .filter_map(|k| map.remove(&k))
        .filter(|e| !e.path.is_empty())
        .collect()
}

/// Read gitlink commit SHAs (mode 160000) from `HEAD` of `repo_dir` using `-z` (verbatim UTF-8 paths).
fn read_head_gitlinks(repo_dir: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(out) = run_git_readonly(repo_dir, ["ls-tree", "-r", "-z", "HEAD"]) else {
        return map;
    };
    if !out.success() {
        return map;
    }
    for record in out.stdout.split('\0') {
        // Format: `160000 commit <sha>\t<path>`
        if let Some(rest) = record.strip_prefix("160000 commit ")
            && let Some((sha, path)) = rest.split_once('\t')
        {
            map.insert(normalize_rel(path), sha.trim().to_string());
        }
    }
    map
}

/// Read gitlink commit SHAs (mode 160000) currently staged in the index of `repo_dir` using `-z`.
/// Returns `(stage0_shas, conflicted_paths)` so merge-conflict stages `1..=3` never overwrite
/// stage 0 or falsely mark `pointer_staged_in_parent = true`.
fn read_index_gitlinks(repo_dir: &Path) -> (HashMap<String, String>, HashSet<String>) {
    let mut stage0 = HashMap::new();
    let mut conflicted = HashSet::new();
    let Ok(out) = run_git_readonly(repo_dir, ["ls-files", "--stage", "-z"]) else {
        return (stage0, conflicted);
    };
    if !out.success() {
        return (stage0, conflicted);
    }
    for record in out.stdout.split('\0') {
        // Format: `160000 <sha> <stage>\t<path>`
        if let Some(rest) = record.strip_prefix("160000 ")
            && let Some((meta, path)) = rest.split_once('\t')
        {
            let mut parts = meta.split_whitespace();
            let Some(sha) = parts.next() else { continue };
            let stage = parts.next().unwrap_or("0");
            let norm = normalize_rel(path);
            if stage == "0" {
                stage0.insert(norm, sha.trim().to_string());
            } else {
                conflicted.insert(norm);
            }
        }
    }
    (stage0, conflicted)
}

/// Parse non-recursive `git submodule status` at `repo_dir`.
/// Matches known `.gitmodules`/gitlink paths first so paths containing `" ("` are preserved.
fn read_submodule_status(
    repo_dir: &Path,
    known_paths: &HashSet<String>,
) -> HashMap<String, (char, String)> {
    let mut map = HashMap::new();
    let Ok(out) = run_git_readonly(repo_dir, ["submodule", "status"]) else {
        return map;
    };
    if !out.success() {
        return map;
    }

    for line in out.stdout.lines() {
        if line.len() < 2 {
            continue;
        }
        let mut chars = line.chars();
        let prefix = chars.next().unwrap_or(' ');
        let rest = chars.as_str().trim();
        let mut parts = rest.splitn(2, ' ');
        let Some(sha) = parts.next() else { continue };
        let Some(path_and_desc) = parts.next() else {
            continue;
        };

        let exact_norm = normalize_rel(path_and_desc);
        let path_part = if known_paths.contains(&exact_norm) {
            exact_norm
        } else if prefix != '-' && path_and_desc.ends_with(')') {
            match path_and_desc.rsplit_once(" (") {
                Some((p, _)) => normalize_rel(p),
                None => exact_norm,
            }
        } else {
            exact_norm
        };

        map.insert(path_part, (prefix, sha.to_string()));
    }
    map
}

/// Probe branch, ahead/behind, HEAD commit, and dirty counts inside a single Git repo/submodule.
fn probe_repo(repo_dir: &Path) -> RepoProbe {
    let mut probe = RepoProbe::default();

    if let Ok(out) = run_git_readonly(repo_dir, ["status", "--porcelain=v2", "--branch", "-uall"])
        && out.success()
    {
        for line in out.stdout.lines() {
            if let Some(head) = line.strip_prefix("# branch.head ") {
                let h = head.trim();
                probe.branch = if h == "(detached)" {
                    BranchState::Detached
                } else {
                    BranchState::Branch(h.to_string())
                };
            } else if let Some(oid) = line.strip_prefix("# branch.oid ") {
                let o = oid.trim();
                if o != "(initial)" {
                    probe.head_sha = Some(o.to_string());
                }
            } else if let Some(ab) = line.strip_prefix("# branch.ab ") {
                for tok in ab.split_whitespace() {
                    if let Some(a) = tok.strip_prefix('+') {
                        probe.ahead = a.parse().unwrap_or(0);
                    } else if let Some(b) = tok.strip_prefix('-') {
                        probe.behind = b.parse().unwrap_or(0);
                    }
                }
            } else if line.starts_with("1 ") || line.starts_with("2 ") {
                // `1 XY ...` or `2 XY ...`
                let bytes = line.as_bytes();
                if bytes.len() >= 4 {
                    let x = bytes[2] as char;
                    let y = bytes[3] as char;
                    if x != '.' {
                        probe.staged_count += 1;
                    }
                    if y != '.' {
                        probe.unstaged_count += 1;
                    }
                }
            } else if line.starts_with("u ") {
                probe.unstaged_count += 1;
            } else if line.starts_with("? ") {
                probe.untracked_count += 1;
            }
        }
    }

    if let Ok(out) = run_git_readonly(repo_dir, ["log", "-1", "--format=%H\x1f%s"])
        && out.success()
    {
        let trimmed = out.stdout.trim();
        if let Some((sha, subject)) = trimmed.split_once('\x1f') {
            if probe.head_sha.is_none() {
                probe.head_sha = Some(sha.trim().to_string());
            }
            probe.head_subject = Some(subject.trim().to_string());
        }
    }

    probe
}

fn discover_children(
    parent_dir: &Path,
    parent_rel_prefix: &str,
    parent_id: Option<&str>,
    depth: usize,
    in_worker: bool,
) -> Result<Vec<SubmoduleNode>, GitError> {
    let gm_entries = parse_gitmodules(parent_dir);
    let head_gitlinks = read_head_gitlinks(parent_dir);
    let (index_gitlinks, conflicted_gitlinks) = read_index_gitlinks(parent_dir);

    let mut known_paths: HashSet<String> = gm_entries.iter().map(|e| e.path.clone()).collect();
    known_paths.extend(head_gitlinks.keys().cloned());
    known_paths.extend(index_gitlinks.keys().cloned());
    known_paths.extend(conflicted_gitlinks.iter().cloned());

    let status_map = read_submodule_status(parent_dir, &known_paths);

    // Combine entries from .gitmodules and gitlinks (in case a submodule is in index before commit)
    let mut entries = gm_entries;
    for path in status_map.keys().chain(conflicted_gitlinks.iter()) {
        if !entries.iter().any(|e| &e.path == path) {
            entries.push(GitmodulesEntry {
                name: path.clone(),
                path: path.clone(),
                url: String::new(),
                branch: None,
            });
        }
    }

    if entries.is_empty() {
        return Ok(Vec::new());
    }

    let build_node = |entry: &GitmodulesEntry, child_in_worker: bool| -> SubmoduleNode {
        let head_sha_recorded = head_gitlinks
            .get(&entry.path)
            .or_else(|| index_gitlinks.get(&entry.path))
            .cloned()
            .unwrap_or_default();
        let index_sha = index_gitlinks.get(&entry.path).cloned();
        let is_conflicted = conflicted_gitlinks.contains(&entry.path);
        let status_entry = status_map.get(&entry.path).cloned();
        let parent_id_owned = parent_id.map(ToOwned::to_owned);

        let id = if parent_rel_prefix.is_empty() {
            entry.path.clone()
        } else {
            format!("{}/{}", parent_rel_prefix, entry.path)
        };
        let rel_path = PathBuf::from(&id);
        let abs_path = normalize_windows_path(&parent_dir.join(&entry.path));

        let (prefix, status_sha) = status_entry.unwrap_or((' ', String::new()));
        let recorded_sha = if !head_sha_recorded.is_empty() {
            head_sha_recorded
        } else {
            status_sha
        };

        let git_marker_exists = abs_path.join(".git").exists();
        let is_initialized = prefix != '-' && git_marker_exists;

        let (probe, children) = if is_initialized {
            let probe = probe_repo(&abs_path);
            let children = discover_children(&abs_path, &id, Some(&id), depth + 1, child_in_worker)
                .unwrap_or_default();
            (probe, children)
        } else {
            (RepoProbe::default(), Vec::new())
        };

        let pointer_staged_in_parent = if is_conflicted {
            false
        } else {
            match (&index_sha, recorded_sha.as_str()) {
                (Some(idx), rec) if !rec.is_empty() => idx != rec,
                _ => false,
            }
        };

        let state = if is_conflicted || prefix == 'U' {
            InitState::MergeConflict
        } else {
            match prefix {
                '-' => InitState::Uninitialized,
                '+' => InitState::PointerDrift,
                _ => {
                    if !is_initialized {
                        InitState::Uninitialized
                    } else if let Some(ref head) = probe.head_sha
                        && !recorded_sha.is_empty()
                        && head != &recorded_sha
                    {
                        InitState::PointerDrift
                    } else {
                        InitState::Clean
                    }
                }
            }
        };

        SubmoduleNode {
            id,
            name: entry.name.clone(),
            rel_path,
            abs_path,
            parent_id: parent_id_owned,
            depth,
            url: entry.url.clone(),
            tracked_branch: entry.branch.clone(),
            state,
            recorded_sha,
            head_sha: probe.head_sha,
            head_subject: probe.head_subject,
            branch: probe.branch,
            ahead: probe.ahead,
            behind: probe.behind,
            staged_count: probe.staged_count,
            unstaged_count: probe.unstaged_count,
            untracked_count: probe.untracked_count,
            pointer_staged_in_parent,
            children,
        }
    };

    // Probe direct children via a bounded worker pool (at most 8 OS threads, never multiplying recursively)
    let worker_count = if in_worker {
        1
    } else {
        bounded_worker_count(entries.len())
    };
    if worker_count <= 1 {
        let nodes = entries
            .iter()
            .map(|entry| build_node(entry, in_worker))
            .collect();
        return Ok(nodes);
    }

    let next_idx = AtomicUsize::new(0);
    let results: Mutex<Vec<(usize, SubmoduleNode)>> = Mutex::new(Vec::with_capacity(entries.len()));

    thread::scope(|s| {
        for _ in 0..worker_count {
            let entries_ref = &entries;
            let next_ref = &next_idx;
            let results_ref = &results;
            let build_ref = &build_node;
            s.spawn(move || {
                loop {
                    let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                    let Some(entry) = entries_ref.get(idx) else {
                        break;
                    };
                    let node = build_ref(entry, true);
                    let mut guard = results_ref.lock().unwrap_or_else(|e| e.into_inner());
                    guard.push((idx, node));
                }
            });
        }
    });

    let mut collected = results.into_inner().unwrap_or_else(|e| e.into_inner());
    collected.sort_by_key(|(idx, _)| *idx);
    Ok(collected.into_iter().map(|(_, node)| node).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_normalize_rel_slashes_and_dot_segments() {
        assert_eq!(normalize_rel("./libs/core/"), "libs/core");
        assert_eq!(normalize_rel(r"libs\nested\\sub\"), "libs/nested/sub");
        assert_eq!(normalize_rel("  ./. "), "");
        assert_eq!(normalize_rel("plain"), "plain");
    }

    #[test]
    fn test_parse_gitmodules_dotted_names_relative_urls_and_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        assert!(parse_gitmodules(dir.path()).is_empty());

        let gm = "\
[submodule \"vendor.pkg.v2\"]
\tpath = libs/pkg
\turl = ../pkg.git
\tbranch = .
[submodule \"core\"]
\tpath = ./libs/core/
\turl = https://example.com/core.git
\tbranch = develop
";
        std::fs::write(dir.path().join(".gitmodules"), gm).unwrap();
        let entries = parse_gitmodules(dir.path());
        assert_eq!(entries.len(), 2);

        assert_eq!(entries[0].name, "vendor.pkg.v2");
        assert_eq!(entries[0].path, "libs/pkg");
        assert_eq!(entries[0].url, "../pkg.git");
        assert_eq!(entries[0].branch.as_deref(), Some("."));

        assert_eq!(entries[1].name, "core");
        assert_eq!(entries[1].path, "libs/core");
        assert_eq!(entries[1].url, "https://example.com/core.git");
        assert_eq!(entries[1].branch.as_deref(), Some("develop"));
    }

    #[test]
    fn test_bounded_worker_count_clamps_large_monorepos() {
        assert_eq!(bounded_worker_count(0), 0);
        assert_eq!(bounded_worker_count(1), 1);
        let workers_64 = bounded_worker_count(64);
        assert!((1..=8).contains(&workers_64));
    }
}
