use std::ops::Range;

use egui::{self, Frame, RectAlign, RichText, Stroke, Ui, Vec2};

use crate::app::Action;
use crate::icons::{self, Icon};
use crate::markdown::{self, CalloutKind, HighlightColor};
use crate::theme::{self, Palette};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormatKind {
    Bold,
    Italic,
    Underline,
    Strike,
    Highlight,
    HighlightColor(HighlightColor),
    Code,
    CodeBlock,
    Heading(usize),
    Bullet,
    Numbered,
    Todo,
    CompletedTodo,
    Quote,
    Callout(CalloutKind),
    Link,
    Table,
    Separator,
    Clear,
}

fn byte_at(text: &str, position: usize) -> usize {
    text.char_indices()
        .nth(position)
        .map_or(text.len(), |(byte, _)| byte)
}

fn line_end(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |offset| {
        let newline = at + offset;
        if text[..newline].ends_with('\r') {
            newline - 1
        } else {
            newline
        }
    })
}

pub fn edit(
    text: &mut String,
    selection: (usize, usize),
    kind: FormatKind,
) -> ((usize, usize), Option<usize>) {
    use FormatKind::*;

    let mut start = byte_at(text, selection.0.min(selection.1));
    let end = byte_at(text, selection.0.max(selection.1));
    if start < end
        && matches!(
            kind,
            Bold | Italic | Underline | Strike | Highlight | HighlightColor(_) | Code | Link
        )
    {
        let line_start = text[..start].rfind('\n').map_or(0, |byte| byte + 1);
        let line = &text[line_start..line_end(text, start).max(start)];
        let trimmed = line.trim_start_matches([' ', '\t']);
        let indent = line.len() - trimmed.len();
        let prefix = crate::fold::heading_level(line)
            .map(|level| level + 1)
            .or_else(|| crate::markdown::list_marker_len(trimmed).map(|(len, _)| len))
            .or_else(|| {
                trimmed
                    .strip_prefix('>')
                    .map(|body| trimmed.len() - body.strip_prefix(' ').unwrap_or(body).len())
            })
            .unwrap_or(0);
        if prefix > 0 {
            start = start.max(line_start + indent + prefix).min(end);
            if start == end {
                let caret = text[..start].chars().count();
                return ((caret, caret), None);
            }
        }
    }
    let start_char = text[..start].chars().count();
    let end_char = text[..end].chars().count();
    let selected = &text[start..end];

    if matches!(kind, Table | Separator) {
        let at = line_end(
            text,
            if selected.ends_with('\n') {
                end - 1
            } else {
                end
            },
        )
        .max(start);
        let before = if at == 0 { "" } else { "\n\n" };
        let block = if kind == Table {
            "|   |   |\n| --- | --- |\n|   |   |"
        } else {
            "---"
        };
        let after = if text[at..].starts_with(['\r', '\n']) {
            "\n"
        } else {
            "\n\n"
        };
        let block_start = text[..at].chars().count() + before.len();
        text.insert_str(at, &format!("{before}{block}{after}"));
        let caret = if kind == Table {
            block_start
        } else {
            block_start + block.len() + after.len()
        };
        return ((caret, caret), (kind == Table).then_some(block_start));
    }

    if matches!(
        kind,
        Heading(_) | Bullet | Numbered | Todo | CompletedTodo | Quote | Callout(_)
    ) {
        let first = text[..start].rfind('\n').map_or(0, |byte| byte + 1);
        let last = line_end(
            text,
            if selected.ends_with('\n') {
                end - 1
            } else {
                end
            },
        )
        .max(first);
        let begin_char = text[..first].chars().count();
        let mut replacement = String::new();
        let mut caret = start_char;
        let callout_header = if let Callout(callout) = kind {
            Some(format!("> [!{}]", callout.title().to_ascii_uppercase()))
        } else {
            None
        };
        for (index, line) in text[first..last].split('\n').enumerate() {
            if index > 0 {
                replacement.push('\n');
            }
            let trimmed = line.trim_start_matches([' ', '\t']);
            let indent = line.len() - trimmed.len();
            let quote = trimmed
                .strip_prefix('>')
                .map(|body| body.strip_prefix(' ').unwrap_or(body));
            if let Some(header) = callout_header.as_deref().filter(|_| index == 0) {
                if let Some((_, title)) = quote.and_then(markdown::callout_header) {
                    replacement.push_str(header);
                    if !title.is_empty() {
                        replacement.push(' ');
                        replacement.push_str(title);
                    }
                    caret = begin_char + replacement.chars().count();
                    continue;
                }
                replacement.push_str(header);
                replacement.push('\n');
            }
            let heading = crate::fold::heading_level(line).map_or(0, |level| level + 1);
            let list = crate::markdown::list_marker_len(trimmed).map_or(0, |(len, _)| len);
            let (prefix, remove) = match kind {
                Heading(level) => (
                    if level == 0 {
                        String::new()
                    } else {
                        format!("{} ", "#".repeat(level))
                    },
                    if level == 0 {
                        heading
                    } else {
                        heading.max(list)
                    },
                ),
                Bullet => ("- ".into(), heading.max(list)),
                Numbered => (format!("{}. ", index + 1), heading.max(list)),
                Todo => ("- [ ] ".into(), heading.max(list)),
                CompletedTodo => ("- [x] ".into(), heading.max(list)),
                Quote | Callout(_) => (
                    "> ".into(),
                    quote.map_or(0, |body| trimmed.len() - body.len()),
                ),
                _ => unreachable!(),
            };
            if index == 0 {
                caret = begin_char
                    + replacement.chars().count()
                    + indent
                    + prefix.len()
                    + start_char.saturating_sub(begin_char + indent + remove);
            }
            replacement.push_str(&line[..indent]);
            replacement.push_str(&prefix);
            replacement.push_str(&trimmed[remove..]);
        }
        let finish = begin_char + replacement.chars().count();
        text.replace_range(first..last, &replacement);
        return (
            if start == end {
                (caret, caret)
            } else {
                (begin_char, finish)
            },
            None,
        );
    }

    if matches!(kind, Clear | Highlight) {
        if let Some((opening, closing)) = highlight_at(text, start..end) {
            let shift = |at: usize| {
                text[..at].chars().count()
                    - at.saturating_sub(opening.start).min(opening.len())
                    - at.saturating_sub(closing).min(2)
            };
            let selection = (shift(start), shift(end));
            text.replace_range(closing..closing + 2, "");
            text.replace_range(opening, "");
            if kind == Highlight {
                return (selection, None);
            }
            return edit(text, selection, Clear);
        }
    }

    if kind == Clear {
        let plain = markdown::strip_markdown_markers(selected);
        let finish = start_char + plain.chars().count();
        text.replace_range(start..end, &plain);
        return ((start_char, finish), None);
    }

    if kind != CodeBlock && selected.contains('\n') {
        let mut offset = end_char;
        let before = text.chars().count();
        let lines: Vec<_> = selected
            .split('\n')
            .map(|line| (line.chars().count(), usize::from(line.ends_with('\r'))))
            .collect();
        for (length, cr) in lines.into_iter().rev() {
            if length > cr {
                edit(text, (offset - length, offset - cr), kind);
            }
            offset = offset.saturating_sub(length + 1);
        }
        return (
            (start_char, text.chars().count() - (before - end_char)),
            None,
        );
    }

    let (prefix, suffix) = match kind {
        Bold => ("**", "**"),
        Italic => ("*", "*"),
        Underline => ("~", "~"),
        Strike => ("~~", "~~"),
        Code => ("`", "`"),
        CodeBlock => ("\n\n```\n", "\n```\n\n"),
        Link => ("[", "](https://)"),
        Highlight | HighlightColor(_) => {
            let color = match kind {
                HighlightColor(color) => color,
                _ => markdown::HighlightColor::Default,
            };
            if let Some((range, close)) = highlight_at(text, start..end) {
                let old_end = range.end;
                let replacement = color.opening();
                let shift = |at: usize| {
                    if at < range.start {
                        text[..at].chars().count()
                    } else {
                        text[..range.start].chars().count()
                            + replacement.len()
                            + text[old_end..at.max(old_end)].chars().count()
                    }
                };
                let result = (shift(start), shift(end));
                text.replace_range(close..close + 2, "==");
                text.replace_range(range, replacement);
                return (result, None);
            }
            (color.opening(), "==")
        }
        _ => unreachable!(),
    };

    if kind != Link
        && kind != CodeBlock
        && start != end
        && text[..start].ends_with(prefix)
        && text[end..].starts_with(suffix)
        && !matches!(kind, Highlight | HighlightColor(_))
        && (kind != Italic || !text[..start].ends_with("**"))
    {
        let replacement = selected.to_owned();
        text.replace_range(start - prefix.len()..end + suffix.len(), &replacement);
        return ((start_char - prefix.len(), end_char - prefix.len()), None);
    }
    let replacement = format!("{prefix}{selected}{suffix}");
    text.replace_range(start..end, &replacement);
    if kind == Link {
        return ((end_char + 3, end_char + 11), None);
    }
    ((start_char + prefix.len(), end_char + prefix.len()), None)
}

