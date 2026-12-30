//! The live editor: the page reads like a printed document while the caret
//! is elsewhere, and the raw Markdown of a line appears when a bare caret
//! sits on it. The layout keeps a one-to-one character map with the source
//! text (hidden markers are laid out at subpixel size, drawn elements are painted
//! over their marker's slot), so caret and selection positions always stay
//! exact.
//!
//! The reveal follows the original's `MDMarkdownHider` (MDTextKit)
//! selection-change entry point
//! (`showHideMarkdownInTextView:oldSelectionRange:newSelectionRange:`),
//! with the behaviour the person pointed out in the original: only a
//! caret without a selection shows its line's markers — selecting text
//! (their example: a numbered list) keeps the printed view, and the
//! markers hide again once the caret leaves.
//!
//! Lists are the exception the person called out: bullets, numbers and
//! tasks never turn back into code, not even on the touched line. In the
//! original those markers are not styled text at all — the styler
//! replaces them with attachment cells (`MDUnorderedListTextAttachment`,
//! `MDOrderedListTextAttachment`, `MDTaskTextAttachment` built by
//! `MDUnorderedListTextStyler taskAttachmentForRepresentedAttributedText:
//! listLevel:taskCompleted:rtl:`), which no selection change can reveal.
//! So they are always drawn here: the bullet keeps its disc, the task
//! its checkbox — clickable with the mouse, which the original handles
//! through the cell's mouse tracking (`SFTextAttachmentCell
//! wantsToTrackMouse`, ordered for hit-testing by
//! `orderCheckboxesInTextView:`, applied as a text operation by
//! `toggleTaskInTextView:range:style:`). And they die as one unit:
//! Backspace at an item's text removes the whole marker, exactly like
//! deleting an attachment cell — the brackets are never text, so they
//! can never come back into view.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::{Mutex, OnceLock};

use eframe::egui::emath::GuiRounding;
use eframe::egui::{
    self, Align, Color32, CornerRadius, FontFamily, FontId, Galley, Label, Pos2, Rect, RichText, Sense,
    Stroke, TextEdit, Ui, Vec2,
};

use crate::fold;
use crate::markdown::{self, BlockKind, CalloutKind, InlineStyle, TableAlignment};
use crate::rich_content::{self, Graphic};
use crate::model::{Note, Settings};
use crate::table_editor::{TableEditor, TableTarget};
use crate::theme::Palette;

const BULLET_COLUMN_EM: f32 = 2.05;
const BULLET_CENTER_EM: f32 = 0.70;
pub(crate) const GUTTER_WIDTH: f32 = 54.0;

pub fn family(choice: &str, bold: bool) -> FontFamily {
    match choice {
        "Serif" => FontFamily::Name(if bold {
            "SerifBold".into()
        } else {
            "Serif".into()
        }),
        "Monospace" => FontFamily::Monospace,
        _ => FontFamily::Name(if bold {
            "SansBold".into()
        } else {
            "Sans".into()
        }),
    }
}

pub(crate) fn font(choice: &str, bold: bool, size: f32) -> egui::FontId {
    FontId::new(size, family(choice, bold))
}

/// A drawn element the layouter wants painted over the hidden marker.
#[derive(Clone)]
pub enum Overlay {
    CodeBlock { start: usize, end: usize },
    HeadingMarker { start: usize, end: usize },
    Tag { start: usize, end: usize },
    TableRow {
        start: usize,
        source_end: usize,
        table_start: usize,
        row_index: usize,
        row: TableRow,
    },
    TableControl { start: usize, rendered: bool },
    Callout { start: usize, end: usize, first_line: usize, last_line: usize, kind: CalloutKind, default_title: bool, show_icon: bool },
    Graphic { start: usize, texture: egui::TextureHandle, size: Vec2, inline: Option<InlineMath> },
    Footnote { start: usize, end: usize, label: String, is_definition: bool },
    Link { start: usize, end: usize, target: LinkTarget },
    Checkbox {
        /// Char index of `[`.
        bracket: usize,
        /// Char index of the space/x inside the brackets.
        state: usize,
        done: bool,
        active: bool,
    },
    Quote {
        /// Char index of `>`.
        start: usize,
        active: bool,
    },
    Rule {
        /// Char index of the first `-`.
        start: usize,
        width: f32,
        active: bool,
    },
    Bullet {
        /// Char index of the marker (`-`, `*` or `+`).
        start: usize,
        level: usize,
        active: bool,
    },
    Image {
        /// Char index of the `!`.
        start: usize,
        path: String,
        size: Vec2,
        active: bool,
    },
}

/// Decoded image textures, kept for the process lifetime of a note view.
#[derive(Default)]
pub struct ImageCache {
    textures: HashMap<String, egui::TextureHandle>,
}

impl ImageCache {
    fn texture_for(&mut self, ctx: &egui::Context, path: &str) -> Option<egui::TextureId> {
        if let Some(slot) = self.textures.get(path) {
            return Some(slot.id());
        }
        let loaded = load_texture(ctx, path)?;
        let id = loaded.id();
        self.textures.insert(path.to_string(), loaded);
        Some(id)
    }
}

fn load_texture(ctx: &egui::Context, path: &str) -> Option<egui::TextureHandle> {
    let img = image::ImageReader::open(path).ok()?.decode().ok()?;
    let size = [img.width() as usize, img.height() as usize];
    let rgba = img.to_rgba8();
    let color = egui::ColorImage::from_rgba_unmultiplied(size, &rgba);
    Some(ctx.load_texture(path, color, egui::TextureOptions::LINEAR))
}

fn image_rect(galley: &Galley, origin: Pos2, start: usize, size: Vec2) -> Rect {
    let anchor = galley.pos_from_cursor(egui::text::CCursor::new(start));
    Rect::from_min_size(anchor.min + origin.to_vec2() + Vec2::new(0.0, 2.0), size)
}

/// The original's inline attachment width, recovered from
/// `-[SFNoteEditorViewController attachmentsMaxWidth]` at `0x100041f00`:
/// the text container's width minus 20.0 pt, minus twice the container's
/// `lineFragmentPadding` (the same selector pair appears in the function):
/// `width - 20 - 2 * padding`. NSTextContainer's default padding is 5 pt
/// and the original has no setter for it, so the effective inset is 30 pt.
pub const ATTACHMENT_WIDTH_MARGIN: f32 = 20.0;
pub const LINE_FRAGMENT_PADDING: f32 = 5.0;

pub fn attachment_max_width(column: f32) -> f32 {
    (column - ATTACHMENT_WIDTH_MARGIN - 2.0 * LINE_FRAGMENT_PADDING).max(80.0)
}

/// Display size of an image file, fitted to the column (header read only).
fn image_display_size(path: &std::path::Path, column: f32) -> Option<Vec2> {
    static SIZES: OnceLock<Mutex<HashMap<String, (u32, u32)>>> = OnceLock::new();
    let key = path.to_string_lossy().to_string();
    let cache = SIZES.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = cache.lock().unwrap();
    let dims = match guard.get(&key) {
        Some(d) => *d,
        None => {
            let d = image::image_dimensions(path).ok()?;
            guard.insert(key, d);
            d
        }
    };
    let (w, h) = dims;
    if w == 0 || h == 0 {
        return None;
    }
    let max_w = attachment_max_width(column);
    let max_h = 520.0;
    let scale = (max_w / w as f32).min(max_h / h as f32).min(1.0);
    Some(Vec2::new(w as f32 * scale, h as f32 * scale))
}

fn image_path_for(src: &str) -> std::path::PathBuf {
    crate::attachments::resolve(src)
}

fn style_format(
    palette: &Palette,
    settings: &Settings,
    style: InlineStyle,
    size: f32,
    base_bold: bool,
    base_italic: bool,
    line_height: f32,
) -> egui::TextFormat {
    let bold = base_bold || style.bold;
    let italic = base_italic || style.italic;
    let color = if style.link {
        palette.link
    } else if style.code {
        palette.code_text()
    } else {
        palette.text
    };
    // Tags get a drawn pill in the overlay pass; a rectangular text
    // background made them look like selected text.
    let background = if let Some(highlight) = style.highlight {
        highlight.rgb(palette.dark)
            .map_or(palette.highlight, |[r, g, b]| Color32::from_rgb(r, g, b))
    } else if style.code {
        palette.code_bg
    } else {
        Color32::TRANSPARENT
    };
    let mut fmt = egui::TextFormat {
        font_id: if style.code {
            font("Monospace", bold, size * 0.96)
        } else {
            font(&settings.font_choice, bold, size)
        },
        color: match style.highlight {
            Some(markdown::HighlightColor::Default) => palette.highlight_text,
            Some(_) => crate::theme::readable_text(background),
            None => color,
        },
        background,
        italics: italic,
        underline: if style.underline || (style.link && !style.wiki_link) {
            Stroke::new(
                1.0,
                if style.link {
                    palette.link
                } else {
                    palette.text_secondary
                },
            )
        } else {
            Stroke::NONE
        },
        strikethrough: if style.strike {
            Stroke::new(1.0, palette.text_secondary)
        } else {
            Stroke::NONE
        },
        line_height: Some(if style.code && !style.marker {
            (size * 1.05).round()
        } else {
            (size * line_height).round()
        }),
        valign: if style.code { Align::TOP } else { Align::BOTTOM },
        ..Default::default()
    };
    if style.marker {
        fmt.color = palette.text_secondary;
        fmt.background = Color32::TRANSPARENT;
        fmt.underline = Stroke::NONE;
        fmt.strikethrough = Stroke::NONE;
    }
    fmt
}

/// Lay a marker out at subpixel size with no ink. The character keeps its slot in
/// the galley so the caret map stays exact, exactly like the original's
/// boundary spacer attachments. `row_height` keeps the row's height.
fn hidden_fmt(from: &egui::TextFormat, row_height: f32) -> egui::TextFormat {
    let mut fmt = from.clone();
    // At 1 pt, a hidden URL still occupied a very visible gap. Keep the
    // original characters/caret map, but make their advance negligible.
    fmt.font_id = FontId::new(0.1, fmt.font_id.family.clone());
    fmt.color = Color32::TRANSPARENT;
    fmt.background = Color32::TRANSPARENT;
    fmt.underline = Stroke::NONE;
    fmt.strikethrough = Stroke::NONE;
    fmt.line_height = Some(row_height.round().max(1.0));
    fmt
}

fn marker_fmt(
    palette: &Palette,
    settings: &Settings,
    size: f32,
    line_height: f32,
) -> egui::TextFormat {
    style_format(
        palette,
        settings,
        InlineStyle {
            marker: true,
            ..Default::default()
        },
        size,
        false,
        false,
        line_height,
    )
}

/// Invisible but with its natural advance, used for gaps (spaces) that keep
/// the rendered line's rhythm without showing anything.
fn spacer_fmt(from: &egui::TextFormat) -> egui::TextFormat {
    let mut fmt = from.clone();
    fmt.color = Color32::TRANSPARENT;
    fmt.background = Color32::TRANSPARENT;
    fmt.underline = Stroke::NONE;
    fmt.strikethrough = Stroke::NONE;
    fmt
}

/// An invisible single character whose slot is widened to `advance`
/// points — the drawn element painted over the marker needs the room,
/// and the character map stays one-to-one. A space's advance is linear
/// in its font size, so the size that hits `advance` is computed from
/// the advance of one space in the note's font at `body`. The row
/// height is pinned to `row_height`, so a widened space never
/// stretches the line.
fn wide_spacer_fmt(
    from: &egui::TextFormat,
    advance: f32,
    space_at_body: f32,
    body: f32,
    row_height: f32,
) -> egui::TextFormat {
    let mut fmt = from.clone();
    let size = (advance * body / space_at_body).clamp(1.0, 1024.0);
    fmt.font_id.size = size;
    fmt.color = Color32::TRANSPARENT;
    fmt.background = Color32::TRANSPARENT;
    fmt.underline = Stroke::NONE;
    fmt.strikethrough = Stroke::NONE;
    fmt.line_height = Some(row_height.round().max(1.0));
    fmt
}

fn append_text(
    job: &mut egui::text::LayoutJob,
    text: &str,
    fmt: egui::TextFormat,
    find: Option<&str>,
    search_bg: Color32,
) {
    if let Some(query) = find.filter(|q| !q.is_empty()) {
        let lower = text.to_lowercase();
        let q = query.to_lowercase();
        if lower.contains(&q) {
            let mut last = 0usize;
            while let Some(pos) = lower[last..].find(&q) {
                let start = last + pos;
                let end = start + q.len();
                if start > last {
                    job.append(&text[last..start], 0.0, fmt.clone());
                }
                let mut marked = fmt.clone();
                marked.background = search_bg;
                job.append(&text[start..end], 0.0, marked);
                last = end;
            }
            if last < text.len() {
                job.append(&text[last..], 0.0, fmt);
            }
            return;
        }
    }
    job.append(text, 0.0, fmt);
}

/// Align drawn list markers with the ink even when the line spacing changes.
fn optical_text_center(galley: &Galley, index: usize, font_size: f32) -> f32 {
    let cursor = egui::text::CCursor::new(index);
    let row = galley.layout_from_cursor(cursor).row;
    let baseline = galley.rows.get(row).and_then(|row| {
        row.glyphs.iter().find(|glyph| {
            !glyph.chr.is_whitespace() && glyph.font_height > font_size * 0.5
        }).map(|glyph| row.pos.y + glyph.pos.y)
    }).unwrap_or_else(|| {
        galley.pos_from_cursor(cursor).center().y + font_size * 0.30
    });
    baseline - font_size * 0.30
}

/// The implicit document title: the first non-empty line, but only when it
/// is ordinary prose. A note may start with a list, quote, image or rule;
/// none of those should be enlarged as a title.
fn is_title_line(trimmed: &str) -> bool {
    !trimmed.starts_with('#')
        && !trimmed.starts_with('>')
        && markdown::list_marker_len(trimmed).is_none()
        && markdown::fence_marker(trimmed).is_none()
        && parse_image_line(trimmed).is_none()
        && !is_separator_line(trimmed)
}

/// True when a line consists only of separator marker characters.
fn is_separator_line(trimmed: &str) -> bool {
    let len = trimmed.chars().count();
    if len < 3 {
        return false;
    }
    let first = trimmed.chars().next().unwrap();
    matches!(first, '-' | '*' | '_') && trimmed.chars().all(|c| c == first)
}

/// `![alt](src)` and nothing else on the line.
fn parse_image_line(trimmed: &str) -> Option<(String, String)> {
    let rest = trimmed.strip_prefix("![")?;
    let close = rest.find("](")?;
    let alt = rest[..close].to_string();
    let tail = &rest[close + 2..];
    let src = tail.strip_suffix(')')?.to_string();
    if src.contains(']') || src.is_empty() {
        return None;
    }
    Some((alt, src))
}

fn image_line_range(text: &str, marker: usize, path: &str) -> Option<std::ops::Range<usize>> {
    let marker = char_to_byte(text, marker)?;
    let start = text[..marker].rfind('\n').map_or(0, |index| index + 1);
    let end = text[marker..].find('\n').map_or(text.len(), |index| marker + index);
    let line = &text[start..end];
    let trimmed = line.trim();
    let (_, source) = parse_image_line(trimmed)?;
    (marker == start + line.len() - line.trim_start().len() && image_path_for(&source) == std::path::Path::new(path))
        .then_some(start..(end + 1).min(text.len()))
}

fn body_line_height(settings: &Settings) -> f32 {
    settings.line_height * if cfg!(target_os = "macos") { 1.24 } else { 1.10 }
}

fn code_line_height(settings: &Settings) -> f32 {
    settings.line_height * if cfg!(target_os = "macos") { 1.12 } else { 1.0 }
}

fn layout_markdown_job(ui: &Ui, job: egui::text::LayoutJob) -> Arc<Galley> {
    if job.sections.iter().all(|section| section.format.underline == Stroke::NONE) {
        return ui.fonts_mut(|fonts| fonts.layout_job(job));
    }

    // egui places its underline at the bottom of the full line height.
    // Draw it from the glyph baseline so paragraph spacing stays independent.
    let mut plain = job.clone();
    for section in &mut plain.sections {
        section.format.underline = Stroke::NONE;
    }
    let mut galley = ui.fonts_mut(|fonts| fonts.layout_job(plain));
    let layout = Arc::make_mut(&mut galley);
    let mut source = job.sections.iter().flat_map(|section| {
        job.text[section.byte_range.clone()].chars()
            .filter(|&ch| !job.break_on_newline || ch != '\n')
            .map(|_| section.format.underline)
    });
    for placed in &mut layout.rows {
        let row = Arc::make_mut(&mut placed.row);
        let mut run: Option<(Stroke, Rect)> = None;
        let mut finish = |stroke: Stroke, rect: Rect| {
            row.visuals.mesh.add_colored_rect(rect, stroke.color);
            row.visuals.mesh_bounds = row.visuals.mesh_bounds.union(rect);
            layout.mesh_bounds = layout.mesh_bounds.union(rect.translate(placed.pos.to_vec2()));
            layout.num_vertices += 4;
            layout.num_indices += 6;
        };
        for (glyph, stroke) in row.glyphs.iter().zip(&mut source) {
            if stroke == Stroke::NONE {
                if let Some((stroke, rect)) = run.take() { finish(stroke, rect); }
                continue;
            }
            let offset = ((glyph.font_height - glyph.font_ascent) * 0.45).max(1.0);
            let top = glyph.pos.y + offset - stroke.width / 2.0;
            let rect = Rect::from_min_max(
                Pos2::new(glyph.pos.x, top),
                Pos2::new(glyph.max_x(), top + stroke.width),
            );
            if let Some((active, bounds)) = &mut run {
                if *active == stroke && (bounds.top() - top).abs() < 0.01 {
                    bounds.max.x = bounds.max.x.max(rect.max.x);
                    continue;
                }
            }
            if let Some((stroke, rect)) = run.replace((stroke, rect)) { finish(stroke, rect); }
        }
        if let Some((stroke, rect)) = run { finish(stroke, rect); }
    }
    layout.job = Arc::new(job);
    galley
}

/// Keep the first list or quote row intact, then indent wrapped continuations
/// to the text after its marker. Source indices still drive TextEdit.
fn wrap_list_continuations(ui: &Ui, galley: &mut Galley, prefixes: &[usize]) {
    let source = &galley.job.text;
    let sections = &galley.job.sections;
    let has_continuation = galley.rows.split_inclusive(|row| row.ends_with_newline)
        .zip(prefixes).any(|(rows, prefix)| rows.len() > 1 && *prefix > 0);
    if !has_continuation {
        return;
    }

    let mut y_shift = 0.0;
    let mut byte_offset = 0;
    let original_rows = std::mem::take(&mut galley.rows);
    let groups = original_rows.split_inclusive(|row| row.ends_with_newline);
    for ((rows, prefix), line) in groups.zip(prefixes).zip(source.split('\n')) {
        let start = byte_offset;
        byte_offset += line.len() + 1;
        let mut unchanged = rows.to_vec();
        let rewrapped = (rows.len() > 1 && *prefix > 0).then(|| {
            let first = rows.first()?;
            let old_last = rows.last()?;
            let indent = first.pos.x + first.glyphs.get(*prefix)?.pos.x;
            let continuation = start + line.char_indices().nth(first.glyphs.len())?.0;
            let end = start + line.len();
            let from = sections.partition_point(|section| section.byte_range.end <= continuation);
            let to = sections.partition_point(|section| section.byte_range.start < end);
            let mut job = egui::text::LayoutJob {
                text: source[continuation..end].to_owned(),
                wrap: galley.job.wrap.clone(),
                ..Default::default()
            };
            job.wrap.max_width = (job.wrap.max_width - indent).max(1.0);
            for section in &sections[from..to] {
                let mut local = section.clone();
                if local.byte_range.start < continuation {
                    local.leading_space = 0.0;
                }
                local.byte_range = local.byte_range.start.max(continuation) - continuation
                    ..local.byte_range.end.min(end) - continuation;
                job.sections.push(local);
            }

            let result = layout_markdown_job(ui, job);
            let mut continuation_rows = result.rows.clone();
            for row in &mut continuation_rows {
                row.pos += Vec2::new(indent, first.rect().bottom());
            }
            let last = continuation_rows.last_mut()?;
            last.ends_with_newline = old_last.ends_with_newline;
            let shift = last.rect().bottom() - old_last.rect().bottom();
            Some((continuation_rows, shift))
        }).flatten();

        let mut shift_after = 0.0;
        if let Some((continuation, shift)) = rewrapped {
            unchanged.truncate(1);
            unchanged.extend(continuation);
            shift_after = shift;
        }
        for row in &mut unchanged {
            row.pos.y += y_shift;
        }
        galley.rows.extend(unchanged);
        y_shift += shift_after;
    }

    galley.rect.max.y += y_shift;
    galley.rect.max.x = galley.rows.iter().map(|row| row.rect().right()).fold(0.0, f32::max);
    galley.num_vertices = galley.rows.iter().map(|row| row.visuals.mesh.vertices.len()).sum();
    galley.num_indices = galley.rows.iter().map(|row| row.visuals.mesh.indices.len()).sum();
}

const CALLOUT_VERTICAL_PADDING: f32 = 10.0;

/// Move glyphs, meshes and hit-test rectangles together to add paragraph spacing.
fn block_spacing(galley: &mut Galley, text: &str, settings: &Settings, overlays: &[Overlay]) {
    let lines: Vec<_> = text.split('\n').collect();
    let code = markdown::code_line_mask(text);
    let first = lines.iter().position(|l| !l.trim().is_empty());
    let headings: Vec<_> = lines.iter().enumerate().map(|(i,l)|
        !code[i] && (fold::heading_level(l).is_some()
            || (first == Some(i) && is_title_line(l.trim_start())))
    ).collect();
    let mut callout_spacing = vec![0.0; lines.len() + 1];
    for overlay in overlays {
        if let Overlay::Callout { first_line, last_line, .. } = overlay {
            callout_spacing[*first_line] += CALLOUT_VERTICAL_PADDING;
            if first_line < last_line {
                callout_spacing[first_line + 1] += 4.0;
            }
            callout_spacing[last_line + 1] += CALLOUT_VERTICAL_PADDING;
        }
    }
    let mut line = 0;
    let mut line_start = true;
    let mut offset = 0.0;
    let mut bounds = Rect::NOTHING;
    for row in &mut galley.rows {
        if line_start {
            offset += callout_spacing[line];
        }
        if line_start && line > 0 {
            if headings[line - 1] {
                offset += settings.font_size * if lines[line].trim().is_empty() { 0.15 } else { 0.60 };
            }
            if headings[line] && !lines[line - 1].trim().is_empty() {
                offset += settings.font_size * 0.55;
            }
        }
        // Keep the glyph bitmap on the pixel grid after moving the row.
        row.pos = (row.pos + Vec2::new(0.0, offset)).round_to_pixels(galley.pixels_per_point);
        bounds = bounds.union(row.visuals.mesh_bounds.translate(row.pos.to_vec2()));
        if row.ends_with_newline && lines[line].trim().is_empty() && !code[line] {
            offset += row.rect().height() * (settings.paragraph_spacing.clamp(0.6, 2.0) - 1.0);
        }
        line_start = row.ends_with_newline;
        if line_start { line += 1; }
    }
    galley.rect.max.y = (galley.rect.max.y + offset + callout_spacing[lines.len()])
        .round_to_pixels(galley.pixels_per_point);
    galley.mesh_bounds = bounds;
}

