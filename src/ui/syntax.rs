use crate::git::diff::InlineSpan;
use crate::ui::theme::ThemePalette;
use egui::{Color32, FontId, TextFormat, text::LayoutJob};
use std::ops::Range;

const MAX_HIGHLIGHT_LINE_BYTES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SyntaxLang {
    Rust,
    TypeScriptJs,
    Python,
    Go,
    CSharpCJava,
    Json,
    Toml,
    Yaml,
    Shell,
    Markdown,
    #[default]
    Plain,
}

impl SyntaxLang {
    pub fn from_path(path: &str) -> Self {
        let file_name = path.rsplit(['/', '\\']).next().unwrap_or(path);
        let lower_name = file_name.to_ascii_lowercase();
        if lower_name == "makefile" || lower_name == "dockerfile" {
            return SyntaxLang::Shell;
        }
        let ext = file_name
            .rsplit_once('.')
            .map(|(_, e)| e.to_ascii_lowercase())
            .unwrap_or_default();
        match ext.as_str() {
            "rs" => SyntaxLang::Rust,
            "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "astro" => SyntaxLang::TypeScriptJs,
            "py" | "pyi" => SyntaxLang::Python,
            "go" => SyntaxLang::Go,
            "cs" | "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "java" | "kt" => {
                SyntaxLang::CSharpCJava
            }
            "json" | "jsonc" => SyntaxLang::Json,
            "toml" => SyntaxLang::Toml,
            "yml" | "yaml" => SyntaxLang::Yaml,
            "sh" | "bash" | "zsh" | "ps1" | "psm1" | "bat" | "cmd" => SyntaxLang::Shell,
            "md" | "mdx" | "markdown" => SyntaxLang::Markdown,
            _ => SyntaxLang::Plain,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    Plain,
    Keyword,
    TypeName,
    StringLit,
    NumberLit,
    Comment,
    Attribute,
}

impl TokenKind {
    pub fn color(self, palette: &ThemePalette, base_fg: Color32) -> Color32 {
        match self {
            TokenKind::Plain => base_fg,
            TokenKind::Keyword => palette.syn_keyword,
            TokenKind::TypeName => palette.syn_type,
            TokenKind::StringLit => palette.syn_string,
            TokenKind::NumberLit => palette.syn_number,
            TokenKind::Comment => palette.syn_comment,
            TokenKind::Attribute => palette.syn_attr,
        }
    }
}

// Sorted slices for O(log N) binary_search lookup (zero allocations).
const RUST_KW: &[&str] = &[
    "Self", "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
    "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move",
    "mut", "pub", "ref", "return", "self", "static", "struct", "super", "trait", "true", "type",
    "unsafe", "use", "where", "while",
];

const TS_JS_KW: &[&str] = &[
    "as",
    "async",
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "from",
    "function",
    "if",
    "implements",
    "import",
    "in",
    "instanceof",
    "interface",
    "let",
    "new",
    "null",
    "of",
    "private",
    "protected",
    "public",
    "readonly",
    "return",
    "static",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "type",
    "typeof",
    "undefined",
    "var",
    "void",
    "while",
    "yield",
];

const PYTHON_KW: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue",
    "def", "del", "elif", "else", "except", "finally", "for", "from", "global", "if", "import",
    "in", "is", "lambda", "match", "nonlocal", "not", "or", "pass", "raise", "return", "try",
    "while", "with", "yield",
];

const GO_KW: &[&str] = &[
    "break",
    "case",
    "chan",
    "const",
    "continue",
    "default",
    "defer",
    "else",
    "fallthrough",
    "false",
    "for",
    "func",
    "go",
    "goto",
    "if",
    "import",
    "interface",
    "iota",
    "map",
    "nil",
    "package",
    "range",
    "return",
    "select",
    "struct",
    "switch",
    "true",
    "type",
    "var",
];

