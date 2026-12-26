//! Keep Unicode source and cursor positions while drawing macOS color emoji.
use eframe::egui::{self, text::LayoutJob};
#[cfg(target_os = "macos")]
use unicode_segmentation::UnicodeSegmentation;

pub fn install_fonts(_fonts: &mut egui::FontDefinitions) {
    #[cfg(target_os = "macos")]
    {
        _fonts.font_data.insert("emoji-space".into(), std::sync::Arc::new(
            egui::FontData::from_static(include_bytes!("../assets/emoji-space.ttf"))));
        _fonts.families.insert(egui::FontFamily::Name("EmojiSpace".into()), vec!["emoji-space".into()]);
    }
}

#[cfg(target_os = "macos")]
fn is_emoji(text: &str) -> bool {
    !text.contains('\u{fe0e}') && (text.contains('\u{fe0f}') || text.contains('\u{20e3}')
        || text.chars().any(|c| matches!(c as u32,
            0x1f000..=0x1faff | 0x2600..=0x27bf | 0x231a..=0x231b | 0x2328 | 0x23cf
            | 0x23e9..=0x23f3 | 0x23f8..=0x23fa | 0x2b05..=0x2b07 | 0x2b1b..=0x2b1c
            | 0x2b50 | 0x2b55)))
}

pub fn prepare(_job: &mut LayoutJob) {
    #[cfg(target_os = "macos")]
    {
        if _job.sections.iter().any(|s| s.format.font_id.family == egui::FontFamily::Name("EmojiSpace".into())) {
            return;
        }
        let ranges: Vec<_> = _job.text.grapheme_indices(true).filter(|(_, s)| is_emoji(s))
            .map(|(i,s)| i..i+s.len()).collect();
        if ranges.is_empty() { return; }
        let mut sections = Vec::new();
        for section in &_job.sections {
            let mut cursor = section.byte_range.start;
            for range in &ranges {
                let start = range.start.max(section.byte_range.start);
                let end = range.end.min(section.byte_range.end);
                if start >= end || section.format.color == egui::Color32::TRANSPARENT { continue; }
                if cursor < start {
                    let mut before = section.clone();
                    before.byte_range = cursor..start;
                    sections.push(before);
                }
                for (offset, ch) in _job.text[start..end].char_indices() {
                    let mut slot = section.clone();
                    slot.byte_range = start+offset..start+offset+ch.len_utf8();
                    let size = section.format.font_id.size;
                    slot.format.line_height = Some(section.format.line_height.unwrap_or(size*1.4));
                    slot.format.font_id = egui::FontId::new(
                        if start+offset == range.start { size*1.1 } else { 0.01 },
                        egui::FontFamily::Name("EmojiSpace".into()));
                    sections.push(slot);
                }
                cursor = end;
            }
            if cursor < section.byte_range.end {
                let mut tail = section.clone();
                tail.byte_range = cursor..section.byte_range.end;
                sections.push(tail);
            }
        }
        _job.sections = sections;
    }
}

pub fn label(ui: &mut egui::Ui, mut job: LayoutJob, color: egui::Color32) {
    job.wrap.max_width = ui.available_width();
    prepare(&mut job);
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    let (rect, _) = ui.allocate_exact_size(galley.size(), egui::Sense::hover());
    ui.painter().galley(rect.min, galley.clone(), color);
    paint(ui.painter(), &galley, rect.min);
}

