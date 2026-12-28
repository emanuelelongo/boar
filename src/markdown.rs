//! A small, forgiving Markdown reader.  It understands the syntax the app
//! writes: headings, emphasis, highlights, tags, links, wiki links, lists,
//! tasks, quotes, tables, fenced code and images.

use std::collections::HashMap;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InlineStyle {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub code: bool,
    pub highlight: Option<HighlightColor>,
    pub tag: bool,
    pub link: bool,
    pub wiki_link: bool,
    pub marker: bool,
    pub math: bool,
    pub footnote: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HighlightColor { Default, Green, Red, Blue, Yellow, Purple }

impl HighlightColor {
    pub const ALL: [Self; 6] = [Self::Default, Self::Green, Self::Red, Self::Blue, Self::Yellow, Self::Purple];

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Default", Self::Green => "Green", Self::Red => "Red",
            Self::Blue => "Blue", Self::Yellow => "Yellow", Self::Purple => "Purple",
        }
    }

    pub fn opening(self) -> &'static str {
        match self {
            Self::Default => "==", Self::Green => "=={green}", Self::Red => "=={red}",
            Self::Blue => "=={blue}", Self::Yellow => "=={yellow}", Self::Purple => "=={purple}",
        }
    }

    pub fn rgb(self, dark: bool) -> Option<[u8; 3]> {
        Some(match (self, dark) {
            (Self::Default, _) => return None,
            (Self::Green, false) => [189, 235, 182], (Self::Green, true) => [47, 91, 61],
            (Self::Red, false) => [255, 201, 202], (Self::Red, true) => [120, 55, 62],
            (Self::Blue, false) => [198, 222, 255], (Self::Blue, true) => [50, 79, 125],
            (Self::Yellow, false) => [255, 233, 152], (Self::Yellow, true) => [102, 79, 30],
            (Self::Purple, false) => [229, 207, 255], (Self::Purple, true) => [87, 60, 120],
        })
    }
}

#[derive(Clone, Debug)]
pub struct Token {
    pub text: String,
    pub style: InlineStyle,
    pub url: Option<String>,
    pub link_source: Option<std::ops::Range<usize>>,
}

pub(crate) fn is_vscode_file_url(url: &url::Url) -> bool {
    matches!(url.scheme(), "vscode" | "vscode-insiders")
        && url.host_str() == Some("file")
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && url.path().strip_prefix('/')
            .is_some_and(|path| !path.is_empty() && !path.starts_with('/'))
}

fn emit(tokens: &mut Vec<Token>, text: &str, style: InlineStyle) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = tokens.last_mut() {
        if last.style == style && last.link_source.is_none() {
            last.text.push_str(text);
            return;
        }
    }
    tokens.push(Token {
        text: text.to_string(),
        style,
        url: None,
        link_source: None,
    });
}

fn emit_link(
    tokens: &mut Vec<Token>,
    source: &[char],
    range: std::ops::Range<usize>,
    label: std::ops::Range<usize>,
    style: InlineStyle,
    target: &str,
    include_markers: bool,
) {
    if label.is_empty() {
        emit(tokens, &source[range].iter().collect::<String>(), style);
        return;
    }
    let marker = |span: std::ops::Range<usize>| Token {
        text: source[span].iter().collect(),
        style: InlineStyle { marker: true, ..style },
        url: None,
        link_source: Some(range.clone()),
    };
    if include_markers {
        tokens.push(marker(range.start..label.start));
    }
    tokens.push(Token {
        text: source[label.clone()].iter().collect(),
        style,
        url: Some(target.to_owned()),
        link_source: Some(range.clone()),
    });
    if include_markers {
        tokens.push(marker(label.end..range.end));
    }
}

fn boundary(prev: Option<char>) -> bool {
    match prev {
        None => true,
        Some(c) => {
            c.is_whitespace() || matches!(c, '(' | '[' | '{' | '"' | '\'' | '>' | '·' | '—' | '-')
        }
    }
}

fn is_hex_colour(tag: &str) -> bool {
    let t = tag.trim();
    (t.len() == 3 || t.len() == 4 || t.len() == 6 || t.len() == 8)
        && t.chars().all(|c| c.is_ascii_hexdigit())
}

pub fn scan_tag_at(s: &str, hash_byte: usize) -> Option<(String, usize)> {
    let after = &s[hash_byte + 1..];
    let mut end = 0usize;
    let mut has_real = false;
    for (idx, ch) in after.char_indices() {
        let ok = ch.is_alphanumeric()
            || ch == '_'
            || ch == '-'
            || ch == '/'
            || ch == '.'
            || (!ch.is_ascii() && !ch.is_whitespace());
        if ok {
            if !ch.is_ascii_digit() {
                has_real = true;
            }
            end = idx + ch.len_utf8();
        } else {
            break;
        }
    }
    if end == 0 || !has_real {
        return None;
    }
    let tag = after[..end].trim_end_matches('/').to_string();
    if tag.is_empty() || is_hex_colour(&tag) {
        return None;
    }
    Some((tag, hash_byte + 1 + end))
}

pub fn tags_in_text(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        // A heading marker is never a tag.
        if line.trim_start().starts_with('#') && line.trim_start().chars().nth(1) == Some(' ') {
            continue;
        }
        let bytes = line.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] == b'#' {
                let prev = line[..i].chars().next_back();
                if boundary(prev) {
                    if let Some((tag, _)) = scan_tag_at(line, i) {
                        for part in tag_paths(&tag) {
                            if !out.iter().any(|x: &String| x.eq_ignore_ascii_case(&part)) {
                                out.push(part);
                            }
                        }
                    }
                }
            }
            i += 1;
        }
    }
    out
}