const C_LIKE_KW: &[&str] = &[
    "abstract",
    "async",
    "await",
    "bool",
    "break",
    "case",
    "catch",
    "char",
    "class",
    "const",
    "continue",
    "default",
    "do",
    "double",
    "else",
    "enum",
    "explicit",
    "extern",
    "false",
    "final",
    "finally",
    "float",
    "for",
    "foreach",
    "if",
    "implements",
    "import",
    "in",
    "int",
    "interface",
    "internal",
    "long",
    "namespace",
    "new",
    "null",
    "nullptr",
    "override",
    "package",
    "private",
    "protected",
    "public",
    "readonly",
    "record",
    "return",
    "sealed",
    "short",
    "sizeof",
    "static",
    "struct",
    "switch",
    "template",
    "this",
    "throw",
    "true",
    "try",
    "typedef",
    "typename",
    "unsigned",
    "using",
    "var",
    "virtual",
    "void",
    "while",
];

const SHELL_KW: &[&str] = &[
    "break", "case", "catch", "continue", "do", "done", "elif", "else", "esac", "export", "fi",
    "finally", "for", "foreach", "function", "if", "in", "local", "param", "return", "then",
    "throw", "try", "until", "while",
];

fn keywords_for(lang: SyntaxLang) -> &'static [&'static str] {
    match lang {
        SyntaxLang::Rust => RUST_KW,
        SyntaxLang::TypeScriptJs => TS_JS_KW,
        SyntaxLang::Python => PYTHON_KW,
        SyntaxLang::Go => GO_KW,
        SyntaxLang::CSharpCJava => C_LIKE_KW,
        SyntaxLang::Shell => SHELL_KW,
        SyntaxLang::Json
        | SyntaxLang::Toml
        | SyntaxLang::Yaml
        | SyntaxLang::Markdown
        | SyntaxLang::Plain => &[],
    }
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn push_span(out: &mut Vec<(Range<usize>, TokenKind)>, start: usize, end: usize, kind: TokenKind) {
    if start >= end {
        return;
    }
    if let Some((prev_range, prev_kind)) = out.last_mut()
        && *prev_kind == kind
        && prev_range.end == start
    {
        prev_range.end = end;
        return;
    }
    out.push((start..end, kind));
}

fn scan_quoted(bytes: &[u8], start: usize, quote: u8) -> usize {
    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i = (i + 2).min(bytes.len());
            continue;
        }
        if bytes[i] == quote {
            return i + 1;
        }
        i += 1;
    }
    bytes.len()
}

fn scan_rust_raw_string(bytes: &[u8], start: usize) -> Option<usize> {
    if bytes.get(start) != Some(&b'r') {
        return None;
    }
    let mut hashes = 0usize;
    let mut i = start + 1;
    while i < bytes.len() && bytes[i] == b'#' {
        hashes += 1;
        i += 1;
    }
    if bytes.get(i) != Some(&b'"') {
        return None;
    }
    i += 1;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            let mut matched = 0;
            while matched < hashes
                && i + 1 + matched < bytes.len()
                && bytes[i + 1 + matched] == b'#'
            {
                matched += 1;
            }
            if matched == hashes {
                return Some(i + 1 + hashes);
            }
        }
        i += 1;
    }
    Some(bytes.len())
}

fn scan_number(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    if bytes[i] == b'0'
        && matches!(
            bytes.get(i + 1),
            Some(b'x' | b'X' | b'b' | b'B' | b'o' | b'O')
        )
    {
        i += 2;
        while i < bytes.len() && (bytes[i].is_ascii_hexdigit() || bytes[i] == b'_') {
            i += 1;
        }
        return i;
    }
    while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
        i += 1;
    }
    if bytes.get(i) == Some(&b'.') && bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
        i += 1;
        while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
            i += 1;
        }
    }
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1;
        if matches!(bytes.get(j), Some(b'+' | b'-')) {
            j += 1;
        }
        if bytes.get(j).is_some_and(u8::is_ascii_digit) {
            i = j + 1;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                i += 1;
            }
        }
    }
    // Optional numeric suffix (e.g. usize, f32, u64)
    if i < bytes.len() && is_ident_start(bytes[i]) {
        while i < bytes.len() && is_ident_continue(bytes[i]) {
            i += 1;
        }
    }
    i
}

