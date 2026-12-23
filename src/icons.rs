//! Line icons drawn with the painter, thin strokes like Windows 11 (Fluent) icons.

use eframe::egui::{self, Color32, FontFamily, FontId, Painter, Pos2, Rect, Shape, Stroke, pos2, vec2};

/// The font family the Windows icons are loaded under (see `theme`), when the system has them.
pub const FAMILY: &str = "icons";

pub enum Icon {
    Sidebar,
    Plus,
    Close,
    Minimize,
    Maximize,
    Restore,
    ChevronUp,
    ChevronDown,
    ChevronRight,
    Minus,
    Document,
    Folder,
    FitWidth,
    FitPage,
    /// A turning arrow, clockwise.
    Rotate,
    /// The arrow of a browser's refresh button.
    Reload,
    TwoPages,
    Lock,
    Copy,
    /// Copy as Markdown.
    Markdown,
    SelectAll,
    /// The path of a file.
    Path,
}

fn line(p: &Painter, pts: &[Pos2], s: Stroke) {
    p.add(Shape::line(pts.to_vec(), s));
}

/// The character of `icon` in the Windows icon fonts (Segoe Fluent Icons, Segoe MDL2 Assets),
/// for the icons taken from there.
fn glyph(icon: &Icon) -> Option<char> {
    Some(match icon {
        Icon::Minimize => '\u{E921}',
        Icon::Maximize => '\u{E922}',
        Icon::Restore => '\u{E923}',
        Icon::Close => '\u{E8BB}',
        Icon::Rotate => '\u{E7AD}',
        Icon::Reload => '\u{E72C}',
        Icon::Lock => '\u{E72E}',
        _ => return None,
    })
}

