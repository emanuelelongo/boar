use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    AllNotes,
    Untagged,
    Todo,
    Today,
    Lock,
    Archive,
    Trash,
    Tag,
    Search,
    Plus,
    Gear,
    Pin,
    Info,
    Share,
    More,
    ChevronDown,
    ChevronRight,
    Close,
    Check,
    Folder,
    Workspace,
    Cloud,
    CloudError,
    Pen,
    Menu,
    Duplicate,
    Download,
    Upload,
    Palette,
    Shield,
    Keyboard,
    Help,
    Back,
    Forward,
    Star,
    Link,
    Image,
    List,
    NumberedList,
    Formatting,
    Italic,
    Grid,
    Highlight,
}

fn p(x: f32, y: f32) -> Pos2 {
    Pos2::new(x, y)
}

pub fn paint(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    // The old paths occupied only 64% of an already tiny icon box, with
    // a second, thinner stroke. Keep the drawn silhouette optically large
    // and use one weight throughout, aligned to the physical pixel grid.
    let s = rect.width().min(rect.height()) * 1.12;
    let c = painter.round_pos_to_pixels(rect.center());
    let l = c.x - s * 0.32;
    let r = c.x + s * 0.32;
    let t = c.y - s * 0.32;
    let b = c.y + s * 0.32;
    let w = (s * 0.075).clamp(1.5, 2.4);
    let stroke = Stroke::new(w, color);
    let thin = stroke;
    match icon {
        Icon::Highlight => {
            let tip = p(l + s * 0.02, b - s * 0.07);
            painter.add(egui::Shape::closed_line(vec![
                tip, p(l + s * 0.12, c.y + s * 0.02),
                p(c.x + s * 0.15, t), p(r, t + s * 0.17),
                p(c.x - s * 0.01, b - s * 0.17),
            ], stroke));
            painter.line_segment([p(l, b + s * 0.03), p(r, b + s * 0.03)], stroke);
        }
        Icon::AllNotes => {
            let fold_x = c.x + s * 0.06;
            let fold_y = t + s * 0.20;
            painter.add(egui::Shape::closed_line(
                vec![p(l + s * 0.04, t), p(fold_x, t), p(r - s * 0.04, fold_y),
                    p(r - s * 0.04, b), p(l + s * 0.04, b)],
                stroke,
            ));
            painter.add(egui::Shape::line(
                vec![p(fold_x, t), p(fold_x, fold_y), p(r - s * 0.04, fold_y)], stroke,
            ));
            for y in [c.y + s * 0.02, c.y + s * 0.17] {
                painter.line_segment([p(l + s * 0.16, y), p(r - s * 0.16, y)], stroke);
            }
        }
        Icon::Untagged => {
            let pts = vec![
                p(l, c.y - s * 0.06), p(l + s * 0.12, t + s * 0.06),
                p(r - s * 0.12, t + s * 0.06), p(r, c.y - s * 0.06),
                p(r, b - s * 0.06), p(l, b - s * 0.06),
            ];
            painter.add(egui::Shape::closed_line(pts, thin));
            painter.add(egui::Shape::line(vec![p(l,c.y),p(c.x-s*0.12,c.y),
                p(c.x-s*0.08,c.y+s*0.10),p(c.x+s*0.08,c.y+s*0.10),
                p(c.x+s*0.12,c.y),p(r,c.y)],stroke));
        }
        Icon::Todo => {
            painter.rect_stroke(
                Rect::from_min_max(p(l, t + s * 0.02), p(r, b - s * 0.02)),
                egui::CornerRadius::same(2),
                thin,
                egui::StrokeKind::Inside,
            );
            painter.line_segment(
                [p(l + s * 0.10, c.y), p(c.x - s * 0.02, b - s * 0.12)],
                stroke,
            );
            painter.line_segment(
                [
                    p(c.x - s * 0.02, b - s * 0.12),
                    p(r - s * 0.08, t + s * 0.18),
                ],
                stroke,
            );
        }
        Icon::Today => {
            painter.rect_stroke(
                Rect::from_min_max(p(l, t + s * 0.08), p(r, b)),
                egui::CornerRadius::same(2),
                thin,
                egui::StrokeKind::Inside,
            );
            painter.line_segment([p(l, t + s * 0.24), p(r, t + s * 0.24)], thin);
            painter.line_segment(
                [p(c.x - s * 0.14, t), p(c.x - s * 0.14, t + s * 0.16)],
                thin,
            );
            painter.line_segment(
                [p(c.x + s * 0.14, t), p(c.x + s * 0.14, t + s * 0.16)],
                thin,
            );
            painter.circle_filled(p(c.x, t + s * 0.42), w * 0.8, color);
        }
        Icon::Lock => {
            painter.rect_stroke(
                Rect::from_min_max(p(l + s * 0.03, c.y - s * 0.02), p(r - s * 0.03, b)),
                egui::CornerRadius::same(3),
                thin,
                egui::StrokeKind::Inside,
            );
            painter.add(egui::Shape::line(
                vec![
                    p(l + s * 0.13, c.y - s * 0.02),
                    p(l + s * 0.13, t + s * 0.10),
                    p(c.x, t),
                    p(r - s * 0.13, t + s * 0.10),
                    p(r - s * 0.13, c.y - s * 0.02),
                ],
                thin,
            ));
        }
        Icon::Archive => {
            painter.rect_stroke(
                Rect::from_min_max(p(l, t + s * 0.04), p(r, b)),
                egui::CornerRadius::same(2),
                thin,
                egui::StrokeKind::Inside,
            );
            painter.line_segment([p(l, t + s * 0.22), p(r, t + s * 0.22)], thin);
            painter.line_segment(
                [
                    p(c.x - s * 0.12, c.y + s * 0.08),
                    p(c.x + s * 0.12, c.y + s * 0.08),
                ],
                stroke,
            );
        }
        Icon::Trash => {
            painter.line_segment([p(l, t + s * 0.10), p(r, t + s * 0.10)], thin);
            painter.line_segment(
                [p(c.x - s * 0.12, t + s * 0.10), p(c.x - s * 0.12, t)],
                thin,
            );
            painter.line_segment(
                [p(c.x + s * 0.12, t + s * 0.10), p(c.x + s * 0.12, t)],
                thin,
            );
            painter.add(egui::Shape::line(
                vec![
                    p(l + s * 0.07, t + s * 0.10),
                    p(l + s * 0.11, b),
                    p(r - s * 0.11, b),
                    p(r - s * 0.07, t + s * 0.10),
                ],
                thin,
            ));
            painter.line_segment(
                [
                    p(c.x - s * 0.11, c.y - s * 0.02),
                    p(c.x - s * 0.11, b - s * 0.10),
                ],
                thin,
            );
            painter.line_segment(
                [
                    p(c.x + s * 0.11, c.y - s * 0.02),
                    p(c.x + s * 0.11, b - s * 0.10),
                ],
                thin,
            );
        }
        Icon::Tag => {
            for x in [-0.12, 0.12] {
                painter.line_segment([p(c.x+s*(x+0.05),t),p(c.x+s*(x-0.05),b)],stroke);
            }
            for y in [-0.12, 0.12] {
                painter.line_segment([p(l,c.y+s*y),p(r,c.y+s*y)],stroke);
            }
        }
        Icon::Search => {
            painter.circle_stroke(p(c.x - s * 0.08, c.y - s * 0.08), s * 0.20, thin);
            painter.line_segment([p(c.x + s * 0.06, c.y + s * 0.06), p(r, b)], stroke);
        }
        Icon::Plus => {
            painter.line_segment([p(c.x, t), p(c.x, b)], stroke);
            painter.line_segment([p(l, c.y), p(r, c.y)], stroke);
        }
        Icon::Gear => {
            for (i, dx) in [-0.12, 0.12, -0.12].iter().enumerate() {
                let y = c.y + (i as f32 - 1.0) * s * 0.24;
                let x = c.x + dx * s;
                let radius = s * 0.085;
                painter.line_segment([p(l,y),p(x-radius,y)],stroke);
                painter.line_segment([p(x+radius,y),p(r,y)],stroke);
                painter.circle_stroke(p(x,y),radius,stroke);
            }
        }
        Icon::Pin => {
            painter.add(egui::Shape::closed_line(
                vec![
                    p(c.x - s * 0.19, c.y - s * 0.31),
                    p(c.x + s * 0.19, c.y - s * 0.31),
                    p(c.x + s * 0.11, c.y - s * 0.10),
                    p(c.x + s * 0.26, c.y + s * 0.06),
                    p(c.x + s * 0.26, c.y + s * 0.13),
                    p(c.x - s * 0.26, c.y + s * 0.13),
                    p(c.x - s * 0.26, c.y + s * 0.06),
                    p(c.x - s * 0.11, c.y - s * 0.10),
                ],
                stroke,
            ));
            painter.line_segment([p(c.x, c.y + s * 0.13), p(c.x, c.y + s * 0.37)], stroke);
        }
        Icon::Info => {
            painter.circle_stroke(c, s * 0.33, thin);
            painter.circle_filled(p(c.x, c.y - s * 0.16), w * 0.75, color);
            painter.line_segment([p(c.x, c.y - s * 0.03), p(c.x, c.y + s * 0.18)], stroke);
        }
        Icon::Share => {
            painter.add(egui::Shape::line(
                vec![
                    p(l + s * 0.02, c.y - s * 0.08),
                    p(l + s * 0.02, b),
                    p(r - s * 0.02, b),
                    p(r - s * 0.02, c.y - s * 0.08),
                ],
                thin,
            ));
            painter.line_segment([p(c.x, b - s * 0.18), p(c.x, t)], stroke);
            painter.line_segment([p(c.x - s * 0.13, t + s * 0.13), p(c.x, t)], stroke);
            painter.line_segment([p(c.x + s * 0.13, t + s * 0.13), p(c.x, t)], stroke);
        }
        Icon::More => {
            for i in -1..=1 {
                painter.circle_filled(p(c.x, c.y + i as f32 * s * 0.22), w * 0.8, color);
            }
        }
        Icon::ChevronDown => {
            painter.line_segment(
                [p(l + s * 0.08, c.y - s * 0.06), p(c.x, c.y + s * 0.08)],
                thin,
            );
            painter.line_segment(
                [p(c.x, c.y + s * 0.08), p(r - s * 0.08, c.y - s * 0.06)],
                thin,
            );
        }
        Icon::ChevronRight => {
            painter.line_segment(
                [p(c.x - s * 0.06, t + s * 0.08), p(c.x + s * 0.08, c.y)],
                thin,
            );
            painter.line_segment(
                [p(c.x + s * 0.08, c.y), p(c.x - s * 0.06, b - s * 0.08)],
                thin,
            );
        }
        Icon::Close => {
            painter.line_segment(
                [p(l + s * 0.08, t + s * 0.08), p(r - s * 0.08, b - s * 0.08)],
                stroke,
            );
            painter.line_segment(
                [p(r - s * 0.08, t + s * 0.08), p(l + s * 0.08, b - s * 0.08)],
                stroke,
            );
        }
        Icon::Check => {
            painter.line_segment(
                [p(l + s * 0.02, c.y), p(c.x - s * 0.04, b - s * 0.10)],
                stroke,
            );
            painter.line_segment(
                [p(c.x - s * 0.04, b - s * 0.10), p(r, t + s * 0.10)],
                stroke,
            );
        }
        Icon::Folder => {
            painter.add(egui::Shape::line(
                vec![
                    p(l, b),
                    p(l, t + s * 0.10),
                    p(c.x - s * 0.08, t + s * 0.10),
                    p(c.x, t + s * 0.22),
                    p(r, t + s * 0.22),
                    p(r, b),
                    p(l, b),
                ],
                thin,
            ));
        }
        Icon::Workspace => {
            let outer = Rect::from_center_size(c, Vec2::new(s * 0.74, s * 0.66));
            painter.rect_stroke(outer, s * 0.07, stroke, egui::StrokeKind::Inside);
            let split = outer.left() + s * 0.25;
            painter.line_segment([p(split, outer.top()), p(split, outer.bottom())], stroke);
            painter.line_segment([p(split, c.y - s * 0.11), p(outer.right(), c.y - s * 0.11)], stroke);
        }
        Icon::Cloud | Icon::CloudError => {
            let points = [
                (-0.22,0.22),(-0.31,0.17),(-0.34,0.07),(-0.31,-0.02),
                (-0.22,-0.08),(-0.16,-0.08),(-0.12,-0.22),(0.0,-0.28),
                (0.13,-0.24),(0.21,-0.12),(0.21,-0.03),(0.30,0.01),
                (0.34,0.10),(0.30,0.19),(0.22,0.22),(-0.22,0.22),
            ].map(|(x,y)| p(c.x+x*s,c.y+y*s)).to_vec();
            painter.add(egui::Shape::line(points,stroke));
            if matches!(icon, Icon::CloudError) {
                painter.line_segment([p(c.x, c.y - s * 0.14), p(c.x, c.y + s * 0.01)], stroke);
                painter.circle_filled(p(c.x, c.y + s * 0.11), s * 0.036, stroke.color);
            }
        }
        Icon::Pen => {
            painter.add(egui::Shape::line(
                vec![
                    p(l, b),
                    p(l + s * 0.16, b - s * 0.04),
                    p(r, t + s * 0.10),
                    p(r - s * 0.10, t),
                    p(l + s * 0.12, b - s * 0.20),
                    p(l, b),
                ],
                thin,
            ));
        }
        Icon::Menu => {
            for i in 0..3 {
                let y = c.y - s * 0.16 + i as f32 * s * 0.16;
                painter.line_segment([p(l, y), p(r, y)], thin);
            }
        }
        Icon::Duplicate => {
            painter.rect_stroke(
                Rect::from_min_max(p(l, t + s * 0.04), p(r - s * 0.10, b - s * 0.10)),
                egui::CornerRadius::same(2),
                thin,
                egui::StrokeKind::Inside,
            );
            painter.rect_stroke(
                Rect::from_min_max(p(l + s * 0.10, t + s * 0.16), p(r, b)),
                egui::CornerRadius::same(2),
                thin,
                egui::StrokeKind::Inside,
            );
        }
        Icon::Download => {
            painter.line_segment([p(c.x, t), p(c.x, b - s * 0.12)], stroke);
            painter.line_segment(
                [p(c.x - s * 0.14, b - s * 0.26), p(c.x, b - s * 0.12)],
                stroke,
            );
            painter.line_segment(
                [p(c.x + s * 0.14, b - s * 0.26), p(c.x, b - s * 0.12)],
                stroke,
            );
            painter.line_segment([p(l, b), p(r, b)], thin);
        }
        Icon::Upload => {
            painter.line_segment([p(c.x, b), p(c.x, t + s * 0.12)], stroke);
            painter.line_segment(
                [p(c.x - s * 0.14, t + s * 0.26), p(c.x, t + s * 0.12)],
                stroke,
            );
            painter.line_segment(
                [p(c.x + s * 0.14, t + s * 0.26), p(c.x, t + s * 0.12)],
                stroke,
            );
        }
        Icon::Palette => {
            painter.circle_stroke(c, s * 0.26, thin);
            painter.circle_filled(p(c.x - s * 0.08, c.y - s * 0.06), w * 0.8, color);
            painter.circle_filled(p(c.x + s * 0.08, c.y - s * 0.06), w * 0.8, color);
            painter.circle_filled(p(c.x, c.y + s * 0.10), w * 0.8, color);
        }
        Icon::Shield => {
            painter.add(egui::Shape::closed_line(
                vec![
                    p(c.x, t),
                    p(r, t + s * 0.12),
                    p(r - s * 0.05, c.y + s * 0.12),
                    p(c.x, b),
                    p(l + s * 0.05, c.y + s * 0.12),
                    p(l, t + s * 0.12),
                ],
                thin,
            ));
        }
        Icon::Keyboard => {
            painter.rect_stroke(
                Rect::from_min_max(p(l, c.y - s * 0.14), p(r, c.y + s * 0.14)),
                egui::CornerRadius::same(2),
                thin,
                egui::StrokeKind::Inside,
            );
            for dx in [-0.17,0.0,0.17] {
                painter.circle_filled(p(c.x+s*dx,c.y-s*0.035),w*0.48,color);
            }
            painter.line_segment([p(c.x-s*0.14,c.y+s*0.08),p(c.x+s*0.14,c.y+s*0.08)],thin);
        }
        Icon::Help => {
            painter.circle_stroke(c, s * 0.32, thin);
            painter.add(egui::Shape::line(
                vec![
                    p(c.x - s * 0.08, c.y - s * 0.08),
                    p(c.x, c.y - s * 0.16),
                    p(c.x + s * 0.10, c.y - s * 0.08),
                    p(c.x, c.y + s * 0.02),
                ],
                thin,
            ));
            painter.circle_filled(p(c.x, c.y + s * 0.15), w * 0.7, color);
        }
        Icon::Back => {
            painter.line_segment([p(r, c.y), p(l, c.y)], stroke);
            painter.line_segment([p(l + s * 0.20, c.y - s * 0.20), p(l, c.y)], stroke);
            painter.line_segment([p(l + s * 0.20, c.y + s * 0.20), p(l, c.y)], stroke);
        }
        Icon::Forward => {
            painter.line_segment([p(l, c.y), p(r, c.y)], stroke);
            painter.line_segment([p(r - s * 0.20, c.y - s * 0.20), p(r, c.y)], stroke);
            painter.line_segment([p(r - s * 0.20, c.y + s * 0.20), p(r, c.y)], stroke);
        }
        Icon::Star => {
            painter.circle_filled(c, s * 0.22, color);
        }
        Icon::Link => {
            painter.circle_stroke(p(c.x - s * 0.13, c.y - s * 0.04), s * 0.14, thin);
            painter.circle_stroke(p(c.x + s * 0.13, c.y + s * 0.04), s * 0.14, thin);
            painter.line_segment(
                [
                    p(c.x - s * 0.04, c.y + s * 0.06),
                    p(c.x + s * 0.04, c.y - s * 0.06),
                ],
                thin,
            );
        }
        Icon::Image => {
            painter.rect_stroke(
                Rect::from_min_max(p(l, t + s * 0.05), p(r, b - s * 0.05)),
                egui::CornerRadius::same(2),
                thin,
                egui::StrokeKind::Inside,
            );
            painter.circle_filled(p(c.x - s * 0.12, c.y - s * 0.10), w * 0.8, color);
            painter.line_segment(
                [
                    p(l + s * 0.03, b - s * 0.08),
                    p(c.x - s * 0.02, c.y + s * 0.04),
                ],
                thin,
            );
            painter.line_segment(
                [
                    p(c.x - s * 0.02, c.y + s * 0.04),
                    p(r - s * 0.03, b - s * 0.08),
                ],
                thin,
            );
        }
        Icon::List => {
            for offset in [-0.23, 0.0, 0.23] {
                let y = c.y + s * offset;
                painter.circle_filled(p(l + s * 0.03, y), w * 0.82, color);
                painter.line_segment([p(l + s * 0.23, y), p(r, y)], stroke);
            }
        }
        Icon::NumberedList => {
            for (number, offset) in [("1", -0.21), ("2", 0.21)] {
                let y = c.y + s * offset;
                painter.text(p(l + s * 0.09, y), Align2::CENTER_CENTER, number,
                    FontId::monospace(s * 0.46), color);
                painter.line_segment([p(l + s * 0.32, y), p(r, y)], stroke);
            }
        }
        Icon::Formatting => {
            let width = s * 0.34;
            let gap = s * 0.17;
            let base = c.y + s * 0.18;
            let left = c.x - width * 1.5 - gap;
            let italic = left + width + gap;
            let underline = italic + width + gap;
            let curve = |points| {
                painter.add(egui::epaint::CubicBezierShape::from_points_stroke(
                    points, false, Color32::TRANSPARENT, stroke,
                ));
            };

            let middle = t + (base - t) * 0.46;
            let lobe = left + width * (4.0 / 3.0);
            painter.line_segment([p(left, t), p(left, base)], stroke);
            for (top, bottom) in [(t, middle), (middle, base)] {
                curve([p(left, top), p(lobe, top), p(lobe, bottom), p(left, bottom)]);
            }

            let slant = width * 0.32;
            painter.line_segment([p(italic + slant, t), p(italic + width, t)], stroke);
            painter.line_segment([p(italic, base), p(italic + width - slant, base)], stroke);
            painter.line_segment([
                p(italic + (width + slant) / 2.0, t),
                p(italic + (width - slant) / 2.0, base),
            ], stroke);

            let shoulder = base - width / 2.0;
            let bend = shoulder + (base - shoulder) * (4.0 / 3.0);
            let right = underline + width;
            // The horizontal strokes of B and I extend half a stroke above t.
            let cap = t - w / 2.0;
            painter.line_segment([p(underline, cap), p(underline, shoulder)], stroke);
            painter.line_segment([p(right, cap), p(right, shoulder)], stroke);
            curve([p(underline, shoulder), p(underline, bend), p(right, bend), p(right, shoulder)]);
            painter.line_segment([p(underline, b), p(right, b)], stroke);
        }
        Icon::Italic => {
            let top = c.y - s * 0.29;
            let bottom = c.y + s * 0.29;
            let shoulder = c.x + s * 0.10;
            let foot = c.x - s * 0.10;
            painter.line_segment([p(shoulder, top), p(foot, bottom)], stroke);
            for (x, y) in [(shoulder, top), (foot, bottom)] {
                painter.line_segment([p(x - s * 0.15, y), p(x + s * 0.15, y)], stroke);
            }
        }
        Icon::Grid => {
            let left = l - s * 0.06;
            let right = r + s * 0.06;
            let top = t + s * 0.03;
            let bottom = b - s * 0.03;
            let divider = c.y - s * 0.07;
            painter.rect_stroke(Rect::from_min_max(p(left, top), p(right, bottom)),
                2, stroke, egui::StrokeKind::Inside);
            painter.line_segment([p(left, divider), p(right, divider)], stroke);
            painter.line_segment([p(c.x, top), p(c.x, bottom)], stroke);
        }
    }
}