/// Stateless per-line tokenizer returning contiguous UTF-8-safe byte ranges covering `0..line.len()`.
pub fn tokenize_line(lang: SyntaxLang, line: &str) -> Vec<(Range<usize>, TokenKind)> {
    if line.is_empty() {
        return Vec::new();
    }
    if lang == SyntaxLang::Plain || line.len() > MAX_HIGHLIGHT_LINE_BYTES {
        return vec![(0..line.len(), TokenKind::Plain)];
    }

    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut out = Vec::new();

    if lang == SyntaxLang::Markdown {
        let trimmed_start = bytes
            .iter()
            .position(|b| !b.is_ascii_whitespace())
            .unwrap_or(len);
        if trimmed_start < len {
            if bytes[trimmed_start] == b'#' {
                return vec![(0..len, TokenKind::Keyword)];
            }
            if line[trimmed_start..].starts_with("```") {
                return vec![(0..len, TokenKind::Attribute)];
            }
            if bytes[trimmed_start] == b'>' {
                return vec![(0..len, TokenKind::Comment)];
            }
        }
        let mut i = 0;
        while i < len {
            if bytes[i] == b'`' {
                let end = scan_quoted(bytes, i, b'`');
                push_span(&mut out, i, end, TokenKind::StringLit);
                i = end;
            } else {
                let start = i;
                i += 1;
                while i < len && bytes[i] != b'`' {
                    i += 1;
                }
                push_span(&mut out, start, i, TokenKind::Plain);
            }
        }
        return out;
    }

    let slash_comments = matches!(
        lang,
        SyntaxLang::Rust
            | SyntaxLang::TypeScriptJs
            | SyntaxLang::Go
            | SyntaxLang::CSharpCJava
            | SyntaxLang::Json
    );
    let hash_comments = matches!(
        lang,
        SyntaxLang::Python | SyntaxLang::Toml | SyntaxLang::Yaml | SyntaxLang::Shell
    );
    let kws = keywords_for(lang);

    let mut i = 0;
    while i < len {
        let b = bytes[i];

        // Leading TOML section header `[section]`
        if lang == SyntaxLang::Toml && b == b'[' {
            let trimmed_before = bytes[..i].iter().all(u8::is_ascii_whitespace);
            if trimmed_before && let Some(close) = bytes[i..].iter().position(|c| *c == b']') {
                let end = if bytes.get(i + close + 1) == Some(&b']') {
                    i + close + 2
                } else {
                    i + close + 1
                };
                push_span(&mut out, i, end, TokenKind::Attribute);
                i = end;
                continue;
            }
        }

        // Line comments
        if slash_comments && b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            push_span(&mut out, i, len, TokenKind::Comment);
            break;
        }
        if slash_comments && b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            let mut j = i + 2;
            while j + 1 < len && !(bytes[j] == b'*' && bytes[j + 1] == b'/') {
                j += 1;
            }
            let end = if j + 1 < len { j + 2 } else { len };
            push_span(&mut out, i, end, TokenKind::Comment);
            i = end;
            continue;
        }
        if hash_comments && b == b'#' {
            push_span(&mut out, i, len, TokenKind::Comment);
            break;
        }

        // Rust attributes `#[...]` / `#![...]`
        if lang == SyntaxLang::Rust
            && b == b'#'
            && (bytes.get(i + 1) == Some(&b'[')
                || (bytes.get(i + 1) == Some(&b'!') && bytes.get(i + 2) == Some(&b'[')))
        {
            let mut j = i + 1;
            let mut depth = 0usize;
            while j < len {
                if bytes[j] == b'[' {
                    depth += 1;
                } else if bytes[j] == b']' {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        j += 1;
                        break;
                    }
                }
                j += 1;
            }
            push_span(&mut out, i, j, TokenKind::Attribute);
            i = j;
            continue;
        }

        // Python / TS / C# / Java `@decorator`
        if matches!(
            lang,
            SyntaxLang::Python | SyntaxLang::TypeScriptJs | SyntaxLang::CSharpCJava
        ) && b == b'@'
            && bytes.get(i + 1).is_some_and(|c| is_ident_start(*c))
        {
            let mut j = i + 1;
            while j < len && (is_ident_continue(bytes[j]) || bytes[j] == b'.') {
                j += 1;
            }
            push_span(&mut out, i, j, TokenKind::Attribute);
            i = j;
            continue;
        }

        // Rust raw strings `r"..."` / `r#"..."#`
        if lang == SyntaxLang::Rust
            && b == b'r'
            && let Some(end) = scan_rust_raw_string(bytes, i)
        {
            push_span(&mut out, i, end, TokenKind::StringLit);
            i = end;
            continue;
        }

        // Double-quoted strings (and JSON keys `"key":`)
        if b == b'"' {
            let end = scan_quoted(bytes, i, b'"');
            let kind = if lang == SyntaxLang::Json {
                let mut k = end;
                while k < len && bytes[k].is_ascii_whitespace() {
                    k += 1;
                }
                if bytes.get(k) == Some(&b':') {
                    TokenKind::Attribute
                } else {
                    TokenKind::StringLit
                }
            } else {
                TokenKind::StringLit
            };
            push_span(&mut out, i, end, kind);
            i = end;
            continue;
        }

        // Backtick template/raw strings in TS/JS, Go, Shell
        if b == b'`'
            && matches!(
                lang,
                SyntaxLang::TypeScriptJs | SyntaxLang::Go | SyntaxLang::Shell
            )
        {
            let end = scan_quoted(bytes, i, b'`');
            push_span(&mut out, i, end, TokenKind::StringLit);
            i = end;
            continue;
        }

        // Single-quoted strings / Rust lifetimes vs char literals
        if b == b'\'' {
            if lang == SyntaxLang::Rust {
                // Distinguish char literal ('x', '\n', '\x7f', '\u{1f}') from lifetime ('a, 'static)
                if bytes.get(i + 1) == Some(&b'\\') {
                    let end = scan_quoted(bytes, i, b'\'');
                    push_span(&mut out, i, end, TokenKind::StringLit);
                    i = end;
                    continue;
                }
                // Check single scalar char followed immediately by closing `'`
                if let Some(ch) = line[i + 1..].chars().next() {
                    let next_idx = i + 1 + ch.len_utf8();
                    if bytes.get(next_idx) == Some(&b'\'') {
                        push_span(&mut out, i, next_idx + 1, TokenKind::StringLit);
                        i = next_idx + 1;
                        continue;
                    }
                }
                // Lifetime token: `'ident`
                if bytes.get(i + 1).is_some_and(|c| is_ident_start(*c)) {
                    let mut j = i + 2;
                    while j < len && is_ident_continue(bytes[j]) {
                        j += 1;
                    }
                    push_span(&mut out, i, j, TokenKind::Attribute);
                    i = j;
                    continue;
                }
                push_span(&mut out, i, i + 1, TokenKind::Plain);
                i += 1;
                continue;
            } else {
                let end = scan_quoted(bytes, i, b'\'');
                push_span(&mut out, i, end, TokenKind::StringLit);
                i = end;
                continue;
            }
        }

        // Shell `$VAR` / `${VAR}`
        if lang == SyntaxLang::Shell && b == b'$' {
            let mut j = i + 1;
            if bytes.get(j) == Some(&b'{') {
                while j < len && bytes[j] != b'}' {
                    j += 1;
                }
                if j < len {
                    j += 1;
                }
                push_span(&mut out, i, j, TokenKind::Attribute);
                i = j;
                continue;
            } else if bytes.get(j).is_some_and(|c| is_ident_start(*c)) {
                while j < len && is_ident_continue(bytes[j]) {
                    j += 1;
                }
                push_span(&mut out, i, j, TokenKind::Attribute);
                i = j;
                continue;
            }
        }

        // Numbers
        if b.is_ascii_digit() {
            let end = scan_number(bytes, i);
            push_span(&mut out, i, end, TokenKind::NumberLit);
            i = end;
            continue;
        }

        // Identifiers, keywords, types, and TOML/YAML keys
        if is_ident_start(b) {
            let start = i;
            i += 1;
            while i < len
                && (is_ident_continue(bytes[i])
                    || (matches!(lang, SyntaxLang::Toml | SyntaxLang::Yaml) && bytes[i] == b'-'))
            {
                i += 1;
            }
            let word = &line[start..i];
            let kind = if matches!(lang, SyntaxLang::Toml | SyntaxLang::Yaml) {
                let mut k = i;
                while k < len && bytes[k].is_ascii_whitespace() {
                    k += 1;
                }
                let is_key = (lang == SyntaxLang::Toml && bytes.get(k) == Some(&b'='))
                    || (lang == SyntaxLang::Yaml && bytes.get(k) == Some(&b':'));
                if is_key {
                    TokenKind::Attribute
                } else if matches!(word, "true" | "false" | "null" | "yes" | "no") {
                    TokenKind::Keyword
                } else {
                    TokenKind::Plain
                }
            } else if lang == SyntaxLang::Json {
                if matches!(word, "true" | "false" | "null") {
                    TokenKind::Keyword
                } else {
                    TokenKind::Plain
                }
            } else if kws.binary_search(&word).is_ok() {
                TokenKind::Keyword
            } else if word.as_bytes()[0].is_ascii_uppercase()
                && word.bytes().any(|c| c.is_ascii_lowercase())
            {
                TokenKind::TypeName
            } else {
                TokenKind::Plain
            };
            push_span(&mut out, start, i, kind);
            continue;
        }

        // Non-ASCII UTF-8 char or ASCII punctuation/whitespace
        let ch_len = line[i..].chars().next().map_or(1, char::len_utf8);
        push_span(&mut out, i, i + ch_len, TokenKind::Plain);
        i += ch_len;
    }

    out
}

