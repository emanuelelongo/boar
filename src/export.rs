use std::fs;
use std::path::Path;

use serde::Serialize;

use crate::markdown::{self, BlockKind};
use crate::model::{self, Note, Store};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFormat {
    Markdown,
    Html,
    Text,
    Rtf,
    Docx,
    Epub,
    Jpg,
    TextBundle,
    Json,
}

impl ExportFormat {
    pub fn label(self) -> &'static str {
        match self {
            Self::Markdown => "Markdown",
            Self::Html => "HTML",
            Self::Text => "Plain text",
            Self::Rtf => "RTF",
            Self::Docx => "Word",
            Self::Epub => "E-book",
            Self::Jpg => "Picture",
            Self::TextBundle => "TextBundle",
            Self::Json => "JSON",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Markdown => "md",
            Self::Html => "html",
            Self::Text => "txt",
            Self::Rtf => "rtf",
            Self::Docx => "docx",
            Self::Epub => "epub",
            Self::Jpg => "jpg",
            Self::TextBundle => "textbundle",
            Self::Json => "json",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Markdown => "The note exactly as written",
            Self::Html => "A styled page for any browser",
            Self::Text => "Words only, with no markup",
            Self::Rtf => "Rich text for word processors",
            Self::Docx => "A document for Word and Pages",
            Self::Epub => "A chapter for e-book readers",
            Self::Jpg => "A picture of the note as a page",
            Self::TextBundle => "Markdown plus a folder for attachments",
            Self::Json => "A machine-readable copy",
        }
    }
}

pub fn export_note(note: &Note, format: ExportFormat, path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    if format == ExportFormat::Html && note.html_filename.is_some() {
        return fs::write(path, &note.body).map_err(|error| error.to_string());
    }
    match format {
        ExportFormat::Markdown => fs::write(path, note.markdown()).map_err(|e| e.to_string()),
        ExportFormat::Html => {
            let html = note_html(note, None);
            fs::write(path, html).map_err(|e| e.to_string())
        }
        ExportFormat::Text => {
            let text = format!("{}\n\n{}", note.title(), markdown::plain_text(note.markdown()));
            fs::write(path, text).map_err(|e| e.to_string())
        }
        ExportFormat::Rtf => {
            let rtf = note_rtf(note);
            fs::write(path, rtf).map_err(|e| e.to_string())
        }
        ExportFormat::Docx => {
            let bytes = note_docx(note);
            fs::write(path, bytes).map_err(|e| e.to_string())
        }
        ExportFormat::Epub => {
            let bytes = note_epub(note);
            fs::write(path, bytes).map_err(|e| e.to_string())
        }
        // The picture export renders the note through the window, so the
        // app handles it at click time; reaching this arm is a wiring bug.
        ExportFormat::Jpg => Err("The picture export needs the window".to_string()),
        ExportFormat::Json => {
            let text = serde_json::to_string_pretty(note).map_err(|e| e.to_string())?;
            fs::write(path, text).map_err(|e| e.to_string())
        }
        ExportFormat::TextBundle => {
            if path.exists() && path.is_file() {
                let _ = fs::remove_file(path);
            }
            fs::create_dir_all(path).map_err(|e| e.to_string())?;
            fs::write(path.join("text.markdown"), note.markdown()).map_err(|e| e.to_string())?;
            let info = serde_json::json!({
                "version": 2,
                "type": "net.daringfireball.markdown",
                "transient": false,
            });
            fs::write(
                path.join("info.json"),
                serde_json::to_string_pretty(&info).unwrap(),
            )
            .map_err(|e| e.to_string())?;
            fs::create_dir_all(path.join("assets")).map_err(|e| e.to_string())?;
            Ok(())
        }
    }
}

pub fn backup_store(store: &Store, path: &Path) -> Result<(), String> {
    export_backup(store, path, None)
}

pub fn backup_workspace(store: &Store, path: &Path, workspace: &model::Workspace) -> Result<(), String> {
    export_backup(store, path, Some(workspace))
}

fn export_backup(store: &Store, path: &Path, workspace: Option<&model::Workspace>) -> Result<(), String> {
    let mut notes = store.notes.clone();
    for note in &mut notes {
        if note.encrypted {
            note.clear_body();
        }
    }
    let mut backup = serde_json::json!({
        "version": 1,
        "notes": notes,
        "tag_icons": store.tag_icons,
        "deleted": store.deleted,
    });
    if let Some(workspace) = workspace {
        backup["workspace"] = serde_json::to_value(workspace).map_err(|error| error.to_string())?;
    }
    let json = serde_json::to_vec(&backup).map_err(|e| e.to_string())?;
    crate::backup::write_archive(path, &json, &model::data_dir()).map_err(|e| e.to_string())
}

#[derive(serde::Deserialize, serde::Serialize)]
struct BackupLibrary {
    version: u32,
    notes: Vec<Note>,
    deleted: Vec<model::DeletedNote>,
    tag_icons: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    workspace: Option<model::Workspace>,
}

fn unpack_library(path: &Path, stage: &Path) -> crate::backup::Result<BackupLibrary> {
    crate::backup::unpack(path, stage)?;
    let mut library: BackupLibrary = serde_json::from_slice(&fs::read(stage.join(crate::backup::LIBRARY))?)?;
    if library.version != 1 {
        return Err("Unsupported Boar Note library version.".into());
    }
    let mut note_ids = std::collections::HashSet::new();
    for note in &mut library.notes {
        if note.encrypted {
            if note.cipher.is_none() {
                return Err("A locked note is missing its encrypted contents.".into());
            }
            note.clear_body();
        }
        if !note_ids.insert(note.id.clone()) {
            return Err("The backup contains duplicate note identifiers.".into());
        }
    }
    let mut deletion_ids = std::collections::HashSet::new();
    for entry in &library.deleted {
        if !deletion_ids.insert(&entry.id) {
            return Err("The backup contains duplicate deletion identifiers.".into());
        }
    }
    Ok(library)
}

pub fn unpack_workspace(path: &Path, stage: &Path) -> crate::backup::Result<model::Workspace> {
    let mut library = unpack_library(path, stage)?;
    let mut workspace = library.workspace.take().ok_or("Choose a workspace backup ZIP.")?;
    workspace.name = workspace.name.trim().to_owned();
    if !model::valid_workspace_id(&workspace.id) || workspace.name.is_empty() {
        return Err("The backup has an invalid workspace identity.".into());
    }
    fs::write(stage.join(crate::backup::LIBRARY), serde_json::to_vec(&library)?)?;
    Ok(workspace)
}

pub fn restore_store(store: &Store, path: &Path) -> crate::backup::Result<Store> {
    let stage = tempfile::tempdir()?;
    let library = unpack_library(path, stage.path())?;
    if library.workspace.is_some() {
        return Err("Use Import Workspace in workspace settings for this backup.".into());
    }
    let notes = library.notes.into_iter().map(|note| (note.id.clone(), note)).collect();
    let deleted = library.deleted.into_iter().map(|entry| (entry.id.clone(), entry)).collect();
    let mut restored = store.clone();
    crate::sync::merge_backup(&mut restored, &notes, &deleted);
    for (tag, icon) in library.tag_icons {
        restored.tag_icons.entry(tag).or_insert(icon);
    }
    crate::backup::install_assets(stage.path(), &model::data_dir())?;
    Ok(restored)
}