pub fn icon_button(ui: &mut Ui, icon: Icon, color: Color32, size: f32, tooltip: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat((size + 12.0).max(30.0)), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button,true,tooltip));
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(
            rect,
            egui::CornerRadius::same(5),
            ui.visuals().widgets.hovered.weak_bg_fill,
        );
    }
    if response.hovered() { ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand); }
    if response.has_focus() {
        ui.painter().rect_stroke(rect,5,Stroke::new(1.0,ui.visuals().selection.stroke.color),
            egui::StrokeKind::Inside);
    }
    let r = Rect::from_center_size(rect.center(), Vec2::splat(size));
    paint(ui.painter(), r, icon, color);
    response.on_hover_text(tooltip)
}

pub fn badge(ui: &mut Ui, text: &str, color: Color32, bg: Color32) {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), FontId::proportional(10.5), color);
    let pad = Vec2::new(6.0, 2.0);
    let (rect, _) = ui.allocate_exact_size(galley.size() + pad * 2.0, Sense::hover());
    ui.painter()
        .rect_filled(rect, egui::CornerRadius::same(4), bg);
    ui.painter().galley(rect.min + pad, galley, color);
}

pub fn draw_check(ui: &mut Ui, rect: Rect, checked: bool, color: Color32, fill: Color32) {
    let p = ui.painter();
    p.rect_stroke(
        rect,
        egui::CornerRadius::same(3),
        Stroke::new(1.2, color),
        egui::StrokeKind::Inside,
    );
    if checked {
        p.rect_filled(rect.shrink(2.0), egui::CornerRadius::same(2), color);
        p.line_segment(
            [
                rect.left_center() + Vec2::new(3.0, 0.0),
                rect.center() + Vec2::new(-1.0, 4.0),
            ],
            Stroke::new(1.5, fill),
        );
        p.line_segment(
            [
                rect.center() + Vec2::new(-1.0, 4.0),
                rect.right_center() + Vec2::new(-3.0, -3.0),
            ],
            Stroke::new(1.5, fill),
        );
    }
}

pub fn label_center(ui: &Ui, rect: Rect, text: &str, size: f32, color: Color32, align: Align2) {
    ui.painter().text(
        rect.center(),
        align,
        text,
        FontId::proportional(size),
        color,
    );
}