/// `a/b/c` contributes the display tag `a/b/c`; its parents are listed separately
/// in the sidebar, but not injected into a note's own tag list.
fn tag_paths(tag: &str) -> Vec<String> {
    vec![tag.trim_matches('/').to_string()]
}

pub fn normalize_tag(tag: &str) -> String {
    tag.trim()
        .trim_start_matches('#')
        .trim_matches('/')
        .to_string()
}

pub fn parse_inline(input: &str, include_markers: bool) -> Vec<Token> {
    parse_inline_with_references(input, include_markers, None)
}

pub type ReferenceLinks<'a> = HashMap<String, &'a str>;

fn reference_key(label: &str) -> String {
    label.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

pub fn parse_inline_with_references(
    input: &str,
    include_markers: bool,
    references: Option<&ReferenceLinks<'_>>,
) -> Vec<Token> {
    let chars: Vec<char> = input.chars().collect();
    let mut tokens = Vec::new();
    let mut style = InlineStyle::default();
    let mut i = 0usize;
    let mut prev: Option<char> = None;
    let mut highlight_delimiter = '=';

    while i < chars.len() {
        let ch = chars[i];

        if ch == '\\' && i + 1 < chars.len() {
            if include_markers {
                emit(
                    &mut tokens,
                    "\\",
                    InlineStyle {
                        marker: true,
                        ..style
                    },
                );
            }
            emit(&mut tokens, &chars[i + 1].to_string(), style);
            prev = Some(chars[i + 1]);
            i += 2;
            continue;
        }

        if style.code {
            if ch == '`' {
                style.code = false;
                if include_markers {
                    emit(
                        &mut tokens,
                        "`",
                        InlineStyle {
                            marker: true,
                            ..style
                        },
                    );
                }
            } else {
                emit(&mut tokens, &ch.to_string(), style);
            }
            prev = Some(ch);
            i += 1;
            continue;
        }

        if ch == '`' {
            style.code = true;
            if include_markers {
                emit(
                    &mut tokens,
                    "`",
                    InlineStyle {
                        marker: true,
                        ..style
                    },
                );
            }
            prev = Some(ch);
            i += 1;
            continue;
        }

        if ch == '*' && i + 1 < chars.len() && chars[i + 1] == '*' {
            style.bold = !style.bold;
            if include_markers {
                emit(
                    &mut tokens,
                    "**",
                    InlineStyle {
                        marker: true,
                        ..style
                    },
                );
            }
            prev = Some('*');
            i += 2;
            continue;
        }
        if ch == '_' && i + 1 < chars.len() && chars[i + 1] == '_' {
            style.bold = !style.bold;
            if include_markers {
                emit(
                    &mut tokens,
                    "__",
                    InlineStyle {
                        marker: true,
                        ..style
                    },
                );
            }
            prev = Some('_');
            i += 2;
            continue;
        }
        if ch == '~' && i + 1 < chars.len() && chars[i + 1] == '~' {
            style.strike = !style.strike;
            if include_markers {
                emit(
                    &mut tokens,
                    "~~",
                    InlineStyle {
                        marker: true,
                        ..style
                    },
                );
            }
            prev = Some('~');
            i += 2;
            continue;
        }
        if matches!(ch, '=' | ':') && chars.get(i + 1) == Some(&ch)
            && (style.highlight.is_none() || ch == highlight_delimiter)
        {
            let mut width = 2;
            style.highlight = if style.highlight.is_some() {
                None
            } else {
                highlight_delimiter = ch;
                let color = HighlightColor::ALL[1..].iter().copied().find(|color| {
                    ch == '=' && chars[i..].iter().copied().zip(color.opening().chars())
                        .take_while(|(a, b)| a == b).count() == color.opening().len()
                }).unwrap_or(HighlightColor::Default);
                width = color.opening().len();
                Some(color)
            };
            if include_markers {
                let m: String = chars[i..i + width].iter().collect();
                emit(
                    &mut tokens,
                    &m,
                    InlineStyle {
                        marker: true,
                        ..style
                    },
                );
            }
            prev = Some(ch);
            i += width;
            continue;
        }
        if ch == '~' {
            style.underline = !style.underline;
            if include_markers {
                emit(
                    &mut tokens,
                    "~",
                    InlineStyle {
                        marker: true,
                        ..style
                    },
                );
            }
            prev = Some(ch);
            i += 1;
            continue;
        }
        if ch == '*' || ch == '_' {
            style.italic = !style.italic;
            if include_markers {
                emit(
                    &mut tokens,
                    &ch.to_string(),
                    InlineStyle {
                        marker: true,
                        ..style
                    },
                );
            }
            prev = Some(ch);
            i += 1;
            continue;
        }

        if ch == '$' && chars.get(i + 1).is_some_and(|c| *c != '$' && !c.is_whitespace()) {
            if let Some(end) = math_inline_end(&chars, i) {
                let source: String = chars[i + 1..end].iter().collect();
                if include_markers {
                    emit(&mut tokens, "$", InlineStyle { marker: true, ..style });
                }
                tokens.push(Token { text: source, style: InlineStyle { math: true, ..style }, url: None, link_source: None });
                if include_markers {
                    emit(&mut tokens, "$", InlineStyle { marker: true, ..style });
                }
                prev = Some('$');
                i = end + 1;
                continue;
            }
        }

        if ch == '[' && chars.get(i + 1) == Some(&'^') {
            if let Some(close) = find_char(&chars, i + 2, ']') {
                let label: String = chars[i + 2..close].iter().collect();
                if valid_footnote_label(&label) {
                    if include_markers {
                        emit(&mut tokens, "[^", InlineStyle { marker: true, ..style });
                    }
                    tokens.push(Token { text: label, style: InlineStyle { footnote: true, ..style }, url: None, link_source: None });
                    if include_markers {
                        emit(&mut tokens, "]", InlineStyle { marker: true, ..style });
                    }
                    prev = Some(']');
                    i = close + 1;
                    continue;
                }
            }
        }

        if ch == '[' {
            // [label](target) or [[wiki title]]
            if i + 1 < chars.len() && chars[i + 1] == '[' {
                if let Some(close) = find_chars(&chars, i + 2, "]]") {
                    let content: String = chars[i + 2..close].iter().collect();
                    let (target, alias) = wiki_target_and_alias(&content);
                    let label_start = if alias.is_some() {
                        i + 2 + target.chars().count() + 1
                    } else {
                        i + 2
                    };
                    emit_link(&mut tokens, &chars, i..close + 2, label_start..close,
                        InlineStyle { link: true, wiki_link: true, ..style }, target.trim(), include_markers);
                    prev = Some(']');
                    i = close + 2;
                    continue;
                }
            }
            if let Some(close_label) = find_char(&chars, i + 1, ']') {
                if close_label + 1 < chars.len() && chars[close_label + 1] == '(' {
                    if let Some(close_url) = find_char(&chars, close_label + 2, ')') {
                        let url: String = chars[close_label + 2..close_url].iter().collect();
                        emit_link(&mut tokens, &chars, i..close_url + 1, i + 1..close_label,
                            InlineStyle { link: true, ..style }, &url, include_markers);
                        prev = Some(')');
                        i = close_url + 1;
                        continue;
                    }
                }
                if let Some(references) = references.filter(|references| !references.is_empty()) {
                    let reference_end = if chars.get(close_label + 1) == Some(&'[') {
                        find_char(&chars, close_label + 2, ']')
                    } else {
                        None
                    };
                    let reference = match reference_end {
                        Some(end) if end > close_label + 2 => &chars[close_label + 2..end],
                        _ => &chars[i + 1..close_label],
                    };
                    let key = reference_key(&reference.iter().collect::<String>());
                    if let Some(url) = references.get(&key) {
                        let end = reference_end.unwrap_or(close_label) + 1;
                        emit_link(&mut tokens, &chars, i..end, i + 1..close_label,
                            InlineStyle { link: true, ..style }, url, include_markers);
                        prev = Some(']');
                        i = end;
                        continue;
                    }
                }
            }
        }

        if ch == '#' && boundary(prev) {
            let start = byte_index(&chars, i);
            if let Some((_, end)) = scan_tag_at(input, start) {
                emit(&mut tokens, &input[start..end], InlineStyle { tag: true, ..style });
                prev = Some(' ');
                i = input[..end].chars().count();
                continue;
            }
        }

        // Bare links: www.example.com, https://… and name@example.com
        if ch.is_ascii_alphanumeric() || ch == 'h' || ch == 'w' {
            if boundary(prev) {
                let rest = &input[byte_index(&chars, i)..];
                if rest.starts_with("http://")
                    || rest.starts_with("https://")
                    || rest.starts_with("www.")
                    || rest.starts_with("mailto:")
                    || rest.starts_with("boar://")
                {
                    let mut end = 0usize;
                    for (n, c) in rest.char_indices() {
                        if c.is_whitespace() || matches!(c, ')' | ']' | '}' | ',' | ';') {
                            break;
                        }
                        end = n + c.len_utf8();
                    }
                    if end > 0 {
                        let link = &rest[..end];
                        emit(
                            &mut tokens,
                            link,
                            InlineStyle {
                                link: true,
                                ..style
                            },
                        );
                        prev = link.chars().next_back();
                        i += link.chars().count();
                        continue;
                    }
                }
            }
        }

        emit(&mut tokens, &ch.to_string(), style);
        prev = Some(ch);
        i += 1;
    }

    tokens
}

fn byte_index(chars: &[char], char_idx: usize) -> usize {
    chars[..char_idx].iter().map(|c| c.len_utf8()).sum()
}

fn find_char(chars: &[char], from: usize, needle: char) -> Option<usize> {
    (from..chars.len()).find(|&i| chars[i] == needle)
}

fn find_chars(chars: &[char], from: usize, needle: &str) -> Option<usize> {
    let n: Vec<char> = needle.chars().collect();
    if n.is_empty() || from + n.len() > chars.len() {
        return None;
    }
    (from..=chars.len() - n.len()).find(|&i| chars[i..i + n.len()] == n[..])
}

#[derive(Clone, Debug)]
pub enum BlockKind {
    Heading(usize, String),
    Paragraph(String),
    Bullet {
        level: usize,
        text: String,
    },
    Numbered {
        level: usize,
        number: usize,
        text: String,
    },
    Todo {
        level: usize,
        done: bool,
        text: String,
    },
    Quote(String),
    Code {
        lang: String,
        text: String,
    },
    Separator,
    Table(Vec<Vec<String>>, Vec<TableAlignment>),
    Image {
        alt: String,
        src: String,
    },
    Empty,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalloutKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl CalloutKind {
    pub fn title(self) -> &'static str {
        match self {
            Self::Note => "Note",
            Self::Tip => "Tip",
            Self::Important => "Important",
            Self::Warning => "Warning",
            Self::Caution => "Caution",
        }
    }

    pub fn color(self) -> [u8; 3] {
        match self {
            Self::Note => [53, 121, 190],
            Self::Tip => [38, 132, 87],
            Self::Important => [134, 83, 183],
            Self::Warning => [190, 110, 31],
            Self::Caution => [191, 61, 69],
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Note => "ⓘ",
            Self::Tip => "✦",
            Self::Important => "◆",
            Self::Warning => "⚠",
            Self::Caution => "!",
        }
    }
}

pub fn callout_header(text: &str) -> Option<(CalloutKind, &str)> {
    let (kind, title) = text.strip_prefix("[!")?.split_once(']')?;
    let kind = match kind.to_ascii_uppercase().as_str() {
        "NOTE" => CalloutKind::Note,
        "TIP" => CalloutKind::Tip,
        "IMPORTANT" => CalloutKind::Important,
        "WARNING" => CalloutKind::Warning,
        "CAUTION" => CalloutKind::Caution,
        _ => return None,
    };
    if !title.is_empty() && !title.starts_with(char::is_whitespace) {
        return None;
    }
    Some((kind, title.trim_start()))
}

pub fn callout(text: &str) -> Option<(CalloutKind, &str, &str)> {
    let (header, body) = text.split_once('\n').unwrap_or((text, ""));
    let (kind, title) = callout_header(header)?;
    Some((kind, if title.is_empty() { kind.title() } else { title }, body))
}

pub fn footnote_definition(text: &str) -> Option<(&str, &str)> {
    let (label, body) = text.trim_start().strip_prefix("[^")?.split_once("]:")?;
    valid_footnote_label(label).then_some((label, body.trim_start()))
}

pub fn reference_definition(text: &str) -> Option<(&str, &str)> {
    let (label, destination) = text.strip_prefix('[')?.split_once("]:")?;
    if label.trim().is_empty() || label.starts_with('^') || label.contains(['[', ']']) {
        return None;
    }
    let destination = destination.trim();
    let (url, title) = if let Some(destination) = destination.strip_prefix('<') {
        destination.split_once('>')?
    } else {
        destination.split_at(destination.find(char::is_whitespace).unwrap_or(destination.len()))
    };
    if !title.is_empty() && !title.starts_with(char::is_whitespace) {
        return None;
    }
    let title = title.trim_start();
    let valid_title = title.is_empty() || (title.len() >= 2 && matches!(
        (title.as_bytes().first(), title.as_bytes().last()),
        (Some(b'"'), Some(b'"')) | (Some(b'\''), Some(b'\'')) | (Some(b'('), Some(b')'))
    ));
    (!url.is_empty() && valid_title).then_some((label, url))
}

pub fn reference_links(blocks: &[Block]) -> ReferenceLinks<'_> {
    let mut references = ReferenceLinks::new();
    for block in blocks {
        if let BlockKind::Paragraph(text) = &block.kind {
            if let Some((label, url)) = reference_definition(text) {
                references.entry(reference_key(label)).or_insert(url);
            }
        }
    }
    references
}

