//! Page geometry: where each page sits in the scrolling column, which pages are on screen,
//! and the zoom steps. Pure math, no UI, so it is tested on its own.

use std::ops::Range;

/// Logical pixels per PDF point at 100 % (a point is 1/72 inch, a logical pixel 1/96 inch).
pub const PX_PER_PT: f32 = 96.0 / 72.0;
/// Gap between two pages and margin around the column, in logical pixels.
pub const PAGE_GAP: f32 = 12.0;
pub const MARGIN: f32 = 16.0;

pub const ZOOM_STEPS: [f32; 17] = [0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 5.0];
pub const ZOOM_MIN: f32 = 0.1;
pub const ZOOM_MAX: f32 = 8.0;
/// "Automatic" fits the width but never goes past this (an A4 page on a wide screen stays readable).
pub const AUTO_MAX: f32 = 1.25;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ZoomMode {
    Auto,
    FitWidth,
    FitPage,
    Fixed(f32),
}

/// Gap between two facing pages.
pub const SPINE: f32 = 2.0;

/// How pages sit side by side.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Spread {
    /// One page per row.
    #[default]
    Single,
    /// Two pages, as in a book: the first one alone on the right, then 2-3, 4-5…
    Book,
    /// Two pages from the first one: 1-2, 3-4…
    Pairs,
}

impl Spread {
    /// The other way to pair the pages.
    pub fn shifted(self) -> Self {
        if self == Self::Book { Self::Pairs } else { Self::Book }
    }

    pub fn digit(self) -> u8 {
        self as u8
    }

    pub fn from_digit(d: u8) -> Self {
        match d {
            1 => Self::Book,
            2 => Self::Pairs,
            _ => Self::Single,
        }
    }

    /// Whether page `p` is on the right of its row.
    fn on_right(self, p: usize) -> bool {
        match self {
            Self::Single => false,
            Self::Book => p.is_multiple_of(2),
            Self::Pairs => p % 2 == 1,
        }
    }

    /// A single page has nothing to face.
    fn of(self, pages: usize) -> Self {
        if pages < 2 { Self::Single } else { self }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    /// Top of each page, from the top of the column. Facing pages have the same.
    pub tops: Vec<f32>,
    /// Size of each page on screen, in logical pixels.
    pub sizes: Vec<[f32; 2]>,
    /// Left edge of each page, from the middle of the column.
    pub lefts: Vec<f32>,
    pub total_height: f32,
    pub total_width: f32,
}

/// Lays pages out in one column of rows at `zoom` (1.0 = 100 %). `pages_pt` are page sizes in points.
pub fn layout(pages_pt: &[[f32; 2]], zoom: f32, spread: Spread) -> Layout {
    let spread = spread.of(pages_pt.len());
    let scale = zoom * PX_PER_PT;
    let mut tops = Vec::with_capacity(pages_pt.len());
    let mut sizes = Vec::with_capacity(pages_pt.len());
    let mut lefts = Vec::with_capacity(pages_pt.len());
    let mut y = MARGIN;
    // how far the pages go from the middle, and the height of the row under way
    let mut half: f32 = 0.0;
    let mut row_h: f32 = 0.0;
    for (i, p) in pages_pt.iter().enumerate() {
        let size = [p[0] * scale, p[1] * scale];
        let right = spread.on_right(i);
        let left = match spread {
            Spread::Single => -size[0] / 2.0,
            _ if right => SPINE / 2.0,
            _ => -SPINE / 2.0 - size[0],
        };
        tops.push(y);
        sizes.push(size);
        lefts.push(left);
        half = half.max(-left).max(left + size[0]);
        row_h = row_h.max(size[1]);
        // a left page waits for the one on its right
        if spread == Spread::Single || right || i + 1 == pages_pt.len() {
            y += row_h + PAGE_GAP;
            row_h = 0.0;
        }
    }
    let total_height = if pages_pt.is_empty() { 2.0 * MARGIN } else { y - PAGE_GAP + MARGIN };
    Layout { tops, sizes, lefts, total_height, total_width: 2.0 * half + 2.0 * MARGIN }
}

impl Layout {
    /// The pages side by side with `page`, itself included.
    pub fn row(&self, page: usize) -> Range<usize> {
        let Some(&top) = self.tops.get(page) else { return page..page };
        self.tops.partition_point(|&t| t < top)..self.tops.partition_point(|&t| t <= top)
    }

    /// The first page of the row at height `y` (the gap under a row is part of it).
    fn row_at(&self, y: f32) -> usize {
        self.row(self.tops.partition_point(|&t| t <= y).saturating_sub(1)).start
    }

    /// The page at height `y`, `x` from the middle of the column.
    pub fn page_at(&self, x: f32, y: f32) -> usize {
        let row = self.row(self.row_at(y));
        if row.len() > 1 && x >= 0.0 { row.start + 1 } else { row.start }
    }

