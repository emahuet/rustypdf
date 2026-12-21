//! Closing the window while a document is on its way to the printer: it waits for the last page,
//! unless asked to close a second time.

use std::time::{Duration, Instant};

/// The same request may be seen twice in a row: that is not a second one.
const SAME: Duration = Duration::from_millis(300);

#[derive(Default)]
pub struct Leaving(Option<Instant>);

impl Leaving {
    /// The window is asked to close. True when it has to wait.
    pub fn asked(&mut self, now: Instant, printing: usize) -> bool {
        let first = *self.0.get_or_insert(now);
        printing > 0 && now.duration_since(first) < SAME
    }

    /// The window stays after all: a PDF was opened, or there is an error to read.
    pub fn cancel(&mut self) {
        self.0 = None;
    }

    pub fn waiting(&self) -> bool {
        self.0.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_waits_for_the_printer_and_gives_way_the_second_time() {
        let t = Instant::now();
        let mut l = Leaving::default();
        assert!(l.asked(t, 1));
        assert!(l.waiting());
        assert!(l.asked(t + Duration::from_millis(20), 1));
        assert!(!l.asked(t + Duration::from_secs(5), 1));
        // nothing to print: at once
        assert!(!Leaving::default().asked(t, 0));
    }

    #[test]
    fn once_cancelled_it_waits_again() {
        let t = Instant::now();
        let mut l = Leaving::default();
        assert!(l.asked(t, 1));
        l.cancel();
        assert!(!l.waiting());
        assert!(l.asked(t + Duration::from_secs(5), 1));
    }
}