/// The visible form of a Markdown fragment: block prefixes and inline
/// emphasis markers disappear, links keep their title. Partial selections
/// that cut through a marker may keep the remainder of that marker, just as
/// the live page does.
fn visible_markdown(src: &str) -> String {
    src.split('\n')
        .map(|line| {
            let leading = &line[..line.len() - line.trim_start().len()];
            let trimmed = line.trim_start();
            let skip = if let Some((len, _)) = markdown::list_marker_len(trimmed) {
                len
            } else if let Some(n) = fold::heading_level(trimmed) {
                n + 1
            } else if trimmed.starts_with('>') {
                if trimmed.as_bytes().get(1) == Some(&b' ') { 2 } else { 1 }
            } else {
                0
            };
            let rest: String = trimmed.chars().skip(skip).collect();
            let text: String = markdown::parse_inline(&rest, false)
                .iter()
                .map(|t| t.text.as_str())
                .collect();
            format!("{leading}{text}")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

type InlineGraphic = (usize, egui::TextureHandle, Vec2, f32);

#[derive(Clone)]
struct InlineMath {
    ascent: f32,
    source_chars: usize,
}

fn hide_inline_math_glyphs(galley: &mut Galley, overlays: &[Overlay]) {
    let mut formulas = overlays.iter().filter_map(|overlay| match overlay {
        Overlay::Graphic { start, inline: Some(math), .. } => Some(*start..*start + math.source_chars),
        _ => None,
    }).peekable();
    let mut row_start = 0;
    for placed in &mut galley.rows {
        let row_end = row_start + placed.glyphs.len();
        while let Some(range) = formulas.peek().filter(|range| range.start < row_end) {
            let row = Arc::make_mut(&mut placed.row);
            let from = range.start.saturating_sub(row_start);
            let to = range.end.min(row_end) - row_start;
            // TextEdit recolors selected glyphs, including transparent ones.
            // Collapse the formula placeholders' quads while keeping their caret advances.
            for glyph in row.glyphs[from..to].iter().filter(|glyph| !glyph.uv_rect.is_nothing()) {
                let first = glyph.first_vertex as usize;
                let quad = &mut row.visuals.mesh.vertices[first..first + 4];
                for vertex in quad {
                    vertex.pos = Pos2::new(glyph.pos.x, 0.0);
                }
            }
            if range.end > row_end {
                break;
            }
            formulas.next();
        }
        if formulas.peek().is_none() {
            break;
        }
        row_start = row_end + usize::from(placed.ends_with_newline);
    }
}

fn append_inline_graphic(
    ui: &Ui,
    job: &mut egui::text::LayoutJob,
    source: &str,
    format: &egui::TextFormat,
    color: Color32,
    start: usize,
) -> Option<InlineGraphic> {
    let first = source.chars().next()?;
    let advance = ui.fonts_mut(|fonts| fonts.glyph_width(&format.font_id, first));
    if advance <= 0.0 {
        return None;
    }
    let (texture, baseline) = Graphic::InlineMath.texture(ui.ctx(), source, color, format.font_id.size)?;
    let size = rich_content::fit(texture.size_vec2(), job.wrap.max_width, 100.0);
    let height = size.y.max(format.line_height.unwrap_or(0.0));
    let end = first.len_utf8();
    job.append(&source[..end], 0.0, wide_spacer_fmt(format, size.x, advance, format.font_id.size, height));
    job.append(&source[end..], 0.0, hidden_fmt(format, height));
    Some((start, texture, size, baseline.unwrap_or(0.5) * size.y))
}

fn inline_graphic_rect(galley: &Galley, start: usize, size: Vec2, ascent: f32, origin: Pos2) -> Rect {
    let cursor = egui::text::CCursor { index: start, prefer_next_row: true };
    let anchor = galley.pos_from_cursor(cursor);
    let location = galley.layout_from_cursor(cursor);
    let mut top = anchor.center().y - size.y / 2.0;
    if let Some(row) = galley.rows.get(location.row) {
        let (before, after) = row.glyphs.split_at(location.column.min(row.glyphs.len()));
        if let Some(glyph) = before.iter().rev().chain(after).find(|glyph| {
            let first = glyph.first_vertex as usize;
            !glyph.uv_rect.is_nothing() && row.visuals.mesh.vertices.get(first..first + 4)
                .is_some_and(|quad| quad[0].color.a() != 0 && quad[0].pos != quad[2].pos)
        }) {
            // Keep tall formulas inside the row already reserved for them.
            top = (row.pos.y + glyph.pos.y - ascent)
                .clamp(row.pos.y, (row.pos.y + row.height() - size.y).max(row.pos.y));
        }
    }
    Rect::from_min_size(origin + Vec2::new(anchor.left(), top), size)
}

fn paint_graphic(painter: &egui::Painter, texture: &egui::TextureHandle, rect: Rect) {
    painter.image(texture.id(), rect,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
}

fn graphic_block(lines: &[&str], start: usize) -> Option<(Graphic, usize)> {
    if let Some(end) = markdown::math_block_end(lines, start) {
        return Some((Graphic::Math, end));
    }
    let line = lines[start].trim_start();
    let (marker, length) = markdown::fence_marker(line)?;
    let kind = Graphic::from_language(line[length..].split_whitespace().next()?)?;
    let end = lines[start + 1..].iter().position(|line| {
        let line = line.trim();
        markdown::fence_marker(line).is_some_and(|(ch, len)| ch == marker && len >= length && len == line.len())
    })?;
    Some((kind, start + end + 1))
}

fn callout_color(kind: CalloutKind) -> Color32 {
    let [r, g, b] = kind.color();
    Color32::from_rgb(r, g, b)
}

fn paint_callout_icon(painter: &egui::Painter, rect: Rect, kind: CalloutKind, color: Color32) {
    let center = rect.center();
    let unit = rect.width().min(rect.height());
    let point = |x, y| center + Vec2::new(x, y) * unit;
    let stroke = Stroke::new((unit * 0.095).max(1.3), color);
    let outline = |points: &[(f32, f32)]| {
        painter.add(egui::Shape::closed_line(
            points.iter().map(|&(x, y)| point(x, y)).collect(), stroke,
        ));
    };
    let mark = |top, bottom, dot| {
        painter.line_segment([point(0.0, top), point(0.0, bottom)], stroke);
        painter.circle_filled(point(0.0, dot), stroke.width * 0.54, color);
    };
    match kind {
        CalloutKind::Note => {
            painter.rect_stroke(
                Rect::from_min_max(point(-0.41, -0.32), point(0.41, 0.32)),
                2, stroke, egui::StrokeKind::Inside,
            );
            painter.line_segment([point(-0.23, -0.09), point(0.23, -0.09)], stroke);
            painter.line_segment([point(-0.23, 0.11), point(0.10, 0.11)], stroke);
        }
        CalloutKind::Tip => {
            outline(&[
                (-0.07, -0.39), (0.03, -0.08), (0.31, 0.03), (0.03, 0.14),
                (-0.07, 0.43), (-0.17, 0.14), (-0.45, 0.03), (-0.17, -0.08),
            ]);
            painter.line_segment([point(0.30, -0.39), point(0.30, -0.18)], stroke);
            painter.line_segment([point(0.20, -0.285), point(0.40, -0.285)], stroke);
        }
        CalloutKind::Important => {
            outline(&[(0.0, -0.43), (0.43, 0.0), (0.0, 0.43), (-0.43, 0.0)]);
            mark(-0.14, 0.025, 0.17);
        }
        CalloutKind::Warning => {
            outline(&[(0.0, -0.41), (0.44, 0.35), (-0.44, 0.35)]);
            mark(-0.12, 0.065, 0.21);
        }
        CalloutKind::Caution => {
            outline(&[
                (-0.17, -0.39), (0.17, -0.39), (0.39, -0.17), (0.39, 0.17),
                (0.17, 0.39), (-0.17, 0.39), (-0.39, 0.17), (-0.39, -0.17),
            ]);
            mark(-0.18, 0.035, 0.20);
        }
    }
}

fn layout_editor(
    ui: &Ui,
    text: &str,
    palette: &Palette,
    settings: &Settings,
    find: Option<&str>,
    width: f32,
    cursor: (usize, usize),
    math_selection: Option<(usize, usize)>,
    overlays: &mut Vec<Overlay>,
    references: &markdown::ReferenceLinks<'_>,
    table_rendered: impl Fn(usize) -> bool,
) -> Arc<Galley> {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = width;
    job.wrap.break_anywhere = false;
    job.break_on_newline = true;

    let body = settings.font_size;
    let lh = body_line_height(settings);
    let code_lh = code_line_height(settings);
    // The advance of one space at the body size: the hidden markers of
    // lists and tasks widen their own space glyph (its advance is
    // linear in the font size) so the drawn bullet or checkbox has a
    // column to sit in, without adding any characters.
    let space_at_body = ui
        .fonts_mut(|f| {
            f.layout_no_wrap(
                " ".to_string(),
                font(&settings.font_choice, false, body),
                Color32::TRANSPARENT,
            )
        })
        .size()
        .x
        .max(1.0);
    let lines: Vec<&str> = text.split('\n').collect();
    let first_non_empty = lines.iter().position(|l| !l.trim().is_empty());

    // The selection (min, max) in characters; clamped to the text.
    let total_chars = text.chars().count();
    let has_cursor = cursor.0 <= total_chars && cursor.1 <= total_chars;
    let (mut sel_a, mut sel_b) = cursor;
    sel_a = sel_a.min(total_chars);
    sel_b = sel_b.min(total_chars);
    let (sel_a, sel_b) = (sel_a.min(sel_b), sel_a.max(sel_b));
    let live = settings.live_preview;
    let link_source_visible = |token: &markdown::Token, start: usize| {
        token.link_source.as_ref().map(|range| {
            !live || (has_cursor && sel_a == sel_b
                && (start + range.start..start + range.end).contains(&sel_a))
        })
    };


    let mut in_code = false;
    let mut fence = ('`', 3usize);
    let mut code_start = 0;
    let mut highlighter = CodeHighlighter::new("", palette.dark);
    let search_bg = palette.highlight;
    let mut line_start_char = 0usize;

    let mut list_prefixes = vec![0; lines.len()];
    let mut list_break = None;
    let mut table_end = 0;
    let mut table_visuals = None;
    let mut callout_end = 0;
    let mut graphic_end = 0;
    let mut math_source_end = 0;

    for (line_idx, line) in lines.iter().enumerate() {
        let is_last = line_idx + 1 == lines.len();
        let line_chars = line.chars().count();
        let leading = line.len() - line.trim_start().len();
        let leading_str = &line[..leading];
        let leading_chars = leading_str.chars().count();
        let trimmed = &line[leading..];
        let continuation = list_break.take().filter(|(indent, _)| {
            markdown::list_break_continues(lines[line_idx - 1], line, *indent)
        });
        let prefix_sections = job.sections.len();

        // Only a bare caret reveals its own line. A selection keeps the
        // printed view everywhere it touches — the person's example is
        // selecting a numbered list and still seeing the rendered page,
        // not the code.
        let markers_visible = !live
            || (has_cursor && sel_a == sel_b
                && sel_b >= line_start_char
                && sel_a <= line_start_char + line_chars);

        if continuation.is_none() && !in_code && line_idx >= table_end && line_idx >= callout_end && line_idx >= graphic_end
            && line_idx >= math_source_end
        {
            if let Some((kind, end)) = graphic_block(&lines, line_idx) {
                let end_char = line_start_char
                    + lines[line_idx..=end].iter().map(|line| line.chars().count() + 1).sum::<usize>() - 1;
                let editing = has_cursor && sel_b >= line_start_char && sel_a <= end_char;
                if live && !editing {
                    let source = lines[line_idx + 1..end].join("\n");
                    if let Some((texture, _)) = kind.texture(ui.ctx(), &source, palette.text, body) {
                        let size = rich_content::fit(texture.size_vec2(), width, 460.0);
                        overlays.push(Overlay::Graphic { start: line_start_char, texture, size, inline: None });
                        let base = style_format(palette, settings, InlineStyle::default(), body, false, false, lh);
                        let hidden = hidden_fmt(&base, size.y + 8.0);
                        job.append(line, 0.0, hidden.clone());
                        job.append("\n", 0.0, hidden);
                        graphic_end = end + 1;
                        line_start_char += line_chars + 1;
                        continue;
                    }
                }
                if kind == Graphic::Math {
                    math_source_end = end + 1;
                }
            }

            let first_quote = line_idx == 0 || !lines[line_idx - 1].trim_start().starts_with('>');
            if live && first_quote {
                if let Some((kind, title)) = trimmed.strip_prefix('>')
                    .and_then(|quote| markdown::callout_header(quote.trim_start()))
                {
                    callout_end = line_idx + lines[line_idx..].iter()
                        .take_while(|line| line.trim_start().starts_with('>')).count();
                    let end = line_start_char + lines[line_idx..callout_end].iter()
                        .map(|line| line.chars().count() + 1).sum::<usize>() - 1;
                    overlays.push(Overlay::Callout {
                        start: line_start_char, end, first_line: line_idx, last_line: callout_end - 1, kind,
                        default_title: title.is_empty(), show_icon: !markers_visible,
                    });
                }
            }
        }

        if line_idx < graphic_end || line_idx < math_source_end {
            let mut format = style_format(palette, settings, InlineStyle::default(), body, false, false, lh);
            if line_idx < graphic_end {
                format = hidden_fmt(&format, 1.0);
                job.append(line, 0.0, format.clone());
            } else {
                format.font_id = font("Monospace", false, body * 0.9);
                append_text(&mut job, line, format.clone(), find, search_bg);
            }
            if !is_last {
                job.append("\n", 0.0, format);
            }
            line_start_char += line_chars + 1;
            continue;
        }

        if line_idx < callout_end {
            let quoted = trimmed[1..].trim_start();
            let header = markdown::callout_header(quoted)
                .filter(|_| matches!(overlays.last(), Some(Overlay::Callout { start, .. }) if *start == line_start_char));
            let base = style_format(palette, settings, InlineStyle::default(), body, header.is_some(), false, lh);
            let visible = header.map_or(quoted, |(_, title)| title);
            let prefix = &line[..line.len() - visible.len()];
            list_prefixes[line_idx] = prefix.chars().count();
            let start = line_start_char + prefix.chars().count();
            if markers_visible {
                append_text(&mut job, prefix, base.clone(), find, search_bg);
            } else {
                job.append(prefix, 0.0, hidden_fmt(&base, body * lh));
            }
            let mut padding = if markers_visible { 0.0 } else if header.is_some() { 38.0 } else { 18.0 };
            let mut token_start = start;
            for token in markdown::parse_inline_with_references(visible, true, Some(references)) {
                let mut format = style_format(palette, settings, token.style, body, header.is_some(), false, lh);
                let end = token_start + token.text.chars().count();
                let source_visible = link_source_visible(&token, start);
                if source_visible == Some(false) {
                    if let Some(target) = LinkTarget::from_token(&token) {
                        overlays.push(Overlay::Link { start: token_start, end, target });
                    }
                }
                if token.style.marker && !source_visible.unwrap_or(markers_visible) {
                    format = hidden_fmt(&format, body * lh);
                    job.append(&token.text, 0.0, format);
                } else {
                    job.append(&token.text, std::mem::take(&mut padding), format);
                }
                token_start = end;
            }
            if !is_last {
                job.append("\n", 0.0, base);
            }
            line_start_char += line_chars + 1;
            continue;
        }

        if continuation.is_none() && !in_code && line_idx >= table_end {
            table_visuals = None;
            if let Some((rows, alignment)) = markdown::table_rows(&lines, line_idx) {
                table_end = line_idx + rows.len() + 1;
                let rendered = table_rendered(line_start_char);
                overlays.push(Overlay::TableControl { start: line_start_char, rendered });
                if rendered {
                    table_visuals = Some((line_idx, line_start_char, rows, alignment));
                }
            }
        }
        if line_idx < table_end && table_visuals.is_none() {
            let format = style_format(palette, settings, InlineStyle::default(), body, false, false, lh);
            append_text(&mut job, line, format.clone(), find, search_bg);
            if !is_last {
                job.append("\n", 0.0, format);
            }
            line_start_char += line_chars + 1;
            continue;
        }
        if let Some((start, table_start, rows, alignment)) = &table_visuals {
            let offset = line_idx - start;
            let row = if offset == 1 {
                None
            } else {
                Some(TableRow::layout(ui, palette, settings, width, &rows[offset.saturating_sub(1)],
                    alignment, offset == 0, Some(references)))
            };
            let height = row.as_ref().map_or(1.0, |row| row.height);
            let base = style_format(palette, settings, InlineStyle::default(), body, false, false, lh);
            let hidden = hidden_fmt(&base, height);
            job.append(line, 0.0, hidden.clone());
            if !is_last {
                job.append("\n", 0.0, hidden);
            }
            if let Some(row) = row {
                overlays.push(Overlay::TableRow {
                    start: line_start_char,
                    source_end: line_start_char + line_chars
                        + if offset == 0 { lines[line_idx + 1].chars().count() + 1 } else { 0 },
                    table_start: *table_start,
                    row_index: offset.saturating_sub(1),
                    row,
                });
            }
            line_start_char += line_chars + 1;
            continue;
        }

        if !in_code && !leading_str.is_empty() {
            let fmt = style_format(
                palette,
                settings,
                InlineStyle::default(),
                body,
                false,
                false,
                lh,
            );
            if let Some((indent, advance)) = continuation {
                let spacer = wide_spacer_fmt(&fmt, advance / indent as f32, space_at_body, body, body * lh);
                job.append(&leading_str[..indent], 0.0, spacer);
                append_text(&mut job, &leading_str[indent..], fmt, find, search_bg);
                list_prefixes[line_idx] = leading_chars;
            } else if leading_str.bytes().all(|byte| matches!(byte, b' ' | b'\t'))
                && matches!(markdown::list_marker_len(trimmed), Some((_, "bullet")))
            {
                let spacer = wide_spacer_fmt(&fmt, body * 0.65, space_at_body, body, body * lh);
                job.append(leading_str, 0.0, spacer);
            } else {
                append_text(&mut job, leading_str, fmt, find, search_bg);
            }
        }

        let fence_run = continuation.is_none().then(|| markdown::fence_marker(trimmed)).flatten();
        let closes = in_code && fence_run.is_some_and(|(ch, len)| {
            ch == fence.0 && len >= fence.1 && trimmed[len..].trim().is_empty()
        });
        if (!in_code && fence_run.is_some()) || closes {
            if in_code && !leading_str.is_empty() {
                job.append(leading_str, 0.0, marker_fmt(palette, settings, body, lh));
            }
            let mut fmt = marker_fmt(palette, settings, body, code_lh);
            if !markers_visible {
                fmt = hidden_fmt(&fmt, body * code_lh);
            }
            append_text(&mut job, trimmed, fmt, find, search_bg);
            if in_code {
                // Leading whitespace was not appended for code lines.
                // Closing fences may be indented too.
                overlays.push(Overlay::CodeBlock {
                    start: code_start,
                    end: line_start_char + line_chars,
                });
            } else {
                fence = fence_run.unwrap();
                code_start = line_start_char;
                let language = trimmed[fence.1..].split_whitespace().next().unwrap_or("");
                highlighter = CodeHighlighter::new(language, palette.dark);
            }
            in_code = !in_code;
            if !is_last {
                job.append(
                    "\n",
                    0.0,
                    style_format(
                        palette,
                        settings,
                        InlineStyle::default(),
                        body,
                        false,
                        false,
                        code_lh,
                    ),
                );
            }
            line_start_char += line_chars + 1;
            continue;
        }

        if in_code {
            let mut fmt = style_format(
                palette,
                settings,
                InlineStyle::default(),
                body * 0.96,
                false,
                false,
                code_lh,
            );
            fmt.font_id = font("Monospace", false, body * 0.9);
            highlighter.append(&mut job, line, &fmt, find, search_bg);
            if !is_last {
                job.append(
                    "\n",
                    0.0,
                    style_format(
                        palette,
                        settings,
                        InlineStyle::default(),
                        body,
                        false,
                        false,
                        code_lh,
                    ),
                );
            }
            line_start_char += line_chars + 1;
            continue;
        }

        // An image alone on its line becomes the picture itself.
        if continuation.is_none() && !markers_visible {
            if let Some((_alt, src)) = parse_image_line(trimmed) {
                let path = image_path_for(&src);
                if let Some(size) = image_display_size(&path, width) {
                    let reserve = size.y + 8.0;
                    let mut fmt = style_format(
                        palette,
                        settings,
                        InlineStyle::default(),
                        body,
                        false,
                        false,
                        lh,
                    );
                    fmt = hidden_fmt(&fmt, reserve);
                    // Only the trimmed part: the leading whitespace was
                    // already laid out above, keeping the character map exact.
                    append_text(&mut job, trimmed, fmt, find, search_bg);
                    overlays.push(Overlay::Image {
                        start: line_start_char + leading_chars,
                        path: path.to_string_lossy().to_string(),
                        size,
                        active: false,
                    });
                    if !is_last {
                        job.append(
                            "\n",
                            0.0,
                            style_format(
                                palette,
                                settings,
                                InlineStyle::default(),
                                body,
                                false,
                                false,
                                lh,
                            ),
                        );
                    }
                    line_start_char += line_chars + 1;
                    continue;
                }
            }
        }

        let mut size = body;
        let mut bold = false;
        let mut italic = false;
        let mut prefix_len = 0usize;
        let mut prefix_kind = "";
        let mut heading = 0usize;
        let mut heading_lh = lh;

        // The first line is the title in Bear's editor; later headings use a
        // 1.125 modular scale from the theme resources.
        if first_non_empty == Some(line_idx) && is_title_line(trimmed) {
            size = body * 1.65;
            bold = true;
        }

        for n in (1..=6).filter(|_| continuation.is_none()) {
            if trimmed.starts_with(&format!("{} ", "#".repeat(n))) {
                heading = n;
                size = body * [1.65, 1.42, 1.25, 1.125, 1.0, 1.0][n - 1];
                bold = true;
                prefix_len = n + 1;
                prefix_kind = "heading";
                heading_lh = 1.3;
                break;
            }
        }

        if heading == 0 && continuation.is_none() {
            // One scanner decides the list kinds, so the layout and the
            // key rules below can never disagree about a marker's width.
            if let Some((marker_len, kind)) = markdown::list_marker_len(trimmed) {
                prefix_len = marker_len;
                prefix_kind = kind;
                list_prefixes[line_idx] = leading_chars + marker_len;
                if kind == "task" {
                    if let Some((done, _)) = markdown::parse_task(trimmed) {
                        overlays.push(Overlay::Checkbox {
                            bracket: line_start_char + leading_chars + 2,
                            state: line_start_char + leading_chars + 3,
                            done,
                            // On the live page the checkbox is always
                            // drawn and clickable — the caret on its
                            // line changes nothing (the person's rule).
                            active: !live,
                        });
                    }
                }
            } else if trimmed.starts_with('>') {
                prefix_len = 1;
                if trimmed.as_bytes().get(1) == Some(&b' ') {
                    prefix_len = 2;
                }
                prefix_kind = "quote";
                list_prefixes[line_idx] = leading_chars + prefix_len;
                overlays.push(Overlay::Quote {
                    start: line_start_char + leading_chars,
                    active: markers_visible,
                });
            } else if is_separator_line(trimmed) {
                prefix_kind = "rule";
                prefix_len = trimmed.chars().count();
                overlays.push(Overlay::Rule {
                    start: line_start_char + leading_chars,
                    width,
                    active: markers_visible,
                });
            }
        }

        // The prefix: raw when the line is revealed, drawn or hidden when
        // not. Headings are the exception: their `#` markers stay hidden
        // even on the touched line, and the level selector appears at the
        // left instead — the heading text never shifts (the original's
        // header-icon design: the icon replaces the markup, so the title
        // reads clean). On the live page, list markers are the same kind
        // of exception: bullets, numbers and tasks stay drawn even on the
        // touched line — the original's markers are attachment cells
        // (MDUnorderedListTextAttachment, MDOrderedListTextAttachment,
        // MDTaskTextAttachment), not text, so no selection can turn them
        // back into code. The person's rule: go on a bullet list and you
        // keep editing it visually; a checkbox is flagged with the mouse
        // and never shows its brackets.
        let stays_drawn = prefix_kind == "heading"
            || (live && matches!(prefix_kind, "bullet" | "task" | "number"));
        if prefix_len > 0 && prefix_len <= trimmed.chars().count() {
            let prefix: String = trimmed.chars().take(prefix_len).collect();

            if markers_visible && !stays_drawn {
                let mut fmt = marker_fmt(palette, settings, size, if heading > 0 { heading_lh } else { lh });
                if prefix_kind == "bullet" || prefix_kind == "number" || prefix_kind == "task" {
                    fmt.color = palette.accent;
                }
                append_text(&mut job, &prefix, fmt, find, search_bg);
            } else {
                match prefix_kind {
                    "heading" => {
                        let start = line_start_char + leading_chars;
                        overlays.push(Overlay::HeadingMarker { start, end: start + prefix_len });
                        let fmt = hidden_fmt(
                            &marker_fmt(palette, settings, size, heading_lh),
                            size * heading_lh,
                        );
                        job.append(&prefix, 0.0, fmt);
                    }
                    "bullet" => {
                        // The markers vanish; the space widens into the
                        // disc's column and a round accent disc is painted
                        // over it (the overlay pass), like
                        // MDUnorderedListTextAttachment's drawn disc.
                        let base = marker_fmt(palette, settings, size, lh);
                        let head: String = prefix.chars().take(1).collect();
                        job.append(&head, 0.0, hidden_fmt(&base, size * lh));
                        let column = size * BULLET_COLUMN_EM;
                        let tail: String = prefix.chars().skip(1).collect();
                        job.append(
                            &tail,
                            0.0,
                            wide_spacer_fmt(&base, column, space_at_body, body, size * lh),
                        );
                        overlays.push(Overlay::Bullet {
                            start: line_start_char + leading_chars,
                            level: leading / 2,
                            // Always drawn on the live page, touched line
                            // or not — a bullet is never text there.
                            active: !live,
                        });
                    }
                    "task" => {
                        // The brackets vanish; the checkbox is painted over
                        // the `[` slot by the overlay pass, and the one
                        // space after `]` widens to give it a column.
                        let base = style_format(
                            palette,
                            settings,
                            InlineStyle::default(),
                            size,
                            false,
                            false,
                            lh,
                        );
                        let head: String = prefix.chars().take(5).collect();
                        job.append(&head, 0.0, hidden_fmt(&base, size * lh));
                        let tail: String = prefix.chars().skip(5).collect();
                        if !tail.is_empty() {
                            let sz = (size * 1.05).min(17.0).max(11.0);
                            let column = sz + size * 0.42;
                            job.append(
                                &tail,
                                0.0,
                                wide_spacer_fmt(&base, column, space_at_body, body, size * lh),
                            );
                        }
                    }
                    "quote" => {
                        // The `>` vanishes; a bar is painted at the line's
                        // left edge, like Bear's block quote.
                        let base = style_format(
                            palette,
                            settings,
                            InlineStyle::default(),
                            size,
                            false,
                            false,
                            lh,
                        );
                        let head: String = prefix.chars().take(1).collect();
                        job.append(&head, 0.0, hidden_fmt(&base, size * lh));
                        let tail: String = prefix.chars().skip(1).collect();
                        if !tail.is_empty() {
                            job.append(&tail, 0.0, spacer_fmt(&base));
                        }
                    }
                    "number" => {
                        // Numbers stay visible: the order is information.
                        let mut fmt = style_format(
                            palette,
                            settings,
                            InlineStyle::default(),
                            size * 0.92,
                            false,
                            false,
                            lh,
                        );
                        fmt.color = palette.accent;
                        job.append(&prefix, 0.0, fmt);
                    }
                    "rule" => {
                        let fmt = hidden_fmt(&marker_fmt(palette, settings, size, lh), size * lh);
                        job.append(&prefix, 0.0, fmt);
                    }
                    _ => {
                        let fmt = hidden_fmt(&marker_fmt(palette, settings, size, lh), size * lh);
                        job.append(&prefix, 0.0, fmt);
                    }
                }
            }
        }

        if line.ends_with("  ") {
            list_break = continuation.or_else(|| {
                if !matches!(prefix_kind, "bullet" | "number" | "task") {
                    return None;
                }
                let mut sections = job.sections[prefix_sections..].to_vec();
                let start = sections.first()?.byte_range.start;
                for section in &mut sections {
                    section.byte_range = section.byte_range.start - start..section.byte_range.end - start;
                }
                let prefix = egui::text::LayoutJob {
                    text: job.text[start..].to_owned(), sections, ..Default::default()
                };
                let advance = ui.fonts_mut(|fonts| fonts.layout_job(prefix)).size().x;
                Some((leading + prefix_len, advance))
            });
        }

        let rest = if prefix_len > 0 && prefix_len <= trimmed.chars().count() {
            let r: String = trimmed.chars().skip(prefix_len).collect();
            r
        } else {
            trimmed.to_string()
        };
        let line_references = Some(references).filter(|_| markdown::reference_definition(trimmed).is_none());
        let tokens = markdown::parse_inline_with_references(&rest, true, line_references);
        let line_content = line_start_char + leading_chars + prefix_len;
        let raw_math = math_selection
            .filter(|&(a, b)| a < b && a >= line_content && b <= line_start_char + line_chars)
            .and_then(|(a, b)| {
                let mut start = line_content;
                tokens.iter().find_map(|token| {
                    let end = start + token.text.chars().count();
                    let range = (token.style.math && a >= start.saturating_sub(1) && b <= end + 1)
                        .then(|| start.saturating_sub(1)..end + 1);
                    start = end;
                    range
                })
            });
        let mut token_char = 0usize;
        let base_italic = italic || prefix_kind == "quote";
        let line_lh = if heading > 0 || (first_non_empty == Some(line_idx) && heading == 0) {
            heading_lh
        } else {
            lh
        };
        for token in tokens {
            let mut fmt = style_format(
                palette,
                settings,
                token.style,
                size,
                bold,
                base_italic,
                line_lh,
            );
            let token_start = line_content + token_char;
            let link_source_visible = link_source_visible(&token, line_content);
            if link_source_visible == Some(false) {
                if let Some(target) = LinkTarget::from_token(&token) {
                    overlays.push(Overlay::Link {
                        start: token_start, end: token_start + token.text.chars().count(), target,
                    });
                }
            }
            if token.style.tag && !token.style.marker {
                fmt.background = Color32::TRANSPARENT;
                overlays.push(Overlay::Tag {
                    start: token_start,
                    end: token_start + token.text.chars().count(),
                });
            }
            if token.style.math && !markers_visible
                && !raw_math.as_ref().is_some_and(|range| range.contains(&token_start))
            {
                if let Some((start, texture, size, ascent)) =
                    append_inline_graphic(ui, &mut job, &token.text, &fmt, palette.text, token_start)
                {
                    let source_chars = token.text.chars().count();
                    overlays.push(Overlay::Graphic { start, texture, size, inline: Some(InlineMath { ascent, source_chars }) });
                    token_char += source_chars;
                    continue;
                }
            }
            if token.style.footnote {
                let is_definition = markdown::footnote_definition(trimmed)
                    .is_some_and(|(id, _)| id == token.text);
                fmt.color = palette.accent;
                if !markers_visible {
                    fmt.font_id.size *= 0.8;
                    fmt.valign = Align::TOP;
                }
                overlays.push(Overlay::Footnote {
                    start: token_start, end: token_start + token.text.chars().count(),
                    label: token.text.clone(), is_definition,
                });
            }
            if (heading > 0 || first_non_empty == Some(line_idx)) && !token.style.marker {
                fmt.color = palette.heading();
            }
            if token.style.marker && !link_source_visible.unwrap_or(markers_visible) {
                // Inline markers: hidden entirely (links keep just their
                // title, emphasis its text).
                let hidden = hidden_fmt(&fmt, size * line_lh);
                if let Some(range) = &raw_math {
                    let from = range.start.saturating_sub(token_start);
                    let to = range.end.saturating_sub(token_start).min(token.text.chars().count());
                    if from < to {
                        let a = char_to_byte(&token.text, from).unwrap_or(0);
                        let b = char_to_byte(&token.text, to).unwrap_or(token.text.len());
                        append_text(&mut job, &token.text[..a], hidden.clone(), find, search_bg);
                        append_text(&mut job, &token.text[a..b], fmt, find, search_bg);
                        append_text(&mut job, &token.text[b..], hidden, find, search_bg);
                        token_char += token.text.chars().count();
                        continue;
                    }
                }
                fmt = hidden;
            }
            append_text(&mut job, &token.text, fmt, find, search_bg);
            token_char += token.text.chars().count();
        }

        if !is_last {
            let newline_fmt = style_format(
                palette,
                settings,
                InlineStyle::default(),
                body,
                false,
                false,
                lh,
            );
            job.append("\n", 0.0, newline_fmt);
        }
        line_start_char += line_chars + 1;
    }

    if in_code {
        overlays.push(Overlay::CodeBlock { start: code_start, end: total_chars });
    }
    crate::emoji::prepare(&mut job);
    let mut galley = layout_markdown_job(ui, job);
    let layout = Arc::make_mut(&mut galley);
    wrap_list_continuations(ui, layout, &list_prefixes);
    block_spacing(layout, text, settings, overlays);
    hide_inline_math_glyphs(layout, overlays);
    galley
}

/// Keep lexer state across lines (multiline strings and comments), but reset
/// it for each fenced block. Syntax definitions and themes load once.
struct CodeHighlighter {
    inner: syntect::easy::HighlightLines<'static>,
    dark: bool,
}

fn code_syntaxes() -> &'static syntect::parsing::SyntaxSet {
    static SYNTAXES: OnceLock<syntect::parsing::SyntaxSet> = OnceLock::new();
    SYNTAXES.get_or_init(syntect::parsing::SyntaxSet::load_defaults_nonewlines)
}

impl CodeHighlighter {
    fn new(language: &str, dark: bool) -> Self {
        static THEMES: OnceLock<syntect::highlighting::ThemeSet> = OnceLock::new();
        let syntaxes = code_syntaxes();
        let themes = THEMES.get_or_init(syntect::highlighting::ThemeSet::load_defaults);
        let language = match language {
            "js" => "javascript", "ts" | "typescript" => "javascript",
            "sh" | "shell" => "bash", "py" => "python", other => other,
        };
        let syntax = syntaxes.find_syntax_by_token(language)
            .unwrap_or_else(|| syntaxes.find_syntax_plain_text());
        let theme = &themes.themes[if dark { "base16-ocean.dark" } else { "InspiredGitHub" }];
        Self { inner: syntect::easy::HighlightLines::new(syntax, theme), dark }
    }

    fn append(&mut self, job: &mut egui::text::LayoutJob, line: &str,
        base: &egui::TextFormat, find: Option<&str>, search_bg: Color32) {
        let syntaxes = code_syntaxes();
        match self.inner.highlight_line(line, syntaxes) {
            Ok(spans) => for (style, text) in spans {
                let mut fmt = base.clone();
                let c = style.foreground;
                fmt.color = if self.dark {
                    // Clearer token separation than the muted stock Ocean
                    // palette, especially on the code block's lighter paper.
                    let (r,g,b) = match (c.r,c.g,c.b) {
                        (143,161,179) => (117,189,216),
                        (180,142,173) => (208,169,224),
                        (163,190,140) => (184,216,139),
                        (208,135,112) => (246,166,109),
                        (191,97,106) => (235,137,148),
                        (150,181,180) => (140,212,207),
                        (101,115,126) => (166,177,188),
                        (192,197,206) => (225,229,234),
                        rgb => rgb,
                    };
                    Color32::from_rgb(r,g,b)
                } else {
                    // InspiredGitHub's pale comments lose contrast on our code background.
                    match (c.r, c.g, c.b) {
                        (150, 152, 150) => Color32::from_rgb(100, 108, 116),
                        _ => Color32::from_rgb(c.r, c.g, c.b),
                    }
                };
                append_text(job, text, fmt, find, search_bg);
            },
            Err(_) => append_text(job, line, base.clone(), find, search_bg),
        }
    }
}

/// Toggle a section's fold. When a fold hides the caret's line, the
/// caret moves to the end of the anchor line — the original "moves it
/// near the header" — so it never sits in text that is no longer shown.
#[allow(clippy::too_many_arguments)]
fn toggle_fold_at(
    ui: &mut Ui,
    body: &str,
    folds: &mut BTreeSet<usize>,
    anchor: usize,
    secs: &[fold::Section],
    editor_id: egui::Id,
    caret_char: Option<usize>,
    proj: &fold::Projection,
    full_lines: &[&str],
) {
    if !folds.remove(&anchor) {
        folds.insert(anchor);
    }
    if !folds.contains(&anchor) {
        return;
    }
    let Some(sec) = secs.iter().find(|s| s.anchor == anchor) else {
        return;
    };
    let Some(c) = caret_char else {
        return;
    };
    let full_c = proj.full_char(c);
    // The full line the caret sits on.
    let mut line_idx = 0usize;
    let mut acc = 0usize;
    for (i, l) in full_lines.iter().enumerate() {
        if acc <= full_c {
            line_idx = i;
        } else {
            break;
        }
        acc += l.chars().count() + 1;
    }
    if line_idx <= sec.anchor || line_idx >= sec.end {
        return;
    }
    // Move the caret to the anchor line's end, in the new bound space.
    let new_proj = fold::project(body, folds);
    if let Some(pl) = new_proj.proj_line_of_full(anchor) {
        let end = new_proj.line_start[pl] + full_lines[anchor].chars().count();
        if let Some(mut st) = egui::widgets::text_edit::TextEditState::load(ui.ctx(), editor_id) {
            st.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(end),
                egui::text::CCursor::new(end),
            )));
            st.store(ui.ctx(), editor_id);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkTarget {
    Wiki(String),
    Web(String),
    Heading(String),
    Attachment(String),
    #[cfg(feature = "excalidraw")]
    Drawing(String),
}

impl LinkTarget {
    fn from_token(token: &markdown::Token) -> Option<Self> {
        let target = token.url.as_ref()?;
        if token.style.wiki_link {
            (!target.is_empty()).then(|| Self::Wiki(target.clone()))
        } else if let Some(fragment) = target.strip_prefix('#') {
            if fragment.is_empty() || fragment.contains(['&', '=', '+']) {
                return None;
            }
            let (anchor, _) = url::form_urlencoded::parse(fragment.as_bytes()).next()?;
            Some(Self::Heading(anchor.into_owned()))
        } else if crate::attachments::owner(target).is_some() {
            Some(Self::Attachment(target.clone()))
        } else {
            let url = url::Url::parse(target).ok()?;
            (matches!(url.scheme(), "http" | "https" | "mailto" | "boar")
                || markdown::is_vscode_file_url(&url))
                .then(|| Self::Web(url.into()))
        }
    }
}

#[derive(Default)]
pub struct EditorResult {
    pub changed: bool,
    pub cursor: Option<(usize, usize)>,
    pub selection_drag_y: Option<f32>,
    pub link: Option<LinkTarget>,
    pub clipboard_error: Option<String>,
    pub source_caret: Option<usize>,
    pub clicked_caret: bool,
    pub jumped_to_heading: bool,
    pub link_caret: Option<usize>,
}

pub fn jump_to_source(ctx: &egui::Context, note_id: &str, range: (usize, usize), center: bool) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::new(("source-jump", note_id)), (range, center)));
    ctx.request_repaint();
}

fn take_source_jump(ctx: &egui::Context, note_id: &str) -> Option<((usize, usize), bool)> {
    ctx.data_mut(|data| data.remove_temp(egui::Id::new(("source-jump", note_id))))
}

fn source_line(text: &str, caret: usize) -> usize {
    text.chars().take(caret).filter(|ch| *ch == '\n').count()
}

pub(crate) fn clipboard_paste_event() -> egui::Event {
    if let Ok(text) = arboard::Clipboard::new().and_then(|mut clipboard| clipboard.get_text()) {
        if !text.is_empty() {
            return egui::Event::Paste(text.replace("\r\n", "\n"));
        }
    }
    egui::Event::Key {
        key: egui::Key::Paste,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

fn image_paste_requested(events: &[egui::Event]) -> bool {
    events.iter().any(|event| {
        let egui::Event::Key { key, pressed, modifiers, .. } = event else { return false };
        if *pressed && *key == egui::Key::Paste {
            return true;
        }
        if cfg!(target_os = "macos") {
            return false;
        }
        // egui-winit consumes the key press even when its text clipboard is empty.
        !pressed && (*key == egui::Key::Paste
            || (*key == egui::Key::V && modifiers.command)
            || (cfg!(target_os = "windows") && *key == egui::Key::Insert && modifiers.shift))
    })
}

fn clipboard_image_markdown(id: &str) -> Result<Option<String>, String> {
    let mut clipboard = arboard::Clipboard::new().map_err(|error| error.to_string())?;
    // Text paste is already handled by egui on the key press.
    if clipboard.get_text().is_ok_and(|text| !text.is_empty()) {
        return Ok(None);
    }
    let image = match clipboard.get_image() {
        Ok(image) => image,
        Err(arboard::Error::ContentNotAvailable) => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    let width = u32::try_from(image.width).map_err(|error| error.to_string())?;
    let height = u32::try_from(image.height).map_err(|error| error.to_string())?;
    let image = image::RgbaImage::from_raw(width, height, image.bytes.into_owned())
        .ok_or("Invalid clipboard image.")?;
    let name = crate::attachments::new_path(id, "png")?;
    let root = crate::model::data_dir();
    let assets = root.join("assets").join(id);
    std::fs::create_dir_all(&assets).map_err(|error| error.to_string())?;
    let mut file = tempfile::NamedTempFile::new_in(&assets).map_err(|error| error.to_string())?;
    image.write_to(file.as_file_mut(), image::ImageFormat::Png).map_err(|error| error.to_string())?;
    file.persist_noclobber(root.join(&name)).map_err(|error| error.to_string())?;
    Ok(Some(name))
}

fn copy_image_to_clipboard(path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let rgba = image::ImageReader::open(path)?.decode()?.into_rgba8();
    arboard::Clipboard::new()?.set_image(arboard::ImageData {
        width: rgba.width() as usize,
        height: rgba.height() as usize,
        bytes: rgba.into_raw().into(),
    })?;
    Ok(())
}

#[derive(Debug)]
struct TerminalCode {
    fence: (char, usize),
    opening: usize,
    last_content_end: usize,
    closing: Option<(usize, usize)>,
}

/// Only a code block followed by whitespace can own the end of the page.
/// All offsets are characters, just like TextEdit's cursor.
fn terminal_code(text: &str) -> Option<TerminalCode> {
    let mut block: Option<TerminalCode> = None;
    let mut offset = 0;
    let lines: Vec<_> = text.split('\n').collect();
    let mut math_end = 0;
    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        let len = line.chars().count();
        if index < math_end {
            offset += len + 1;
            continue;
        }
        if !block.as_ref().is_some_and(|block| block.closing.is_none()) {
            if let Some(end) = markdown::math_block_end(&lines, index) {
                math_end = end + 1;
                block = None;
                offset += len + 1;
                continue;
            }
        }
        let marker = markdown::fence_marker(trimmed);
        match block.as_mut() {
            Some(b) if b.closing.is_none() => {
                if marker.is_some_and(|(ch, n)| {
                    ch == b.fence.0 && n >= b.fence.1 && trimmed[n..].trim().is_empty()
                }) {
                    b.closing = Some((offset, offset + len));
                } else {
                    b.last_content_end = offset + len;
                }
            }
            _ => {
                if let Some(fence) = marker {
                    block = Some(TerminalCode {
                        fence, opening: offset, last_content_end: offset + len, closing: None,
                    });
                } else if !trimmed.is_empty() {
                    block = None;
                }
            }
        }
        offset += len + 1;
    }
    block
}

fn can_leave_code_down(text: &str, caret: usize) -> bool {
    let Some(block) = terminal_code(text) else { return false };
    match block.closing {
        Some((start, end)) => caret == block.last_content_end || (start..=end).contains(&caret),
        None => caret == text.chars().count() && caret > block.opening,
    }
}

/// Explicitly leaving an unfinished fence closes it first. Ordinary Return
/// inside code still inserts code; no note is repaired merely by opening it.
fn leave_terminal_code(text: &mut String) -> Option<usize> {
    let block = terminal_code(text)?;
    if block.closing.is_none() {
        if !text.ends_with('\n') { text.push('\n'); }
        text.extend(std::iter::repeat(block.fence.0).take(block.fence.1));
        text.push_str("\n\n");
    } else {
        let trailing = text.chars().rev().take_while(|c| *c == '\n').count();
        for _ in trailing..2 { text.push('\n'); }
    }
    Some(text.chars().count())
}

fn store_caret(ctx: &egui::Context, editor_id: egui::Id, caret: usize) {
    store_selection(ctx, editor_id, (caret, caret));
}

fn store_selection(ctx: &egui::Context, editor_id: egui::Id, selection: (usize, usize)) {
    let mut state = egui::widgets::text_edit::TextEditState::load(ctx, editor_id)
        .unwrap_or_default();
    state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
        egui::text::CCursor::new(selection.0), egui::text::CCursor::new(selection.1),
    )));
    state.store(ctx, editor_id);
}

fn record_editor_undo(ctx: &egui::Context, editor_id: egui::Id, before: String) {
    let mut state = egui::widgets::text_edit::TextEditState::load(ctx, editor_id).unwrap_or_default();
    let mut undoer = state.undoer();
    let selection = state.cursor.char_range().unwrap_or_else(||
        egui::text::CCursorRange::one(egui::text::CCursor::new(0)));
    undoer.add_undo(&(selection, before));
    state.set_undoer(undoer);
    state.store(ctx, editor_id);
}

