//! The PDFs opened lately, the most recent first, and where each was left (to open it there the
//! next time). Kept in a small text file, one line per document: page, fraction of that page,
//! quarter turns, facing pages, path.

use std::collections::HashSet;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::layout::Spread;

/// Documents remembered; the oldest are forgotten past this.
const KEEP: usize = 500;

#[derive(Clone, Debug, PartialEq)]
struct Entry {
    path: PathBuf,
    page: usize,
    frac: f32,
    /// Quarter turns clockwise the pages were shown with.
    rot: u8,
    spread: Spread,
}

#[derive(Default, Debug, PartialEq)]
pub struct Positions {
    list: Vec<Entry>,
    /// Documents opened, noted (their place), and forgotten since the file was last read
    /// (another window may have written to it in the meantime).
    opened: HashSet<String>,
    noted: HashSet<String>,
    forgotten: HashSet<String>,
}

/// Windows paths: one file, whatever the case or the slashes.
pub fn key(p: &Path) -> String {
    p.to_string_lossy().replace('/', "\\").to_lowercase()
}

/// So close to the top that reopening there is the same as reopening at the start.
fn at_top(page: usize, frac: f32) -> bool {
    page == 0 && frac < 0.02
}

impl Positions {
    pub fn parse(s: &str) -> Self {
        let list = s
            .lines()
            .filter_map(|l| {
                let mut it = l.splitn(3, '\t');
                let page = it.next()?.parse().ok()?;
                let frac: f32 = it.next()?.parse().ok()?;
                let mut path = it.next()?;
                // then one digit each, "rot<tab>spread<tab>path": older files have only the first, or none
                let mut digits = [0_u8; 2];
                for d in &mut digits {
                    if let Some((v, rest)) = path.split_once('\t').filter(|(v, _)| v.len() == 1) {
                        *d = v.parse().ok()?;
                        path = rest;
                    }
                }
                let [rot, spread] = digits;
                (!path.is_empty() && frac.is_finite() && rot < 4).then(|| Entry {
                    path: PathBuf::from(path),
                    page,
                    frac,
                    rot,
                    spread: Spread::from_digit(spread),
                })
            })
            .collect();
        Self { list, ..Self::default() }
    }

    pub fn to_text(&self) -> String {
        self.list.iter().map(|e| format!("{}\t{:.4}\t{}\t{}\t{}\n", e.page, e.frac, e.rot, e.spread.digit(), e.path.display())).collect()
    }

    fn find(&self, path: &Path) -> Option<usize> {
        let k = key(path);
        self.list.iter().position(|e| key(&e.path) == k)
    }

    /// Where to reopen `path` (None for its start), its quarter turns and its facing pages.
    pub fn get(&self, path: &Path) -> (Option<(usize, f32)>, u8, Spread) {
        match self.find(path).map(|i| &self.list[i]) {
            Some(e) => ((!at_top(e.page, e.frac)).then_some((e.page, e.frac)), e.rot, e.spread),
            None => (None, 0, Spread::Single),
        }
    }

    /// `path` was just opened: first of the recent ones, its place kept.
    pub fn touch(&mut self, path: &Path) {
        let e = match self.find(path) {
            Some(i) => self.list.remove(i),
            None => Entry { path: path.to_path_buf(), page: 0, frac: 0.0, rot: 0, spread: Spread::Single },
        };
        self.list.insert(0, Entry { path: path.to_path_buf(), ..e });
        self.list.truncate(KEEP);
        let k = key(path);
        self.forgotten.remove(&k);
        self.opened.insert(k);
    }

    /// Notes where `path` was left, without changing the order of the recent ones.
    pub fn put(&mut self, path: &Path, page: usize, frac: f32, rot: u8, spread: Spread) {
        let frac = frac.clamp(0.0, 1.0);
        match self.find(path) {
            Some(i) => {
                let noted = Entry { path: self.list[i].path.clone(), page, frac, rot, spread };
                if self.list[i] == noted {
                    return;
                }
                self.list[i] = noted;
            }
            None => {
                self.list.insert(0, Entry { path: path.to_path_buf(), page, frac, rot, spread });
                self.list.truncate(KEEP);
            }
        }
        let k = key(path);
        self.forgotten.remove(&k);
        self.noted.insert(k);
    }

    pub fn forget(&mut self, path: &Path) {
        if let Some(i) = self.find(path) {
            self.list.remove(i);
        }
        let k = key(path);
        self.opened.remove(&k);
        self.noted.remove(&k);
        self.forgotten.insert(k);
    }

    /// The rank of `path` among the recent ones.
    pub fn rank(&self, path: &Path) -> Option<usize> {
        self.find(path)
    }

    /// The `n` most recent documents that `keep` accepts (that still exist, say).
    pub fn recent(&self, n: usize, keep: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
        self.list.iter().map(|e| e.path.clone()).filter(|p| keep(p)).take(n).collect()
    }

