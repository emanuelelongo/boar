use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum Graphic {
    InlineMath,
    Math,
    Mermaid,
}

impl Graphic {
    pub fn from_language(language: &str) -> Option<Self> {
        match language {
            "math" => Some(Self::Math),
            "mermaid" => Some(Self::Mermaid),
            _ => None,
        }
    }

    fn svg(self, source: &str, [red, green, blue]: [u8; 3], font_size: u32) -> Option<(String, Option<f32>)> {
        // Keep rendering bounded while editing imported notes.
        if source.trim().is_empty() || source.len() > 8192 {
            return None;
        }
        match self {
            Self::Mermaid => {
                let mut options = mermaid_rs_renderer::RenderOptions::default();
                if u16::from(red) + u16::from(green) + u16::from(blue) > 450 {
                    options.theme = mermaid_rs_renderer::Theme::dark();
                }
                Some((mermaid_rs_renderer::render_with_options(source, options).ok()?, None))
            }
            Self::InlineMath | Self::Math => {
                static FONT: OnceLock<Option<latex_rust::MathFont>> = OnceLock::new();
                let font = FONT
                    .get_or_init(|| latex_rust::MathFont::stix_two_math().ok())
                    .as_ref()?;
                let mut options = latex_rust::SvgOptions::new();
                options.display = self == Self::Math;
                options.font_size_pt = latex_rust::Dim::from_i64(i64::from(font_size));
                options.color = latex_rust::Color::rgb(red, green, blue);
                if options.display {
                    return Some((latex_rust::latex_to_svg(source, font, &options).ok()?, None));
                }
                let math = latex_rust::parse(source).ok()?;
                let layout = latex_rust::layout(&math, font, latex_rust::MathStyle::Text).ok()?;
                let total = &layout.height + &layout.depth;
                let baseline = f32::from_bits((&layout.height / &total).to_ieee32_bits());
                Some((latex_rust::render_svg(&layout, font, &options).ok()?, Some(baseline)))
            }
        }
    }

    pub fn render(
        self,
        source: &str,
        color: [u8; 3],
        font_size: u32,
    ) -> Option<resvg::tiny_skia::Pixmap> {
        self.render_with_baseline(source, color, font_size).map(|(pixmap, _)| pixmap)
    }

    pub fn render_with_baseline(
        self,
        source: &str,
        color: [u8; 3],
        font_size: u32,
    ) -> Option<(resvg::tiny_skia::Pixmap, Option<f32>)> {
        let (svg, baseline) = self.svg(source, color, font_size)?;
        Some((rasterize(&svg)?, baseline.filter(|value| (0.0..=1.0).contains(value))))
    }
}

pub(crate) fn svg_fonts() -> std::sync::Arc<resvg::usvg::fontdb::Database> {
    use resvg::usvg::fontdb::Database;
    use std::sync::Arc;
    static FONTS: OnceLock<Arc<Database>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut fonts = Database::new();
            fonts.load_system_fonts();
            Arc::new(fonts)
        })
        .clone()
}

fn rasterize(svg: &str) -> Option<resvg::tiny_skia::Pixmap> {
    use resvg::{tiny_skia, usvg};
    let options = usvg::Options {
        fontdb: svg_fonts(),
        // Diagram input is note content. Do not resolve external images.
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(svg, &options).ok()?;
    let size = tree.size();
    let scale = (1440.0 / size.width()).min(1440.0 / size.height()).min(1.0);
    let mut pixmap = tiny_skia::Pixmap::new(
        (size.width() * scale).ceil() as u32,
        (size.height() * scale).ceil() as u32,
    )?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    Some(pixmap)
}