fn leave_code_with_undo(ctx: &egui::Context, editor_id: egui::Id, text: &mut String) -> Option<usize> {
    terminal_code(text)?;
    let mut state = egui::widgets::text_edit::TextEditState::load(ctx, editor_id).unwrap_or_default();
    let selection = state.cursor.char_range().unwrap_or_else(||
        egui::text::CCursorRange::one(egui::text::CCursor::new(text.chars().count())));
    let mut undoer = state.undoer();
    undoer.add_undo(&(selection, text.clone()));
    state.set_undoer(undoer);
    state.store(ctx, editor_id);
    leave_terminal_code(text)
}

fn editor_menu_row(ui: &mut Ui, palette: &Palette, label: &str, shortcut: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(crate::theme::MENU_WIDTH, crate::theme::MENU_ROW_HEIGHT), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    if response.hovered() || response.has_focus() {
        ui.painter()
            .rect_filled(rect.shrink2(Vec2::new(0.0, 1.0)), 4, palette.selection);
    }
    ui.painter().text(
        Pos2::new(rect.left() + 9.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.0),
        palette.text,
    );
    if !shortcut.is_empty() {
        ui.painter().text(
            Pos2::new(rect.right() - 9.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            shortcut,
            FontId::proportional(11.5),
            palette.text_secondary,
        );
    }
    response
}

fn heading_menu_row(
    ui: &mut Ui, palette: &Palette, label: &str, shortcut: &str,
    checked: bool, level: Option<usize>,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(crate::theme::MENU_WIDTH, crate::theme::MENU_ROW_HEIGHT), Sense::click());
    let text_color = if ui.is_enabled() { palette.text } else { palette.text_tertiary };
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    let painter = ui.painter();
    if response.hovered() || response.has_focus() {
        painter.rect_filled(rect.shrink2(Vec2::new(0.0, 1.0)), 4, palette.selection);
    }
    if checked {
        crate::icons::paint(painter, Rect::from_center_size(
            Pos2::new(rect.left() + 10.0, rect.center().y), Vec2::splat(11.0)),
            crate::icons::Icon::Check, palette.text);
    }
    if let Some(level) = level {
        let icon = Rect::from_center_size(
            Pos2::new(rect.left() + 25.0, rect.center().y), Vec2::new(9.0, 10.0));
        painter.rect_stroke(icon, 1, Stroke::new(1.0, palette.text_secondary), egui::StrokeKind::Inside);
        painter.text(icon.center(), egui::Align2::CENTER_CENTER, level.to_string(),
            FontId::proportional(7.5), palette.text);
    }
    painter.text(Pos2::new(rect.left() + if level.is_some() { 38.0 } else { 20.0 }, rect.center().y),
        egui::Align2::LEFT_CENTER, label, FontId::proportional(13.0), text_color);
    painter.text(Pos2::new(rect.right() - 9.0, rect.center().y),
        egui::Align2::RIGHT_CENTER, shortcut, FontId::proportional(12.0), palette.text_secondary);
    response
}

pub fn focus_table_cell(ctx: &egui::Context, note: &Note, target: TableTarget) {
    if let Some(table) = TableEditor::new(note, target) {
        ctx.data_mut(|data| data.insert_temp(egui::Id::new(("inline-table", &note.id)), Some(table)));
        ctx.request_repaint();
    }
}

pub fn clear_table_cell(ctx: &egui::Context, note_id: &str, locked: bool) {
    let id = egui::Id::new(("inline-table", note_id));
    ctx.data_mut(|data| {
        data.remove::<Option<TableEditor>>(id);
        if locked {
            data.remove::<TableViews>(id.with("views"));
        }
    });
}

fn table_cell_id(editor_id: egui::Id, table: &TableEditor) -> egui::Id {
    editor_id.with(("table-cell", table.start, table.row, table.column))
}

pub fn source_selection(ctx: &egui::Context, note: &Note) -> Result<std::ops::Range<usize>, String> {
    let editor_id = egui::Id::new(("note-editor", note.id.as_str()));
    let table_id = egui::Id::new(("inline-table", &note.id));
    if ctx.data(|data| data.get_temp::<Option<TableEditor>>(table_id)).flatten()
        .is_some_and(|table| table.matches(note)
            && (table.focus_cell || ctx.memory(|memory| memory.has_focus(table_cell_id(editor_id, &table)))))
    {
        return Err("Use Show Markdown in the table menu to select its source.".into());
    }
    TextEdit::load_state(ctx, editor_id)
        .and_then(|state| state.cursor.char_range())
        .map(|range| range.as_sorted_char_range())
        .ok_or_else(|| "Place the cursor in the Markdown editor first.".into())
}

#[derive(Clone, Default)]
struct TableViews {
    body: String,
    overrides: BTreeMap<usize, bool>,
}

impl TableViews {
    fn rebase(&mut self, body: &str) {
        if self.overrides.is_empty() || self.body == body {
            return;
        }
        let prefix = self.body.chars().zip(body.chars())
            .take_while(|(a, b)| a == b).count();
        let old_len = self.body.chars().count();
        let new_len = body.chars().count();
        let suffix = self.body.chars().rev().zip(body.chars().rev())
            .take(old_len.min(new_len) - prefix)
            .take_while(|(a, b)| a == b).count();
        self.overrides = std::mem::take(&mut self.overrides).into_iter()
            .filter_map(|(start, rendered)| {
                let start = if start >= old_len - suffix {
                    start + new_len - old_len
                } else if start <= prefix {
                    start
                } else {
                    return None;
                };
                let byte = char_to_byte(body, start).unwrap_or(body.len());
                let line_start = body[..byte].rfind('\n').map_or(0, |end| end + 1);
                Some((start - body[line_start..byte].chars().count(), rendered))
            }).collect();
        self.body = body.to_owned();
    }
}

pub struct FormatResult {
    pub cursor: (usize, usize),
    pub table: bool,
    pub changed: bool,
}

pub fn format_note(
    ctx: &egui::Context,
    note: &mut Note,
    folds: &mut BTreeSet<usize>,
    selection: (usize, usize),
    kind: crate::formatting::FormatKind,
) -> FormatResult {
    let id = egui::Id::new(("note-editor", note.id.as_str()));
    let before = fold::project(&note.body, folds);
    let source_selection = (before.full_char(selection.0), before.full_char(selection.1));
    let original = note.body.clone();
    let mut updated = original.clone();
    let (source_cursor, table) = crate::formatting::edit(&mut updated, source_selection, kind);
    let changed = updated != original;
    let mut cursor = selection;
    if changed {
        fold::apply_edit(&mut note.body, &original, &updated, &fold::identity(&original), folds, None);
        let after = fold::project(&note.body, folds);
        let (undo_text, undo_cursor);
        if before.is_identity() {
            cursor = source_cursor;
            (undo_text, undo_cursor) = (before.text, source_selection);
        } else {
            let mut visible = before.text.clone();
            let (visible_cursor, _) = crate::formatting::edit(&mut visible, selection, kind);
            let crosses_fold = source_selection.0.abs_diff(source_selection.1) != selection.0.abs_diff(selection.1);
            if visible == after.text && !crosses_fold {
                cursor = visible_cursor;
                (undo_text, undo_cursor) = (before.text, selection);
            } else {
                // Undo must include the same source that formatting changed.
                folds.clear();
                cursor = source_cursor;
                (undo_text, undo_cursor) = (original, source_selection);
            }
        }
        store_selection(ctx, id, undo_cursor);
        record_editor_undo(ctx, id, undo_text);
        note.touch();
    }
    store_selection(ctx, id, cursor);
    if let Some(start) = table {
        let views_id = egui::Id::new(("inline-table", &note.id)).with("views");
        ctx.data_mut(|data| {
            let mut views = data.remove_temp::<TableViews>(views_id).unwrap_or_default();
            views.rebase(&note.body);
            views.body.clone_from(&note.body);
            views.overrides.insert(start, true);
            data.insert_temp(views_id, views);
        });
        focus_table_cell(ctx, note, TableTarget { start, row: 0, column: 0 });
    } else {
        clear_table_cell(ctx, &note.id, false);
        ctx.memory_mut(|memory| memory.request_focus(id));
    }
    ctx.request_repaint();
    FormatResult { cursor, table: table.is_some(), changed }
}