/// Find case-insensitive byte ranges of `query` inside `text` (safe on ASCII & UTF-8 boundaries).
fn find_search_ranges(text: &str, query: &str) -> Vec<Range<usize>> {
    let q = query.trim();
    if q.is_empty() || text.is_empty() {
        return Vec::new();
    }
    let text_lower = text.to_ascii_lowercase();
    let q_lower = q.to_ascii_lowercase();
    if text_lower.len() != text.len() {
        return Vec::new();
    }
    let mut ranges = Vec::new();
    let mut start = 0;
    while let Some(pos) = text_lower[start..].find(&q_lower) {
        let abs = start + pos;
        let end = abs + q_lower.len();
        if text.is_char_boundary(abs) && text.is_char_boundary(end) {
            ranges.push(abs..end);
        }
        start = end.max(abs + 1);
        if start >= text_lower.len() {
            break;
        }
    }
    ranges
}

/// Merge syntax tokens, optional intra-line word-diff spans, and optional inline search matches
/// into a single `egui::text::LayoutJob` in O(S + W + Q) time.
#[allow(clippy::too_many_arguments)]
pub fn merge_syntax_and_word_diff(
    prefix: &str,
    lang: SyntaxLang,
    line: &str,
    inline_spans: Option<&[InlineSpan]>,
    search_query: &str,
    palette: &ThemePalette,
    base_fg: Color32,
    emphasis_bg: Color32,
    font_id: &FontId,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    if !prefix.is_empty() {
        job.append(
            prefix,
            0.0,
            TextFormat {
                font_id: font_id.clone(),
                color: base_fg,
                ..Default::default()
            },
        );
    }

    if line.is_empty() {
        return job;
    }

    let syn_tokens = tokenize_line(lang, line);

    // Flatten optional inline_spans into byte ranges (falling back to whole-line unemphasized).
    let mut word_ranges: Vec<(Range<usize>, bool)> = Vec::new();
    if let Some(spans) = inline_spans {
        let mut cursor = 0usize;
        for sp in spans {
            let end = (cursor + sp.text.len()).min(line.len());
            if cursor < end {
                word_ranges.push((cursor..end, sp.emphasized));
            }
            cursor = end;
        }
        if cursor < line.len() {
            word_ranges.push((cursor..line.len(), false));
        }
    }
    if word_ranges.is_empty() {
        word_ranges.push((0..line.len(), false));
    }

    let search_ranges = find_search_ranges(line, search_query);

    // Three-pointer sweep across sorted, contiguous byte intervals.
    let mut pos = 0usize;
    let mut si = 0usize;
    let mut wi = 0usize;
    let mut qi = 0usize;

    while pos < line.len() {
        while si < syn_tokens.len() && syn_tokens[si].0.end <= pos {
            si += 1;
        }
        while wi < word_ranges.len() && word_ranges[wi].0.end <= pos {
            wi += 1;
        }
        while qi < search_ranges.len() && search_ranges[qi].end <= pos {
            qi += 1;
        }

        let (syn_end, syn_kind) = syn_tokens
            .get(si)
            .map(|(r, k)| (r.end, *k))
            .unwrap_or((line.len(), TokenKind::Plain));
        let (word_end, word_emph) = word_ranges
            .get(wi)
            .map(|(r, e)| (r.end, *e))
            .unwrap_or((line.len(), false));
        let (q_end, in_search) = match search_ranges.get(qi) {
            Some(r) if pos >= r.start => (r.end, true),
            Some(r) => (r.start, false),
            None => (line.len(), false),
        };

        let next = syn_end.min(word_end).min(q_end).min(line.len());
        if next <= pos {
            break;
        }

        let fg = if in_search {
            palette.search_match_fg
        } else {
            syn_kind.color(palette, base_fg)
        };
        let bg = if in_search {
            palette.search_match_bg
        } else if word_emph {
            emphasis_bg
        } else {
            Color32::TRANSPARENT
        };

        job.append(
            &line[pos..next],
            0.0,
            TextFormat {
                font_id: font_id.clone(),
                color: fg,
                background: bg,
                ..Default::default()
            },
        );
        pos = next;
    }

    job
}

