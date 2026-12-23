//! Questions to the disk, asked away from the window: a network drive that is gone answers after
//! half a minute, and the window must not wait for it.

use std::collections::HashMap;
use std::io::{self, Read};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::engine::DocId;
use crate::folder;
use crate::lang::trf;
use crate::watch::Stamp;

pub enum Answer {
    /// The recent documents that are still there. Not `over`: some drives have not answered yet.
    Recent { found: Vec<PathBuf>, over: bool },
    /// A document to open.
    File { doc: DocId, found: Result<Found, String> },
    /// The version of an open document now on disk; None when it is gone. `written`: another
    /// program holds it to write in it.
    Seen { doc: DocId, stamp: Option<Stamp>, written: bool },
    /// "Open the folder" found neither the file nor its folder.
    NoFolder,
}

/// A file that can be read: its version (with its size), and its real path (links and drive letters followed).
pub struct Found {
    pub stamp: Stamp,
    pub real: Option<PathBuf>,
    pub bytes: Option<Vec<u8>>,
}

/// Bigger files are not held in memory.
const HELD: u64 = 200 << 20;

/// The whole file, for the version on screen to stay whole when the file is written over. None
/// for a very big one: the engine reads it on disk as it goes.
pub fn bytes(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    if size > HELD {
        return Ok(None);
    }
    let mut out = Vec::with_capacity(size as usize);
    file.take(HELD).read_to_end(&mut out)?;
    Ok(Some(out))
}

/// Whether another program holds the file open to write in it: Windows then refuses to open it for
/// a reader that does not share the writing.
fn being_written(path: &Path) -> bool {
    const FILE_SHARE_READ: u32 = 1;
    const FILE_SHARE_DELETE: u32 = 4;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .open(path)
        .is_err_and(|e| e.raw_os_error() == Some(ERROR_SHARING_VIOLATION))
}

pub struct Disk {
    tx: Sender<Answer>,
    pub rx: Receiver<Answer>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Disk {
    /// `wake` is called after each answer so the window redraws.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        Self { tx, rx, wake: Arc::new(wake) }
    }

    /// `work` on a thread of its own, and its answer if it has one.
    fn ask(&self, work: impl FnOnce() -> Option<Answer> + Send + 'static) {
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            if let Some(a) = work() {
                let _ = tx.send(a);
                wake();
            }
        });
    }

    /// Whether the file can be read. Asked before the engine gets it: it has a single thread,
    /// that a dead drive would hold for every document.
    pub fn file(&self, doc: DocId, path: PathBuf) {
        self.ask(move || {
            let found = std::fs::File::open(&path)
                .and_then(|f| f.metadata())
                .and_then(|m| Ok(Found { stamp: Stamp::of(&m), real: path.canonicalize().ok(), bytes: bytes(&path)? }))
                .map_err(|e| trf!("Cannot read the file: {}", "Lecture impossible : {}", e));
            Some(Answer::File { doc, found })
        });
    }

    /// Looks whether the file of an open document has changed. `waiting_for`: the new version
    /// that has to be whole before it is spoken of.
    pub fn look(&self, doc: DocId, path: PathBuf, waiting_for: Option<Stamp>) {
        self.ask(move || {
            let stamp = Stamp::read(&path);
            // not at every look: while this lasts, nobody can open the file to write in it
            let written = stamp.is_some() && stamp == waiting_for && being_written(&path);
            Some(Answer::Seen { doc, stamp, written })
        });
    }

    /// Shows the file in the Explorer.
    pub fn show_folder(&self, path: PathBuf) {
        self.ask(move || (!folder::show(&path)).then_some(Answer::NoFolder));
    }

    /// The first `n` of `paths` that exist. Each drive is asked on a thread of its own: a dead
    /// one does not hide what is on the others.
    pub fn recent(&self, paths: Vec<PathBuf>, n: usize) {
        let drives = by_drive(paths);
        if drives.is_empty() {
            let _ = self.tx.send(Answer::Recent { found: Vec::new(), over: true });
            return;
        }
        let state = Arc::new(Mutex::new((drives.len(), Vec::new())));
        for drive in drives {
            let (tx, wake, state) = (self.tx.clone(), self.wake.clone(), state.clone());
            std::thread::spawn(move || {
                let got = existing(drive, n, Path::is_file, Duration::from_secs(1));
                let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
                state.0 -= 1;
                state.1.extend(got);
                state.1.sort();
                let found = state.1.iter().take(n).map(|(_, p)| p.clone()).collect();
                let _ = tx.send(Answer::Recent { found, over: state.0 == 0 });
                wake();
            });
        }
    }
}

/// The paths of each drive or network share, with their rank in the whole list.
fn by_drive(paths: Vec<PathBuf>) -> Vec<Vec<(usize, PathBuf)>> {
    let mut drives: HashMap<Option<String>, Vec<(usize, PathBuf)>> = HashMap::new();
    for (i, p) in paths.into_iter().enumerate() {
        drives.entry(root(&p)).or_default().push((i, p));
    }
    drives.into_values().collect()
}

/// The drive or the network share of a path.
fn root(p: &Path) -> Option<String> {
    match p.components().next() {
        Some(Component::Prefix(x)) => Some(x.as_os_str().to_string_lossy().to_lowercase()),
        _ => None,
    }
}

