//! The PDF engine (Pdfium, the one inside Chrome) on a thread of its own, so the window never
//! waits for a page to be drawn. The window says which pages it needs; the engine sends back
//! pictures of them.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use pdfium_render::prelude::*;

use crate::disk;
use crate::facing;
use crate::lang::{tr, trf};
use crate::layout::Spread;
use crate::links::{self, Link, Target};
use crate::nesting;
use crate::outline::Entry;
use crate::print::{self, Printer};
use crate::search::{self, Hit};
use crate::select::PageText;

pub type DocId = u64;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Job {
    pub page: usize,
    /// Size of the picture, in device pixels.
    pub size: [u32; 2],
    /// A miniature for the side panel (kept apart from the full pages).
    pub thumb: bool,
}

pub enum Request {
    /// Opens `path`, or reads it again when `doc` is already open. If that fails, the engine
    /// keeps the version it had.
    Open {
        doc: DocId,
        path: PathBuf,
        /// The file already read, if it was.
        bytes: Option<Vec<u8>>,
        password: Option<String>,
    },
    Close {
        doc: DocId,
    },
    /// What `doc` needs now, most urgent first. Replaces its previous list. `seen` is the
    /// serial of the last picture the window has received: the later ones are on their way.
    Want {
        doc: DocId,
        jobs: Vec<Job>,
        seen: u64,
    },
    /// Looks for `query` in every page; an empty query stops the search under way
    /// in this document. The other documents keep theirs.
    Search {
        doc: DocId,
        query: String,
        round: u64,
    },
    Print {
        doc: DocId,
        printer: Printer,
        title: String,
    },
    /// The characters of a page and their boxes, to select text.
    Text {
        doc: DocId,
        page: usize,
    },
    /// Which side the odd pages go on, if the file says so.
    Facing {
        doc: DocId,
        path: PathBuf,
    },
}

pub enum Reply {
    Opened {
        doc: DocId,
        pages: Vec<[f32; 2]>,
        outline: Vec<Entry>,
    },
    /// The document needs a password (none was given, or not the right one).
    Locked {
        doc: DocId,
    },
    Failed {
        doc: DocId,
        error: String,
    },
    Rendered {
        doc: DocId,
        job: Job,
        serial: u64,
        /// None: the page cannot be drawn, asking again would not help.
        picture: Option<Bitmap>,
    },
    /// Matches found in the next pages of search `round` (sent as the search goes).
    Found {
        doc: DocId,
        round: u64,
        hits: Vec<Hit>,
    },
    SearchDone {
        doc: DocId,
        round: u64,
    },
    Printed {
        result: Result<usize, String>,
    },
    Facing {
        doc: DocId,
        spread: Option<Spread>,
    },
    Text {
        doc: DocId,
        page: usize,
        text: PageText,
        links: Vec<Link>,
    },
}

pub struct Bitmap {
    pub size: [usize; 2],
    pub rgba: Vec<u8>,
}

pub struct Engine {
    tx: Sender<Request>,
    pub rx: Receiver<Reply>,
}

impl Engine {
    /// Loads pdfium.dll from `lib_dir` and starts the engine thread. `wake` is called after
    /// each reply so the window redraws.
    pub fn start(lib_dir: &Path, wake: impl Fn() + Send + Sync + 'static) -> Result<Self, String> {
        let lib = Pdfium::pdfium_platform_library_name_at_path(lib_dir);
        let bindings = Pdfium::bind_to_library(&lib).map_err(|e| trf!("Cannot load {}: {}", "Impossible de charger {} : {}", lib.display(), e))?;
        let pdfium: &'static Pdfium = Box::leak(Box::new(Pdfium::new(bindings)));
        Self::spawn(Arc::new(wake), move |rx, out| worker(pdfium, rx, out))
    }

