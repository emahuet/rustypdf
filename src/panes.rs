//! Two documents side by side: which one is on which side, and what happens when a tab is
//! picked, closed or put beside. The active document is the window's active tab; this only
//! knows about the other one. Pure logic, tested on its own.

use crate::engine::DocId;

/// The share of the width a pane can be brought down to.
const MIN_RATIO: f32 = 0.2;

#[derive(Debug, PartialEq)]
pub struct Panes {
    /// The document shown beside the active one.
    pub other: Option<DocId>,
    active_right: bool,
    /// The left pane's share of the width.
    pub ratio: f32,
}

impl Default for Panes {
    fn default() -> Self {
        Self { other: None, active_right: false, ratio: 0.5 }
    }
}

impl Panes {
    /// The documents on the left and on the right.
    pub fn sides(&self, active: DocId) -> Option<(DocId, DocId)> {
        let other = self.other?;
        Some(if self.active_right { (other, active) } else { (active, other) })
    }

    /// Puts `id` beside the active document: on the right, or in place of the one that was there.
    pub fn show(&mut self, active: DocId, id: DocId) {
        if id == active {
            return;
        }
        if self.other.is_none() {
            self.active_right = false;
        }
        self.other = Some(id);
    }

    /// `id` becomes the active document. Each stays on its side when it was already shown;
    /// otherwise it takes the place of the active one.
    pub fn activate(&mut self, active: DocId, id: DocId) {
        if self.other == Some(id) {
            self.other = Some(active);
            self.active_right = !self.active_right;
        }
    }

    /// `id` leaves the window (its pane or its tab is closed). Returns the document to make
    /// active, when the active one was leaving and another was beside.
    pub fn leave(&mut self, active: DocId, id: DocId) -> Option<DocId> {
        if self.other == Some(id) {
            self.other = None;
            None
        } else if id == active {
            self.other.take()
        } else {
            None
        }
    }

    /// The separation was dragged to `x`, 0 on the left and 1 on the right.
    pub fn drag_to(&mut self, x: f32) {
        self.ratio = x.clamp(MIN_RATIO, 1.0 - MIN_RATIO);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_goes_to_the_right() {
        let mut p = Panes::default();
        assert_eq!(p.sides(1), None);
        p.show(1, 1);
        assert_eq!(p.sides(1), None, "not beside itself");
        p.show(1, 2);
        assert_eq!(p.sides(1), Some((1, 2)));
        // another one takes its place
        p.show(1, 3);
        assert_eq!(p.sides(1), Some((1, 3)));
    }

    #[test]
    fn a_click_changes_the_active_one_not_the_sides() {
        let mut p = Panes::default();
        p.show(1, 2);
        p.activate(1, 2);
        assert_eq!(p.sides(2), Some((1, 2)));
        // a third tab takes the active pane, here the right one
        p.activate(2, 3);
        assert_eq!(p.sides(3), Some((1, 3)));
        p.activate(3, 1);
        assert_eq!(p.sides(1), Some((1, 3)));
    }

    #[test]
    fn closing_a_side_leaves_the_other_alone() {
        let mut p = Panes::default();
        p.show(1, 2);
        assert_eq!(p.leave(1, 2), None);
        assert_eq!(p.sides(1), None);
        p.show(1, 2);
        assert_eq!(p.leave(1, 1), Some(2), "the other one becomes active");
        assert_eq!(p.sides(2), None);
        // a tab that is not on screen changes nothing
        p.show(2, 3);
        assert_eq!(p.leave(2, 9), None);
        assert_eq!(p.sides(2), Some((2, 3)));
        // after a pair where the active one was on the right, a new one still goes to the right
        p.activate(2, 3);
        p.leave(3, 2);
        p.show(3, 4);
        assert_eq!(p.sides(3), Some((3, 4)));
    }

    #[test]
    fn the_separation_leaves_room_on_both_sides() {
        let mut p = Panes::default();
        p.drag_to(0.02);
        assert_eq!(p.ratio, MIN_RATIO);
        p.drag_to(0.7);
        assert_eq!(p.ratio, 0.7);
    }
}
