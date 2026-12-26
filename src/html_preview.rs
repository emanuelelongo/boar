use std::sync::mpsc;

use anyrender::ImageRenderer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{
    local_name, node::ImageData, ns, CopyStyleGetters, DocumentConfig, NodeId, QualName,
};
use blitz_html::HtmlDocument;
use blitz_traits::shell::{ColorScheme, Viewport};
use eframe::egui;
use resvg::usvg;
use style_traits::ToCss;
use url::Url;

#[derive(Clone, PartialEq)]
struct Layout {
    note_id: String,
    modified: chrono::DateTime<chrono::Utc>,
    width: u32,
    height: u32,
    scale: f32,
    dark: bool,
}

struct Page<Image> {
    images: Vec<Image>,
    links: Vec<LinkRegion>,
}

struct LinkRegion {
    bounds: egui::Rect,
    url: Url,
    label: String,
}

struct DocumentLink {
    id: NodeId,
    svg: Option<NodeId>,
    url: Url,
    label: String,
}

type Rendered = Result<Page<egui::ColorImage>, String>;

#[derive(Default)]
pub struct HtmlPreview {
    pending: Option<(Layout, mpsc::Receiver<Rendered>)>,
    rendered: Option<(Layout, Result<Page<egui::TextureHandle>, String>)>,
}

impl HtmlPreview {
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        note: &crate::model::Note,
        height: f32,
        dark: bool,
    ) -> Option<Url> {
        let width = ui.available_width().max(1.0);
        let scale = ui
            .ctx()
            .pixels_per_point()
            .clamp(0.5, 3.0)
            .min(4096.0 / width);
        let layout = Layout {
            note_id: note.id.clone(),
            modified: note.modified,
            width: (width * scale).round().clamp(1.0, 4096.0) as u32,
            height: (height * scale).round().clamp(1.0, 4096.0) as u32,
            scale,
            dark,
        };

        if let Some((key, receiver)) = &self.pending {
            let result = match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("The HTML renderer stopped.".into()))
                }
                Err(mpsc::TryRecvError::Empty) => None,
            };
            if let Some(result) = result {
                if *key == layout {
                    let textures = result.map(|page| Page {
                        images: page
                            .images
                            .into_iter()
                            .map(|image| {
                                ui.ctx().load_texture(
                                    "html-note",
                                    image,
                                    egui::TextureOptions::LINEAR,
                                )
                            })
                            .collect(),
                        links: page.links,
                    });
                    self.rendered = Some((key.clone(), textures));
                }
                self.pending = None;
            }
        }

        if let Some((_, result)) = self.rendered.as_ref().filter(|(key, _)| *key == layout) {
            match result {
                Ok(page) => {
                    let spacing = ui.spacing().item_spacing.y;
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let mut origin = None;
                    for image in &page.images {
                        let size =
                            egui::vec2(width, image.size_vec2().y * width / image.size_vec2().x);
                        let mut widget =
                            egui::Image::new((image.id(), size)).bg_fill(egui::Color32::WHITE);
                        if origin.is_none() {
                            widget = widget.alt_text(note.title());
                        }
                        let response = ui.add(widget);
                        origin.get_or_insert(response.rect.min);
                    }
                    ui.spacing_mut().item_spacing.y = spacing;
                    if let Some(origin) = origin {
                        return activate_link(
                            ui,
                            &layout.note_id,
                            &page.links,
                            origin,
                            width * scale / layout.width as f32,
                        );
                    }
                }
                Err(error) => {
                    ui.label(error);
                }
            }
        } else {
            if self.pending.is_none() {
                self.rendered = None;
                let source = note.body.clone();
                let (send, receive) = mpsc::channel();
                self.pending = Some((layout.clone(), receive));
                let ctx = ui.ctx().clone();
                std::thread::spawn(move || {
                    let _ = send.send(render(&source, &layout));
                    ctx.request_repaint();
                });
            }
            ui.spinner();
        }
        None
    }
}