    /// The first page of the next row, or of the previous one.
    pub fn step(&self, page: usize, forward: bool) -> usize {
        let row = self.row(page);
        if forward { if row.end < self.tops.len() { row.end } else { page } } else { self.row(row.start.saturating_sub(1)).start }
    }

    /// Pages that intersect [top, top + height), with `extra` pages added on each side.
    pub fn visible(&self, top: f32, height: f32, extra: usize) -> Range<usize> {
        let n = self.tops.len();
        if n == 0 {
            return 0..0;
        }
        let bottom = top + height;
        let first = self.row_at(top);
        let mut last = first;
        while last + 1 < n && self.tops[last + 1] < bottom {
            last += 1;
        }
        first.saturating_sub(extra)..(last + 1 + extra).min(n)
    }

    /// The page the reader is on (the first of its row): the one under a line a third of the way down the view.
    pub fn current_page(&self, top: f32, height: f32) -> usize {
        let y = top + height / 3.0;
        self.row_at(y)
    }

    /// Where a point of the view is, as (page, fraction of that page's height), to keep it
    /// in place across a zoom change.
    pub fn anchor(&self, y: f32) -> (usize, f32) {
        if self.tops.is_empty() {
            return (0, 0.0);
        }
        let page = self.row_at(y);
        let h = self.sizes[page][1].max(1.0);
        (page, ((y - self.tops[page]) / h).clamp(-0.5, 1.5))
    }

    pub fn anchor_to_y(&self, (page, frac): (usize, f32)) -> f32 {
        match (self.tops.get(page), self.sizes.get(page)) {
            (Some(t), Some(s)) => t + frac * s[1],
            _ => 0.0,
        }
    }
}

/// The zoom a mode gives for a view of `view` logical pixels.
pub fn resolve_zoom(mode: ZoomMode, pages_pt: &[[f32; 2]], spread: Spread, view: [f32; 2]) -> f32 {
    let widest = pages_pt.iter().map(|p| p[0]).fold(0.0, f32::max);
    let tallest = pages_pt.iter().map(|p| p[1]).fold(0.0, f32::max);
    if widest <= 0.0 || tallest <= 0.0 {
        return 1.0;
    }
    let (across, spine) = if spread.of(pages_pt.len()) == Spread::Single { (1.0, 0.0) } else { (2.0, SPINE) };
    let fit_w = (view[0] - 2.0 * MARGIN - spine) / (across * widest * PX_PER_PT);
    let fit_h = (view[1] - 2.0 * MARGIN) / (tallest * PX_PER_PT);
    let z = match mode {
        ZoomMode::Auto => fit_w.min(AUTO_MAX),
        ZoomMode::FitWidth => fit_w,
        ZoomMode::FitPage => fit_w.min(fit_h),
        ZoomMode::Fixed(z) => z,
    };
    z.clamp(ZOOM_MIN, ZOOM_MAX)
}

pub fn zoom_in(z: f32) -> f32 {
    ZOOM_STEPS.iter().copied().find(|&s| s > z + 0.001).unwrap_or(ZOOM_MAX)
}

pub fn zoom_out(z: f32) -> f32 {
    ZOOM_STEPS.iter().rev().copied().find(|&s| s < z - 0.001).unwrap_or(ZOOM_MIN)
}

/// Pixels of the biggest picture of a page (128 MB): enlarged further, a page gets a little soft.
const MAX_PIXELS: f32 = 32.0 * 1024.0 * 1024.0;

/// The size of the picture for a page shown `shown` logical pixels wide and high, in device
/// pixels. Neither side goes past `max_side`, the biggest the graphics card takes: a very long
/// page keeps its proportions and gets fewer pixels.
pub fn picture_size(shown: [f32; 2], pixels_per_point: f32, max_side: usize) -> [u32; 2] {
    let max = max_side.max(1) as f32;
    let [w, h] = shown.map(|v| if v.is_finite() { (v * pixels_per_point).max(1.0) } else { 1.0 });
    let k = (max / w).min(max / h).min((MAX_PIXELS / w / h).sqrt()).min(1.0);
    [w, h].map(|v| (v * k).round().clamp(1.0, max) as u32)
}

/// Whether a bitmap rendered `have` pixels wide is close enough to `want` to keep it.
pub fn sharp_enough(have: u32, want: u32) -> bool {
    let (h, w) = (have as f32, want as f32);
    h >= w * 0.95 && h <= w * 1.6
}

/// A page turned `q` quarter turns clockwise (0 to 3): a point of the page, as fractions of
/// its width and height (y down), where it shows.
pub fn turn_pt(q: u8, [x, y]: [f32; 2]) -> [f32; 2] {
    match q % 4 {
        1 => [1.0 - y, x],
        2 => [1.0 - x, 1.0 - y],
        3 => [y, 1.0 - x],
        _ => [x, y],
    }
}

/// The other way: a point shown, back to the page.
pub fn unturn_pt(q: u8, p: [f32; 2]) -> [f32; 2] {
    turn_pt((4 - q % 4) % 4, p)
}

/// A box of the page, [x0, y0, x1, y1] in fractions, where it shows.
pub fn turn_rect(q: u8, r: [f32; 4]) -> [f32; 4] {
    let a = turn_pt(q, [r[0], r[1]]);
    let b = turn_pt(q, [r[2], r[3]]);
    [a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])]
}