pub fn paint(_painter: &egui::Painter, _galley: &egui::Galley, _origin: egui::Pos2) {
    #[cfg(target_os = "macos")]
    for section in &_galley.job.sections {
        if section.format.font_id.family != egui::FontFamily::Name("EmojiSpace".into())
            || section.format.font_id.size < 1.0 { continue; }
        let start = section.byte_range.start;
        let text = _galley.job.text[start..].graphemes(true).next().unwrap();
        let index = _galley.job.text[..start].chars().count();
        let cursor = egui::text::CCursor { index, prefer_next_row: true };
        let anchor = _galley.pos_from_cursor(cursor);
        let location = _galley.layout_from_cursor(cursor);
        let size = section.format.font_id.size;
        let baseline = _galley.rows.get(location.row).and_then(|row| {
            let slot = row.glyphs.get(location.column)?;
            let bytes = _galley.job.text.char_indices().skip(index - location.column);
            let prose = row.glyphs.iter().zip(bytes).filter_map(|(glyph, (byte, _))| {
                let index = _galley.job.sections.partition_point(|section| section.byte_range.end <= byte);
                let format = &_galley.job.sections.get(index)?.format;
                (!glyph.chr.is_whitespace() && format.font_id.size > 1.0
                    && format.color != egui::Color32::TRANSPARENT
                    && format.font_id.family != egui::FontFamily::Name("EmojiSpace".into()))
                    .then_some(glyph)
            }).min_by(|a,b| (a.pos.x-slot.pos.x).abs().total_cmp(&(b.pos.x-slot.pos.x).abs()));
            Some(row.pos.y + prose.unwrap_or(slot).pos.y)
        }).unwrap_or(anchor.max.y);
        let rect = egui::Rect::from_min_size(
            _origin + egui::vec2(anchor.min.x, baseline-size*0.9), egui::Vec2::splat(size));
        if !_painter.clip_rect().intersects(rect) { continue; }
        let pixels = (size * _painter.ctx().pixels_per_point()).round().max(1.0) as u32;
        let id = egui::Id::new(("native-emoji", text, pixels));
        let texture = _painter.ctx().data_mut(|data| data.get_temp::<egui::TextureHandle>(id));
        let texture = texture.or_else(|| {
            let image = native_image(text, pixels)?;
            let texture = _painter.ctx().load_texture(format!("emoji-{text}"), image, egui::TextureOptions::LINEAR);
            _painter.ctx().data_mut(|data| data.insert_temp(id, texture.clone()));
            Some(texture)
        });
        if let Some(texture) = texture {
            let image_size = texture.size_vec2();
            let fitted = image_size * (size / image_size.x.max(image_size.y));
            let image_rect = egui::Rect::from_center_size(rect.center(), fitted);
            let image_rect = egui::Rect::from_min_size(
                _painter.round_pos_to_pixels(image_rect.min), image_rect.size());
            _painter.image(texture.id(), image_rect,
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0,1.0)), egui::Color32::WHITE);
        }
    }
}