pub fn show_editor(
    ui: &mut Ui,
    note: &mut Note,
    settings: &Settings,
    palette: &Palette,
    id_salt: &str,
    focus: bool,
    find: Option<&str>,
    cursor_hint: (usize, usize),
    read_only: bool,
    images: &mut ImageCache,
    folds: &mut BTreeSet<usize>,
) -> EditorResult {
    let mut changed = false;
    let mut clipboard_error = None;
    let mut delete_image = None;
    let mut link = None;
    let mut link_caret = None;
    let mut overlays: Vec<Overlay> = Vec::new();
    let mut cursor: Option<(usize, usize)>;
    let selection_drag_y;
    let editable = !read_only;
    let mut table_target = None;
    let clicked_caret;
    let editor_id = egui::Id::new(("note-editor", id_salt));
    let table_id = egui::Id::new(("inline-table", &note.id));
    let views_id = table_id.with("views");
    let mut views = ui.ctx().data_mut(|data| data.remove_temp::<TableViews>(views_id))
        .unwrap_or_default();
    views.rebase(&note.body);
    let mut view_toggle = None;
    let mut table = ui.ctx().data_mut(|data| data.remove_temp::<Option<TableEditor>>(table_id))
        .flatten()
        .filter(|table| editable && table.matches(note));
    let inline_focus = table.as_ref().is_some_and(|table| {
        table.focus_cell || ui.memory(|memory| memory.has_focus(table_cell_id(editor_id, table)))
    });
    let paste_id = editor_id.with("context-paste");
    if let Some(event) = ui.ctx().data_mut(|data| data.remove_temp::<Option<egui::Event>>(paste_id).flatten()) {
        if editable && !inline_focus {
            ui.memory_mut(|memory| memory.request_focus(editor_id));
            ui.input_mut(|input| input.events.push(event));
        }
    }
    if editable && !note.encrypted && !note.trashed && !inline_focus
        && ui.memory(|memory| memory.has_focus(editor_id))
        && ui.input(|input| image_paste_requested(&input.events))
    {
        match clipboard_image_markdown(&note.id) {
            Ok(Some(path)) => {
                let markdown = format!("\n\n![Image]({path})\n\n");
                note.attachments.insert(path, Default::default());
                ui.input_mut(|input| input.events.push(egui::Event::Paste(markdown)));
            }
            Ok(None) => {}
            Err(error) => clipboard_error = Some(format!("Could not paste the image: {error}")),
        }
    }
    let mut table_changed = false;
    let mut table_tab = None;
    let mut table_menu = None;
    let mouse_caret_id = editor_id.with("mouse-caret");
    let (pressed, released, clicked, multi_click, held, dragging, pointer, keyboard_input) = ui.input(|input| {
        let pointer = &input.pointer;
        let button = egui::PointerButton::Primary;
        (pointer.button_pressed(button), pointer.button_released(button),
            pointer.button_clicked(button),
            pointer.button_double_clicked(button) || pointer.button_triple_clicked(button),
            pointer.button_down(button),
            pointer.is_decidedly_dragging(), pointer.interact_pos(),
            input.events.iter().any(|event| matches!(event,
                egui::Event::Key { pressed: true, .. } | egui::Event::Text(_))))
    });
    if pressed {
        ui.ctx().data_mut(|data| data.insert_temp(mouse_caret_id, true));
    } else if keyboard_input {
        ui.ctx().data_mut(|data| data.insert_temp(mouse_caret_id, false));
    }
    let mouse_caret = ui.ctx().data(|data| data.get_temp::<bool>(mouse_caret_id).unwrap_or(false));
    let hidden = (usize::MAX, usize::MAX);
    let previous_layout_id = editor_id.with("displayed-markdown-caret");
    let click_layout_id = editor_id.with("clicked-markdown-caret");
    let pointer_gesture = pressed || held || released;
    let editor_focused = !inline_focus && ui.memory(|m| m.has_focus(editor_id));
    let (mut layout_cursor, mut math_selection) = if pointer_gesture {
        // Keep the text geometry the pointer was aimed at until the gesture ends.
        ui.ctx().data(|data| {
            let previous = data.get_temp(previous_layout_id).unwrap_or((hidden, None));
            if multi_click {
                // The first click may have revealed markers before the second press.
                data.get_temp(click_layout_id).unwrap_or(previous)
            } else {
                previous
            }
        })
    } else {
        let caret = if !editor_focused || mouse_caret { hidden } else { cursor_hint };
        (caret, (editor_focused && cursor_hint.0 < cursor_hint.1).then_some(cursor_hint))
    };
    // TextEdit gives some formatting shortcuts its own editing commands.
    let format_shortcut = (editable && !inline_focus && ui.memory(|memory| memory.has_focus(editor_id)))
        .then(|| take_format_shortcut(ui)).flatten();
    let link_press_id = editor_id.with("link-press");
    let mut link_press = ui.ctx().data_mut(|data| data.remove_temp::<Option<(egui::Id, LinkTarget)>>(link_press_id)).flatten();
    if pressed || dragging {
        link_press = None;
    }

    // While sections are folded the editor binds a projection of the
    // note (the folded lines removed) and every change made through it
    // is spliced back into the full text; with no folds the projection
    // is the identity and the note's own text is bound, untouched.
    let source_jump = take_source_jump(ui.ctx(), id_salt);
    if let Some(((start, end), _)) = source_jump.filter(|_| !folds.is_empty()) {
        let start = source_line(&note.body, start);
        let end = source_line(&note.body, end);
        let lines: Vec<_> = note.body.split('\n').collect();
        for section in fold::sections(&lines) {
            if section.start <= end && start < section.end {
                folds.remove(&section.anchor);
            }
        }
    }
    let mut cursor_hint = cursor_hint;
    let mut proj = fold::project(&note.body, folds);
    if editable && !inline_focus && source_jump.is_none()
        && ui.memory(|m| m.has_focus(editor_id))
        && ui.input(|input| input.key_pressed(egui::Key::Tab))
    {
        let shift = ui.input(|input| input.modifiers.shift);
        let modifiers = if shift { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE };
        let selection = TextEdit::load_state(ui.ctx(), editor_id)
            .and_then(|state| state.cursor.char_range())
            .map_or(cursor_hint, |range| (range.secondary.index, range.primary.index));
        let source = (proj.full_char(selection.0), proj.full_char(selection.1));
        if let Some((updated, source_cursor)) = indent_lines(&note.body, source, shift) {
            if ui.input_mut(|input| input.consume_key(modifiers, egui::Key::Tab)) && updated != note.body {
                let mut undo = (note.body.clone(), source);
                let mut next = source_cursor;
                let mut after = fold::project(&updated, folds);
                if !folds.is_empty() {
                    let hidden_changed = note.body.split('\n').zip(updated.split('\n')).enumerate()
                        .any(|(line, (before, after))| before != after && proj.proj_line_of_full(line).is_none());
                    let visible = indent_lines(&proj.text, selection, shift);
                    if let Some((_, visible_cursor)) = visible.filter(|(text, _)|
                        !hidden_changed && source.0.abs_diff(source.1) == selection.0.abs_diff(selection.1)
                            && *text == after.text)
                    {
                        next = visible_cursor;
                        undo = (proj.text, selection);
                    } else {
                        // Undo needs the full source when indentation touches folded lines.
                        folds.clear();
                        after = fold::identity(&updated);
                    }
                }
                store_selection(ui.ctx(), editor_id, undo.1);
                record_editor_undo(ui.ctx(), editor_id, undo.0);
                store_selection(ui.ctx(), editor_id, next);
                note.body = updated;
                proj = after;
                cursor_hint = (next.0.min(next.1), next.0.max(next.1));
                layout_cursor = cursor_hint;
                math_selection = (cursor_hint.0 < cursor_hint.1).then_some(cursor_hint);
                changed = true;
            }
        }
    }
    let folds_active = !folds.is_empty();
    let jump_caret = source_jump.and_then(|((start, end), center)| {
        let projected = |caret: usize| {
            let caret = caret.min(proj.full_len.saturating_sub(1));
            let line = proj.full_line_start.partition_point(|start| *start <= caret) - 1;
            Some(proj.line_start[proj.proj_line_of_full(line)?] + caret - proj.full_line_start[line])
        };
        Some((projected(start)?, projected(end)?, center))
    });
    if let Some((start, end, _)) = jump_caret {
        let mut state = TextEdit::load_state(ui.ctx(), editor_id).unwrap_or_default();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(start), egui::text::CCursor::new(end),
        )));
        state.store(ui.ctx(), editor_id);
        ui.memory_mut(|memory| memory.request_focus(editor_id));
    }
    let mut owned: Option<String> = if folds_active {
        Some(proj.text.clone())
    } else {
        None
    };
    let before = proj.text.clone();
    let full_char = |c: usize| if folds_active { proj.full_char(c) } else { c };

    {
        let palette = &*palette;
        let settings = &*settings;
        let blocks = note.body.contains("]:").then(|| markdown::blocks(&note.body));
        let references = blocks.as_deref().map(markdown::reference_links).unwrap_or_default();
        let overlays = &mut overlays;

        let bound: &mut String = match owned.as_mut() {
            Some(s) => s,
            None => &mut note.body,
        };

        let mut code_exit_applied = false;
        if editable && cursor_hint.0 == cursor_hint.1 && ui.ctx().memory(|m| m.has_focus(editor_id)) {
            let caret = cursor_hint.0;
            let block = terminal_code(bound);
            let in_terminal = block.as_ref().is_some_and(|b| {
                caret > b.opening && caret <= b.closing.map_or(bound.chars().count(), |(_, end)| end)
            });
            let empty_final_line = in_terminal && block.as_ref().is_some_and(|b| b.closing.is_none())
                && caret == bound.chars().count() && bound.ends_with('\n');
            let leave = (in_terminal && ui.input_mut(|i|
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter)))
                || (can_leave_code_down(bound, caret) && ui.input_mut(|i|
                    i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)))
                || (empty_final_line && ui.input_mut(|i|
                    i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)));
            if leave {
                if let Some(caret) = leave_code_with_undo(ui.ctx(), editor_id, bound) {
                    store_caret(ui.ctx(), editor_id, caret);
                    changed = true;
                    code_exit_applied = true;
                }
            }
        }

        // The original continues lists on Return: a bullet gains a
        // bullet below at the same indent, a numbered item the next
        // number, a task a fresh unchecked box; an item with no text
        // drops its marker and ends the list instead. The key is only
        // taken when one of those applies, so any other line still
        // gets the ordinary newline.
        let mut enter_applied = false;
        let list_enter = if editable && !code_exit_applied && cursor_hint.0 == cursor_hint.1
            && ui.ctx().memory(|m| m.has_focus(editor_id))
        {
            list_enter_at(bound, cursor_hint.0)
        } else {
            ListEnter::Plain
        };
        let alt_enter = egui::Modifiers::ALT;
        let soft_break = if !matches!(list_enter, ListEnter::Plain)
            && ui.input(|input| input.modifiers.matches_exact(alt_enter) && input.key_pressed(egui::Key::Enter))
        {
            let caret = char_to_byte(bound, cursor_hint.0).unwrap_or(bound.len());
            let start = bound[..caret].rfind('\n').map_or(0, |index| index + 1);
            let end = bound[caret..].find('\n').map_or(bound.len(), |index| caret + index);
            let (item_start, indent) = list_item_start(bound, start, end);
            let item = bound[item_start..end].split('\n').next().unwrap();
            (caret >= start + indent && markdown::list_marker_len(item.trim_start()).is_some())
                .then_some((caret, indent))
        } else {
            None
        };
        if let Some((caret, indent)) = soft_break.filter(|_| {
            ui.input_mut(|input| input.consume_key(alt_enter, egui::Key::Enter))
        }) {
            record_editor_undo(ui.ctx(), editor_id, bound.clone());
            bound.insert_str(caret, &format!("  \n{}", " ".repeat(indent)));
            store_caret(ui.ctx(), editor_id, cursor_hint.0 + 3 + indent);
            changed = true;
            enter_applied = true;
        } else if !matches!(list_enter, ListEnter::Plain)
            && ui.input_mut(|i| i.modifiers.is_none() && i.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
        {
            let mut new_caret = cursor_hint.0;
            match list_enter {
                ListEnter::Continue { indent, marker } => {
                    let cb = char_to_byte(bound, cursor_hint.0).unwrap_or(bound.len());
                    bound.insert_str(cb, &format!("\n{indent}{marker}"));
                    new_caret =
                        cursor_hint.0 + 1 + indent.chars().count() + marker.chars().count();
                }
                ListEnter::End {
                    line_start,
                    line_end,
                } => {
                    bound.replace_range(line_start..line_end, "");
                    new_caret = bound[..line_start].chars().count();
                }
                ListEnter::Plain => {}
            }
            if let Some(mut st) =
                egui::widgets::text_edit::TextEditState::load(ui.ctx(), editor_id)
            {
                st.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(new_caret),
                    egui::text::CCursor::new(new_caret),
                )));
                st.store(ui.ctx(), editor_id);
            }
            changed = true;
            enter_applied = true;
            ui.ctx().request_repaint();
        }

        // List markers die as one unit, the way the original's
        // attachment cells do: Backspace at an item's text (or anywhere
        // inside its hidden marker) removes the whole bullet, number or
        // checkbox in a single press, and Delete eats it from the front.
        // The word-delete flavours (⌥/Ctrl) take the same whole-marker
        // bite — left alone they would cut a marker in half and leave
        // its remains as visible text. The brackets are never laid out
        // as text on the live page, so no step of the delete can show
        // them again.
        let mut marker_edit = false;
        if editable
            && cursor_hint.0 == cursor_hint.1
            && ui.ctx().memory(|m| m.has_focus(editor_id))
        {
            let marker_keys = [
                egui::Modifiers::NONE,
                egui::Modifiers::ALT,
                egui::Modifiers::CTRL,
            ];
            let back = backspace_marker_range(bound, cursor_hint.0);
            let fwd = delete_marker_range(bound, cursor_hint.0);
            let hit = if back.is_some()
                && ui.input_mut(|i| {
                    marker_keys
                        .iter()
                        .any(|m| i.consume_key(*m, egui::Key::Backspace))
                })
            {
                back
            } else if fwd.is_some()
                && ui.input_mut(|i| {
                    marker_keys
                        .iter()
                        .any(|m| i.consume_key(*m, egui::Key::Delete))
                })
            {
                fwd
            } else {
                None
            };
            if let Some((ms, me)) = hit {
                let from = char_to_byte(bound, ms).unwrap_or(bound.len());
                let to = char_to_byte(bound, me).unwrap_or(bound.len());
                if from < to {
                    bound.replace_range(from..to, "");
                    if let Some(mut st) =
                        egui::widgets::text_edit::TextEditState::load(ui.ctx(), editor_id)
                    {
                        st.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                            egui::text::CCursor::new(ms),
                            egui::text::CCursor::new(ms),
                        )));
                        st.store(ui.ctx(), editor_id);
                    }
                    changed = true;
                    marker_edit = true;
                    ui.ctx().request_repaint();
                }
            }
        }

        // A selection that covers part of a list marker grows to the
        // whole marker before the edit lands, so the marker dies whole —
        // the original's attachment cells cannot be half-selected.
        if cursor_hint.0 != cursor_hint.1
            && ui.ctx().memory(|m| m.has_focus(editor_id))
            && ui.input(|i| edit_key_in_frame(&i.events))
        {
            let (a, b) = (cursor_hint.0.min(cursor_hint.1), cursor_hint.0.max(cursor_hint.1));
            let (sa, sb) = snap_selection_to_markers(bound, a, b);
            if (sa, sb) != (a, b) {
                if let Some(mut st) =
                    egui::widgets::text_edit::TextEditState::load(ui.ctx(), editor_id)
                {
                    st.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(sa),
                        egui::text::CCursor::new(sb),
                    )));
                    st.store(ui.ctx(), editor_id);
                }
            }
        }

        let backspace_only = editable && layout_cursor.0 != usize::MAX && ui.input(|input| {
            input.key_pressed(egui::Key::Backspace) && input.events.iter().all(|event| match event {
                egui::Event::Key { key, pressed: true, .. } => *key == egui::Key::Backspace,
                egui::Event::Text(_) | egui::Event::Paste(_) | egui::Event::Cut
                | egui::Event::Ime(egui::ImeEvent::Preedit(_) | egui::ImeEvent::Commit(_)) => false,
                _ => true,
            })
        });
        let before_backspace = backspace_only.then(|| {
            let end = TextEdit::load_state(ui.ctx(), editor_id)
                .and_then(|state| state.cursor.char_range())
                .map_or(layout_cursor.1, |range| range.primary.index.max(range.secondary.index));
            let len = bound.chars().count();
            (end.min(len), len)
        });
        let layout = |ui: &Ui, source: &str, wrap_width, cursor, overlays: &mut Vec<Overlay>| {
            overlays.clear();
            layout_editor(
                ui,
                source,
                palette,
                settings,
                find,
                wrap_width,
                cursor,
                math_selection,
                overlays,
                &references,
                |start| views.overrides.get(&full_char(start)).copied().unwrap_or(settings.live_preview),
            )
        };

        let (list_home_caret, heading_navigation) = if ui.memory(|memory| memory.has_focus(editor_id))
            && ui.input(|input| input.key_pressed(egui::Key::Home)
                || (bound.contains("# ") && input.events.iter().any(|event| matches!(event,
                    egui::Event::Key { key, pressed: true, .. } if heading_navigation_key(*key)))))
        {
            let galley = layout(ui, bound, ui.available_width(), layout_cursor, overlays);
            let home = ui.input(|input| input.key_pressed(egui::Key::Home))
                .then(|| move_home_in_list(ui, editor_id, bound, &galley)).flatten();
            let navigation = move_across_heading_markers(ui, editor_id, &galley, overlays);
            (home, navigation)
        } else {
            (None, None)
        };
        let mut displayed_cursor = layout_cursor;
        let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, wrap_width: f32| -> Arc<Galley> {
            let source = text.as_str();
            let mut cursor = heading_navigation.map_or(layout_cursor, |range| {
                (range.primary.index, range.secondary.index)
            });
            // TextEdit lays out the shortened text before it publishes the new caret.
            if let Some((end, len)) = before_backspace {
                let removed = len.saturating_sub(source.chars().count());
                if removed > 0 {
                    let caret = end.saturating_sub(removed);
                    cursor = (caret, caret);
                }
            }
            displayed_cursor = cursor;
            layout(ui, source, wrap_width, cursor, overlays)
        };

        // Reserve paint slots behind the text, selection and caret.
        let code_background = ui.painter().add(egui::Shape::Noop);
        let tag_background = ui.painter().add(egui::Shape::Noop);
        // Read-only keeps selection, caret navigation and copying, but the
        // events that would change the source never reach the widget.
        let saved_events = if read_only {
            Some(ui.ctx().input(|i| i.events.clone()))
        } else {
            None
        };
        if read_only {
            ui.ctx().input_mut(|i| i.events.retain(|e| !edits_text(e)));
        }
        let read_only_before = read_only.then(|| bound.clone());
        // TextEdit moves the caret on a secondary press, which can reveal hidden Markdown.
        let selection_before_menu = ui.input(|input| {
            input.pointer.button_pressed(egui::PointerButton::Secondary) && !pressed
        }).then(|| {
            let range = TextEdit::load_state(ui.ctx(), editor_id)
                .and_then(|state| state.cursor.char_range());
            (range, ui.memory(|memory| memory.focused()))
        });
        let mut output = TextEdit::multiline(bound)
            .id(editor_id)
            .font(font(&settings.font_choice, false, settings.font_size))
            .text_color(palette.text)
            .desired_width(f32::INFINITY)
            .desired_rows(1)
            .min_size(Vec2::new(0.0, ui.available_height()))
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::same(0))
            .lock_focus(true)
            .hint_text(egui::RichText::new("Start writing…").color(palette.text_tertiary))
            .layouter(&mut layouter)
            .show(ui);
        let clicked_editor = output.response.clicked_by(egui::PointerButton::Primary);
        ui.ctx().data_mut(|data| {
            data.insert_temp(previous_layout_id, (displayed_cursor, math_selection));
            if clicked_editor {
                data.insert_temp(click_layout_id, (displayed_cursor, math_selection));
            } else if clicked {
                data.remove::<((usize, usize), Option<(usize, usize)>)>(click_layout_id);
            }
        });
        if output.response.drag_stopped_by(egui::PointerButton::Primary) {
            ui.ctx().request_repaint();
        }
        if let Some(caret) = heading_navigation
            .and_then(|_| output.cursor_range.map(|range| range.primary))
            .or(list_home_caret)
        {
            ui.scroll_to_rect(output.galley.pos_from_cursor(caret).translate(output.galley_pos.to_vec2()), None);
        }
        if let Some((caret, _, center)) = jump_caret {
            let rect = output.galley.pos_from_cursor(egui::text::CCursor::new(caret))
                .translate(output.galley_pos.to_vec2());
            ui.scroll_to_rect_animation(rect, center.then_some(Align::Center), egui::style::ScrollAnimation::none());
        }
        selection_drag_y = output.response.interact_pointer_pos()
            .filter(|_| output.response.dragged_by(egui::PointerButton::Primary))
            .map(|position| position.y);
        if let Some(events) = saved_events {
            ui.ctx().input_mut(|i| i.events = events);
        }
        if let Some(before) = read_only_before {
            if bound != &before {
                *bound = before;
            }
        }

        let bottom = output.galley_pos.y + output.galley.size().y;
        let mut paper_caret = None;
        let mut paper_rect = ui.clip_rect();
        paper_rect.min.y = paper_rect.min.y.max(output.response.rect.bottom());
        // The scroll area's trailing space can extend past the TextEdit.
        let clicked_paper = paper_rect.height() > 0.0 && ui
            .interact(paper_rect, editor_id.with("blank-paper"), Sense::CLICK)
            .on_hover_cursor(egui::CursorIcon::Text)
            .clicked_by(egui::PointerButton::Primary);
        let clicked_below = clicked_editor
            && output.response.interact_pointer_pos().is_some_and(|p| p.y > bottom);
        let mut clicked_text = clicked_paper || clicked_editor;
        if clicked_paper || clicked_below {
            if editable && terminal_code(bound).is_some_and(|block|
                block.closing.is_none() || !bound.ends_with("\n\n"))
            {
                paper_caret = leave_code_with_undo(ui.ctx(), editor_id, bound);
                code_exit_applied = paper_caret.is_some();
                changed |= code_exit_applied;
            }
            let caret = paper_caret.unwrap_or_else(|| bound.chars().count());
            paper_caret = Some(caret);
            store_caret(ui.ctx(), editor_id, caret);
            output.response.request_focus();
            ui.scroll_to_rect(output.galley.pos_from_cursor(output.galley.end())
                .translate(output.galley_pos.to_vec2()), None);
            ui.ctx().request_repaint();
        }

        changed |= output.response.changed() && editable;
        if focus {
            output.response.request_focus();
        }

        if paper_caret.is_none() && output.response.has_focus() {
            if let Some(caret) = output.state.cursor.char_range().and_then(|range| range.single()) {
                if let Some((_, end)) = heading_marker_at(overlays, caret.index) {
                    let range = egui::text::CCursorRange::one(egui::text::CCursor::new(end));
                    output.state.cursor.set_char_range(Some(range));
                    output.state.clone().store(ui.ctx(), editor_id);
                    output.cursor_range = Some(range);
                    ui.ctx().request_repaint();
                }
            }
        }

        let range = if pointer_gesture && output.response.has_focus() {
            output.state.cursor.char_range()
        } else {
            output.cursor_range
        };
        if settings.typewriter && editable && changed && !pointer_gesture
            && jump_caret.is_none() && output.response.has_focus()
        {
            if let Some(range) = range {
                let rect = output.galley.pos_from_cursor(range.primary)
                    .translate(output.galley_pos.to_vec2());
                ui.scroll_to_rect_animation(rect, Some(Align::Center), egui::style::ScrollAnimation::none());
            }
        }
        cursor = range.map(|r| {
            let a = r.primary.index.min(r.secondary.index);
            let b = r.primary.index.max(r.secondary.index);
            (a, b)
        });
        if let Some(caret) = paper_caret { cursor = Some((caret, caret)); }

        if output.response.hovered() {
            if let Some((range, focus_before_menu)) = selection_before_menu {
                let mut state = output.state.clone();
                state.cursor.set_char_range(range);
                state.store(ui.ctx(), editor_id);
                cursor = range.map(|range| (range.primary.index.min(range.secondary.index), range.primary.index.max(range.secondary.index)));
                ui.memory_mut(|memory| {
                    if memory.has_focus(editor_id) && focus_before_menu != Some(editor_id) {
                        memory.surrender_focus(editor_id);
                        if let Some(id) = focus_before_menu {
                            memory.request_focus(id);
                        }
                    }
                });
                ui.ctx().request_repaint();
            }
        }

        // Copy from the same selection and source string as the live editor.
        {
            let image_menu_id = editor_id.with("context-image");
            if output.response.secondary_clicked() {
                let clip = ui.clip_rect().intersect(output.response.rect);
                let target = output.response.interact_pointer_pos().filter(|pos| clip.contains(*pos))
                    .and_then(|pos| overlays.iter().find_map(|overlay| {
                        let Overlay::Image { start, path, size, active: false } = overlay else { return None };
                        let rect = image_rect(&output.galley, output.galley_pos, *start, *size);
                        (rect.contains(pos) && images.texture_for(ui.ctx(), path).is_some())
                            .then(|| (full_char(*start), path.clone()))
                    }));
                ui.ctx().data_mut(|data| data.insert_temp(image_menu_id, target));
            }
            let (from, to) = cursor.unwrap_or((0, 0));
            let has_selection = from < to;
            // Cursor indices live in the bound text (the fold projection
            // when sections are folded), so copy from that same string.
            let source: String = if has_selection {
                let a = char_to_byte(bound, from).unwrap_or(bound.len());
                let b = char_to_byte(bound, to).unwrap_or(bound.len());
                bound.get(a..b).unwrap_or("").to_string()
            } else {
                bound.clone()
            };
            let plain = visible_markdown(&source);
            let md = source;
            output.response.context_menu(|ui| {
                crate::theme::menu_contents(ui, palette);
                if let Some((marker, path)) = ui.ctx().data(|data| data.get_temp::<Option<(usize, String)>>(image_menu_id)).flatten() {
                    #[cfg(feature = "excalidraw")]
                    if editable && !note.encrypted && path.ends_with(crate::drawing::SUFFIX) {
                        if let Ok(relative) = std::path::Path::new(&path).strip_prefix(crate::model::data_dir()) {
                            let relative = relative.to_string_lossy().replace('\\', "/");
                            if note.attachments.contains_key(&relative)
                                && editor_menu_row(ui, palette, "Open drawing", "").clicked()
                            {
                                link = Some(LinkTarget::Drawing(relative));
                                ui.close_menu();
                            }
                        }
                    }
                    if editor_menu_row(ui, palette, "Copy Image", "").clicked() {
                        if let Err(error) = copy_image_to_clipboard(&path) {
                            clipboard_error = Some(format!("Could not copy the image: {error}"));
                        }
                        ui.close_menu();
                    }
                    if editable && editor_menu_row(ui, palette, "Delete Image", "").clicked() {
                        delete_image = Some((marker, path));
                        ui.close_menu();
                    }
                    return;
                }
                let text_label = if has_selection { "Copy Text" } else { "Copy Note as Text" };
                let md_label = if has_selection { "Copy Markdown" } else { "Copy Note as Markdown" };
                if editor_menu_row(ui, palette, text_label, "⌘C").clicked() {
                    ui.ctx().copy_text(plain.clone());
                    ui.close_menu();
                }
                if editor_menu_row(ui, palette, md_label, "").clicked() {
                    ui.ctx().copy_text(md.clone());
                    ui.close_menu();
                }
                let paste_shortcut = if cfg!(target_os = "macos") { "⌘V" } else { "Ctrl+V" };
                if editable && editor_menu_row(ui, palette, "Paste", paste_shortcut).clicked() {
                    let event = clipboard_paste_event();
                    ui.ctx().data_mut(|data| data.insert_temp(paste_id, Some(event)));
                    ui.ctx().request_repaint();
                    ui.close_menu();
                }
                if has_selection {
                    ui.separator();
                    if editor_menu_row(ui, palette, "Select All", "⌘A").clicked() {
                        if let Some(mut st) =
                            egui::widgets::text_edit::TextEditState::load(ui.ctx(), editor_id)
                        {
                            st.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                                egui::text::CCursor::new(0),
                                egui::text::CCursor::new(bound.chars().count()),
                            )));
                            st.store(ui.ctx(), editor_id);
                        }
                        ui.close_menu();
                    }
                }
            });
        }

        // Redraw after caret movement so the Markdown reveal follows it.
        if cursor != Some(cursor_hint) {
            ui.ctx().request_repaint();
        }

        // A change made through the projection — typed or made by the
        // Return rule above — splices back into the note's full text,
        // shifting the fold anchors with it.
        if folds_active && (output.response.changed() || enter_applied || marker_edit || code_exit_applied) {
            let caret = output
                .cursor_range
                .map(|r| r.primary.index)
                .or(cursor.map(|c| c.1));
            let owned_now = owned.as_deref().unwrap_or(before.as_str());
            fold::apply_edit(
                &mut note.body,
                &before,
                owned_now,
                &proj,
                folds,
                caret,
            );
            ui.ctx().request_repaint();
        }

        // Drawn elements over their hidden markers.
        let galley = output.galley.clone();
        let origin = output.galley_pos;
        // The text atom can be narrower than the tables and other drawn blocks.
        let clip = ui.clip_rect().intersect(output.response.rect);
        crate::emoji::paint(&ui.painter().with_clip_rect(clip), &galley, origin);
        let painter = ui.painter().clone();
        let mut code_shapes = Vec::new();
        let mut tag_shapes = Vec::new();
        let tag_ranges: Vec<(usize, usize)> = overlays
            .iter()
            .filter_map(|o| match o {
                Overlay::Tag { start, end } => Some((*start, *end)),
                _ => None,
            })
            .collect();
        for pill in tag_pill_rects(&galley, &tag_ranges, origin, settings.font_size * 0.45) {
            if !clip.intersects(pill) {
                continue;
            }
            tag_shapes.push(egui::Shape::rect_filled(
                pill,
                CornerRadius::same((pill.height() / 2.0) as u8),
                palette.bg_secondary,
            ));
        }
        // The code slot is below the tag slot, so tags are painted first
        // into their own slot; both are below the text itself.
        for ov in overlays.iter() {
            match ov {
                Overlay::Tag { .. } | Overlay::HeadingMarker { .. } => {}
                Overlay::TableControl { start, rendered } => {
                    if !editable {
                        continue;
                    }
                    let anchor = galley.pos_from_cursor(egui::text::CCursor::new(*start));
                    let rect = Rect::from_min_size(
                        Pos2::new(origin.x - 39.0, origin.y + anchor.top() + 2.0),
                        Vec2::splat(28.0),
                    );
                    if !painter.clip_rect().intersects(rect) {
                        continue;
                    }
                    let start = full_char(*start);
                    let (response, popup) = egui::Area::new(editor_id.with(("table-tools", start)))
                        .order(egui::Order::Foreground)
                        .fixed_pos(rect.min)
                        .default_size(rect.size())
                        .constrain(false)
                        .show(ui.ctx(), |ui| {
                            ui.set_clip_rect(ui.clip_rect().intersect(painter.clip_rect()));
                            egui::containers::menu::MenuButton::from_button(
                                egui::Button::new("").min_size(rect.size()).frame(false),
                            ).ui(ui, |ui| {
                                let label = if *rendered { "Show Markdown" } else { "Show table" };
                                if ui.button(label).clicked() {
                                    view_toggle = Some((start, *rendered));
                                    ui.close();
                                }
                                if !rendered {
                                    return;
                                }
                                ui.separator();
                                if !table.as_ref().is_some_and(|table| table.start == start) {
                                    table = TableEditor::new(note, TableTarget { start, row: 0, column: 0 });
                                    if let Some(table) = &mut table {
                                        table.focus_cell = false;
                                    }
                                }
                                if let Some(table) = &mut table {
                                    table_changed |= table.controls(ui, palette);
                                }
                            })
                        }).inner;
                    let response = response.on_hover_text("Table options");
                    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Table options"));
                    if popup.is_some() {
                        table_menu = Some(start);
                    }
                    painter.rect_filled(rect, 8, if response.hovered() || popup.is_some() {
                        palette.selection
                    } else {
                        palette.bg_secondary
                    });
                    crate::icons::paint(&painter, rect.shrink(5.0), crate::icons::Icon::Grid, palette.text_secondary);
                }
                Overlay::TableRow { start, source_end, table_start, row_index, row } => {
                    let anchor = galley.pos_from_cursor(egui::text::CCursor::new(*start));
                    let position = Pos2::new(origin.x, origin.y + anchor.top());
                    let table_start = full_char(*table_start);
                    let active = table.as_ref().filter(|table| table.start == table_start);
                    row.paint(
                        &painter.with_clip_rect(clip), position, palette,
                        active.map(|table| (table.row == *row_index, table.column)),
                    );
                    let table_link = pointer.and_then(|pointer| {
                        let editing_column = active.filter(|table| inline_focus && table.row == *row_index)
                            .map(|table| table.column);
                        row.link_at(ui, position, clip, pointer, editing_column)
                    });
                    if let Some((column, offset, target)) = table_link {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        let id = editor_id.with(("table-link", *start, column, offset));
                        if pressed && !dragging {
                            link_press = Some((id, target.clone()));
                        }
                        if clicked && link_press.as_ref().is_some_and(|(at, pressed_target)| {
                            *at == id && pressed_target == target
                        }) {
                            link = Some(target.clone());
                        }
                    }
                    if table_link.is_none() && editable && output.response.clicked() {
                        let rect = Rect::from_min_size(position, Vec2::new(row.cell_width * row.cells.len() as f32, row.height));
                        if let Some(pointer) = output.response.interact_pointer_pos()
                            .filter(|pointer| clip.contains(*pointer) && rect.contains(*pointer))
                        {
                            let column = (((pointer.x - rect.left()) / row.cell_width) as usize)
                                .min(row.cells.len() - 1);
                            table_target = Some((
                                TableTarget { start: table_start, row: *row_index, column },
                                Some(pointer.x - rect.left() - column as f32 * row.cell_width),
                            ));
                        }
                    }
                    if table_link.is_none() && table_target.is_none() && !table_changed && editable && output.response.has_focus()
                        && !ui.input(|input| input.pointer.any_down())
                        && cursor.is_some_and(|(a, b)| a == b && (*start..=*source_end).contains(&a))
                    {
                        let column = active.map_or(0, |table| table.column);
                        table_target = Some((TableTarget { start: table_start, row: *row_index, column }, None));
                    }
                    if let Some(table) = table.as_mut().filter(|table| {
                        !table_changed && table.start == table_start && table.row == *row_index && table.column < row.cells.len()
                    }) {
                        let id = table_cell_id(editor_id, table);
                        let rect = Rect::from_min_size(
                            position + Vec2::new(table.column as f32 * row.cell_width, 0.0),
                            Vec2::new(row.cell_width, row.height),
                        );
                        if table.focus_cell && !clip.intersects(rect) {
                            ui.scroll_to_rect(rect, None);
                        }
                        let editing = table.focus_cell || ui.memory(|memory| memory.has_focus(id));
                        if editing && clip.intersects(rect) && view_toggle.is_none() {
                            if std::mem::take(&mut table.focus_cell) {
                                ui.memory_mut(|memory| memory.request_focus(id));
                            }
                            let cell_painter = painter.with_clip_rect(clip.intersect(rect));
                            cell_painter.rect_filled(rect, 0, if row.header { palette.bg_secondary } else { palette.bg });
                            cell_painter.rect_filled(rect, 0, palette.selection.gamma_multiply(0.35));
                            cell_painter.rect_stroke(rect, 0, Stroke::new(1.0_f32, palette.accent), egui::StrokeKind::Inside);
                            let mut cell_ui = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(1.0)));
                            cell_ui.set_clip_rect(clip.intersect(rect));
                            let alignment = row.cells[table.column].galley.job.halign;
                            let cell_font = font(&settings.font_choice, row.header, settings.font_size * 0.9);
                            let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, _: f32| {
                                let mut job = egui::text::LayoutJob::simple_singleline(text.as_str().to_owned(), cell_font.clone(), palette.text);
                                job.halign = alignment;
                                crate::emoji::prepare(&mut job);
                                ui.fonts_mut(|fonts| fonts.layout_job(job))
                            };
                            let width = (rect.width() - 2.0 * TableRow::PADDING).max(1.0);
                            if let Some(x) = table.click_x.take() {
                                let galley = layouter(&cell_ui, table.cell_mut(), f32::INFINITY);
                                let content_x = match alignment {
                                    Align::Min => TableRow::PADDING,
                                    Align::Center => rect.width() / 2.0,
                                    Align::Max => rect.width() - TableRow::PADDING,
                                };
                                let caret = galley.cursor_from_pos(Vec2::new(x - content_x, 0.0)).index;
                                store_caret(ui.ctx(), id, caret);
                            }
                            let output = TextEdit::singleline(table.cell_mut())
                                    .id(id)
                                    .font(font(&settings.font_choice, row.header, settings.font_size * 0.9))
                                    .text_color(palette.text)
                                    .horizontal_align(alignment)
                                    .desired_width(width)
                                    .frame(egui::Frame::NONE.inner_margin(egui::Margin::same(7)))
                                    .lock_focus(true)
                                    .layouter(&mut layouter)
                                    .show(&mut cell_ui);
                            crate::emoji::paint(&cell_painter, &output.galley, output.galley_pos);
                            let field = output.response;
                            table_changed |= field.changed();
                            if field.has_focus() {
                                if settings.typewriter && field.changed() && !pointer_gesture {
                                    ui.scroll_to_rect_animation(rect, Some(Align::Center), egui::style::ScrollAnimation::none());
                                }
                                table_tab = ui.input_mut(|input| {
                                    if input.consume_key(egui::Modifiers::SHIFT, egui::Key::Tab) {
                                        Some(true)
                                    } else if input.consume_key(egui::Modifiers::NONE, egui::Key::Tab) {
                                        Some(false)
                                    } else {
                                        None
                                    }
                                });
                            }
                            if field.lost_focus() {
                                ui.ctx().request_repaint();
                            }
                        } else {
                            painter.with_clip_rect(clip).rect_stroke(
                                rect, 0, Stroke::new(1.0_f32, palette.accent), egui::StrokeKind::Inside,
                            );
                        }
                    }
                }
                Overlay::CodeBlock { start, end } => {
                    let first = galley.pos_from_cursor(egui::text::CCursor::new(*start));
                    let last = galley.pos_from_cursor(egui::text::CCursor::new(*end));
                    let rect = Rect::from_min_max(
                        Pos2::new(origin.x - 12.0, origin.y + first.min.y),
                        Pos2::new(output.response.rect.right() + 12.0, origin.y + last.max.y),
                    );
                    code_shapes.push(egui::Shape::rect_filled(rect, 6, palette.code_bg));
                }
                Overlay::Checkbox {
                    bracket,
                    state,
                    done,
                    active,
                } => {
                    if *active {
                        continue;
                    }
                    let anchor = galley
                        .pos_from_cursor(egui::text::CCursor::new(*bracket))
                        .translate(origin.to_vec2());
                    // Centre on the lowercase text, not the full row.
                    let sz = (settings.font_size * 1.05).min(17.0).max(11.0);
                    let cy = origin.y + optical_text_center(&galley, *bracket, settings.font_size);
                    let box_rect = Rect::from_min_size(
                        Pos2::new(anchor.min.x + 1.0, cy - sz / 2.0),
                        Vec2::splat(sz),
                    );
                    if !clip.intersects(box_rect) {
                        continue;
                    }
                    let id = egui::Id::new(("boar-checkbox", id_salt, *bracket));
                    let resp = ui.interact(box_rect, id, Sense::click());
                    if resp.clicked() && editable {
                        // The state char lives in bound text; map it
                        // into the note's full text when folds hide
                        // lines above it.
                        let state_char = full_char(*state);
                        if let Some(byte) = char_to_byte(&note.body, state_char) {
                            let now_done = !*done;
                            note.body.replace_range(
                                byte..byte + 1,
                                if now_done { "x" } else { " " },
                            );
                            changed = true;
                        }
                    }
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    let stroke_color = if resp.hovered() || *done {
                        palette.accent
                    } else {
                        palette.text_secondary
                    };
                    painter.rect(
                        box_rect,
                        CornerRadius::same(((sz * 0.28) as u8).min(5)),
                        if *done {
                            palette.accent
                        } else {
                            Color32::TRANSPARENT
                        },
                        Stroke::new(1.3, stroke_color),
                        egui::StrokeKind::Middle,
                    );
                    if *done {
                        let a = box_rect.min + Vec2::new(sz * 0.22, sz * 0.53);
                        let b = box_rect.min + Vec2::new(sz * 0.43, sz * 0.74);
                        let c = box_rect.min + Vec2::new(sz * 0.78, sz * 0.30);
                        painter.line_segment([a, b], Stroke::new(1.9, palette.bg));
                        painter.line_segment([b, c], Stroke::new(1.9, palette.bg));
                    }
                }
                Overlay::Callout { start, end, kind, default_title, show_icon, .. } => {
                    let first = galley.pos_from_cursor(egui::text::CCursor::new(*start)).translate(origin.to_vec2());
                    let last = galley.pos_from_cursor(egui::text::CCursor::new(*end)).translate(origin.to_vec2());
                    let rect = Rect::from_min_max(
                        Pos2::new(origin.x - 4.0, first.top() - CALLOUT_VERTICAL_PADDING),
                        Pos2::new(output.response.rect.right(), last.bottom() + CALLOUT_VERTICAL_PADDING),
                    );
                    if !clip.intersects(rect) {
                        continue;
                    }
                    let color = callout_color(*kind);
                    code_shapes.push(egui::Shape::rect_filled(rect, 5, color.gamma_multiply(0.17)));
                    code_shapes.push(egui::Shape::rect_filled(
                        Rect::from_min_size(rect.min, Vec2::new(3.0, rect.height())), 1, color,
                    ));
                    if *show_icon {
                        let painter = painter.with_clip_rect(clip);
                        let y = first.center().y;
                        let size = settings.font_size;
                        let icon_rect = Rect::from_center_size(Pos2::new(origin.x + 23.0, y), Vec2::splat(size.max(16.0)));
                        paint_callout_icon(&painter, icon_rect, *kind, palette.text);
                        if *default_title {
                            painter.text(Pos2::new(origin.x + 38.0, y), egui::Align2::LEFT_CENTER,
                                kind.title(), font(&settings.font_choice, true, size), palette.text);
                        }
                    }
                }
                Overlay::Graphic { start, texture, size, inline } => {
                    let rect = if let Some(math) = inline {
                        inline_graphic_rect(&galley, *start, *size, math.ascent, origin)
                    } else {
                        let anchor = galley.pos_from_cursor(egui::text::CCursor::new(*start)).translate(origin.to_vec2());
                        Rect::from_center_size(Pos2::new(output.response.rect.center().x, anchor.center().y), *size)
                    };
                    if clip.intersects(rect) {
                        paint_graphic(&painter.with_clip_rect(clip), texture, rect);
                    }
                }
                Overlay::Link { start, end, target } => {
                    let hit = pointer.is_some_and(|position| {
                        link_rects(&galley, origin, clip, *start, *end)
                            .any(|rect| rect.contains(position) && ui.rect_contains_pointer(rect))
                    });
                    if hit {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        let id = editor_id.with(("link", *start));
                        if pressed && !dragging {
                            link_press = Some((id, target.clone()));
                        }
                        if clicked && link_press.as_ref().is_some_and(|(at, pressed_target)| {
                            *at == id && pressed_target == target
                        }) {
                            link = Some(target.clone());
                            link_caret = Some(full_char(*start));
                        }
                    }
                }
                Overlay::Footnote { start, end, label, is_definition } => {
                    let rects = tag_pill_rects(&galley, &[(*start, *end)], origin, 2.0);
                    let hit = pointer.is_some_and(|position| {
                        clip.contains(position) && rects.iter().any(|rect| rect.contains(position) && ui.rect_contains_pointer(*rect))
                    });
                    if hit {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if output.response.clicked() && output.response.interact_pointer_pos().is_some_and(|pos| {
                        clip.contains(pos) && rects.iter().any(|rect| rect.contains(pos))
                    }) {
                        clicked_text = false;
                        let target = if *is_definition {
                            let marker = format!("[^{label}]");
                            before.match_indices(&marker).find_map(|(byte, _)| {
                                let line_start = before[..byte].rfind('\n').map_or(0, |i| i + 1);
                                markdown::footnote_definition(before[line_start..].lines().next().unwrap_or_default())
                                    .is_none().then(|| before[..byte].chars().count())
                            })
                        } else {
                            let mut offset = 0;
                            before.lines().zip(markdown::code_line_mask(&before)).find_map(|(line, code)| {
                                let here = offset;
                                offset += line.chars().count() + 1;
                                (!code && markdown::footnote_definition(line).is_some_and(|(id, _)| id == label))
                                    .then_some(here)
                            })
                        };
                        let Some(target) = target else { continue };
                        let caret = galley.pos_from_cursor(egui::text::CCursor::new(target)).translate(origin.to_vec2());
                        ui.scroll_to_rect(caret, Some(Align::Center));
                        ui.ctx().request_repaint();
                    }
                }
                Overlay::Quote { start, active } => {
                    if *active {
                        continue;
                    }
                    let anchor = galley
                        .pos_from_cursor(egui::text::CCursor::new(*start))
                        .translate(origin.to_vec2());
                    let bar = Rect::from_min_max(
                        Pos2::new(anchor.min.x - 2.0, anchor.min.y + 1.0),
                        Pos2::new(anchor.min.x + 0.6, anchor.max.y - 1.0),
                    );
                    if !clip.intersects(bar) {
                        continue;
                    }
                    let accent = palette.accent;
                    let bar_color = Color32::from_rgba_unmultiplied(
                        accent.r(),
                        accent.g(),
                        accent.b(),
                        200,
                    );
                    painter.rect_filled(bar, CornerRadius::same(1), bar_color);
                }
                Overlay::Bullet {
                    start,
                    level,
                    active,
                } => {
                    if *active {
                        continue;
                    }
                    let anchor = galley
                        .pos_from_cursor(egui::text::CCursor::new(*start))
                        .translate(origin.to_vec2());
                    let r = (settings.font_size * 0.16).max(2.0);
                    let cy = origin.y + optical_text_center(&galley, *start, settings.font_size);
                    let center = Pos2::new(anchor.min.x + settings.font_size * BULLET_CENTER_EM, cy);
                    let disc = Rect::from_center_size(center, Vec2::splat(r * 2.0 + 2.0));
                    if !clip.intersects(disc) {
                        continue;
                    }
                    match level % 4 {
                        0 => { painter.circle_filled(center, r, palette.accent); }
                        1 => { painter.circle_stroke(center, r, Stroke::new(1.5, palette.accent)); }
                        2 | 3 => {
                            let points = [
                                Pos2::new(center.x, center.y - r),
                                Pos2::new(center.x + r, center.y),
                                Pos2::new(center.x, center.y + r),
                                Pos2::new(center.x - r, center.y),
                            ];
                            if *level % 4 == 2 {
                                painter.add(egui::Shape::convex_polygon(points.to_vec(), palette.accent, Stroke::NONE));
                            } else {
                                painter.add(egui::Shape::closed_line(points.to_vec(), Stroke::new(1.5, palette.accent)));
                            }
                        }
                        _ => unreachable!(),
                    }
                }
                Overlay::Rule {
                    start,
                    width,
                    active,
                } => {
                    if *active {
                        continue;
                    }
                    let anchor = galley
                        .pos_from_cursor(egui::text::CCursor::new(*start))
                        .translate(origin.to_vec2());
                    let cy = (anchor.min.y + anchor.max.y) / 2.0;
                    let to = (anchor.min.x + (width - 10.0).max(40.0)).min(clip.right() - 6.0);
                    if to <= anchor.min.x {
                        continue;
                    }
                    painter.line_segment(
                        [Pos2::new(anchor.min.x, cy), Pos2::new(to, cy)],
                        Stroke::new(1.3, palette.border),
                    );
                }
                Overlay::Image {
                    start,
                    path,
                    size,
                    active,
                } => {
                    if *active {
                        continue;
                    }
                    let rect = image_rect(&galley, origin, *start, *size);
                    if !clip.intersects(rect) {
                        continue;
                    }
                    if let Some(tex) = images.texture_for(ui.ctx(), path) {
                        painter.image(
                            tex,
                            rect,
                            Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                        painter.rect_stroke(
                            rect,
                            CornerRadius::same(6),
                            Stroke::new(1.0, palette.border),
                            egui::StrokeKind::Middle,
                        );
                    }
                }
            }
        }
        // Resolve the click against the rendered text before revealing its Markdown.
        clicked_caret = clicked_text && !multi_click && link.is_none() && table_target.is_none()
            && cursor.is_some_and(|(start, end)| start == end);
        if mouse_caret && clicked_caret && editable {
            ui.ctx().data_mut(|data| data.insert_temp(mouse_caret_id, false));
            ui.ctx().request_repaint();
        }
        ui.painter().set(code_background, egui::Shape::Vec(code_shapes));
        ui.painter().set(tag_background, egui::Shape::Vec(tag_shapes));
        let _ = clip;

        // ------------------------------------------------------------------
        // Hover affordances, painted outside the text layout so nothing
        // ever shifts: the heading type selector at the left, the Side
        // Actions chevrons at the left margin, the Copy Code button on
        // fenced blocks.
        // ------------------------------------------------------------------
        let col = ui.max_rect();
        let pointer = ui.input(|i| i.pointer.latest_pos());
        // A snapshot of the bound text, owned so later actions in this
        // pass can still write into the note's body.
        let bound_owned: String;
        let bound_text: &str = match owned.as_ref() {
            Some(s) => s.as_str(),
            None => {
                bound_owned = note.body.clone();
                bound_owned.as_str()
            }
        };
        let bound_lines: Vec<&str> = bound_text.split('\n').collect();
        let code_lines = markdown::code_line_mask(bound_text);
        let mut bound_start = Vec::with_capacity(bound_lines.len());
        let mut acc = 0usize;
        for l in &bound_lines {
            bound_start.push(acc);
            acc += l.chars().count() + 1;
        }
        let full_owned: String = note.body.clone();
        let full_lines: Vec<&str> = full_owned.split('\n').collect();
        let secs = fold::sections(&full_lines);
        let foldable: BTreeSet<usize> = secs.iter().map(|s| s.anchor).collect();

        let bound_line_of_char = |c: usize| -> usize {
            let mut line = 0;
            for (i, &st) in bound_start.iter().enumerate() {
                if st <= c {
                    line = i;
                } else {
                    break;
                }
            }
            line
        };
        let caret_char = cursor.filter(|c| c.0 == c.1).map(|c| c.0);
        let caret_line = caret_char.map(|c| bound_line_of_char(c));

        // The pointer's line, over the whole column width.
        let point_line = pointer.and_then(|p| {
            if p.x >= col.min.x && p.x <= col.max.x && p.y >= col.min.y && p.y <= col.max.y {
                let y = p.y - origin.y;
                let mut row_idx = 0usize;
                for (i, row) in galley.rows.iter().enumerate() {
                    if row.rect().min.y <= y {
                        row_idx = i;
                    } else {
                        break;
                    }
                }
                // Rows wrap: walk the newline-terminated rows to find
                // the source line the hovered row belongs to.
                let mut line_idx = 0usize;
                for (i, row) in galley.rows.iter().enumerate() {
                    if i > row_idx {
                        break;
                    }
                    if row.ends_with_newline && i < row_idx {
                        line_idx += 1;
                    }
                }
                Some(line_idx)
            } else {
                None
            }
        });

        let line_row_rect = |line_idx: usize| -> Rect {
            let char = bound_start
                .get(line_idx)
                .copied()
                .unwrap_or(usize::MAX);
            if char == usize::MAX {
                return Rect::NOTHING;
            }
            let anchor = galley
                .pos_from_cursor(egui::text::CCursor::new(char))
                .translate(origin.to_vec2());
            Rect::from_min_max(
                Pos2::new(col.min.x, anchor.min.y),
                Pos2::new(col.max.x, anchor.max.y),
            )
        };

        let pill_h = 19.0;

        // Heading pills ------------------------------------------------
        let first_title = bound_lines.iter().position(|line| !line.trim().is_empty());
        for (li, line) in bound_lines.iter().enumerate() {
            if code_lines[li] { continue; }
            let explicit_level = fold::heading_level(line);
            let level = match explicit_level {
                Some(level) => level,
                None if first_title == Some(li) && is_title_line(line.trim_start()) => 1,
                None => continue,
            };
            let full_line = proj.full_line.get(li).copied().unwrap_or(li);
            let row = line_row_rect(li);
            if row.height() <= 0.0 {
                continue;
            }
            let folded = folds.contains(&full_line);
            let pill_id = egui::Id::new(("boar-hpill", id_salt, bound_start[li]));
            let menu_id = egui::Id::new(("boar-hmenu", id_salt, bound_start[li]));
            let menu_open = ui.memory(|m| m.is_popup_open(menu_id));
            // The live comparison is authoritative: Bear puts the heading
            // attachment in the LEFT gutter, separate from the fold chevron.
            let pill_right = col.min.x - 5.0;
            let pill_left = pill_right - 28.0;
            let pill_rect = Rect::from_min_max(
                Pos2::new(
                    pill_left,
                    row.min.y + ((row.height() - pill_h) / 2.0).max(0.0),
                ),
                Pos2::new(pill_right, row.min.y + ((row.height() - pill_h) / 2.0).max(0.0) + pill_h),
            );
            // The pill's own rect counts as part of the heading, so
            // moving onto it does not hide it again.
            let hot = menu_open
                || point_line == Some(li)
                || caret_line == Some(li)
                || pointer
                    .map(|p| row.contains(p) || pill_rect.contains(p))
                    .unwrap_or(false);

            if hot {
                let resp = ui.interact(pill_rect, pill_id, Sense::click());
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if resp.clicked() {
                    ui.memory_mut(|m| m.toggle_popup(menu_id));
                }
                if resp.hovered() || menu_open {
                    painter.rect_filled(pill_rect.expand2(Vec2::new(1.0, 3.0)), 4, palette.bg_secondary);
                }
                let glyph_x = pill_rect.min.x + 4.0;
                let glyph_y = pill_rect.center().y - 5.0;
                for (i, width) in [14.0, 8.0, 5.0].iter().enumerate() {
                    painter.line_segment([
                        Pos2::new(glyph_x, glyph_y + i as f32 * 4.0),
                        Pos2::new(glyph_x + width, glyph_y + i as f32 * 4.0),
                    ], Stroke::new(1.5, palette.text_secondary));
                }
                painter.text(
                    Pos2::new(glyph_x + 12.0, pill_rect.center().y + 3.0),
                    egui::Align2::LEFT_CENTER,
                    level.to_string(),
                    egui::FontId::proportional(9.0),
                    palette.text_secondary,
                );

                // The menu itself.
                enum MenuAct {
                    Level(usize),
                    ToggleFold,
                    FoldAll,
                    UnfoldAll,
                    CopyLink,
                }
                let mut act: Option<MenuAct> = None;
                let all_headings: BTreeSet<usize> = secs
                    .iter()
                    .filter(|s| fold::heading_level(full_lines[s.anchor]).is_some()
                        || (is_title_line(full_lines[s.anchor].trim_start())
                            && full_lines[..s.anchor].iter().all(|l| l.trim().is_empty())))
                    .map(|s| s.anchor)
                    .collect();
                ui.scope(|ui| {
                egui::popup_below_widget(
                    ui,
                    menu_id,
                    &resp,
                    egui::PopupCloseBehavior::CloseOnClickOutside,
                    |pu| {
                        crate::theme::menu_contents(pu, palette);
                        for n in 1..=6usize {
                            let shortcut = if cfg!(target_os = "macos") {
                                format!("⌘{n}")
                            } else { format!("Ctrl+{n}") };
                            if heading_menu_row(pu, palette, &format!("Heading {n}"),
                                &shortcut, n == level, Some(n)).clicked() {
                                act = Some(MenuAct::Level(n));
                            }
                        }
                        pu.separator();
                        if pu.add_enabled_ui(foldable.contains(&full_line), |pu|
                            heading_menu_row(pu, palette, "Toggle Folding", "", false, None)
                        ).inner.clicked() {
                            act = Some(MenuAct::ToggleFold);
                        }
                        if heading_menu_row(pu, palette, "Fold All Headers", "", false, None).clicked() {
                            act = Some(MenuAct::FoldAll);
                        }
                        if heading_menu_row(pu, palette, "Unfold All Headers", "", false, None).clicked() {
                            act = Some(MenuAct::UnfoldAll);
                        }
                        pu.separator();
                        if heading_menu_row(pu, palette, "Copy Link to Here", "", false, None).clicked() {
                            act = Some(MenuAct::CopyLink);
                        }
                    },
                );
                });
                if let Some(a) = act {
                    egui::Popup::close_id(ui.ctx(), menu_id);
                    match a {
                        MenuAct::Level(n) if editable => {
                            let leading =
                                line.len() - line.trim_start().len();
                            let from = full_char(bound_start[li] + leading);
                            let to =
                                full_char(bound_start[li] + leading + explicit_level.map_or(0, |l| l + 1));
                            if let (Some(fb), Some(tb)) =
                                (char_to_byte(&note.body, from), char_to_byte(&note.body, to))
                            {
                                note.body
                                    .replace_range(fb..tb, &format!("{} ", "#".repeat(n)));
                                changed = true;
                            }
                        }
                        MenuAct::Level(_) => {}
                        MenuAct::ToggleFold => {
                            if foldable.contains(&full_line) { toggle_fold_at(
                                ui,
                                &note.body,
                                folds,
                                full_line,
                                &secs,
                                editor_id,
                                caret_char,
                                &proj,
                                &full_lines,
                            ); }
                        }
                        MenuAct::FoldAll => {
                            *folds = all_headings;
                        }
                        MenuAct::UnfoldAll => folds.clear(),
                        MenuAct::CopyLink => {
                            let heading = line.trim_start().trim_start_matches('#').trim();
                            let anchor = markdown::heading_anchor(heading);
                            ui.ctx().copy_text(format!("[{heading}](#{anchor})"));
                        }
                    }
                    ui.ctx().request_repaint();
                }
            } else if folded {
                // A quiet ellipsis at the pill's place marks the fold
                // and offers the click to unfold.
                let resp = ui.interact(pill_rect, pill_id, Sense::click());
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if resp.clicked() {
                    toggle_fold_at(
                        ui,
                        &note.body,
                        folds,
                        full_line,
                        &secs,
                        editor_id,
                        caret_char,
                        &proj,
                        &full_lines,
                    );
                    ui.ctx().request_repaint();
                }
                painter.text(
                    Pos2::new(pill_left + 8.0, pill_rect.min.y + pill_h / 2.0),
                    egui::Align2::LEFT_CENTER,
                    "…",
                    egui::FontId::proportional(pill_h * 0.62),
                    if resp.hovered() {
                        palette.text_secondary
                    } else {
                        palette.text_tertiary
                    },
                );
            }
        }

        // Side Actions: chevrons at the left margin --------------------
        let margin_hover = pointer
            .map(|p| {
                p.x >= col.min.x - GUTTER_WIDTH
                    && p.x < col.min.x - 1.0
                    && p.y >= col.min.y
                    && p.y <= col.max.y
            })
            .unwrap_or(false);
        if margin_hover {
            for (li, _line) in bound_lines.iter().enumerate() {
                let full_line = proj.full_line.get(li).copied().unwrap_or(li);
                if !foldable.contains(&full_line) {
                    continue;
                }
                let row = line_row_rect(li);
                if row.height() <= 0.0 {
                    continue;
                }
                let folded = folds.contains(&full_line);
                let heading = fold::heading_level(bound_lines[li]).is_some();
                let c = Pos2::new(col.min.x - if heading { 44.0 } else { 18.0 },
                    (row.min.y + row.max.y) / 2.0);
                let chev_rect = Rect::from_center_size(c, Vec2::splat(14.0));
                let chev_id = egui::Id::new(("boar-chev", id_salt, bound_start[li]));
                let resp = ui.interact(chev_rect, chev_id, Sense::click());
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if resp.clicked() {
                    toggle_fold_at(
                        ui,
                        &note.body,
                        folds,
                        full_line,
                        &secs,
                        editor_id,
                        caret_char,
                        &proj,
                        &full_lines,
                    );
                    ui.ctx().request_repaint();
                }
                let color = if resp.hovered() {
                    palette.text
                } else {
                    palette.text_secondary
                };
                if !folded {
                    // Down means expanded; right means folded.
                    painter.line_segment(
                        [Pos2::new(c.x - 3.5, c.y - 1.5), Pos2::new(c.x, c.y + 2.0)],
                        Stroke::new(1.6, color),
                    );
                    painter.line_segment(
                        [Pos2::new(c.x, c.y + 2.0), Pos2::new(c.x + 3.5, c.y - 1.5)],
                        Stroke::new(1.6, color),
                    );
                } else {
                    // A rightward chevron.
                    painter.line_segment(
                        [Pos2::new(c.x - 1.5, c.y - 3.5), Pos2::new(c.x + 2.0, c.y)],
                        Stroke::new(1.6, color),
                    );
                    painter.line_segment(
                        [Pos2::new(c.x + 2.0, c.y), Pos2::new(c.x - 1.5, c.y + 3.5)],
                        Stroke::new(1.6, color),
                    );
                }
            }
        }

        // Copy Code on fenced blocks ----------------------------------
        let mut block_start: Option<usize> = None;
        let mut copy_fence = ('`', 3);
        for li in 0..bound_lines.len() {
            let trimmed = bound_lines[li].trim_start();
            if let Some(marker) = markdown::fence_marker(trimmed) {
                if block_start.is_none() {
                    block_start = Some(li);
                    copy_fence = marker;
                    continue;
                }
                if marker.0 != copy_fence.0 || marker.1 < copy_fence.1
                    || !trimmed[marker.1..].trim().is_empty() { continue; }
                // The closing fence of an open block: offer the copy.
                let first = block_start.unwrap();
                let row = line_row_rect(first);
                let end_row = line_row_rect(li);
                let band = Rect::from_min_max(
                    Pos2::new(col.min.x, row.min.y),
                    Pos2::new(col.max.x, end_row.max.y),
                );
                if let Some(p) = pointer {
                    // Copy Code lives in the side-actions strip at the
                    // left margin (MDSideActionsView copyCodeButtonClicked:),
                    // like the fold chevrons.
                    let pill_rect = Rect::from_min_size(
                        Pos2::new(col.min.x - 42.0, row.min.y),
                        Vec2::splat(24.0),
                    );
                    // The pill's rect is part of the block's hover area.
                    if band.contains(p) || pill_rect.contains(p) {
                        let copy_id =
                            egui::Id::new(("boar-copycode", id_salt, bound_start[first]));
                        let resp = ui.interact(pill_rect, copy_id, Sense::click())
                            .on_hover_text("Copy code");
                        resp.widget_info(|| egui::WidgetInfo::labeled(
                            egui::WidgetType::Button, true, "Copy code"));
                        if resp.hovered() {
                            ui.ctx()
                                .set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if resp.clicked() {
                            let inner: Vec<&str> =
                                bound_lines[first + 1..li].to_vec();
                            ui.ctx().copy_text(inner.join("\n"));
                        }
                        let fill = if resp.hovered() {
                            palette.bg_secondary
                        } else { palette.bg };
                        if resp.hovered() {
                            painter.rect_filled(pill_rect, 5, fill);
                        }
                        // A small copy glyph: two offset rounded pages.
                        let gx = pill_rect.min.x + 6.0;
                        let gy = pill_rect.min.y + 4.0;
                        painter.rect(
                            Rect::from_min_size(Pos2::new(gx + 3.0, gy), Vec2::new(9.0, 11.0)),
                            CornerRadius::same(2),
                            Color32::TRANSPARENT,
                            Stroke::new(1.5, palette.text_secondary),
                            egui::StrokeKind::Middle,
                        );
                        painter.rect(
                            Rect::from_min_size(Pos2::new(gx, gy + 3.0), Vec2::new(9.0, 11.0)),
                            CornerRadius::same(2),
                            fill,
                            Stroke::new(1.5, palette.text_secondary),
                            egui::StrokeKind::Middle,
                        );
                    }
                }
                block_start = None;
            }
        }

        // ⌘' folds the section the caret is in (the original's Toggle
        // Folding shortcut, from its keyboard notes).
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Quote)) {
            if let Some(cl) = caret_line {
                let mut target: Option<usize> = None;
                for j in (0..=cl).rev() {
                    if fold::heading_level(bound_lines[j]).is_some() {
                        // Only a heading that owns a section folds.
                        let fl = proj.full_line.get(j).copied().unwrap_or(j);
                        if foldable.contains(&fl) {
                            target = Some(fl);
                        }
                        break;
                    }
                }
                if let Some(anchor) = target {
                    toggle_fold_at(
                        ui,
                        &note.body,
                        folds,
                        anchor,
                        &secs,
                        editor_id,
                        caret_char,
                        &proj,
                        &full_lines,
                    );
                    ui.ctx().request_repaint();
                }
            }
        }
    }

    if let Some((marker, path)) = delete_image {
        if let Some(range) = image_line_range(&note.body, marker, &path) {
            let projection = fold::project(&note.body, folds);
            let line = note.body[..range.start].bytes().filter(|&byte| byte == b'\n').count();
            let caret = projection.proj_line_of_full(line)
                .map_or(0, |line| projection.line_start[line]);
            let undo_caret = caret + note.body[range.clone()].chars().count();
            let original = note.body.clone();
            let mut updated = original.clone();
            updated.replace_range(range, "");
            fold::apply_edit(&mut note.body, &original, &updated, &fold::identity(&original), folds, None);
            // Folded edits use the restored caret to locate an insertion.
            store_caret(ui.ctx(), editor_id, undo_caret);
            record_editor_undo(ui.ctx(), editor_id, projection.text);
            store_caret(ui.ctx(), editor_id, caret);
            ui.memory_mut(|memory| memory.request_focus(editor_id));
            cursor = Some((caret, caret));
            changed = true;
            ui.ctx().request_repaint();
        }
    }

    let mut table_saved = false;
    if let Some(active) = table.as_mut().filter(|_| table_changed) {
        if let Ok(Some(updated)) = active.replacement(note) {
            let before = fold::project(&note.body, folds).text;
            let original = note.body.clone();
            let identity = fold::identity(&original);
            fold::apply_edit(&mut note.body, &original, &updated, &identity, folds, None);
            record_editor_undo(ui.ctx(), editor_id, before);
            note.touch();
            active.accept_edit(note);
            table_saved = true;
            ui.ctx().request_repaint();
            changed = true;
        }
    }
    if changed && !table_saved {
        note.touch();
    }

    if let (Some(active), Some(backwards)) = (&mut table, table_tab) {
        active.move_focus(backwards);
        ui.ctx().request_repaint();
    }
    if let Some((target, click_x)) = table_target.filter(|_| view_toggle.is_none()) {
        table = match table {
            Some(mut active) if active.start == target.start && active.matches(note) => {
                active.row = target.row;
                active.column = target.column;
                active.focus_cell = true;
                Some(active)
            }
            _ => TableEditor::new(note, target),
        };
        if let Some(active) = &mut table {
            active.click_x = click_x;
            ui.memory_mut(|memory| memory.request_focus(table_cell_id(editor_id, active)));
            ui.ctx().request_repaint();
        }
    }
    if let Some(press) = link_press {
        if (held && !dragging) || link.is_some() {
            // TextEdit can receive the press before the link is painted.
            // Keep its caret outside the link until the click is resolved.
            if let Some(mut state) = egui::text_edit::TextEditState::load(ui.ctx(), editor_id) {
                let (start, end) = cursor_hint;
                let range = (start <= before.chars().count() && end <= before.chars().count()).then(|| {
                    egui::text::CCursorRange::two(egui::text::CCursor::new(start), egui::text::CCursor::new(end))
                });
                state.cursor.set_char_range(range);
                state.store(ui.ctx(), editor_id);
            }
            cursor = Some(cursor_hint);
        }
        if held && !dragging {
            ui.ctx().data_mut(|data| data.insert_temp(link_press_id, Some(press)));
        }
    }
    views.rebase(&note.body);
    if let Some((start, was_rendered)) = view_toggle {
        views.overrides.insert(start, !was_rendered);
        views.body = note.body.clone();
        if was_rendered {
            if let Some(active) = table.as_mut().filter(|table| table.start == start) {
                active.focus_cell = false;
                active.click_x = None;
            }
            let caret = proj.full_line_start.binary_search(&start).ok()
                .and_then(|line| proj.proj_line_of_full(line))
                .map_or(start, |line| proj.line_start[line]);
            store_caret(ui.ctx(), editor_id, caret);
            ui.memory_mut(|memory| memory.request_focus(editor_id));
            cursor = Some((caret, caret));
        } else if let Some(active) = table.as_mut().filter(|table| table.start == start) {
            active.focus_cell = true;
        }
        ui.ctx().request_repaint();
    }
    if let Some(table) = table.filter(|table| table.matches(note)) {
        let source_mode = !views.overrides.get(&table.start).copied().unwrap_or(settings.live_preview);
        let keep_selection = table.focus_cell || table_menu == Some(table.start)
            || ui.memory(|memory| memory.has_focus(table_cell_id(editor_id, &table)))
            || (source_mode && ui.memory(|memory| memory.has_focus(editor_id))
                && cursor.and_then(|(start, _)| char_to_byte(&note.body, full_char(start)))
                    .is_some_and(|byte| table.contains_caret(byte)));
        if keep_selection {
            ui.ctx().data_mut(|data| data.insert_temp(table_id, Some(table)));
        } else {
            ui.ctx().request_repaint();
        }
    }
    if !views.overrides.is_empty() {
        ui.ctx().data_mut(|data| data.insert_temp(views_id, views));
    }

    if let (Some(kind), Some(selection)) = (format_shortcut, cursor) {
        let result = format_note(ui.ctx(), note, folds, selection, kind);
        cursor = Some(result.cursor);
        changed |= result.changed;
    }

    let mut jumped_to_heading = false;
    if let Some(LinkTarget::Heading(anchor)) = &link {
        if let Some(block) = markdown::blocks(&note.body).into_iter().find(|block| {
            matches!(&block.kind, BlockKind::Heading(_, text) if markdown::heading_anchor(text) == *anchor)
        }) {
            let caret = note.body.split_inclusive('\n').take(block.line).map(|line| line.chars().count()).sum();
            jump_to_source(ui.ctx(), id_salt, (caret, caret), true);
            jumped_to_heading = true;
            link = None;
        }
    }
    let source_caret = TextEdit::load_state(ui.ctx(), editor_id)
        .and_then(|state| state.cursor.char_range())
        .map(|range| {
            if folds.is_empty() { range.primary.index }
            else if changed { fold::project(&note.body, folds).full_char(range.primary.index) }
            else { proj.full_char(range.primary.index) }
        });
    EditorResult { changed, cursor, selection_drag_y, link, clipboard_error, source_caret, clicked_caret, jumped_to_heading, link_caret }
}