/// Width and height of a page once turned.
pub fn turn_size(q: u8, [w, h]: [f32; 2]) -> [f32; 2] {
    if q % 2 == 1 { [h, w] } else { [w, h] }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A4: [f32; 2] = [595.0, 842.0];

    #[test]
    fn pages_stack_with_gaps_and_margins() {
        let l = layout(&[A4, A4], 1.0, Spread::Single);
        let h = 842.0 * PX_PER_PT;
        assert_eq!(l.tops[0], MARGIN);
        assert!((l.tops[1] - (MARGIN + h + PAGE_GAP)).abs() < 0.01);
        assert!((l.total_height - (2.0 * MARGIN + 2.0 * h + PAGE_GAP)).abs() < 0.01);
    }

    #[test]
    fn visible_pages_follow_the_view() {
        let l = layout(&[A4; 10], 1.0, Spread::Single);
        let h = l.sizes[0][1] + PAGE_GAP;
        assert_eq!(l.visible(0.0, 100.0, 0), 0..1);
        assert_eq!(l.visible(h * 3.5, h, 0), 3..5);
        assert_eq!(l.visible(h * 3.5, h, 1), 2..6);
        assert_eq!(l.visible(h * 9.9, h * 5.0, 2), 7..10);
        assert_eq!(layout(&[], 1.0, Spread::Single).visible(0.0, 100.0, 1), 0..0);
    }

    #[test]
    fn current_page_is_under_the_first_third() {
        let l = layout(&[A4; 5], 1.0, Spread::Single);
        let h = l.sizes[0][1] + PAGE_GAP;
        assert_eq!(l.current_page(0.0, 900.0), 0);
        assert_eq!(l.current_page(h * 2.0, 900.0), 2);
        assert_eq!(l.current_page(h * 2.0 - 200.0, 900.0), 2);
    }

    #[test]
    fn anchor_survives_a_zoom_change() {
        let small = layout(&[A4; 5], 1.0, Spread::Single);
        let big = layout(&[A4; 5], 2.0, Spread::Single);
        let y = small.tops[3] + small.sizes[3][1] * 0.25;
        let a = small.anchor(y);
        assert_eq!(a.0, 3);
        let y2 = big.anchor_to_y(a);
        assert!((y2 - (big.tops[3] + big.sizes[3][1] * 0.25)).abs() < 0.01);
    }

    #[test]
    fn auto_zoom_fits_width_but_caps() {
        // narrow window: fit to width
        let z = resolve_zoom(ZoomMode::Auto, &[A4], Spread::Single, [400.0, 900.0]);
        assert!((z - (400.0 - 2.0 * MARGIN) / (595.0 * PX_PER_PT)).abs() < 0.001);
        // very wide window: capped
        assert_eq!(resolve_zoom(ZoomMode::Auto, &[A4], Spread::Single, [3000.0, 900.0]), AUTO_MAX);
        // fit page takes the height into account
        let fp = resolve_zoom(ZoomMode::FitPage, &[A4], Spread::Single, [3000.0, 900.0]);
        assert!((fp - (900.0 - 2.0 * MARGIN) / (842.0 * PX_PER_PT)).abs() < 0.001);
        assert_eq!(resolve_zoom(ZoomMode::Fixed(1.5), &[A4], Spread::Single, [10.0, 10.0]), 1.5);
    }

    #[test]
    fn zoom_steps_go_up_and_down() {
        assert_eq!(zoom_in(1.0), 1.1);
        assert_eq!(zoom_out(1.0), 0.9);
        assert_eq!(zoom_in(1.17), 1.25);
        assert_eq!(zoom_out(1.17), 1.1);
        assert_eq!(zoom_in(5.0), ZOOM_MAX);
        assert_eq!(zoom_out(0.25), ZOOM_MIN);
    }

    #[test]
    fn rerender_only_when_blurry_or_far_too_big() {
        assert!(sharp_enough(1000, 1000));
        assert!(sharp_enough(980, 1000));
        assert!(!sharp_enough(800, 1000));
        assert!(!sharp_enough(2000, 1000));
    }

    #[test]
    fn a_picture_never_goes_past_what_the_card_takes() {
        assert_eq!(picture_size([500.0, 700.0], 1.5, 16384), [750, 1050]);
        // a page 200 inches long, as wide as the window: both sides shrink together
        let [w, h] = picture_size([800.0, 19200.0], 1.5, 16384);
        assert_eq!(h, 16384);
        assert!((w as f32 / h as f32 - 800.0 / 19200.0).abs() < 0.001, "{w}");
        // a thread of a page keeps at least a pixel
        assert_eq!(picture_size([0.01, 100_000.0], 1.0, 2048), [1, 2048]);
        assert_eq!(picture_size([f32::NAN, 100.0], 1.0, 2048), [1, 100]);
        // enlarged a lot: no more than 128 MB
        let [w, h] = picture_size([6400.0, 9000.0], 2.0, 16384);
        assert!(w as usize * h as usize * 4 <= 129 << 20, "{w} {h}");
    }

    #[test]
    fn turning_a_page() {
        // the top left corner goes to the top right after a quarter turn clockwise
        assert_eq!(turn_pt(1, [0.0, 0.0]), [1.0, 0.0]);
        assert_eq!(turn_pt(2, [0.0, 0.0]), [1.0, 1.0]);
        assert_eq!(turn_pt(3, [0.0, 0.0]), [0.0, 1.0]);
        for q in 0..4 {
            let p = [0.2, 0.7];
            let back = unturn_pt(q, turn_pt(q, p));
            assert!((back[0] - p[0]).abs() < 1e-6 && (back[1] - p[1]).abs() < 1e-6);
        }
        // a line of text at the top of the page ends up on the right edge, standing up
        assert_eq!(turn_rect(1, [0.1, 0.0, 0.9, 0.1]), [0.9, 0.1, 1.0, 0.9]);
        assert_eq!(turn_size(1, [595.0, 842.0]), [842.0, 595.0]);
        assert_eq!(turn_size(2, [595.0, 842.0]), [595.0, 842.0]);
    }

    #[test]
    fn facing_pages_as_in_a_book() {
        let l = layout(&[A4; 6], 1.0, Spread::Book);
        // 1 alone on the right, 2-3, 4-5, 6 alone on the left
        assert_eq!((l.row(0), l.row(1), l.row(2), l.row(4), l.row(5)), (0..1, 1..3, 1..3, 3..5, 5..6));
        assert!(l.lefts[0] > 0.0 && l.lefts[2] > 0.0, "odd pages are on the right");
        assert!(l.lefts[1] < 0.0 && l.lefts[5] < 0.0, "even pages are on the left");
        assert_eq!(l.tops[1], l.tops[2]);
        assert!(l.tops[3] > l.tops[2] + l.sizes[2][1]);
        // the point under the mouse, on each side of the middle
        let y = l.tops[1] + 10.0;
        assert_eq!((l.page_at(-50.0, y), l.page_at(50.0, y), l.page_at(-50.0, l.tops[0] + 10.0)), (1, 2, 0));
        // both pages of a row are on screen
        assert_eq!(l.visible(y, 100.0, 0), 1..3);
        assert_eq!(l.anchor(y).0, 1);
    }

    #[test]
    fn facing_pages_from_the_first() {
        let l = layout(&[A4; 5], 1.0, Spread::Pairs);
        assert_eq!((l.row(0), l.row(3), l.row(4)), (0..2, 2..4, 4..5));
        assert!(l.lefts[0] < 0.0 && l.lefts[1] > 0.0);
        // a document of one page stays in the middle
        assert_eq!(layout(&[A4], 1.0, Spread::Book), layout(&[A4], 1.0, Spread::Single));
    }

    #[test]
    fn stepping_goes_row_by_row() {
        let l = layout(&[A4; 6], 1.0, Spread::Book);
        // from 2 or 3, on to 4
        assert_eq!((l.step(0, true), l.step(1, true), l.step(2, true), l.step(5, true)), (1, 3, 3, 5));
        assert_eq!((l.step(4, false), l.step(1, false), l.step(0, false)), (1, 0, 0));
        let s = layout(&[A4; 3], 1.0, Spread::Single);
        assert_eq!((s.step(0, true), s.step(2, true), s.step(2, false)), (1, 2, 1));
    }

    #[test]
    fn two_pages_fit_the_width() {
        let view = [1000.0, 900.0];
        let z = resolve_zoom(ZoomMode::FitWidth, &[A4; 4], Spread::Book, view);
        assert!((layout(&[A4; 4], z, Spread::Book).total_width - view[0]).abs() < 0.01);
    }

    #[test]
    fn a_wide_page_facing_a_tall_one_does_not_overlap_the_next_row() {
        let l = layout(&[A4, [842.0, 595.0], A4, A4], 1.0, Spread::Pairs);
        assert!(l.tops[2] >= l.tops[0] + l.sizes[0][1]);
    }
}
