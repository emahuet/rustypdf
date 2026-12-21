//! The document's outline (its table of contents): the entries, which ones are shown when
//! some are folded, and the one being read. Pure data, tested on its own.

use std::collections::HashSet;

use crate::links::Target;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub title: String,
    /// 0 for a top entry, 1 for its children...
    pub level: usize,
    pub target: Option<Target>,
}

pub fn has_children(e: &[Entry], i: usize) -> bool {
    e.get(i + 1).is_some_and(|n| n.level > e[i].level)
}

/// The entries to show, in order: the children of a folded entry are left out.
pub fn visible(e: &[Entry], folded: &HashSet<usize>) -> Vec<usize> {
    let mut out = Vec::new();
    let mut hide_below: Option<usize> = None;
    for (i, x) in e.iter().enumerate() {
        if let Some(l) = hide_below {
            if x.level > l {
                continue;
            }
            hide_below = None;
        }
        out.push(i);
        if folded.contains(&i) && has_children(e, i) {
            hide_below = Some(x.level);
        }
    }
    out
}

/// Folded at first: nothing for a short outline, every entry with children for a long one.
pub fn first_folded(e: &[Entry]) -> HashSet<usize> {
    if e.len() <= 25 {
        return HashSet::new();
    }
    (0..e.len()).filter(|&i| has_children(e, i)).collect()
}

/// The entry being read: the last one pointing at or before (`page`, `frac` of its height).
pub fn current(e: &[Entry], page: usize, frac: f32) -> Option<usize> {
    let mut best = None;
    for (i, x) in e.iter().enumerate() {
        if let Some(Target::Page { page: p, top }) = &x.target {
            let t = top.unwrap_or(0.0);
            if *p < page || (*p == page && t <= frac + 0.001) {
                best = Some(i);
            }
        }
    }
    best
}

/// Entry `i`, or the closest of its parents that is shown (its own line is folded away).
pub fn shown(e: &[Entry], rows: &[usize], i: usize) -> Option<usize> {
    let mut i = i;
    loop {
        if rows.contains(&i) {
            return Some(i);
        }
        let level = e[i].level;
        i = (0..i).rev().find(|&j| e[j].level < level)?;
    }
}

/// The entry after (or before) `cur` among the shown ones, skipping those that go nowhere.
/// With nothing lit yet, the first entry going down.
pub fn step(e: &[Entry], rows: &[usize], cur: Option<usize>, down: bool) -> Option<usize> {
    let goes = |i: &usize| matches!(e[*i].target, Some(Target::Page { .. }));
    let k = cur.and_then(|c| rows.iter().position(|&r| r == c));
    match (k, down) {
        (Some(k), true) => rows[k + 1..].iter().copied().find(|i| goes(i)),
        (Some(k), false) => rows[..k].iter().rev().copied().find(|i| goes(i)),
        (None, true) => rows.iter().copied().find(|i| goes(i)),
        (None, false) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(level: usize, page: usize, top: f32) -> Entry {
        Entry { title: format!("{level}-{page}"), level, target: Some(Target::Page { page, top: Some(top) }) }
    }

    /// 0 Intro (p1) / 1 Partie A (p2) / 2 A.1 (p2, mid) / 3 A.2 (p3) / 4 Partie B (p5)
    fn sample() -> Vec<Entry> {
        vec![entry(0, 0, 0.0), entry(0, 1, 0.0), entry(1, 1, 0.5), entry(1, 2, 0.0), entry(0, 4, 0.0)]
    }

    #[test]
    fn folding_hides_the_children() {
        let e = sample();
        assert_eq!(visible(&e, &HashSet::new()), vec![0, 1, 2, 3, 4]);
        assert_eq!(visible(&e, &HashSet::from([1])), vec![0, 1, 4]);
        // folding an entry without children changes nothing
        assert_eq!(visible(&e, &HashSet::from([0])), vec![0, 1, 2, 3, 4]);
        assert!(has_children(&e, 1) && !has_children(&e, 2));
    }

    #[test]
    fn long_outlines_start_folded() {
        assert!(first_folded(&sample()).is_empty());
        let long: Vec<Entry> = (0..30).map(|i| entry(i % 2, i, 0.0)).collect();
        assert!(first_folded(&long).contains(&0) && !first_folded(&long).contains(&1));
    }

    #[test]
    fn the_entry_being_read() {
        let e = sample();
        assert_eq!(current(&e, 0, 0.3), Some(0));
        // page 2, above A.1: Partie A; below: A.1
        assert_eq!(current(&e, 1, 0.2), Some(1));
        assert_eq!(current(&e, 1, 0.6), Some(2));
        assert_eq!(current(&e, 3, 0.0), Some(3));
        assert_eq!(current(&e, 9, 0.0), Some(4));
        assert_eq!(current(&[], 0, 0.0), None);
    }

    #[test]
    fn a_folded_entry_shows_through_its_parent() {
        let e = sample();
        let rows = visible(&e, &HashSet::from([1]));
        assert_eq!(shown(&e, &rows, 3), Some(1));
        assert_eq!(shown(&e, &rows, 4), Some(4));
    }

    #[test]
    fn arrows_walk_the_shown_entries() {
        let mut e = sample();
        let rows = visible(&e, &HashSet::new());
        assert_eq!(step(&e, &rows, Some(1), true), Some(2));
        assert_eq!(step(&e, &rows, Some(1), false), Some(0));
        assert_eq!(step(&e, &rows, Some(4), true), None);
        assert_eq!(step(&e, &rows, Some(0), false), None);
        assert_eq!(step(&e, &rows, None, true), Some(0));
        // a folded part is jumped over
        let folded = visible(&e, &HashSet::from([1]));
        assert_eq!(step(&e, &folded, Some(1), true), Some(4));
        // an entry that goes nowhere is skipped
        e[2].target = None;
        assert_eq!(step(&e, &rows, Some(1), true), Some(3));
    }
}