fn valid_footnote_label(label: &str) -> bool {
    !label.is_empty() && !label.contains(|c: char| c.is_whitespace() || c == '[' || c == ']')
}

fn math_inline_end(chars: &[char], start: usize) -> Option<usize> {
    let mut end = start + 1;
    while end < chars.len() && chars[end] != '\n' {
        match chars[end] {
            '\\' => end += 2,
            '$' => {
                return (!chars[end - 1].is_whitespace()
                    && !chars.get(end + 1).is_some_and(|c| *c == '$' || c.is_ascii_digit()))
                    .then_some(end);
            }
            _ => end += 1,
        }
    }
    None
}

pub fn math_block_end(lines: &[&str], start: usize) -> Option<usize> {
    if lines.get(start)?.trim() != "$$" {
        return None;
    }
    lines[start + 1..].iter().position(|line| line.trim() == "$$").map(|offset| start + offset + 1)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableAlignment {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug)]
pub struct Block {
    pub line: usize,
    pub kind: BlockKind,
}

pub fn fence_marker(text: &str) -> Option<(char, usize)> {
    let ch = text.chars().next()?;
    if !matches!(ch, '`' | '~') { return None; }
    let len = text.chars().take_while(|c| *c == ch).count();
    (len >= 3).then_some((ch, len))
}