fn highlight_at(text: &str, selection: Range<usize>) -> Option<(Range<usize>, usize)> {
    let line_start = text[..selection.start].rfind('\n').map_or(0, |pos| pos + 1);
    let line = &text[line_start..line_end(text, selection.start).max(selection.start)];
    let mut at = line_start;
    let mut opening: Option<(usize, &str)> = None;
    for token in markdown::parse_inline(line, true) {
        if token.style.marker {
            if let Some((start, marker)) = opening {
                if token.style.highlight.is_none()
                    && token
                        .text
                        .starts_with(if marker == "::" { "::" } else { "==" })
                {
                    if selection.start >= start && selection.start <= at && selection.end <= at + 2
                    {
                        return Some((start..start + marker.len(), at));
                    }
                    opening = None;
                }
            } else if let Some(color) = token.style.highlight {
                let marker = if token.text.starts_with("::") {
                    "::"
                } else {
                    color.opening()
                };
                if token.text.starts_with(marker) {
                    opening = Some((at, marker));
                }
            }
        }
        at += token.text.len();
    }
    None
}

fn item(ui: &mut Ui, actions: &mut Vec<Action>, name: &str, kind: FormatKind) -> egui::Response {
    let response = ui.button(name);
    if response.clicked() {
        actions.push(Action::Format(kind));
        ui.close();
    }
    response
}

