use base64::Engine;
use std::collections::HashMap;

use eframe::egui::{self, Color32, Vec2};

#[path = "markdown_graphic.rs"]
mod markdown_graphic;
pub(crate) use markdown_graphic::svg_fonts;
pub use markdown_graphic::Graphic;

impl Graphic {
    pub fn alt(self) -> &'static str {
        match self {
            Self::InlineMath | Self::Math => "Mathematical formula",
            Self::Mermaid => "Mermaid diagram",
        }
    }

    pub fn data_uri(self, source: &str) -> Option<String> {
        let rendered = render(self, source, Color32::BLACK, 16)?;
        let rgba: Vec<_> = rendered
            .pixels
            .iter()
            .flat_map(|pixel| pixel.to_srgba_unmultiplied())
            .collect();
        let mut png = std::io::Cursor::new(Vec::new());
        image::write_buffer_with_format(
            &mut png,
            &rgba,
            rendered.size[0] as u32,
            rendered.size[1] as u32,
            image::ColorType::Rgba8,
            image::ImageFormat::Png,
        )
        .ok()?;
        Some(format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(png.into_inner())
        ))
    }

    pub fn texture(
        self,
        ctx: &egui::Context,
        source: &str,
        color: Color32,
        size: f32,
    ) -> Option<(egui::TextureHandle, Option<f32>)> {
        type Cache = HashMap<egui::Id, Option<(egui::TextureHandle, Option<f32>)>>;
        let id = egui::Id::new("markdown-graphics");
        let size = size.round().max(1.0) as u32;
        let key = id.with((self, source, color, size));
        if let Some(result) =
            ctx.data_mut(|data| data.get_temp_mut_or_default::<Cache>(id).get(&key).cloned())
        {
            return result;
        }
        let result = self.render_with_baseline(source, [color.r(), color.g(), color.b()], size)
            .map(|(pixmap, baseline)| {
                let texture = ctx.load_texture(self.alt(), color_image(&pixmap), egui::TextureOptions::LINEAR);
                (texture, baseline)
            });
        ctx.data_mut(|data| {
            let cache = data.get_temp_mut_or_default::<Cache>(id);
            if cache.len() >= 64 {
                cache.clear();
            }
            cache.insert(key, result.clone());
        });
        result
    }
}

pub fn fit(size: Vec2, width: f32, height: f32) -> Vec2 {
    size * (width / size.x).min(height / size.y).min(1.0)
}

fn render(kind: Graphic, source: &str, color: Color32, size: u32) -> Option<egui::ColorImage> {
    let pixmap = kind.render(source, [color.r(), color.g(), color.b()], size)?;
    Some(color_image(&pixmap))
}

fn color_image(pixmap: &resvg::tiny_skia::Pixmap) -> egui::ColorImage {
    egui::ColorImage::from_rgba_premultiplied(
        [pixmap.width() as usize, pixmap.height() as usize],
        pixmap.data(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rasterizes_math_and_mermaid_offline() {
        for (kind, source) in [
            (Graphic::Math, r"\frac{1}{2}"),
            (Graphic::Mermaid, "flowchart LR\n  A --> B"),
        ] {
            let image = render(kind, source, Color32::BLACK, 16).unwrap();
            assert!(image.size[0] > 4 && image.size[1] > 4);
            assert!(image.pixels.iter().any(|pixel| pixel.a() > 0));
        }
    }
}