fn take_format_shortcut(ui: &Ui) -> Option<crate::formatting::FormatKind> {
    use crate::formatting::FormatKind::*;
    let command = egui::Modifiers::COMMAND;
    let shifted = command | egui::Modifiers::SHIFT;
    let formats = [
        (command, egui::Key::B, Bold), (command, egui::Key::I, Italic),
        (shifted, egui::Key::U, Bullet), (command, egui::Key::U, Underline),
        (shifted, egui::Key::S, Strike), (shifted, egui::Key::H, Highlight),
        (command, egui::Key::E, Code), (shifted, egui::Key::K, Link),
        (shifted, egui::Key::L, Todo),
        (command, egui::Key::Num0, Heading(0)), (command, egui::Key::Num1, Heading(1)),
        (command, egui::Key::Num2, Heading(2)), (command, egui::Key::Num3, Heading(3)),
        (command, egui::Key::Num4, Heading(4)), (command, egui::Key::Num5, Heading(5)),
        (command, egui::Key::Num6, Heading(6)),
    ];
    ui.input_mut(|input| {
        let mut shortcut = None;
        for (modifiers, key, kind) in formats {
            if input.consume_key(modifiers, key) {
                shortcut.get_or_insert(kind);
            }
        }
        shortcut
    })
}

/// What Return does at `caret` in `text`, following the original: a list
/// item continues with a fresh marker on the next line — a bullet at the
/// same indent, a numbered item with the next number, a task unchecked —
/// while an item with no text ends the list instead (its marker is
/// dropped and the line is left blank).
enum ListEnter {
    /// Insert `\n` + indent + marker at the caret.
    Continue {
        indent: String,
        marker: String,
    },
    /// The item is empty: clear the whole line.
    End {
        line_start: usize,
        line_end: usize,
    },
    /// An ordinary paragraph: Return just makes a newline.
    Plain,
}

fn list_item_start(text: &str, start: usize, end: usize) -> (usize, usize) {
    let line = &text[start..end];
    let mut candidate = start;
    let mut available_indent = line.len() - line.trim_start().len();
    while candidate > 0 {
        let previous_end = candidate - 1;
        candidate = text[..previous_end].rfind('\n').map_or(0, |index| index + 1);
        let previous = &text[candidate..previous_end];
        if !previous.ends_with("  ") {
            break;
        }
        let trimmed = previous.trim_start();
        let leading = previous.len() - trimmed.len();
        if let Some((marker, _)) = markdown::list_marker_len(trimmed) {
            let indent = leading + marker;
            if indent <= available_indent
                && markdown::list_break_continues(previous, line, indent)
            {
                return (candidate, indent);
            }
        }
        available_indent = available_indent.min(previous.len() - previous.trim_start().len());
    }
    let trimmed = line.trim_start();
    let marker = markdown::list_marker_len(trimmed).map_or(0, |(len, _)| len);
    (start, line.len() - trimmed.len() + marker)
}

fn list_enter_at(text: &str, caret: usize) -> ListEnter {
    let cb = char_to_byte(text, caret).unwrap_or(text.len());
    let ls = text[..cb].rfind('\n').map(|i| i + 1).unwrap_or(0);
    if terminal_code(&text[..ls]).is_some_and(|b| b.closing.is_none()) {
        return ListEnter::Plain;
    }
    let le = text[cb..]
        .find('\n')
        .map(|i| cb + i)
        .unwrap_or(text.len());
    let (item_start, _) = list_item_start(text, ls, le);
    let line = if item_start == ls {
        &text[ls..le]
    } else {
        text[item_start..ls].split('\n').next().unwrap()
    };
    let indent_len = line.len() - line.trim_start().len();
    let trimmed = &line[indent_len..];
    let has_continuation = item_start != ls || markdown::list_marker_len(trimmed).is_some_and(|(len, _)| {
        text.get(le + 1..).and_then(|rest| rest.split('\n').next())
            .is_some_and(|next| markdown::list_break_continues(line, next, indent_len + len))
    });
    if trimmed.is_empty() {
        return ListEnter::Plain;
    }
    let end = || ListEnter::End {
        line_start: ls,
        line_end: le,
    };
    let go = |marker: String| ListEnter::Continue {
        indent: line[..indent_len].to_string(),
        marker,
    };
    if let Some(quoted) = trimmed.strip_prefix('>') {
        let first = text[..ls].lines().rev()
            .map(str::trim_start)
            .take_while(|line| line.starts_with('>'))
            .last()
            .unwrap_or(trimmed);
        if markdown::callout_header(first[1..].trim_start()).is_some() {
            return if quoted.trim().is_empty() { end() } else { go("> ".into()) };
        }
    }
    if markdown::parse_task(trimmed).is_some() {
        // `- [x]` is five bytes, then an optional space.
        let bullet = trimmed.chars().next().unwrap_or('-');
        if !has_continuation && trimmed[5..].trim().is_empty() {
            end()
        } else {
            go(format!("{bullet} [ ] "))
        }
    } else if trimmed.starts_with("- ")
        || trimmed.starts_with("* ")
        || trimmed.starts_with("+ ")
    {
        if !has_continuation && trimmed[2..].trim().is_empty() {
            end()
        } else {
            go(trimmed[..2].to_string())
        }
    } else if let Some((n, _)) = markdown::parse_numbered(trimmed) {
        let digits = trimmed
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .count();
        let sep = trimmed.chars().nth(digits).unwrap_or('.');
        if !has_continuation && trimmed[digits + 1..].trim().is_empty() {
            end()
        } else {
            go(format!("{}{sep} ", n.saturating_add(1)))
        }
    } else {
        ListEnter::Plain
    }
}

fn indent_lines(text: &str, selection: (usize, usize), outdent: bool) -> Option<(String, (usize, usize))> {
    let a = char_to_byte(text, selection.0.min(selection.1))?;
    let b = char_to_byte(text, selection.0.max(selection.1))?;
    let first = text[..a].rfind('\n').map_or(0, |i| i + 1);
    let last_end = if a != b && text.as_bytes().get(b - 1) == Some(&b'\n') { b - 1 } else { b };
    let last = text[..last_end].rfind('\n').map_or(0, |i| i + 1);
    let first_end = text[first..].find('\n').map_or(text.len(), |i| first + i);
    let first_line = text[..first].bytes().filter(|&b| b == b'\n').count();
    let code = markdown::code_line_mask(text);
    let start = if code[first_line] { first } else { list_item_start(text, first, first_end).0 };
    if a == b && (code[first_line] || markdown::list_marker_len(text[start..].lines().next()?.trim_start()).is_none()) {
        return None;
    }

    let mut updated = text[..start].to_owned();
    let mut row_byte = start;
    let mut old_row = text[..start].chars().count();
    let mut new_row = old_row;
    let mut cursor = selection;
    let mut root = None;
    let mut continuation = None;
    let first_line = first_line - text[start..first].bytes().filter(|&b| b == b'\n').count();

    for (row, &in_code) in text[start..].split_inclusive('\n').zip(&code[first_line..]) {
        let line = row.trim_end_matches(['\r', '\n']);
        let trimmed = line.trim_start_matches([' ', '\t']);
        let indent = line.len() - trimmed.len();
        let marker = if in_code || trimmed.starts_with(char::is_whitespace) {
            None
        } else {
            markdown::list_marker_len(trimmed)
        };
        let continued = continuation.take().filter(|&(content_indent, _)| !in_code && indent >= content_indent);
        let nested = root.filter(|&(depth, _)| marker.is_some() && indent > depth);
        let selected = row_byte <= last;
        let delta = if let Some((_, delta)) = continued.or(nested) {
            delta
        } else {
            if !selected {
                break;
            }
            root = None;
            if outdent { -(indent.min(2) as isize) } else { 2 }
        };

        let mut old_prefix = indent;
        let mut prefix = match delta {
            0 => line[..indent].to_owned(),
            1.. => format!("{}{}", " ".repeat(delta as usize), &line[..indent]),
            _ => line[delta.unsigned_abs().min(indent)..indent].to_owned(),
        };
        if let Some((len, kind)) = marker.filter(|_| continued.is_none()) {
            if nested.is_none() {
                root = Some((indent, delta));
            }
            old_prefix += len;
            let marker = &line[indent..old_prefix];
            if kind == "number" && nested.is_none() && delta != 0 {
                let digits = marker.bytes().take_while(u8::is_ascii_digit).count();
                prefix.push_str(&next_indented_number(&updated, prefix.len()).to_string());
                prefix.push_str(&marker[digits..]);
            } else {
                prefix.push_str(marker);
            }
            if line.ends_with("  ") {
                continuation = Some((old_prefix, prefix.len() as isize - old_prefix as isize));
            }
        } else if let Some(previous) = continued.filter(|_| line.ends_with("  ")) {
            continuation = Some(previous);
        }
        if line.is_empty() {
            prefix.clear();
        }

        let row_chars = row.chars().count();
        let prefix_chars = prefix.chars().count();
        let map = |at: usize| {
            let column = at - old_row;
            new_row + if column >= old_prefix {
                prefix_chars + column - old_prefix
            } else if a == b && marker.is_some() {
                prefix_chars
            } else {
                column.min(prefix_chars)
            }
        };
        let remap = |at: usize, target: &mut usize| {
            if (old_row..old_row + row_chars).contains(&at) || (at == old_row + row_chars && !row.ends_with('\n')) {
                *target = map(at);
            }
        };
        remap(selection.0, &mut cursor.0);
        remap(selection.1, &mut cursor.1);
        updated.push_str(&prefix);
        updated.push_str(&row[old_prefix..]);
        row_byte += row.len();
        old_row += row_chars;
        new_row += row_chars - old_prefix + prefix_chars;
    }
    for (at, target) in [(selection.0, &mut cursor.0), (selection.1, &mut cursor.1)] {
        if at >= old_row {
            *target = new_row + at - old_row;
        }
    }
    updated.push_str(&text[row_byte..]);
    Some((updated, cursor))
}

fn next_indented_number(previous: &str, depth: usize) -> usize {
    previous.lines().rev().find_map(|line| {
        let trimmed = line.trim_start_matches([' ', '\t']);
        let indent = line.len() - trimmed.len();
        (indent <= depth).then(|| {
            if indent == depth {
                markdown::parse_numbered(trimmed).map_or(1, |(number, _)| number.saturating_add(1))
            } else {
                1
            }
        })
    }).unwrap_or(1)
}

fn char_to_byte(text: &str, char_idx: usize) -> Option<usize> {
    if char_idx > text.chars().count() {
        return None;
    }
    Some(
        text.char_indices()
            .nth(char_idx)
            .map(|(i, _)| i)
            .unwrap_or(text.len()),
    )
}

/// The marker that opens the list item on `caret`'s line, as a character
/// range in `text`: `(start, end)` where `start` follows the item's
/// indent and `end` is the first character of the item's text. `None`
/// when the line is not a bullet, task or numbered item.
fn list_marker_range_at(text: &str, caret: usize) -> Option<(usize, usize)> {
    let cb = char_to_byte(text, caret)?;
    let ls = text[..cb].rfind('\n').map(|i| i + 1).unwrap_or(0);
    if terminal_code(&text[..ls]).is_some_and(|b| b.closing.is_none()) {
        return None;
    }
    let le = text[cb..]
        .find('\n')
        .map(|i| cb + i)
        .unwrap_or(text.len());
    if list_item_start(text, ls, le).0 != ls {
        return None;
    }
    let line = &text[ls..le];
    let indent = line.len() - line.trim_start().len();
    let trimmed = &line[indent..];
    let (marker_chars, _) = markdown::list_marker_len(trimmed)?;
    let ms = text[..ls].chars().count() + line[..indent].chars().count();
    Some((ms, ms + marker_chars))
}

fn heading_marker_at(overlays: &[Overlay], caret: usize) -> Option<(usize, usize)> {
    overlays.iter().find_map(|overlay| match overlay {
        Overlay::HeadingMarker { start, end } if (*start..*end).contains(&caret) =>
            Some((*start, *end)),
        _ => None,
    })
}

fn heading_navigation_key(key: egui::Key) -> bool {
    matches!(key, egui::Key::ArrowLeft | egui::Key::ArrowRight |
        egui::Key::ArrowUp | egui::Key::ArrowDown | egui::Key::Home | egui::Key::End)
}

fn move_across_heading_markers(
    ui: &Ui, editor_id: egui::Id, galley: &Galley, overlays: &[Overlay],
) -> Option<egui::text::CCursorRange> {
    let mut state = TextEdit::load_state(ui.ctx(), editor_id)?;
    let mut range = state.cursor.range(galley)?;
    let os = ui.os();
    let handled = ui.input(|input| {
        let mut adjusted = false;
        let mut handled = Vec::new();
        for (index, event) in input.events.iter().enumerate() {
            let (key, modifiers) = match event {
                egui::Event::Key { key, modifiers, pressed: true, .. } if heading_navigation_key(*key) =>
                    (*key, *modifiers),
                egui::Event::Key { pressed: true, .. } | egui::Event::Text(_) | egui::Event::Paste(_)
                | egui::Event::Copy | egui::Event::Cut | egui::Event::AccessKitActionRequest(_)
                | egui::Event::Ime(egui::ImeEvent::Preedit(_) | egui::ImeEvent::Commit(_)) => break,
                _ => continue,
            };
            let previous = range;
            range.on_key_press(os, galley, &modifiers, key);
            if let Some((start, end)) = heading_marker_at(overlays, range.primary.index) {
                let step_left = key == egui::Key::ArrowLeft
                    && (previous.is_empty() || modifiers.shift)
                    && range.primary.index < previous.primary.index
                    && !modifiers.alt && !modifiers.ctrl && !modifiers.mac_cmd;
                range.primary = egui::text::CCursor::new(if step_left && start > 0 { start - 1 } else { end });
                if !modifiers.shift {
                    range.secondary = range.primary;
                }
                adjusted = true;
            }
            handled.push(index);
        }
        adjusted.then_some(handled)
    })?;
    // Apply the visual movement before TextEdit handles any following insertion.
    ui.input_mut(|input| {
        let mut index = 0;
        input.events.retain(|_| {
            let keep = handled.binary_search(&index).is_err();
            index += 1;
            keep
        });
    });
    state.cursor.set_char_range(Some(range));
    state.store(ui.ctx(), editor_id);
    Some(range)
}

fn move_home_in_list(ui: &Ui, editor_id: egui::Id, text: &str, galley: &Galley) -> Option<egui::text::CCursor> {
    let mut state = TextEdit::load_state(ui.ctx(), editor_id)?;
    let mut range = state.cursor.char_range()?;
    let (marker, start) = list_marker_range_at(text, range.primary.index)?;
    if galley.cursor_begin_of_row(&range.primary).index > marker
        || !matches!(text.chars().nth(marker), Some('-' | '*' | '+'))
    {
        return None;
    }

    let mut extend = None;
    ui.input_mut(|input| input.events.retain(|event| {
        match event {
            egui::Event::Key { key: egui::Key::Home, pressed: true, modifiers, .. }
                if modifiers.is_none() || *modifiers == egui::Modifiers::SHIFT =>
            {
                extend = Some(modifiers.shift);
                false
            }
            _ => true,
        }
    }));
    let padding = text.chars().skip(start).take_while(|ch| matches!(ch, ' ' | '\t')).count();
    let caret = egui::text::CCursor::new(start + padding);
    if extend? {
        range.primary = caret;
        range.h_pos = None;
    } else {
        range = egui::text::CCursorRange::one(caret);
    }
    state.cursor.set_char_range(Some(range));
    state.store(ui.ctx(), editor_id);
    Some(caret)
}

/// Backspace on a list item eats the whole marker: the caret inside it
/// or at its end (the start of the item's text). The brackets are never
/// text on the live page, so they can never reappear mid-delete — the
/// marker goes the way the original's attachment cells go, as one unit.
fn backspace_marker_range(text: &str, caret: usize) -> Option<(usize, usize)> {
    list_marker_range_at(text, caret).filter(|&(ms, me)| caret > ms && caret <= me)
}

/// Delete eats the marker from the front: the caret at its start or
/// inside it. At the marker's end Delete is the ordinary kind again —
/// the character to the right is the item's text.
fn delete_marker_range(text: &str, caret: usize) -> Option<(usize, usize)> {
    list_marker_range_at(text, caret).filter(|&(ms, me)| caret >= ms && caret < me)
}

/// A selection bound that lands strictly inside a list marker snaps to
/// the marker's edge: a marker cannot be half-selected, the way the
/// original's attachment cells cannot, so an edit over it removes it
/// whole instead of leaving bracket remains behind.
fn snap_selection_to_markers(text: &str, a: usize, b: usize) -> (usize, usize) {
    let (mut lo, mut hi) = (a.min(b), a.max(b));
    if let Some((ms, me)) = list_marker_range_at(text, lo) {
        if lo > ms && lo < me {
            lo = ms;
        }
    }
    if let Some((ms, me)) = list_marker_range_at(text, hi) {
        if hi > ms && hi < me {
            hi = me;
        }
    }
    (lo, hi)
}

/// Events that would change the source in a read-only note. Selection
/// keys, copy, find and navigation stay available.
fn edits_text(event: &egui::Event) -> bool {
    match event {
        egui::Event::Text(_) | egui::Event::Paste(_) | egui::Event::Cut => true,
        egui::Event::Key { key, pressed: true, modifiers, .. } => {
            if matches!(key, egui::Key::Backspace | egui::Key::Delete) {
                return true;
            }
            if *key == egui::Key::Enter {
                return true;
            }
            modifiers.command
                && matches!(
                    key,
                    egui::Key::Z | egui::Key::Y | egui::Key::V | egui::Key::X
                )
        }
        _ => false,
    }
}

/// The keys that are about to replace or delete the current selection.
fn edit_key_in_frame(events: &[egui::Event]) -> bool {
    events.iter().any(|e| match e {
        egui::Event::Key {
            key: egui::Key::Backspace | egui::Key::Delete,
            pressed: true,
            ..
        } => true,
        egui::Event::Key {
            key: egui::Key::X | egui::Key::V,
            pressed: true,
            modifiers,
            ..
        } if modifiers.command => true,
        egui::Event::Text(_) | egui::Event::Paste(_) => true,
        _ => false,
    })
}

#[derive(Default)]
struct ReadingInline {
    graphics: Vec<InlineGraphic>,
    footnotes: Vec<(usize, usize, String)>,
    links: Vec<(usize, usize, LinkTarget)>,
}

fn rich_job(
    tokens: Vec<markdown::Token>,
    palette: &Palette,
    settings: &Settings,
    size: f32,
    bold: bool,
    italic: bool,
    strike: bool,
    color: Color32,
    width: f32,
    mut reading: Option<(&mut ReadingInline, Option<&Ui>)>,
) -> (egui::text::LayoutJob, Vec<(usize, usize)>) {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = width;
    job.break_on_newline = true;
    let mut tags = Vec::new();
    let mut offset = 0usize;
    for token in tokens {
        let style = token.style;
        let mut fmt = style_format(palette, settings, style, size, bold, italic,
            if bold { 1.3 } else { body_line_height(settings) });
        if strike {
            fmt.strikethrough = Stroke::new(1.0, palette.text_secondary);
        }
        if color != palette.text && !style.link && !style.tag {
            fmt.color = color;
        }
        if style.marker {
            continue;
        }
        if style.math {
            if let Some((visuals, Some(ui))) = reading.as_mut() {
                if let Some(graphic) = append_inline_graphic(ui, &mut job, &token.text, &fmt, color, offset) {
                    visuals.graphics.push(graphic);
                    offset += token.text.chars().count();
                    continue;
                }
            }
            let source = format!("${}$", token.text);
            offset += source.chars().count();
            job.append(&source, 0.0, fmt);
            continue;
        }
        let len = token.text.chars().count();
        if let Some((visuals, _)) = reading.as_mut() {
            if let Some(target) = LinkTarget::from_token(&token) {
                visuals.links.push((offset, offset + len, target));
            }
        }
        if style.footnote {
            fmt.color = palette.accent;
            fmt.font_id.size *= 0.8;
            fmt.valign = Align::TOP;
            if let Some((visuals, _)) = reading.as_mut() {
                visuals.footnotes.push((offset, offset + len, token.text.clone()));
            }
        }
        if style.tag {
            tags.push((offset, offset + len));
        }
        job.append(&token.text, 0.0, fmt);
        offset += len;
    }
    crate::emoji::prepare(&mut job);
    (job, tags)
}

/// Rounded tag pills. A single tag gets the full horizontal padding;
/// two adjacent tags split the space between them, so the chips keep a
/// clear gap instead of merging into one long bar.
fn link_rects(
    galley: &Galley, origin: Pos2, clip: Rect, start: usize, end: usize,
) -> impl Iterator<Item = Rect> + '_ {
    galley.rows.iter().scan(0, move |offset, row| {
        if *offset >= end {
            return None;
        }
        let row_end = *offset + row.glyphs.len();
        let rect = if start < row_end && *offset < end {
            let first = &row.glyphs[start.saturating_sub(*offset)];
            let last = &row.glyphs[end.min(row_end) - *offset - 1];
            let rect = Rect::from_min_max(
                Pos2::new(row.pos.x + first.pos.x, row.rect().top()),
                Pos2::new(row.pos.x + last.max_x(), row.rect().bottom()),
            ).translate(origin.to_vec2()).intersect(clip);
            rect.is_positive().then_some(rect)
        } else {
            None
        };
        *offset = row_end + usize::from(row.ends_with_newline);
        Some(rect)
    }).flatten()
}

fn clicked_link(
    ui: &Ui, galley: &Galley, origin: Pos2, clip: Rect, id: egui::Id, start: usize, end: usize,
) -> bool {
    link_rects(galley, origin, clip, start, end).enumerate().any(|(index, rect)| {
        ui.interact(rect, id.with(("link", start, index)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
    })
}

fn tag_pill_rects(
    galley: &Galley,
    tags: &[(usize, usize)],
    origin: Pos2,
    pad: f32,
) -> Vec<Rect> {
    let spans: Vec<(f32, f32, f32, f32)> = tags
        .iter()
        .map(|&(start, end)| {
            let first = galley.pos_from_cursor(egui::text::CCursor::new(start));
            let last = galley.pos_from_cursor(egui::text::CCursor::new(end));
            let right = if (last.min.y - first.min.y).abs() < 0.5 {
                last.min.x
            } else {
                first.max.x
            };
            (
                origin.x + first.min.x,
                origin.x + right,
                origin.y + first.min.y,
                origin.y + first.max.y,
            )
        })
        .collect();
    spans
        .iter()
        .enumerate()
        .map(|(i, &(left, right, top, bottom))| {
            let left_pad = if i == 0 {
                pad
            } else {
                let gap = (left - spans[i - 1].1).max(0.0);
                ((gap - 2.0) * 0.5).clamp(1.0, pad)
            };
            let right_pad = if i + 1 == spans.len() {
                pad
            } else {
                let gap = (spans[i + 1].0 - right).max(0.0);
                ((gap - 2.0) * 0.5).clamp(1.0, pad)
            };
            Rect::from_min_max(
                Pos2::new(left - left_pad, top - 2.5),
                Pos2::new((right + right_pad).max(left + 8.0), bottom + 2.5),
            )
        })
        .collect()
}

/// Pills for the tags in a laid-out galley, so the reading view also
/// shows them as rounded chips rather than coloured text.
fn tag_pills(
    galley: &Galley,
    tags: &[(usize, usize)],
    origin: Pos2,
    color: Color32,
    pad: f32,
) -> Vec<egui::Shape> {
    tag_pill_rects(galley, tags, origin, pad)
        .into_iter()
        .map(|pill| {
            egui::Shape::rect_filled(
                pill,
                CornerRadius::same((pill.height() / 2.0) as u8),
                color,
            )
        })
        .collect()
}

#[derive(Default)]
struct ReadingNavigation<'a> {
    link_definitions: markdown::ReferenceLinks<'a>,
    definitions: HashMap<String, Rect>,
    references: HashMap<String, Rect>,
    jump: Option<(String, bool)>,
    link: Option<LinkTarget>,
}

fn reader_text(
    ui: &mut Ui,
    text: &str,
    palette: &Palette,
    settings: &Settings,
    size: f32,
    style: InlineStyle,
    color: Color32,
    navigation: &mut ReadingNavigation<'_>,
) -> Rect {
    let width = ui.available_width();
    let mut reading = ReadingInline::default();
    let tokens = markdown::parse_inline_with_references(text, false, Some(&navigation.link_definitions));
    let (job, tags) = rich_job(
        tokens,
        palette,
        settings,
        size,
        style.bold,
        style.italic,
        style.strike,
        color,
        width,
        Some((&mut reading, Some(ui))),
    );
    let galley = layout_markdown_job(ui, job);
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, galley.size().y), Sense::hover());
    let pills = tag_pills(&galley, &tags, rect.min, palette.bg_secondary, size * 0.45);
    for pill in pills {
        ui.painter().add(pill);
    }
    ui.painter().galley(rect.min, galley.clone(), palette.text);
    crate::emoji::paint(ui.painter(), &galley, rect.min);
    for (start, texture, size, ascent) in reading.graphics {
        paint_graphic(ui.painter(), &texture, inline_graphic_rect(&galley, start, size, ascent, rect.min));
    }
    for (start, end, target) in reading.links {
        if clicked_link(ui, &galley, rect.min, ui.clip_rect(), response.id, start, end) {
            navigation.link = Some(target);
        }
    }
    for (start, end, label) in reading.footnotes {
        for (row, hit) in tag_pill_rects(&galley, &[(start, end)], rect.min, 2.0).into_iter().enumerate() {
            if !navigation.definitions.contains_key(&label) {
                continue;
            }
            navigation.references.entry(label.clone()).or_insert(hit);
            if ui.interact(hit, response.id.with((start, row)), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Go to footnote").clicked()
            {
                navigation.jump = Some((label.clone(), false));
            }
        }
    }
    rect
}