fn popup(button: &egui::Response, palette: &Palette, show: impl FnOnce(&mut Ui)) {
    egui::Popup::menu(button)
        .align(RectAlign::TOP_START)
        .gap(8.0)
        .show(|ui| {
            theme::menu_contents(ui, palette);
            show(ui);
        });
}

fn button(ui: &mut Ui, text: RichText, label: &str, width: f32) -> egui::Response {
    let response = ui.add_sized([width, 32.0], egui::Button::new(text));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    response.on_hover_text(label)
}

fn headings(ui: &mut Ui, actions: &mut Vec<Action>) {
    item(ui, actions, "Body Text", FormatKind::Heading(0));
    ui.separator();
    for level in 1..=6 {
        item(
            ui,
            actions,
            &format!("Heading {level}"),
            FormatKind::Heading(level),
        );
    }
}

fn blocks(ui: &mut Ui, p: &Palette, actions: &mut Vec<Action>) {
    use FormatKind::*;

    for (name, kind, icon) in [
        ("Bullet List", Bullet, Icon::List),
        ("Numbered List", Numbered, Icon::NumberedList),
    ] {
        let id = ui.id().with(name);
        let row = egui::Button::new((egui::Atom::custom(id, Vec2::splat(18.0)), name))
            .gap(8.0)
            .atom_ui(ui);
        if let Some(rect) = row.rect(id) {
            icons::paint(ui.painter(), rect, icon, p.text);
        }
        if row.response.clicked() {
            actions.push(Action::Format(kind));
            ui.close();
        }
    }
    item(ui, actions, "Block Quote", Quote);
    ui.menu_button("To-Do", |ui| {
        theme::menu_contents(ui, p);
        item(ui, actions, "Unchecked", Todo);
        item(ui, actions, "Checked", CompletedTodo);
    });
    ui.menu_button("Callout", |ui| {
        theme::menu_contents(ui, p);
        for kind in [
            CalloutKind::Note,
            CalloutKind::Tip,
            CalloutKind::Important,
            CalloutKind::Warning,
            CalloutKind::Caution,
        ] {
            item(ui, actions, kind.title(), Callout(kind));
        }
    });
    ui.separator();
    item(ui, actions, "Separator", Separator);
}