fn activate_link(
    ui: &mut egui::Ui,
    note_id: &str,
    links: &[LinkRegion],
    origin: egui::Pos2,
    scale: f32,
) -> Option<Url> {
    let mut activated = None;
    for (index, link) in links.iter().enumerate() {
        let bounds = egui::Rect::from_min_max(
            origin + link.bounds.min.to_vec2() * scale,
            origin + link.bounds.max.to_vec2() * scale,
        );
        let response = ui
            .interact(
                bounds,
                ui.id().with(("html-link", note_id, index)),
                egui::Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(link.url.as_str());
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Link, true, &link.label));
        if response.has_focus() {
            ui.painter().rect_stroke(
                bounds,
                1,
                egui::Stroke::new(1.0, ui.visuals().hyperlink_color),
                egui::StrokeKind::Inside,
            );
        }
        if response.clicked() {
            activated = Some(link.url.clone());
        }
    }
    activated
}

fn render(source: &str, layout: &Layout) -> Rendered {
    let scheme = if layout.dark {
        ColorScheme::Dark
    } else {
        ColorScheme::Light
    };
    let viewport = Viewport::new(layout.width, layout.height, layout.scale, scheme);
    // The default resource provider performs no external requests.
    let mut document = HtmlDocument::from_html(
        source,
        DocumentConfig {
            viewport: Some(viewport),
            ..Default::default()
        },
    );
    let links = prepare_links(&mut document);
    document.resolve(0.0);
    apply_inline_svg_styles(&mut document);
    let links = links
        .into_iter()
        .flat_map(|link| link.regions(&document))
        .collect();
    let Some(root) = document.try_root_element() else {
        return Err("The HTML document is empty.".into());
    };
    let height =
        ((root.final_layout().size.height * layout.scale).ceil() as u32).max(layout.height);
    if height > u16::MAX as u32 || u64::from(height) * u64::from(layout.width) > 24_000_000 {
        return Err("This HTML page is too large to display. Use Text view to read it.".into());
    }
    let mut renderer = VelloCpuImageRenderer::new(layout.width, height);
    let mut rgba = Vec::new();
    renderer.render_to_vec(
        |scene| {
            blitz_paint::paint_scene(
                scene,
                &mut document,
                f64::from(layout.scale),
                layout.width,
                height,
                0,
                0,
            );
        },
        &mut rgba,
    );
    let width = layout.width as usize;
    let images = rgba
        .chunks(width * 4 * 2048)
        .map(|pixels| {
            egui::ColorImage::from_rgba_premultiplied([width, pixels.len() / (width * 4)], pixels)
        })
        .collect();
    Ok(Page { images, links })
}

fn supported_url(href: &str) -> Option<Url> {
    let url = Url::parse(href).ok()?;
    match url.scheme() {
        "http" | "https" => Some(url),
        "boar" if crate::note_link::NoteLink::parse(href).is_some() => Some(url),
        _ if crate::markdown::is_vscode_file_url(&url) => Some(url),
        _ => None,
    }
}

fn prepare_links(document: &mut HtmlDocument) -> Vec<DocumentLink> {
    let links: Vec<_> = document
        .query_selector_all("a")
        .unwrap_or_default()
        .into_iter()
        .filter_map(|id| {
            let node = document.get_node(id)?;
            let url = supported_url(node.attr(local_name!("href"))?)?;
            let svg = std::iter::successors(node.parent_node(), |parent| parent.parent_node())
                .filter(|parent| parent.data.is_element_with_tag_name(&local_name!("svg")))
                .last()
                .map(|parent| parent.id);
            let label = node
                .attr(local_name!("aria-label"))
                .map(str::to_owned)
                .unwrap_or_else(|| node.text_content());
            let label = if label.trim().is_empty() {
                url.as_str().to_owned()
            } else {
                label
            };
            Some(DocumentLink {
                id,
                svg,
                url,
                label,
            })
        })
        .collect();

    // usvg keeps each SVG anchor as a group when it has an ID, so the painted
    // group provides the clickable area even when it contains text or several shapes.
    for link in links.iter().filter(|link| link.svg.is_some()) {
        if document
            .get_node(link.id)
            .and_then(|node| node.attr(local_name!("id")))
            .is_none_or(str::is_empty)
        {
            let mut id = format!("boarnote-html-link-{}", link.id);
            while document.get_element_by_id(&id).is_some() {
                id.push('-');
            }
            document.mutate().set_attribute(
                link.id,
                QualName::new(None, ns!(), local_name!("id")),
                &id,
            );
        }
    }
    links
}