#[derive(Clone, Debug)]
struct TableCell {
    galley: Arc<Galley>,
    links: Vec<(usize, usize, LinkTarget)>,
}

#[derive(Clone, Debug)]
pub struct TableRow {
    cells: Vec<TableCell>,
    cell_width: f32,
    height: f32,
    header: bool,
}

impl TableRow {
    const PADDING: f32 = 8.0;

    fn layout(
        ui: &Ui, palette: &Palette, settings: &Settings, width: f32, cells: &[String],
        alignment: &[TableAlignment], header: bool, references: Option<&markdown::ReferenceLinks<'_>>,
    ) -> Self {
        let size = settings.font_size * 0.9;
        let cell_width = width / cells.len() as f32;
        let content_width = (cell_width - 2.0 * Self::PADDING).max(1.0);
        let cells: Vec<_> = cells.iter().zip(alignment).map(|(cell, alignment)| {
            let text = if cell.is_empty() { " " } else { cell.as_str() };
            let tokens = markdown::parse_inline_with_references(text, false, references);
            let mut reading = ReadingInline::default();
            let (mut job, _) = rich_job(tokens, palette, settings, size, header, false, false,
                palette.text, content_width, references.map(|_| (&mut reading, None)));
            job.wrap.break_anywhere = true;
            job.halign = match alignment {
                TableAlignment::Left => Align::LEFT,
                TableAlignment::Center => Align::Center,
                TableAlignment::Right => Align::RIGHT,
            };
            TableCell { galley: layout_markdown_job(ui, job), links: reading.links }
        }).collect();
        let height = cells.iter().map(|cell| cell.galley.size().y).fold(size, f32::max) + 2.0 * Self::PADDING;
        Self { cells, cell_width, height: height.round(), header }
    }

    fn cell_placement(&self, origin: Pos2, column: usize, cell: &TableCell) -> (Rect, Pos2) {
        let position = origin + Vec2::new(column as f32 * self.cell_width, 0.0);
        let rect = Rect::from_min_size(position, Vec2::new(self.cell_width, self.height));
        let x = match cell.galley.job.halign {
            Align::Min => rect.left() + Self::PADDING,
            Align::Center => rect.center().x,
            Align::Max => rect.right() - Self::PADDING,
        };
        (rect, Pos2::new(x, rect.top() + Self::PADDING))
    }

    fn link_at(
        &self, ui: &Ui, origin: Pos2, clip: Rect, pointer: Pos2, editing_column: Option<usize>,
    ) -> Option<(usize, usize, &LinkTarget)> {
        self.cells.iter().enumerate().find_map(|(column, cell)| {
            let (rect, origin) = self.cell_placement(origin, column, cell);
            let clip = clip.intersect(rect);
            if editing_column == Some(column) || !clip.contains(pointer) {
                return None;
            }
            cell.links.iter().find_map(|(start, end, target)| {
                link_rects(&cell.galley, origin, clip, *start, *end)
                    .any(|rect| rect.contains(pointer) && ui.rect_contains_pointer(rect))
                    .then_some((column, *start, target))
            })
        })
    }

    fn paint(&self, painter: &egui::Painter, origin: Pos2, palette: &Palette, active: Option<(bool, usize)>) {
        for (index, cell) in self.cells.iter().enumerate() {
            let (rect, origin) = self.cell_placement(origin, index, cell);
            if self.header {
                painter.rect_filled(rect, 0, palette.bg_secondary);
            }
            if active.is_some_and(|(row, column)| row || column == index) {
                painter.rect_filled(rect, 0, palette.selection.gamma_multiply(0.35));
            }
            painter.rect_stroke(rect, 0, Stroke::new(0.5, palette.border), egui::StrokeKind::Inside);
            let painter = painter.with_clip_rect(rect);
            painter.galley(origin, cell.galley.clone(), palette.text);
            crate::emoji::paint(&painter, &cell.galley, origin);
        }
    }
}

fn show_graphic(ui: &mut Ui, kind: Graphic, source: &str, palette: &Palette, size: f32) -> bool {
    let Some((texture, _)) = kind.texture(ui.ctx(), source, palette.text, size) else {
        return false;
    };
    let size = rich_content::fit(texture.size_vec2(), ui.available_width(), 460.0);
    ui.vertical_centered(|ui| {
        ui.add(egui::Image::new((texture.id(), size)).alt_text(kind.alt()));
    });
    true
}