pub fn active_highlight(text: &str, selection: (usize, usize)) -> Option<HighlightColor> {
    let a = byte_at(text, selection.0.min(selection.1));
    let b = byte_at(text, selection.0.max(selection.1));
    let (marker, _) = highlight_at(text, a..b)?;
    HighlightColor::ALL
        .into_iter()
        .find(|color| text[marker.clone()] == *color.opening())
        .or(Some(HighlightColor::Default))
}

fn colors(ui: &mut Ui, p: &Palette, current: Option<HighlightColor>, actions: &mut Vec<Action>) {
    for color in HighlightColor::ALL {
        let swatch = color
            .rgb(p.dark)
            .map_or(p.highlight, |[r, g, b]| egui::Color32::from_rgb(r, g, b));
        let label = RichText::new(color.label())
            .background_color(swatch)
            .color(theme::readable_text(swatch));
        if ui.selectable_label(current == Some(color), label).clicked() {
            actions.push(Action::Format(FormatKind::HighlightColor(color)));
            ui.close();
        }
    }
}

fn more(ui: &mut Ui, actions: &mut Vec<Action>) {
    use FormatKind::*;

    item(ui, actions, "Underline", Underline);
    item(ui, actions, "Strikethrough", Strike);
    item(ui, actions, "Inline Code", Code);
    item(ui, actions, "Code Block", CodeBlock);
    ui.separator();
    item(ui, actions, "Clear Formatting", Clear);
}

pub fn toggle(ui: &mut Ui, p: &Palette, visible: &mut bool) {
    let response = ui.add_sized(
        [44.0, 32.0],
        egui::Button::new(())
            .selected(*visible)
            .frame_when_inactive(*visible)
            .corner_radius(6),
    );
    let icon = egui::Rect::from_center_size(response.rect.center(), Vec2::new(32.0, 20.0));
    icons::paint(ui.painter(), icon, Icon::Formatting, p.text_secondary);
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Checkbox,
            true,
            *visible,
            "Formatting toolbar",
        )
    });
    if response
        .on_hover_text(if *visible {
            "Hide formatting toolbar"
        } else {
            "Show formatting toolbar"
        })
        .clicked()
    {
        *visible = !*visible;
        if !*visible {
            egui::Popup::close_all(ui.ctx());
        }
    }
}