/// Portable Markdown fragment, also used by the HTML exporter.
pub fn heading_anchor(text: &str) -> String {
    let text = parse_inline(text, false).iter().map(|t| t.text.as_str()).collect::<String>();
    let mut anchor = String::new();
    for ch in text.to_lowercase().chars() {
        if ch.is_alphanumeric() || ch == '_' || ch == '-' { anchor.push(ch); }
        else if ch.is_whitespace() && !anchor.ends_with('-') { anchor.push('-'); }
    }
    anchor.trim_matches('-').to_string()
}

pub fn code_line_mask(text: &str) -> Vec<bool> {
    let lines: Vec<_> = text.split('\n').collect();
    let mut fence: Option<(char, usize)> = None;
    let mut math_end = 0;
    lines.iter().enumerate().map(|(index, line)| {
        if index < math_end {
            return true;
        }
        let line = line.trim_start();
        let marker = fence_marker(line);
        if let Some((ch, size)) = fence {
            if marker.is_some_and(|(c, n)| c == ch && n >= size && line[n..].trim().is_empty()) {
                fence = None;
            }
            true
        } else if let Some(marker) = marker {
            fence = Some(marker);
            true
        } else if let Some(end) = math_block_end(&lines, index) {
            math_end = end + 1;
            true
        } else {
            false
        }
    }).collect()
}

