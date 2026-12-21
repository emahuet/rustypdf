//! Search results and how to move through them. Pure data, no Pdfium, so it is tested on its own.

/// One match: the page it is on and the boxes covering it (several when it spans lines),
/// each as [left, top, right, bottom] fractions of the page, from its top-left corner.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub page: usize,
    pub rects: Vec<[f32; 4]>,
}

/// Turns a box in PDF points (origin at the bottom left, y going up) into fractions of a
/// page `w` x `h` points, origin at the top left.
pub fn to_fractions(left: f32, bottom: f32, right: f32, top: f32, w: f32, h: f32) -> [f32; 4] {
    let (w, h) = (w.max(1.0), h.max(1.0));
    let f = |v: f32| v.clamp(0.0, 1.0);
    [f(left / w), f(1.0 - top / h), f(right / w), f(1.0 - bottom / h)]
}

/// The match to show first: the first one on `page` or after it, else the very first.
pub fn first_from(hits: &[Hit], page: usize) -> Option<usize> {
    if hits.is_empty() {
        return None;
    }
    Some(hits.iter().position(|h| h.page >= page).unwrap_or(0))
}

/// The next (or previous) match, going round at the ends.
pub fn step(current: Option<usize>, count: usize, forward: bool) -> Option<usize> {
    if count == 0 {
        return None;
    }
    Some(match (current, forward) {
        (None, true) => 0,
        (None, false) => count - 1,
        (Some(i), true) => (i + 1) % count,
        (Some(i), false) => (i + count - 1) % count,
    })
}

/// The matches on one page (hits come sorted by page).
pub fn on_page(hits: &[Hit], page: usize) -> std::ops::Range<usize> {
    let start = hits.partition_point(|h| h.page < page);
    let end = hits.partition_point(|h| h.page <= page);
    start..end
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(page: usize) -> Hit {
        Hit { page, rects: vec![[0.0, 0.0, 0.1, 0.1]] }
    }

    #[test]
    fn boxes_flip_to_top_left_fractions() {
        // a word near the top left of an A4 page
        let r = to_fractions(59.5, 800.0, 119.0, 821.0, 595.0, 842.0);
        assert!((r[0] - 0.1).abs() < 0.001);
        assert!((r[1] - (1.0 - 821.0 / 842.0)).abs() < 0.001);
        assert!((r[2] - 0.2).abs() < 0.001);
        assert!((r[3] - (1.0 - 800.0 / 842.0)).abs() < 0.001);
        // outside the page: kept on it
        assert_eq!(to_fractions(-5.0, -5.0, 700.0, 900.0, 595.0, 842.0), [0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn first_match_is_from_the_page_being_read() {
        let hits = vec![hit(0), hit(3), hit(3), hit(8)];
        assert_eq!(first_from(&hits, 0), Some(0));
        assert_eq!(first_from(&hits, 2), Some(1));
        assert_eq!(first_from(&hits, 8), Some(3));
        // past the last match: back to the start
        assert_eq!(first_from(&hits, 9), Some(0));
        assert_eq!(first_from(&[], 0), None);
    }

    #[test]
    fn stepping_goes_round() {
        assert_eq!(step(Some(2), 3, true), Some(0));
        assert_eq!(step(Some(0), 3, false), Some(2));
        assert_eq!(step(Some(1), 3, true), Some(2));
        assert_eq!(step(None, 3, false), Some(2));
        assert_eq!(step(None, 0, true), None);
    }

    #[test]
    fn matches_of_one_page() {
        let hits = vec![hit(0), hit(3), hit(3), hit(8)];
        assert_eq!(on_page(&hits, 3), 1..3);
        assert_eq!(on_page(&hits, 5), 3..3);
        assert_eq!(on_page(&hits, 8), 3..4);
    }
}