    /// Runs `work` on the engine thread. If it ends, even by a panic, `rx` is disconnected and
    /// the window is woken to see it.
    fn spawn(wake: Arc<dyn Fn() + Send + Sync>, work: impl FnOnce(Receiver<Request>, Out) + Send + 'static) -> Result<Self, String> {
        struct Bell(Arc<dyn Fn() + Send + Sync>);
        impl Drop for Bell {
            fn drop(&mut self) {
                (self.0)();
            }
        }
        let (tx, req_rx) = mpsc::channel();
        let (rep_tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("pdf-engine".into())
            .spawn(move || {
                // dropped last, once the way back to the window is gone
                let _bell = Bell(wake.clone());
                work(req_rx, Out { tx: rep_tx, wake });
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { tx, rx })
    }

    pub fn send(&self, r: Request) {
        let _ = self.tx.send(r);
    }
}

/// Wish lists per document, served most recently asked document first.
#[derive(Default)]
struct Queue {
    wants: HashMap<DocId, Vec<Job>>,
    order: Vec<DocId>,
    /// The pictures sent that the window had not received when it last asked.
    flying: HashMap<DocId, Vec<(u64, Job)>>,
    serial: u64,
}

impl Queue {
    /// The new list of `doc`, less the pictures on their way (the window asks again for a page
    /// until its picture is there).
    fn want(&mut self, doc: DocId, mut jobs: Vec<Job>, seen: u64) {
        if let Some(flying) = self.flying.get_mut(&doc) {
            flying.retain(|(serial, _)| *serial > seen);
            jobs.retain(|j| !flying.iter().any(|(_, f)| f == j));
        }
        self.order.retain(|&d| d != doc);
        self.order.push(doc);
        self.wants.insert(doc, jobs);
    }

    fn forget(&mut self, doc: DocId) {
        self.order.retain(|&d| d != doc);
        self.wants.remove(&doc);
        self.flying.remove(&doc);
    }

    fn is_empty(&self) -> bool {
        self.wants.values().all(Vec::is_empty)
    }

    /// The next job to draw.
    fn next(&mut self) -> Option<(DocId, Job)> {
        self.order.iter().rev().find_map(|doc| {
            let jobs = self.wants.get_mut(doc)?;
            (!jobs.is_empty()).then(|| (*doc, jobs.remove(0)))
        })
    }

    /// The picture of `job` leaves for the window: its serial.
    fn sent(&mut self, doc: DocId, job: Job) -> u64 {
        self.serial += 1;
        self.flying.entry(doc).or_default().push((self.serial, job));
        self.serial
    }
}

/// A search under way: the next page to look at.
struct SearchJob {
    doc: DocId,
    query: String,
    round: u64,
    next: usize,
}

/// A document to print, held until its last page even if its tab is closed.
struct PrintJob {
    document: Rc<PdfDocument<'static>>,
    run: print::Run,
}

/// The way back to the window.
#[derive(Clone)]
struct Out {
    tx: Sender<Reply>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Out {
    fn send(&self, r: Reply) {
        let _ = self.tx.send(r);
        (self.wake)();
    }
}

#[derive(Default)]
struct State {
    docs: HashMap<DocId, Rc<PdfDocument<'static>>>,
    queue: Queue,
    /// Pages whose text is asked for, the last asked served first: what is on screen goes
    /// before a whole book being copied.
    texts: Vec<(DocId, usize)>,
    /// One search per document, the last asked served first.
    searches: Vec<SearchJob>,
    prints: VecDeque<PrintJob>,
}

impl State {
    fn idle(&self) -> bool {
        self.queue.is_empty() && self.texts.is_empty() && self.searches.is_empty() && self.prints.is_empty()
    }

    /// Drops the work waiting for `doc`.
    fn forget(&mut self, doc: DocId) {
        self.queue.forget(doc);
        self.texts.retain(|(d, _)| *d != doc);
        self.searches.retain(|s| s.doc != doc);
    }

    /// One turn of work: a page on screen, then a slice of each longer job. None of them keeps
    /// the others waiting.
    fn turn(&mut self, out: &Out) {
        if let Some((doc, job)) = self.queue.next()
            && let Some(document) = self.docs.get(&doc)
        {
            let picture = render(document, job).ok();
            let serial = self.queue.sent(doc, job);
            out.send(Reply::Rendered { doc, job, serial, picture });
        }
        let start = Instant::now();
        while start.elapsed() < SLICE
            && let Some((doc, page)) = self.texts.pop()
        {
            if let Some(document) = self.docs.get(&doc) {
                let text = page_text(document, page);
                let links = links::merge(page_links(document, page), links::text_urls(&text));
                out.send(Reply::Text { doc, page, text, links });
            }
        }
        if let Some(s) = self.searches.last_mut()
            && search_step(&self.docs, s, out)
        {
            self.searches.pop();
        }
        if let Some(job) = self.prints.front_mut()
            && let Some(result) = job.run.step(&job.document)
        {
            self.prints.pop_front();
            out.send(Reply::Printed { result });
        }
    }
}

/// How long a slice of text or of search lasts.
const SLICE: Duration = Duration::from_millis(20);

fn worker(pdfium: &'static Pdfium, rx: Receiver<Request>, out: Out) {
    let mut st = State::default();
    loop {
        // nothing to do: sleep until the window asks for something
        if st.idle() {
            match rx.recv() {
                Ok(r) => handle(r, pdfium, &mut st, &out),
                Err(_) => return,
            }
        }
        while let Ok(r) = rx.try_recv() {
            handle(r, pdfium, &mut st, &out);
        }
        st.turn(&out);
    }
}

/// Searches pages for about 20 ms. Returns true when the search is over.
fn search_step(docs: &HashMap<DocId, Rc<PdfDocument<'static>>>, s: &mut SearchJob, out: &Out) -> bool {
    let Some(document) = docs.get(&s.doc) else { return true };
    let count = document.pages().len() as usize;
    let start = Instant::now();
    let mut hits = Vec::new();
    while s.next < count && start.elapsed() < SLICE {
        hits.extend(search_page(document, s.next, &s.query));
        s.next += 1;
    }
    if !hits.is_empty() {
        out.send(Reply::Found { doc: s.doc, round: s.round, hits });
    }
    let over = s.next >= count;
    if over {
        out.send(Reply::SearchDone { doc: s.doc, round: s.round });
    }
    over
}

/// The matches of `query` on one page (case ignored).
fn search_page(document: &PdfDocument<'static>, index: usize, query: &str) -> Vec<Hit> {
    let Ok(page) = document.pages().get(index as PdfPageIndex) else { return Vec::new() };
    let (w, h) = (page.width().value, page.height().value);
    let Ok(text) = page.text() else { return Vec::new() };
    let Ok(found) = text.search(query, &PdfSearchOptions::new()) else { return Vec::new() };
    let hits: Vec<Hit> = found
        .iter(PdfSearchDirection::SearchForward)
        .map(|segments| Hit {
            page: index,
            rects: segments
                .iter()
                .map(|seg| {
                    let b = seg.bounds();
                    search::to_fractions(b.left().value, b.bottom().value, b.right().value, b.top().value, w, h)
                })
                .collect(),
        })
        .filter(|hit| !hit.rects.is_empty())
        .collect();
    hits
}

fn handle(r: Request, pdfium: &'static Pdfium, st: &mut State, out: &Out) {
    match r {
        Request::Open { doc, path, bytes, password } => out.send(match open(pdfium, &path, bytes, password.as_deref()) {
            Ok((document, pages)) => {
                let outline = outline(&document);
                // read again: what was asked about the version before is of no use
                st.forget(doc);
                st.docs.insert(doc, Rc::new(document));
                Reply::Opened { doc, pages, outline }
            }
            Err(OpenError::Locked) => Reply::Locked { doc },
            Err(OpenError::Other(error)) => Reply::Failed { doc, error },
        }),
        Request::Close { doc } => {
            st.docs.remove(&doc);
            st.forget(doc);
        }
        Request::Want { doc, jobs, seen } => st.queue.want(doc, jobs, seen),
        Request::Search { doc, query, round } => {
            st.searches.retain(|s| s.doc != doc);
            if !query.is_empty() {
                st.searches.push(SearchJob { doc, query, round, next: 0 });
            }
        }
        Request::Facing { doc, path } => {
            // reads the whole file: on a thread of its own
            let out = out.clone();
            std::thread::spawn(move || out.send(Reply::Facing { doc, spread: facing::declared_in(&path) }));
        }
        Request::Text { doc, page } => st.texts.push((doc, page)),
        Request::Print { doc, printer, title } => {
            let run = match st.docs.get(&doc) {
                Some(document) => print::Run::start(printer, &title).map(|run| PrintJob { document: document.clone(), run }),
                None => Err(tr("This document is no longer open.", "Ce document n'est plus ouvert.").into()),
            };
            match run {
                Ok(job) => st.prints.push_back(job),
                Err(e) => out.send(Reply::Printed { result: Err(e) }),
            }
        }
    }
}

/// A place in the document: a page, and the point to show at the top when it says one.
fn dest_target(document: &PdfDocument<'static>, dest: PdfDestination) -> Option<Target> {
    let p = dest.page_index().ok()? as usize;
    let ph = document.pages().get(p as PdfPageIndex).ok()?.height().value.max(1.0);
    let y = match dest.view_settings().ok()? {
        PdfDestinationViewSettings::SpecificCoordinatesAndZoom(_, y, _) => y,
        PdfDestinationViewSettings::FitPageHorizontallyToWindow(y) => y,
        PdfDestinationViewSettings::FitBoundsHorizontallyToWindow(y) => y,
        _ => None,
    };
    Some(Target::Page { page: p, top: y.map(|y| (1.0 - y.value / ph).clamp(0.0, 1.0)) })
}

/// The document's outline, depth first (at most 5000 entries, 20 levels: a broken PDF
/// can loop).
fn outline(document: &PdfDocument<'static>) -> Vec<Entry> {
    fn walk(first: Option<PdfBookmark<'_>>, level: usize, document: &PdfDocument<'static>, out: &mut Vec<Entry>) {
        let mut cur = first;
        while let Some(b) = cur {
            if out.len() >= 5000 || level > 20 {
                return;
            }
            let target = match b.action() {
                Some(PdfAction::Uri(u)) => u.uri().ok().map(Target::Url),
                Some(PdfAction::LocalDestination(d)) => d.destination().ok().and_then(|d| dest_target(document, d)),
                _ => b.destination().and_then(|d| dest_target(document, d)),
            };
            let title = b.title().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
            out.push(Entry { title, level, target });
            walk(b.first_child(), level + 1, document, out);
            cur = b.next_sibling();
        }
    }
    let mut out = Vec::new();
    walk(document.bookmarks().root(), 0, document, &mut out);
    nesting::nest(out)
}

/// The PDF's own links on a page: to a page of the document, or to a web address.
fn page_links(document: &PdfDocument<'static>, index: usize) -> Vec<Link> {
    let Ok(page) = document.pages().get(index as PdfPageIndex) else { return Vec::new() };
    let (w, h) = (page.width().value, page.height().value);
    let to_page = |dest: PdfDestination| dest_target(document, dest);
    page.links()
        .iter()
        .filter_map(|link| {
            let b = link.rect().ok()?;
            let target = match link.action() {
                Some(PdfAction::Uri(u)) => Target::Url(u.uri().ok()?),
                Some(PdfAction::LocalDestination(d)) => to_page(d.destination().ok()?)?,
                Some(_) => return None,
                None => to_page(link.destination()?)?,
            };
            let rect = search::to_fractions(b.left().value, b.bottom().value, b.right().value, b.top().value, w, h);
            Some(Link { rect, target })
        })
        .collect()
}

/// Every character of a page with its box (an empty page when Pdfium has no text for it).
fn page_text(document: &PdfDocument<'static>, index: usize) -> PageText {
    let mut out = PageText::default();
    let Ok(page) = document.pages().get(index as PdfPageIndex) else { return out };
    let (w, h) = (page.width().value, page.height().value);
    let Ok(text) = page.text() else { return out };
    for ch in text.chars().iter() {
        out.chars.push(ch.unicode_char().unwrap_or('\u{FFFD}'));
        out.sizes.push(ch.scaled_font_size().value);
        let name = ch.font_name().to_ascii_lowercase();
        let heavy =
            matches!(ch.font_weight(), Some(PdfFontWeight::Weight600 | PdfFontWeight::Weight700Bold | PdfFontWeight::Weight800 | PdfFontWeight::Weight900))
                || matches!(ch.font_weight(), Some(PdfFontWeight::Custom(w)) if w >= 600);
        out.bold.push(heavy || ["bold", "black", "heavy", "semibold", "demi"].iter().any(|k| name.contains(k)));
        let rect = ch.loose_bounds().ok().and_then(|b| {
            let r = search::to_fractions(b.left().value, b.bottom().value, b.right().value, b.top().value, w, h);
            (r[2] > r[0] && r[3] > r[1]).then_some(r)
        });
        out.rects.push(rect);
    }
    out
}

enum OpenError {
    Locked,
    Other(String),
}

fn open(pdfium: &'static Pdfium, path: &Path, bytes: Option<Vec<u8>>, password: Option<&str>) -> Result<(PdfDocument<'static>, Vec<[f32; 2]>), OpenError> {
    let bytes = match bytes {
        Some(b) => Some(b),
        None => disk::bytes(path).map_err(|e| OpenError::Other(trf!("Cannot read the file: {}", "Lecture impossible : {}", e)))?,
    };
    let loaded = match bytes {
        Some(b) => pdfium.load_pdf_from_byte_vec(b, password),
        None => pdfium.load_pdf_from_file(path, password),
    };
    let document = loaded.map_err(|e| match e {
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => OpenError::Locked,
        PdfiumError::IoError(e) => OpenError::Other(trf!("Cannot read the file: {}", "Lecture impossible : {}", e)),
        e => OpenError::Other(trf!("This file does not open as a PDF ({:?}).", "Ce fichier ne s'ouvre pas comme un PDF ({:?}).", e)),
    })?;
    let pages = page_sizes(document.pages().len() as usize, |i| {
        let r = document.pages().page_size(i as PdfPageIndex).ok()?;
        Some([r.width().value, r.height().value])
    });
    if pages.is_empty() {
        return Err(OpenError::Other(tr("This PDF has no pages.", "Ce PDF n'a aucune page.").into()));
    }
    Ok((document, pages))
}

/// The size of each page, in points. A damaged page takes the size of the one before (A4 for
/// the first): the pages after it stay in their place.
fn page_sizes(count: usize, size: impl Fn(usize) -> Option<[f32; 2]>) -> Vec<[f32; 2]> {
    let mut last = [595.0, 842.0];
    (0..count)
        .map(|i| {
            if let Some(s) = size(i).filter(|s| s.iter().all(|v| v.is_finite() && *v > 0.0)) {
                last = s;
            }
            last
        })
        .collect()
}

fn render(document: &PdfDocument<'static>, job: Job) -> Result<Bitmap, PdfiumError> {
    let page = document.pages().get(job.page as PdfPageIndex)?;
    let config = PdfRenderConfig::new().set_fixed_size(job.size[0] as Pixels, job.size[1] as Pixels).render_form_data(true).render_annotations(true);
    let bitmap = page.render_with_config(&config)?;
    Ok(Bitmap { size: [bitmap.width() as usize, bitmap.height() as usize], rgba: bitmap.as_rgba_bytes() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(page: usize) -> Job {
        Job { page, size: [100, 140], thumb: false }
    }

    #[test]
    fn latest_document_is_served_first() {
        let mut q = Queue::default();
        q.want(1, vec![job(0)], 0);
        q.want(2, vec![job(5)], 0);
        assert_eq!(q.next(), Some((2, job(5))));
        assert_eq!(q.next(), Some((1, job(0))));
        assert_eq!(q.next(), None);
        assert!(q.is_empty());
    }

    #[test]
    fn a_new_list_replaces_the_old_one() {
        let mut q = Queue::default();
        q.want(1, vec![job(0), job(1)], 0);
        q.want(1, vec![job(7)], 0);
        assert_eq!(q.next(), Some((1, job(7))));
        assert_eq!(q.next(), None);
    }

    #[test]
    fn a_picture_on_its_way_is_not_drawn_again_but_a_dropped_one_is() {
        let mut q = Queue::default();
        q.want(1, vec![job(0)], 0);
        assert!(q.next().is_some());
        let serial = q.sent(1, job(0));
        // asked again before the picture has arrived
        q.want(1, vec![job(0), job(1)], 0);
        assert_eq!(q.next(), Some((1, job(1))));
        // received, dropped, and wanted again at once: no need to wait
        q.want(1, vec![job(0)], serial);
        assert_eq!(q.next(), Some((1, job(0))));
    }

    #[test]
    fn the_window_is_told_when_the_engine_stops() {
        let (woken, rx) = mpsc::channel();
        let wake = Arc::new(move || {
            let _ = woken.send(());
        });
        let engine = Engine::spawn(wake, |_, _| panic!("a broken PDF (expected in this test)")).unwrap();
        rx.recv_timeout(Duration::from_secs(10)).expect("the window is woken");
        assert!(matches!(engine.rx.try_recv(), Err(mpsc::TryRecvError::Disconnected)));
    }

    #[test]
    fn a_damaged_page_does_not_hide_the_next_ones() {
        let sizes = [Some([100.0, 200.0]), None, Some([300.0, 400.0]), Some([0.0, f32::NAN])];
        assert_eq!(page_sizes(4, |i| sizes[i]), vec![[100.0, 200.0], [100.0, 200.0], [300.0, 400.0], [300.0, 400.0]]);
        assert_eq!(page_sizes(1, |_| None), vec![[595.0, 842.0]]);
    }

    /// The test exe sits somewhere under target/<triple>/<profile>/, where build.rs put pdfium.dll.
    fn dll_dir() -> PathBuf {
        let exe = std::env::current_exe().unwrap();
        exe.ancestors().find(|d| d.join("pdfium.dll").exists()).expect("no pdfium.dll under target/").to_path_buf()
    }

    /// A PDF of these objects (the first one is the catalog), with its table of contents.
    fn pdf(name: &str, objects: &[&str]) -> PathBuf {
        let mut s = String::from("%PDF-1.4\n");
        let mut table = String::new();
        for (i, o) in objects.iter().enumerate() {
            table += &format!("{:010} 00000 n \n", s.len());
            s += &format!("{} 0 obj\n{o}\nendobj\n", i + 1);
        }
        let (n, at) = (objects.len() + 1, s.len());
        s += &format!("xref\n0 {n}\n0000000000 65535 f \n{table}trailer\n<</Size {n}/Root 1 0 R>>\nstartxref\n{at}\n%%EOF\n");
        let path = std::env::temp_dir().join(format!("rustypdf-test-{name}.pdf"));
        std::fs::write(&path, s).unwrap();
        path
    }

    fn reply(engine: &Engine) -> Reply {
        engine.rx.recv_timeout(Duration::from_secs(20)).expect("the engine does not answer")
    }

    fn refuses_a_pdf_without_pages(engine: &Engine) {
        let path = pdf("no-page", &["<</Type/Catalog/Pages 2 0 R>>", "<</Type/Pages/Kids[]/Count 0>>"]);
        engine.send(Request::Open { doc: 30, path, bytes: None, password: None });
        assert!(matches!(reply(engine), Reply::Failed { doc: 30, .. }));
    }

    fn keeps_the_pages_after_a_damaged_one(engine: &Engine) {
        let path = pdf(
            "damaged-page",
            &[
                "<</Type/Catalog/Pages 2 0 R>>",
                "<</Type/Pages/Kids[3 0 R 9 0 R 4 0 R]/Count 3>>",
                "<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 300]>>",
                "<</Type/Page/Parent 2 0 R/MediaBox[0 0 400 500]>>",
            ],
        );
        engine.send(Request::Open { doc: 31, path, bytes: None, password: None });
        let Reply::Opened { pages, .. } = reply(engine) else { panic!("not opened") };
        assert_eq!(pages, vec![[200.0, 300.0], [200.0, 300.0], [400.0, 500.0]]);
        // the damaged one says so, the next one is drawn
        engine.send(Request::Want { doc: 31, jobs: vec![job(1), job(2)], seen: 0 });
        assert!(matches!(reply(engine), Reply::Rendered { job: Job { page: 1, .. }, picture: None, .. }));
        assert!(matches!(reply(engine), Reply::Rendered { job: Job { page: 2, .. }, picture: Some(_), .. }));
    }

    fn draws_a_very_long_page(engine: &Engine) {
        let path =
            pdf("long", &["<</Type/Catalog/Pages 2 0 R>>", "<</Type/Pages/Kids[3 0 R]/Count 1>>", "<</Type/Page/Parent 2 0 R/MediaBox[0 0 600 14400]>>"]);
        engine.send(Request::Open { doc: 32, path, bytes: None, password: None });
        let Reply::Opened { pages, .. } = reply(engine) else { panic!("not opened") };
        let size = crate::layout::picture_size(pages[0].map(|v| v * 1.6), 1.0, 16384);
        engine.send(Request::Want { doc: 32, jobs: vec![Job { page: 0, size, thumb: false }], seen: 0 });
        let Reply::Rendered { picture: Some(p), .. } = reply(engine) else { panic!("not drawn") };
        assert_eq!(p.size, [size[0] as usize, 16384]);
        assert_eq!(p.rgba.len(), p.size[0] * p.size[1] * 4);
    }

    /// A search in one tab does not stop the one of another tab. Uses the long documents opened above.
    fn searches_two_documents_at_once(engine: &Engine) {
        let path = std::env::temp_dir().join("rustypdf-test-many.pdf");
        engine.send(Request::Open { doc: 34, path, bytes: None, password: None });
        for doc in [33, 34] {
            engine.send(Request::Search { doc, query: "dolor".into(), round: doc });
        }
        let mut done = Vec::new();
        while done.len() < 2 {
            if let Reply::SearchDone { doc, .. } = reply(engine) {
                done.push(doc);
            }
        }
        done.sort();
        assert_eq!(done, vec![33, 34]);
    }

    /// Ctrl+A on a long document: the page on screen does not wait for the text of all of them.
    fn draws_while_a_whole_document_is_read(engine: &Engine) {
        const PAGES: usize = 400;
        let words = format!("BT /F 9 Tf 10 280 Td ({}) Tj ET", "lorem ipsum dolor ".repeat(200));
        let kids: String = (0..PAGES).map(|_| "3 0 R ").collect();
        let path = pdf(
            "many",
            &[
                "<</Type/Catalog/Pages 2 0 R>>",
                &format!("<</Type/Pages/Kids[{kids}]/Count {PAGES}>>"),
                "<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 300]/Contents 4 0 R/Resources<</Font<</F 5 0 R>>>>>>",
                &format!("<</Length {}>>stream\n{words}\nendstream", words.len()),
                "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>",
            ],
        );
        engine.send(Request::Open { doc: 33, path, bytes: None, password: None });
        assert!(matches!(reply(engine), Reply::Opened { .. }));
        for page in 0..PAGES {
            engine.send(Request::Text { doc: 33, page });
        }
        engine.send(Request::Want { doc: 33, jobs: vec![job(0)], seen: 0 });
        let mut texts = 0;
        let mut before = None;
        while texts < PAGES {
            match reply(engine) {
                Reply::Text { .. } => texts += 1,
                Reply::Rendered { .. } => before = Some(texts),
                _ => {}
            }
        }
        let before = before.expect("the page was never drawn");
        assert!(before < PAGES / 2, "{before} texts before the page");
    }

    #[test]
    fn real_pdfs() {
        let engine = Engine::start(&dll_dir(), || {}).expect("no pdfium.dll next to the test exe");
        finds_words(&engine);
        asks_for_the_password(&engine);
        refuses_a_pdf_without_pages(&engine);
        keeps_the_pages_after_a_damaged_one(&engine);
        draws_a_very_long_page(&engine);
        draws_while_a_whole_document_is_read(&engine);
        searches_two_documents_at_once(&engine);
        reads_a_file_again(&engine);
    }

    /// The same tab, on a file written again under it.
    fn reads_a_file_again(engine: &Engine) {
        const PAGE: &str = "<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 300]>>";
        let one = ["<</Type/Catalog/Pages 2 0 R>>", "<</Type/Pages/Kids[3 0 R]/Count 1>>", PAGE];
        let two = ["<</Type/Catalog/Pages 2 0 R>>", "<</Type/Pages/Kids[3 0 R 4 0 R]/Count 2>>", PAGE, PAGE];
        let open = |path: &Path| {
            engine.send(Request::Open { doc: 60, path: path.into(), bytes: None, password: None });
            reply(engine)
        };
        let path = pdf("again", &one);
        assert!(matches!(open(&path), Reply::Opened { pages, .. } if pages.len() == 1));
        // the file is open, and can still be written over
        assert_eq!(pdf("again", &two), path);
        assert!(matches!(open(&path), Reply::Opened { pages, .. } if pages.len() == 2));
        // the next version is broken, written over the same file: the one before is still drawn whole
        std::fs::write(&path, "%PDF-1.4 cut short").unwrap();
        assert!(matches!(open(&path), Reply::Failed { doc: 60, .. }));
        engine.send(Request::Want { doc: 60, jobs: vec![job(1)], seen: 0 });
        assert!(matches!(reply(engine), Reply::Rendered { doc: 60, picture: Some(_), .. }));
        engine.send(Request::Close { doc: 60 });
    }

    /// The password has accents: UTF-8 in recent files (AES-256), Latin-1 in older ones (RC4).
    fn asks_for_the_password(engine: &Engine) {
        let files: [(DocId, &str, &[u8]); 2] =
            [(10, "aes256", include_bytes!("../tests/fixtures/protege-aes256.pdf")), (20, "rc4", include_bytes!("../tests/fixtures/protege-rc4.pdf"))];
        for (doc, name, bytes) in files {
            let pdf = std::env::temp_dir().join(format!("rustypdf-test-protege-{name}.pdf"));
            std::fs::write(&pdf, bytes).unwrap();
            for (password, opens) in [(None, false), (Some("ete"), false), (Some("été 2026"), true)] {
                engine.send(Request::Open { doc, path: pdf.clone(), bytes: None, password: password.map(Into::into) });
                match engine.rx.recv_timeout(Duration::from_secs(20)).expect("the engine does not answer") {
                    Reply::Locked { doc: d } => assert!(d == doc && !opens, "{name} {password:?}"),
                    Reply::Opened { doc: d, pages, .. } => assert!(d == doc && opens && pages.len() == 2, "{name} {password:?}"),
                    Reply::Failed { error, .. } => panic!("{name} {password:?} : {error}"),
                    _ => panic!("unexpected reply"),
                }
            }
        }
    }

    /// Pdfium for real, on a two-page PDF.
    fn finds_words(engine: &Engine) {
        let pdf = std::env::temp_dir().join("rustypdf-test-deux-pages.pdf");
        std::fs::write(&pdf, include_bytes!("../tests/fixtures/deux-pages.pdf")).unwrap();
        engine.send(Request::Open { doc: 1, path: pdf, bytes: None, password: None });
        engine.send(Request::Text { doc: 1, page: 0 });
        engine.send(Request::Text { doc: 1, page: 1 });
        let mut links_two = None;
        engine.send(Request::Search { doc: 1, query: "bonjour".into(), round: 7 });
        let mut page_one = None;
        let mut hits = Vec::new();
        let mut done = false;
        while !done || page_one.is_none() || links_two.is_none() {
            match engine.rx.recv_timeout(Duration::from_secs(20)).expect("the engine does not answer") {
                Reply::Opened { pages, outline, .. } => {
                    assert_eq!(pages.len(), 2);
                    let titles: Vec<(usize, &str)> = outline.iter().map(|e| (e.level, e.title.as_str())).collect();
                    assert_eq!(titles, vec![(0, "Première page"), (0, "Deuxième page"), (1, "Les liens")]);
                    match &outline[2].target {
                        Some(Target::Page { page: 1, top: Some(t) }) => assert!((t - (1.0 - 420.0 / 595.0)).abs() < 0.01, "{t}"),
                        t => panic!("{t:?}"),
                    }
                    assert!(pages[1][0] > pages[1][1], "page 2 is landscape");
                }
                Reply::Found { round, hits: h, .. } => {
                    assert_eq!(round, 7);
                    hits.extend(h);
                }
                Reply::Text { page: 0, text, .. } => page_one = Some(text),
                Reply::Text { page: 1, links, .. } => links_two = Some(links),
                Reply::SearchDone { .. } => done = true,
                Reply::Failed { error, .. } => panic!("{error}"),
                _ => {}
            }
        }
        // "Bonjour" once on page 1, twice on page 2, whatever the case
        assert_eq!(hits.iter().map(|h| h.page).collect::<Vec<_>>(), vec![0, 1, 1]);
        // the first one is in the top part of page 1, left side
        let r = hits[0].rects[0];
        assert!(r[1] < 0.2 && r[0] < 0.5 && r[2] > r[0] && r[3] > r[1], "{r:?}");
        // the text of page 1, with a box on each letter of "Bonjour"
        let t = page_one.expect("no text for page 1");
        let all = crate::select::Selection { anchor: crate::select::Pos { page: 0, index: 0 }, head: crate::select::Pos { page: 0, index: usize::MAX } };
        let s = crate::select::text(&all, |_| Some(&t));
        assert!(s.starts_with("Bonjour rustyPDF") && s.contains("\nPage une"), "{s:?}");
        // two sizes, two paragraphs
        let md = crate::markdown::markdown(&all, |_| Some(&t));
        assert!(md.contains("Bonjour rustyPDF\n\n") && md.ends_with("Page une"), "{md:?}");
        // page 2: back to page 1 (100 points under its top), a web link, a web address in the text
        let links = links_two.expect("no links for page 2");
        let targets: Vec<&Target> = links.iter().map(|l| &l.target).collect();
        assert_eq!(targets.len(), 3, "{links:?}");
        match targets[0] {
            Target::Page { page: 0, top: Some(t) } => assert!((t - 100.0 / 842.0).abs() < 0.01, "{t}"),
            t => panic!("{t:?}"),
        }
        assert_eq!(targets[1], &Target::Url("https://example.com/rustypdf".into()));
        assert_eq!(targets[2], &Target::Url("https://www.example.org/doc".into()));
        let b = t.rects[0].expect("no box on the B");
        assert!((b[0] - r[0]).abs() < 0.02, "{b:?} {r:?}");
    }

    #[test]
    fn closing_forgets_the_document() {
        let mut q = Queue::default();
        q.want(1, vec![job(0)], 0);
        q.forget(1);
        assert!(q.is_empty());
        assert_eq!(q.next(), None);
    }
}