/// Bear's reading view. Checkboxes are live and toggle the source line.
pub fn show_preview(
    ui: &mut Ui,
    note: &mut Note,
    settings: &Settings,
    palette: &Palette,
    width: f32,
    find: Option<&str>,
) -> (Option<LinkTarget>, bool) {
    let blocks = markdown::blocks(&note.body);
    let target_line = take_source_jump(ui.ctx(), &note.id).map(|((start, _), _)| source_line(&note.body, start));
    let mut jumped = false;
    let mut navigation = ReadingNavigation {
        link_definitions: markdown::reference_links(&blocks),
        ..Default::default()
    };
    let normal = InlineStyle::default();
    let bold = InlineStyle { bold: true, ..normal };
    for block in &blocks {
        if let BlockKind::Paragraph(text) = &block.kind {
            if let Some((label, _)) = markdown::footnote_definition(text) {
                navigation.definitions.insert(label.to_owned(), Rect::NOTHING);
            }
        }
    }
    let body_size = settings.font_size;
    let mut headings = Vec::new();
    let mut changed = false;
    for (bi, block) in blocks.iter().enumerate() {
        let top = ui.next_widget_position();
        match &block.kind {
            BlockKind::Empty => {
                ui.add_space(body_size * 0.55 * settings.paragraph_spacing);
            }
            BlockKind::Heading(level, text) => {
                let lv = (*level).min(6);
                let size = body_size * [1.65, 1.42, 1.25, 1.125, 1.0, 1.0][lv - 1];
                ui.add_space(body_size * (0.55 + 0.12 * (6 - lv) as f32));
                let rect = reader_text(ui, text, palette, settings, size, bold, palette.heading(), &mut navigation);
                headings.push((text, rect));
                ui.add_space(body_size * 0.15);
            }
            BlockKind::Paragraph(text) if markdown::reference_definition(text).is_some() => {}
            BlockKind::Paragraph(text) => {
                if let Some((label, definition)) = markdown::footnote_definition(text) {
                    ui.horizontal_top(|ui| {
                        let response = ui.add(Label::new(RichText::new(label)
                            .color(palette.accent).size(body_size * 0.8)).sense(Sense::click()))
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text("Go to reference");
                        navigation.definitions.insert(label.to_owned(), response.rect);
                        if response.clicked() {
                            navigation.jump = Some((label.to_owned(), true));
                        }
                        reader_text(ui, definition, palette, settings, body_size, normal, palette.text, &mut navigation);
                    });
                } else {
                    reader_text(ui, text, palette, settings, body_size, normal, palette.text, &mut navigation);
                }
                ui.add_space(body_size * 0.18 * settings.paragraph_spacing);
            }
            BlockKind::Quote(text) if markdown::callout(text).is_some() => {
                let (kind, title, body) = markdown::callout(text).unwrap();
                let color = callout_color(kind);
                egui::Frame::new().fill(color.gamma_multiply(0.17))
                    .stroke(Stroke::new(1.0_f32, color.gamma_multiply(0.55)))
                    .corner_radius(5)
                    .inner_margin(egui::Margin::symmetric(18, 12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_top(|ui| {
                            let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(body_size.max(16.0)), Sense::hover());
                            paint_callout_icon(ui.painter(), icon_rect, kind, palette.text);
                            reader_text(ui, title, palette, settings, body_size, bold, palette.text, &mut navigation);
                        });
                        if !body.is_empty() {
                            ui.add_space(4.0);
                            for line in body.lines() {
                                reader_text(ui, line, palette, settings, body_size, normal, palette.text, &mut navigation);
                            }
                        }
                    });
                ui.add_space(body_size * 0.25);
            }
            BlockKind::Quote(text) => {
                let mut frame = egui::Frame::none();
                frame.fill = palette.bg_secondary;
                frame.inner_margin = egui::Margin::symmetric(12, 8);
                frame.stroke = Stroke::new(0.0, Color32::TRANSPARENT);
                frame.show(ui, |ui| {
                    reader_text(ui, text, palette, settings, body_size,
                        InlineStyle { italic: true, ..normal }, palette.text_secondary, &mut navigation);
                });
                ui.add_space(body_size * 0.25);
            }
            BlockKind::Bullet { level, text } => {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(*level as f32 * 30.0);
                    let (rect, _) = ui.allocate_exact_size(
                        Vec2::new(body_size * BULLET_COLUMN_EM, body_size * 1.4), Sense::hover());
                    let center = Pos2::new(rect.left() + body_size * BULLET_CENTER_EM, rect.center().y);
                    let radius = 2.8;
                    match level % 4 {
                        0 => { ui.painter().circle_filled(center, radius, palette.accent); }
                        1 => { ui.painter().circle_stroke(center, radius, Stroke::new(1.3, palette.accent)); }
                        2 | 3 => {
                            let points = [
                                Pos2::new(center.x, center.y - radius),
                                Pos2::new(center.x + radius, center.y),
                                Pos2::new(center.x, center.y + radius),
                                Pos2::new(center.x - radius, center.y),
                            ];
                            if *level % 4 == 2 {
                                ui.painter().add(egui::Shape::convex_polygon(points.to_vec(), palette.accent, Stroke::NONE));
                            } else {
                                ui.painter().add(egui::Shape::closed_line(points.to_vec(), Stroke::new(1.3, palette.accent)));
                            }
                        }
                        _ => unreachable!(),
                    }
                    reader_text(ui, text, palette, settings, body_size, normal, palette.text, &mut navigation);
                });
            }
            BlockKind::Numbered {
                level,
                number,
                text,
            } => {
                ui.horizontal_top(|ui| {
                    ui.add_space(*level as f32 * 18.0);
                    ui.add_sized(
                        Vec2::new(24.0, body_size * 1.4),
                        Label::new(
                            RichText::new(format!("{number}."))
                                .color(palette.accent)
                                .size(body_size * 0.9),
                        ),
                    );
                    reader_text(ui, text, palette, settings, body_size, normal, palette.text, &mut navigation);
                });
            }
            BlockKind::Todo { level, done, text } => {
                let mut now_done = *done;
                ui.horizontal_top(|ui| {
                    ui.add_space(*level as f32 * 18.0);
                    let (rect, resp) =
                        ui.allocate_exact_size(Vec2::new(16.0, body_size * 1.5),
                            if note.trashed { Sense::hover() } else { Sense::click() });
                    let optical_center = egui::pos2(
                        rect.center().x,
                        rect.top() + body_size * 0.62,
                    );
                    crate::icons::draw_check(
                        ui,
                        Rect::from_center_size(optical_center, Vec2::splat(14.0)),
                        *done,
                        if resp.hovered() {
                            palette.accent
                        } else {
                            palette.text_secondary
                        },
                        palette.bg,
                    );
                    if resp.clicked() {
                        now_done = !now_done;
                        markdown::toggle_todo_line(&mut note.body, block.line);
                        changed = true;
                    }
                    ui.add_space(6.0);
                    let color = if *done {
                        palette.text_secondary
                    } else {
                        palette.text
                    };
                    reader_text(ui, text, palette, settings, body_size,
                        InlineStyle { strike: *done, ..normal }, color, &mut navigation);
                });
                let _ = now_done;
            }
            BlockKind::Code { lang, text } if Graphic::from_language(lang).is_some()
                && show_graphic(ui, Graphic::from_language(lang).unwrap(), text, palette, body_size) => {}
            BlockKind::Code { lang, text } => {
                let mut frame = egui::Frame::none();
                frame.fill = palette.code_bg;
                frame.inner_margin = egui::Margin::same(12);
                frame.corner_radius = egui::CornerRadius::same(6);
                frame.show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    if !lang.is_empty() {
                        ui.label(
                            RichText::new(lang.to_uppercase())
                                .size(9.5)
                                .color(palette.text_secondary)
                                .strong(),
                        );
                    }
                    let mut job = egui::text::LayoutJob::default();
                    let fmt = egui::TextFormat {
                        font_id: FontId::monospace(settings.font_size * 0.9),
                        color: palette.text,
                        line_height: Some(settings.font_size * code_line_height(settings)),
                        ..Default::default()
                    };
                    let mut highlighter = CodeHighlighter::new(lang, palette.dark);
                    for line in text.split_inclusive('\n') {
                        highlighter.append(&mut job, line, &fmt, find, palette.highlight);
                    }
                    crate::emoji::label(ui, job, palette.text);
                });
                ui.add_space(body_size * 0.3);
            }
            BlockKind::Separator => {
                ui.add_space(8.0);
                let (rect, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
                ui.painter()
                    .rect_filled(rect, egui::CornerRadius::ZERO, palette.border);
                ui.add_space(12.0);
            }
            BlockKind::Table(rows, alignment) => {
                let table_width = width.min(ui.available_width());
                for (index, cells) in rows.iter().enumerate() {
                    let row = TableRow::layout(ui, palette, settings, table_width, cells, alignment,
                        index == 0, Some(&navigation.link_definitions));
                    let (rect, response) = ui.allocate_exact_size(Vec2::new(table_width, row.height), Sense::hover());
                    row.paint(ui.painter(), rect.min, palette, None);
                    for (column, cell) in row.cells.iter().enumerate() {
                        let (cell_rect, origin) = row.cell_placement(rect.min, column, cell);
                        let clip = cell_rect.intersect(ui.clip_rect());
                        for (start, end, target) in &cell.links {
                            if clicked_link(ui, &cell.galley, origin, clip, response.id.with(column), *start, *end) {
                                navigation.link = Some(target.clone());
                            }
                        }
                    }
                }
                ui.add_space(body_size * 0.4);
            }
            BlockKind::Image { alt, src } => {
                let path = image_path_for(src);
                if path.is_file() {
                    if let Some(ext) = path.extension().and_then(|x| x.to_str()) {
                        if matches!(
                            ext.to_lowercase().as_str(),
                            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp"
                        ) {
                            let uri = format!("file://{}", path.display());
                            let max_w = width.min(ui.available_width());
                            let preview = ui.add(
                                egui::Image::new(uri)
                                    .max_width(max_w)
                                    .max_height(max_w * 0.8)
                                    .corner_radius(egui::CornerRadius::same(6)),
                            );
                            #[cfg(feature = "excalidraw")]
                            if !note.is_read_only() && !note.trashed && !note.encrypted
                                && src.ends_with(crate::drawing::SUFFIX) && note.attachments.contains_key(src)
                            {
                                preview.interact(Sense::click()).context_menu(|ui| {
                                    crate::theme::menu_contents(ui, palette);
                                    if editor_menu_row(ui, palette, "Open drawing", "").clicked() {
                                        navigation.link = Some(LinkTarget::Drawing(src.clone()));
                                        ui.close_menu();
                                    }
                                });
                            }
                            #[cfg(not(feature = "excalidraw"))]
                            let _ = preview;
                            ui.add_space(6.0);
                        }
                    }
                } else {
                    let mut frame = egui::Frame::none();
                    frame.fill = palette.bg_secondary;
                    frame.inner_margin = egui::Margin::same(14);
                    frame.corner_radius = egui::CornerRadius::same(6);
                    frame.show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (rect, _) =
                                ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
                            crate::icons::paint(
                                ui.painter(),
                                rect,
                                crate::icons::Icon::Image,
                                palette.text_secondary,
                            );
                            ui.add(Label::new(
                                RichText::new(if alt.is_empty() {
                                    src.as_str()
                                } else {
                                    alt.as_str()
                                })
                                .color(palette.text_secondary),
                            ).wrap());
                        });
                    });
                }
            }
        }
        if target_line.is_some_and(|line| line >= block.line && blocks.get(bi + 1).is_none_or(|next| line < next.line)) {
            ui.scroll_to_rect_animation(Rect::from_min_max(top, ui.next_widget_position()),
                Some(Align::Center), egui::style::ScrollAnimation::none());
        }
    }
    if let Some((label, reference)) = navigation.jump {
        let targets = if reference { &navigation.references } else { &navigation.definitions };
        if let Some(rect) = targets.get(&label) {
            ui.scroll_to_rect_animation(*rect, Some(Align::Center), egui::style::ScrollAnimation::none());
            jumped = true;
        }
    }
    if changed {
        note.touch();
    }
    if let Some(LinkTarget::Heading(anchor)) = &navigation.link {
        if let Some((_, rect)) = headings.into_iter().find(|(text, _)| markdown::heading_anchor(text) == *anchor) {
            ui.scroll_to_rect_animation(rect, Some(Align::Center), egui::style::ScrollAnimation::none());
            jumped = true;
            navigation.link = None;
        }
    }
    let _ = find;
    (navigation.link, jumped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_links_scroll_to_the_heading_in_editor_and_reader() {
        let source = format!("[Jump](#caff%C3%A8)\n\n```md\n## Caffè\n```\n\n{}## Parent\n### **Caffè**\n{}\n## Other\nStill folded.",
            "Filler.\n\n".repeat(24), "After.\n\n".repeat(12));
        let parent = source.lines().position(|line| line == "## Parent").unwrap();
        let other = source.lines().position(|line| line == "## Other").unwrap();
        for reading in [false, true] {
            let ctx = egui::Context::default();
            crate::app::install_fonts(&ctx);
            let palette = crate::theme::by_name("Moss");
            let settings = Settings::default();
            let mut note = Note::new();
            note.body.clone_from(&source);
            let mut folds = BTreeSet::from([parent, other]);
            let mut hint = (usize::MAX, usize::MAX);
            let mut frame = |events| {
                let mut offset = 0.0;
                let output = ctx.run(egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 360.0))),
                    events, ..Default::default()
                }, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        offset = egui::ScrollArea::vertical().animated(false).show(ui, |ui| {
                            if reading {
                                assert!(show_preview(ui, &mut note, &settings, &palette, 500.0, None).0.is_none());
                            } else {
                                let result = show_editor(ui, &mut note, &settings, &palette, "section-test",
                                    false, None, hint, false, &mut ImageCache::default(), &mut folds);
                                assert!(!result.changed);
                                assert!(result.link.is_none());
                                if let Some(cursor) = result.cursor { hint = cursor; }
                            }
                        }).state.offset.y;
                    });
                });
                (output, offset)
            };
            let (output, _) = frame(vec![]);
            let hit = output.shapes.iter().find_map(|shape| {
                let egui::Shape::Text(text) = &shape.shape else { return None; };
                let byte = text.galley.text().find("Jump")?;
                let start = text.galley.text()[..byte].chars().count();
                link_rects(&text.galley, text.pos, shape.clip_rect, start, start + 4)
                    .next().map(|rect| rect.center())
            }).unwrap();
            let click = |pressed| egui::Event::PointerButton {
                pos: hit, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
            };
            frame(vec![egui::Event::PointerMoved(hit), click(true)]);
            let released = frame(vec![click(false)]).1;
            let jumped = frame(vec![]).1;
            assert!(jumped > 400.0, "reading={reading}, hit={hit:?}, released={released}, jumped={jumped}, folds={folds:?}");
            if !reading { assert_eq!(folds, BTreeSet::from([other])); }
            assert_eq!(note.body, source);
        }
    }

    #[test]
    fn reading_links_resolve_later_definitions_in_tables_and_paragraphs() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let mut note = Note::new();
        let url = "https://www.keepersecurity.com/features/encrypted-vault/";
        note.body = format!(
            "| Password manager | Sync storage |\n| --- | --- |\n\
             | Keeper | [Provider cloud][keeper-sync] |\n\
             | Control | [Inline control]({url}) |\n\n\
             [Paragraph link][keeper-sync]\n\n[keeper-sync]: {url}"
        );
        let palette = crate::theme::by_name("Moss");
        let settings = Settings::default();
        let mut frame = |events| {
            let mut link = None;
            let output = ctx.run(egui::RawInput { events, ..Default::default() }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    link = show_preview(ui, &mut note, &settings, &palette, 500.0, None).0;
                });
            });
            (output, link)
        };
        let (output, _) = frame(vec![]);
        let hit = |label| output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                link_rects(&text.galley, text.pos, shape.clip_rect, 0, text.galley.text().chars().count())
                    .next().map(|rect| rect.center())
            }
            _ => None,
        });
        for label in ["Inline control", "Paragraph link", "Provider cloud"] {
            let pos = hit(label).unwrap_or_else(|| panic!("missing rendered label: {label}"));
            let click = |pressed| egui::Event::PointerButton {
                pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
            };
            frame(vec![egui::Event::PointerMoved(pos), click(true)]);
            assert_eq!(frame(vec![click(false)]).1, Some(LinkTarget::Web(url.into())), "{label}");
        }
    }

    fn layout_editor(
        ui: &Ui, text: &str, palette: &Palette, settings: &Settings, find: Option<&str>,
        width: f32, cursor: (usize, usize), overlays: &mut Vec<Overlay>,
    ) -> Arc<Galley> {
        super::layout_editor(ui, text, palette, settings, find, width, cursor,
            (cursor.0 < cursor.1).then_some(cursor), overlays, &Default::default(), |_| settings.live_preview)
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn prose_preserves_fractional_advances_across_the_line() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        ctx.set_pixels_per_point(2.0);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let text = "# Title\niiiiiiiiiiiiiiiiiiiiiiiiiiiiiiii";
                let galley = layout_editor(ui, text, &crate::theme::by_name("Moss"),
                    &Settings::default(), None, 600.0, (0, 0), &mut Vec::new());
                let glyphs = &galley.rows[1].glyphs;
                let first = glyphs.first().unwrap();
                let last = glyphs.last().unwrap();
                let ideal_width: f32 = glyphs[..glyphs.len() - 1]
                    .iter().map(|glyph| glyph.advance_width).sum();
                let drift_px = (last.pos.x - first.pos.x - ideal_width) * ctx.pixels_per_point();
                assert!(drift_px.abs() <= 1.0, "letter spacing drifted by {drift_px:.2} px");
            });
        });
    }

    #[test]
    fn clicking_a_rendered_link_follows_it_and_only_the_caret_reveals_its_source() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let mut note = Note::new();
        let editor_url = "vscode-insiders://file/home/ema/src/session.go:447:1";
        note.body = format!("# Links\n\nRead [[Writing]] or [the source]({editor_url}).");
        let hint = (0, 0);
        let mut hits = [Pos2::ZERO; 2];
        let _ = ctx.run(egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 800.0))),
            ..Default::default()
        }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let mut overlays = Vec::new();
                let palette = crate::theme::by_name("Moss");
                let settings = Settings::default();
                let opening = note.body.find("[[").unwrap();
                let editor_opening = note.body.find("[the source]").unwrap();
                let layout = |position, overlays: &mut Vec<Overlay>| layout_editor(
                    ui, &note.body, &palette, &settings, None, ui.available_width(), position, overlays,
                );
                let marker_color = |galley: &Galley, index| galley.job.sections.iter()
                    .find(|section| section.byte_range.contains(&index)).unwrap().format.color;
                let galley = layout((opening - 2, opening - 2), &mut overlays);
                assert_eq!(marker_color(&galley, opening), Color32::TRANSPARENT);
                assert_eq!(marker_color(&galley, editor_opening), Color32::TRANSPARENT);
                hits = ["Writing", "the source"].map(|label| {
                    let index = note.body.find(label).unwrap() + 2;
                    let anchor = galley.pos_from_cursor(egui::text::CCursor::new(index));
                    ui.cursor().min + anchor.center().to_vec2()
                });

                overlays.clear();
                let inside = opening + 1;
                let raw = layout((inside, inside), &mut overlays);
                assert_ne!(marker_color(&raw, opening), Color32::TRANSPARENT);
                assert_eq!(marker_color(&raw, editor_opening), Color32::TRANSPARENT);
                assert_eq!(raw.text(), note.body);
                assert_eq!(overlays.iter().filter(|overlay| matches!(overlay, Overlay::Link { .. })).count(), 1);
            });
        });

        for (pos, target) in hits.into_iter().zip([
            LinkTarget::Wiki("Writing".into()),
            LinkTarget::Web(editor_url.into()),
        ]) {
            let click = |pressed| egui::Event::PointerButton {
                pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
            };
            editor_frame(&ctx, &mut note, hint, vec![]);
            let press = editor_frame(&ctx, &mut note, hint, vec![click(true)]);
            assert!(press.link.is_none());
            assert_eq!(press.cursor, Some(hint));
            let result = editor_frame(&ctx, &mut note, press.cursor.unwrap(), vec![click(false)]);
            assert_eq!(result.link, Some(target));
            assert!(!result.changed);
        }
    }

    #[test]
    fn clicking_a_footnote_navigates_without_revealing_its_markdown() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let mut note = Note::new();
        note.body = "# Note\n\nHere is a reference[^a].\n\n[^a]: The definition.".into();
        let hint = (0, 0);
        let mut hit = Pos2::ZERO;
        let _ = ctx.run(egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 800.0))),
            ..Default::default()
        }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let mut overlays = Vec::new();
                let galley = layout_editor(ui, &note.body, &crate::theme::by_name("Moss"),
                    &Settings::default(), None, ui.available_width(), (usize::MAX, usize::MAX), &mut overlays);
                let (start, end) = overlays.iter().find_map(|overlay| match overlay {
                    Overlay::Footnote { start, end, .. } => Some((*start, *end)),
                    _ => None,
                }).unwrap();
                hit = tag_pill_rects(&galley, &[(start, end)], ui.cursor().min, 2.0)[0].center();
            });
        });
        let modifier = egui::Modifiers::NONE;
        let click = |pressed| egui::Event::PointerButton {
            pos: hit, button: egui::PointerButton::Primary, pressed, modifiers: modifier,
        };
        editor_frame(&ctx, &mut note, hint, vec![]);
        editor_frame(&ctx, &mut note, hint, vec![egui::Event::PointerMoved(hit), click(true)]);
        let result = editor_frame(&ctx, &mut note, hint, vec![click(false)]);
        assert_ne!(result.cursor.map(|cursor| cursor.0), note.body.find("[^a]:"));
        let editor_id = egui::Id::new(("note-editor", "input-test"));
        assert!(ctx.data(|data| data.get_temp::<bool>(editor_id.with("mouse-caret")).unwrap_or(false)));
        assert!(!result.changed);
    }

    #[test]
    fn wrapped_list_text_stays_aligned_with_its_content_without_clipping() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let ui = egui::Ui::new(ctx.clone(), egui::Id::new("list-continuation"), egui::UiBuilder::new());
            let text = concat!("- Outer item\n",
                "  - [[Guide/Photos|More than text]] — notes can contain photos, ",
                "PDFs, and virtually any other attachments.\nAfter the list.");
            let width = 186.0;
            let settings = Settings::default();
            let galley = layout_editor(&ui, text, &crate::theme::by_name("Moss"),
                &settings, None, width, (usize::MAX, usize::MAX), &mut Vec::new());
            assert_eq!(galley.text(), text);
            let groups: Vec<_> = galley.rows.split_inclusive(|row| row.ends_with_newline).collect();
            assert_eq!(groups.len(), 3);
            let outer = &groups[0][0];
            assert!(outer.glyphs[2].pos.x >= settings.font_size * 1.8);
            let nested = groups[1];
            assert!(nested.len() >= 3);
            let indent = nested[0].glyphs[4].pos.x;
            assert!(indent > 12.0);
            for row in &nested[1..] {
                assert!((row.rect().left() - indent).abs() <= 1.0, "wrapped row x={} expected={}", row.rect().left(), indent);
                assert!(row.rect().right() <= width + 1.0);
            }
            assert_eq!(groups[2][0].rect().left(), 0.0);
            let offset = text.find("After the list.").unwrap();
            let index = text[..offset].chars().count();
            let caret = galley.pos_from_cursor(egui::text::CCursor::new(index));
            assert_eq!(galley.cursor_from_pos(caret.center().to_vec2()).index, index);
        });
    }

    #[test]
    fn callout_padding_reserves_room_before_and_after_the_text() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let ui = egui::Ui::new(ctx.clone(), egui::Id::new("callout-padding"), egui::UiBuilder::new());
            let text = "> [!TIP]\n> A short note.";
            let galley = layout_editor(&ui, text, &crate::theme::by_name("Moss"), &Settings::default(),
                None, 500.0, (usize::MAX, usize::MAX), &mut Vec::new());
            let first = galley.pos_from_cursor(egui::text::CCursor::new(0));
            let last = galley.pos_from_cursor(egui::text::CCursor::new(text.chars().count()));
            assert!(first.top() >= CALLOUT_VERTICAL_PADDING);
            assert!(galley.size().y >= last.bottom() + CALLOUT_VERTICAL_PADDING);
            assert_eq!(galley.text(), text);

            let text = concat!("> [!TIP] A title of your own\n",
                "> Add optional title text after the marker. Style the body with bold or code.");
            let width = 220.0;
            let galley = layout_editor(&ui, text, &crate::theme::by_name("Moss"), &Settings::default(),
                None, width, (usize::MAX, usize::MAX), &mut Vec::new());
            let groups: Vec<_> = galley.rows.split_inclusive(|row| row.ends_with_newline).collect();
            let body = groups[1];
            assert!(body.len() > 1);
            let indent = body[0].glyphs[2].pos.x;
            for row in &body[1..] {
                assert!((row.rect().left() - indent).abs() <= 1.0, "wrapped left={} text start={}", row.rect().left(), indent);
                assert!(row.rect().right() <= width + 1.0);
            }
        });
    }

    #[test]
    fn live_editor_draws_bear_extensions_and_keeps_source_editable() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let ui = egui::Ui::new(ctx.clone(), egui::Id::new("bear-extensions"), egui::UiBuilder::new());
            let palette = crate::theme::by_name("Moss");
            let settings = Settings::default();
            let text = concat!("# Document\n\n> [!TIP]\n> This is a tip.\n\n",
                "Formula $x$ and reference[^1].\n\n",
                "$$\n", r"\frac{1}{2}", "\n$$\n\n",
                "```mermaid\nflowchart LR\n  A --> B\n```\n\n[^1]: The note.");
            let mut overlays = Vec::new();
            let galley = layout_editor(&ui, text, &palette, &settings, None, 600.0,
                (0, 0), &mut overlays);
            assert_eq!(galley.text(), text);
            assert!(overlays.iter().any(|overlay| matches!(overlay,
                Overlay::Callout { kind: CalloutKind::Tip, default_title: true, show_icon: true, .. })));
            assert_eq!(overlays.iter().filter(|overlay| matches!(overlay, Overlay::Graphic { .. })).count(), 3);
            assert!(overlays.iter().any(|overlay| matches!(overlay, Overlay::Footnote { label, .. } if label == "1")));
            let inline_start = text.find("$x$").unwrap() + 1;
            let (start, width) = overlays.iter().find_map(|overlay| match overlay {
                Overlay::Graphic { start, size, inline: Some(_), .. } => Some((*start, size.x)),
                _ => None,
            }).unwrap();
            assert_eq!(start, inline_start);
            let x = |at| galley.pos_from_cursor(egui::text::CCursor::new(at)).left();
            assert!(x(start + 1) - x(start) >= width - 2.0);

            overlays.clear();
            let caret = text.find("flowchart").unwrap();
            let editing = layout_editor(&ui, text, &palette, &settings, None, 600.0,
                (caret, caret), &mut overlays);
            assert_eq!(editing.text(), text);
            assert_eq!(overlays.iter().filter(|overlay| matches!(overlay, Overlay::Graphic { .. })).count(), 2);
            assert!(matches!(list_enter_at("> [!TIP]\n> Text", 15),
                ListEnter::Continue { marker, .. } if marker == "> "));
        });
    }

    #[test]
    fn inline_math_uses_the_prose_baseline_without_leaving_its_row() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            let palette = crate::theme::by_name("Moss");
            let mut settings = Settings::default();
            let text = r"Public $K$ and private $K'$ with a ratio $\frac{1}{2}$.";
            let source = format!("# Title\n\n{text}");
            for line_height in [1.2, 1.7, 2.2] {
                settings.line_height = line_height;
                let mut overlays = Vec::new();
                let galley = layout_editor(ui, &source, &palette, &settings, None, 740.0,
                    (0, 0), &mut overlays);
                let editor_formulas = overlays.iter().filter_map(|overlay| match overlay {
                    Overlay::Graphic { start, size, inline: Some(math), .. } => Some((*start, *size, math.ascent)),
                    _ => None,
                }).collect::<Vec<_>>();
                assert_eq!(galley.text(), source);

                let mut reading = ReadingInline::default();
                let (job, _) = rich_job(markdown::parse_inline(text, false), &palette, &settings,
                    settings.font_size, false, false, false, palette.text, 740.0, Some((&mut reading, Some(ui))));
                let preview = layout_markdown_job(ui, job);
                let preview_formulas = reading.graphics.into_iter()
                    .map(|(start, _, size, ascent)| (start, size, ascent)).collect::<Vec<_>>();
                for (galley, formulas) in [(&galley, editor_formulas), (&preview, preview_formulas)] {
                    assert_eq!(formulas.len(), 3);
                    for (index, (start, size, ascent)) in formulas.into_iter().enumerate() {
                        let row = &galley.rows[galley.layout_from_cursor(egui::text::CCursor::new(start)).row];
                        let baseline = row.pos.y + row.glyphs.iter().find(|glyph| glyph.chr == 'P').unwrap().pos.y;
                        let rect = inline_graphic_rect(galley, start, size, ascent, Pos2::ZERO);
                        assert!(rect.top() >= row.pos.y - 0.01 && rect.bottom() <= row.pos.y + row.height() + 0.51);
                        if index < 2 {
                            assert!((rect.top() + ascent - baseline).abs() <= 0.51);
                        }
                    }
                }
            }
        });
    }

    #[test]
    fn selecting_inline_math_does_not_reveal_its_placeholder_glyphs() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            let palette = crate::theme::by_name("Moss");
            let text = "# Title\n\n- Text before the cell ID $CID$ and text afterwards.";
            let start = text.find("CID").unwrap();
            let end = text.len();
            let cursor = egui::text::CCursor::new;
            for width in [170.0, 740.0] {
                let mut galley = layout_editor(ui, text, &palette, &Settings::default(), None,
                    width, (0, end), &mut Vec::new());
                let range = egui::text::CCursorRange::two(cursor(0), cursor(end));
                egui::text_selection::visuals::paint_text_selection(&mut galley, ui.visuals(), &range, None);
                let quad = |index| {
                    let location = galley.layout_from_cursor(egui::text::CCursor { index, prefer_next_row: true });
                    let row = &galley.rows[location.row];
                    let first = row.glyphs[location.column].first_vertex as usize;
                    &row.visuals.mesh.vertices[first..first + 4]
                };
                assert!(quad(start).iter().all(|vertex| vertex.pos == quad(start)[0].pos));
                let prose = quad(text.find("afterwards").unwrap());
                assert_ne!(prose[0].pos, prose[2].pos);
                assert_eq!(galley.text(), text);
            }
        });
    }

    #[test]
    fn empty_table_rows_have_the_same_height_as_single_line_rows() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let ui = egui::Ui::new(ctx.clone(), egui::Id::new("table-height"), egui::UiBuilder::new());
            let palette = crate::theme::by_name("Moss");
            let height = |cell: &str| TableRow::layout(&ui, &palette, &Settings::default(), 300.0,
                &[cell.into()], &[TableAlignment::Left], false, None).height;
            assert_eq!(height(""), height("Tea"));
            assert!(height(&"Wrapped text ".repeat(20)) > height(""));
        });
    }

    #[test]
    fn markdown_table_view_follows_edits_before_and_inside_its_header() {
        let header = "| Name |\n| --- |";
        let mut views = TableViews {
            body: format!("# Note\n\n{header}"),
            overrides: [(8, false)].into(),
        };
        views.rebase(&format!("# Note\n\nCaffè ☕\n\n{header}"));
        let start = "# Note\n\nCaffè ☕\n\n".chars().count();
        assert_eq!(views.overrides, [(start, false)].into());
        views.rebase("# Note\n\nCaffè ☕\n\n  | Name |\n| --- |");
        assert_eq!(views.overrides, [(start, false)].into());
    }

    #[test]
    fn live_tables_render_regardless_of_caret_until_explicitly_switched() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let palette = crate::theme::by_name("Moss");
        let settings = Settings::default();
        let text = "# Title\n\nItem | Count\n--- | ---:\nTea | 2";
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let ui = egui::Ui::new(ctx.clone(), egui::Id::new("table-metrics"), egui::UiBuilder::new());
            let mut overlays = Vec::new();
            let rendered = layout_editor(&ui, text, &palette, &settings, None, 500.0, (0, 0), &mut overlays);
            assert_eq!(overlays.iter().filter(|item| matches!(item, Overlay::TableRow { .. })).count(), 2);
            assert_eq!(rendered.text(), text);
            let caret = text.len() - 1;
            overlays.clear();
            layout_editor(&ui, text, &palette, &settings, None, 500.0, (caret, caret), &mut overlays);
            assert_eq!(overlays.iter().filter(|item| matches!(item, Overlay::TableRow { .. })).count(), 2);
            overlays.clear();
            let source = super::layout_editor(&ui, text, &palette, &settings, None, 500.0,
                (caret, caret), None, &mut overlays, &Default::default(), |_| false);
            assert!(!overlays.iter().any(|item| matches!(item, Overlay::TableRow { .. })));
            assert_eq!(source.text(), text);
        });
    }

    #[test]
    fn inline_code_stays_compact_and_aligned_with_prose() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let palette = crate::theme::by_name("Moss");
        let settings = Settings::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let ui = egui::Ui::new(ctx.clone(), egui::Id::new("inline-code-metrics"), egui::UiBuilder::new());
            let tokens = markdown::parse_inline("A `C` Z", false);
            let (job, _) = rich_job(tokens, &palette, &settings, 16.0, false, false, false, palette.text, 500.0, None);
            let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
            let glyphs = &galley.rows[0].glyphs;
            let prose = glyphs.iter().find(|glyph| glyph.chr == 'A').unwrap();
            let code = glyphs.iter().find(|glyph| glyph.chr == 'C').unwrap();
            assert!(code.line_height < prose.line_height);
            assert!((code.pos.y - prose.pos.y).abs() <= 2.0, "body {}, inline code {}", prose.pos.y, code.pos.y);
        });
    }

    #[test]
    fn bullets_and_checkboxes_use_the_text_optical_centre() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let palette = crate::theme::by_name("Moss");
        let mut settings = Settings::default();
        settings.font_size = 15.0;
        let text = "# Title\n- Item text\n- [ ] Task text";
        ctx.run(egui::RawInput::default(), |ctx| {
            let ui = egui::Ui::new(ctx.clone(), egui::Id::new("metrics"),
                egui::UiBuilder::new().max_rect(Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 500.0))));
            let mut overlays = Vec::new();
            let galley = layout_editor(&ui, text, &palette, &settings, None, 600.0,
                (usize::MAX / 2, usize::MAX / 2), &mut overlays);
            assert!(overlays.iter().any(|o| matches!(o, Overlay::Bullet { .. })));
            assert!(overlays.iter().any(|o| matches!(o, Overlay::Checkbox { .. })));
            let row = galley.rows.iter()
                .find(|r| r.glyphs.iter().any(|g| g.chr == 'I'))
                .expect("the bullet line");
            let baseline = row.pos.y + row.glyphs.iter().find(|g| g.chr == 'I').unwrap().pos.y;
            let optical = optical_text_center(&galley, text.find("- Item").unwrap(), settings.font_size);
            assert!((baseline - settings.font_size * 0.30 - optical).abs() < 1.5,
                "bullet/checkbox centre {optical:.1} should sit on the lowercase ink, baseline {baseline:.1}");
            assert!((optical - row.rect().center().y).abs() > 0.5,
                "a fixed row-centre alignment misses the text ink at this line spacing");
        });
    }

    #[test]
    fn a_note_starting_with_a_list_does_not_enlarge_its_first_item() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let palette = crate::theme::by_name("Moss");
        let settings = Settings::default();
        let text = "- First item\n- Second item";
        ctx.run(egui::RawInput::default(), |ctx| {
            let ui = egui::Ui::new(ctx.clone(), egui::Id::new("list-title-test"),
                egui::UiBuilder::new().max_rect(Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 400.0))));
            let mut overlays = Vec::new();
            let galley = layout_editor(&ui, text, &palette, &settings, None, 600.0,
                (usize::MAX / 2, usize::MAX / 2), &mut overlays);
            let row = galley.rows.iter()
                .find(|r| r.glyphs.iter().any(|g| g.chr == 'F')).unwrap();
            assert!(row.rect().height() < settings.font_size * settings.line_height * 1.3,
                "a list item must keep body size, got row height {}", row.rect().height());
        });
    }

    #[test]
    fn read_only_keeps_navigation_and_copy_but_refuses_edits() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let mut note = Note::new();
        note.body = "Hello **world**".into();
        note.read_only = true;
        let hint = (5, 5);
        let mut run = |events: Vec<egui::Event>| {
            let mut result = EditorResult::default();
            let _ = ctx.run(egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 800.0))),
                events, ..Default::default()
            }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    result = show_editor(ui, &mut note, &Settings::default(),
                        &crate::theme::by_name("Moss"), "ro-test", false, None, hint,
                        true, &mut ImageCache::default(), &mut BTreeSet::new());
                });
            });
            result
        };
        run(vec![]);
        let id = egui::Id::new(("note-editor", "ro-test"));
        store_caret(&ctx, id, 5);
        ctx.memory_mut(|m| m.request_focus(id));
        let r = run(vec![
            key_event(egui::Key::Backspace),
            egui::Event::Text("X".into()),
            key_event(egui::Key::Enter),
            egui::Event::Paste("pasted".into()),
        ]);
        assert!(!r.changed);
        assert_eq!(note.body, "Hello **world**");
        assert!(r.cursor.is_some(), "the caret and selection still work");
    }

    #[test]
    fn copied_text_hides_markers_but_markdown_keeps_them() {
        let source = "## Titolo\n\n- [x] Fatto con **grassetto**\n> Una *citazione* e [un link](https://example.com)";
        assert_eq!(
            visible_markdown(source),
            "Titolo\n\nFatto con grassetto\nUna citazione e un link"
        );
        assert!(source.contains("- [x]"));
        assert!(source.contains("https://example.com"));
    }

    #[test]
    fn heading_and_paragraph_spacing_move_caret_and_selection_together() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let palette = crate::theme::by_name("Moss");
        let settings = Settings::default();
        let text = "# Titolo\nUn paragrafo\n\n## Sezione\nUltima riga";
        ctx.run(egui::RawInput::default(), |ctx| {
            let ui = egui::Ui::new(ctx.clone(), egui::Id::new("spacing-test"),
                egui::UiBuilder::new().max_rect(Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 900.0))));
            let mut overlays = Vec::new();
            let galley = layout_editor(&ui, text, &palette, &settings, None, 600.0,
                (usize::MAX / 2, usize::MAX / 2), &mut overlays);
            let y = |c: usize| galley.pos_from_cursor(egui::text::CCursor::new(c)).min.y;
            let line_gap = y(text.find("Un paragrafo").unwrap()) - y(1);
            assert!(line_gap > settings.font_size * 1.4,
                "paragraph after a title needs visible breathing room, got {line_gap}");
            let heading_gap = y(text.find("## Sezione").unwrap()) - y(text.find("Un paragrafo").unwrap());
            assert!(heading_gap > settings.font_size * 2.0, "heading needs space above, got {heading_gap}");
            assert_eq!(galley.job.text, text);
            for row in &galley.rows {
                assert_eq!(row.pos, row.pos.round_to_pixels(galley.pixels_per_point));
            }
            // A selection row and its glyphs moved by the same offset.
            let row = galley.rows.iter().find(|r| r.glyphs.iter().any(|g| g.chr == 'U')).unwrap();
            let glyph = row.glyphs.iter().find(|g| g.chr == 'U').unwrap();
            assert!(row.rect().contains(row.pos + glyph.pos.to_vec2()));
        });
    }

    #[test]
    fn terminal_code_exits_preserve_source_and_fence_style() {
        for (text, expected) in [
            ("```go\nhello()\n```", "```go\nhello()\n```\n\n"),
            ("``` go\nhello()", "``` go\nhello()\n```\n\n"),
            ("~~~~python\n  café = '🐻'\n", "~~~~python\n  café = '🐻'\n~~~~\n\n"),
            ("````md\n```\n~~~", "````md\n```\n~~~\n````\n\n"),
            ("```\n```", "```\n```\n\n"),
        ] {
            let mut actual = text.to_string();
            let cursor = leave_terminal_code(&mut actual).unwrap();
            assert_eq!(actual, expected);
            assert_eq!(cursor, actual.chars().count());
            assert_eq!(&actual[..text.len()], text);
            assert!(!markdown::code_line_mask(&actual).last().unwrap());
            assert!(matches!(list_enter_at(&actual, cursor), ListEnter::Plain));
            actual.push_str("Un paragrafo normale.");
            assert!(terminal_code(&actual).is_none());
            assert!(matches!(markdown::blocks(&actual).last().unwrap().kind, BlockKind::Paragraph(_)));
        }
        assert!(terminal_code("A normal paragraph").is_none());
        assert!(terminal_code("```\nx\n```\n\nAfter").is_none());
        assert!(!can_leave_code_down("```go\nfirst\nsecond\n```", 11));
    }

    fn editor_frame(ctx: &egui::Context, note: &mut Note, hint: (usize,usize),
        events: Vec<egui::Event>) -> EditorResult {
        let mut result = EditorResult::default();
        let modifiers = events.iter().find_map(|event| match event {
            egui::Event::Key { modifiers, .. } | egui::Event::PointerButton { modifiers, .. } => Some(*modifiers),
            _ => None,
        }).unwrap_or_default();
        let _ = ctx.run(egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 800.0))),
            events, modifiers, ..Default::default()
        }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                result = show_editor(ui, note, &Settings::default(), &crate::theme::by_name("Moss"),
                    "input-test", false, None, hint, false, &mut ImageCache::default(), &mut BTreeSet::new());
            });
        });
        result
    }

    #[test]
    fn editor_context_menu_preserves_selection() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let mut note = Note::new();
        note.body = "First line of text".into();
        let selection = (0, 5);
        let id = egui::Id::new(("note-editor", "input-test"));
        editor_frame(&ctx, &mut note, selection, vec![]);
        let mut state = TextEdit::load_state(&ctx, id).unwrap();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(selection.0),
            egui::text::CCursor::new(selection.1),
        )));
        state.store(&ctx, id);
        ctx.memory_mut(|memory| memory.request_focus(id));

        let pos = Pos2::new(40.0, 18.0);
        editor_frame(&ctx, &mut note, selection, vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            let frame = editor_frame(&ctx, &mut note, selection, vec![egui::Event::PointerButton {
                pos, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE,
            }]);
            assert_eq!(frame.cursor, Some(selection));
        }

        ctx.data_mut(|data| data.insert_temp(id.with("context-paste"), Some(egui::Event::Paste("New".into()))));
        let frame = editor_frame(&ctx, &mut note, selection, vec![]);
        assert!(frame.changed);
        assert_eq!(note.body, "New line of text");
    }

    #[test]
    fn image_context_menu_deletes_only_the_clicked_reference_and_can_undo() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("photo.png");
        image::RgbaImage::from_pixel(40, 30, image::Rgba([120, 0, 0, 255]))
            .save(&path).unwrap();
        let image = format!("![Photo]({})", path.display());
        let mut note = Note::new();
        note.body = format!("# Città\n  {image}\n## Folded\n{image}\n## After");
        let original = note.body.clone();
        let mut folds = BTreeSet::from([2]);
        let mut images = ImageCache::default();
        let mut cursor_hint = (0, 0);
        let mut frame = |note: &mut Note, folds: &mut BTreeSet<usize>, events| {
            ctx.run(egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 800.0))),
                events, ..Default::default()
            }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let result = show_editor(ui, note, &Settings::default(), &crate::theme::by_name("Moss"),
                        "image-test", false, None, cursor_hint, false, &mut images, folds);
                    cursor_hint = result.cursor.unwrap_or(cursor_hint);
                });
            })
        };
        let output = frame(&mut note, &mut folds, vec![]);
        let image_pos = output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                Some(mesh.calc_bounds().center())
            }
            _ => None,
        }).expect("visible image");
        let click = |pos, button, pressed| egui::Event::PointerButton {
            pos, button, pressed, modifiers: egui::Modifiers::NONE,
        };
        frame(&mut note, &mut folds, vec![egui::Event::PointerMoved(image_pos)]);
        let editor_id = egui::Id::new(("note-editor", "image-test"));
        ctx.memory_mut(|memory| memory.request_focus(editor_id));
        store_caret(&ctx, editor_id, 0);
        frame(&mut note, &mut folds, vec![click(image_pos, egui::PointerButton::Secondary, true)]);
        assert_eq!(TextEdit::load_state(&ctx, editor_id).unwrap().cursor.char_range().unwrap().primary.index, 0);
        frame(&mut note, &mut folds, vec![click(image_pos, egui::PointerButton::Secondary, false)]);
        let menu = frame(&mut note, &mut folds, vec![]);
        assert!(menu.shapes.iter().any(|shape| matches!(
            &shape.shape, egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default()
        )), "image stays rendered while its menu is open");
        let menu_item = |label| menu.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        });
        assert!(menu_item("Copy Image").is_some(), "image at {image_pos:?}, editor {:?}, drawn text {:?}",
            ctx.read_response(egui::Id::new(("note-editor", "image-test"))).map(|response| response.rect),
            menu.shapes.iter().filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text()),
                _ => None,
            }).collect::<Vec<_>>());
        let delete_pos = menu_item("Delete Image").expect("image menu");
        frame(&mut note, &mut folds, vec![egui::Event::PointerMoved(delete_pos)]);
        for pressed in [true, false] {
            frame(&mut note, &mut folds, vec![click(delete_pos, egui::PointerButton::Primary, pressed)]);
        }
        assert_eq!(note.body, format!("# Città\n## Folded\n{image}\n## After"));
        assert_eq!(folds, BTreeSet::from([1]));
        assert!(path.is_file());

        frame(&mut note, &mut folds, vec![egui::Event::Key {
            key: egui::Key::Z, physical_key: None, pressed: true, repeat: false,
            modifiers: egui::Modifiers { command: true, ..Default::default() },
        }]);
        assert_eq!(note.body, original);
        assert_eq!(folds, BTreeSet::from([2]));
    }

    fn key_event(key: egui::Key) -> egui::Event {
        egui::Event::Key { key, physical_key: None, pressed: true, repeat: false,
            modifiers: egui::Modifiers::NONE }
    }

    #[test]
    fn arrows_skip_heading_markers_before_typing() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let mut note = Note::new();
        note.body = "Città\n### Titolo".into();
        let previous_end = "Città".chars().count();
        let title_start = previous_end + 5;
        let id = egui::Id::new(("note-editor", "input-test"));
        editor_frame(&ctx, &mut note, (title_start, title_start), vec![]);
        ctx.memory_mut(|memory| memory.request_focus(id));
        store_caret(&ctx, id, title_start);
        editor_frame(&ctx, &mut note, (title_start, title_start), vec![]);
        let left = editor_frame(&ctx, &mut note, (title_start, title_start),
            vec![key_event(egui::Key::ArrowLeft)]);
        assert_eq!(left.cursor, Some((previous_end, previous_end)));

        let right = editor_frame(&ctx, &mut note, (previous_end, previous_end), vec![
            key_event(egui::Key::ArrowRight),
            egui::Event::Text("Nuovo ".into()),
        ]);
        assert_eq!(note.body, "Città\n### Nuovo Titolo");
        assert_eq!(right.cursor, Some((title_start + 6, title_start + 6)));

        note.body.push_str("\n```md\n### Codice\n```");
        let code_start = note.body.split_once("### Codice").unwrap().0.chars().count();
        store_caret(&ctx, id, code_start);
        let right = editor_frame(&ctx, &mut note, (code_start, code_start),
            vec![key_event(egui::Key::ArrowRight)]);
        assert_eq!(right.cursor, Some((code_start + 1, code_start + 1)));
    }

    #[test]
    fn clicking_the_start_of_a_heading_inserts_after_its_markers() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let mut note = Note::new();
        note.body = "### Titolo".into();
        let mut hint = (0, 0);
        let mut frame = |events| ctx.run(egui::RawInput { events, ..Default::default() }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let result = show_editor(ui, &mut note, &Settings::default(),
                    &crate::theme::by_name("Moss"), "heading-click", false, None,
                    hint, false, &mut ImageCache::default(), &mut BTreeSet::new());
                hint = result.cursor.unwrap_or(hint);
            });
        });
        let output = frame(vec![]);
        let pos = output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == "### Titolo" =>
                Some(text.pos + text.galley.pos_from_cursor(text.galley.begin()).left_center().to_vec2()),
            _ => None,
        }).expect("heading");
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton {
                pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
            }]);
        }
        frame(vec![egui::Event::Text("Nuovo ".into())]);
        assert_eq!(note.body, "### Nuovo Titolo");
        assert_eq!(hint, (10, 10));
    }

    #[test]
    fn ctrl_u_underlines_instead_of_deleting_on_linux() {
        let ctx = egui::Context::default();
        ctx.set_os(egui::os::OperatingSystem::Nix);
        crate::app::install_fonts(&ctx);
        let mut note = Note::new();
        note.id = "input-test".into();
        note.body = "Prima parola dopo".into();
        let selection = (6, 12);
        let id = egui::Id::new(("note-editor", "input-test"));
        editor_frame(&ctx, &mut note, selection, vec![]);
        ctx.memory_mut(|memory| memory.request_focus(id));
        store_selection(&ctx, id, selection);
        let command = egui::Modifiers::CTRL | egui::Modifiers::COMMAND;
        for (modifiers, expected) in [
            (command, "Prima ~parola~ dopo"),
            (command | egui::Modifiers::SHIFT, "- Prima parola dopo"),
        ] {
            note.body = "Prima parola dopo".into();
            store_selection(&ctx, id, selection);
            let result = editor_frame(&ctx, &mut note, selection, vec![egui::Event::Key {
                key: egui::Key::U, physical_key: None, pressed: true, repeat: false, modifiers,
            }]);
            assert!(result.changed);
            assert_eq!(note.body, expected);
        }
    }

    #[test]
    fn backspace_at_line_end_keeps_markdown_markers_visible_in_the_edit_frame() {
        for suffix in ["", "\n**Next line**"] {
            let ctx = egui::Context::default();
            crate::app::install_fonts(&ctx);
            let mut note = Note::new();
            note.body = format!("**Città** 🚲!{suffix}");
            let id = egui::Id::new(("note-editor", "input-test"));
            let mut caret = "**Città** 🚲!".chars().count();
            editor_frame(&ctx, &mut note, (caret, caret), vec![]);
            ctx.memory_mut(|memory| memory.request_focus(id));
            store_caret(&ctx, id, caret);

            for remaining in ["**Città** 🚲", "**Città** "] {
                let output = ctx.run(egui::RawInput {
                    events: vec![
                        egui::Event::Ime(egui::ImeEvent::Disabled),
                        key_event(egui::Key::Backspace),
                    ],
                    ..Default::default()
                }, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let result = show_editor(ui, &mut note, &Settings::default(),
                            &crate::theme::by_name("Moss"), "input-test", false, None,
                            (caret, caret), false, &mut ImageCache::default(), &mut BTreeSet::new());
                        assert_eq!(result.cursor, Some((caret - 1, caret - 1)));
                    });
                });
                caret -= 1;
                assert_eq!(note.body, format!("{remaining}{suffix}"));
                let galley = output.shapes.iter().find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == note.body => Some(&text.galley),
                    _ => None,
                }).expect("editor text");
                assert_ne!(galley.job.sections[0].format.color, Color32::TRANSPARENT);
            }
        }
    }

    #[test]
    fn mouse_selection_uses_the_displayed_character_positions() {
        for double_click in [false, true] {
            let ctx = egui::Context::default();
            crate::app::install_fonts(&ctx);
            let mut note = Note::new();
            note.id = "drag-markdown".into();
            note.body = "**Premessa** poi **seleziona questo** alla fine".into();
            let start = note.body.find("seleziona").unwrap();
            let expected = if double_click { "seleziona" } else { "seleziona questo" };
            let end = start + expected.len();
            let editor_id = egui::Id::new(("note-editor", "drag-markdown"));
            let mut hint = (start, start);
            let mut frame = |events| ctx.run(egui::RawInput { events, ..Default::default() }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let result = show_editor(ui, &mut note, &Settings::default(),
                        &crate::theme::by_name("Moss"), "drag-markdown", false, None,
                        hint, false, &mut ImageCache::default(), &mut BTreeSet::new());
                    hint = result.cursor.unwrap_or(hint);
                });
            });
            frame(vec![]);
            if !double_click {
                ctx.memory_mut(|memory| memory.request_focus(editor_id));
                store_caret(&ctx, editor_id, start);
            }
            let output = frame(vec![]);
            let text = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text().starts_with("**Premessa**") => Some(text),
                _ => None,
            }).expect("editor text");
            assert_eq!(text.galley.job.sections[0].format.color == Color32::TRANSPARENT, double_click);
            let position = |index| text.pos
                + text.galley.pos_from_cursor(egui::text::CCursor::new(index)).center().to_vec2();
            let press = |pos, pressed| egui::Event::PointerButton {
                pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
            };
            if double_click {
                let pos = position(start + 2);
                for _ in 0..2 {
                    frame(vec![egui::Event::PointerMoved(pos), press(pos, true)]);
                    frame(vec![press(pos, false)]);
                    frame(vec![]);
                }
            } else {
                let from = position(start);
                let to = position(end);
                frame(vec![egui::Event::PointerMoved(from), press(from, true)]);
                frame(vec![egui::Event::PointerMoved(to)]);
                frame(vec![press(to, false)]);
                frame(vec![]);
            }

            assert_eq!(hint, (start, end), "double_click={double_click}");
            let range = source_selection(&ctx, &note).unwrap();
            assert_eq!(&note.body[range], expected);
        }
    }

    #[test]
    fn dragging_inside_visible_inline_math_keeps_its_source_copyable() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let source = "# Note\n\n- Coefficient **$K_{bob}^{CID}$** and another formula $q$.";
        let start = source.find("CID").unwrap();
        let end = start + "CID".len();
        let delimiter = source.find('$').unwrap();
        let other_formula = source.find("$q$").unwrap() + 1;
        let mut note = Note::new();
        note.body = source.into();
        let id = egui::Id::new(("note-editor", "math-drag"));
        let mut hint = (start, start);
        let mut frame = |events| ctx.run_ui(egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(740.0, 500.0))),
            events, ..Default::default()
        }, |ui| {
            let result = show_editor(ui, &mut note, &Settings::default(), &crate::theme::by_name("Moss"),
                "math-drag", false, None, hint, false, &mut ImageCache::default(), &mut BTreeSet::new());
            hint = result.cursor.unwrap_or(hint);
        });
        frame(vec![]);
        ctx.memory_mut(|memory| memory.request_focus(id));
        store_caret(&ctx, id, start);
        let galley = |output: &egui::FullOutput| output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == source => Some((text.pos, text.galley.clone())),
            _ => None,
        }).expect("editor text");
        let (origin, raw) = galley(&frame(vec![]));
        let pos = |index| origin + raw.pos_from_cursor(egui::text::CCursor::new(index)).center().to_vec2();
        let press = |pos, pressed| egui::Event::PointerButton {
            pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
        };
        frame(vec![egui::Event::PointerMoved(pos(start)), press(pos(start), true)]);
        frame(vec![egui::Event::PointerMoved(pos(end))]);
        frame(vec![press(pos(end), false)]);
        let (_, selected) = galley(&frame(vec![]));
        let color = |index| selected.job.sections.iter().find(|section| section.byte_range.contains(&index))
            .expect("inline math run").format.color;
        assert_ne!(color(start), Color32::TRANSPARENT);
        assert_ne!(color(delimiter), Color32::TRANSPARENT);
        assert_eq!(color(delimiter - 1), Color32::TRANSPARENT);
        assert_eq!(color(other_formula), Color32::TRANSPARENT);

        let copy = frame(vec![egui::Event::Copy]);
        assert!(copy.platform_output.commands.iter().any(|command|
            matches!(command, egui::OutputCommand::CopyText(text) if text == "CID")));
        assert_eq!(hint, (start, end));
        assert_eq!(note.body, source);
    }

    #[test]
    fn clicking_at_line_end_reveals_markdown_before_backspace() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let mut note = Note::new();
        note.body = "**Grassetto** e testo".into();
        let end = note.body.chars().count();
        let mut caret = (0, 0);
        let mut frame = |events| {
            ctx.run(egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 800.0))),
                events, ..Default::default()
            }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let result = show_editor(ui, &mut note, &Settings::default(),
                        &crate::theme::by_name("Moss"), "click-backspace", false, None,
                        caret, false, &mut ImageCache::default(), &mut BTreeSet::new());
                    caret = result.cursor.unwrap_or(caret);
                });
            }).shapes.into_iter().find_map(|shape| match shape.shape {
                egui::Shape::Text(text) if text.galley.text() == note.body => Some(text),
                _ => None,
            }).unwrap()
        };
        let text = frame(vec![]);
        let pos = text.pos + text.galley.pos_from_cursor(text.galley.end()).center().to_vec2();
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton {
                pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
            }]);
        }
        let editing = frame(vec![]);
        assert_ne!(editing.galley.job.sections[0].format.color, Color32::TRANSPARENT);
        let after = frame(vec![key_event(egui::Key::Backspace)]);
        assert_eq!(after.galley.pos_from_cursor(egui::text::CCursor::new(2)),
            editing.galley.pos_from_cursor(egui::text::CCursor::new(2)));
        assert_eq!(note.body, "**Grassetto** e test");
        assert_eq!(caret, (end - 1, end - 1));
    }

    #[test]
    fn emoji_commit_inserts_at_caret_and_keeps_following_input() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let mut note = Note::new();
        note.body = "Hello world".into();
        let caret = 6;
        let editor_id = egui::Id::new(("note-editor", "input-test"));
        editor_frame(&ctx, &mut note, (caret, caret), vec![]);
        ctx.memory_mut(|memory| memory.request_focus(editor_id));
        store_caret(&ctx, editor_id, caret);
        editor_frame(&ctx, &mut note, (caret, caret), vec![]);
        let mut events = vec![
            egui::Event::Ime(egui::ImeEvent::Commit("🐗".into())),
            egui::Event::Ime(egui::ImeEvent::Disabled),
        ];
        let mut composing = false;
        crate::app::normalize_ime_commits(&mut events, &mut composing);
        let result = editor_frame(&ctx, &mut note, (caret, caret), events);
        assert_eq!(note.body, "Hello 🐗world");
        let next = result.cursor.unwrap();
        editor_frame(&ctx, &mut note, next, vec![key_event(egui::Key::Backspace)]);
        assert_eq!(note.body, "Hello world");
        store_caret(&ctx, editor_id, 11);
        editor_frame(&ctx, &mut note, (11, 11), vec![]);
        let mut events = vec![egui::Event::Ime(egui::ImeEvent::Commit("🙂".into()))];
        crate::app::normalize_ime_commits(&mut events, &mut composing);
        editor_frame(&ctx, &mut note, (11, 11), events);
        assert_eq!(note.body, "Hello world🙂");
    }

    #[test]
    fn ime_normalization_keeps_preedit_sessions_intact_across_frames() {
        let mut composing = false;
        let mut events = vec![
            egui::Event::Ime(egui::ImeEvent::Enabled),
            egui::Event::Ime(egui::ImeEvent::Preedit("に".into())),
        ];
        crate::app::normalize_ime_commits(&mut events, &mut composing);
        assert!(composing);
        assert_eq!(events.len(), 2);
        let mut commit = vec![egui::Event::Ime(egui::ImeEvent::Commit("日本".into()))];
        crate::app::normalize_ime_commits(&mut commit, &mut composing);
        assert_eq!(commit.len(), 1);
        assert!(!composing);
    }

    #[test]
    fn home_moves_to_list_text_and_shift_home_selects_to_it() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let mut note = Note::new();
        let source = "# Perché 🐗\n  -   Prima voce\n\t+ [x] Fatto oggi\n1. Numero\nOrdinary\n```\n- Codice\n```";
        note.body = source.into();
        let editor_id = egui::Id::new(("note-editor", "input-test"));
        let at = |text| source[..source.find(text).unwrap()].chars().count();
        let home = |modifiers| egui::Event::Key {
            key: egui::Key::Home, physical_key: None, pressed: true, repeat: false, modifiers,
        };
        editor_frame(&ctx, &mut note, (0, 0), vec![]);
        ctx.memory_mut(|memory| memory.request_focus(editor_id));

        for (text, start) in [("Prima", "Prima"), ("Fatto", "Fatto"), ("Numero", "1. "),
            ("Ordinary", "Ordinary"), ("Codice", "- Codice")]
        {
            let caret = at(text) + 2;
            store_caret(&ctx, editor_id, caret);
            let result = editor_frame(&ctx, &mut note, (caret, caret), vec![home(egui::Modifiers::NONE)]);
            assert_eq!(result.cursor, Some((at(start), at(start))), "{text}");
            assert!(!result.changed);
        }

        let caret = at("Fatto") + 3;
        store_caret(&ctx, editor_id, caret);
        let result = editor_frame(&ctx, &mut note, (caret, caret), vec![home(egui::Modifiers::SHIFT)]);
        assert_eq!(result.cursor, Some((at("Fatto"), caret)));
        let state = TextEdit::load_state(&ctx, editor_id).unwrap();
        assert_eq!(state.cursor.char_range().unwrap().primary.index, at("Fatto"));
        ctx.set_os(egui::os::OperatingSystem::Windows);
        store_caret(&ctx, editor_id, caret);
        let result = editor_frame(&ctx, &mut note, (caret, caret), vec![home(egui::Modifiers::CTRL)]);
        assert_eq!(result.cursor, Some((at("Perché"), at("Perché"))));
        assert_eq!(note.body, source);
    }

    #[test]
    fn home_and_shift_home_follow_the_wrapped_row_of_a_list_item() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let mut note = Note::new();
        note.body = format!("- {} fine", "parola ".repeat(30));
        let end = note.body.chars().count();
        let size = Vec2::new(600.0, 800.0);
        let mut row_start = 0;
        let _ = ctx.run(egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            ..Default::default()
        }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let galley = layout_editor(ui, &note.body, &crate::theme::by_name("Moss"),
                    &Settings::default(), None, ui.available_width(), (end, end), &mut Vec::new());
                row_start = galley.cursor_begin_of_row(&galley.end()).index;
            });
        });
        assert!(row_start > 2 && row_start < end);
        let id = egui::Id::new(("note-editor", "input-test"));
        editor_frame(&ctx, &mut note, (end, end), vec![]);
        ctx.memory_mut(|memory| memory.request_focus(id));

        for (modifiers, expected) in [(egui::Modifiers::NONE, (row_start, row_start)),
            (egui::Modifiers::SHIFT, (row_start, end))]
        {
            store_caret(&ctx, id, end);
            let result = editor_frame(&ctx, &mut note, (end, end), vec![egui::Event::Key {
                key: egui::Key::Home, physical_key: None, pressed: true, repeat: false, modifiers,
            }]);
            assert_eq!(result.cursor, Some(expected));
            assert!(!result.changed);
        }
    }

    #[test]
    fn tab_nests_ordered_items_and_shift_tab_resumes_parent_numbering() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let mut note = Note::new();
        note.body = "1. Parent\n2. Child".into();
        let caret = note.body.chars().count();
        let editor_id = egui::Id::new(("note-editor", "input-test"));
        editor_frame(&ctx, &mut note, (caret, caret), vec![]);
        ctx.memory_mut(|memory| memory.request_focus(editor_id));
        store_caret(&ctx, editor_id, caret);
        editor_frame(&ctx, &mut note, (caret, caret), vec![]);
        let result = editor_frame(&ctx, &mut note, (caret, caret), vec![key_event(egui::Key::Tab)]);
        assert!(result.changed);
        assert_eq!(note.body, "1. Parent\n  1. Child");
        let caret = note.body.chars().count();
        assert_eq!(result.cursor, Some((caret, caret)));

        let event = egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::SHIFT,
        };
        let result = editor_frame(&ctx, &mut note, (caret, caret), vec![event]);
        assert!(result.changed);
        assert_eq!(note.body, "1. Parent\n2. Child");
        let caret = note.body.chars().count();
        assert_eq!(result.cursor, Some((caret, caret)));
    }

    #[test]
    fn tab_indents_partially_selected_lines_and_keeps_the_selection() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let mut note = Note::new();
        let source = "Prima 🐗\ncaffè\nUltima";
        note.body = source.into();
        let selection = (3, 10);
        let id = egui::Id::new(("note-editor", "input-test"));
        editor_frame(&ctx, &mut note, selection, vec![]);
        ctx.memory_mut(|memory| memory.request_focus(id));
        store_selection(&ctx, id, (selection.1, selection.0));
        editor_frame(&ctx, &mut note, selection, vec![]);

        let result = editor_frame(&ctx, &mut note, selection, vec![key_event(egui::Key::Tab)]);
        assert!(result.changed);
        assert_eq!(note.body, "  Prima 🐗\n  caffè\nUltima");
        assert_eq!(result.cursor, Some((5, 14)));
        let state = TextEdit::load_state(&ctx, id).unwrap();
        assert_eq!(state.cursor.char_range().unwrap().primary.index, 5);

        let result = editor_frame(&ctx, &mut note, (5, 14), vec![egui::Event::Key {
            key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false,
            modifiers: egui::Modifiers::SHIFT,
        }]);
        assert_eq!(note.body, source);
        assert_eq!(result.cursor, Some(selection));
        editor_frame(&ctx, &mut note, selection, vec![egui::Event::Key {
            key: egui::Key::Z, physical_key: None, pressed: true, repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }]);
        assert_eq!(note.body, "  Prima 🐗\n  caffè\nUltima");
    }

    #[test]
    fn indent_moves_list_items_with_their_continuations_and_children() {
        let source = "1. Parent\n2. A  \n   continuation\n  - [x] Child\n3. B\n\nAfter";
        let selection = (source.find("A  ").unwrap(), source.find("\n\nAfter").unwrap());
        let (nested, moved) = indent_lines(source, selection, false).unwrap();
        assert_eq!(nested, "1. Parent\n  1. A  \n     continuation\n    - [x] Child\n  2. B\n\nAfter");
        assert_eq!(indent_lines(&nested, moved, true).unwrap(), (source.into(), selection));

        let source = "Keep\n10. A  \n    continuation\n  - Child\nAfter";
        let selection = (source.find("A  ").unwrap(), source.find("Child").unwrap());
        let (nested, _) = indent_lines(source, selection, false).unwrap();
        assert_eq!(nested, "Keep\n  1. A  \n     continuation\n    - Child\nAfter");
        assert_eq!(indent_lines("a\nb", (0, 2), false).unwrap(), ("  a\nb".into(), (2, 4)));
        assert_eq!(indent_lines("```\n10. x\n```", (4, 8), false).unwrap().0, "```\n  10. x\n```");
    }

    #[test]
    fn indenting_a_folded_list_item_keeps_its_child_in_the_undo_history() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let mut note = Note::new();
        let source = "1. Parent\n2. Selected\n  - Child\n\nAfter";
        note.body = source.into();
        let mut folds = BTreeSet::from([1]);
        let start = source.find("Selected").unwrap();
        let selection = (start, start + 4);
        let id = egui::Id::new(("note-editor", "folded-indent"));
        let mut frame = |events, hint| ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
            show_editor(ui, &mut note, &Settings::default(), &crate::theme::by_name("Moss"),
                "folded-indent", false, None, hint, false, &mut ImageCache::default(), &mut folds);
        });
        frame(vec![], selection);
        ctx.memory_mut(|memory| memory.request_focus(id));
        store_selection(&ctx, id, selection);
        frame(vec![], selection);
        frame(vec![key_event(egui::Key::Tab)], selection);
        frame(vec![egui::Event::Key {
            key: egui::Key::Z, physical_key: None, pressed: true, repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }], (selection.0 + 2, selection.1 + 2));
        assert!(folds.is_empty());
        assert_eq!(note.body, source);
    }

    #[test]
    fn a_trailing_tag_slash_keeps_the_caret_on_its_line() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let ui = egui::Ui::new(ctx.clone(), egui::Id::new("tag-slash"), egui::UiBuilder::new());
            let text = "# Title\n\n#work/\nNext line";
            let caret = text.find("/").unwrap() + 1;
            let galley = layout_editor(&ui, text, &crate::theme::by_name("Moss"),
                &Settings::default(), None, 500.0, (caret, caret), &mut Vec::new());
            assert_eq!(galley.text(), text);
            let position = |index| galley.pos_from_cursor(egui::text::CCursor::new(index)).top();
            assert_eq!(position(caret - 1), position(caret));
            assert!(position(caret) < position(caret + 1));
            assert_eq!(markdown::tags_in_text(text), ["work"]);
        });
    }

    #[test]
    fn live_table_follows_reference_links_and_clears_selection_on_exit() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let url = "https://www.keepersecurity.com/features/encrypted-vault/";
        let source = format!(
            "| Password manager | Sync storage |\n| --- | --- |\n\
             | Keeper | [Provider cloud][keeper-sync] |\n\
             | Control | [Inline control]({url}) |\n\nOutside\n\n[keeper-sync]: {url}"
        );
        let mut note = Note::new();
        note.body.clone_from(&source);
        let table_id = egui::Id::new(("inline-table", &note.id));
        let mut hint = (usize::MAX, usize::MAX);
        let mut frame = |events| {
            let mut link = None;
            let output = ctx.run(egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 800.0))),
                events, ..Default::default()
            }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let result = show_editor(ui, &mut note, &Settings::default(), &crate::theme::by_name("Moss"),
                        "live-reference-test", false, None, hint, false, &mut ImageCache::default(), &mut BTreeSet::new());
                    hint = result.cursor.unwrap_or(hint);
                    link = result.link;
                });
            });
            (output, link)
        };
        let label = |frame: &egui::FullOutput, text| {
            frame.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(glyphs) if glyphs.galley.text() == text =>
                    Some(glyphs.pos + glyphs.galley.rect.center().to_vec2()),
                _ => None,
            }).unwrap_or_else(|| panic!("missing visible label {text}"))
        };
        let (output, _) = frame(vec![]);
        let mut click = |pos| {
            frame(vec![egui::Event::PointerMoved(pos)]);
            let button = |pressed| egui::Event::PointerButton {
                pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
            };
            frame(vec![button(true)]);
            frame(vec![button(false)]).1
        };
        for text in ["Provider cloud", "Inline control"] {
            assert_eq!(click(label(&output, text)), Some(LinkTarget::Web(url.into())));
            assert!(ctx.data(|data| data.get_temp::<Option<TableEditor>>(table_id).flatten().is_none()));
        }
        let provider = label(&output, "Provider cloud");
        assert_eq!(click(Pos2::new(580.0, provider.y)), None);
        let selected = ctx.data(|data| data.get_temp::<Option<TableEditor>>(table_id).flatten()).unwrap();
        assert_eq!((selected.row, selected.column), (1, 1));
        click(Pos2::new(70.0, 500.0));
        assert!(ctx.data(|data| data.get_temp::<Option<TableEditor>>(table_id).flatten().is_none()));
        let (output, _) = frame(vec![]);
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Text(text) if text.galley.text() == "Provider cloud")));
        let accent = crate::theme::by_name("Moss").accent;
        assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Rect(rect) if rect.stroke.color == accent && rect.rect.contains(provider))));
        assert_eq!(note.body, source);
    }

    #[test]
    fn clicking_a_rendered_cell_edits_the_note_and_tab_moves_to_the_next_cell() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let mut note = Note::new();
        note.body = "| Tea | Count |\n| --- | ---: |\n| Green | 2 |\n\nTail".into();
        let hint = (usize::MAX, usize::MAX);
        let position = Pos2::new(40.0, 20.0);
        let pointer = |pressed| egui::Event::PointerButton {
            pos: position,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };

        editor_frame(&ctx, &mut note, hint, vec![]);
        editor_frame(&ctx, &mut note, hint, vec![egui::Event::PointerMoved(position), pointer(true)]);
        let clicked = editor_frame(&ctx, &mut note, hint, vec![pointer(false)]);
        assert!(!clicked.changed);
        let hint = clicked.cursor.unwrap_or(hint);

        let first = editor_frame(&ctx, &mut note, hint, vec![egui::Event::Text(" |".into())]);
        assert!(first.changed);
        let second = editor_frame(&ctx, &mut note, hint, vec![egui::Event::Text(" Coffee".into())]);
        assert!(second.changed);
        editor_frame(&ctx, &mut note, hint, vec![key_event(egui::Key::Tab)]);
        let third = editor_frame(&ctx, &mut note, hint, vec![egui::Event::Text(" (£)".into())]);
        assert!(third.changed);
        let lines: Vec<_> = note.body.lines().collect();
        let (rows, alignment) = markdown::table_rows(&lines, 0).unwrap();
        assert_eq!(rows, [["Tea | Coffee", "Count (£)"], ["Green", "2"]]);
        assert_eq!(alignment, [TableAlignment::Left, TableAlignment::Right]);
        assert!(note.body.ends_with("\n\nTail"));
    }

    #[test]
    fn table_menu_uses_the_active_cell_and_toggles_the_view_manually() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let mut note = Note::new();
        note.body = "| Tea | Count |\n| --- | ---: |\n| Green | 2 |\n| Black | 3 |".into();
        let mut hint = (usize::MAX, usize::MAX);
        let mut images = ImageCache::default();
        let mut folds = BTreeSet::new();
        let mut frame = |note: &mut Note, events| {
            ctx.run(egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 800.0))),
                events, ..Default::default()
            }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    egui::Frame::new().inner_margin(egui::Margin { left: 60, ..Default::default() })
                        .show(ui, |ui| {
                            let result = show_editor(ui, note, &Settings::default(), &crate::theme::by_name("Moss"),
                                "table-menu-test", false, None, hint, false, &mut images, &mut folds);
                            hint = result.cursor.unwrap_or(hint);
                        });
                });
            })
        };
        let label = |frame: &egui::FullOutput, text: &str| {
            frame.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(shape) if shape.galley.text() == text =>
                    Some(shape.pos + shape.galley.rect.center().to_vec2()),
                _ => None,
            }).unwrap_or_else(|| panic!("missing visible label {text}"))
        };
        let mut click = |note: &mut Note, pos: Pos2| {
            let button = |pressed| egui::Event::PointerButton {
                pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
            };
            frame(note, vec![egui::Event::PointerMoved(pos)]);
            frame(note, vec![]);
            frame(note, vec![button(true)]);
            frame(note, vec![button(false)]);
            frame(note, vec![])
        };

        let menu = Pos2::new(43.0, 24.0);
        let opened = click(&mut note, menu);
        let markdown = label(&opened, "Show Markdown");
        click(&mut note, markdown);
        let reopened = click(&mut note, menu);
        let table = label(&reopened, "Show table");
        let rendered = click(&mut note, table);
        let cell = label(&rendered, "2");
        click(&mut note, cell);
        let reopened = click(&mut note, menu);
        let column = label(&reopened, "Column");
        let submenu = click(&mut note, column);
        let insert = label(&submenu, "Insert left");
        click(&mut note, insert);
        let reopened = click(&mut note, menu);
        let row = label(&reopened, "Row");
        let submenu = click(&mut note, row);
        let insert = label(&submenu, "Insert above");
        click(&mut note, insert);
        let (rows, _) = markdown::table_rows(&note.body.lines().collect::<Vec<_>>(), 0).unwrap();
        assert_eq!(rows, [["Tea", "", "Count"], ["", "", ""], ["Green", "", "2"], ["Black", "", "3"]]);
    }

    #[test]
    fn arrow_down_leaves_closed_and_unclosed_code_then_types_prose() {
        for source in ["# Note\n\n```go\nhello()\n```", "# Note\n\n```go\nhello()"] {
            let ctx = egui::Context::default();
            crate::app::install_fonts(&ctx);
            let mut note = Note::new();
            note.body = source.into();
            let caret = source.find("hello()").unwrap() + "hello()".len();
            editor_frame(&ctx, &mut note, (caret,caret), vec![]);
            let id = egui::Id::new(("note-editor","input-test"));
            store_caret(&ctx,id,caret);
            ctx.memory_mut(|m| m.request_focus(id));
            let result = editor_frame(&ctx,&mut note,(caret,caret),vec![key_event(egui::Key::ArrowDown)]);
            assert!(result.changed);
            let caret = result.cursor.unwrap();
            assert_eq!(caret.0, note.body.chars().count());
            assert!(note.body.ends_with("```\n\n"));
            editor_frame(&ctx,&mut note,caret,vec![egui::Event::Text("Prosa fuori dal codice.".into())]);
            assert!(note.body.ends_with("\n\nProsa fuori dal codice."));
            assert!(matches!(markdown::blocks(&note.body).last().unwrap().kind, BlockKind::Paragraph(_)));
        }
    }

    #[test]
    fn alt_return_stays_in_the_list_item() {
        for (marker, indent, next) in [("- ", "  ", "- "), ("  9. ", "     ", "  10. ")] {
            let ctx = egui::Context::default();
            crate::app::install_fonts(&ctx);
            let mut note = Note::new();
            note.body = format!("{marker}CaffèSeconda");
            let caret = marker.chars().count() + "Caffè".chars().count();
            editor_frame(&ctx, &mut note, (caret, caret), vec![]);
            let id = egui::Id::new(("note-editor", "input-test"));
            store_caret(&ctx, id, caret);
            ctx.memory_mut(|m| m.request_focus(id));

            let alt_return = egui::Event::Key {
                key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false,
                modifiers: egui::Modifiers::ALT,
            };
            let result = editor_frame(&ctx, &mut note, (caret, caret), vec![alt_return.clone()]);
            assert!(result.changed);
            assert_eq!(note.body, format!("{marker}Caffè  \n{indent}Seconda"));
            let second_line = caret + 3 + indent.len();
            assert_eq!(result.cursor, Some((second_line, second_line)));
            let blocks = markdown::blocks(&note.body);
            assert_eq!(blocks.len(), 1);
            assert!(matches!(&blocks[0].kind, BlockKind::Bullet { text, .. }
                | BlockKind::Numbered { text, .. } if text == "Caffè\nSeconda"));
            assert!(crate::export::md_to_html(&note.body).contains("Caffè<br/>Seconda"));
            assert!(crate::export::md_to_xhtml(&note.body).contains("Caffè<br/>Seconda"));
            assert!(crate::export::md_to_rtf(&note.body).contains("\\line Seconda"));

            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                let ui = egui::Ui::new(ctx.clone(), egui::Id::new("list-break"), egui::UiBuilder::new());
                let galley = layout_editor(&ui, &note.body, &crate::theme::by_name("Moss"),
                    &Settings::default(), None, 600.0, (second_line, second_line), &mut Vec::new());
                let first = &galley.rows[0];
                let second = &galley.rows[1];
                let first_x = first.pos.x + first.glyphs[marker.len()].pos.x;
                let second_x = second.pos.x + second.glyphs[indent.len()].pos.x;
                assert!((first_x - second_x).abs() <= 1.0, "{first_x} vs {second_x}");
            });

            let end = note.body.chars().count();
            store_caret(&ctx, id, end);
            ctx.memory_mut(|m| m.request_focus(id));
            let result = editor_frame(&ctx, &mut note, (end, end), vec![alt_return]);
            editor_frame(&ctx, &mut note, result.cursor.unwrap(), vec![egui::Event::Text("Terza".into())]);
            let end = note.body.chars().count();
            store_caret(&ctx, id, end);
            editor_frame(&ctx, &mut note, (end, end), vec![key_event(egui::Key::Enter)]);
            assert_eq!(note.body, format!("{marker}Caffè  \n{indent}Seconda  \n{indent}Terza\n{next}"));
        }
    }

    #[test]
    fn return_keeps_code_but_second_return_on_empty_final_line_exits() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let mut note = Note::new();
        note.body = "```go\nhello()".into();
        let caret = note.body.len();
        editor_frame(&ctx,&mut note,(caret,caret),vec![]);
        let id = egui::Id::new(("note-editor","input-test"));
        store_caret(&ctx,id,caret);
        ctx.memory_mut(|m| m.request_focus(id));
        let r = editor_frame(&ctx,&mut note,(caret,caret),vec![key_event(egui::Key::Enter)]);
        assert_eq!(note.body, "```go\nhello()\n");
        editor_frame(&ctx,&mut note,r.cursor.unwrap(),vec![key_event(egui::Key::Enter)]);
        assert_eq!(note.body, "```go\nhello()\n```\n\n");
    }

    #[test]
    fn code_that_looks_like_markdown_keeps_literal_editing_rules() {
        let text = "````md\n## not a heading\n- not a list\n```\n~~~~\n````\n\nOutside";
        assert_eq!(markdown::code_line_mask(text), [true,true,true,true,true,true,false,false]);
        let caret = text.find("- not a list").unwrap() + 2;
        assert!(matches!(list_enter_at(text,caret),ListEnter::Plain));
        assert!(list_marker_range_at(text,caret).is_none());
        assert_eq!(markdown::heading_anchor("Titolo **con stile** e caffè"),"titolo-con-stile-e-caffè");
        assert!(crate::export::md_to_html("## Titolo **con stile** e caffè")
            .contains("id=\"titolo-con-stile-e-caffè\""));
    }

    #[test]
    fn clicking_blank_paper_after_terminal_code_creates_a_paragraph() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let mut note = Note::new();
        note.body = "```go\nhello()".into();
        let hint = (usize::MAX / 2,usize::MAX / 2);
        editor_frame(&ctx,&mut note,hint,vec![]);
        let pos = Pos2::new(100.0,300.0);
        editor_frame(&ctx,&mut note,hint,vec![egui::Event::PointerMoved(pos)]);
        editor_frame(&ctx,&mut note,hint,vec![egui::Event::PointerButton {
            pos,button:egui::PointerButton::Primary,pressed:true,modifiers:egui::Modifiers::NONE,
        }]);
        let r = editor_frame(&ctx,&mut note,hint,vec![egui::Event::PointerButton {
            pos,button:egui::PointerButton::Primary,pressed:false,modifiers:egui::Modifiers::NONE,
        }]);
        assert!(r.changed);
        assert_eq!(note.body,"```go\nhello()\n```\n\n");
        editor_frame(&ctx,&mut note,r.cursor.unwrap(),vec![egui::Event::Text("A paragraph.".into())]);
        assert!(note.body.ends_with("\n\nA paragraph."));
    }

    #[test]
    fn command_return_exits_without_changing_internal_code_lines() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let mut note = Note::new();
        note.body = "```go\nfirst()\nsecond()\n```".into();
        let source = note.body.clone();
        let caret = 10;
        editor_frame(&ctx,&mut note,(caret,caret),vec![]);
        let id = egui::Id::new(("note-editor","input-test"));
        store_caret(&ctx,id,caret);
        ctx.memory_mut(|m| m.request_focus(id));
        let event = egui::Event::Key {
            key:egui::Key::Enter,physical_key:None,pressed:true,repeat:false,
            modifiers:egui::Modifiers::COMMAND,
        };
        let r = editor_frame(&ctx,&mut note,(caret,caret),vec![event]);
        assert!(r.changed);
        assert_eq!(note.body,format!("{source}\n\n"));
        assert_eq!(r.cursor,Some((note.body.chars().count(),note.body.chars().count())));
    }

    #[test]
    fn code_exit_can_be_undone() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let mut note = Note::new();
        note.body = "```go\nhello()".into();
        let before = note.body.clone();
        let caret = note.body.len();
        editor_frame(&ctx,&mut note,(caret,caret),vec![]);
        let id = egui::Id::new(("note-editor","input-test"));
        store_caret(&ctx,id,caret);
        ctx.memory_mut(|m| m.request_focus(id));
        let r = editor_frame(&ctx,&mut note,(caret,caret),vec![key_event(egui::Key::ArrowDown)]);
        editor_frame(&ctx,&mut note,r.cursor.unwrap(),vec![egui::Event::Key {
            key:egui::Key::Z,physical_key:None,pressed:true,repeat:false,
            modifiers:egui::Modifiers::COMMAND,
        }]);
        assert_eq!(note.body,before);
    }

    #[test]
    fn fenced_code_preserves_source_and_uses_one_continuous_background() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        for dark in [false, true] {
            let palette = crate::theme::by_name(if dark { "Moss Dark" } else { "Moss" });
            let settings = Settings::default();
            for text in [
                "# Code\n\n```rust\n    let café = \"ciao 🐻\";\n\n```\nAfter",
                "````md\n```\n~~~\n````",
                "```python\n  x = 42\n",
                "~~~\n~~~",
                "  ```rust\n  let x = 1;\n  ```",
            ] {
                let _ = ctx.run(egui::RawInput::default(), |ctx| {
                    let ui = egui::Ui::new(ctx.clone(), egui::Id::new("code-layout-test"),
                        egui::UiBuilder::new().max_rect(Rect::from_min_size(Pos2::ZERO, Vec2::new(240.0, 800.0))));
                    let mut overlays = Vec::new();
                    let galley = layout_editor(&ui, text, &palette, &settings, None,
                        240.0, (usize::MAX / 2, usize::MAX / 2), &mut overlays);
                    assert_eq!(galley.job.text, text, "source/caret mapping must stay exact");
                    assert_eq!(overlays.iter().filter(|o| matches!(o, Overlay::CodeBlock { .. })).count(), 1);
                    assert!(galley.job.sections.iter().all(|s| s.byte_range.end <= text.len()));
                });
            }
        }
    }

    #[test]
    fn syntax_highlighting_has_colors_and_retains_multiline_state() {
        for dark in [false, true] {
            let fmt = egui::TextFormat::default();
            let mut lexer = CodeHighlighter::new("rust", dark);
            let mut job = egui::text::LayoutJob::default();
            lexer.append(&mut job, "let x = \"hello\";", &fmt, None, Color32::YELLOW);
            assert_eq!(job.text, "let x = \"hello\";");
            let colors: std::collections::HashSet<_> = job.sections.iter()
                .map(|s| s.format.color).collect();
            assert!(colors.len() >= 3);
            let mut comments = CodeHighlighter::new("rust", dark);
            comments.append(&mut job, "/* comment", &fmt, None, Color32::YELLOW);
            let comment_color = job.sections.last().unwrap().format.color;
            if !dark {
                assert!(comment_color.r() <= 116 && comment_color.g() <= 116 && comment_color.b() <= 116,
                    "comments should stay readable on a light code background: {comment_color:?}");
            }
            let mut next = egui::text::LayoutJob::default();
            comments.append(&mut next, "still a comment */", &fmt, None, Color32::YELLOW);
            assert_eq!(next.sections[0].format.color, comment_color);
        }
    }

    #[test]
    fn reading_code_matches_fence_rules_and_preserves_blank_lines() {
        let blocks = markdown::blocks("````rust\n\n    let x = 1;\n```\n~~~\n````\nAfter");
        match &blocks[0].kind {
            BlockKind::Code { lang, text } => {
                assert_eq!(lang, "rust");
                assert_eq!(text, "\n    let x = 1;\n```\n~~~");
            }
            other => panic!("expected code, got {other:?}"),
        }
        assert_eq!(blocks[0].line, 0);
        assert!(matches!(&blocks[1].kind, BlockKind::Paragraph(t) if t == "After"));
    }

    /// Lay the sample out the way the editor does, with the caret far
    /// away so every marker is hidden, and report where the drawn
    /// elements and the text land. The checkbox and the bullet disc
    /// are painted over their hidden marker slots: the gap between the
    /// marker slot and the text must be wide enough for them.
    #[test]
    fn list_markers_leave_room_for_drawn_elements() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let palette = crate::theme::by_name("Moss");
        let settings = crate::model::Settings::default();
        let text = "- [ ] a task\n- a bullet\n1. a number\n  - nested\n    - deeper";
        ctx.run(egui::RawInput::default(), |ctx| {
            let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 800.0));
            let mut ui = egui::Ui::new(
                ctx.clone(),
                egui::Id::new("layout-test"),
                egui::UiBuilder::new().max_rect(rect),
            );
            let mut overlays = Vec::new();
            let galley = layout_editor(
                &mut ui,
                text,
                &palette,
                &settings,
                None,
                600.0,
                (usize::MAX / 2, usize::MAX / 2),
                &mut overlays,
            );
            let x = |c: usize| {
                galley
                    .pos_from_cursor(egui::text::CCursor::new(c))
                    .min
                    .x
            };
            // Line 0 "- [ ] a task": the bracket is char 2, the text 'a' 6.
            let box_left = x(2) + 1.0;
            let box_right = box_left + (settings.font_size * 1.05).min(17.0).max(11.0);
            let task_text = x(6);
            println!(
                "task: checkbox [{:.2}, {:.2}], text at {:.2} → gap after box {:.2}",
                box_left,
                box_right,
                task_text,
                task_text - box_right
            );
            // Line 1 "- a bullet": the marker is char 13, the text 15.
            // The disc is painted at marker + 0.30·size with radius
            // 0.16·size, so the text must clear it with a gap.
            let marker_x = x(13);
            let bullet_text = x(15);
            let disc_right = marker_x + settings.font_size * 0.30
                + settings.font_size * 0.16;
            println!(
                "bullet: marker at {:.2}, disc right {:.2}, text at {:.2}",
                marker_x, disc_right, bullet_text
            );
            // Line 2 "1. a number": the number starts at char 25.
            println!("number: starts at {:.2}", x(25));
            let nested_marker = text.find("- nested").unwrap();
            let deeper_marker = text.find("- deeper").unwrap();
            assert!(x(nested_marker) - marker_x >= settings.font_size);
            assert!(x(deeper_marker) - x(nested_marker) >= settings.font_size);
            assert!(
                task_text >= box_right + 1.0,
                "the checkbox (right edge {:.2}) must clear the task text at {:.2}",
                box_right,
                task_text
            );
            assert!(
                bullet_text >= disc_right + 1.0,
                "the disc (right edge {:.2}) must clear the bullet text at {:.2}",
                disc_right,
                bullet_text
            );
            assert!(overlays.iter().any(|o| matches!(o, Overlay::Bullet { .. })));
            assert!(overlays.iter().any(|o| matches!(o, Overlay::Checkbox { .. })));
        });
    }

    #[test]
    fn attachment_width_follows_the_original_formula() {
        // 0x100041f00: text container width − 20 − 2 × lineFragmentPadding.
        assert_eq!(attachment_max_width(600.0), 570.0);
        assert_eq!(attachment_max_width(100.0), 80.0);
    }

    #[test]
    fn return_continues_and_ends_lists() {
        let mut text = "- one".to_string();
        // Continuing a bullet.
        assert!(matches!(
            list_enter_at(&text, 5),
            ListEnter::Continue { ref marker, .. } if marker == "- "
        ));
        // Continuing a numbered item.
        text = "1. one".into();
        assert!(matches!(
            list_enter_at(&text, 6),
            ListEnter::Continue { ref marker, .. } if marker == "2. "
        ));
        // A done task continues unchecked.
        text = "- [x] done".into();
        assert!(matches!(
            list_enter_at(&text, 10),
            ListEnter::Continue { ref marker, .. } if marker == "- [ ] "
        ));
        // An empty item ends the list.
        text = "  - ".into();
        assert!(matches!(
            list_enter_at(&text, 4),
            ListEnter::End { line_start: 0, line_end: 4 }
        ));
        text = "3. ".into();
        assert!(matches!(list_enter_at(&text, 3), ListEnter::End { .. }));
        text = "* [x]".into();
        assert!(matches!(list_enter_at(&text, 5), ListEnter::End { .. }));
        // Nested items keep their indent.
        text = "  - nested".into();
        assert!(matches!(
            list_enter_at(&text, 10),
            ListEnter::Continue { ref indent, ref marker } if indent == "  " && marker == "- "
        ));
        // A plain paragraph is untouched.
        text = "just words".into();
        assert!(matches!(list_enter_at(&text, 4), ListEnter::Plain));
    }

    /// The person's rule, taken against the original: going onto a
    /// bullet or task line keeps the drawn view — the marker is never
    /// shown as code, the disc and the checkbox stay painted, and the
    /// line's text does not move when the caret arrives.
    #[test]
    fn caret_on_a_list_line_keeps_the_drawn_view() {
        let ctx = egui::Context::default();
        crate::app::install_fonts(&ctx);
        let palette = crate::theme::by_name("Moss");
        let settings = crate::model::Settings::default();
        let text = "- [ ] a task\n- a bullet";
        let lay = |cursor: (usize, usize), overlays: &mut Vec<Overlay>| -> Arc<Galley> {
            let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 800.0));
            let mut ui = egui::Ui::new(
                ctx.clone(),
                egui::Id::new("layout-test-live"),
                egui::UiBuilder::new().max_rect(rect),
            );
            layout_editor(
                &mut ui,
                text,
                &palette,
                &settings,
                None,
                600.0,
                cursor,
                overlays,
            )
        };
        ctx.run(egui::RawInput::default(), |_| {
            // The caret inside the task's text: the checkbox is still
            // drawn (not skipped) over its hidden marker.
            let mut overlays = Vec::new();
            lay((8, 8), &mut overlays);
            match overlays.iter().find(|o| matches!(o, Overlay::Checkbox { .. })) {
                Some(Overlay::Checkbox { active, .. }) => {
                    assert!(!*active, "the checkbox must stay drawn on the caret's line");
                }
                _ => panic!("the task's checkbox overlay is missing"),
            }
            // The caret inside the bullet's text: the disc stays too.
            let mut overlays = Vec::new();
            lay((17, 17), &mut overlays);
            match overlays.iter().find(|o| matches!(o, Overlay::Bullet { .. })) {
                Some(Overlay::Bullet { active, .. }) => {
                    assert!(!*active, "the bullet's disc must stay drawn on the caret's line");
                }
                _ => panic!("the bullet's disc overlay is missing"),
            }
            // And the text does not shift when the caret arrives: the
            // hidden-marker layout is the same one both times, so the
            // task's text starts at the same x (raw code would push it
            // elsewhere).
            let x_at = |cursor: (usize, usize)| {
                let mut overlays = Vec::new();
                let galley = lay(cursor, &mut overlays);
                galley
                    .pos_from_cursor(egui::text::CCursor::new(6))
                    .min
                    .x
            };
            let away = x_at((usize::MAX / 2, usize::MAX / 2));
            let on_line = x_at((8, 8));
            assert!(
                (away - on_line).abs() < 0.5,
                "the task's text must not shift when the caret arrives ({away} vs {on_line})"
            );
        });
    }

    /// Markers go whole: Backspace at an item's text, Delete from the
    /// front of one, and never a bracket left behind (the original's
    /// attachment cells delete as single units).
    #[test]
    fn markers_die_whole_on_backspace_and_delete() {
        // A task: the caret at the start of its text eats the marker.
        assert_eq!(backspace_marker_range("- [ ] buy milk", 6), Some((0, 6)));
        // Anywhere inside the hidden marker: the same whole-marker bite.
        assert_eq!(backspace_marker_range("- [ ] buy milk", 3), Some((0, 6)));
        // Before the marker, Backspace stays the ordinary kind.
        assert_eq!(backspace_marker_range("- [ ] buy milk", 0), None);
        // Inside the text, it deletes text.
        assert_eq!(backspace_marker_range("- [ ] buy milk", 7), None);
        // Bullets and numbers behave the same.
        assert_eq!(backspace_marker_range("- milk", 2), Some((0, 2)));
        assert_eq!(backspace_marker_range("1. milk", 3), Some((0, 3)));
        // An empty item leaves an empty line.
        assert_eq!(backspace_marker_range("- [ ] ", 6), Some((0, 6)));
        // An indented item keeps its indent; only the marker goes.
        assert_eq!(backspace_marker_range("  - [ ] x", 8), Some((2, 8)));
        // Plain lines are untouched.
        assert_eq!(backspace_marker_range("just words", 4), None);

        // Delete eats the marker from the front.
        assert_eq!(delete_marker_range("- [ ] x", 0), Some((0, 6)));
        assert_eq!(delete_marker_range("- [ ] x", 3), Some((0, 6)));
        // At the marker's end, Delete takes the text character instead.
        assert_eq!(delete_marker_range("- [ ] x", 6), None);
        assert_eq!(delete_marker_range("plain", 0), None);
    }

    /// A selection that touches part of a marker covers the whole marker
    /// before an edit lands: attachment cells cannot be half-selected.
    #[test]
    fn selections_snap_to_whole_markers() {
        // A drag that ends inside the checkbox grows to cover it.
        assert_eq!(snap_selection_to_markers("- [ ] buy milk", 0, 3), (0, 6));
        // A selection beginning inside the marker starts at its front.
        assert_eq!(snap_selection_to_markers("- [ ] buy milk", 3, 9), (0, 9));
        // Whole markers and outside selections do not move.
        assert_eq!(snap_selection_to_markers("- [ ] buy milk", 0, 6), (0, 6));
        assert_eq!(snap_selection_to_markers("- [ ] buy milk", 6, 9), (6, 9));
        assert_eq!(snap_selection_to_markers("plain words", 2, 5), (2, 5));
    }
}