/// The width in characters of the marker that opens a bullet, task or
/// numbered item, with the layout's kind name for it. The task width is
/// the one the layout has always used: through `]`, plus the one space
/// after it when the writer put one there.
pub(crate) fn list_marker_len(trimmed: &str) -> Option<(usize, &'static str)> {
    if parse_task(trimmed).is_some() {
        let mut len = trimmed.find(']').map(|x| x + 1).unwrap_or(0);
        if len < trimmed.len() && trimmed.as_bytes()[len] == b' ' {
            len += 1;
        }
        return Some((len, "task"));
    }
    if trimmed.starts_with("- ")
        || trimmed.starts_with("* ")
        || trimmed.starts_with("+ ")
    {
        return Some((2, "bullet"));
    }
    if parse_numbered(trimmed).is_some() {
        let digits = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
        return Some((digits + 2, "number"));
    }
    None
}

pub(crate) fn list_break_continues(previous: &str, next: &str, indent: usize) -> bool {
    previous.ends_with("  ") && next.as_bytes().get(..indent)
        .is_some_and(|prefix| prefix.iter().all(|byte| matches!(byte, b' ' | b'\t')))
}

fn list_item_text(lines: &[&str], start: usize, indent: usize, mut text: String) -> (String, usize) {
    let mut end = start + 1;
    while end < lines.len() && list_break_continues(lines[end - 1], lines[end], indent) {
        text.push('\n');
        text.push_str(lines[end][indent..].trim());
        end += 1;
    }
    (text, end)
}

pub fn blocks(text: &str) -> Vec<Block> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < lines.len() {
        let raw = lines[i];
        let line = raw.trim_end();
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        let level = indent / 2;

        if trimmed.is_empty() {
            out.push(Block {
                line: i,
                kind: BlockKind::Empty,
            });
            i += 1;
            continue;
        }

        if let Some(end) = math_block_end(&lines, i) {
            out.push(Block {
                line: i,
                kind: BlockKind::Code { lang: "math".into(), text: lines[i + 1..end].join("\n") },
            });
            i = end + 1;
            continue;
        }

        if let Some(fence) = fence_marker(trimmed) {
            let start = i;
            let lang = trimmed[fence.1..].split_whitespace().next().unwrap_or("").to_string();
            let mut body_lines = Vec::new();
            i += 1;
            while i < lines.len() {
                let candidate = lines[i].trim_start();
                if fence_marker(candidate).is_some_and(|(ch, len)| {
                    ch == fence.0 && len >= fence.1 && candidate[len..].trim().is_empty()
                }) { break; }
                body_lines.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            out.push(Block {
                line: start,
                kind: BlockKind::Code { lang, text: body_lines.join("\n") },
            });
            continue;
        }

        if trimmed == "---" || trimmed == "***" || trimmed == "___" {
            out.push(Block {
                line: i,
                kind: BlockKind::Separator,
            });
            i += 1;
            continue;
        }

        let mut heading_level = 0usize;
        for (n, ch) in trimmed.chars().take(7).enumerate() {
            if ch == '#' {
                heading_level = n + 1;
            } else {
                break;
            }
        }
        if heading_level > 0
            && heading_level <= 6
            && trimmed.chars().nth(heading_level) == Some(' ')
        {
            let text = trimmed[heading_level..].trim_start().to_string();
            out.push(Block {
                line: i,
                kind: BlockKind::Heading(heading_level, text),
            });
            i += 1;
            continue;
        }

        if trimmed.starts_with('>') {
            let mut body = trimmed[1..].trim_start().to_string();
            let mut j = i + 1;
            while j < lines.len() {
                let next = lines[j].trim_start();
                if next.starts_with('>') {
                    body.push('\n');
                    body.push_str(next[1..].trim_start());
                    j += 1;
                } else {
                    break;
                }
            }
            out.push(Block {
                line: i,
                kind: BlockKind::Quote(body),
            });
            i = j;
            continue;
        }

        if let Some((rows, alignment)) = table_rows(&lines, i) {
            let start = i;
            i += rows.len() + 1;
            out.push(Block { line: start, kind: BlockKind::Table(rows, alignment) });
            continue;
        }

        let item = raw.trim_start();
        if let Some((marker, kind)) = list_marker_len(item) {
            let (body, end) = list_item_text(&lines, i, indent + marker, item[marker..].trim().into());
            let kind = match kind {
                "task" => BlockKind::Todo { level, done: parse_task(item).unwrap().0, text: body },
                "number" => BlockKind::Numbered { level, number: parse_numbered(item).unwrap().0, text: body },
                _ => BlockKind::Bullet { level, text: body },
            };
            out.push(Block { line: i, kind });
            i = end;
            continue;
        }

        if let Some((alt, src)) = parse_image(trimmed) {
            out.push(Block {
                line: i,
                kind: BlockKind::Image { alt, src },
            });
            i += 1;
            continue;
        }

        out.push(Block {
            line: i,
            kind: BlockKind::Paragraph(trimmed.to_string()),
        });
        i += 1;
    }
    out
}

