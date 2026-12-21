//! Where the tabs sit in the title bar: as wide as fits, never too narrow to be read and
//! clicked. When they no longer fit, the row scrolls.

pub const WIDEST: f32 = 240.0;
/// Room for the icon, a few letters and the close button.
pub const NARROWEST: f32 = 130.0;

/// The width of each of `n` tabs in `room`.
pub fn width(n: usize, room: f32) -> f32 {
    (room / n.max(1) as f32).clamp(NARROWEST, WIDEST)
}

/// `scroll` kept within the row.
pub fn clamp(scroll: f32, n: usize, room: f32) -> f32 {
    scroll.clamp(0.0, (n as f32 * width(n, room) - room).max(0.0))
}

/// The scroll that shows tab `i` whole, as near as possible to the present one.
pub fn show(scroll: f32, i: usize, n: usize, room: f32) -> f32 {
    let w = width(n, room);
    let left = i as f32 * w;
    clamp(scroll.min(left).max(left + w - room), n, room)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn few_tabs_stay_put() {
        assert_eq!(width(2, 900.0), WIDEST);
        assert_eq!(width(6, 900.0), 150.0);
        assert_eq!(show(0.0, 5, 6, 900.0), 0.0);
        assert_eq!(clamp(500.0, 6, 900.0), 0.0);
        assert_eq!(width(0, 900.0), WIDEST);
    }

    #[test]
    fn many_tabs_stay_wide_enough_and_scroll() {
        // 30 tabs used to be 30 px wide: the close button covered half of each
        assert_eq!(width(30, 900.0), NARROWEST);
        // the last one, then the first one
        let s = show(0.0, 29, 30, 900.0);
        assert_eq!(s, 30.0 * NARROWEST - 900.0);
        assert_eq!(show(s, 0, 30, 900.0), 0.0);
        // already in sight: nothing moves
        assert_eq!(show(s, 25, 30, 900.0), s);
        // tabs closed: no empty room at the end
        assert_eq!(clamp(s, 9, 900.0), 9.0 * NARROWEST - 900.0);
    }
}
