//! The PDFs handed over by other rustyPDF processes, from the thread that receives them to the
//! window. Open from the start, before there is a window, until it closes.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};

type Wake = Box<dyn Fn() + Send + Sync>;

/// The side of the thread that receives.
#[derive(Clone)]
pub struct Slot {
    /// Whether the window still takes PDFs. Held while sending: none can slip in after.
    open: Arc<Mutex<bool>>,
    tx: Sender<Vec<PathBuf>>,
    wake: Arc<OnceLock<Wake>>,
}

/// The side of the window.
pub struct Inbox {
    slot: Slot,
    rx: Receiver<Vec<PathBuf>>,
}

pub fn inbox() -> (Slot, Inbox) {
    let (tx, rx) = mpsc::channel();
    let slot = Slot { open: Arc::new(Mutex::new(true)), tx, wake: Arc::default() };
    (slot.clone(), Inbox { slot, rx })
}

impl Slot {
    /// False when the window is closing: the paths are not taken.
    pub fn put(&self, paths: Vec<PathBuf>) -> bool {
        let open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        let taken = *open && self.tx.send(paths).is_ok();
        drop(open);
        // before there is a window, its first frame finds them
        if taken && let Some(wake) = self.wake.get() {
            wake();
        }
        taken
    }
}

impl Inbox {
    /// `wake` is called after each delivery from now on.
    pub fn wake_with(&self, wake: impl Fn() + Send + Sync + 'static) {
        let _ = self.slot.wake.set(Box::new(wake));
    }

    pub fn take(&self) -> Option<Vec<PathBuf>> {
        self.rx.try_recv().ok()
    }

    /// Opens or closes it. What came before it closed is still there to take.
    pub fn set_open(&self, open: bool) {
        *self.slot.open.lock().unwrap_or_else(|e| e.into_inner()) = open;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn nothing_is_taken_once_closed() {
        let (slot, inbox) = inbox();
        assert!(slot.put(vec!["a.pdf".into()]));
        inbox.set_open(false);
        assert!(!slot.put(vec!["b.pdf".into()]));
        assert_eq!(inbox.take(), Some(vec!["a.pdf".into()]));
        assert_eq!(inbox.take(), None);
        // the window stays after all
        inbox.set_open(true);
        assert!(slot.put(vec!["c.pdf".into()]));
        assert_eq!(inbox.take(), Some(vec!["c.pdf".into()]));
        // the window is gone
        drop(inbox);
        assert!(!slot.put(vec!["d.pdf".into()]));
    }

    #[test]
    fn pdfs_arrive_before_the_window_and_wake_it_after() {
        let (slot, inbox) = inbox();
        assert!(slot.put(vec!["early.pdf".into()]));
        let woken = Arc::new(AtomicUsize::new(0));
        let w = woken.clone();
        inbox.wake_with(move || {
            w.fetch_add(1, Ordering::SeqCst);
        });
        assert!(slot.put(vec!["late.pdf".into()]));
        assert_eq!(woken.load(Ordering::SeqCst), 1);
        assert_eq!(inbox.take(), Some(vec!["early.pdf".into()]));
        assert_eq!(inbox.take(), Some(vec!["late.pdf".into()]));
    }
}