impl DocumentLink {
    fn regions(self, document: &HtmlDocument) -> Vec<LinkRegion> {
        let Some(node) = document.get_node(self.id) else {
            return Vec::new();
        };
        if node.primary_styles().is_some_and(|style| {
            style.clone_visibility().to_css_string() != "visible"
                || style.clone_pointer_events().to_css_string() == "none"
        }) {
            return Vec::new();
        }
        let rectangles: Vec<_> = if let Some(svg_id) = self.svg {
            self.svg_bounds(document, svg_id).into_iter().collect()
        } else {
            document
                .node_client_rects(self.id)
                .into_iter()
                .map(|rect| {
                    egui::Rect::from_min_size(
                        egui::pos2(rect.x as f32, rect.y as f32),
                        egui::vec2(rect.width as f32, rect.height as f32),
                    )
                })
                .collect()
        };
        rectangles
            .into_iter()
            .filter(|rect| rect.is_positive())
            .map(|bounds| LinkRegion {
                bounds,
                url: self.url.clone(),
                label: self.label.clone(),
            })
            .collect()
    }

    fn svg_bounds(&self, document: &HtmlDocument, svg_id: NodeId) -> Option<egui::Rect> {
        let id = document.get_node(self.id)?.attr(local_name!("id"))?;
        let root = document.get_node(svg_id)?;
        let frame = document.get_client_bounding_rect(svg_id)?;
        let Some(ImageData::Svg(svg)) = root.element_data()?.image_data() else {
            return None;
        };
        let layout = root.final_layout();
        let top_left = egui::pos2(
            frame.x as f32 + layout.border.left + layout.padding.left,
            frame.y as f32 + layout.border.top + layout.padding.top,
        );
        let width = frame.width as f32
            - layout.border.left
            - layout.border.right
            - layout.padding.left
            - layout.padding.right;
        let height = frame.height as f32
            - layout.border.top
            - layout.border.bottom
            - layout.padding.top
            - layout.padding.bottom;
        if width <= 0.0 || height <= 0.0 {
            return None;
        }
        // shortcut: the group rectangle is the hit target; use shape hit testing if links overlap.
        let bounds = svg
            .tree
            .node_by_id(id)?
            .abs_bounding_box()?
            .transform(svg.viewport_transform(width, height))?;
        let bounds = egui::Rect::from_min_size(
            top_left + egui::vec2(bounds.x(), bounds.y()),
            egui::vec2(bounds.width(), bounds.height()),
        );
        Some(bounds.intersect(egui::Rect::from_min_size(
            top_left,
            egui::vec2(width, height),
        )))
    }
}