#[cfg(target_os = "macos")]
fn native_image(text: &str, pixels: u32) -> Option<egui::ColorImage> {
    use objc2::runtime::AnyObject;
    use objc2::{AnyThread, msg_send};
    use objc2_app_kit::{NSFont, NSBitmapImageRep, NSBitmapImageFileType, NSGraphicsContext, NSDeviceRGBColorSpace};
    use objc2_foundation::{NSString, NSDictionary, NSPoint};
    objc2::rc::autoreleasepool(|_| {
        // Rasterize near the display size, then use a proper downsampling filter.
        let font_size = pixels as f64 * 2.0;
        let side = (font_size * 3.0).ceil() as isize;
        // SAFETY: null planes ask AppKit to allocate a valid RGBA bitmap.
        let bitmap = unsafe {
            NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
                NSBitmapImageRep::alloc(), std::ptr::null_mut(), side, side, 8, 4, true, false,
                NSDeviceRGBColorSpace, 0, 0)
        }?;
        let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&bitmap)?;
        let font = NSFont::fontWithName_size(&NSString::from_str("AppleColorEmoji"), font_size)?;
        let attrs = NSDictionary::<NSString, AnyObject>::from_slices(
            &[&*NSString::from_str("NSFont")], &[&*font]);
        let string = NSString::from_str(text);
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&context));
        // SAFETY: NSString drawing receives a font attribute dictionary and a valid point.
        unsafe {
            let _: () = msg_send![&*string, drawAtPoint: NSPoint::new(font_size/2.0,font_size/2.0), withAttributes: &*attrs];
        }
        NSGraphicsContext::restoreGraphicsState_class();
        let properties = NSDictionary::new();
        // SAFETY: the empty dictionary contains no ill-typed bitmap properties.
        let png = unsafe { bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &properties) }?;
        let rgba = image::load_from_memory(&png.to_vec()).ok()?.to_rgba8();
        let mut bounds = (rgba.width(), rgba.height(), 0, 0);
        for (x,y,pixel) in rgba.enumerate_pixels() {
            if pixel[3] > 0 { bounds = (bounds.0.min(x), bounds.1.min(y), bounds.2.max(x+1), bounds.3.max(y+1)); }
        }
        if bounds.0 >= bounds.2 || bounds.1 >= bounds.3 { return None; }
        let cropped = image::imageops::crop_imm(&rgba, bounds.0,bounds.1,bounds.2-bounds.0,bounds.3-bounds.1).to_image();
        let scaled = image::DynamicImage::ImageRgba8(cropped)
            .resize(pixels, pixels, image::imageops::FilterType::Lanczos3).to_rgba8();
        Some(egui::ColorImage::from_rgba_unmultiplied([scaled.width() as usize,scaled.height() as usize], scaled.as_raw()))
    })
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn emoji_images_follow_the_prose_baseline() {
        for size in [14.0, 18.0, 24.0] {
            let ctx = egui::Context::default();
            crate::app::install_fonts(&ctx);
            let mut baseline = 0.0;
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                let mut job = LayoutJob::simple("Emoji: ❤️".into(),
                    egui::FontId::new(size, egui::FontFamily::Name("Sans".into())),
                    egui::Color32::WHITE, 600.0);
                prepare(&mut job);
                let galley = ctx.fonts_mut(|fonts| fonts.layout_job(job));
                baseline = galley.rows[0].pos.y + galley.rows[0].glyphs[0].pos.y;
                paint(&ctx.layer_painter(egui::LayerId::background()), &galley, egui::Pos2::ZERO);
            });
            let bounds = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh) => Some(mesh.calc_bounds()),
                _ => None,
            }).expect("emoji image mesh");
            assert!((baseline - bounds.center().y - size*1.1*0.4).abs() <= 1.0,
                "emoji should follow the text baseline, not the row centre");
        }
    }

    #[test]
    fn emoji_rasters_match_the_display_resolution() {
        for pixels in [18, 36, 48] {
            let image = native_image("❤️", pixels).unwrap();
            assert_eq!(image.width().max(image.height()), pixels as usize);
        }
    }

    #[test]
    fn macos_renders_color_emoji_and_joined_sequences() {
        for text in ["❤️", "🐗", "👍🏽", "👩‍💻", "🇮🇹", "⭐", "⌚"] {
            let image = native_image(text, 40).expect("macOS should render the emoji");
            assert!(image.width() > 0 && image.height() > 0);
            assert!(image.pixels.iter().any(|pixel| {
                pixel.a() > 128 && (pixel.r().abs_diff(pixel.g()) > 20 || pixel.g().abs_diff(pixel.b()) > 20)
            }), "{text} should have native color pixels");
        }
    }

    #[test]
    fn emoji_clusters_keep_source_and_reserve_one_slot_each() {
        let ctx = egui::Context::default();
        let mut definitions = egui::FontDefinitions::default();
        install_fonts(&mut definitions);
        ctx.set_fonts(definitions);
        let text = "A 🐗 👍🏽 👩‍💻 👨‍👩‍👧‍👦 🇮🇹 1️⃣ Z";
        let mut job = LayoutJob::simple(text.into(), egui::FontId::proportional(20.0), egui::Color32::WHITE, 600.0);
        prepare(&mut job);
        assert_eq!(job.text, text);
        let slots: Vec<_> = job.sections.iter().filter(|s| s.format.font_id.family == egui::FontFamily::Name("EmojiSpace".into()) && s.format.font_id.size > 1.0).collect();
        assert_eq!(slots.len(), 6);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let galley = ctx.fonts_mut(|fonts| fonts.layout_job(job.clone()));
            for section in &slots {
                let index = text[..section.byte_range.start].chars().count();
                let left = galley.pos_from_cursor(egui::text::CCursor::new(index));
                let right = galley.pos_from_cursor(egui::text::CCursor::new(index+1));
                assert!((right.min.x-left.min.x-22.0).abs() < 1.0, "emoji slot should be one em wide");
            }
        });
    }
}