/// Draws `icon` centred in `rect`, about `size` logical pixels big. The Windows icon when there
/// is one, else our own strokes.
pub fn paint(p: &Painter, rect: Rect, icon: Icon, size: f32, color: Color32) {
    if let Some(ch) = glyph(&icon) {
        let family = FontFamily::Name(FAMILY.into());
        if p.fonts_mut(|f| f.definitions().families.contains_key(&family)) {
            let galley = p.layout_no_wrap(ch.into(), FontId::new(size, family), color);
            // centred on what is drawn, not on the line of text, and on whole pixels to stay sharp
            let ppp = p.pixels_per_point();
            let at = rect.center() - galley.mesh_bounds.center().to_vec2();
            p.galley(pos2((at.x * ppp).round() / ppp, (at.y * ppp).round() / ppp), galley, color);
            return;
        }
    }
    let c = rect.center();
    let h = size / 2.0;
    let s = Stroke::new(1.25, color);
    let at = |x: f32, y: f32| pos2(c.x + x * h, c.y + y * h);
    match icon {
        Icon::Sidebar => {
            let r = Rect::from_center_size(c, vec2(size, size * 0.85));
            p.rect_stroke(r, 2.5, s, egui::StrokeKind::Middle);
            line(p, &[pos2(r.left() + size * 0.36, r.top()), pos2(r.left() + size * 0.36, r.bottom())], s);
        }
        Icon::Plus => {
            line(p, &[at(-0.8, 0.0), at(0.8, 0.0)], s);
            line(p, &[at(0.0, -0.8), at(0.0, 0.8)], s);
        }
        Icon::Minus => line(p, &[at(-0.8, 0.0), at(0.8, 0.0)], s),
        Icon::Close => {
            line(p, &[at(-0.7, -0.7), at(0.7, 0.7)], s);
            line(p, &[at(0.7, -0.7), at(-0.7, 0.7)], s);
        }
        Icon::Minimize => line(p, &[at(-0.9, 0.0), at(0.9, 0.0)], Stroke::new(1.0, color)),
        Icon::Maximize => {
            let r = Rect::from_center_size(c, vec2(size * 0.9, size * 0.9));
            p.rect_stroke(r, 1.5, Stroke::new(1.0, color), egui::StrokeKind::Middle);
        }
        Icon::Restore => {
            let s1 = Stroke::new(1.0, color);
            let r = Rect::from_min_size(at(-0.9, -0.55), vec2(size * 0.72, size * 0.72));
            p.rect_stroke(r, 1.5, s1, egui::StrokeKind::Middle);
            line(p, &[at(-0.55, -0.55), at(-0.55, -0.9), at(0.9, -0.9), at(0.9, 0.55), at(0.55, 0.55)], s1);
        }
        Icon::ChevronUp => line(p, &[at(-0.7, 0.3), at(0.0, -0.4), at(0.7, 0.3)], s),
        Icon::ChevronDown => line(p, &[at(-0.7, -0.3), at(0.0, 0.4), at(0.7, -0.3)], s),
        Icon::ChevronRight => line(p, &[at(-0.3, -0.7), at(0.4, 0.0), at(-0.3, 0.7)], s),
        Icon::Document => {
            // a page with its corner folded
            let pts = [at(-0.6, -0.85), at(0.2, -0.85), at(0.65, -0.4), at(0.65, 0.85), at(-0.6, 0.85), at(-0.6, -0.85)];
            line(p, &pts, s);
            line(p, &[at(0.2, -0.85), at(0.2, -0.4), at(0.65, -0.4)], s);
        }
        Icon::Folder => {
            let pts = [at(-0.9, -0.6), at(-0.3, -0.6), at(-0.1, -0.35), at(0.9, -0.35), at(0.9, 0.7), at(-0.9, 0.7), at(-0.9, -0.6)];
            line(p, &pts, s);
        }
        Icon::FitWidth => {
            line(p, &[at(-0.9, -0.8), at(-0.9, 0.8)], s);
            line(p, &[at(0.9, -0.8), at(0.9, 0.8)], s);
            line(p, &[at(-0.55, 0.0), at(0.55, 0.0)], s);
            line(p, &[at(-0.3, -0.25), at(-0.55, 0.0), at(-0.3, 0.25)], s);
            line(p, &[at(0.3, -0.25), at(0.55, 0.0), at(0.3, 0.25)], s);
        }
        Icon::FitPage => {
            let r = Rect::from_center_size(c, vec2(size * 0.75, size));
            p.rect_stroke(r, 1.5, s, egui::StrokeKind::Middle);
            line(p, &[at(-0.2, -0.3), at(0.2, -0.3)], s);
            line(p, &[at(-0.2, 0.3), at(0.2, 0.3)], s);
        }
        Icon::TwoPages => {
            // two of the FitPage page, narrower
            for x in [-0.62, 0.62] {
                p.rect_stroke(Rect::from_center_size(at(x, 0.0), vec2(size * 0.62, size * 0.95)), 0.75, s, egui::StrokeKind::Middle);
                line(p, &[at(x - 0.25, -0.35), at(x + 0.25, -0.35)], s);
                line(p, &[at(x - 0.25, 0.0), at(x + 0.25, 0.0)], s);
            }
        }
        Icon::Copy => {
            p.rect_stroke(Rect::from_min_max(at(-0.4, -0.4), at(0.8, 0.9)), 2.0, s, egui::StrokeKind::Middle);
            line(p, &[at(-0.7, 0.45), at(-0.8, 0.35), at(-0.8, -0.75), at(-0.65, -0.9), at(0.3, -0.9), at(0.42, -0.78)], s);
        }
        Icon::Markdown => {
            p.rect_stroke(Rect::from_center_size(c, vec2(size * 1.15, size * 0.8)), 2.0, s, egui::StrokeKind::Middle);
            line(p, &[at(-0.75, 0.35), at(-0.75, -0.35), at(-0.4, 0.05), at(-0.05, -0.35), at(-0.05, 0.35)], s);
            line(p, &[at(0.55, -0.35), at(0.55, 0.35)], s);
            line(p, &[at(0.3, 0.1), at(0.55, 0.35), at(0.8, 0.1)], s);
        }
        Icon::SelectAll => {
            // the corners of a frame, and lines of text inside
            for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                line(p, &[at(x * 0.85, y * 0.45), at(x * 0.85, y * 0.85), at(x * 0.45, y * 0.85)], s);
            }
            line(p, &[at(-0.4, -0.22), at(0.4, -0.22)], s);
            line(p, &[at(-0.4, 0.22), at(0.4, 0.22)], s);
        }
        Icon::Path => {
            // C:\ : two folders down
            line(p, &[at(-0.75, -0.9), at(-0.75, 0.6), at(-0.1, 0.6)], s);
            line(p, &[at(-0.75, -0.3), at(-0.1, -0.3)], s);
            for y in [-0.3, 0.6] {
                p.rect_stroke(Rect::from_center_size(at(0.4, y), vec2(size * 0.5, size * 0.28)), 1.0, s, egui::StrokeKind::Middle);
            }
        }
        Icon::Lock => {
            p.rect_stroke(Rect::from_min_max(at(-0.7, -0.1), at(0.7, 0.9)), 2.0, s, egui::StrokeKind::Middle);
            line(p, &[at(-0.4, -0.1), at(-0.4, -0.6), at(-0.2, -0.9), at(0.2, -0.9), at(0.4, -0.6), at(0.4, -0.1)], s);
        }
        Icon::Rotate | Icon::Reload => {
            // three quarters of a circle from the top, going clockwise, with its arrow head
            let r = 0.7;
            let pts: Vec<Pos2> = (0..=24)
                .map(|k| {
                    let a = -std::f32::consts::FRAC_PI_2 + 0.35 + k as f32 / 24.0 * 4.6;
                    at(r * a.cos(), r * a.sin())
                })
                .collect();
            line(p, &pts, s);
            let tip = at(r * (-std::f32::consts::FRAC_PI_2 + 0.35).cos(), r * (-std::f32::consts::FRAC_PI_2 + 0.35).sin());
            line(p, &[tip + vec2(-0.45 * h, -0.3 * h), tip, tip + vec2(-0.2 * h, 0.45 * h)], s);
        }
    }
}