/// The first `n` paths of one drive that `there` finds. When it takes longer than `patience` to
/// say no, the drive is gone: no need to ask for the others.
fn existing(paths: Vec<(usize, PathBuf)>, n: usize, there: impl Fn(&Path) -> bool, patience: Duration) -> Vec<(usize, PathBuf)> {
    let mut out = Vec::new();
    for (i, p) in paths {
        if out.len() >= n {
            break;
        }
        let start = Instant::now();
        if there(&p) {
            out.push((i, p));
        } else if start.elapsed() > patience {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn each_drive_is_asked_on_its_own() {
        let paths = [r"\\nas\docs\a.pdf", r"C:\b.pdf", r"\\NAS\docs\c.pdf", r"c:\d.pdf"].map(PathBuf::from).to_vec();
        let mut drives: Vec<Vec<usize>> = by_drive(paths).into_iter().map(|d| d.into_iter().map(|(i, _)| i).collect()).collect();
        drives.sort();
        assert_eq!(drives, vec![vec![0, 2], vec![1, 3]]);
    }

    #[test]
    fn a_dead_drive_is_asked_only_once() {
        let paths: Vec<(usize, PathBuf)> = (0..500).map(|i| (i, PathBuf::from(format!(r"\\nas\docs\{i}.pdf")))).collect();
        let asked = Cell::new(0);
        let dead = |_: &Path| {
            asked.set(asked.get() + 1);
            std::thread::sleep(Duration::from_millis(60));
            false
        };
        assert!(existing(paths, 2, dead, Duration::from_millis(50)).is_empty());
        assert_eq!(asked.get(), 1);
    }

    #[test]
    fn files_gone_are_skipped_and_no_more_is_asked_than_needed() {
        let paths: Vec<(usize, PathBuf)> = ["gone", "b", "c", "d"].iter().enumerate().map(|(i, p)| (i, PathBuf::from(p))).collect();
        let there = |p: &Path| {
            assert_ne!(p, Path::new("d"));
            p != Path::new("gone")
        };
        let got = existing(paths, 2, there, Duration::from_secs(5));
        assert_eq!(got, vec![(1, PathBuf::from("b")), (2, PathBuf::from("c"))]);
    }

    #[test]
    fn a_file_is_looked_at_before_it_is_opened() {
        let path = std::env::temp_dir().join("rustypdf-test-there.pdf");
        std::fs::write(&path, "12345").unwrap();
        let disk = Disk::new(|| {});
        disk.file(3, path.clone());
        match disk.rx.recv_timeout(Duration::from_secs(10)).unwrap() {
            Answer::File { doc: 3, found: Ok(f) } => assert!(f.stamp.size == 5 && f.bytes.as_deref() == Some(b"12345") && f.real == path.canonicalize().ok()),
            _ => panic!("there"),
        }
        disk.file(4, path.with_extension("gone"));
        assert!(matches!(disk.rx.recv_timeout(Duration::from_secs(10)).unwrap(), Answer::File { doc: 4, found: Err(_) }));
    }

    #[test]
    fn a_look_tells_a_file_written_again_from_the_one_read() {
        let path = std::env::temp_dir().join("rustypdf-test-look.pdf");
        let disk = Disk::new(|| {});
        let look = || {
            disk.look(5, path.clone(), None);
            match disk.rx.recv_timeout(Duration::from_secs(10)).unwrap() {
                Answer::Seen { doc: 5, stamp, written: false } => stamp,
                _ => panic!("not a look"),
            }
        };
        std::fs::write(&path, "12345").unwrap();
        let first = look();
        assert!(first.is_some() && look() == first);
        std::fs::write(&path, "1234567").unwrap();
        let second = look();
        assert!(second.is_some() && second != first);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(look(), None);
    }

    #[test]
    fn a_file_held_by_its_writer_is_seen_as_being_written() {
        use std::io::Write;
        let path = std::env::temp_dir().join("rustypdf-test-written.pdf");
        let mut writer = std::fs::File::create(&path).unwrap();
        writer.write_all(b"half").unwrap();
        writer.flush().unwrap();
        assert!(being_written(&path));
        drop(writer);
        assert!(!being_written(&path));
        // one that only reads is no writer
        let reader = std::fs::File::open(&path).unwrap();
        assert!(!being_written(&path));
        drop(reader);
        std::fs::remove_file(&path).unwrap();
        assert!(!being_written(&path));
    }

    #[test]
    fn the_order_of_the_list_is_kept() {
        let dir = std::env::temp_dir();
        let files: Vec<PathBuf> = (0..3).map(|i| dir.join(format!("rustypdf-test-recent-{}-{i}.pdf", 9 - i))).collect();
        for f in &files {
            std::fs::write(f, "").unwrap();
        }
        let disk = Disk::new(|| {});
        disk.recent(files.clone(), 2);
        match disk.rx.recv_timeout(Duration::from_secs(10)).unwrap() {
            Answer::Recent { found, over } => assert!(over && found == files[..2], "{found:?}"),
            _ => panic!("not asked"),
        }
        for f in &files {
            let _ = std::fs::remove_file(f);
        }
    }
}