pub fn parse_task(s: &str) -> Option<(bool, String)> {
    let t = s.trim_start();
    if t.len() < 5 {
        return None;
    }
    let bytes = t.as_bytes();
    if !matches!(bytes[0], b'-' | b'*' | b'+') || bytes[1] != b' ' || bytes[2] != b'[' {
        return None;
    }
    if bytes[4] != b']' {
        return None;
    }
    let mark = bytes[3] as char;
    let done = mark == 'x' || mark == 'X';
    if !done && mark != ' ' {
        return None;
    }
    let rest = t[5..].trim_start().to_string();
    Some((done, rest))
}

pub fn parse_numbered(s: &str) -> Option<(usize, String)> {
    let t = s.trim_start();
    let mut n = 0usize;
    let mut consumed = 0usize;
    for (i, ch) in t.char_indices() {
        if ch.is_ascii_digit() {
            n = n
                .saturating_mul(10)
                .saturating_add(ch as usize - '0' as usize);
            consumed = i + 1;
        } else {
            break;
        }
    }
    if consumed == 0 {
        return None;
    }
    let rest = &t[consumed..];
    if rest.starts_with(". ") || rest.starts_with(") ") {
        Some((n, rest[2..].trim_start().to_string()))
    } else {
        None
    }
}

fn parse_image(s: &str) -> Option<(String, String)> {
    let t = s.trim();
    if !t.starts_with("![") {
        return None;
    }
    let close = t.find("](")?;
    if !t.ends_with(')') {
        return None;
    }
    let alt = t[2..close].to_string();
    let src = t[close + 2..t.len() - 1].to_string();
    Some((alt, src))
}

fn split_table_row(s: &str) -> Option<Vec<String>> {
    let source = s.trim();
    let mut cells = vec![String::new()];
    let mut chars = source.chars().peekable();
    let mut has_pipe = false;
    let mut trailing_pipe = false;
    while let Some(ch) = chars.next() {
        trailing_pipe = ch == '|';
        if ch == '\\' && chars.peek() == Some(&'|') {
            chars.next();
            cells.last_mut().unwrap().push('|');
        } else if ch == '|' {
            has_pipe = true;
            cells.push(String::new());
        } else {
            cells.last_mut().unwrap().push(ch);
        }
    }
    if !has_pipe {
        return None;
    }
    if source.starts_with('|') {
        cells.remove(0);
    }
    if trailing_pipe {
        cells.pop();
    }
    Some(cells.into_iter().map(|cell| cell.trim().to_owned()).collect())
}

pub fn table_rows(lines: &[&str], start: usize) -> Option<(Vec<Vec<String>>, Vec<TableAlignment>)> {
    let header = split_table_row(lines.get(start)?)?;
    let rule = lines.get(start + 1)?;
    let rule = split_table_row(rule).unwrap_or_else(|| vec![rule.trim().to_owned()]);
    if header.is_empty() || header.len() != rule.len() || !rule.iter().all(|cell| {
        let dashes = cell.strip_prefix(':').unwrap_or(cell);
        let dashes = dashes.strip_suffix(':').unwrap_or(dashes);
        !dashes.is_empty() && dashes.bytes().all(|byte| byte == b'-')
    }) {
        return None;
    }
    let alignment = rule.iter().map(|cell| {
        if !cell.ends_with(':') {
            TableAlignment::Left
        } else if cell.starts_with(':') {
            TableAlignment::Center
        } else {
            TableAlignment::Right
        }
    }).collect();
    let columns = header.len();
    let mut rows = vec![header];
    for line in &lines[start + 2..] {
        let Some(mut row) = split_table_row(line) else { break };
        row.resize(columns, String::new());
        rows.push(row);
    }
    Some((rows, alignment))
}

pub fn plain_text(text: &str) -> String {
    let mut pieces: Vec<String> = Vec::new();
    for b in blocks(text) {
        match b.kind {
            BlockKind::Heading(_, t)
            | BlockKind::Paragraph(t)
            | BlockKind::Quote(t)
            | BlockKind::Bullet { text: t, .. }
            | BlockKind::Numbered { text: t, .. }
            | BlockKind::Todo { text: t, .. } => {
                let line: String = parse_inline(&t, false)
                    .into_iter()
                    .map(|x| x.text)
                    .collect();
                pieces.push(line);
            }
            BlockKind::Code { text, .. } => pieces.push(text),
            BlockKind::Image { alt, .. } => pieces.push(alt),
            BlockKind::Table(rows, _) => {
                for row in rows {
                    pieces.push(row.join(" "));
                }
            }
            BlockKind::Separator | BlockKind::Empty => {}
        }
    }
    pieces.join(" ")
}