#[derive(Serialize)]
struct BackupNote {
    title: String,
    body: String,
}

pub fn export_all_markdown(store: &Store, folder: &Path) -> Result<usize, String> {
    fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let mut count = 0;
    for note in &store.notes {
        if note.trashed {
            continue;
        }
        let title = sanitise_filename(&note.title());
        let mut path = folder.join(format!("{title}.md"));
        let mut n = 2;
        while path.exists() {
            path = folder.join(format!("{title} {n}.md"));
            n += 1;
        }
        fs::write(&path, note.markdown()).map_err(|e| e.to_string())?;
        count += 1;
    }
    Ok(count)
}

pub fn import_file(path: &Path) -> Result<Note, String> {
    let source = fs::read_to_string(path).map_err(|error| error.to_string())?;
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Imported note");
    let extension = path.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
    let mut note = Note::new();
    note.imported_html = matches!(extension.as_str(), "html" | "htm");
    note.body = if note.imported_html {
        note.html_filename = Some(stem.to_owned());
        source
    } else if source.starts_with('#') {
        source
    } else {
        format!("# {stem}\n\n{source}")
    };
    Ok(note)
}

fn sanitise_filename(name: &str) -> String {
    let mut s: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            _ => c,
        })
        .collect();
    s = s.trim().trim_matches('.').to_string();
    if s.is_empty() {
        "Untitled".to_string()
    } else {
        model::truncate_chars(&s, 80)
    }
}