    /// Reads the file: empty when there is none yet. An error means that it is there and cannot
    /// be read: writing over it would lose it.
    pub fn load(file: &Path) -> io::Result<Self> {
        match retry(|| std::fs::read(file)) {
            // a damaged line is skipped, the others are kept
            Ok(bytes) => Ok(Self::parse(&String::from_utf8_lossy(&bytes))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    /// Writes what changed since the last time, on top of what the file says now. The file is
    /// replaced in one go: a power cut leaves the old one or the new one.
    pub fn store(&mut self, file: &Path) -> io::Result<()> {
        if self.opened.is_empty() && self.noted.is_empty() && self.forgotten.is_empty() {
            return Ok(());
        }
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut now = Self::load(file)?;
        now.list.retain(|e| !self.forgotten.contains(&key(&e.path)) && !self.opened.contains(&key(&e.path)));
        // the ones opened go first; a place noted leaves the order as it is
        for e in self.list.iter().rev() {
            let k = key(&e.path);
            if !self.opened.contains(&k) && !self.noted.contains(&k) {
                continue;
            }
            match now.find(&e.path) {
                Some(i) => now.list[i] = e.clone(),
                None => now.list.insert(0, e.clone()),
            }
        }
        now.list.truncate(KEEP);
        let new = file.with_extension(format!("{}.tmp", std::process::id()));
        let written = std::fs::File::create(&new)
            .and_then(|mut f| {
                f.write_all(now.to_text().as_bytes())?;
                f.sync_all()
            })
            .and_then(|()| retry(|| std::fs::rename(&new, file)));
        if written.is_err() {
            let _ = std::fs::remove_file(&new);
            return written;
        }
        *self = now;
        Ok(())
    }
}

/// Tries again for a moment: an antivirus or a backup may hold the file.
fn retry<T>(mut f: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    for _ in 0..4 {
        match f() {
            Err(e) if e.kind() != io::ErrorKind::NotFound => std::thread::sleep(Duration::from_millis(40)),
            r => return r,
        }
    }
    f()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn a_document_reopens_where_it_was_left() {
        let mut ps = Positions::default();
        ps.put(&p("C:\\Docs\\Guide.pdf"), 22, 0.4, 0, Spread::Single);
        // same file, other case and slashes
        assert_eq!(ps.get(&p("c:/docs/guide.PDF")).0, Some((22, 0.4)));
        assert_eq!(ps.get(&p("C:\\Docs\\Autre.pdf")).0, None);
        // read back from the file text, with its own case
        let back = Positions::parse(&ps.to_text());
        assert_eq!(back.get(&p("C:\\Docs\\Guide.pdf")).0, Some((22, 0.4)));
        assert_eq!(back.recent(5, |_| true), vec![p("C:\\Docs\\Guide.pdf")]);
    }

    #[test]
    fn the_top_reopens_at_the_start_but_stays_recent() {
        let mut ps = Positions::default();
        let f = p("C:\\a.pdf");
        ps.put(&f, 5, 0.0, 0, Spread::Single);
        ps.put(&f, 0, 0.0, 0, Spread::Single);
        assert_eq!(ps.get(&f), (None, 0, Spread::Single));
        assert_eq!(ps.recent(5, |_| true), vec![f]);
    }

    #[test]
    fn opening_puts_a_document_first_and_noting_its_place_does_not() {
        let mut ps = Positions::default();
        for f in ["C:\\a.pdf", "C:\\b.pdf", "C:\\c.pdf"] {
            ps.touch(&p(f));
        }
        assert_eq!(ps.recent(5, |_| true), vec![p("C:\\c.pdf"), p("C:\\b.pdf"), p("C:\\a.pdf")]);
        ps.put(&p("C:\\a.pdf"), 3, 0.5, 0, Spread::Single);
        assert_eq!(ps.recent(1, |_| true), vec![p("C:\\c.pdf")]);
        // reopened: first again, still at its page
        ps.touch(&p("c:/A.pdf"));
        assert_eq!(ps.recent(1, |_| true), vec![p("c:/A.pdf")]);
        assert_eq!(ps.get(&p("C:\\a.pdf")).0, Some((3, 0.5)));
        // gone files are left out, forgotten ones too
        assert_eq!(ps.recent(5, |f| !f.ends_with("c.pdf")).len(), 2);
        ps.forget(&p("C:\\b.pdf"));
        assert_eq!(ps.recent(5, |_| true).len(), 2);
    }

    #[test]
    fn the_list_stays_short() {
        let mut ps = Positions::default();
        for i in 0..KEEP + 10 {
            ps.touch(&p(&format!("C:\\{i}.pdf")));
        }
        assert_eq!(ps.list.len(), KEEP);
        // the oldest went first
        assert!(ps.find(&p("C:\\0.pdf")).is_none());
        assert!(ps.find(&p(&format!("C:\\{}.pdf", KEEP + 9))).is_some());
    }

    #[test]
    fn broken_lines_are_skipped() {
        let ps = Positions::parse("3\t0.5\tc:\\x.pdf\nnimporte quoi\n\t\t\n4\tNaN\tc:\\y.pdf\n");
        assert_eq!(ps.list.len(), 1);
    }

    #[test]
    fn the_rotation_is_kept_even_at_the_top() {
        let mut ps = Positions::default();
        let f = p("C:\\scan.pdf");
        ps.put(&f, 0, 0.0, 1, Spread::Single);
        assert_eq!(ps.get(&f), (None, 1, Spread::Single));
        let back = Positions::parse(&ps.to_text());
        assert_eq!(back.get(&f), (None, 1, Spread::Single));
        // a line written before the rotation existed
        assert_eq!(Positions::parse("4\t0.5000\tC:\\old.pdf\n").get(&p("C:\\old.pdf")), (Some((4, 0.5)), 0, Spread::Single));
    }

    #[test]
    fn the_facing_pages_are_kept() {
        let mut ps = Positions::default();
        let f = p("C:\\livre.pdf");
        ps.put(&f, 6, 0.0, 1, Spread::Pairs);
        assert_eq!(Positions::parse(&ps.to_text()).get(&f), (Some((6, 0.0)), 1, Spread::Pairs));
        // a line written before the facing pages existed
        assert_eq!(Positions::parse("4\t0.5000\t3\tC:\\old.pdf\n").get(&p("C:\\old.pdf")), (Some((4, 0.5)), 3, Spread::Single));
    }

    /// A folder of its own under the temporary one, removed at the end.
    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let d = std::env::temp_dir().join(format!("rustypdf-test-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&d).unwrap();
            Self(d)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_file_is_replaced_and_nothing_else_is_left() {
        let dir = Dir::new("store");
        let f = dir.0.join("sub").join("positions.txt");
        let mut ps = Positions::load(&f).unwrap();
        ps.put(&p("C:\\a.pdf"), 3, 0.5, 0, Spread::Single);
        ps.store(&f).unwrap();
        ps.put(&p("C:\\a.pdf"), 7, 0.5, 0, Spread::Single);
        ps.store(&f).unwrap();
        assert_eq!(Positions::load(&f).unwrap().get(&p("C:\\a.pdf")).0, Some((7, 0.5)));
        assert_eq!(std::fs::read_dir(f.parent().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn a_damaged_file_keeps_its_good_lines() {
        let dir = Dir::new("damaged");
        let f = dir.0.join("positions.txt");
        // not UTF-8 in the middle
        std::fs::write(&f, b"3\t0.5\t0\t0\tC:\\a.pdf\n\xff\xfe\xff\n4\t0.5\t0\t0\tC:\\b.pdf\n").unwrap();
        let mut ps = Positions::load(&f).unwrap();
        ps.put(&p("C:\\c.pdf"), 1, 0.5, 0, Spread::Single);
        ps.store(&f).unwrap();
        assert_eq!(Positions::load(&f).unwrap().recent(5, |_| true), vec![p("C:\\c.pdf"), p("C:\\a.pdf"), p("C:\\b.pdf")]);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_not_written_over() {
        let dir = Dir::new("unreadable");
        let f = dir.0.join("positions.txt");
        // a folder there: reading fails, and not because nothing is there
        std::fs::create_dir_all(&f).unwrap();
        assert!(Positions::load(&f).is_err());
        let mut ps = Positions::default();
        ps.touch(&p("C:\\a.pdf"));
        assert!(ps.store(&f).is_err());
        assert!(f.is_dir());
        // kept for the next try
        assert_eq!(ps.recent(5, |_| true).len(), 1);
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1);
    }

    #[test]
    fn noting_a_place_keeps_the_order_in_the_file_too() {
        let dir = Dir::new("order");
        let f = dir.0.join("positions.txt");
        let mut ps = Positions::load(&f).unwrap();
        for d in ["C:\\a.pdf", "C:\\b.pdf", "C:\\c.pdf"] {
            ps.touch(&p(d));
        }
        ps.store(&f).unwrap();
        ps.put(&p("C:\\a.pdf"), 3, 0.5, 0, Spread::Single);
        ps.store(&f).unwrap();
        let back = Positions::load(&f).unwrap();
        assert_eq!(back.recent(5, |_| true), vec![p("C:\\c.pdf"), p("C:\\b.pdf"), p("C:\\a.pdf")]);
        assert_eq!(back.get(&p("C:\\a.pdf")).0, Some((3, 0.5)));
    }

    #[test]
    fn two_windows_do_not_erase_each_other() {
        let dir = Dir::new("two");
        let f = dir.0.join("positions.txt");
        std::fs::write(&f, "1\t0.5\t0\t0\tC:\\old.pdf\n2\t0.5\t0\t0\tC:\\gone.pdf\n").unwrap();
        let (mut one, mut two) = (Positions::load(&f).unwrap(), Positions::load(&f).unwrap());
        one.put(&p("C:\\one.pdf"), 1, 0.5, 0, Spread::Single);
        one.forget(&p("C:\\gone.pdf"));
        one.store(&f).unwrap();
        two.touch(&p("C:\\two.pdf"));
        two.store(&f).unwrap();
        // nothing new: nothing written over either
        one.store(&f).unwrap();
        assert_eq!(Positions::load(&f).unwrap().recent(5, |_| true), vec![p("C:\\two.pdf"), p("C:\\one.pdf"), p("C:\\old.pdf")]);
    }
}