/// Highlight a single plain code line (e.g., for Blame annotations) into a `LayoutJob`.
pub fn highlight_plain_line(
    lang: SyntaxLang,
    line: &str,
    palette: &ThemePalette,
    base_fg: Color32,
    font_id: &FontId,
) -> LayoutJob {
    merge_syntax_and_word_diff(
        "",
        lang,
        line,
        None,
        "",
        palette,
        base_fg,
        Color32::TRANSPARENT,
        font_id,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::OBSIDIAN_DARK;
    use egui::FontFamily;

    #[test]
    fn test_syntax_lang_from_path_all_languages() {
        assert_eq!(SyntaxLang::from_path("src/main.rs"), SyntaxLang::Rust);
        assert_eq!(
            SyntaxLang::from_path("web/App.tsx"),
            SyntaxLang::TypeScriptJs
        );
        assert_eq!(SyntaxLang::from_path("scripts/run.py"), SyntaxLang::Python);
        assert_eq!(SyntaxLang::from_path("cmd/server.go"), SyntaxLang::Go);
        assert_eq!(
            SyntaxLang::from_path("Core/Program.cs"),
            SyntaxLang::CSharpCJava
        );
        assert_eq!(SyntaxLang::from_path("package.json"), SyntaxLang::Json);
        assert_eq!(SyntaxLang::from_path("Cargo.toml"), SyntaxLang::Toml);
        assert_eq!(SyntaxLang::from_path(".github/ci.yml"), SyntaxLang::Yaml);
        assert_eq!(
            SyntaxLang::from_path("scripts/build.ps1"),
            SyntaxLang::Shell
        );
        assert_eq!(SyntaxLang::from_path("README.md"), SyntaxLang::Markdown);
        assert_eq!(SyntaxLang::from_path("LICENSE"), SyntaxLang::Plain);
    }

    #[test]
    fn test_tokenize_rust_lifetimes_chars_raw_strings_and_attrs() {
        let line = r##"#[derive(Debug)] pub fn foo<'a>(c: char) -> &'a str { let x = '\n'; r#"hi"# } // ok"##;
        let tokens = tokenize_line(SyntaxLang::Rust, line);
        assert_eq!(tokens.first().unwrap().0.start, 0);
        assert_eq!(tokens.last().unwrap().0.end, line.len());

        let has = |needle: &str, expected: TokenKind| {
            tokens
                .iter()
                .any(|(r, k)| &line[r.clone()] == needle && *k == expected)
        };
        assert!(has("#[derive(Debug)]", TokenKind::Attribute));
        assert!(has("pub", TokenKind::Keyword));
        assert!(has("'a", TokenKind::Attribute));
        assert!(has(r"'\n'", TokenKind::StringLit));
        assert!(has(r##"r#"hi"#"##, TokenKind::StringLit));
        assert!(has("// ok", TokenKind::Comment));
    }

    #[test]
    fn test_tokenize_json_toml_yaml_python_go_shell_markdown() {
        let json = r#"  "version": 42, "ok": true"#;
        let jt = tokenize_line(SyntaxLang::Json, json);
        assert!(
            jt.iter()
                .any(|(r, k)| &json[r.clone()] == "\"version\"" && *k == TokenKind::Attribute)
        );
        assert!(
            jt.iter()
                .any(|(r, k)| &json[r.clone()] == "42" && *k == TokenKind::NumberLit)
        );
        assert!(
            jt.iter()
                .any(|(r, k)| &json[r.clone()] == "true" && *k == TokenKind::Keyword)
        );

        let toml = "[dependencies] # comment";
        let tt = tokenize_line(SyntaxLang::Toml, toml);
        assert!(
            tt.iter()
                .any(|(r, k)| &toml[r.clone()] == "[dependencies]" && *k == TokenKind::Attribute)
        );
        assert!(tt.iter().any(|(_, k)| *k == TokenKind::Comment));

        let yaml = "theme-mode: true # comment";
        let yt = tokenize_line(SyntaxLang::Yaml, yaml);
        assert!(
            yt.iter()
                .any(|(r, k)| &yaml[r.clone()] == "theme-mode" && *k == TokenKind::Attribute)
        );
        assert!(
            yt.iter()
                .any(|(r, k)| &yaml[r.clone()] == "true" && *k == TokenKind::Keyword)
        );

        let py = "@dataclass def Foo(x): return 3.14";
        let pt = tokenize_line(SyntaxLang::Python, py);
        assert!(
            pt.iter()
                .any(|(r, k)| &py[r.clone()] == "@dataclass" && *k == TokenKind::Attribute)
        );
        assert!(
            pt.iter()
                .any(|(r, k)| &py[r.clone()] == "def" && *k == TokenKind::Keyword)
        );
        assert!(
            pt.iter()
                .any(|(r, k)| &py[r.clone()] == "Foo" && *k == TokenKind::TypeName)
        );
        assert!(
            pt.iter()
                .any(|(r, k)| &py[r.clone()] == "3.14" && *k == TokenKind::NumberLit)
        );

        let sh = "export PATH=\"$HOME/bin\" # set";
        let st = tokenize_line(SyntaxLang::Shell, sh);
        assert!(
            st.iter()
                .any(|(r, k)| &sh[r.clone()] == "export" && *k == TokenKind::Keyword)
        );

        let md = "## Heading";
        assert_eq!(
            tokenize_line(SyntaxLang::Markdown, md),
            vec![(0..md.len(), TokenKind::Keyword)]
        );
    }

    #[test]
    fn test_long_line_bypasses_tokenization() {
        let long_line = "let a = 1; ".repeat(500);
        assert!(long_line.len() > MAX_HIGHLIGHT_LINE_BYTES);
        let tokens = tokenize_line(SyntaxLang::Rust, &long_line);
        assert_eq!(tokens, vec![(0..long_line.len(), TokenKind::Plain)]);
    }

    #[test]
    fn test_merge_syntax_word_diff_and_search_highlight() {
        let line = "let count = 42;";
        let spans = vec![
            InlineSpan {
                text: "let count = ".into(),
                emphasized: false,
            },
            InlineSpan {
                text: "42".into(),
                emphasized: true,
            },
            InlineSpan {
                text: ";".into(),
                emphasized: false,
            },
        ];
        let font = FontId::new(12.0, FontFamily::Monospace);
        let emph_bg = Color32::from_rgba_unmultiplied(0, 200, 0, 64);
        let job = merge_syntax_and_word_diff(
            "+",
            SyntaxLang::Rust,
            line,
            Some(&spans),
            "count",
            &OBSIDIAN_DARK,
            OBSIDIAN_DARK.green_fg,
            emph_bg,
            &font,
        );
        assert_eq!(job.text, "+let count = 42;");
        assert!(
            job.sections
                .iter()
                .any(|s| s.format.color == OBSIDIAN_DARK.syn_keyword)
        );
        assert!(
            job.sections
                .iter()
                .any(|s| s.format.color == OBSIDIAN_DARK.syn_number
                    && s.format.background == emph_bg)
        );
        assert!(job.sections.iter().any(|s| {
            s.format.background == OBSIDIAN_DARK.search_match_bg
                && s.format.color == OBSIDIAN_DARK.search_match_fg
        }));
    }
}