fn apply_inline_svg_styles(document: &mut HtmlDocument) {
    let diagrams = document
        .query_selector_all("svg:not(svg svg)")
        .unwrap_or_default();
    if diagrams.is_empty() {
        return;
    }
    let stylesheet = document
        .query_selector_all("style:not(svg style)")
        .unwrap_or_default()
        .into_iter()
        .filter_map(|id| document.get_node(id))
        .filter(|node| {
            let medium = node.attr(local_name!("media")).unwrap_or("").trim();
            medium.is_empty()
                || medium.eq_ignore_ascii_case("all")
                || medium.eq_ignore_ascii_case("screen")
        })
        .map(|node| node.text_content())
        .collect::<Vec<_>>()
        .join("\n");

    // Blitz paints inline SVGs as standalone images. Pass page styles to usvg
    // without adding them a second time to the HTML document's cascade.
    let fonts = crate::rich_content::svg_fonts();
    for id in diagrams {
        let tree = {
            let Some(node) = document.get_node(id) else {
                continue;
            };
            let Some(style) = node.primary_styles() else {
                continue;
            };
            let family = style.get_font().font_family.to_css_string();
            let color = style.clone_color().to_css_string();
            let css = format!("svg {{ font-family: {family}; color: {color}; }}\n{stylesheet}");
            let options = usvg::Options {
                fontdb: fonts.clone(),
                font_size: style.slow_clone_font_size().used_size().px(),
                style_sheet: Some(css),
                image_href_resolver: usvg::ImageHrefResolver {
                    resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
                    resolve_string: Box::new(|_, _| None),
                },
                ..Default::default()
            };
            usvg::Tree::from_str(&node.svg_source(), &options)
        };
        if let Some(ImageData::Svg(image)) = document
            .get_node_mut(id)
            .and_then(|node| node.element_data_mut())
            .and_then(|element| element.image_data_mut())
        {
            if let Ok(tree) = tree {
                image.tree = std::sync::Arc::new(tree);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vscode_file_links_use_painted_svg_bounds() {
        let layout = Layout {
            note_id: String::new(),
            modified: chrono::Utc::now(),
            width: 720,
            height: 300,
            scale: 2.0,
            dark: false,
        };
        let page = render(
            r##"<!doctype html><style>body{margin:0}svg{display:block}</style>
                <a style="display:block;width:60px;height:24px" href="https://example.com">Web</a>
                <div style="padding-left:12px">
                    <svg width="200" height="100" viewBox="0 0 100 50">
                        <a href="vscode-insiders://file/home/ema/src/server.rs:18:4" aria-label="Open server">
                            <rect x="20" y="10" width="30" height="14" fill="#287785"/>
                        </a>
                        <a id="existing-id" href="vscode://file/home/ema/src/test.rs:34:2">
                            <text x="60" y="40">Rust</text>
                        </a>
                        <a href="vscode://vscode.git/clone?url=https://example.com">
                            <rect x="2" y="2" width="8" height="8"/>
                        </a>
                    </svg>
                </div>
                <a style="visibility:hidden" href="vscode-insiders://file/home/ema/src/hidden.rs">Hidden</a>"##,
            &layout,
        ).unwrap();
        assert_eq!(page.links.len(), 3);
        assert_eq!(page.links[0].url.as_str(), "https://example.com/");
        let editor_link = &page.links[1];
        assert_eq!(editor_link.label, "Open server");
        assert_eq!(
            editor_link.bounds,
            egui::Rect::from_min_max(egui::pos2(52.0, 44.0), egui::pos2(112.0, 72.0))
        );
        assert_eq!(
            page.links[2].url.as_str(),
            "vscode://file/home/ema/src/test.rs:34:2"
        );

        let ctx = egui::Context::default();
        let pos = egui::pos2(74.0, 80.0);
        let mut clicked = None;
        for events in [
            vec![],
            vec![egui::Event::PointerMoved(pos)],
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        ] {
            let _ = ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        clicked = activate_link(
                            ui,
                            "test-note",
                            &page.links,
                            egui::pos2(12.0, 25.0),
                            1.0,
                        );
                    });
                },
            );
        }
        assert_eq!(clicked.as_ref(), Some(&editor_link.url));
    }

    #[test]
    fn inline_svg_uses_page_styles_and_keeps_its_own_rules() {
        let layout = Layout {
            note_id: String::new(),
            modified: chrono::Utc::now(),
            width: 120,
            height: 60,
            scale: 1.0,
            dark: false,
        };
        let images = render(
            r#"<!doctype html>
            <style>
                body { margin: 0; font-family: sans-serif; }
                svg { display: block; width: 100%; height: auto; }
                .actor { fill: #e2f1f3; }
                .message { stroke: #7044a0; stroke-width: 4; }
            </style>
            <svg viewBox="0 0 120 60">
                <style>.local { fill: #287785; }</style>
                <rect class="actor" x="4" y="4" width="30" height="20"/>
                <rect class="actor local" x="60" y="4" width="30" height="20"/>
                <path class="message" d="M10 40 H100"/>
            </svg>"#,
            &layout,
        )
        .unwrap();
        let image = &images.images[0];
        let pixel = |x, y| image.pixels[y * image.width() + x];
        assert_eq!(pixel(12, 12), egui::Color32::from_rgb(226, 241, 243));
        assert_eq!(pixel(68, 12), egui::Color32::from_rgb(40, 119, 133));
        assert_eq!(pixel(45, 40), egui::Color32::from_rgb(112, 68, 160));
    }

    #[test]
    fn renders_css_and_content_below_the_viewport() {
        let layout = Layout {
            note_id: String::new(),
            modified: chrono::Utc::now(),
            width: 240,
            height: 100,
            scale: 1.0,
            dark: false,
        };
        let images = render(
            r#"<!doctype html><style>
            body { margin: 0; }
            div { width: 40px; height: 300px; background: #186450; }
        </style><div></div>"#,
            &layout,
        )
        .unwrap();
        let image = &images.images[0];
        assert!(image.height() >= 300);
        let expected = egui::Color32::from_rgb(24, 100, 80);
        assert_eq!(image.pixels[10 * image.width() + 10], expected);
        assert_eq!(image.pixels[280 * image.width() + 10], expected);
    }
}
