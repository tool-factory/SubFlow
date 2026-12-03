use crate::git::GitError;
use crate::git::cmd::{
    retry_fs_op, run_git_checked, run_git_readonly_bytes, run_git_readonly_checked,
    validate_ref_arg, validate_relative_subpath,
};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

const BINARY_SNIFF_LEN: usize = 4 * 1024;
const MAX_BLOB_PREVIEW_BYTES: usize = 512 * 1024;

static TMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictKind {
    BothModified,
    BothAdded,
    DeletedByTheirs,
    DeletedByOurs,
    BothDeleted,
    SubmodulePointer,
}

impl ConflictKind {
    pub fn label(self) -> &'static str {
        match self {
            ConflictKind::BothModified => "Both Modified",
            ConflictKind::BothAdded => "Both Added",
            ConflictKind::DeletedByTheirs => "Deleted by Theirs",
            ConflictKind::DeletedByOurs => "Deleted by Ours",
            ConflictKind::BothDeleted => "Both Deleted",
            ConflictKind::SubmodulePointer => "Submodule Pointer",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnmergedFile {
    pub path: String,
    pub kind: ConflictKind,
    pub base_sha: Option<String>,
    pub ours_sha: Option<String>,
    pub theirs_sha: Option<String>,
    pub is_submodule: bool,
}

#[derive(Default)]
struct StageAccum {
    base_sha: Option<String>,
    ours_sha: Option<String>,
    theirs_sha: Option<String>,
    is_submodule: bool,
}

/// Parse NUL-delimited `git ls-files --unmerged -z` output (`<mode> <oid> <stage>\t<path>\0`)
/// into structured `UnmergedFile` entries classified by conflict kind.
pub fn parse_ls_files_unmerged_z(stdout: &str) -> Vec<UnmergedFile> {
    let mut grouped: BTreeMap<String, StageAccum> = BTreeMap::new();

    for record in stdout.split('\0') {
        if record.is_empty() {
            continue;
        }
        let Some((meta, path)) = record.split_once('\t') else {
            continue;
        };
        if path.is_empty() {
            continue;
        }

        let mut parts = meta.split_whitespace();
        let Some(mode) = parts.next() else {
            continue;
        };
        let Some(oid) = parts.next() else {
            continue;
        };
        let Some(stage_raw) = parts.next() else {
            continue;
        };
        let Ok(stage) = stage_raw.parse::<u8>() else {
            continue;
        };
        if !matches!(stage, 1..=3) {
            continue;
        }

        let entry = grouped.entry(path.to_string()).or_default();
        if mode == "160000" {
            entry.is_submodule = true;
        }
        match stage {
            1 => entry.base_sha = Some(oid.to_string()),
            2 => entry.ours_sha = Some(oid.to_string()),
            3 => entry.theirs_sha = Some(oid.to_string()),
            _ => {}
        }
    }

    grouped
        .into_iter()
        .map(|(path, acc)| {
            let kind = if acc.is_submodule {
                ConflictKind::SubmodulePointer
            } else {
                match (
                    acc.base_sha.is_some(),
                    acc.ours_sha.is_some(),
                    acc.theirs_sha.is_some(),
                ) {
                    (true, true, true) | (false, false, false) => ConflictKind::BothModified,
                    (false, true, true) => ConflictKind::BothAdded,
                    (true, true, false) | (false, true, false) => ConflictKind::DeletedByTheirs,
                    (true, false, true) | (false, false, true) => ConflictKind::DeletedByOurs,
                    (true, false, false) => ConflictKind::BothDeleted,
                }
            };
            UnmergedFile {
                path,
                kind,
                base_sha: acc.base_sha,
                ours_sha: acc.ours_sha,
                theirs_sha: acc.theirs_sha,
                is_submodule: acc.is_submodule,
            }
        })
        .collect()
}

/// List all unmerged (conflicted) index entries in `repo` using read-only `git ls-files --unmerged -z`.
pub fn list_unmerged_files(repo: &Path) -> Result<Vec<UnmergedFile>, GitError> {
    if !repo.join(".git").exists() {
        return Err(GitError::NotARepo(repo.to_path_buf()));
    }
    let out = run_git_readonly_checked(repo, ["ls-files", "--unmerged", "-z"])?;
    Ok(parse_ls_files_unmerged_z(&out))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThreeWayBlobs {
    pub base: Option<String>,
    pub ours: Option<String>,
    pub theirs: Option<String>,
    pub is_binary: bool,
}

fn decode_blob_preview(bytes: &[u8]) -> Option<String> {
    let sniff_len = bytes.len().min(BINARY_SNIFF_LEN);
    if bytes[..sniff_len].contains(&0) {
        return None;
    }
    if bytes.len() > MAX_BLOB_PREVIEW_BYTES {
        let mut cut = MAX_BLOB_PREVIEW_BYTES;
        let min_cut = MAX_BLOB_PREVIEW_BYTES.saturating_sub(4);
        while cut > min_cut && (bytes[cut] & 0b1100_0000) == 0b1000_0000 {
            cut -= 1;
        }
        let mut text = String::from_utf8_lossy(&bytes[..cut]).into_owned();
        text.push_str("\n... (truncated at 512 KB)");
        Some(text)
    } else {
        Some(String::from_utf8_lossy(bytes).into_owned())
    }
}

fn load_stage_blob(
    repo: &Path,
    stage: u8,
    rel_path: &str,
    stage_sha: &Option<String>,
) -> Result<(Option<String>, bool), GitError> {
    if stage_sha.is_none() {
        return Ok((None, false));
    }
    let spec = format!(":{stage}:{rel_path}");
    let bytes = run_git_readonly_bytes(repo, ["cat-file", "blob", &spec])?;
    match decode_blob_preview(&bytes) {
        Some(text) => Ok((Some(text), false)),
        None => Ok((None, true)),
    }
}

/// Load stage 1 (base), stage 2 (ours), and stage 3 (theirs) blobs for an unmerged file.
/// Skips submodule gitlinks and absent stages, detects binary payloads in the first 4 KB,
/// and caps text previews at 512 KB.
pub fn load_three_way_blobs(repo: &Path, file: &UnmergedFile) -> Result<ThreeWayBlobs, GitError> {
    if !repo.join(".git").exists() {
        return Err(GitError::NotARepo(repo.to_path_buf()));
    }
    let rel_path = validate_relative_subpath(&file.path, "Conflict file path")?;
    if file.is_submodule {
        return Ok(ThreeWayBlobs::default());
    }

    let (base, base_bin) = load_stage_blob(repo, 1, &rel_path, &file.base_sha)?;
    if base_bin {
        return Ok(ThreeWayBlobs {
            is_binary: true,
            ..ThreeWayBlobs::default()
        });
    }

    let (ours, ours_bin) = load_stage_blob(repo, 2, &rel_path, &file.ours_sha)?;
    if ours_bin {
        return Ok(ThreeWayBlobs {
            is_binary: true,
            ..ThreeWayBlobs::default()
        });
    }

    let (theirs, theirs_bin) = load_stage_blob(repo, 3, &rel_path, &file.theirs_sha)?;
    if theirs_bin {
        return Ok(ThreeWayBlobs {
            is_binary: true,
            ..ThreeWayBlobs::default()
        });
    }

    Ok(ThreeWayBlobs {
        base,
        ours,
        theirs,
        is_binary: false,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictChoice {
    Ours,
    Theirs,
    BothOursFirst,
    BothTheirsFirst,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictBlock {
    pub index: usize,
    pub marker_len: usize,
    pub ours_label: String,
    pub base_label: Option<String>,
    pub theirs_label: String,
    pub ours: String,
    pub base: Option<String>,
    pub theirs: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConflictSegment {
    Clean(String),
    Conflict(ConflictBlock),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConflictSection {
    Ours,
    Base,
    Theirs,
}

struct ActiveConflict {
    marker_len: usize,
    section: ConflictSection,
    ours_label: String,
    base_label: Option<String>,
    ours: String,
    base: Option<String>,
    theirs: String,
    raw_buf: String,
}

fn match_marker_line(line: &str, ch: u8, expected_len: Option<usize>) -> Option<(usize, String)> {
    let stripped = line.strip_suffix('\n').unwrap_or(line);
    let count = stripped.bytes().take_while(|&b| b == ch).count();
    match expected_len {
        Some(req) if count != req => return None,
        None if count < 7 => return None,
        _ => {}
    }
    let rest = &stripped[count..];
    if rest.is_empty() {
        Some((count, String::new()))
    } else {
        rest.strip_prefix(' ')
            .map(|label| (count, label.trim_end().to_string()))
    }
}

fn match_separator_line(line: &str, marker_len: usize) -> bool {
    let stripped = line.strip_suffix('\n').unwrap_or(line);
    stripped.len() == marker_len && stripped.bytes().all(|b| b == b'=')
}

fn push_clean(segments: &mut Vec<ConflictSegment>, text: String) {
    if text.is_empty() {
        return;
    }
    if let Some(ConflictSegment::Clean(existing)) = segments.last_mut() {
        existing.push_str(&text);
    } else {
        segments.push(ConflictSegment::Clean(text));
    }
}

/// Parse Git conflict markers in `content`, supporting standard 2-way (`<<<<<<<`/`=======`/`>>>>>>>`),
/// `diff3`/`zdiff3` (`|||||||` base section), and custom `conflict-marker-size >= 7`.
/// Returns `(segments, uses_crlf)` with segments normalized to LF.
pub fn parse_conflict_markers(content: &str) -> (Vec<ConflictSegment>, bool) {
    let uses_crlf = content.contains("\r\n");
    if content.is_empty() {
        return (Vec::new(), false);
    }

    let normalized = if uses_crlf {
        content.replace("\r\n", "\n")
    } else {
        content.to_string()
    };

    let mut segments: Vec<ConflictSegment> = Vec::new();
    let mut clean_buf = String::new();
    let mut active: Option<ActiveConflict> = None;
    let mut next_index = 0usize;

    for line in normalized.split_inclusive('\n') {
        if let Some(mut cur) = active.take() {
            cur.raw_buf.push_str(line);
            match cur.section {
                ConflictSection::Ours => {
                    if let Some((_, lbl)) = match_marker_line(line, b'|', Some(cur.marker_len)) {
                        cur.section = ConflictSection::Base;
                        cur.base_label = if lbl.is_empty() { None } else { Some(lbl) };
                        cur.base = Some(String::new());
                        active = Some(cur);
                    } else if match_separator_line(line, cur.marker_len) {
                        cur.section = ConflictSection::Theirs;
                        active = Some(cur);
                    } else {
                        cur.ours.push_str(line);
                        active = Some(cur);
                    }
                }
                ConflictSection::Base => {
                    if match_separator_line(line, cur.marker_len) {
                        cur.section = ConflictSection::Theirs;
                        active = Some(cur);
                    } else {
                        if let Some(base) = cur.base.as_mut() {
                            base.push_str(line);
                        }
                        active = Some(cur);
                    }
                }
                ConflictSection::Theirs => {
                    if let Some((_, theirs_label)) =
                        match_marker_line(line, b'>', Some(cur.marker_len))
                    {
                        segments.push(ConflictSegment::Conflict(ConflictBlock {
                            index: next_index,
                            marker_len: cur.marker_len.max(7),
                            ours_label: cur.ours_label,
                            base_label: cur.base_label,
                            theirs_label,
                            ours: cur.ours,
                            base: cur.base,
                            theirs: cur.theirs,
                        }));
                        next_index += 1;
                    } else {
                        cur.theirs.push_str(line);
                        active = Some(cur);
                    }
                }
            }
        } else if let Some((marker_len, ours_label)) = match_marker_line(line, b'<', None) {
            push_clean(&mut segments, std::mem::take(&mut clean_buf));
            active = Some(ActiveConflict {
                marker_len,
                section: ConflictSection::Ours,
                ours_label,
                base_label: None,
                ours: String::new(),
                base: None,
                theirs: String::new(),
                raw_buf: line.to_string(),
            });
        } else {
            clean_buf.push_str(line);
        }
    }

    if let Some(unclosed) = active {
        clean_buf.push_str(&unclosed.raw_buf);
    }
    push_clean(&mut segments, clean_buf);

    (segments, uses_crlf)
}

fn emit_unresolved_block(out: &mut String, block: &ConflictBlock) {
    let len = block.marker_len.max(7);
    let open = "<".repeat(len);
    let base_sep = "|".repeat(len);
    let mid = "=".repeat(len);
    let close = ">".repeat(len);

    out.push_str(&open);
    if !block.ours_label.is_empty() {
        out.push(' ');
        out.push_str(&block.ours_label);
    }
    out.push('\n');
    out.push_str(&block.ours);
    if !block.ours.is_empty() && !block.ours.ends_with('\n') {
        out.push('\n');
    }
    if let Some(base) = &block.base {
        out.push_str(&base_sep);
        if let Some(lbl) = block.base_label.as_deref()
            && !lbl.is_empty()
        {
            out.push(' ');
            out.push_str(lbl);
        }
        out.push('\n');
        out.push_str(base);
        if !base.is_empty() && !base.ends_with('\n') {
            out.push('\n');
        }
    }
    out.push_str(&mid);
    out.push('\n');
    out.push_str(&block.theirs);
    if !block.theirs.is_empty() && !block.theirs.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&close);
    if !block.theirs_label.is_empty() {
        out.push(' ');
        out.push_str(&block.theirs_label);
    }
    out.push('\n');
}

/// Render resolved file content from parsed `segments` and per-block `choices`, restoring CRLF
/// line endings when `uses_crlf` is true. Returns `(rendered_content, unresolved_count)`.
pub fn render_resolved_content(
    segments: &[ConflictSegment],
    choices: &HashMap<usize, ConflictChoice>,
    uses_crlf: bool,
) -> (String, usize) {
    let mut out = String::new();
    let mut unresolved_count = 0usize;

    for seg in segments {
        match seg {
            ConflictSegment::Clean(text) => out.push_str(text),
            ConflictSegment::Conflict(block) => match choices.get(&block.index).copied() {
                Some(ConflictChoice::Ours) => out.push_str(&block.ours),
                Some(ConflictChoice::Theirs) => out.push_str(&block.theirs),
                Some(ConflictChoice::BothOursFirst) => {
                    out.push_str(&block.ours);
                    if !block.ours.is_empty()
                        && !block.ours.ends_with('\n')
                        && !block.theirs.is_empty()
                    {
                        out.push('\n');
                    }
                    out.push_str(&block.theirs);
                }
                Some(ConflictChoice::BothTheirsFirst) => {
                    out.push_str(&block.theirs);
                    if !block.theirs.is_empty()
                        && !block.theirs.ends_with('\n')
                        && !block.ours.is_empty()
                    {
                        out.push('\n');
                    }
                    out.push_str(&block.ours);
                }
                None => {
                    unresolved_count += 1;
                    emit_unresolved_block(&mut out, block);
                }
            },
        }
    }

    let final_out = if uses_crlf {
        out.replace("\r\n", "\n").replace('\n', "\r\n")
    } else {
        out
    };
    (final_out, unresolved_count)
}

/// Atomically write resolved `content` to `repo/<path>` via a sibling temporary file and
/// Windows AV/indexer retry (`retry_fs_op`), optionally staging the file with `git add -- <path>`.
pub fn write_resolved_file_and_stage(
    repo: &Path,
    path: &str,
    content: &str,
    mark_resolved: bool,
) -> Result<(), GitError> {
    if !repo.join(".git").exists() {
        return Err(GitError::NotARepo(repo.to_path_buf()));
    }
    let rel_path = validate_relative_subpath(path, "Resolved file path")?;
    if rel_path == ".git" || rel_path.starts_with(".git/") {
        return Err(GitError::InvalidCommand(format!(
            "Refusing to write inside .git metadata: '{rel_path}'"
        )));
    }

    let target = repo.join(&rel_path);
    let parent_dir = target.parent().ok_or_else(|| {
        GitError::InvalidCommand(format!(
            "Resolved path has no parent directory: '{rel_path}'"
        ))
    })?;
    std::fs::create_dir_all(parent_dir)?;

    let seq = TMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("resolved");
    let tmp_path = parent_dir.join(format!(".{file_name}.subflow-tmp-{pid}-{seq}"));

    let write_res = (|| -> std::io::Result<()> {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp_path)?;
        f.write_all(content.as_bytes())?;
        f.flush()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(GitError::Io(e));
    }

    if let Err(e) = retry_fs_op(|| std::fs::rename(&tmp_path, &target)) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(GitError::Io(e));
    }

    if mark_resolved {
        run_git_checked(repo, ["add", "--", &rel_path])?;
    }
    Ok(())
}

/// Resolve an entire conflicted file by choosing ours or theirs.
/// Uses `git rm -- <path>` when the chosen side deleted the file (`DeletedByOurs` + `choose_ours`,
/// `DeletedByTheirs` + `!choose_ours`, or `BothDeleted`), otherwise checks out the chosen stage
/// (`git checkout --ours/--theirs -- <path>`) and stages it (`git add -- <path>`).
pub fn resolve_whole_file(
    repo: &Path,
    file: &UnmergedFile,
    choose_ours: bool,
) -> Result<(), GitError> {
    if !repo.join(".git").exists() {
        return Err(GitError::NotARepo(repo.to_path_buf()));
    }
    let rel_path = validate_relative_subpath(&file.path, "Conflict file path")?;
    if file.is_submodule || file.kind == ConflictKind::SubmodulePointer {
        return Err(GitError::InvalidCommand(
            "Submodule pointer conflicts must be resolved via resolve_submodule_pointer_conflict."
                .into(),
        ));
    }

    let should_remove = matches!(
        (file.kind, choose_ours),
        (ConflictKind::BothDeleted, _)
            | (ConflictKind::DeletedByOurs, true)
            | (ConflictKind::DeletedByTheirs, false)
    );

    if should_remove {
        run_git_checked(repo, ["rm", "--", &rel_path])?;
    } else {
        let side_flag = if choose_ours { "--ours" } else { "--theirs" };
        run_git_checked(repo, ["checkout", side_flag, "--", &rel_path])?;
        run_git_checked(repo, ["add", "--", &rel_path])?;
    }
    Ok(())
}

/// Resolve a mode-`160000` submodule pointer conflict by checking out `target_sha` inside the
/// initialized submodule and staging its updated gitlink in `repo`.
/// Refuses to run if `repo.join(&file.path).join(".git")` does not exist so an uninitialized
/// submodule can never cause a checkout in the parent repository.
pub fn resolve_submodule_pointer_conflict(
    repo: &Path,
    file: &UnmergedFile,
    target_sha: &str,
) -> Result<(), GitError> {
    if !repo.join(".git").exists() {
        return Err(GitError::NotARepo(repo.to_path_buf()));
    }
    let rel_path = validate_relative_subpath(&file.path, "Submodule path")?;
    let sha = validate_ref_arg(target_sha, "Submodule target SHA")?;

    let sub_dir = repo.join(&rel_path);
    if !sub_dir.join(".git").exists() {
        return Err(GitError::InvalidCommand(format!(
            "Submodule '{rel_path}' is not initialized (missing .git inside '{}'). Initialize it before resolving pointer conflicts.",
            sub_dir.display()
        )));
    }

    run_git_checked(&sub_dir, ["checkout", sha, "--"])?;
    run_git_checked(repo, ["add", "--", &rel_path])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::branch::{ActiveGitOp, continue_merge, detect_active_git_op};
    use crate::git::cmd::run_git;

    #[test]
    fn test_parse_ls_files_unmerged_z_all_kinds_and_submodule() {
        let raw = concat!(
            "100644 1111111111111111111111111111111111111111 1\tsrc/both_mod.rs\0",
            "100644 2222222222222222222222222222222222222222 2\tsrc/both_mod.rs\0",
            "100644 3333333333333333333333333333333333333333 3\tsrc/both_mod.rs\0",
            "100644 aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa 2\tdir/both added.txt\0",
            "100644 bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb 3\tdir/both added.txt\0",
            "100644 4444444444444444444444444444444444444444 1\tdel_theirs.txt\0",
            "100644 5555555555555555555555555555555555555555 2\tdel_theirs.txt\0",
            "100644 6666666666666666666666666666666666666666 1\tdel_ours.txt\0",
            "100644 7777777777777777777777777777777777777777 3\tdel_ours.txt\0",
            "100644 8888888888888888888888888888888888888888 1\tboth_del.txt\0",
            "160000 cccccccccccccccccccccccccccccccccccccccc 1\tlibs/core\0",
            "160000 dddddddddddddddddddddddddddddddddddddddd 2\tlibs/core\0",
            "160000 eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee 3\tlibs/core\0",
            "malformed_without_tab\0",
        );

        let parsed = parse_ls_files_unmerged_z(raw);
        assert_eq!(parsed.len(), 6);

        let by_path: HashMap<&str, &UnmergedFile> =
            parsed.iter().map(|f| (f.path.as_str(), f)).collect();

        let uu = by_path["src/both_mod.rs"];
        assert_eq!(uu.kind, ConflictKind::BothModified);
        assert!(!uu.is_submodule);
        assert_eq!(
            uu.base_sha.as_deref(),
            Some("1111111111111111111111111111111111111111")
        );
        assert_eq!(
            uu.ours_sha.as_deref(),
            Some("2222222222222222222222222222222222222222")
        );
        assert_eq!(
            uu.theirs_sha.as_deref(),
            Some("3333333333333333333333333333333333333333")
        );

        let aa = by_path["dir/both added.txt"];
        assert_eq!(aa.kind, ConflictKind::BothAdded);
        assert!(aa.base_sha.is_none());
        assert!(aa.ours_sha.is_some());
        assert!(aa.theirs_sha.is_some());

        let ud = by_path["del_theirs.txt"];
        assert_eq!(ud.kind, ConflictKind::DeletedByTheirs);
        assert!(ud.theirs_sha.is_none());

        let du = by_path["del_ours.txt"];
        assert_eq!(du.kind, ConflictKind::DeletedByOurs);
        assert!(du.ours_sha.is_none());

        let dd = by_path["both_del.txt"];
        assert_eq!(dd.kind, ConflictKind::BothDeleted);
        assert!(dd.base_sha.is_some());
        assert!(dd.ours_sha.is_none());
        assert!(dd.theirs_sha.is_none());

        let sub = by_path["libs/core"];
        assert_eq!(sub.kind, ConflictKind::SubmodulePointer);
        assert!(sub.is_submodule);
        assert_eq!(
            sub.ours_sha.as_deref(),
            Some("dddddddddddddddddddddddddddddddddddddddd")
        );
        assert_eq!(
            sub.theirs_sha.as_deref(),
            Some("eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee")
        );
    }

    #[test]
    fn test_parse_conflict_markers_two_way_diff3_crlf_and_marker_size_9() {
        // 1. Standard 2-way LF
        let two_way = "top\n<<<<<<< HEAD\nours line\n=======\ntheirs line\n>>>>>>> feat\nbottom\n";
        let (segs, crlf) = parse_conflict_markers(two_way);
        assert!(!crlf);
        assert_eq!(segs.len(), 3);
        assert_eq!(segs[0], ConflictSegment::Clean("top\n".into()));
        assert_eq!(
            segs[1],
            ConflictSegment::Conflict(ConflictBlock {
                index: 0,
                marker_len: 7,
                ours_label: "HEAD".into(),
                base_label: None,
                theirs_label: "feat".into(),
                ours: "ours line\n".into(),
                base: None,
                theirs: "theirs line\n".into(),
            })
        );
        assert_eq!(segs[2], ConflictSegment::Clean("bottom\n".into()));

        // 2. diff3 with CRLF
        let diff3_crlf = concat!(
            "hdr\r\n",
            "<<<<<<< HEAD\r\n",
            "ours\r\n",
            "||||||| merged common ancestors\r\n",
            "base\r\n",
            "=======\r\n",
            "theirs\r\n",
            ">>>>>>> branch-b\r\n",
            "ftr\r\n",
        );
        let (segs3, crlf3) = parse_conflict_markers(diff3_crlf);
        assert!(crlf3);
        assert_eq!(segs3.len(), 3);
        match &segs3[1] {
            ConflictSegment::Conflict(b) => {
                assert_eq!(b.index, 0);
                assert_eq!(b.ours_label, "HEAD");
                assert_eq!(b.base_label.as_deref(), Some("merged common ancestors"));
                assert_eq!(b.theirs_label, "branch-b");
                assert_eq!(b.ours, "ours\n");
                assert_eq!(b.base.as_deref(), Some("base\n"));
                assert_eq!(b.theirs, "theirs\n");
            }
            other => panic!("expected Conflict segment, got {other:?}"),
        }

        // 3. Custom conflict-marker-size = 9 containing embedded 7-char markers inside body
        let size9 = concat!(
            "<<<<<<<<< HEAD\n",
            "doc:\n",
            "<<<<<<< inner\n",
            "=======\n",
            ">>>>>>> inner\n",
            "||||||||| base-ref\n",
            "orig\n",
            "=========\n",
            "incoming\n",
            ">>>>>>>>> incoming-ref\n",
        );
        let (segs9, crlf9) = parse_conflict_markers(size9);
        assert!(!crlf9);
        assert_eq!(segs9.len(), 1);
        match &segs9[0] {
            ConflictSegment::Conflict(b) => {
                assert_eq!(b.marker_len, 9);
                assert_eq!(b.ours_label, "HEAD");
                assert_eq!(b.base_label.as_deref(), Some("base-ref"));
                assert_eq!(b.theirs_label, "incoming-ref");
                assert_eq!(b.ours, "doc:\n<<<<<<< inner\n=======\n>>>>>>> inner\n");
                assert_eq!(b.base.as_deref(), Some("orig\n"));
                assert_eq!(b.theirs, "incoming\n");
            }
            other => panic!("expected Conflict segment, got {other:?}"),
        }

        // 4. Unclosed marker preserves content without data loss
        let unclosed = "prefix\n<<<<<<< HEAD\nno closing marker\n";
        let (segs_u, _) = parse_conflict_markers(unclosed);
        assert_eq!(segs_u, vec![ConflictSegment::Clean(unclosed.into())]);
    }

    #[test]
    fn test_render_resolved_content_all_four_choices_crlf_and_unresolved() {
        let crlf_doc = concat!(
            "a\r\n",
            "<<<<<<< HEAD\r\n",
            "ours1\r\n",
            "=======\r\n",
            "theirs1\r\n",
            ">>>>>>> feat\r\n",
            "mid\r\n",
            "<<<<<<< HEAD\r\n",
            "ours2\r\n",
            "=======\r\n",
            "theirs2\r\n",
            ">>>>>>> feat\r\n",
            "z\r\n",
        );
        let (segs, uses_crlf) = parse_conflict_markers(crlf_doc);
        assert!(uses_crlf);

        // Partial resolution leaves block 1 unresolved
        let mut partial = HashMap::new();
        partial.insert(0, ConflictChoice::Ours);
        let (partial_out, unresolved) = render_resolved_content(&segs, &partial, uses_crlf);
        assert_eq!(unresolved, 1);
        assert!(partial_out.starts_with("a\r\nours1\r\nmid\r\n<<<<<<< HEAD\r\n"));
        assert!(partial_out.ends_with(">>>>>>> feat\r\nz\r\n"));

        // Ours + Theirs
        let mut c1 = HashMap::new();
        c1.insert(0, ConflictChoice::Ours);
        c1.insert(1, ConflictChoice::Theirs);
        let (out1, unres1) = render_resolved_content(&segs, &c1, true);
        assert_eq!(unres1, 0);
        assert_eq!(out1, "a\r\nours1\r\nmid\r\ntheirs2\r\nz\r\n");

        // BothOursFirst + BothTheirsFirst (LF output)
        let mut c2 = HashMap::new();
        c2.insert(0, ConflictChoice::BothOursFirst);
        c2.insert(1, ConflictChoice::BothTheirsFirst);
        let (out2, unres2) = render_resolved_content(&segs, &c2, false);
        assert_eq!(unres2, 0);
        assert_eq!(out2, "a\nours1\ntheirs1\nmid\ntheirs2\nours2\nz\n");

        // Empty ours side produces no extra blank line
        let empty_ours = "top\n<<<<<<< HEAD\n=======\nadded\n>>>>>>> feat\nend\n";
        let (segs_e, _) = parse_conflict_markers(empty_ours);
        let mut ce = HashMap::new();
        ce.insert(0, ConflictChoice::Ours);
        let (out_e, unres_e) = render_resolved_content(&segs_e, &ce, false);
        assert_eq!(unres_e, 0);
        assert_eq!(out_e, "top\nend\n");
    }

    #[test]
    fn test_decode_blob_preview_binary_and_512kb_cap() {
        let mut bin = vec![b'a'; 100];
        bin[50] = 0;
        assert!(decode_blob_preview(&bin).is_none());

        // > 512 KB with multi-byte UTF-8 character straddling the exact boundary
        let mut huge = vec![b'x'; MAX_BLOB_PREVIEW_BYTES - 1];
        huge.extend_from_slice("🚀tail".as_bytes());
        let decoded = decode_blob_preview(&huge).expect("valid UTF-8 text should decode");
        assert!(decoded.ends_with("\n... (truncated at 512 KB)"));
        assert!(!decoded.contains('\u{FFFD}'));
    }

    #[test]
    fn test_resolve_submodule_pointer_conflict_uninit_guard_and_validation() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path();

        run_git_checked(repo, ["init", "-b", "main"]).unwrap();
        run_git_checked(repo, ["config", "user.name", "SubFlow Test"]).unwrap();
        run_git_checked(repo, ["config", "user.email", "test@subflow.local"]).unwrap();
        run_git_checked(repo, ["config", "commit.gpgsign", "false"]).unwrap();
        run_git_checked(repo, ["config", "core.autocrlf", "false"]).unwrap();

        std::fs::write(repo.join("root.txt"), "initial\n").unwrap();
        run_git_checked(repo, ["add", "--", "root.txt"]).unwrap();
        run_git_checked(repo, ["commit", "-m", "root commit"]).unwrap();
        let head_before = run_git_readonly_checked(repo, ["rev-parse", "HEAD"])
            .unwrap()
            .trim()
            .to_string();

        // Create an empty uninitialized submodule directory (no .git inside)
        std::fs::create_dir_all(repo.join("libs/uninit")).unwrap();
        let unmerged_sub = UnmergedFile {
            path: "libs/uninit".into(),
            kind: ConflictKind::SubmodulePointer,
            base_sha: Some("1111111111111111111111111111111111111111".into()),
            ours_sha: Some("2222222222222222222222222222222222222222".into()),
            theirs_sha: Some("3333333333333333333333333333333333333333".into()),
            is_submodule: true,
        };

        // Must refuse uninitialized submodule and never touch parent HEAD
        let err = resolve_submodule_pointer_conflict(repo, &unmerged_sub, &head_before)
            .expect_err("uninitialized submodule must return error");
        assert!(matches!(err, GitError::InvalidCommand(_)));

        let head_after = run_git_readonly_checked(repo, ["rev-parse", "HEAD"])
            .unwrap()
            .trim()
            .to_string();
        assert_eq!(head_before, head_after);

        // Must reject traversal path and leading-dash target SHA
        let bad_path = UnmergedFile {
            path: "../outside".into(),
            ..unmerged_sub.clone()
        };
        assert!(matches!(
            resolve_submodule_pointer_conflict(repo, &bad_path, &head_before),
            Err(GitError::InvalidCommand(_))
        ));
        assert!(matches!(
            resolve_submodule_pointer_conflict(repo, &unmerged_sub, "--force"),
            Err(GitError::InvalidCommand(_))
        ));
    }

    #[test]
    fn test_real_merge_conflict_three_way_blobs_write_stage_and_whole_file_resolution() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path();

        run_git_checked(repo, ["init", "-b", "main"]).unwrap();
        run_git_checked(repo, ["config", "user.name", "SubFlow Test"]).unwrap();
        run_git_checked(repo, ["config", "user.email", "test@subflow.local"]).unwrap();
        run_git_checked(repo, ["config", "commit.gpgsign", "false"]).unwrap();
        run_git_checked(repo, ["config", "core.autocrlf", "false"]).unwrap();

        std::fs::write(repo.join("both.txt"), "base line\n").unwrap();
        std::fs::write(repo.join("del_theirs.txt"), "keep or drop\n").unwrap();
        std::fs::write(repo.join("del_ours.txt"), "ours drops\n").unwrap();
        run_git_checked(repo, ["add", "-A"]).unwrap();
        run_git_checked(repo, ["commit", "-m", "base"]).unwrap();

        // Feature branch: edit both.txt, delete del_theirs.txt, edit del_ours.txt
        run_git_checked(repo, ["checkout", "-b", "feature"]).unwrap();
        std::fs::write(repo.join("both.txt"), "theirs line\n").unwrap();
        run_git_checked(repo, ["rm", "--", "del_theirs.txt"]).unwrap();
        std::fs::write(repo.join("del_ours.txt"), "theirs updated\n").unwrap();
        run_git_checked(repo, ["add", "-A"]).unwrap();
        run_git_checked(repo, ["commit", "-m", "feature changes"]).unwrap();

        // Main branch: edit both.txt, edit del_theirs.txt, delete del_ours.txt
        run_git_checked(repo, ["checkout", "main", "--"]).unwrap();
        std::fs::write(repo.join("both.txt"), "ours line\n").unwrap();
        std::fs::write(repo.join("del_theirs.txt"), "ours updated\n").unwrap();
        run_git_checked(repo, ["rm", "--", "del_ours.txt"]).unwrap();
        run_git_checked(repo, ["add", "-A"]).unwrap();
        run_git_checked(repo, ["commit", "-m", "main changes"]).unwrap();

        // Trigger merge conflict
        let merge_out = run_git(repo, ["merge", "--no-ff", "feature"]).unwrap();
        assert!(!merge_out.success(), "merge should produce conflicts");
        assert_eq!(detect_active_git_op(repo), ActiveGitOp::Merge);

        let unmerged = list_unmerged_files(repo).unwrap();
        assert_eq!(unmerged.len(), 3);
        let by_path: HashMap<&str, &UnmergedFile> =
            unmerged.iter().map(|f| (f.path.as_str(), f)).collect();
        assert_eq!(by_path["both.txt"].kind, ConflictKind::BothModified);
        assert_eq!(
            by_path["del_theirs.txt"].kind,
            ConflictKind::DeletedByTheirs
        );
        assert_eq!(by_path["del_ours.txt"].kind, ConflictKind::DeletedByOurs);

        // Verify 3-way blobs for both.txt
        let blobs = load_three_way_blobs(repo, by_path["both.txt"]).unwrap();
        assert!(!blobs.is_binary);
        assert_eq!(blobs.base.as_deref(), Some("base line\n"));
        assert_eq!(blobs.ours.as_deref(), Some("ours line\n"));
        assert_eq!(blobs.theirs.as_deref(), Some("theirs line\n"));

        // Parse markers, resolve both.txt with BothOursFirst, write atomically and stage
        let raw_both = std::fs::read_to_string(repo.join("both.txt")).unwrap();
        let (segs, crlf) = parse_conflict_markers(&raw_both);
        let mut choices = HashMap::new();
        choices.insert(0, ConflictChoice::BothOursFirst);
        let (resolved, unresolved) = render_resolved_content(&segs, &choices, crlf);
        assert_eq!(unresolved, 0);
        assert_eq!(resolved, "ours line\ntheirs line\n");
        write_resolved_file_and_stage(repo, "both.txt", &resolved, true).unwrap();

        // Accept deletion (theirs) on del_theirs.txt -> git rm
        resolve_whole_file(repo, by_path["del_theirs.txt"], false).unwrap();
        assert!(!repo.join("del_theirs.txt").exists());

        // Keep theirs on del_ours.txt -> git checkout --theirs + git add
        resolve_whole_file(repo, by_path["del_ours.txt"], false).unwrap();
        assert_eq!(
            std::fs::read_to_string(repo.join("del_ours.txt")).unwrap(),
            "theirs updated\n"
        );

        assert!(list_unmerged_files(repo).unwrap().is_empty());
        continue_merge(repo).expect("continue_merge should finish cleanly");
        assert_eq!(detect_active_git_op(repo), ActiveGitOp::None);
    }

    #[test]
    fn test_partial_save_preserves_custom_marker_size_9_and_reparses_cleanly() {
        let doc = concat!(
            "header\n",
            "<<<<<<<<< HEAD\n",
            "first ours\n",
            "=========\n",
            "first theirs\n",
            ">>>>>>>>> feat\n",
            "between\n",
            "<<<<<<<<< HEAD\n",
            "example conflict:\n",
            "<<<<<<< nested\n",
            "=======\n",
            ">>>>>>> nested\n",
            "||||||||| base-ref\n",
            "orig base\n",
            "=========\n",
            "second theirs\n",
            ">>>>>>>>> feat\n",
            "footer\n",
        );

        let (segs, uses_crlf) = parse_conflict_markers(doc);
        assert!(!uses_crlf);

        // Resolve only block 0; leave block 1 unresolved so partial save emits 9-char markers
        let mut choices = HashMap::new();
        choices.insert(0, ConflictChoice::Ours);
        let (partial, unresolved) = render_resolved_content(&segs, &choices, uses_crlf);
        assert_eq!(unresolved, 1);
        assert!(partial.contains("<<<<<<<<< HEAD\n"));
        assert!(partial.contains("||||||||| base-ref\n"));
        assert!(partial.contains("=========\n"));
        assert!(partial.contains(">>>>>>>>> feat\n"));

        // Re-parsing must preserve block 1 cleanly without being corrupted by embedded 7-char markers
        let (reparsed, crlf2) = parse_conflict_markers(&partial);
        assert!(!crlf2);
        let conflicts: Vec<&ConflictBlock> = reparsed
            .iter()
            .filter_map(|s| match s {
                ConflictSegment::Conflict(b) => Some(b),
                ConflictSegment::Clean(_) => None,
            })
            .collect();
        assert_eq!(conflicts.len(), 1);
        let b = conflicts[0];
        assert_eq!(b.marker_len, 9);
        assert_eq!(b.ours_label, "HEAD");
        assert_eq!(b.base_label.as_deref(), Some("base-ref"));
        assert_eq!(b.theirs_label, "feat");
        assert_eq!(
            b.ours,
            "example conflict:\n<<<<<<< nested\n=======\n>>>>>>> nested\n"
        );
        assert_eq!(b.base.as_deref(), Some("orig base\n"));
        assert_eq!(b.theirs, "second theirs\n");
    }
}