pub fn note_html(note: &Note, accent: Option<&str>) -> String {
    let accent = accent.unwrap_or("#c04a4d");
    let body = md_to_html(note.markdown());
    let title = escape_html(&note.title());
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
<style>
:root {{ color-scheme: light dark; }}
body {{ max-width: 46rem; margin: 4rem auto; padding: 0 1.5rem; font: 17px/1.65 -apple-system, BlinkMacSystemFont, "Segoe UI", Helvetica, Arial, sans-serif; color: #3f3f3f; background: #fff; }}
h1, h2, h3, h4, h5, h6 {{ line-height: 1.25; margin: 2rem 0 .75rem; }}
h1 {{ font-size: 2.2rem; }} h2 {{ font-size: 1.65rem; }} h3 {{ font-size: 1.35rem; }}
a {{ color: {accent}; }}
blockquote {{ margin: 1.25rem 0; padding: .4rem 1rem; border-left: 3px solid {accent}; color: #666; }}
code {{ font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; background: #f3f5f7; padding: .1rem .3rem; border-radius: 4px; }}
pre {{ background: #f3f5f7; padding: 1rem; border-radius: 8px; overflow: auto; }}
pre code {{ background: none; padding: 0; }}
tag {{ color: {accent}; font-weight: 600; }}
mark {{ background: #d3ffa4; color: #1a3200; }}
table {{ border-collapse: collapse; width: 100%; margin: 1rem 0; }}
th, td {{ border: 1px solid #ddd; padding: .45rem .6rem; text-align: left; }}
hr {{ border: 0; border-top: 1px solid #ddd; margin: 2rem 0; }}
ul.task {{ list-style: none; padding-left: 1.2rem; }}
</style>
</head>
<body>
{body}
</body>
</html>
"#
    )
}

fn html_footnote_id(label: &str) -> String {
    use std::fmt::Write as _;
    let mut id = String::from("fn-");
    for byte in label.bytes() {
        let _ = write!(id, "{byte:02x}");
    }
    id
}

fn graphic_html(kind: crate::rich_content::Graphic, source: &str) -> Option<String> {
    let image = kind.data_uri(source)?;
    let display = kind != crate::rich_content::Graphic::InlineMath;
    let style = if display {
        "display:block;max-width:100%;margin:1em auto"
    } else {
        "max-width:100%;vertical-align:middle"
    };
    Some(format!(r#"<img src="{image}" alt="{}" style="{style}"/>"#, kind.alt()))
}

fn callout_html(text: &str, inline: fn(&str) -> String) -> Option<String> {
    let (kind, title, body) = markdown::callout(text)?;
    let [r, g, b] = kind.color();
    let mut html = format!(
        r#"<blockquote style="border-left:3px solid rgb({r},{g},{b});background:rgba({r},{g},{b},.09);padding:.6em 1em;color:inherit;font-style:normal"><strong>{} {}</strong>"#,
        kind.icon(), inline(title),
    );
    for line in body.lines() {
        html.push_str("<br/>");
        html.push_str(&inline(line));
    }
    html.push_str("</blockquote>\n");
    Some(html)
}

pub fn md_to_html(text: &str) -> String {
    let mut out = String::new();
    for block in markdown::blocks(text) {
        match block.kind {
            BlockKind::Heading(level, t) => {
                let l = level.clamp(1, 6);
                out.push_str(&format!("<h{l} id=\"{}\">{}</h{l}>\n",
                    escape_html(&markdown::heading_anchor(&t)), inline_html(&t)));
            }
            BlockKind::Paragraph(t) => {
                if let Some((id, body)) = markdown::footnote_definition(&t) {
                    out.push_str(&format!("<p id=\"{}\"><sup>{}</sup> {}</p>\n",
                        html_footnote_id(id), escape_html(id), inline_html(body)));
                } else {
                    out.push_str(&format!("<p>{}</p>\n", inline_html(&t)));
                }
            }
            BlockKind::Bullet { level, text } => {
                let indent = "  ".repeat(level);
                out.push_str(&format!("{indent}<li>{}</li>\n", inline_html(&text)));
            }
            BlockKind::Numbered {
                level,
                number,
                text,
            } => {
                let indent = "  ".repeat(level);
                out.push_str(&format!(
                    "{indent}<li value=\"{number}\">{}</li>\n",
                    inline_html(&text)
                ));
            }
            BlockKind::Todo { level, done, text } => {
                let indent = "  ".repeat(level);
                let check = if done { " checked" } else { "" };
                out.push_str(&format!(
                    "{indent}<li class=\"task\"><input type=\"checkbox\" disabled{check}> {}</li>\n",
                    inline_html(&text)
                ));
            }
            BlockKind::Quote(t) => {
                out.push_str(&callout_html(&t, inline_html).unwrap_or_else(|| {
                    format!("<blockquote>{}</blockquote>\n", inline_html(&t.replace('\n', " ")))
                }));
            }
            BlockKind::Code { lang, text } => {
                if let Some(rendered) = crate::rich_content::Graphic::from_language(&lang)
                    .and_then(|kind| graphic_html(kind, &text))
                {
                    out.push_str(&rendered);
                    continue;
                }
                let cls = if lang.is_empty() {
                    String::new()
                } else {
                    format!(" class=\"language-{}\"", escape_html(&lang))
                };
                out.push_str(&format!(
                    "<pre><code{cls}>{}</code></pre>\n",
                    escape_html(&text)
                ));
            }
            BlockKind::Separator => out.push_str("<hr>\n"),
            BlockKind::Table(rows, _) => {
                out.push_str("<table>\n");
                for (i, row) in rows.iter().enumerate() {
                    out.push_str("<tr>");
                    for cell in row {
                        let tag = if i == 0 { "th" } else { "td" };
                        out.push_str(&format!("<{tag}>{}</{tag}>", inline_html(cell)));
                    }
                    out.push_str("</tr>\n");
                }
                out.push_str("</table>\n");
            }
            BlockKind::Image { alt, src } => {
                out.push_str(&format!(
                    "<p><img src=\"{}\" alt=\"{}\"></p>\n",
                    escape_html(&src),
                    escape_html(&alt)
                ));
            }
            BlockKind::Empty => out.push('\n'),
        }
    }
    out
}

fn inline_html(text: &str) -> String {
    let tokens = markdown::parse_inline(text, false);
    let mut out = String::new();
    for t in tokens {
        if t.style.footnote {
            out.push_str(&format!("<sup><a href=\"#{}\">{}</a></sup>",
                html_footnote_id(&t.text), escape_html(&t.text)));
            continue;
        }
        if t.style.math {
            if let Some(image) = graphic_html(crate::rich_content::Graphic::InlineMath, &t.text) {
                out.push_str(&image);
            } else {
                out.push_str(&format!("${}$", escape_html(&t.text)));
            }
            continue;
        }
        let mut s = escape_html(&t.text).replace('\n', "<br/>");
        if t.style.code {
            s = format!("<code>{s}</code>");
        }
        if t.style.bold {
            s = format!("<strong>{s}</strong>");
        }
        if t.style.italic {
            s = format!("<em>{s}</em>");
        }
        if t.style.underline {
            s = format!("<u>{s}</u>");
        }
        if t.style.strike {
            s = format!("<s>{s}</s>");
        }
        s = html_highlight(s, t.style.highlight);
        if t.style.tag {
            s = format!("<tag>{s}</tag>");
        }
        if t.style.link {
            let href = t.url.as_deref().unwrap_or(&t.text);
            s = format!("<a href=\"{}\">{s}</a>", escape_html(href));
        }
        out.push_str(&s);
    }
    out
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn html_highlight(text: String, highlight: Option<markdown::HighlightColor>) -> String {
    match highlight {
        Some(color) => match color.rgb(false) {
            Some([r, g, b]) => format!("<mark style=\"background-color:#{r:02x}{g:02x}{b:02x};color:#111\">{text}</mark>"),
            None => format!("<mark>{text}</mark>"),
        },
        None => text,
    }
}

/// RTF export, the format the original wires through
/// `-[SFNotesExportViewController exportNotesToRTF:]` (0x10004ccbc) into its
/// bundled `MDRTFExporter`. Boar Note writes the RTF itself: headings sized by level,
/// hanging-indent lists, italic quotes, monospaced code and the inline styles.
pub fn note_rtf(note: &Note) -> String {
    let title = escape_rtf(&note.title());
    let mut out = String::new();
    out.push_str("{\\rtf1\\ansi\\deff0\n");
    out.push_str("{\\fonttbl{\\f0\\fswiss Helvetica;}{\\f1\\fmodern Courier New;}}\n");
    // cf1 is the Red Graphite accent #DD4C4F, cf2 the highlight green #D3FFA4.
    out.push_str("{\\colortbl;\\red221\\green76\\blue79;\\red211\\green255\\blue164;");
    for [r, g, b] in markdown::HighlightColor::ALL.iter().filter_map(|color| color.rgb(false)) {
        out.push_str(&format!("\\red{r}\\green{g}\\blue{b};"));
    }
    out.push_str("}\n");
    out.push_str(&format!("\\pard\\sa200\\b\\fs40 {title}\\b0\\fs22\\par\n"));
    out.push_str(&md_to_rtf(note.markdown()));
    out.push('}');
    out
}

pub fn md_to_rtf(text: &str) -> String {
    let mut out = String::new();
    for block in markdown::blocks(text) {
        match block.kind {
            BlockKind::Heading(level, t) => {
                // Font sizes in half-points: h1 20pt down to h6 11pt.
                let fs = match level.clamp(1, 6) {
                    1 => 40,
                    2 => 34,
                    3 => 29,
                    4 => 26,
                    5 => 24,
                    _ => 22,
                };
                out.push_str(&format!(
                    "\\pard\\sb240\\sa160\\b\\fs{fs} {}\\b0\\fs22\\par\n",
                    inline_rtf(&t)
                ));
            }
            BlockKind::Paragraph(t) => {
                out.push_str(&format!("\\pard\\sa120 {}\\par\n", inline_rtf(&t)));
            }
            BlockKind::Bullet { level, text } => {
                let li = 720 + level * 360;
                out.push_str(&format!(
                    "\\pard\\li{li}\\fi-360\\sa60 \\u8226 ?\\tab {}\\par\n",
                    inline_rtf(&text)
                ));
            }
            BlockKind::Numbered {
                level,
                number,
                text,
            } => {
                let li = 720 + level * 360;
                out.push_str(&format!(
                    "\\pard\\li{li}\\fi-360\\sa60 {}.\\tab {}\\par\n",
                    number,
                    inline_rtf(&text)
                ));
            }
            BlockKind::Todo { level, done, text } => {
                let li = 720 + level * 360;
                let mark = if done { "[x]" } else { "[ ]" };
                out.push_str(&format!(
                    "\\pard\\li{li}\\fi-360\\sa60 {mark}\\tab {}\\par\n",
                    inline_rtf(&text)
                ));
            }
            BlockKind::Quote(t) => {
                out.push_str(&format!(
                    "\\pard\\li720\\sa120\\i {}\\i0\\par\n",
                    inline_rtf(&t.replace('\n', " "))
                ));
            }
            BlockKind::Code { lang: _, text } => {
                let mut body = String::new();
                for (i, line) in text.lines().enumerate() {
                    if i > 0 {
                        body.push_str("\\line ");
                    }
                    body.push_str(&escape_rtf(line));
                }
                if body.is_empty() {
                    body.push(' ');
                }
                out.push_str(&format!("\\pard\\li360\\sa120\\f1\\fs20 {body}\\f0\\fs22\\par\n"));
            }
            BlockKind::Separator => out.push_str("\\pard\\brdrb\\brdrs\\brdrw10\\brsp20\\sa200\\par\n"),
            BlockKind::Table(rows, _) => {
                for (i, row) in rows.iter().enumerate() {
                    let mut line = String::from("\\pard\\fs20 ");
                    for (j, cell) in row.iter().enumerate() {
                        if j > 0 {
                            line.push_str("\\tab ");
                        }
                        let cell_text = inline_rtf(cell);
                        if i == 0 {
                            line.push_str(&format!("\\b {cell_text}\\b0 "));
                        } else {
                            line.push_str(&cell_text);
                            line.push(' ');
                        }
                    }
                    line.push_str("\\fs22\\par\n");
                    out.push_str(&line);
                }
            }
            BlockKind::Image { alt, src } => {
                out.push_str(&format!(
                    "\\pard\\sa120\\i [{}] ({})\\i0\\par\n",
                    escape_rtf(&alt),
                    escape_rtf(&src)
                ));
            }
            BlockKind::Empty => {}
        }
    }
    out
}

fn inline_rtf(text: &str) -> String {
    let tokens = markdown::parse_inline(text, false);
    let mut out = String::new();
    for t in tokens {
        let mut s = escape_rtf(&t.text);
        if let Some(color) = t.style.highlight {
            let index = 2 + markdown::HighlightColor::ALL.iter().position(|&entry| entry == color).unwrap_or(0);
            s = format!("\\highlight{index} {s}\\highlight0 ");
        }
        if t.style.strike {
            s = format!("\\strike {s}\\strike0 ");
        }
        if t.style.underline {
            s = format!("\\ul {s}\\ulnone ");
        }
        if t.style.code {
            s = format!("\\f1\\fs20 {s}\\f0\\fs22 ");
        }
        if t.style.italic {
            s = format!("\\i {s}\\i0 ");
        }
        if t.style.bold {
            s = format!("\\b {s}\\b0 ");
        }
        if t.style.tag {
            s = format!("\\cf1 {s}\\cf0 ");
        }
        if t.style.link {
            let href = t.url.clone().unwrap_or_else(|| t.text.clone());
            if href != t.text {
                s = format!("\\cf1\\ul {s}\\cf0\\ulnone  ({})", escape_rtf(&href));
            } else {
                s = format!("\\cf1\\ul {s}\\cf0\\ulnone ");
            }
        }
        out.push_str(&s);
    }
    if out.is_empty() {
        out.push(' ');
    }
    out
}

fn escape_rtf(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            '\n' => out.push_str("\\line "),
            '\t' => out.push_str("\\tab "),
            _ if (c as u32) < 128 => out.push(c),
            _ => {
                // RTF \uN? takes a signed 16-bit code unit.
                let n = c as u32;
                let signed: i32 = if n > 32767 { n as i32 - 65536 } else { n as i32 };
                out.push_str(&format!("\\u{signed} ?"));
            }
        }
    }
    if out.is_empty() {
        out.push(' ');
    }
    out
}

/// DOCX export, the format the original wires through
/// `-[SFNotesExportViewController exportNotesToDOCX:]` (0x10004cc7c) into its
/// bundled `MDDocxExporter`. Boar Note writes the WordprocessingML itself: real
/// Heading 1-6 styles, numbered and bulleted lists from a numbering part,
/// checkbox tasks, indented quotes, shaded code, bordered tables and live
/// hyperlinks through a relationships part.
pub fn note_docx(note: &Note) -> Vec<u8> {
    let mut links = DocxLinks::default();
    let body = md_to_docx(note.markdown(), &mut links);

    let doc_rels = if links.map.is_empty() {
        String::new()
    } else {
        let rels: String = links
            .map
            .iter()
            .enumerate()
            .map(|(i, (url, _))| {
                format!(
                    "<Relationship Id=\"rIdLink{i}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink\" Target=\"{}\" TargetMode=\"External\"/>",
                    xml_escape(url)
                )
            })
            .collect();
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{rels}</Relationships>"
        )
    };

    let document = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
<w:body>{body}\
<w:sectPr><w:pgSz w:w=\"11906\" w:h=\"16838\"/><w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\"/></w:sectPr>\
</w:body></w:document>"
    );

    let styles = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>
<w:styles xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\
<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii=\"Calibri\" w:hAnsi=\"Calibri\"/><w:sz w:val=\"22\"/><w:szCs w:val=\"22\"/></w:rPr></w:rPrDefault>\
<w:pPrDefault><w:pPr><w:spacing w:after=\"120\"/></w:pPr></w:pPrDefault></w:docDefaults>\
<w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/></w:style>\
<w:style w:type=\"paragraph\" w:styleId=\"Heading1\"><w:name w:val=\"heading 1\"/><w:basedOn w:val=\"Normal\"/><w:pPr><w:keepNext/><w:outlineLvl w:val=\"0\"/></w:pPr><w:rPr><w:b/><w:sz w:val=\"40\"/><w:szCs w:val=\"40\"/></w:rPr></w:style>\
<w:style w:type=\"paragraph\" w:styleId=\"Heading2\"><w:name w:val=\"heading 2\"/><w:basedOn w:val=\"Normal\"/><w:pPr><w:keepNext/><w:outlineLvl w:val=\"1\"/></w:pPr><w:rPr><w:b/><w:sz w:val=\"34\"/><w:szCs w:val=\"34\"/></w:rPr></w:style>\
<w:style w:type=\"paragraph\" w:styleId=\"Heading3\"><w:name w:val=\"heading 3\"/><w:basedOn w:val=\"Normal\"/><w:pPr><w:keepNext/><w:outlineLvl w:val=\"2\"/></w:pPr><w:rPr><w:b/><w:sz w:val=\"29\"/><w:szCs w:val=\"29\"/></w:rPr></w:style>\
<w:style w:type=\"paragraph\" w:styleId=\"Heading4\"><w:name w:val=\"heading 4\"/><w:basedOn w:val=\"Normal\"/><w:pPr><w:keepNext/><w:outlineLvl w:val=\"3\"/></w:pPr><w:rPr><w:b/><w:sz w:val=\"26\"/><w:szCs w:val=\"26\"/></w:rPr></w:style>\
<w:style w:type=\"paragraph\" w:styleId=\"Heading5\"><w:name w:val=\"heading 5\"/><w:basedOn w:val=\"Normal\"/><w:pPr><w:keepNext/><w:outlineLvl w:val=\"4\"/></w:pPr><w:rPr><w:b/><w:sz w:val=\"24\"/><w:szCs w:val=\"24\"/></w:rPr></w:style>\
<w:style w:type=\"paragraph\" w:styleId=\"Heading6\"><w:name w:val=\"heading 6\"/><w:basedOn w:val=\"Normal\"/><w:pPr><w:keepNext/><w:outlineLvl w:val=\"5\"/></w:pPr><w:rPr><w:b/><w:sz w:val=\"22\"/><w:szCs w:val=\"22\"/></w:rPr></w:style>\
</w:styles>";

    // Bullets are numId 1, decimal lists numId 2; four nesting levels each.
    let numbering = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>
<w:numbering xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\
<w:abstractNum w:abstractNumId=\"0\">\
<w:lvl w:ilvl=\"0\"><w:start w:val=\"1\"/><w:numFmt w:val=\"bullet\"/><w:lvlText w:val=\"•\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"720\" w:hanging=\"360\"/></w:pPr></w:lvl>\
<w:lvl w:ilvl=\"1\"><w:start w:val=\"1\"/><w:numFmt w:val=\"bullet\"/><w:lvlText w:val=\"◦\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"1080\" w:hanging=\"360\"/></w:pPr></w:lvl>\
<w:lvl w:ilvl=\"2\"><w:start w:val=\"1\"/><w:numFmt w:val=\"bullet\"/><w:lvlText w:val=\"▪\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"1440\" w:hanging=\"360\"/></w:pPr></w:lvl>\
<w:lvl w:ilvl=\"3\"><w:start w:val=\"1\"/><w:numFmt w:val=\"bullet\"/><w:lvlText w:val=\"▪\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"1800\" w:hanging=\"360\"/></w:pPr></w:lvl>\
</w:abstractNum>\
<w:abstractNum w:abstractNumId=\"1\">\
<w:lvl w:ilvl=\"0\"><w:start w:val=\"1\"/><w:numFmt w:val=\"decimal\"/><w:lvlText w:val=\"%1.\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"720\" w:hanging=\"360\"/></w:pPr></w:lvl>\
<w:lvl w:ilvl=\"1\"><w:start w:val=\"1\"/><w:numFmt w:val=\"lowerLetter\"/><w:lvlText w:val=\"%2.\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"1080\" w:hanging=\"360\"/></w:pPr></w:lvl>\
<w:lvl w:ilvl=\"2\"><w:start w:val=\"1\"/><w:numFmt w:val=\"lowerRoman\"/><w:lvlText w:val=\"%3.\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"1440\" w:hanging=\"360\"/></w:pPr></w:lvl>\
<w:lvl w:ilvl=\"3\"><w:start w:val=\"1\"/><w:numFmt w:val=\"lowerLetter\"/><w:lvlText w:val=\"%4.\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"1800\" w:hanging=\"360\"/></w:pPr></w:lvl>\
</w:abstractNum>\
<w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num>\
<w:num w:numId=\"2\"><w:abstractNumId w:val=\"1\"/></w:num>\
</w:numbering>";

    let core = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\
<dc:title>{}</dc:title><cp:lastModifiedBy>Boar Note</cp:lastModifiedBy></cp:coreProperties>",
        xml_escape(&note.title())
    );
    let app = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/extended-properties\"><Application>Boar Note</Application></Properties>";

    let content_types = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>
<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
<Default Extension=\"xml\" ContentType=\"application/xml\"/>\
<Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>\
<Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/>\
<Override PartName=\"/word/numbering.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml\"/>\
<Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>\
<Override PartName=\"/docProps/app.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.extended-properties+xml\"/>\
</Types>";

    let root_rels = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rIdDoc\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/>\
<Relationship Id=\"rIdCore\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/>\
<Relationship Id=\"rIdApp\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties\" Target=\"docProps/app.xml\"/>\
</Relationships>";

    let mut zip = crate::zip::ZipWriter::new();
    zip.add("[Content_Types].xml", content_types.as_bytes());
    zip.add("_rels/.rels", root_rels.as_bytes());
    zip.add("docProps/core.xml", core.as_bytes());
    zip.add("docProps/app.xml", app.as_bytes());
    zip.add("word/document.xml", document.as_bytes());
    zip.add("word/styles.xml", styles.as_bytes());
    zip.add("word/numbering.xml", numbering.as_bytes());
    if !doc_rels.is_empty() {
        zip.add("word/_rels/document.xml.rels", doc_rels.as_bytes());
    }
    zip.finish()
}

#[derive(Default)]
struct DocxLinks {
    /// (url, rId) pairs, deduplicated so one target is one relationship.
    map: Vec<(String, String)>,
}

impl DocxLinks {
    fn id_for(&mut self, url: &str) -> String {
        if let Some((_, id)) = self.map.iter().find(|(u, _)| u == url) {
            return id.clone();
        }
        let id = format!("rIdLink{}", self.map.len());
        self.map.push((url.to_string(), id.clone()));
        id
    }
}

fn md_to_docx(text: &str, links: &mut DocxLinks) -> String {
    let mut out = String::new();
    for block in markdown::blocks(text) {
        match block.kind {
            BlockKind::Heading(level, t) => {
                let lv = level.clamp(1, 6);
                out.push_str(&format!(
                    "<w:p><w:pPr><w:pStyle w:val=\"Heading{lv}\"/></w:pPr>{}</w:p>",
                    docx_runs(&t, links, false)
                ));
            }
            BlockKind::Paragraph(t) => {
                out.push_str(&format!(
                    "<w:p><w:pPr><w:spacing w:after=\"160\"/></w:pPr>{}</w:p>",
                    docx_runs(&t, links, false)
                ));
            }
            BlockKind::Bullet { level, text } => {
                out.push_str(&format!(
                    "<w:p><w:pPr><w:numPr><w:ilvl w:val=\"{}\"/><w:numId w:val=\"1\"/></w:numPr></w:pPr>{}</w:p>",
                    level.min(3),
                    docx_runs(&text, links, false)
                ));
            }
            BlockKind::Numbered { level, number: _, text } => {
                // Level + the ordered numbering definition; the counter
                // starts at 1, as in every note-level list.
                out.push_str(&format!(
                    "<w:p><w:pPr><w:numPr><w:ilvl w:val=\"{}\"/><w:numId w:val=\"2\"/></w:numPr></w:pPr>{}</w:p>",
                    level.min(3),
                    docx_runs(&text, links, false)
                ));
            }
            BlockKind::Todo { level, done, text } => {
                let box_char = if done { "\u{2611}" } else { "\u{2610}" };
                out.push_str(&format!(
                    "<w:p><w:pPr><w:numPr><w:ilvl w:val=\"{}\"/><w:numId w:val=\"1\"/></w:numPr></w:pPr><w:r><w:t xml:space=\"preserve\">{box_char} </w:t></w:r>{}</w:p>",
                    level.min(3),
                    docx_runs(&text, links, false)
                ));
            }
            BlockKind::Quote(t) => {
                out.push_str(&format!(
                    "<w:p><w:pPr><w:ind w:left=\"720\"/><w:spacing w:after=\"160\"/></w:pPr>{}</w:p>",
                    docx_runs(&t.replace('\n', " "), links, true)
                ));
            }
            BlockKind::Code { lang: _, text } => {
                let lines: Vec<&str> = if text.is_empty() {
                    vec![""]
                } else {
                    text.lines().collect()
                };
                for line in lines {
                    let run = if line.is_empty() {
                        String::new()
                    } else {
                        format!(
                            "<w:r><w:rPr><w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\"/><w:sz w:val=\"20\"/></w:rPr><w:t xml:space=\"preserve\">{}</w:t></w:r>",
                            xml_escape(line)
                        )
                    };
                    out.push_str(&format!(
                        "<w:p><w:pPr><w:shd w:val=\"clear\" w:fill=\"F3F5F7\"/><w:spacing w:after=\"0\"/></w:pPr>{run}</w:p>"
                    ));
                }
                out.push_str("<w:p><w:pPr><w:spacing w:after=\"120\"/></w:pPr></w:p>");
            }
            BlockKind::Separator => {
                out.push_str(
                    "<w:p><w:pPr><w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"4\" w:color=\"DDDDDD\"/></w:pBdr></w:pPr></w:p>",
                );
            }
            BlockKind::Table(rows, _) => {
                let cols = rows.iter().map(|r| r.len()).max().unwrap_or(1).max(1);
                let colw = 9000 / cols as i64;
                let mut grid = String::new();
                for _ in 0..cols {
                    grid.push_str(&format!("<w:gridCol w:w=\"{colw}\"/>"));
                }
                out.push_str(&format!(
                    "<w:tbl><w:tblPr><w:tblW w:w=\"5000\" w:type=\"pct\"/><w:tblBorders>\
<w:top w:val=\"single\" w:sz=\"4\" w:color=\"DDDDDD\"/><w:left w:val=\"single\" w:sz=\"4\" w:color=\"DDDDDD\"/>\
<w:bottom w:val=\"single\" w:sz=\"4\" w:color=\"DDDDDD\"/><w:right w:val=\"single\" w:sz=\"4\" w:color=\"DDDDDD\"/>\
<w:insideH w:val=\"single\" w:sz=\"4\" w:color=\"DDDDDD\"/><w:insideV w:val=\"single\" w:sz=\"4\" w:color=\"DDDDDD\"/>\
</w:tblBorders></w:tblPr><w:tblGrid>{grid}</w:tblGrid>"
                ));
                for (i, row) in rows.iter().enumerate() {
                    out.push_str("<w:tr>");
                    for cell in row.iter() {
                        let content = docx_runs(cell, links, false);
                        let bold = if i == 0 {
                            "<w:rPr><w:b/></w:rPr>"
                        } else {
                            ""
                        };
                        out.push_str(&format!(
                            "<w:tc><w:tcPr><w:tcW w:w=\"0\" w:type=\"auto\"/></w:tcPr><w:p><w:pPr><w:spacing w:after=\"40\"/>{bold}</w:pPr>{content}</w:p></w:tc>"
                        ));
                    }
                    out.push_str("</w:tr>");
                }
                out.push_str("</w:tbl><w:p/>");
            }
            BlockKind::Image { alt, src } => {
                out.push_str(&format!(
                    "<w:p><w:pPr><w:ind w:left=\"720\"/></w:pPr><w:r><w:rPr><w:i/></w:rPr><w:t xml:space=\"preserve\">[{}] ({})</w:t></w:r></w:p>",
                    xml_escape(&alt),
                    xml_escape(&src)
                ));
            }
            BlockKind::Empty => {}
        }
    }
    out
}

/// One paragraph's worth of runs. `quote_italics` renders the whole run
/// italic, the way the other exporters treat quotations.
fn docx_runs(text: &str, links: &mut DocxLinks, quote_italics: bool) -> String {
    let tokens = markdown::parse_inline(text, false);
    let mut out = String::new();
    for t in tokens {
        let escaped = xml_escape(&t.text)
            .replace('\n', "</w:t><w:br/><w:t xml:space=\"preserve\">");
        let s = &t.style;
        if s.link {
            let href = t.url.clone().unwrap_or_else(|| t.text.clone());
            let id = links.id_for(&href);
            out.push_str(&format!(
                "<w:hyperlink r:id=\"{id}\"><w:r><w:rPr><w:color w:val=\"DD4C4F\"/><w:u w:val=\"single\"/></w:rPr><w:t xml:space=\"preserve\">{escaped}</w:t></w:r></w:hyperlink>"
            ));
            continue;
        }
        let mut rpr = String::new();
        if s.code {
            rpr.push_str("<w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\"/>");
        }
        if s.bold {
            rpr.push_str("<w:b/>");
        }
        if s.italic || quote_italics {
            rpr.push_str("<w:i/>");
        }
        if s.strike {
            rpr.push_str("<w:strike/>");
        }
        if s.tag {
            rpr.push_str("<w:color w:val=\"DD4C4F\"/>");
        }
        if s.code {
            rpr.push_str("<w:sz w:val=\"20\"/>");
        }
        if let Some(color) = s.highlight {
            if let Some([r, g, b]) = color.rgb(false) {
                rpr.push_str(&format!("<w:shd w:val=\"clear\" w:fill=\"{r:02X}{g:02X}{b:02X}\"/>"));
            } else {
                rpr.push_str("<w:highlight w:val=\"lightGreen\"/>");
            }
        }
        if s.underline {
            rpr.push_str("<w:u w:val=\"single\"/>");
        }
        let rpr = if rpr.is_empty() {
            String::new()
        } else {
            format!("<w:rPr>{rpr}</w:rPr>")
        };
        out.push_str(&format!(
            "<w:r>{rpr}<w:t xml:space=\"preserve\">{escaped}</w:t></w:r>"
        ));
    }
    out
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

/// ePub export, the format the original wires through
/// `-[SFNotesExportViewController exportNotesToePub:]` (0x10004cd58). Boar Note
/// builds an EPUB 3 by hand: `mimetype` first and stored, a container, a
/// package with the note as a single chapter, a navigation document and a
/// reading style sheet — no book-writing library involved.
pub fn note_epub(note: &Note) -> Vec<u8> {
    use rand::RngCore;
    let mut bytes = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut bytes);
    bytes[6] = (bytes[6] & 0x0f) | 0x40; // version 4
    bytes[8] = (bytes[8] & 0x3f) | 0x80; // variant
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    let uuid = format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    );
    let title = xml_escape(&note.title());
    let modified = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let body = md_to_xhtml(note.markdown());

    let chapter = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html>\n\
<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" lang=\"en\">\
<head><title>{title}</title><link rel=\"stylesheet\" type=\"text/css\" href=\"style.css\"/></head>\
<body>{body}</body></html>"
    );

    let nav = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html>\n\
<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" lang=\"en\">\
<head><title>Contents</title><link rel=\"stylesheet\" type=\"text/css\" href=\"style.css\"/></head>\
<body><nav epub:type=\"toc\"><h1>Contents</h1><ol><li><a href=\"chapter.xhtml\">{title}</a></li></ol></nav></body></html>"
    );

    let opf = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"bookid\" xml:lang=\"en\">\
<metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\
<dc:identifier id=\"bookid\">urn:uuid:{uuid}</dc:identifier>\
<dc:title>{title}</dc:title>\
<dc:language>en</dc:language>\
<dc:creator>Boar Note</dc:creator>\
<meta property=\"dcterms:modified\">{modified}</meta>\
</metadata>\
<manifest>\
<item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\
<item id=\"ch1\" href=\"chapter.xhtml\" media-type=\"application/xhtml+xml\"/>\
<item id=\"css\" href=\"style.css\" media-type=\"text/css\"/>\
</manifest>\
<spine><itemref idref=\"ch1\"/></spine>\
</package>"
    );

    let css = "\
body { max-width: 42em; margin: 1em auto; padding: 0 1em; line-height: 1.6; color: #222; }
h1, h2, h3, h4, h5, h6 { line-height: 1.25; margin: 1.6em 0 .6em; }
h1 { font-size: 1.9em; } h2 { font-size: 1.5em; } h3 { font-size: 1.25em; }
blockquote { margin: 1em 0; padding: .2em 1em; border-left: 3px solid #DD4C4F; color: #555; font-style: italic; }
code { font-family: monospace; background: #f3f5f7; padding: 0 .3em; border-radius: 4px; }
pre { background: #f3f5f7; padding: .8em; border-radius: 8px; overflow: auto; }
pre code { background: none; padding: 0; }
span.tag { color: #DD4C4F; font-weight: 600; }
span.check { font-weight: 700; margin-right: .35em; }
ul.tasks { list-style: none; padding-left: 1.2em; }
hr { border: 0; border-top: 1px solid #ddd; margin: 1.6em 0; }
table { border-collapse: collapse; width: 100%; margin: 1em 0; }
th, td { border: 1px solid #ddd; padding: .35em .5em; text-align: left; }
p.caption { color: #777; font-style: italic; }";

    let container = "\
<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
<container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\">\
<rootfiles><rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/></rootfiles></container>";

    let mut zip = crate::zip::ZipWriter::new();
    zip.add("mimetype", b"application/epub+zip");
    zip.add("META-INF/container.xml", container.as_bytes());
    zip.add("OEBPS/content.opf", opf.as_bytes());
    zip.add("OEBPS/nav.xhtml", nav.as_bytes());
    zip.add("OEBPS/chapter.xhtml", chapter.as_bytes());
    zip.add("OEBPS/style.css", css.as_bytes());
    zip.finish()
}

/// The note body as a single well-formed XHTML chapter. Lists are grouped
/// into real `ul`/`ol` elements (level becomes a left margin), void elements
/// are closed, and remote pictures stay pictures while local paths become
/// an italic caption.
pub fn md_to_xhtml(text: &str) -> String {
    let mut out = String::new();
    // (tag, class) of the currently open list, None outside lists.
    let mut open: Option<(&'static str, Option<&'static str>)> = None;
    let mut close_list = |out: &mut String, open: &mut Option<(&'static str, Option<&'static str>)>| {
        if let Some((tag, _)) = open.take() {
            out.push_str(&format!("</{tag}>\n"));
        }
    };
    for block in markdown::blocks(text) {
        let entry = match &block.kind {
            BlockKind::Bullet { .. } => Some(("ul", None)),
            BlockKind::Numbered { .. } => Some(("ol", None)),
            BlockKind::Todo { .. } => Some(("ul", Some("tasks"))),
            _ => None,
        };
        match (&block.kind, entry) {
            (BlockKind::Bullet { level, text }, Some((tag, class))) => {
                if open.is_none() {
                    open = Some((tag, class));
                    push_open_list(&mut out, tag, class);
                }
                out.push_str(&format!(
                    "<li style=\"margin-left:{}pt\">{}</li>\n",
                    level * 18,
                    inline_xhtml(text)
                ));
            }
            (
                BlockKind::Numbered {
                    level,
                    number,
                    text,
                },
                Some((tag, class)),
            ) => {
                if open.is_none() {
                    open = Some((tag, class));
                    push_open_list(&mut out, tag, class);
                }
                out.push_str(&format!(
                    "<li value=\"{number}\" style=\"margin-left:{}pt\">{}</li>\n",
                    level * 18,
                    inline_xhtml(text)
                ));
            }
            (BlockKind::Todo { level, done, text }, Some((tag, class))) => {
                if open.is_none() {
                    open = Some((tag, class));
                    push_open_list(&mut out, tag, class);
                }
                let check = if *done { "\u{2611}" } else { "\u{2610}" };
                out.push_str(&format!(
                    "<li style=\"margin-left:{}pt\"><span class=\"check\">{check}</span>{}</li>\n",
                    level * 18,
                    inline_xhtml(text)
                ));
            }
            (kind, None) => {
                close_list(&mut out, &mut open);
                match kind {
                    BlockKind::Heading(level, t) => {
                        let l = (*level).clamp(1, 6);
                        out.push_str(&format!("<h{l}>{}</h{l}>\n", inline_xhtml(&t)));
                    }
                    BlockKind::Paragraph(t) => {
                        if let Some((id, body)) = markdown::footnote_definition(&t) {
                            out.push_str(&format!("<p id=\"{}\"><sup>{}</sup> {}</p>\n",
                                html_footnote_id(id), escape_html(id), inline_xhtml(body)));
                        } else {
                            out.push_str(&format!("<p>{}</p>\n", inline_xhtml(&t)));
                        }
                    }
                    BlockKind::Quote(t) => {
                        out.push_str(&callout_html(&t, inline_xhtml).unwrap_or_else(|| {
                            format!("<blockquote>{}</blockquote>\n", inline_xhtml(&t.replace('\n', " ")))
                        }));
                    }
                    BlockKind::Code { lang: _, text } => {
                        out.push_str(&format!(
                            "<pre><code>{}</code></pre>\n",
                            escape_html(&text)
                        ));
                    }
                    BlockKind::Separator => out.push_str("<hr/>\n"),
                    BlockKind::Table(rows, _) => {
                        out.push_str("<table>\n");
                        for (i, row) in rows.iter().enumerate() {
                            out.push_str("<tr>");
                            for cell in row.iter() {
                                let tag = if i == 0 { "th" } else { "td" };
                                out.push_str(&format!(
                                    "<{tag}>{}</{tag}>",
                                    inline_xhtml(cell)
                                ));
                            }
                            out.push_str("</tr>\n");
                        }
                        out.push_str("</table>\n");
                    }
                    BlockKind::Image { alt, src } => {
                        let remote = src.starts_with("http://")
                            || src.starts_with("https://")
                            || src.starts_with("data:");
                        if remote {
                            out.push_str(&format!(
                                "<p><img src=\"{}\" alt=\"{}\"/></p>\n",
                                escape_html(src),
                                escape_html(&alt)
                            ));
                        } else {
                            out.push_str(&format!(
                                "<p class=\"caption\">[{}]</p>\n",
                                escape_html(&alt)
                            ));
                        }
                    }
                    BlockKind::Bullet { .. }
                    | BlockKind::Numbered { .. }
                    | BlockKind::Todo { .. }
                    | BlockKind::Empty => {}
                }
            }
            _ => unreachable!("list kinds are handled above"),
        }
    }
    close_list(&mut out, &mut open);
    out
}

fn push_open_list(out: &mut String, tag: &'static str, class: Option<&'static str>) {
    match class {
        Some(c) => out.push_str(&format!("<{tag} class=\"{c}\">\n")),
        None => out.push_str(&format!("<{tag}>\n")),
    }
}

fn inline_xhtml(text: &str) -> String {
    let tokens = markdown::parse_inline(text, false);
    let mut out = String::new();
    for t in tokens {
        if t.style.footnote {
            out.push_str(&format!("<sup><a href=\"#{}\">{}</a></sup>",
                html_footnote_id(&t.text), escape_html(&t.text)));
            continue;
        }
        if t.style.math {
            if let Some(image) = graphic_html(crate::rich_content::Graphic::InlineMath, &t.text) {
                out.push_str(&image);
            } else {
                out.push_str(&format!("${}$", escape_html(&t.text)));
            }
            continue;
        }
        let mut s = escape_html(&t.text).replace('\n', "<br/>");
        if t.style.code {
            s = format!("<code>{s}</code>");
        }
        if t.style.bold {
            s = format!("<strong>{s}</strong>");
        }
        if t.style.italic {
            s = format!("<em>{s}</em>");
        }
        if t.style.underline {
            s = format!("<u>{s}</u>");
        }
        if t.style.strike {
            s = format!("<del>{s}</del>");
        }
        s = html_highlight(s, t.style.highlight);
        if t.style.tag {
            s = format!("<span class=\"tag\">{s}</span>");
        }
        if t.style.link {
            let href = t.url.as_deref().unwrap_or(&t.text);
            s = format!("<a href=\"{}\">{s}</a>", escape_html(href));
        }
        out.push_str(&s);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_exports_callouts_footnotes_math_and_diagrams_offline() {
        let source = concat!(
            "> [!CAUTION] Sharp edges\n> **Be careful.**\n\n",
            "Footnote[^x] and $x^2$.\n\n",
            "[^x]: More detail.\n\n$$\nx^2\n$$\n\n",
            "```mermaid\nflowchart LR\n  A --> B\n```"
        );
        let html = md_to_html(source);
        assert!(html.contains("Sharp edges</strong><br/><strong>Be careful.</strong>"));
        assert!(html.contains("<sup><a href=\"#fn-78\">x</a></sup>"));
        assert!(html.contains("id=\"fn-78\""));
        assert_eq!(html.matches("data:image/png;base64,").count(), 3);
        assert!(html.contains("alt=\"Mermaid diagram\""));
        assert!(!html.contains("<script"));
    }

    #[test]
    fn docx_export_is_a_word_package_with_styles_and_lists() {
        let mut note = Note::new();
        note.body = "# Title\n\n**bold** and *italic* words\n\n- one\n- two\n\n1. first\n\n- [x] done\n\n[link](https://example.com)\n".into();
        let bytes = note_docx(&note);
        assert_eq!(&bytes[0..4], &0x0403_4b50u32.to_le_bytes());
        let all = String::from_utf8_lossy(&bytes).to_string();
        assert!(all.contains("[Content_Types].xml"));
        assert!(all.contains("word/document.xml"));
        assert!(all.contains("word/styles.xml"));
        assert!(all.contains("word/numbering.xml"));
        assert!(all.contains("w:styleId=\"Heading1\"")); // real heading styles
        assert!(all.contains("<w:rPr><w:b/></w:rPr>")); // bold run
        assert!(all.contains("<w:rPr><w:i/></w:rPr>")); // italic run
        assert!(all.contains(">bold</w:t>"));
        assert!(all.contains(">italic</w:t>"));
        assert!(all.contains("w:numId=\"1\"")); // bullets
        assert!(all.contains("w:numId=\"2\"")); // ordered
        assert!(all.contains("\u{2611} ")); // checked task
        // The link became a relationship and a hyperlink.
        assert!(all.contains("<w:hyperlink r:id=\"rIdLink0\">"));
        assert!(all.contains("Target=\"https://example.com\""));
        assert!(all.contains("word/_rels/document.xml.rels"));
    }

    #[test]
    fn docx_export_escapes_xml_text() {
        let mut note = Note::new();
        note.body = "# Fish <&> chips \"today\"\n".into();
        let all = String::from_utf8_lossy(&note_docx(&note)).to_string();
        assert!(all.contains("Fish &lt;&amp;&gt; chips &quot;today&quot;"));
    }

    #[test]
    fn epub_export_is_an_epub3_package() {
        let mut note = Note::new();
        note.body = "# Chapter one\n\nA line of prose.\n".into();
        let bytes = note_epub(&note);
        assert_eq!(&bytes[0..4], &0x0403_4b50u32.to_le_bytes());
        // The mimetype file is the first entry, stored at a known offset.
        let name_len = u16::from_le_bytes([bytes[26], bytes[27]]) as usize;
        assert_eq!(&bytes[30..30 + name_len], b"mimetype");
        assert_eq!(
            &bytes[30 + name_len..30 + name_len + 20],
            b"application/epub+zip"
        );
        let all = String::from_utf8_lossy(&bytes).to_string();
        assert!(all.contains("META-INF/container.xml"));
        assert!(all.contains("OEBPS/content.opf"));
        assert!(all.contains("properties=\"nav\""));
        assert!(all.contains("OEBPS/nav.xhtml"));
        assert!(all.contains("<dc:title>Chapter one</dc:title>"));
        assert!(all.contains("urn:uuid:"));
        assert!(all.contains("dcterms:modified"));
    }

    #[test]
    fn xhtml_export_groups_lists_and_closes_voids() {
        let xhtml = md_to_xhtml(
            "# T\n\n- one\n- two\n\n1. first\n2. second\n\n- [ ] open\n\nrule:\n\n---\n",
        );
        assert!(xhtml.contains("<ul>\n<li"));
        assert!(xhtml.contains("</ul>\n"));
        assert!(xhtml.contains("<ol>\n<li value=\"1\""));
        assert!(xhtml.contains("</ol>\n"));
        assert!(xhtml.contains("class=\"tasks\""));
        assert!(xhtml.contains("<hr/>")); // closed, XHTML-style
        assert!(!xhtml.contains("<hr>")); // never the HTML form
        assert!(!xhtml.contains("<ul>\n<ul>")); // lists don't nest bogusly
    }

    #[test]
    fn xhtml_export_turns_local_images_into_captions() {
        let xhtml = md_to_xhtml("![my cat](/Users/me/cat.jpg)\n![web](https://example.com/cat.jpg)\n");
        assert!(xhtml.contains("<p class=\"caption\">[my cat]</p>"));
        assert!(xhtml.contains("<img src=\"https://example.com/cat.jpg\" alt=\"web\"/>"));
    }

    #[test]
    fn rtf_export_has_header_styles_and_lists() {
        let mut note = Note::new();
        note.body = "# Title\n\n**bold** and *italic* words\n\n- one\n- two\n\n1. first\n\n- [x] done\n".into();
        let rtf = note_rtf(&note);
        assert!(rtf.starts_with("{\\rtf1\\ansi"));
        assert!(rtf.ends_with("}"));
        assert!(rtf.contains("\\fonttbl"));
        assert!(rtf.contains("\\fs40 Title")); // h1 as 20pt bold
        assert!(rtf.contains("\\b bold\\b0"));
        assert!(rtf.contains("\\i italic\\i0"));
        assert!(rtf.contains("\\u8226 ?\\tab one")); // drawn bullet, hanging indent
        assert!(rtf.contains("1.\\tab first"));
        assert!(rtf.contains("[x]\\tab done"));
    }

    #[test]
    fn rtf_export_escapes_braces_and_unicode() {
        let mut note = Note::new();
        note.body = "# Braces {a} and \\slash\n\nA — dash and ümlaut\n".into();
        let rtf = note_rtf(&note);
        assert!(rtf.contains("\\{a\\}"));
        assert!(rtf.contains("\\\\slash"));
        assert!(rtf.contains("\\u8212 ?")); // em dash
        assert!(rtf.contains("\\u252 ?")); // ü
    }
}
