//! Has the file of an open document changed since it was read?

use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

/// Two looks closer than this say nothing about whether the file is still being written.
const SETTLED: Duration = Duration::from_secs(1);

/// What tells one version of a file from another.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Stamp {
    pub size: u64,
    pub modified: Option<SystemTime>,
}

impl Stamp {
    pub fn of(m: &std::fs::Metadata) -> Self {
        Self { size: m.len(), modified: m.modified().ok() }
    }

    /// None: the file cannot be read, gone for instance.
    pub fn read(path: &Path) -> Option<Self> {
        std::fs::metadata(path).ok().map(|m| Self::of(&m))
    }
}

#[derive(Default)]
pub struct Watch {
    /// The version being read, or the one the reader said to ignore.
    known: Option<Stamp>,
    /// What the last look has found.
    last: Option<Stamp>,
    /// Since when the looks have found that same version.
    since: Option<Instant>,
    changed: bool,
    /// A look is under way. A drive that is gone takes its time: no second one meanwhile.
    pub looking: bool,
}

impl Watch {
    /// The document is read from this version.
    pub fn read(&mut self, stamp: Stamp) {
        (self.known, self.last, self.since, self.changed) = (Some(stamp), Some(stamp), None, false);
    }

    /// What a look has found at `at`. A new version counts once it has not moved for a while and
    /// nobody holds the file to write in it. An empty file is one that has just been started.
    pub fn saw(&mut self, now: Option<Stamp>, written: bool, at: Instant) {
        self.looking = false;
        let now = now.filter(|s| s.size > 0);
        if now != self.last || self.since.is_none() {
            self.since = Some(at);
        }
        let settled = self.since.is_some_and(|s| at.duration_since(s) >= SETTLED);
        self.changed = self.known.is_some() && now.is_some() && now != self.known && settled && !written;
        self.last = now;
    }

    /// A version other than the one read, already found by the look before: the only case where
    /// it is worth asking whether the file is still being written.
    pub fn waiting_for(&self) -> Option<Stamp> {
        self.last.filter(|_| self.last != self.known && !self.changed)
    }

    /// There is a new version, the reader has to say what to do.
    pub fn changed(&self) -> bool {
        self.changed
    }

    /// Something has moved, the next look will tell.
    pub fn unsettled(&self) -> bool {
        self.known.is_some() && self.last.is_some() && self.last != self.known && !self.changed
    }

    /// The reader keeps the version on screen: silence until the next change.
    pub fn ignore(&mut self) {
        (self.known, self.changed) = (self.last, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn stamp(size: u64, secs: u64) -> Option<Stamp> {
        Some(Stamp { size, modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(secs)) })
    }

    fn reading(size: u64, secs: u64) -> Watch {
        let mut w = Watch::default();
        w.read(stamp(size, secs).unwrap());
        w
    }

    /// A look long enough after the one before, nobody writing.
    fn look(w: &mut Watch, now: Option<Stamp>) {
        let at = w.since.unwrap_or_else(Instant::now) + SETTLED;
        w.saw(now, false, at);
    }

    #[test]
    fn a_file_still_held_by_its_writer_is_not_whole() {
        let mut w = reading(100, 1);
        look(&mut w, stamp(40, 2));
        // the writer pauses: nothing moves, but it is not done
        let at = Instant::now() + SETTLED * 5;
        w.saw(stamp(40, 2), true, at);
        assert!(!w.changed() && w.unsettled());
        w.saw(stamp(40, 2), false, at + SETTLED);
        assert!(w.changed());
    }

    #[test]
    fn two_looks_too_close_do_not_count() {
        let mut w = reading(100, 1);
        let start = Instant::now();
        w.saw(stamp(40, 2), false, start);
        w.saw(stamp(40, 2), false, start + Duration::from_millis(200));
        assert!(!w.changed() && w.unsettled());
        w.saw(stamp(40, 2), false, start + SETTLED);
        assert!(w.changed());
    }

    #[test]
    fn the_same_file_says_nothing() {
        let mut w = reading(100, 1);
        look(&mut w, stamp(100, 1));
        look(&mut w, stamp(100, 1));
        assert!(!w.changed() && !w.unsettled());
    }

    #[test]
    fn a_new_version_counts_once_it_is_whole() {
        let mut w = reading(100, 1);
        look(&mut w, stamp(0, 2));
        assert!(!w.changed());
        look(&mut w, stamp(40, 3));
        assert!(!w.changed() && w.unsettled());
        look(&mut w, stamp(90, 4));
        assert!(!w.changed());
        look(&mut w, stamp(90, 4));
        assert!(w.changed() && !w.unsettled());
        // written again while the question is on screen
        look(&mut w, stamp(95, 5));
        assert!(!w.changed());
        look(&mut w, stamp(95, 5));
        assert!(w.changed());
    }

    #[test]
    fn the_same_size_at_another_time_is_a_change() {
        let mut w = reading(100, 1);
        look(&mut w, stamp(100, 2));
        look(&mut w, stamp(100, 2));
        assert!(w.changed());
    }

    #[test]
    fn a_file_gone_is_not_a_change_and_may_come_back() {
        let mut w = reading(100, 1);
        look(&mut w, None);
        look(&mut w, None);
        // no hurry to look for a file that is not there
        assert!(!w.changed() && !w.unsettled());
        look(&mut w, stamp(100, 1));
        assert!(!w.changed() && !w.unsettled());
        look(&mut w, None);
        look(&mut w, stamp(80, 9));
        look(&mut w, stamp(80, 9));
        assert!(w.changed());
    }

    #[test]
    fn an_ignored_version_is_not_asked_about_again_but_the_next_one_is() {
        let mut w = reading(100, 1);
        look(&mut w, stamp(90, 2));
        look(&mut w, stamp(90, 2));
        w.ignore();
        look(&mut w, stamp(90, 2));
        assert!(!w.changed());
        look(&mut w, stamp(70, 3));
        look(&mut w, stamp(70, 3));
        assert!(w.changed());
    }

    #[test]
    fn a_file_never_read_is_not_watched() {
        let mut w = Watch::default();
        look(&mut w, stamp(90, 2));
        look(&mut w, stamp(90, 2));
        assert!(!w.changed() && !w.unsettled());
    }
}