pub fn toolbar(
    ui: &mut Ui,
    p: &Palette,
    current: Option<HighlightColor>,
    actions: &mut Vec<Action>,
) {
    use FormatKind::*;

    egui::Panel::bottom("format-toolbar")
        .exact_size(54.0)
        .frame(
            Frame::new()
                .fill(p.bg)
                .inner_margin(egui::Margin::symmetric(8, 5)),
        )
        .show_inside(ui, |ui| {
            let full_width = if cfg!(feature = "excalidraw") { 426.0 } else { 398.0 };
            let full = ui.available_width() >= full_width + 6.0;
            let width = if full { full_width } else { 82.0 };
            ui.horizontal(|ui| {
                ui.add_space(((ui.available_width() - width) / 2.0).max(0.0));
                Frame::new()
                    .fill(p.toolbar_bg)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(10)
                    .inner_margin(egui::Margin::symmetric(7, 4))
                    .show(ui, |ui| {
                        ui.horizontal_centered(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(5.0, 0.0);
                            // Keep the frame geometry while changing only its colors on hover.
                            let widgets = &mut ui.visuals_mut().widgets;
                            widgets.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
                            widgets.inactive.bg_stroke.color = egui::Color32::TRANSPARENT;
                            widgets.hovered.weak_bg_fill = p.selection;
                            widgets.hovered.expansion = 0.0;
                            widgets.active.expansion = 0.0;
                            if !full {
                                let format = button(
                                    ui,
                                    RichText::new("Format").size(13.0),
                                    "Formatting",
                                    66.0,
                                );
                                popup(&format, p, |ui| {
                                    ui.menu_button("Headings", |ui| {
                                        theme::menu_contents(ui, p);
                                        headings(ui, actions);
                                    });
                                    ui.menu_button("Lists and Blocks", |ui| {
                                        theme::menu_contents(ui, p);
                                        blocks(ui, p, actions);
                                    });
                                    item(ui, actions, "Bold", Bold);
                                    item(ui, actions, "Italic", Italic);
                                    ui.menu_button("Highlight", |ui| {
                                        theme::menu_contents(ui, p);
                                        colors(ui, p, current, actions);
                                    });
                                    ui.separator();
                                    item(ui, actions, "Insert Link", Link);
                                    item(ui, actions, "Insert Table", Table);
                                    if ui.button("Add Image or Files").clicked() {
                                        actions.push(Action::AttachFile);
                                        ui.close();
                                    }
                                    #[cfg(feature = "excalidraw")]
                                    if ui.button("New drawing").clicked() {
                                        actions.push(Action::InsertDrawing);
                                        ui.close();
                                    }
                                    ui.separator();
                                    more(ui, actions);
                                });
                                return;
                            }
                            let heading = button(
                                ui,
                                RichText::new("H").font(crate::editor::font("System", true, 16.0)),
                                "Headings and body text",
                                30.0,
                            );
                            popup(&heading, p, |ui| headings(ui, actions));
                            if icons::icon_button(ui, Icon::Todo, p.text, 19.0, "Make To-Do")
                                .clicked()
                            {
                                actions.push(Action::Format(Todo));
                            }
                            let list = icons::icon_button(
                                ui,
                                Icon::List,
                                p.text,
                                19.0,
                                "Lists and blocks",
                            );
                            popup(&list, p, |ui| blocks(ui, p, actions));
                            ui.separator();
                            if button(
                                ui,
                                RichText::new("B").font(crate::editor::font("System", true, 16.0)),
                                "Bold",
                                30.0,
                            )
                            .clicked()
                            {
                                actions.push(Action::Format(Bold));
                            }
                            if icons::icon_button(ui, Icon::Italic, p.text, 19.0, "Italic")
                                .clicked()
                            {
                                actions.push(Action::Format(Italic));
                            }
                            let highlighter = icons::icon_button(
                                ui,
                                Icon::Highlight,
                                p.text,
                                19.0,
                                "Highlight color",
                            );
                            popup(&highlighter, p, |ui| colors(ui, p, current, actions));
                            ui.separator();
                            for (icon, label, action) in [
                                (Icon::Link, "Insert Link", Action::Format(Link)),
                                (Icon::Grid, "Insert Table", Action::Format(Table)),
                                (Icon::Image, "Add Image or Files", Action::AttachFile),
                            ] {
                                if icons::icon_button(ui, icon, p.text, 19.0, label).clicked() {
                                    actions.push(action);
                                }
                            }
                            #[cfg(feature = "excalidraw")]
                            if icons::icon_button(ui, Icon::Drawing, p.text, 19.0, "New drawing").clicked() {
                                actions.push(Action::InsertDrawing);
                            }
                            let extra =
                                icons::icon_button(ui, Icon::More, p.text, 19.0, "More formatting");
                            popup(&extra, p, |ui| more(ui, actions));
                        })
                    });
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_menu_icons_have_space_before_their_labels() {
        for theme_name in ["Moss", "Moss Dark"] {
            let ctx = egui::Context::default();
            let palette = theme::by_name(theme_name);
            crate::app::install_fonts(&ctx);
            theme::apply_context(&ctx, &palette, 16.0);
            let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                theme::menu_contents(ui, &palette);
                blocks(ui, &palette, &mut Vec::new());
            });
            for label in ["Bullet List", "Numbered List"] {
                let text = output.shapes.iter().find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(text.galley.rect.translate(text.pos.to_vec2()))
                    }
                    _ => None,
                }).expect("list menu label");
                let strokes = output.shapes.iter().filter_map(|shape| match &shape.shape {
                    egui::Shape::LineSegment { points, stroke } if stroke.color == palette.text
                        && text.y_range().contains(points[0].y) && points[0].y == points[1].y => {
                        Some(points[1].x + stroke.width / 2.0)
                    }
                    _ => None,
                });
                let icon_right = strokes.reduce(f32::max).expect("list menu icon strokes");
                assert!(icon_right + 4.0 < text.left(), "{theme_name}: {label}");
            }
        }
    }

    #[test]
    fn toolbar_geometry_stays_fixed_when_text_buttons_are_hovered() {
        for name in ["Moss", "Moss Dark"] {
            let palette = theme::by_name(name);
            for (width, labels) in [(640.0, &["H", "B"][..]), (360.0, &["Format"][..])] {
                let ctx = egui::Context::default();
                crate::app::install_fonts(&ctx);
                theme::apply_context(&ctx, &palette, 16.0);
                let render = |events| ctx.run(egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(width, 420.0))),
                    events, ..Default::default()
                }, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        toolbar(ui, &palette, None, &mut Vec::new());
                    });
                });
                let geometry = |output: &egui::FullOutput| {
                    let frame = output.shapes.iter().find_map(|shape| match &shape.shape {
                        egui::Shape::Rect(rect) if rect.fill == palette.toolbar_bg && rect.stroke.color == palette.border => Some(rect.rect),
                        _ => None,
                    }).expect("toolbar frame");
                    let text: Vec<_> = labels.iter().map(|label| {
                        output.shapes.iter().find_map(|shape| match &shape.shape {
                            egui::Shape::Text(text) if text.galley.text() == *label =>
                                Some(egui::Rect::from_min_size(text.pos, text.galley.size())),
                            _ => None,
                        }).expect("toolbar label")
                    }).collect();
                    (frame, text)
                };
                render(vec![]);
                let before = geometry(&render(vec![]));
                for rect in &before.1 {
                    render(vec![egui::Event::PointerMoved(rect.center())]);
                    let hovered = render(vec![]);
                    assert!(hovered.shapes.iter().any(|shape| matches!(&shape.shape,
                        egui::Shape::Rect(button) if button.fill == palette.selection
                            && button.rect.contains(rect.center()))));
                    assert_eq!(geometry(&hovered), before, "{name}, width {width}");
                }
            }
        }
    }

    #[test]
    fn converts_indented_items_and_formats_a_multiline_selection() {
        let mut text = "  * Caffè\n  + Tè".to_owned();
        let selection = (0, text.chars().count());
        let (selection, _) = edit(&mut text, selection, FormatKind::CompletedTodo);
        assert_eq!(text, "  - [x] Caffè\n  - [x] Tè");
        edit(&mut text, selection, FormatKind::Numbered);
        assert_eq!(text, "  1. Caffè\n  2. Tè");
        let (selection, _) = edit(&mut text, (5, 18), FormatKind::Bold);
        assert_eq!(text, "  1. **Caffè**\n  2. **Tè**");
        assert_eq!(selection, (5, 26));
    }

    #[test]
    fn recolors_existing_highlights_and_exports_the_color() {
        let mut text = "Caffè ::std:: more".to_owned();
        let (selection, _) = edit(
            &mut text,
            (8, 11),
            FormatKind::HighlightColor(HighlightColor::Green),
        );
        assert_eq!(text, "Caffè =={green}std== more");
        assert_eq!(
            active_highlight(&text, selection),
            Some(HighlightColor::Green)
        );
        let (selection, _) = edit(
            &mut text,
            selection,
            FormatKind::HighlightColor(HighlightColor::Blue),
        );
        assert_eq!(
            active_highlight(&text, selection),
            Some(HighlightColor::Blue)
        );
        let note =
            crate::model::Note::from_seed("format-test", &format!("# Colors\n\n{text}"), 0, 0);
        let html = crate::export::note_html(&note, None);
        assert!(html.contains("background-color:#c6deff"));
        assert!(!html.contains("{blue}"));
        edit(
            &mut text,
            selection,
            FormatKind::HighlightColor(HighlightColor::Default),
        );
        assert_eq!(text, "Caffè ==std== more");
        edit(&mut text, (10, 10), FormatKind::Highlight);
        assert_eq!(text, "Caffè std more");
    }

    #[test]
    fn inserts_callouts_and_a_blank_table_without_replacing_prose() {
        let mut text = "Note here\nKeep this".to_owned();
        let (selection, _) = edit(&mut text, (0, 9), FormatKind::Callout(CalloutKind::Tip));
        assert_eq!(text, "> [!TIP]\n> Note here\nKeep this");
        edit(
            &mut text,
            selection,
            FormatKind::Callout(CalloutKind::Warning),
        );
        assert_eq!(text, "> [!WARNING]\n> Note here\nKeep this");
        let (cursor, table) = edit(&mut text, (29, 29), FormatKind::Table);
        let table = table.unwrap();
        assert_eq!(cursor, (table, table));
        assert!(text.contains("Keep this\n\n|"));
        let lines: Vec<_> = text[byte_at(&text, table)..].lines().collect();
        let (rows, alignment) = markdown::table_rows(&lines, 0).unwrap();
        assert_eq!(rows, vec![vec![String::new(); 2]; 2]);
        assert_eq!(alignment.len(), 2);
    }
}