/// Scripts that write words without spaces between them. Bear's `SFTextAnalyzer`
/// counts these separately from space-separated words when estimating reading time.
fn is_non_spaced_script(c: char) -> bool {
    matches!(
        c as u32,
        0x0E00..=0x0E7F     // Thai
            | 0x0E80..=0x0EFF // Lao
            | 0x1000..=0x109F // Myanmar
            | 0x1780..=0x17FF // Khmer
            | 0x2E80..=0x2FFF // CJK radicals
            | 0x3040..=0x30FF // Hiragana and Katakana
            | 0x3100..=0x31FF // Bopomofo and Hangul Jamo
            | 0x3400..=0x4DBF // CJK Extension A
            | 0x4E00..=0x9FFF // CJK Unified Ideographs
            | 0xA000..=0xA4CF // Yi
            | 0xAC00..=0xD7AF // Hangul syllables
            | 0xF900..=0xFAFF // CJK compatibility ideographs
            | 0x20000..=0x2FA1F // CJK Extensions B onwards
    )
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WordCounts {
    /// Words in scripts that separate words with spaces (Latin, Cyrillic, …).
    pub spaced: usize,
    /// Words in scripts that do not (each Han/Kana/Hangul/Thai character is one word).
    pub non_spaced: usize,
}

impl WordCounts {
    pub fn total(self) -> usize {
        self.spaced + self.non_spaced
    }
}

pub fn word_counts(text: &str) -> WordCounts {
    let mut counts = WordCounts::default();
    for token in plain_text(text).split_whitespace() {
        if token
            .chars()
            .any(|c| c.is_alphanumeric() && !is_non_spaced_script(c))
        {
            counts.spaced += 1;
        }
        counts.non_spaced += token.chars().filter(|c| is_non_spaced_script(*c)).count();
    }
    counts
}

pub fn word_count(text: &str) -> usize {
    word_counts(text).total()
}

/// `-[SFTextAnalyzer characterCountForString:range:]` at `0x8c658` enumerates
/// composed character sequences (`NSStringEnumerationByComposedCharacterSequences`),
/// so an emoji or a letter plus its combining accent counts once.
pub fn char_count(text: &str) -> usize {
    text.graphemes(true).count()
}

pub fn char_count_no_spaces(text: &str) -> usize {
    text.graphemes(true).filter(|g| !g.chars().all(char::is_whitespace)).count()
}

pub fn paragraph_count(text: &str) -> usize {
    text.lines().filter(|l| !l.trim().is_empty()).count()
}

/// Bear's recovered reading speeds. Keep these named so the implementation
/// cannot silently drift from the decompiled SFTextAnalyzer initializer.
pub const SPACED_WORDS_PER_MINUTE: f64 = 200.0;
pub const NON_SPACED_WORDS_PER_MINUTE: f64 = 300.0;

/// Bear's read-time arithmetic, recovered from
/// `-[SFTextAnalyzer readTimeForSpacedWordCount:andNonSpacedWordCount:]` at
/// `0x8cd14` in BearCore: spaced words ÷ 200 + non-spaced words ÷ 300,
/// multiplied by 60, truncated to whole seconds.
pub fn read_time_seconds(text: &str) -> u64 {
    let counts = word_counts(text);
    let seconds = (counts.spaced as f64 / SPACED_WORDS_PER_MINUTE
        + counts.non_spaced as f64 / NON_SPACED_WORDS_PER_MINUTE)
        * 60.0;
    seconds.trunc() as u64
}

/// Exact label shape from `-[SFNoteInfoTextAnalysisItem formatTimeFromSeconds:]`
/// at `0xc3484`: `1h 23m Read Time`, `2m 5s Read Time`, or `45s Read Time`.
pub fn read_time_label(seconds: u64) -> String {
    if seconds >= 3600 {
        format!("{}h {}m Read Time", seconds / 3600, (seconds % 3600) / 60)
    } else {
        let minutes = seconds / 60;
        let rest = seconds % 60;
        if minutes == 0 {
            format!("{rest}s Read Time")
        } else {
            format!("{minutes}m {rest}s Read Time")
        }
    }
}

/// The same value without the trailing `Read Time`, for compact status bars.
pub fn read_time_compact(seconds: u64) -> String {
    if seconds >= 3600 {
        format!("{}h {}m", seconds / 3600, (seconds % 3600) / 60)
    } else {
        let minutes = seconds / 60;
        let rest = seconds % 60;
        if minutes == 0 {
            format!("{rest}s")
        } else {
            format!("{minutes}m {rest}s")
        }
    }
}

pub fn todo_counts(text: &str) -> (usize, usize) {
    let mut done = 0;
    let mut total = 0;
    for b in blocks(text) {
        if let BlockKind::Todo { done: d, .. } = b.kind {
            total += 1;
            if d {
                done += 1;
            }
        }
    }
    (done, total)
}

pub fn has_open_todo(text: &str) -> bool {
    for b in blocks(text) {
        if let BlockKind::Todo { done: false, .. } = b.kind {
            return true;
        }
    }
    false
}

fn wiki_target_and_alias(content: &str) -> (&str, Option<&str>) {
    match content.split_once('|') {
        Some((target, alias)) if !target.trim().is_empty() && !alias.trim().is_empty() => {
            (target, Some(alias))
        }
        _ => (content, None),
    }
}

pub fn wiki_links(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0usize;
    while i + 1 < chars.len() {
        if chars[i] == '[' && chars[i + 1] == '[' {
            if let Some(end) = find_chars(&chars, i + 2, "]]") {
                let s: String = chars[i + 2..end].iter().collect();
                let (target, _) = wiki_target_and_alias(&s);
                if !target.trim().is_empty() {
                    out.push(target.trim().to_string());
                }
                i = end + 2;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Flip the checkbox on a source line (used by the preview).
pub fn toggle_todo_line(text: &mut String, line_no: usize) {
    let mut lines: Vec<String> = text.lines().map(|s| s.to_string()).collect();
    if let Some(line) = lines.get_mut(line_no) {
        let trimmed = line.trim_start();
        if let Some((done, _)) = parse_task(trimmed) {
            let offset = line.len() - trimmed.len();
            let bytes = line.as_bytes();
            let mark_idx = offset + 3;
            if mark_idx < bytes.len() {
                let new_mark = if done { ' ' } else { 'x' };
                let mut chars: Vec<char> = line.chars().collect();
                chars[mark_idx] = new_mark;
                *line = chars.into_iter().collect();
                // Keep trailing newline shape.
                *text = lines.join("\n");
            }
        }
    }
}

pub fn strip_markdown_markers(text: &str) -> String {
    parse_inline(text, false)
        .into_iter()
        .map(|t| t.text)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aliased_wiki_links_keep_the_target_and_only_display_the_label() {
        let source = "📝 [[Start here/Write a note|How to write]] and [[Plain]]";
        let live = parse_inline(source, true);
        assert_eq!(live.iter().map(|token| token.text.as_str()).collect::<String>(), source);
        let rendered = parse_inline(source, false);
        assert_eq!(rendered.iter().map(|token| token.text.as_str()).collect::<String>(),
            "📝 How to write and Plain");
        let alias = rendered.iter().find(|token| token.text == "How to write").unwrap();
        assert_eq!(alias.url.as_deref(), Some("Start here/Write a note"));
        assert!(alias.style.wiki_link);
        assert_eq!(wiki_links(source), ["Start here/Write a note", "Plain"]);
    }

    #[test]
    fn bear_extensions_preserve_source_and_leave_code_literal() {
        let inline = r"Math $x^2 + \alpha$ and notes[^1][^two]. Code `$y$`.";
        let tokens = parse_inline(inline, true);
        assert_eq!(tokens.iter().map(|token| token.text.as_str()).collect::<String>(), inline);
        assert_eq!(tokens.iter().filter(|token| token.style.math).map(|token| token.text.as_str()).collect::<Vec<_>>(),
            [r"x^2 + \alpha"]);
        assert_eq!(tokens.iter().filter(|token| token.style.footnote).map(|token| token.text.as_str()).collect::<Vec<_>>(),
            ["1", "two"]);
        assert!(!parse_inline(r"\$5 and $10", false).iter().any(|token| token.style.math));
        assert_eq!(footnote_definition("[^1]: Longer explanation"), Some(("1", "Longer explanation")));

        let text = "> [!WARNING] Working theory\n> First line\n> Second line\n\n$$\n\\frac{1}{2}\n$$";
        let blocks = blocks(text);
        let BlockKind::Quote(quote) = &blocks[0].kind else { panic!("expected quote block"); };
        assert_eq!(callout(quote), Some((CalloutKind::Warning, "Working theory", "First line\nSecond line")));
        assert_eq!(callout("[!TIP]"), Some((CalloutKind::Tip, "Tip", "")));
        assert!(callout("[!UNKNOWN] Leave this alone").is_none());
        assert!(matches!(&blocks[2].kind, BlockKind::Code { lang, .. } if lang == "math"));
        assert_eq!(code_line_mask("$$\n# literal\n$$\n# heading"), [true, true, true, false]);
    }

    #[test]
    fn tables_keep_header_position_alignment_and_escaped_pipes() {
        let source = "Intro\n\nName | Example | Count\n:--- | :---: | ---:\nA | `x\\|y` | 3\n| B | `z` |\n\nEnd";
        let blocks = blocks(source);
        let table = blocks.iter().find(|block| matches!(block.kind, BlockKind::Table(..))).unwrap();
        assert_eq!(table.line, 2);
        let BlockKind::Table(rows, alignment) = &table.kind else { panic!("expected table"); };
        assert_eq!(rows[1], ["A", "`x|y`", "3"]);
        assert_eq!(rows[2], ["B", "`z`", ""]);
        assert_eq!(alignment, &[TableAlignment::Left, TableAlignment::Center, TableAlignment::Right]);
        assert!(table_rows(&["A | B", ":-: | invalid:"], 0).is_none());
    }

    #[test]
    fn tags_ignore_headings_and_hex_colours() {
        let text = "# Heading\n\nA #work and #work/deep tag. #FFFFFF #2026";
        let tags = tags_in_text(text);
        assert!(tags.contains(&"work".to_string()));
        assert!(tags.contains(&"work/deep".to_string()));
        assert!(!tags.contains(&"FFFFFF".to_string()));
        assert!(!tags.contains(&"2026".to_string()));
    }

    #[test]
    fn task_lines_parse_and_toggle() {
        let p = parse_task("- [x] Done").unwrap();
        assert!(p.0);
        let mut body = "- [ ] Not done".to_string();
        toggle_todo_line(&mut body, 0);
        assert!(body.contains("[x]"));
        let blocks = blocks(&body);
        assert!(matches!(blocks[0].kind, BlockKind::Todo { done: true, .. }));
    }

    #[test]
    fn inline_styles_and_links() {
        let tokens = parse_inline("[Den](https://example.com) and **bold** and #tag", false);
        let joined: String = tokens.iter().map(|t| t.text.clone()).collect();
        assert!(joined.contains("Den"));
        assert!(!joined.contains("https://"));
        assert!(tokens.iter().any(|t| t.style.bold && t.text.contains("bold")));
        assert!(tokens.iter().any(|t| t.style.tag && t.text == "#tag"));
        assert!(tokens.iter().any(|t| t.style.link && t.url.as_deref() == Some("https://example.com")));
    }
}
