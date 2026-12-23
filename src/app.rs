//! The window: tabs in the title bar, a toolbar, the page column, miniatures on the side.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::TryRecvError;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontId, Id, Key, Modifiers, PointerButton, Rect, ResizeDirection, Sense, Stroke, StrokeKind,
    TextureHandle, TextureOptions, Ui, ViewportCommand, pos2, vec2,
};

use crate::budget::{self, Picture};
use crate::default_app;
use crate::disk::{self, Disk};
use crate::engine::{DocId, Engine, Job, Reply, Request};
use crate::icons::{self, Icon};
use crate::inbox::Inbox;
use crate::lang::{french, tr, trf};
use crate::layout::{self, Layout, Spread, ZoomMode};
use crate::leaving::Leaving;
use crate::links::{self, Link, Target};
use crate::markdown;
use crate::outline::{self, Entry};
use crate::panes::Panes;
use crate::print;
use crate::resume::{self, Positions};
use crate::search::{self, Hit};
use crate::select::{self, PageText, Pos, Selection};
use crate::tabbar;
use crate::theme::{self, Palette};
use crate::watch::Watch;

const TITLE_H: f32 = 40.0;
const TOOLBAR_H: f32 = 44.0;
const STATUS_H: f32 = 30.0;
/// Same width for the thumbnails and the outline: the panel never jumps.
const SIDEBAR_W: f32 = 220.0;
const OUTLINE_ROW: f32 = 26.0;
const RESIZE_EDGE: f32 = 6.0;
/// Between two documents side by side, and the strip with their name.
const PANE_GAP: f32 = 8.0;
const PANE_HEAD: f32 = 30.0;
/// How often the recent documents are looked for on disk again.
const RECENT_AGAIN: Duration = Duration::from_secs(5);
/// How often the files on screen are looked at, and once one of them has moved.
const LOOK_AGAIN: Duration = Duration::from_secs(2);
const LOOK_CLOSER: Duration = Duration::from_millis(1500);
/// The band that says a file has changed.
const NOTICE_H: f32 = 40.0;
/// Recent documents shown at most.
const RECENT_SHOWN: usize = 10;

pub struct Options {
    pub files: Vec<PathBuf>,
    pub screenshot: Option<PathBuf>,
    pub sidebar: Option<bool>,
    pub page: Option<usize>,
    pub theme: Option<String>,
    /// Printer name and output file: print the first PDF without a dialog, then quit.
    pub print_to: Option<(String, Option<PathBuf>)>,
    /// Text to search as soon as the PDF is open (for tests).
    pub find: Option<String>,
    /// A mouse drag played before the screenshot, the selected text written beside it (for tests).
    pub drag: Option<[f32; 4]>,
    /// The drag is a single click.
    pub click: bool,
    /// Made with the right button.
    pub right: bool,
    /// Clicks made after the first one (for tests).
    pub then: Vec<[f32; 2]>,
    /// The first two PDFs side by side.
    pub beside: bool,
    /// Down arrow presses after the click (for tests).
    pub down: u32,
    /// Typed in the password field, then Enter (for tests).
    pub password: Option<String>,
    /// Time to wait before the clicks and the screenshot (for tests).
    pub wait: Duration,
    /// Where the reading positions are kept; None: not kept.
    pub positions: Option<PathBuf>,
}

/// The usual file of the reading positions: in %LOCALAPPDATA%\rustypdf, wherever the program is.
pub fn positions_file() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("rustypdf").join("positions.txt"))
}

/// The window, as Windows knows it (0: not known).
pub fn window_of(w: &impl raw_window_handle::HasWindowHandle) -> isize {
    match w.window_handle().map(|h| h.as_raw()) {
        Ok(raw_window_handle::RawWindowHandle::Win32(h)) => h.hwnd.get(),
        _ => 0,
    }
}

enum DocState {
    Loading,
    /// Waiting for its password.
    Locked,
    Ready(Vec<[f32; 2]>),
    Failed(String),
}

struct PageTex {
    width: u32,
    tex: TextureHandle,
}

/// The password asked for by a protected document. Never written anywhere: it goes to the
/// engine once, and is asked again at the next opening.
#[derive(Default)]
struct Password {
    typed: String,
    /// One was already sent, and refused if the document is still locked.
    sent: bool,
    focus: bool,
    /// To try once the file has been read again.
    to_try: Option<String>,
}

/// The search bar of a tab and what it found.
#[derive(Default)]
struct Find {
    open: bool,
    query: String,
    round: u64,
    hits: Vec<Hit>,
    done: bool,
    current: Option<usize>,
    /// The page being read when the search started: the first match shown is from there on.
    from_page: usize,
    /// The document has just been read again: the first match does not move the page.
    still: bool,
    focus: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Pages,
    Outline,
}

struct Tab {
    id: DocId,
    path: PathBuf,
    /// The size of the file and its real path, once the disk has answered.
    file_size: Option<u64>,
    real: Option<PathBuf>,
    name: String,
    state: DocState,
    zoom_mode: ZoomMode,
    zoom: f32,
    scroll_y: f32,
    view: [f32; 2],
    jump: Option<f32>,
    pending_page: Option<usize>,
    /// Where the document was left last time, applied once its zoom is known.
    pending_anchor: Option<(usize, f32)>,
    /// Whether the file has changed since it was read.
    watch: Watch,
    /// The file is being read again; the version before stays on screen meanwhile.
    reloading: bool,
    /// A version of it has been on screen.
    opened: bool,
    /// Where to come back once it is read.
    reload_at: Option<(usize, f32)>,
    /// Quarter turns clockwise the pages are shown with (the file is left as it is).
    rot: u8,
    spread: Spread,
    /// How to pair the pages when two are shown: the reader's choice, or what the file says.
    /// None: not known yet.
    paired: Option<Spread>,
    /// Page sizes as shown, once turned.
    shown: Vec<[f32; 2]>,
    pages: HashMap<usize, PageTex>,
    thumbs: HashMap<usize, TextureHandle>,
    wanted: Vec<Job>,
    /// The miniatures the side panel lacks, this frame.
    thumb_jobs: Vec<Job>,
    /// The last picture received, and those that cannot be drawn.
    seen: u64,
    blank: HashSet<Job>,
    /// The pages and the miniatures on screen or about to be, and when that was.
    near: Range<usize>,
    thumbs_near: Range<usize>,
    shown_at: u64,
    current: usize,
    page_field: String,
    /// What the field said before the reader typed in it.
    page_field_was: String,
    thumb_follow: bool,
    find: Find,
    password: Password,
    /// Text of the pages read so far (to select it), and the pages already asked for.
    texts: HashMap<usize, PageText>,
    texts_asked: HashSet<usize>,
    /// Links of the pages read so far.
    links: HashMap<usize, Vec<Link>>,
    outline: Vec<Entry>,
    folded: HashSet<usize>,
    side: Side,
    /// Bring the entry being read into sight in the outline.
    outline_follow: bool,
    outline_cur: Option<usize>,
    /// The entry just clicked, shown as the one being read until the pages scroll
    /// (with the scroll position once landed).
    outline_pick: Option<(usize, Option<f32>)>,
    sel: Option<Selection>,
    /// Ctrl+C waits for the text of every selected page (true: as Markdown), as long as
    /// the selection stays the same.
    copy_pending: Option<(bool, Selection)>,
}

impl Tab {
    fn new(id: DocId, path: PathBuf) -> Self {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
        Self {
            id,
            path,
            file_size: None,
            real: None,
            name,
            state: DocState::Loading,
            zoom_mode: ZoomMode::Auto,
            zoom: 0.0,
            scroll_y: 0.0,
            view: [800.0, 600.0],
            jump: None,
            pending_page: None,
            pending_anchor: None,
            watch: Watch::default(),
            reloading: false,
            opened: false,
            reload_at: None,
            rot: 0,
            spread: Spread::Single,
            paired: None,
            shown: Vec::new(),
            pages: HashMap::new(),
            thumbs: HashMap::new(),
            wanted: Vec::new(),
            thumb_jobs: Vec::new(),
            seen: 0,
            blank: HashSet::new(),
            near: 0..0,
            thumbs_near: 0..0,
            shown_at: 0,
            current: 0,
            page_field: "1".into(),
            page_field_was: "1".into(),
            thumb_follow: true,
            find: Find::default(),
            password: Password::default(),
            texts: HashMap::new(),
            texts_asked: HashSet::new(),
            links: HashMap::new(),
            outline: Vec::new(),
            folded: HashSet::new(),
            side: Side::Pages,
            outline_follow: true,
            outline_cur: None,
            outline_pick: None,
            sel: None,
            copy_pending: None,
        }
    }

    /// The document is open. egui keeps scroll offsets between sessions by tab id,
    /// and ids start again at each launch: without this jump, a new document opens
    /// where an old one was left.
    fn ready(&mut self, pages: Vec<[f32; 2]>) {
        self.shown = pages.iter().map(|&s| layout::turn_size(self.rot, s)).collect();
        self.state = DocState::Ready(pages);
        self.jump = Some(0.0);
    }

    /// The page being read and how far down it is.
    fn place(&self) -> Option<(usize, f32)> {
        (self.page_count() > 0 && self.zoom > 0.0).then(|| self.layout().anchor(self.scroll_y + layout::MARGIN))
    }

    /// It needs its password. Read again: its place is kept for once the password is there.
    fn locked(&mut self) {
        if std::mem::take(&mut self.reloading) {
            self.reload_at = self.reload_at.or(self.place());
        }
        self.state = DocState::Locked;
        self.password.focus = true;
    }

    /// The file has been read again: the new pages take the place of the old ones, and the reader
    /// stays where they were (on the last page if the document is now shorter).
    fn refreshed(&mut self, pages: Vec<[f32; 2]>, outline: Vec<Entry>) {
        let last = pages.len().saturating_sub(1);
        self.reload_at = self.reload_at.or(self.place()).map(|(p, f)| if p <= last { (p, f) } else { (last, 0.0) });
        self.current = self.current.min(last);
        self.ready(pages);
        // all that came from the version before
        self.pages.clear();
        self.thumbs.clear();
        self.wanted.clear();
        self.thumb_jobs.clear();
        self.blank.clear();
        self.texts.clear();
        self.texts_asked.clear();
        self.links.clear();
        (self.sel, self.copy_pending) = (None, None);
        self.find.hits.clear();
        (self.find.current, self.find.done, self.find.still, self.find.from_page) = (None, false, true, self.current);
        // the chapters folded by the reader stay so, unless there are others now
        if outline.len() != self.outline.len() {
            self.folded = outline::first_folded(&outline);
        }
        if outline.is_empty() {
            self.side = Side::Pages;
        }
        self.outline = outline;
        (self.outline_cur, self.outline_pick, self.outline_follow) = (None, None, true);
    }

    /// The search has its first match: shows it, unless the page has to stay where it is.
    fn first_hit(&mut self, i: usize) {
        if self.find.still {
            self.find.current = Some(i);
        } else {
            self.show_hit(i);
        }
    }

    /// Turns the pages a quarter clockwise (or back), staying on the same page.
    fn turn(&mut self, clockwise: bool) {
        self.rot = (self.rot + if clockwise { 1 } else { 3 }) % 4;
        if let DocState::Ready(p) = &self.state {
            self.shown = p.iter().map(|&s| layout::turn_size(self.rot, s)).collect();
            // once the new zoom is known
            self.pending_page = Some(self.current);
        }
    }

    /// Shows one page per row or two, staying on the same page.
    fn set_spread(&mut self, spread: Spread) {
        self.spread = spread;
        if self.page_count() > 0 {
            self.pending_page = Some(self.current);
        }
    }

    /// One page or two. The first time, the engine looks in the file for the side of the odd pages.
    fn toggle_spread(&mut self, engine: &Result<Engine, String>) {
        if self.spread != Spread::Single {
            return self.set_spread(Spread::Single);
        }
        if self.paired.is_none()
            && let Ok(e) = engine
        {
            e.send(Request::Facing { doc: self.id, path: self.path.clone() });
        }
        self.set_spread(self.paired.unwrap_or(Spread::Book));
    }

    /// The odd pages to the other side (or two pages, when there was one).
    fn shift_spread(&mut self, engine: &Result<Engine, String>) {
        if self.spread == Spread::Single {
            return self.toggle_spread(engine);
        }
        let s = self.spread.shifted();
        self.paired = Some(s);
        self.set_spread(s);
    }

    /// The next page, or the next two when they are side by side; the same backwards.
    fn step_page(&mut self, forward: bool) {
        let page = self.layout().step(self.current, forward);
        self.go_to_page(page);
    }

    /// A height on the page (fraction, from the file) as shown, as near as it goes.
    fn shown_top(&self, top: f32) -> f32 {
        match self.rot {
            0 => top,
            2 => 1.0 - top,
            _ => 0.0,
        }
    }

    /// Asks the engine for the text of `pages` not asked for yet.
    fn ask_texts(&mut self, engine: &Result<Engine, String>, pages: impl IntoIterator<Item = usize>) {
        let Ok(e) = engine else { return };
        for page in pages {
            if self.texts_asked.insert(page) {
                e.send(Request::Text { doc: self.id, page });
            }
        }
    }

    /// The whole document.
    fn select_all(&mut self, engine: &Result<Engine, String>) {
        let n = self.page_count();
        if n == 0 {
            return;
        }
        self.sel = Some(Selection { anchor: Pos { page: 0, index: 0 }, head: Pos { page: n - 1, index: usize::MAX } });
        self.ask_texts(engine, 0..n);
    }

    fn ask_copy(&mut self, md: bool) {
        self.copy_pending = self.sel.map(|s| (md, s));
    }

    /// The copy asked for, forgotten if the selection has changed since: the next text selected
    /// must not be copied by itself.
    fn pending_copy(&mut self) -> Option<bool> {
        self.copy_pending = self.copy_pending.filter(|(_, s)| self.sel == Some(*s));
        self.copy_pending.map(|(md, _)| md)
    }

    /// The selected text once every page of it is read, else None (and asks for the rest).
    fn take_copy(&mut self, engine: &Result<Engine, String>, md: bool) -> Option<String> {
        let sel = self.sel?;
        self.ask_texts(engine, sel.pages());
        if !sel.pages().all(|p| self.texts.contains_key(&p)) {
            return None;
        }
        self.copy_pending = None;
        let get = |p| self.texts.get(&p);
        Some(if md { markdown::markdown(&sel, get) } else { select::text(&sel, get) })
    }

    fn page_sizes(&self) -> &[[f32; 2]] {
        match &self.state {
            DocState::Ready(_) => &self.shown,
            _ => &[],
        }
    }

    fn page_count(&self) -> usize {
        self.page_sizes().len()
    }

    fn layout(&self) -> Layout {
        layout::layout(self.page_sizes(), self.zoom.max(layout::ZOOM_MIN), self.spread)
    }

    fn go_to_page(&mut self, page: usize) {
        let n = self.page_count();
        if n == 0 {
            self.pending_page = Some(page);
            return;
        }
        let page = page.min(n - 1);
        let l = self.layout();
        // the page's top edge, with half a gap above it (not the end of the previous page)
        self.jump = Some(if page == 0 { 0.0 } else { l.tops[page] - layout::PAGE_GAP / 2.0 });
        self.current = page;
        self.thumb_follow = true;
    }

    /// Up or down arrow in the side panel: the next page, or the next chapter of the outline.
    fn side_step(&mut self, down: bool) {
        if self.side == Side::Outline && !self.outline.is_empty() {
            let rows = outline::visible(&self.outline, &self.folded);
            let cur = self.outline_pick.map(|(i, _)| i).or(self.outline_cur);
            let Some(i) = outline::step(&self.outline, &rows, cur, down) else { return };
            self.outline_pick = Some((i, None));
            if let Some(Target::Page { page, top }) = self.outline[i].target.clone() {
                self.go_to(page, top);
            }
        } else {
            self.step_page(down);
        }
    }

    /// Follows a link to a page: its top, or the point `top` (fraction of the page) a little
    /// under the top of the view.
    fn go_to(&mut self, page: usize, top: Option<f32>) {
        match top {
            Some(f) if page < self.page_count() => {
                let l = self.layout();
                let f = self.shown_top(f);
                self.jump = Some((l.tops[page] + f * l.sizes[page][1] - 12.0).max(0.0));
                self.current = page;
                self.thumb_follow = true;
            }
            _ => self.go_to_page(page),
        }
    }

    /// Scrolls to match `i` of the search, a third of the way down the view.
    fn show_hit(&mut self, i: usize) {
        let Some(hit) = self.find.hits.get(i) else { return };
        let (page, top) = (hit.page, hit.rects.first().map_or(0.0, |&r| layout::turn_rect(self.rot, r)[1]));
        self.find.current = Some(i);
        let l = self.layout();
        let (Some(t), Some(s)) = (l.tops.get(page), l.sizes.get(page)) else { return };
        self.jump = Some((t + top * s[1] - self.view[1] / 3.0).max(0.0));
        self.thumb_follow = true;
    }

    fn step_hit(&mut self, forward: bool) {
        if let Some(i) = search::step(self.find.current, self.find.hits.len(), forward) {
            self.show_hit(i);
        }
    }
}

pub struct RustyPdf {
    engine: Result<Engine, String>,
    tabs: Vec<Tab>,
    active: usize,
    next_id: DocId,
    inbox: Inbox,
    sidebar: bool,
    screenshot: Option<PathBuf>,
    shot_done: Arc<AtomicBool>,
    shot_asked: bool,
    drag: Option<[f32; 4]>,
    click: bool,
    then: Vec<[f32; 2]>,
    right: bool,
    down: u32,
    drag_step: u32,
    wait: Duration,
    test_password: Option<String>,
    /// The side panel has the arrows: the last click was in it.
    side_focus: bool,
    side_rect: Option<Rect>,
    positions: Positions,
    positions_file: Option<PathBuf>,
    disk: Disk,
    /// When the files on screen were last looked at.
    looked: Option<Instant>,
    /// The recent documents found on disk, and when they were asked for.
    recent_found: Vec<PathBuf>,
    recent_asked: Option<Instant>,
    recent_waiting: bool,
    /// Every drive has answered at least once.
    recent_complete: bool,
    /// How far the row of tabs is scrolled, and the active tab last brought into sight, in what room.
    tab_scroll: f32,
    tab_in_sight: Option<(DocId, f32)>,
    /// Frames drawn so far.
    frame: u64,
    /// The window size of the last frame, and for how many frames it has not changed.
    test_size: (Option<Rect>, u32),
    started: Instant,
    /// The window, as Windows knows it (owner of the print dialog).
    hwnd: isize,
    /// A short message in the status bar, and when it was set.
    status: Option<(String, Instant)>,
    print_to: Option<(String, Option<PathBuf>)>,
    print_sent: bool,
    /// Documents on their way to the printer, and since when the window waits for them to close.
    printing: usize,
    leaving: Leaving,
    /// Where the pages are on screen (the search bar sits in its top right corner).
    doc_rect: Rect,
    panes: Panes,
    /// Where the document beside the active one is on screen.
    other_rect: Option<Rect>,
    /// Whether Windows opens PDFs with rustyPDF, and whether that was looked at.
    is_default: bool,
    default_known: bool,
    was_focused: bool,
}

impl RustyPdf {
    pub fn new(cc: &eframe::CreationContext<'_>, opts: Options, inbox: Inbox) -> Self {
        theme::install(&cc.egui_ctx);
        match opts.theme.as_deref() {
            Some("dark") => cc.egui_ctx.set_theme(egui::Theme::Dark),
            Some("light") => cc.egui_ctx.set_theme(egui::Theme::Light),
            _ => {}
        }
        let lib_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default();
        let ctx = cc.egui_ctx.clone();
        let engine = Engine::start(&lib_dir, move || ctx.request_repaint());
        let stored_sidebar = cc.storage.and_then(|s| s.get_string("sidebar")).map(|v| v == "1");
        // there but unreadable: this session keeps no position, the file stays as it is
        let (positions, positions_file) = match opts.positions.map(|f| (Positions::load(&f), f)) {
            Some((Ok(p), f)) => (p, Some(f)),
            _ => (Positions::default(), None),
        };
        let ctx = cc.egui_ctx.clone();
        let mut app = Self {
            engine,
            tabs: Vec::new(),
            active: 0,
            next_id: 1,
            inbox,
            sidebar: opts.sidebar.or(stored_sidebar).unwrap_or(true),
            screenshot: opts.screenshot,
            shot_done: Arc::new(AtomicBool::new(false)),
            shot_asked: false,
            drag: opts.drag,
            click: opts.click,
            then: opts.then,
            right: opts.right,
            down: opts.down,
            drag_step: 0,
            wait: opts.wait,
            test_password: opts.password,
            side_focus: false,
            side_rect: None,
            positions,
            positions_file,
            disk: Disk::new(move || ctx.request_repaint()),
            looked: None,
            recent_found: Vec::new(),
            recent_asked: None,
            recent_waiting: false,
            recent_complete: false,
            tab_scroll: 0.0,
            tab_in_sight: None,
            frame: 0,
            test_size: (None, 0),
            started: Instant::now(),
            hwnd: 0,
            status: None,
            print_to: opts.print_to,
            print_sent: false,
            printing: 0,
            leaving: Leaving::default(),
            doc_rect: Rect::NOTHING,
            panes: Panes::default(),
            other_rect: None,
            is_default: true,
            default_known: false,
            was_focused: false,
        };
        app.open_all(opts.files);
        // the list is usually there in a blink: better than a window that fills up later
        app.ask_recent();
        let start = Instant::now();
        while app.recent_waiting
            && let Ok(a) = app.disk.rx.recv_timeout(Duration::from_millis(150).saturating_sub(start.elapsed()))
        {
            app.disk_answer(a);
        }
        if opts.beside && app.tabs.len() > 1 {
            app.active = 0;
            app.panes.show(app.tabs[0].id, app.tabs[1].id);
        }
        if let (Some(page), Some(tab)) = (opts.page, app.tabs.get_mut(app.active)) {
            tab.pending_page = Some(page.saturating_sub(1));
            tab.pending_anchor = None;
        }
        if let (Some(q), Some(tab)) = (opts.find, app.tabs.get_mut(app.active)) {
            tab.find.open = true;
            tab.find.query = q;
        }
        app
    }

    fn open_all(&mut self, paths: Vec<PathBuf>) {
        for p in paths {
            self.open(p);
        }
    }

    fn open(&mut self, path: PathBuf) {
        self.leaving.cancel();
        // already open: show that tab
        if let Some(i) = self.tabs.iter().position(|t| resume::key(&t.path) == resume::key(&path)) {
            self.activate(i);
            // it had failed: the drive may be back, or the file mended
            let t = &mut self.tabs[i];
            if self.engine.is_ok() && matches!(t.state, DocState::Failed(_)) {
                t.state = DocState::Loading;
                self.disk.file(t.id, t.path.clone());
            }
            return;
        }
        let id = self.next_id;
        self.next_id += 1;
        // the engine gets it once the disk has answered
        self.disk.file(id, path.clone());
        let mut tab = Tab::new(id, path);
        (tab.pending_anchor, tab.rot, tab.spread) = self.positions.get(&tab.path);
        tab.paired = (tab.spread != Spread::Single).then_some(tab.spread);
        if let Err(err) = &self.engine {
            tab.state = DocState::Failed(err.clone());
        }
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
        forget_hidden_copies(&mut self.tabs, [Some(id), self.panes.other]);
    }

    /// Shows tab `i`. With two documents side by side, it takes the active pane, or the
    /// keyboard when it is the other one.
    fn activate(&mut self, i: usize) {
        if let (Some(a), Some(t)) = (self.tabs.get(self.active), self.tabs.get(i)) {
            let t_id = t.id;
            self.panes.activate(a.id, t_id);
            self.active = i;
            self.looked = None;
            forget_hidden_copies(&mut self.tabs, [Some(t_id), self.panes.other]);
        }
    }

    /// Takes tab `i` out of the panes (the tab stays), leaving the other one alone.
    fn leave_pane(&mut self, i: usize) {
        let (Some(a), Some(t)) = (self.tabs.get(self.active), self.tabs.get(i)) else { return };
        if let Some(next) = self.panes.leave(a.id, t.id) {
            self.active = self.tabs.iter().position(|t| t.id == next).unwrap_or(0);
        }
    }

    /// Reads the file of tab `i` again.
    fn reload(&mut self, i: usize) {
        let Some(t) = self.tabs.get_mut(i) else { return };
        if self.engine.is_err() || t.reloading || matches!(t.state, DocState::Loading) {
            return;
        }
        // its pages stay on screen until the new ones are there
        t.reloading = matches!(t.state, DocState::Ready(_));
        if !t.reloading {
            t.state = DocState::Loading;
        }
        t.password = Password::default();
        self.disk.file(t.id, t.path.clone());
    }

    /// Looks from time to time whether the files on screen have changed.
    fn look_at_files(&mut self, ctx: &egui::Context) {
        // minimized: nobody to tell
        if self.engine.is_err() || ctx.input(|i| i.viewport().minimized == Some(true)) {
            return;
        }
        let shown = [self.tabs.get(self.active).map(|t| t.id), self.panes.other];
        let mut on_screen: Vec<&mut Tab> = self.tabs.iter_mut().filter(|t| shown.contains(&Some(t.id))).collect();
        if on_screen.is_empty() {
            return;
        }
        let every = if on_screen.iter().any(|t| t.watch.unsettled()) { LOOK_CLOSER } else { LOOK_AGAIN };
        let since = self.looked.map_or(every, |t| t.elapsed());
        if since < every {
            ctx.request_repaint_after(every - since);
            return;
        }
        self.looked = Some(Instant::now());
        ctx.request_repaint_after(every);
        for t in &mut on_screen {
            if !t.watch.looking && !t.reloading && !matches!(t.state, DocState::Loading) {
                t.watch.looking = true;
                self.disk.look(t.id, t.path.clone(), t.watch.waiting_for());
            }
        }
    }

    fn close(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        self.remember(i);
        // back among the recent ones, without waiting for the disk to be asked again
        let path = self.tabs[i].path.clone();
        if self.positions.rank(&path).is_some() && self.tabs[i].page_count() > 0 {
            self.recent_found.retain(|p| resume::key(p) != resume::key(&path));
            self.recent_found.push(path);
            self.recent_found.sort_by_key(|p| self.positions.rank(p));
        }
        self.close_tab(i);
    }

    fn close_tab(&mut self, i: usize) {
        self.leave_pane(i);
        let tab = self.tabs.remove(i);
        if let Ok(e) = &self.engine {
            e.send(Request::Close { doc: tab.id });
        }
        if self.active > i || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
    }

    /// Notes where tab `i` is, to reopen it there.
    fn remember(&mut self, i: usize) {
        let Some(t) = self.tabs.get(i) else { return };
        // not shown yet: what was remembered still holds
        if self.positions_file.is_none() || t.pending_anchor.is_some() {
            return;
        }
        let Some((page, frac)) = t.reload_at.or(t.place()) else { return };
        self.positions.put(&t.path, page, frac, t.rot, t.spread);
    }

    /// What the disk has answered.
    fn disk_answer(&mut self, a: disk::Answer) {
        match a {
            disk::Answer::Recent { mut found, over } => {
                // forgotten while the disk was looking
                found.retain(|p| self.positions.rank(p).is_some());
                // a part of the list is better than nothing, not than the whole one of last time
                if over || !self.recent_complete {
                    self.recent_found = found;
                }
                self.recent_complete |= over;
                self.recent_waiting = !over;
            }
            disk::Answer::File { doc, found } => {
                let Some(t) = self.tabs.iter_mut().find(|t| t.id == doc) else { return };
                let f = match found {
                    Ok(f) => f,
                    Err(e) => {
                        // it cannot be read again: what is on screen stays
                        if std::mem::take(&mut t.reloading) && t.page_count() > 0 {
                            self.status = Some((e, Instant::now()));
                        } else {
                            t.state = DocState::Failed(e);
                        }
                        return;
                    }
                };
                t.watch.read(f.stamp);
                (t.file_size, t.real) = (Some(f.stamp.size), f.real);
                let path = t.path.clone();
                let password = t.password.to_try.take();
                // the same file by another way (another drive letter, a link): one tab is enough
                if let Some((extra, first)) = twin(&self.tabs) {
                    let was_active = extra == self.active;
                    let gone = self.tabs[extra].id;
                    self.close_tab(extra);
                    if was_active && let Some(k) = self.tabs.iter().position(|t| t.id == first) {
                        self.activate(k);
                    }
                    if gone == doc {
                        return;
                    }
                }
                if self.positions_file.is_some() {
                    self.positions.touch(&path);
                }
                if let Ok(e) = &self.engine {
                    e.send(Request::Open { doc, path, bytes: f.bytes, password });
                }
            }
            disk::Answer::Seen { doc, stamp, written } => {
                if let Some(t) = self.tabs.iter_mut().find(|t| t.id == doc) {
                    t.watch.saw(stamp, written, Instant::now());
                }
            }
            disk::Answer::NoFolder => self.status = Some((tr("This folder no longer exists", "Ce dossier n'existe plus").into(), Instant::now())),
        }
    }

    /// Looks for the recent documents on disk, on a thread of its own.
    fn ask_recent(&mut self) {
        self.recent_asked = Some(Instant::now());
        self.recent_waiting = true;
        // more than shown: some of them may get opened before the next time
        self.disk.recent(self.positions.recent(usize::MAX, |_| true), RECENT_SHOWN + self.tabs.len());
    }

    /// The recent documents still on disk, open ones left out.
    fn recent(&mut self, n: usize) -> Vec<PathBuf> {
        if !self.recent_waiting && self.recent_asked.is_none_or(|t| t.elapsed() > RECENT_AGAIN) {
            self.ask_recent();
        }
        let open: HashSet<String> = self.tabs.iter().map(|t| resume::key(&t.path)).collect();
        self.recent_found.iter().filter(|p| !open.contains(&resume::key(p))).take(n).cloned().collect()
    }

    fn store_positions(&mut self) {
        for i in 0..self.tabs.len() {
            self.remember(i);
        }
        if let Some(f) = &self.positions_file {
            // on failure, what changed is kept for the next time
            let _ = self.positions.store(f);
        }
    }

    fn pick_files(&mut self) {
        if let Some(files) = rfd::FileDialog::new().add_filter("PDF", &["pdf"]).set_title(tr("Open a PDF", "Ouvrir un PDF")).pick_files() {
            self.open_all(files);
        }
    }

    /// Picks a PDF and shows it on the right of the one being read.
    fn pick_beside(&mut self) {
        let reading = self.active;
        let Some(file) = rfd::FileDialog::new().add_filter("PDF", &["pdf"]).set_title(tr("Open a PDF side by side", "Ouvrir un PDF à côté")).pick_file()
        else {
            return;
        };
        self.open(file);
        let opened = self.tabs[self.active].id;
        self.activate(reading);
        self.panes.show(self.tabs[reading].id, opened);
    }

    fn poll_engine(&mut self, ctx: &egui::Context) {
        let Ok(engine) = &self.engine else { return };
        let mut stopped = false;
        loop {
            let reply = match engine.rx.try_recv() {
                Ok(r) => r,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    stopped = true;
                    break;
                }
            };
            match reply {
                Reply::Opened { doc, pages, outline } => {
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == doc) {
                        t.reloading = false;
                        let again = std::mem::replace(&mut t.opened, true);
                        if again {
                            t.refreshed(pages, outline);
                            self.status = Some((tr("PDF reloaded", "PDF rechargé").into(), Instant::now()));
                        } else {
                            t.ready(pages);
                            // a document with an outline shows it first
                            t.folded = outline::first_folded(&outline);
                            if !outline.is_empty() {
                                t.side = Side::Outline;
                            }
                            t.outline = outline;
                        }
                        // a search asked before the document was open, or about the version before
                        if (t.find.open || again) && !t.find.query.is_empty() {
                            t.find.round += 1;
                            engine.send(Request::Search { doc, query: t.find.query.clone(), round: t.find.round });
                        }
                    }
                }
                Reply::Locked { doc } => {
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == doc) {
                        t.locked();
                    }
                }
                Reply::Facing { doc, spread } => {
                    // unless the reader has chosen in the meantime
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == doc && t.paired.is_none()) {
                        let s = spread.unwrap_or(Spread::Book);
                        t.paired = Some(s);
                        if t.spread != Spread::Single && t.spread != s {
                            t.set_spread(s);
                        }
                    }
                }
                Reply::Failed { doc, error } => {
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == doc) {
                        // the engine has kept the version on screen
                        if std::mem::take(&mut t.reloading) && t.page_count() > 0 {
                            self.status = Some((error, Instant::now()));
                        } else {
                            t.state = DocState::Failed(error);
                        }
                    }
                }
                Reply::Rendered { doc, job, serial, picture } => {
                    let Some(t) = self.tabs.iter_mut().find(|t| t.id == doc) else { continue };
                    t.seen = serial;
                    t.wanted.retain(|j| *j != job);
                    let Some(p) = picture else {
                        t.blank.insert(job);
                        continue;
                    };
                    let image = egui::ColorImage::from_rgba_unmultiplied(p.size, &p.rgba);
                    let name = format!("{doc}-{}-{}", job.page, job.thumb);
                    let tex = ctx.load_texture(name, image, TextureOptions::LINEAR);
                    if job.thumb {
                        t.thumbs.insert(job.page, tex);
                    } else {
                        t.pages.insert(job.page, PageTex { width: job.size[0], tex });
                    }
                }
                Reply::Found { doc, round, hits } => {
                    let Some(t) = self.tabs.iter_mut().find(|t| t.id == doc && t.find.round == round) else { continue };
                    t.find.hits.extend(hits);
                    // show the first match from the page being read, as soon as it is known
                    if t.find.current.is_none()
                        && let Some(i) = t.find.hits.iter().position(|h| h.page >= t.find.from_page)
                    {
                        t.first_hit(i);
                    }
                }
                Reply::SearchDone { doc, round } => {
                    let Some(t) = self.tabs.iter_mut().find(|t| t.id == doc && t.find.round == round) else { continue };
                    t.find.done = true;
                    if t.find.current.is_none()
                        && let Some(i) = search::first_from(&t.find.hits, t.find.from_page)
                    {
                        t.first_hit(i);
                    }
                }
                Reply::Text { doc, page, text, links } => {
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == doc) {
                        t.texts.insert(page, text);
                        t.links.insert(page, links);
                    }
                }
                Reply::Printed { result, .. } => {
                    self.printing = self.printing.saturating_sub(1);
                    if result.is_err() {
                        // stays open, for the reader to see why
                        self.leaving.cancel();
                    }
                    let text = match result {
                        Ok(1) => tr("One page sent to the printer", "Une page envoyée à l'imprimante").to_string(),
                        Ok(n) => trf!("{} pages sent to the printer", "{} pages envoyées à l'imprimante", n),
                        Err(e) => e,
                    };
                    if self.print_to.is_some() {
                        eprintln!("{text}");
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                    self.status = Some((text, Instant::now()));
                }
            }
        }
        if stopped {
            self.engine_stopped(ctx);
        }
    }

    /// The engine is gone for good (a bug on a broken PDF): every tab says so, and the places are kept.
    fn engine_stopped(&mut self, ctx: &egui::Context) {
        self.store_positions();
        let said = tr("The PDF engine has stopped. Close rustyPDF and open it again.", "Le moteur PDF s'est arrêté. Ferme rustyPDF et rouvre-le.");
        self.engine = Err(said.into());
        self.printing = 0;
        self.leaving.cancel();
        for t in &mut self.tabs {
            t.state = DocState::Failed(said.into());
        }
        if self.print_to.is_some() {
            eprintln!("{said}");
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        let n = self.tabs.len();
        let (find, (find_next, find_prev), print) = ctx
            .input_mut(|i| (i.consume_key(Modifiers::COMMAND, Key::F), consume_both(i, Modifiers::NONE, Key::F3), i.consume_key(Modifiers::COMMAND, Key::P)));
        if print {
            self.print_dialog();
        }
        let mut escape_used = false;
        if let Some(t) = self.tabs.get_mut(self.active) {
            if find {
                t.find.open = true;
                t.find.focus = true;
            }
            if t.find.open && (find_next || find_prev) {
                t.step_hit(find_next);
            }
            if t.find.open && ctx.input(|i| i.key_pressed(Key::Escape)) {
                t.find.open = false;
                escape_used = true;
            }
            // selected text: Ctrl+C, Ctrl+A, Escape, unless a text field has the keyboard
            if !ctx.text_edit_focused() {
                // Ctrl+Maj+C (as Markdown) comes as a plain key: egui keeps Copy for Ctrl+C alone
                let md = ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::C));
                let plain = ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy)));
                if (md || plain) && t.sel.is_some_and(|s| !s.is_empty()) {
                    t.ask_copy(md);
                }
                if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::A)) {
                    t.select_all(&self.engine);
                }
                if !escape_used && t.sel.is_some() && ctx.input(|i| i.key_pressed(Key::Escape)) {
                    t.sel = None;
                    escape_used = true;
                }
            }
        }
        let (open, close, (tab_next, tab_prev), next, prev, zin, zout, zreset, fullscreen, escape) = ctx.input_mut(|i| {
            let c = Modifiers::COMMAND;
            (
                i.consume_key(c, Key::O),
                i.consume_key(c, Key::W) || i.consume_key(c, Key::F4),
                consume_both(i, c, Key::Tab),
                i.consume_key(c, Key::PageDown),
                i.consume_key(c, Key::PageUp),
                i.consume_key(c, Key::Plus) || i.consume_key(c, Key::Equals) || i.consume_key(c | Modifiers::SHIFT, Key::Equals),
                i.consume_key(c, Key::Minus),
                i.consume_key(c, Key::Num0),
                i.consume_key(Modifiers::NONE, Key::F11),
                i.key_pressed(Key::Escape) && !escape_used,
            )
        });
        if open {
            self.pick_files();
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F5)) {
            self.reload(self.active);
        }
        if close && n > 0 {
            self.close(self.active);
        }
        if (next || tab_next) && n > 0 {
            self.activate((self.active + 1) % n);
        }
        if (prev || tab_prev) && n > 0 {
            self.activate((self.active + n - 1) % n);
        }
        let is_full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        if fullscreen || (escape && is_full) {
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(!is_full));
        }
        let ((turn_cw, turn_ccw), (two, shift_two)) =
            ctx.input_mut(|i| (consume_both(i, Modifiers::COMMAND, Key::R), consume_both(i, Modifiers::COMMAND, Key::D)));
        if let Some(t) = self.tabs.get_mut(self.active) {
            if turn_cw || turn_ccw {
                t.turn(turn_cw);
            }
            if two {
                t.toggle_spread(&self.engine);
            }
            if shift_two {
                t.shift_spread(&self.engine);
            }
            if zin {
                t.zoom_mode = ZoomMode::Fixed(layout::zoom_in(t.zoom));
            }
            if zout {
                t.zoom_mode = ZoomMode::Fixed(layout::zoom_out(t.zoom));
            }
            if zreset {
                t.zoom_mode = ZoomMode::Fixed(1.0);
            }
            // keys that move through the document, unless a text field has the keyboard
            if !ctx.text_edit_focused() && self.side_focus && self.sidebar {
                let (down, up) =
                    ctx.input_mut(|i| (i.count_and_consume_key(Modifiers::NONE, Key::ArrowDown), i.count_and_consume_key(Modifiers::NONE, Key::ArrowUp)));
                for _ in 0..down {
                    t.side_step(true);
                }
                for _ in 0..up {
                    t.side_step(false);
                }
            }
            if !ctx.text_edit_focused() {
                let page_h = t.view[1] * 0.9;
                let (pgdn, pgup, home, end, left, right) = ctx.input(|i| {
                    (
                        i.key_pressed(Key::PageDown) || (i.key_pressed(Key::Space) && !i.modifiers.shift),
                        i.key_pressed(Key::PageUp) || (i.key_pressed(Key::Space) && i.modifiers.shift),
                        i.key_pressed(Key::Home),
                        i.key_pressed(Key::End),
                        i.key_pressed(Key::ArrowLeft),
                        i.key_pressed(Key::ArrowRight),
                    )
                });
                if pgdn {
                    t.jump = Some(t.scroll_y + page_h);
                }
                if pgup {
                    t.jump = Some((t.scroll_y - page_h).max(0.0));
                }
                if home {
                    t.jump = Some(0.0);
                }
                if end {
                    t.jump = Some(f32::MAX / 4.0);
                }
                if left {
                    t.step_page(false);
                }
                if right {
                    t.step_page(true);
                }
            }
        }
    }

    /// Ctrl+P: the Windows print dialog, then the engine prints in the background.
    fn print_dialog(&mut self) {
        let Some(t) = self.tabs.get(self.active) else { return };
        let (n, doc, title) = (t.page_count(), t.id, t.name.clone());
        if n == 0 {
            return;
        }
        let Ok(engine) = &self.engine else { return };
        if let Some(printer) = print::ask(self.hwnd, n) {
            engine.send(Request::Print { doc, printer, title });
            self.printing += 1;
            self.status = Some((tr("Printing…", "Impression en cours…").into(), Instant::now()));
        }
    }

    /// `--print-to`: prints the first PDF as soon as it is open, without a dialog.
    fn print_unattended(&mut self, ctx: &egui::Context) {
        let Some((name, out)) = self.print_to.clone() else { return };
        if self.print_sent {
            return;
        }
        let Some(t) = self.tabs.first() else { return };
        match &t.state {
            DocState::Loading => return,
            DocState::Locked => {
                eprintln!("{}", tr("This PDF is protected by a password.", "Ce PDF est protégé par un mot de passe."));
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            DocState::Failed(e) => {
                eprintln!("{e}");
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            DocState::Ready(p) => match (print::named(&name, out.as_deref(), p.len()), &self.engine) {
                (Ok(printer), Ok(engine)) => {
                    engine.send(Request::Print { doc: t.id, printer, title: t.name.clone() });
                    self.printing += 1;
                }
                (r, engine) => {
                    let e = r.err().or_else(|| engine.as_ref().err().cloned()).unwrap_or_default();
                    eprintln!("{e}");
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            },
        }
        self.print_sent = true;
    }

    fn start_search(&mut self) {
        let Some(t) = self.tabs.get_mut(self.active) else { return };
        let f = &mut t.find;
        f.round += 1;
        f.hits.clear();
        f.done = false;
        f.current = None;
        f.still = false;
        f.from_page = t.current;
        if let Ok(e) = &self.engine {
            e.send(Request::Search { doc: t.id, query: f.query.clone(), round: f.round });
        }
    }

    fn dropped_files(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        let pdfs: Vec<PathBuf> = dropped.into_iter().filter(|p| is_pdf(p)).collect();
        self.open_all(pdfs);
    }

    fn screenshot_step(&mut self, ctx: &egui::Context) {
        let Some(path) = self.screenshot.clone() else { return };
        if self.shot_done.load(Ordering::SeqCst) {
            self.store_positions();
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        if self.shot_asked {
            ctx.request_repaint();
            return;
        }
        if self.drag.is_some() && self.drag_step < DRAG_DONE {
            ctx.request_repaint_after(Duration::from_millis(30));
            return;
        }
        // a few frames after the last input, for what it changed to show everywhere
        if self.drag.is_some() && self.drag_step > DRAG_DONE && self.drag_step < DRAG_DONE + 10 {
            self.drag_step += 1;
            ctx.request_repaint();
            return;
        }
        if self.drag.is_some() && self.drag_step == DRAG_DONE {
            self.drag_step += 1;
            if let Some(t) = self.tabs.get_mut(self.active) {
                let text = t.take_copy(&self.engine, false).unwrap_or_default();
                let _ = std::fs::write(path.with_extension("txt"), text);
                let md = t.take_copy(&self.engine, true).unwrap_or_default();
                let _ = std::fs::write(path.with_extension("md"), md);
            }
            ctx.request_repaint();
            return;
        }
        let settled = self.tabs.iter().all(|t| !matches!(t.state, DocState::Loading))
            && self.tabs.get(self.active).is_none_or(|t| matches!(t.state, DocState::Locked) || (t.wanted.is_empty() && t.zoom > 0.0))
            && self.tabs.iter().filter(|t| self.panes.other == Some(t.id)).all(|t| t.wanted.is_empty())
            && self.test_password.is_none();
        let waited = self.started.elapsed().saturating_sub(self.wait);
        if (settled && waited > Duration::from_millis(800)) || waited > Duration::from_secs(10) {
            self.shot_asked = true;
            let done = self.shot_done.clone();
            let ctx2 = ctx.clone();
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
                let [w, h] = img.resolution();
                let bytes: Vec<u8> = img.pixels().iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
                if let Some(buf) = image::RgbaImage::from_raw(w as u32, h as u32, bytes) {
                    let _ = buf.save(&path);
                }
                done.store(true, Ordering::SeqCst);
                ctx2.request_repaint();
            })));
        }
        ctx.request_repaint_after(Duration::from_millis(50));
    }
}

/// Frames of the test drag: move, press, ten moves, release, Ctrl+C, Ctrl+Maj+C.
const DRAG_DONE: u32 = 1000;
/// Frames between two test clicks.
const THEN_WAIT: u32 = 30;

impl eframe::App for RustyPdf {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        // the test password, typed once its field has the keyboard
        let locked = self.tabs.get(self.active).is_some_and(|t| matches!(t.state, DocState::Locked));
        if self.test_password.is_some() && locked && ctx.text_edit_focused() {
            raw.events.push(egui::Event::Text(self.test_password.take().unwrap_or_default()));
            raw.events.push(egui::Event::Key { key: Key::Enter, physical_key: Some(Key::Enter), pressed: true, repeat: false, modifiers: Modifiers::NONE });
        }
        let Some([x1, y1, x2, y2]) = self.drag else { return };
        if self.drag_step >= DRAG_DONE {
            return;
        }
        // the window has its final size (it opens, then gets maximized)
        let size = raw.screen_rect;
        self.test_size = if size == self.test_size.0 { (size, self.test_size.1 + 1) } else { (size, 0) };
        // once the page and its text are there
        let ready = self.test_size.1 >= 10
            && (self.tabs.is_empty()
                || self.tabs.get(self.active).is_some_and(|t| {
                    t.texts.contains_key(&t.current)
                        && t.texts_asked.iter().all(|p| t.texts.contains_key(p))
                        && !t.pages.is_empty()
                        && t.jump.is_none()
                        && t.pending_page.is_none()
                        && t.pending_anchor.is_none()
                        && t.wanted.is_empty()
                }));
        if !ready || self.started.elapsed() < Duration::from_millis(800) + self.wait {
            ctx.request_repaint_after(Duration::from_millis(30));
            return;
        }
        let k = self.drag_step;
        let t = (k.saturating_sub(1) as f32 / 10.0).min(1.0);
        let pos = pos2(x1 + (x2 - x1) * t, y1 + (y2 - y1) * t);
        let which = if self.right { PointerButton::Secondary } else { PointerButton::Primary };
        let button = |pressed| egui::Event::PointerButton { pos, button: which, pressed, modifiers: Modifiers::NONE };
        raw.events.push(egui::Event::PointerMoved(pos));
        // a click, then nothing more to play
        if self.click && k >= 1 {
            if k <= 2 {
                raw.events.push(button(k == 1));
            } else if k - 2 <= self.down {
                raw.events.push(egui::Event::Key {
                    key: Key::ArrowDown,
                    physical_key: Some(Key::ArrowDown),
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                });
            }
            if k < 2 + self.down {
                self.drag_step = k + 1;
            } else if let Some(&[x, y]) = self.then.first() {
                // the next click, once the pointer has been there long enough for a menu to open
                let n = k - (2 + self.down);
                let pos = pos2(x, y);
                if n > 0 {
                    raw.events.clear();
                    raw.events.push(egui::Event::PointerMoved(pos));
                }
                let press = |pressed| egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
                match n {
                    THEN_WAIT => raw.events.push(press(true)),
                    n if n > THEN_WAIT => {
                        raw.events.push(press(false));
                        self.then.remove(0);
                    }
                    _ => {}
                }
                self.drag_step = if n > THEN_WAIT { 2 + self.down } else { k + 1 };
            } else {
                self.drag_step = DRAG_DONE;
            }
            ctx.request_repaint();
            return;
        }
        // the same point twice: a triple click instead of a drag
        if x1 == x2 && y1 == y2 && (1..=6).contains(&k) {
            raw.events.push(button(k % 2 == 1));
            self.drag_step += 1;
            ctx.request_repaint();
            return;
        }
        match k {
            1 => raw.events.push(button(true)),
            12 => raw.events.push(button(false)),
            // Ctrl+C, as Windows sends it
            13 => raw.events.push(egui::Event::Copy),
            // as Windows sends Ctrl+Maj+C: a key, not a Copy event
            14 => raw.events.push(egui::Event::Key {
                key: Key::C,
                physical_key: Some(Key::C),
                pressed: true,
                repeat: false,
                modifiers: Modifiers::CTRL | Modifiers::SHIFT | Modifiers::COMMAND,
            }),
            _ => {}
        }
        self.drag_step = if k >= 14 { DRAG_DONE } else { k + 1 };
        ctx.request_repaint();
    }
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        egui::Rgba::TRANSPARENT.to_array()
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.store_positions();
        // a test run leaves the reader's settings alone
        if self.screenshot.is_some() || self.print_to.is_some() {
            return;
        }
        storage.set_string("sidebar", if self.sidebar { "1" } else { "0" }.into());
    }

    /// What comes from elsewhere: other windows, the engine, the disk. Runs even when the window
    /// is minimized or hidden, unlike `ui`.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frame += 1;
        let closing = ctx.input(|i| i.viewport().close_requested());
        // from here on, a PDF opened elsewhere waits for another window
        self.inbox.set_open(!closing);
        let mut stay = false;
        while let Some(paths) = self.inbox.take() {
            stay = closing;
            self.open_all(paths);
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
        }
        self.poll_engine(ctx);
        while let Ok(a) = self.disk.rx.try_recv() {
            self.disk_answer(a);
        }
        self.look_at_files(ctx);
        // the printer has not got every page: the window closes after the last one, or when
        // asked a second time
        if closing && !stay {
            stay = self.leaving.asked(Instant::now(), self.printing);
        }
        if stay {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.inbox.set_open(true);
        }
        if self.leaving.waiting() && (stay || !closing) {
            if self.printing == 0 {
                ctx.send_viewport_cmd(ViewportCommand::Close);
                ctx.request_repaint();
            } else {
                let said = tr(
                    "Printing, the window closes afterwards. Close again to stop.",
                    "Impression en cours, la fenêtre se fermera après. Ferme encore pour arrêter.",
                );
                self.status = Some((said.into(), Instant::now()));
            }
        }
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.hwnd == 0 {
            self.hwnd = window_of(frame);
        }
        // looked at again when the reader comes back, to see the change made in Settings
        let focused = ctx.input(|i| i.focused);
        if !self.default_known || (focused && !self.was_focused) {
            self.is_default = default_app::is_default();
            self.default_known = true;
        }
        self.was_focused = focused;
        self.dropped_files(&ctx);
        // a click in the side panel gives it the arrows, a click elsewhere takes them back
        if let Some(p) = ctx.input(|i| if i.pointer.any_pressed() { i.pointer.interact_pos() } else { None }) {
            self.side_focus = self.sidebar && self.side_rect.is_some_and(|r| r.contains(p));
            // or in the document beside, which becomes the active one
            if self.other_rect.is_some_and(|r| r.contains(p))
                && let Some(i) = self.tabs.iter().position(|t| self.panes.other == Some(t.id))
            {
                self.activate(i);
            }
        }
        self.shortcuts(&ctx);

        let pal = theme::palette(&ctx);
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false) || i.viewport().fullscreen.unwrap_or(false));
        let radius = if maximized { 0 } else { 8 };
        let frame = egui::Frame::new().fill(pal.window).corner_radius(radius).stroke(if maximized { Stroke::NONE } else { Stroke::new(1.0, pal.border) });

        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            if !maximized {
                resize_edges(ui);
            }
            egui::Panel::top("title").exact_size(TITLE_H).frame(egui::Frame::new()).show(ui, |ui| {
                self.title_bar(ui, pal);
            });
            egui::Panel::top("toolbar").exact_size(TOOLBAR_H).frame(egui::Frame::new()).show(ui, |ui| {
                self.toolbar(ui, pal);
            });
            egui::Panel::bottom("status").exact_size(STATUS_H).frame(egui::Frame::new()).show(ui, |ui| {
                self.status_bar(ui, pal);
            });
            if self.sidebar && !self.tabs.is_empty() {
                let side = egui::Panel::left("thumbs")
                    .exact_size(SIDEBAR_W)
                    .resizable(false)
                    .frame(egui::Frame::new().inner_margin(egui::Margin { left: 8, right: 4, top: 0, bottom: 0 }))
                    .show(ui, |ui| self.sidebar_ui(ui, pal));
                self.side_rect = Some(side.response.rect);
            } else {
                self.side_rect = None;
            }
            let content_frame =
                egui::Frame::new().outer_margin(egui::Margin { left: if self.sidebar && !self.tabs.is_empty() { 4 } else { 8 }, right: 8, top: 0, bottom: 0 });
            egui::CentralPanel::default().frame(content_frame).show(ui, |ui| self.panes_ui(ui, pal));
        });
        self.find_bar(&ctx, pal);
        self.drop_pictures();

        self.screenshot_step(&ctx);
        self.print_unattended(&ctx);
    }
}

// ---------- title bar: sidebar toggle, tabs, window buttons ----------

impl RustyPdf {
    fn title_bar(&mut self, ui: &mut Ui, pal: &Palette) {
        let bar = ui.max_rect();
        // the empty part of the bar moves the window (added first, so the buttons win)
        let drag = ui.interact(bar, Id::unique("title-drag"), Sense::click_and_drag());
        if drag.double_clicked() {
            let m = ui.input(|i| i.viewport().maximized.unwrap_or(false));
            ui.send_viewport_cmd(ViewportCommand::Maximized(!m));
        } else if drag.drag_started_by(PointerButton::Primary) {
            ui.send_viewport_cmd(ViewportCommand::StartDrag);
        }

        let controls_w = 46.0 * 3.0;
        let y = bar.center().y;
        // sidebar toggle
        let sb = Rect::from_center_size(pos2(bar.left() + 26.0, y), vec2(32.0, 30.0));
        if icon_button(ui, sb, Icon::Sidebar, 15.0, pal, tr("Page thumbnails", "Miniatures des pages")).clicked() {
            self.sidebar = !self.sidebar;
        }

        // tabs
        let tabs_left = sb.right() + 6.0;
        let plus_w = 32.0;
        let room = (bar.right() - controls_w - 12.0 - plus_w - 8.0 - tabs_left).max(0.0);
        let n = self.tabs.len();
        let tab_w = tabbar::width(n, room);
        let row = Rect::from_min_max(pos2(tabs_left, bar.top()), pos2(tabs_left + room.min(n as f32 * tab_w), bar.bottom()));
        // too many to fit: the wheel scrolls them, and the active one comes into sight
        if ui.rect_contains_pointer(row) {
            let d = ui.input(|i| i.smooth_scroll_delta());
            self.tab_scroll -= d.x + d.y;
        }
        let shown = self.tabs.get(self.active).map(|t| (t.id, room));
        if shown != self.tab_in_sight {
            self.tab_scroll = tabbar::show(self.tab_scroll, self.active, n, room);
            self.tab_in_sight = shown;
        }
        self.tab_scroll = tabbar::clamp(self.tab_scroll, n, room);
        let mut x = tabs_left - self.tab_scroll;
        let whole_bar = ui.clip_rect();
        ui.set_clip_rect(row.intersect(whole_bar));
        let mut to_close = None;
        let mut open_beside = false;
        for i in 0..self.tabs.len() {
            if x >= row.right() || x + tab_w <= row.left() {
                x += tab_w;
                continue;
            }
            let rect = Rect::from_min_size(pos2(x, bar.top() + 5.0), vec2(tab_w - 4.0, bar.height() - 10.0));
            let hit = Rect::from_min_max(pos2(x, bar.top()), pos2(x + tab_w, bar.bottom()));
            let id = self.tabs[i].id;
            let look = TabLook { active: i == self.active, beside: self.panes.other == Some(id), split: self.panes.other.is_some() };
            let others: Vec<(DocId, String)> = self.tabs.iter().filter(|t| t.id != id).map(|t| (t.id, t.name.clone())).collect();
            match tab_ui(ui, rect, hit, &self.tabs[i], look, &others, pal) {
                TabAction::With(other) => self.panes.show(id, other),
                TabAction::OpenBeside => open_beside = true,
                TabAction::Select => self.activate(i),
                TabAction::Beside => self.panes.show(self.tabs[self.active].id, id),
                // back to the active document alone, whichever of the two tabs was used
                TabAction::Leave => self.panes.other = None,
                TabAction::Close => to_close = Some(i),
                TabAction::Folder => show_folder(&self.screenshot, &self.disk, &self.tabs[i].path),
                TabAction::Reload => self.reload(i),
                TabAction::CopyPath => ui.ctx().copy_text(self.tabs[i].path.display().to_string()),
                TabAction::None => {}
            }
            x += tab_w;
        }
        ui.set_clip_rect(whole_bar);
        x = row.right();
        if let Some(i) = to_close {
            self.close(i);
        }
        if open_beside {
            self.pick_beside();
        }
        let plus = Rect::from_center_size(pos2(x + plus_w / 2.0, y), vec2(28.0, 28.0));
        let recent = self.recent(RECENT_SHOWN);
        let tip = if recent.is_empty() {
            tr("Open a PDF (Ctrl+O)", "Ouvrir un PDF (Ctrl+O)")
        } else {
            tr("Open a PDF or a recent one", "Ouvrir un PDF ou un récent")
        };
        let r = ui.interact(plus, Id::unique("new-tab"), Sense::click()).on_hover_text(tip);
        let fill = if r.hovered() { pal.pressed } else { pal.field };
        ui.painter().circle_filled(plus.center(), 14.0, fill);
        icons::paint(ui.painter(), plus, Icon::Plus, 11.0, pal.text);
        if recent.is_empty() {
            if r.clicked() {
                self.pick_files();
            }
        } else {
            // a menu: the file dialog first, then the recent documents
            let mut pick: Option<Option<PathBuf>> = None;
            egui::Popup::menu(&r).show(|ui| {
                ui.set_min_width(300.0);
                if menu_item(ui, pal, true, Icon::Folder, tr("Open a PDF…", "Ouvrir un PDF…"), "Ctrl+O") {
                    pick = Some(None);
                }
                ui.separator();
                ui.label(egui::RichText::new(tr("Recent", "Récents")).size(12.0).color(pal.text2));
                for p in &recent {
                    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    if ui.button(name).on_hover_text(p.display().to_string()).clicked() {
                        pick = Some(Some(p.clone()));
                    }
                }
            });
            match pick {
                Some(None) => self.pick_files(),
                Some(Some(p)) => self.open(p),
                None => {}
            }
        }

        // window buttons
        let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        let mut bx = bar.right() - controls_w;
        let buttons = [(Icon::Minimize, false), (if maximized { Icon::Restore } else { Icon::Maximize }, false), (Icon::Close, true)];
        for (k, (icon, is_close)) in buttons.into_iter().enumerate() {
            let rect = Rect::from_min_size(pos2(bx, bar.top()), vec2(46.0, bar.height()));
            let r = ui.interact(rect, Id::unique(("win-btn", k)), Sense::click());
            let corner = if is_close && !maximized { CornerRadius { ne: 8, ..Default::default() } } else { CornerRadius::ZERO };
            let mut color = pal.text;
            if r.hovered() {
                let fill = if is_close { pal.danger } else { pal.hover };
                ui.painter().rect_filled(rect, corner, fill);
                if is_close {
                    color = Color32::WHITE;
                }
            }
            icons::paint(ui.painter(), rect, icon, 10.0, color);
            if r.clicked() {
                match k {
                    0 => ui.send_viewport_cmd(ViewportCommand::Minimized(true)),
                    1 => ui.send_viewport_cmd(ViewportCommand::Maximized(!maximized)),
                    _ => ui.send_viewport_cmd(ViewportCommand::Close),
                }
            }
            bx += 46.0;
        }
    }

    // ---------- toolbar: pages, path, zoom ----------

    fn toolbar(&mut self, ui: &mut Ui, pal: &Palette) {
        let bar = ui.max_rect();
        let y = bar.center().y - 2.0;
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let n = tab.page_count();
        let mut x = bar.left() + 10.0;

        // previous / next page
        let prev = Rect::from_center_size(pos2(x + 16.0, y), vec2(32.0, 30.0));
        if icon_button(ui, prev, Icon::ChevronUp, 12.0, pal, tr("Previous page", "Page précédente")).clicked() {
            tab.step_page(false);
        }
        x += 34.0;
        let next = Rect::from_center_size(pos2(x + 16.0, y), vec2(32.0, 30.0));
        if icon_button(ui, next, Icon::ChevronDown, 12.0, pal, tr("Next page", "Page suivante")).clicked() {
            tab.step_page(true);
        }
        x += 40.0;

        // page number field: "[ 3 ] / 12"
        let field = Rect::from_min_size(pos2(x, y - 15.0), vec2(44.0, 30.0));
        ui.painter().rect_filled(field, 6, pal.field);
        let id = Id::unique(("page-field", tab.id));
        let has_focus = ui.memory(|m| m.has_focus(id));
        if !has_focus {
            tab.page_field = (tab.current + 1).to_string();
            tab.page_field_was.clone_from(&tab.page_field);
        }
        let edit = egui::TextEdit::singleline(&mut tab.page_field).id(id).frame(egui::Frame::NONE).align(Align2::CENTER_CENTER).text_color(pal.text);
        let r = ui.put(field.shrink2(vec2(4.0, 3.0)), edit);
        if r.lost_focus()
            && let (enter, escape) = ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)))
            && !escape
            && let Some(page) = page_typed(&tab.page_field, &tab.page_field_was, enter)
        {
            tab.go_to_page(page);
        }
        x = field.right() + 8.0;
        let of = ui.painter().text(pos2(x, y), Align2::LEFT_CENTER, format!("/ {n}"), FontId::proportional(14.0), pal.text2);
        x = of.right() + 14.0;

        // zoom group on the right
        let zoom_w = 32.0 * 2.0 + 70.0 + 32.0 * 3.0 + 16.0 + 42.0 + 32.0;
        let zx = bar.right() - 10.0 - zoom_w;

        // the "address bar": folder › file name
        let path_rect = Rect::from_min_max(pos2(x, y - 16.0), pos2(zx - 10.0, y + 16.0));
        if path_rect.width() > 80.0 {
            ui.painter().rect_filled(path_rect, 8, pal.field);
            let inner = path_rect.shrink2(vec2(12.0, 0.0));
            let crumbs = breadcrumb(&tab.path);
            let mut job = egui::text::LayoutJob::default();
            let font = FontId::proportional(14.0);
            for (k, c) in crumbs.iter().enumerate() {
                let last = k + 1 == crumbs.len();
                let fmt = egui::TextFormat { font_id: font.clone(), color: if last { pal.text } else { pal.text2 }, ..Default::default() };
                job.append(c, 0.0, fmt);
                if !last {
                    let sep = egui::TextFormat { font_id: FontId::proportional(12.0), color: pal.text3, ..Default::default() };
                    job.append("  ›  ", 0.0, sep);
                }
            }
            job.wrap = egui::text::TextWrapping { max_width: inner.width() - 28.0, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
            let galley = ui.fonts_mut(|f| f.layout_job(job));
            let pos = pos2(inner.left() + 24.0, y - galley.size().y / 2.0);
            ui.painter().galley(pos, galley, pal.text);
            let hover = ui.interact(path_rect, Id::unique("path-bar"), Sense::click());
            let hover = hover.on_hover_text(trf!("{}\nClick: copy the path", "{}\nClic : copier le chemin", tab.path.display()));
            // the folder icon, on top of the bar
            let icon = Rect::from_center_size(pos2(path_rect.left() + 18.0, y), vec2(32.0, 28.0));
            let on_icon = ui.interact(icon, Id::unique("path-folder"), Sense::click()).on_hover_text(tr("Open the folder", "Ouvrir le dossier"));
            if on_icon.hovered() {
                ui.painter().rect_filled(icon, 6, pal.hover);
            }
            icons::paint(ui.painter(), icon, Icon::Folder, 14.0, pal.text2);
            let mut picked = TabAction::None;
            hover.context_menu(|ui| path_menu(ui, pal, &mut picked));
            on_icon.context_menu(|ui| path_menu(ui, pal, &mut picked));
            if on_icon.clicked() || matches!(picked, TabAction::Folder) {
                show_folder(&self.screenshot, &self.disk, &tab.path);
            } else if hover.clicked() || matches!(picked, TabAction::CopyPath) {
                ui.ctx().copy_text(tab.path.display().to_string());
            }
        }

        // zoom: [−] [125 %] [+] | [fit width] [fit page]
        let mut zx = zx;
        let minus = Rect::from_min_size(pos2(zx, y - 15.0), vec2(32.0, 30.0));
        if icon_button(ui, minus, Icon::Minus, 11.0, pal, tr("Zoom out (Ctrl+-)", "Dézoomer (Ctrl+-)")).clicked() {
            tab.zoom_mode = ZoomMode::Fixed(layout::zoom_out(tab.zoom));
        }
        zx += 32.0;
        let label = Rect::from_min_size(pos2(zx, y - 15.0), vec2(70.0, 30.0));
        let lr = ui.interact(label, Id::unique("zoom-label"), Sense::click()).on_hover_text(tr("Choose the zoom", "Choisir le zoom"));
        if lr.hovered() {
            ui.painter().rect_filled(label, 6, pal.hover);
        }
        ui.painter().text(label.center(), Align2::CENTER_CENTER, percent(tab.zoom), FontId::proportional(14.0), pal.text);
        egui::Popup::menu(&lr).show(|ui| {
            ui.set_min_width(170.0);
            let modes = [
                (tr("Automatic", "Automatique"), ZoomMode::Auto),
                (tr("Page width", "Largeur de la page"), ZoomMode::FitWidth),
                (tr("Whole page", "Page entière"), ZoomMode::FitPage),
                (tr("Actual size (100%)", "Taille réelle (100 %)"), ZoomMode::Fixed(1.0)),
            ];
            for (name, m) in modes {
                if ui.selectable_label(tab.zoom_mode == m, name).clicked() {
                    tab.zoom_mode = m;
                }
            }
            ui.separator();
            for z in [0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0] {
                let on = tab.zoom_mode == ZoomMode::Fixed(z);
                if ui.selectable_label(on, percent(z)).clicked() {
                    tab.zoom_mode = ZoomMode::Fixed(z);
                }
            }
        });
        zx += 70.0;
        let plus = Rect::from_min_size(pos2(zx, y - 15.0), vec2(32.0, 30.0));
        if icon_button(ui, plus, Icon::Plus, 11.0, pal, tr("Zoom in (Ctrl++)", "Zoomer (Ctrl++)")).clicked() {
            tab.zoom_mode = ZoomMode::Fixed(layout::zoom_in(tab.zoom));
        }
        zx += 32.0 + 8.0;
        ui.painter().line_segment([pos2(zx - 4.0, y - 9.0), pos2(zx - 4.0, y + 9.0)], Stroke::new(1.0, pal.divider));
        let fw = Rect::from_min_size(pos2(zx + 4.0, y - 15.0), vec2(32.0, 30.0));
        let on_fw = tab.zoom_mode == ZoomMode::FitWidth;
        if toggle_button(ui, fw, Icon::FitWidth, on_fw, pal, tr("Page width", "Largeur de la page")).clicked() {
            tab.zoom_mode = if on_fw { ZoomMode::Auto } else { ZoomMode::FitWidth };
        }
        let fp = Rect::from_min_size(pos2(zx + 36.0, y - 15.0), vec2(32.0, 30.0));
        let on_fp = tab.zoom_mode == ZoomMode::FitPage;
        if toggle_button(ui, fp, Icon::FitPage, on_fp, pal, tr("Whole page", "Page entière")).clicked() {
            tab.zoom_mode = if on_fp { ZoomMode::Auto } else { ZoomMode::FitPage };
        }
        let real = Rect::from_min_size(pos2(zx + 68.0, y - 15.0), vec2(32.0, 30.0));
        let on_real = tab.zoom_mode == ZoomMode::Fixed(1.0);
        if text_toggle(ui, real, "1:1", on_real, pal, tr("Actual size, 100% (Ctrl+0)", "Taille réelle, 100 % (Ctrl+0)")).clicked() {
            tab.zoom_mode = if on_real { ZoomMode::Auto } else { ZoomMode::Fixed(1.0) };
        }
        ui.painter().line_segment([pos2(zx + 106.0, y - 9.0), pos2(zx + 106.0, y + 9.0)], Stroke::new(1.0, pal.divider));
        let two = Rect::from_min_size(pos2(zx + 112.0, y - 15.0), vec2(32.0, 30.0));
        let r = toggle_button(
            ui,
            two,
            Icon::TwoPages,
            tab.spread != Spread::Single,
            pal,
            tr("Two pages (Ctrl+D)\nRight-click: shift by one page (Ctrl+Shift+D)", "Double page (Ctrl+D)\nClic droit : décaler d'une page (Ctrl+Maj+D)"),
        );
        if r.clicked() {
            tab.toggle_spread(&self.engine);
        } else if r.secondary_clicked() {
            tab.shift_spread(&self.engine);
        }
        let turn = Rect::from_min_size(pos2(zx + 144.0, y - 15.0), vec2(32.0, 30.0));
        let r = icon_button(
            ui,
            turn,
            Icon::Rotate,
            16.0,
            pal,
            tr(
                "Rotate (Ctrl+R, Ctrl+Shift+R the other way)\nRight-click: the other way",
                "Pivoter (Ctrl+R, Ctrl+Maj+R dans l'autre sens)\nClic droit : dans l'autre sens",
            ),
        );
        if r.clicked() {
            tab.turn(true);
        } else if r.secondary_clicked() {
            tab.turn(false);
        }
    }

    fn status_bar(&mut self, ui: &mut Ui, pal: &Palette) {
        let bar = ui.max_rect();
        let y = bar.center().y;
        let font = FontId::proportional(12.5);
        let left = match self.tabs.get(self.active).map(|t| &t.state) {
            None => String::new(),
            Some(DocState::Loading) => tr("Opening…", "Ouverture…").into(),
            Some(DocState::Locked) => tr("Protected by a password", "Protégé par un mot de passe").into(),
            Some(DocState::Failed(_)) => tr("Error", "Erreur").into(),
            Some(DocState::Ready(p)) => {
                let t = &self.tabs[self.active];
                let row = t.layout().row(t.current);
                if row.len() > 1 {
                    trf!("Pages {}-{} of {}", "Pages {}-{} sur {}", row.start + 1, row.end, p.len())
                } else {
                    trf!("Page {} of {}", "Page {} sur {}", t.current + 1, p.len())
                }
            }
        };
        ui.painter().text(pos2(bar.left() + 18.0, y), Align2::LEFT_CENTER, left, font.clone(), pal.text2);
        if let Some((msg, at)) = &self.status {
            let age = at.elapsed();
            if age < Duration::from_secs(8) {
                ui.painter().text(bar.center(), Align2::CENTER_CENTER, msg, font.clone(), pal.text2);
                ui.ctx().request_repaint_after(Duration::from_secs(8) - age);
            }
        }
        if !self.is_default {
            let link = ui.painter().text(
                pos2(bar.right() - 90.0, y),
                Align2::RIGHT_CENTER,
                tr("Set as default PDF reader", "Définir comme lecteur PDF par défaut"),
                font.clone(),
                pal.accent,
            );
            let r = ui.interact(link.expand(4.0), Id::unique("set-default"), Sense::click());
            if r.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if r.on_hover_text(tr("Opens the Windows settings: click “Set default”", "Ouvre les Paramètres de Windows : clique sur « Définir par défaut »"))
                .clicked()
            {
                if let Ok(exe) = std::env::current_exe() {
                    let _ = default_app::register("Software", &exe.to_string_lossy());
                }
                default_app::open_settings();
            }
        }
        if let Some(size) = self.tabs.get(self.active).and_then(|t| t.file_size) {
            ui.painter().text(pos2(bar.right() - 18.0, y), Align2::RIGHT_CENTER, human_size(size, french()), font, pal.text3);
        }
    }

    // ---------- side panel: miniatures or outline ----------

    fn sidebar_ui(&mut self, ui: &mut Ui, pal: &Palette) {
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        if tab.outline.is_empty() {
            return self.thumbs_ui(ui, pal);
        }
        // two tabs on top: Pages | Sommaire
        let top = ui.max_rect().min + vec2(4.0, 2.0);
        let pages = Rect::from_min_size(top, vec2(72.0, 28.0));
        let toc = Rect::from_min_size(top + vec2(76.0, 0.0), vec2(84.0, 28.0));
        if text_toggle(ui, pages, "Pages", tab.side == Side::Pages, pal, tr("Page thumbnails", "Miniatures des pages")).clicked() {
            tab.side = Side::Pages;
            tab.thumb_follow = true;
        }
        if text_toggle(
            ui,
            toc,
            tr("Contents", "Sommaire"),
            tab.side == Side::Outline,
            pal,
            tr("Table of contents of the document", "Table des matières du document"),
        )
        .clicked()
        {
            tab.side = Side::Outline;
            tab.outline_follow = true;
        }
        ui.add_space(36.0);
        match tab.side {
            Side::Pages => self.thumbs_ui(ui, pal),
            Side::Outline => self.outline_ui(ui, pal),
        }
    }

    fn outline_ui(&mut self, ui: &mut Ui, pal: &Palette) {
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        let rows = outline::visible(&tab.outline, &tab.folded);
        // the entry being read: from the point a third down the view
        let l = tab.layout();
        let (page, frac) = l.anchor(tab.scroll_y + tab.view[1] / 3.0);
        // facing pages: a chapter may start on the right one
        let page = l.row(page).end.saturating_sub(1).max(page);
        // an entry just clicked stays lit until the pages scroll (the end of a document cannot
        // come up to the top of the view)
        tab.outline_pick = match tab.outline_pick {
            Some((i, None)) if tab.jump.is_none() => Some((i, Some(tab.scroll_y))),
            Some((_, Some(s))) if (s - tab.scroll_y).abs() > 1.0 => None,
            p => p,
        };
        let read = tab.outline_pick.map(|(i, _)| i).or_else(|| outline::current(&tab.outline, page, if tab.rot == 0 { frac } else { 1.0 }));
        let cur = read.and_then(|i| outline::shown(&tab.outline, &rows, i));
        let mut area = egui::ScrollArea::vertical().id_salt(("outline", tab.id)).auto_shrink(false);
        let h = ui.available_height();
        // egui keeps scroll offsets from one session to the next, by tab: the first time, from the top
        let known = ui.ctx().data(|d| d.get_temp::<f32>(Id::unique(("outline-off", tab.id))));
        if known.is_none() {
            area = area.vertical_scroll_offset(0.0);
        }
        let off = known.unwrap_or(0.0);
        if let Some(k) = cur.and_then(|c| rows.iter().position(|&r| r == c)) {
            let y = k as f32 * OUTLINE_ROW;
            let out_of_sight = y < off || y + OUTLINE_ROW > off + h;
            if tab.outline_follow || (cur != tab.outline_cur && out_of_sight) {
                area = area.vertical_scroll_offset((y - h / 3.0).max(0.0));
            }
        }
        tab.outline_follow = false;
        tab.outline_cur = cur;
        let mut go: Option<usize> = None;
        let mut fold: Option<usize> = None;
        let out = area.show_rows(ui, OUTLINE_ROW, rows.len(), |ui, range| {
            for k in range {
                let i = rows[k];
                let e = &tab.outline[i];
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), OUTLINE_ROW), Sense::click());
                let rect = rect.shrink2(vec2(4.0, 1.0));
                let painter = ui.painter();
                if Some(i) == cur {
                    painter.rect_filled(rect, 4, pal.pressed);
                    painter.rect_filled(Rect::from_min_size(rect.min + vec2(0.0, 6.0), vec2(3.0, rect.height() - 12.0)), 2, pal.accent);
                } else if resp.hovered() {
                    painter.rect_filled(rect, 4, pal.hover);
                }
                let indent = rect.left() + 6.0 + e.level.min(6) as f32 * 14.0;
                let arrow = Rect::from_min_size(pos2(indent, rect.top()), vec2(18.0, rect.height()));
                if outline::has_children(&tab.outline, i) {
                    let icon = if tab.folded.contains(&i) { Icon::ChevronRight } else { Icon::ChevronDown };
                    icons::paint(painter, arrow.shrink(4.0), icon, 9.0, pal.text2);
                }
                let text_left = arrow.right() + 2.0;
                let font = FontId::proportional(if e.level == 0 { 13.5 } else { 13.0 });
                let color = if Some(i) == cur || e.level == 0 { pal.text } else { pal.text2 };
                let mut job = egui::text::LayoutJob::simple_singleline(e.title.clone(), font, color);
                job.wrap = egui::text::TextWrapping::truncate_at_width(rect.right() - text_left - 4.0);
                let galley = painter.layout_job(job);
                let cut = galley.elided;
                painter.galley(pos2(text_left, rect.center().y - galley.size().y / 2.0), galley, color);
                let on_arrow = resp.interact_pointer_pos().is_some_and(|p| p.x < arrow.right() + 2.0);
                if resp.clicked() {
                    if on_arrow && outline::has_children(&tab.outline, i) {
                        fold = Some(i);
                    } else {
                        go = Some(i);
                    }
                }
                if cut {
                    resp.on_hover_text(&e.title);
                }
            }
        });
        ui.ctx().data_mut(|d| d.insert_temp(Id::unique(("outline-off", tab.id)), out.state.clamped_offset().y));
        if let Some(i) = fold
            && !tab.folded.remove(&i)
        {
            tab.folded.insert(i);
        }
        if let Some(i) = go {
            tab.outline_pick = Some((i, None));
        }
        let target = go.and_then(|i| tab.outline[i].target.clone());
        match target {
            Some(Target::Page { page, top }) => tab.go_to(page, top),
            Some(Target::Url(u)) => follow_url(&self.screenshot, &mut self.status, &u),
            None => {}
        }
    }

    fn thumbs_ui(&mut self, ui: &mut Ui, pal: &Palette) {
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        let sizes = tab.page_sizes().to_vec();
        if sizes.is_empty() {
            return;
        }
        let widest = sizes.iter().map(|p| p[0]).fold(1.0, f32::max);
        // miniatures fill the panel: page numbers on the left, scroll bar on the right
        let thumb_w = (ui.available_width() - 44.0).max(60.0);
        let tz = thumb_w / (widest * layout::PX_PER_PT);
        let tl = layout::layout(&sizes, tz, Spread::Single);
        let ppp = ui.ctx().pixels_per_point();
        let max_side = ui.input(|i| i.max_texture_side);
        let mut thumb_jobs = Vec::new();
        let mut clicked = None;
        let current = tab.current;
        let follow = std::mem::take(&mut tab.thumb_follow);
        let mut area = egui::ScrollArea::vertical().id_salt(("thumbs", tab.id)).auto_shrink(false);
        // as for the outline: not where a tab of the last session was
        let known = ui.ctx().data(|d| d.get_temp::<f32>(Id::unique(("thumb-off", tab.id))));
        if known.is_none() {
            area = area.vertical_scroll_offset(0.0);
        }
        if follow {
            // keep the current page's miniature in sight
            let top = tl.tops[current.min(tl.tops.len() - 1)];
            let h = ui.available_height();
            let off = known.unwrap_or(0.0);
            let bottom = top + tl.sizes[current.min(tl.sizes.len() - 1)][1];
            if top < off || bottom > off + h {
                area = area.vertical_scroll_offset((top - h / 3.0).max(0.0));
            }
        }
        let out = area.show_viewport(ui, |ui, viewport| {
            let origin = ui.max_rect().min;
            ui.set_min_size(vec2(ui.available_width(), tl.total_height));
            let col_left = origin.x + 28.0;
            tab.thumbs_near = tl.visible(viewport.top(), viewport.height(), 2);
            for p in tab.thumbs_near.clone() {
                let size = vec2(tl.sizes[p][0], tl.sizes[p][1]);
                let left = col_left + (thumb_w - size.x) / 2.0;
                let rect = Rect::from_min_size(pos2(left, origin.y + tl.tops[p]), size);
                let r = ui.interact(rect.expand(4.0), Id::unique(("thumb", p)), Sense::click());
                if r.clicked() {
                    clicked = Some(p);
                }
                let painter = ui.painter();
                painter.rect_filled(rect.translate(vec2(0.0, 1.0)), 2, pal.shadow);
                match tab.thumbs.get(&p) {
                    Some(tex) => {
                        paint_turned(painter, tex.id(), rect, tab.rot);
                    }
                    None => {
                        painter.rect_filled(rect, 2, Color32::WHITE);
                        let size = layout::picture_size(layout::turn_size(tab.rot, [size.x, size.y]), ppp, max_side);
                        let job = Job { page: p, size, thumb: true };
                        if !tab.blank.contains(&job) {
                            thumb_jobs.push(job);
                        }
                    }
                }
                if p == current {
                    painter.rect_stroke(rect.expand(3.0), 4, Stroke::new(2.0, pal.accent), StrokeKind::Outside);
                } else if r.hovered() {
                    painter.rect_stroke(rect.expand(3.0), 4, Stroke::new(1.0, pal.border), StrokeKind::Outside);
                }
                let color = if p == current { pal.text } else { pal.text3 };
                painter.text(pos2(origin.x + 20.0, rect.top() + 2.0), Align2::RIGHT_TOP, (p + 1).to_string(), FontId::proportional(12.0), color);
            }
        });
        ui.ctx().data_mut(|d| d.insert_temp(Id::unique(("thumb-off", tab.id)), out.state.clamped_offset().y));
        if let Some(p) = clicked {
            tab.go_to_page(p);
            tab.thumb_follow = false;
        }
        // keep only miniatures near what is shown
        let keep = tl.visible(out.state.clamped_offset().y, out.inner_rect.height(), 30);
        tab.thumbs.retain(|p, _| keep.contains(p));
        tab.thumb_jobs = thumb_jobs;
    }

    // ---------- the pages ----------

    /// The active document, or two side by side.
    fn panes_ui(&mut self, ui: &mut Ui, pal: &Palette) {
        let area = ui.max_rect();
        self.other_rect = None;
        let pair = self.tabs.get(self.active).and_then(|t| self.panes.sides(t.id));
        let index = |id| self.tabs.iter().position(|t| t.id == id);
        let Some((left, right)) = pair.and_then(|(l, r)| Some((index(l)?, index(r)?))) else {
            return self.pane_ui(ui, area, self.active, None, pal);
        };
        // the separation, to drag; a double click puts it back in the middle
        let x = area.left() + area.width() * self.panes.ratio;
        let bar = Rect::from_x_y_ranges(x - PANE_GAP / 2.0..=x + PANE_GAP / 2.0, area.y_range());
        let r = ui.interact(bar, Id::unique("pane-bar"), Sense::click_and_drag()).on_hover_cursor(CursorIcon::ResizeHorizontal);
        if r.double_clicked() {
            self.panes.ratio = 0.5;
        } else if let (true, Some(p)) = (r.dragged(), r.interact_pointer_pos()) {
            self.panes.drag_to((p.x - area.left()) / area.width());
        }
        if r.hovered() || r.dragged() {
            let c = bar.center();
            ui.painter().line_segment([pos2(c.x, c.y - 24.0), pos2(c.x, c.y + 24.0)], Stroke::new(3.0, pal.text3));
        }
        let mut close = None;
        self.pane_ui(ui, Rect::from_min_max(area.min, pos2(bar.left(), area.bottom())), left, Some(&mut close), pal);
        self.pane_ui(ui, Rect::from_min_max(pos2(bar.right(), area.top()), area.max), right, Some(&mut close), pal);
        if let Some(i) = close {
            self.leave_pane(i);
        }
    }

    /// Document `i` in `rect`. Side by side, with its name on top and a cross to close the pane.
    fn pane_ui(&mut self, ui: &mut Ui, rect: Rect, i: usize, close: Option<&mut Option<usize>>, pal: &Palette) {
        let active = i == self.active;
        ui.painter().rect_filled(rect, 8, pal.content);
        let mut inside = rect;
        if let (Some(close), Some(tab)) = (close, self.tabs.get(i)) {
            let head = Rect::from_min_size(rect.min, vec2(rect.width(), PANE_HEAD));
            inside.min.y = head.bottom();
            let x = Rect::from_center_size(pos2(head.right() - 17.0, head.center().y), vec2(24.0, 22.0));
            if icon_button(
                ui,
                x,
                Icon::Close,
                9.0,
                pal,
                tr("Close this pane (the PDF stays open in its tab)", "Fermer ce volet (le PDF reste ouvert dans son onglet)"),
            )
            .clicked()
            {
                *close = Some(i);
            }
            let color = if active { pal.text } else { pal.text2 };
            let mut job = egui::text::LayoutJob::simple_singleline(tab.name.clone(), FontId::proportional(13.0), color);
            job.wrap = egui::text::TextWrapping {
                max_width: (x.left() - head.left() - 20.0).max(10.0),
                max_rows: 1,
                break_anywhere: true,
                overflow_character: Some('…'),
            };
            let galley = ui.fonts_mut(|f| f.layout_job(job));
            ui.painter().galley(pos2(head.left() + 12.0, head.center().y - galley.size().y / 2.0), galley, color);
            ui.painter().line_segment([head.left_bottom(), head.right_bottom()], Stroke::new(1.0, pal.divider));
            if !active {
                self.other_rect = Some(rect);
            }
        }
        let split = inside != rect;
        // the file has changed on disk: what to do is up to the reader
        if let Some(t) = self.tabs.get_mut(i)
            && t.watch.changed()
            && !t.reloading
            && !matches!(t.state, DocState::Loading)
        {
            let band = Rect::from_min_size(inside.min, vec2(inside.width(), NOTICE_H));
            inside.min.y = band.bottom();
            match changed_band(ui, band, if split { 0 } else { 8 }, t.id, pal) {
                Some(true) => self.reload(i),
                Some(false) => t.watch.ignore(),
                None => {}
            }
        }
        // the same id whichever pane it is in: a document keeps its scroll position
        let id = Id::unique(("pane", self.tabs.get(i).map(|t| t.id)));
        let mut child = ui.new_child(egui::UiBuilder::new().scope_id(id).max_rect(inside));
        child.set_clip_rect(inside.intersect(ui.clip_rect()));
        self.document_ui(&mut child, i, pal);
        let edge = if active && split { pal.accent } else { pal.border };
        ui.painter().rect_stroke(rect, 8, Stroke::new(1.0, edge), StrokeKind::Inside);
    }

    fn document_ui(&mut self, ui: &mut Ui, i: usize, pal: &Palette) {
        let active = i == self.active;
        if active {
            self.doc_rect = ui.max_rect();
        }
        if self.tabs.is_empty() {
            let recent = self.recent(8);
            match empty_state(ui, pal, &recent) {
                Some(RecentPick::Open(p)) => self.open(p),
                Some(RecentPick::Folder(p)) => show_folder(&self.screenshot, &self.disk, &p),
                Some(RecentPick::Forget(p)) => {
                    self.positions.forget(&p);
                    self.recent_found.retain(|r| *r != p);
                    self.store_positions();
                }
                None => {}
            }
            return;
        }
        let Some(tab) = self.tabs.get_mut(i) else { return };
        match &tab.state {
            DocState::Loading => {
                ui.centered_and_justified(|ui| ui.spinner());
                return;
            }
            DocState::Locked => {
                if let Some(password) = password_ui(ui, pal, tab) {
                    tab.password.sent = true;
                    tab.state = DocState::Loading;
                    // by the disk again: the file may have changed while the password was typed
                    tab.password.to_try = Some(password);
                    self.disk.file(tab.id, tab.path.clone());
                }
                return;
            }
            DocState::Failed(e) => {
                let e = e.clone();
                let r = ui.max_rect();
                ui.painter().text(r.center() - vec2(0.0, 12.0), Align2::CENTER_CENTER, &tab.name, FontId::proportional(16.0), pal.text);
                ui.painter().text(r.center() + vec2(0.0, 14.0), Align2::CENTER_CENTER, e, FontId::proportional(14.0), pal.text2);
                return;
            }
            DocState::Ready(_) => {}
        }

        let view = ui.available_size();
        let sizes = tab.page_sizes().to_vec();
        let old_zoom = tab.zoom;
        // Ctrl + wheel or pinch zooms around the current page
        let pinch = ui.input(|i| i.zoom_delta());
        if (pinch - 1.0).abs() > 0.001 && ui.rect_contains_pointer(ui.max_rect()) {
            tab.zoom_mode = ZoomMode::Fixed((tab.zoom * pinch).clamp(layout::ZOOM_MIN, layout::ZOOM_MAX));
        }
        let zoom = layout::resolve_zoom(tab.zoom_mode, &sizes, tab.spread, [view.x - 12.0, view.y]);
        if old_zoom > 0.0 && (zoom - old_zoom).abs() > 0.0001 && tab.jump.is_none() {
            let old = layout::layout(&sizes, old_zoom, tab.spread);
            let anchor = old.anchor(tab.scroll_y + layout::MARGIN);
            let new = layout::layout(&sizes, zoom, tab.spread);
            tab.jump = Some((new.anchor_to_y(anchor) - layout::MARGIN).max(0.0));
        }
        tab.zoom = zoom;
        if let Some(p) = tab.pending_page.take() {
            tab.go_to_page(p);
        }
        if let Some((p, f)) = tab.pending_anchor.take().filter(|a| a.0 < sizes.len()) {
            let l = tab.layout();
            tab.jump = Some((l.anchor_to_y((p, f)) - layout::MARGIN).max(0.0));
            tab.current = p;
            tab.thumb_follow = true;
            tab.outline_follow = true;
            self.status = Some((
                trf!("Back at page {}, press Home for the beginning", "Reprise à la page {}, touche Début pour revenir au début", p + 1),
                Instant::now(),
            ));
        }
        if let Some(at) = tab.reload_at.take() {
            tab.jump = Some((tab.layout().anchor_to_y(at) - layout::MARGIN).max(0.0));
            tab.current = at.0;
            tab.thumb_follow = true;
        }
        let l = tab.layout();

        let mut area = egui::ScrollArea::both().id_salt(("doc", tab.id)).auto_shrink(false);
        if let Some(y) = tab.jump.take() {
            let max = (l.total_height - view.y).max(0.0);
            area = area.vertical_scroll_offset(y.clamp(0.0, max));
        }
        let ppp = ui.ctx().pixels_per_point();
        let max_side = ui.input(|i| i.max_texture_side);
        let mut jobs = Vec::new();
        let mut want_text = Vec::new();
        let mut copy_now: Option<bool> = None;
        let mut follow: Option<String> = None;
        let scroll_y = tab.scroll_y;
        let rot = tab.rot;
        // the picture is drawn from the unturned page: its width is the shown height when on its side
        let picture = |p: usize| layout::picture_size(layout::turn_size(rot, l.sizes[p]), ppp, max_side);
        let out = area.show_viewport(ui, |ui, viewport| {
            let origin = ui.max_rect().min;
            let width = l.total_width.max(viewport.width());
            ui.set_min_size(vec2(width, l.total_height));
            want_text.extend(l.visible(viewport.top(), viewport.height(), 0));
            // where a point of the screen falls: a page, and fractions of it
            let locate = |p: egui::Pos2| -> (usize, [f32; 2]) {
                let y = p.y - origin.y;
                let page = l.page_at(p.x - origin.x - width / 2.0, y).min(l.sizes.len() - 1);
                let [w, h] = l.sizes[page];
                let left = origin.x + width / 2.0 + l.lefts[page];
                let shown = [((p.x - left) / w).clamp(0.0, 1.0), ((y - l.tops[page]) / h).clamp(0.0, 1.0)];
                (page, layout::unturn_pt(rot, shown))
            };
            let clip = ui.clip_rect();
            let resp = ui.interact(clip, Id::unique(("doc-select", tab.id)), Sense::CLICK | Sense::DRAG);
            let link_at = |p: egui::Pos2| -> Option<Target> {
                let (page, pt) = locate(p);
                links::at(tab.links.get(&page)?, pt).map(|l| l.target.clone())
            };
            if let Some(h) = resp.hover_pos() {
                let (page, pt) = locate(h);
                if let Some(target) = link_at(h) {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    if !resp.dragged() {
                        resp.clone().on_hover_text_at_pointer(target.label());
                    }
                } else if tab.texts.get(&page).is_some_and(|t| select::over_text(t, pt)) {
                    ui.ctx().set_cursor_icon(CursorIcon::Text);
                }
            }
            let shift = ui.input(|i| i.modifiers.shift);
            if resp.triple_clicked() {
                if let Some(p) = resp.interact_pointer_pos() {
                    let (page, pt) = locate(p);
                    if let Some(t) = tab.texts.get(&page)
                        && let Some(r) = select::nearest(t, pt).and_then(|i| select::paragraph_at(t, i))
                    {
                        tab.sel = Some(Selection { anchor: Pos { page, index: r.start }, head: Pos { page, index: r.end } });
                    }
                }
            } else if resp.double_clicked() {
                if let Some(p) = resp.interact_pointer_pos() {
                    let (page, pt) = locate(p);
                    if let Some(t) = tab.texts.get(&page)
                        && let Some(i) = select::nearest(t, pt)
                    {
                        let w = select::word(t, i);
                        tab.sel = Some(Selection { anchor: Pos { page, index: w.start }, head: Pos { page, index: w.end } });
                    }
                }
            } else if let (true, false, Some(target)) = (resp.clicked(), shift, resp.interact_pointer_pos().and_then(link_at)) {
                tab.sel = None;
                match target {
                    Target::Page { page, top } => tab.go_to(page, top),
                    Target::Url(u) => follow = Some(u),
                }
            } else if resp.clicked() {
                // Maj+clic: the selection goes on to here
                let to = resp.interact_pointer_pos().and_then(|p| {
                    let (page, pt) = locate(p);
                    Some(Pos { page, index: select::caret(tab.texts.get(&page)?, pt)? })
                });
                match (shift, tab.sel.as_mut(), to) {
                    (true, Some(sel), Some(to)) => sel.head = to,
                    (true, None, Some(to)) => tab.sel = Some(Selection::at(to)),
                    _ => tab.sel = None,
                }
            }
            if resp.drag_started() && shift && tab.sel.is_some() {
                // Maj+glisser: extends the selection
            } else if resp.drag_started() {
                let start = ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos());
                tab.sel = start.and_then(|p| {
                    let (page, pt) = locate(p);
                    let index = select::caret(tab.texts.get(&page)?, pt)?;
                    Some(Selection::at(Pos { page, index }))
                });
            }
            if resp.dragged()
                && let (Some(sel), Some(p)) = (tab.sel.as_mut(), resp.interact_pointer_pos())
            {
                let (page, pt) = locate(p);
                match tab.texts.get(&page).and_then(|t| select::caret(t, pt)) {
                    Some(index) => sel.head = Pos { page, index },
                    None => want_text.push(page),
                }
                // past the top or bottom edge: the pages scroll along
                let over = if p.y < clip.top() {
                    p.y - clip.top()
                } else if p.y > clip.bottom() {
                    p.y - clip.bottom()
                } else {
                    0.0
                };
                if over != 0.0 {
                    tab.jump = Some((scroll_y + over * 0.5).max(0.0));
                    ui.ctx().request_repaint();
                }
            }
            resp.context_menu(|ui| {
                let has = tab.sel.is_some_and(|s| !s.is_empty());
                if menu_item(ui, pal, has, Icon::Copy, tr("Copy", "Copier"), "Ctrl+C") {
                    copy_now = Some(false);
                    ui.close();
                }
                if menu_item(ui, pal, has, Icon::Markdown, tr("Copy as Markdown", "Copier en Markdown"), tr("Ctrl+Shift+C", "Ctrl+Maj+C")) {
                    copy_now = Some(true);
                    ui.close();
                }
                if menu_item(ui, pal, true, Icon::SelectAll, tr("Select all", "Tout sélectionner"), "Ctrl+A") {
                    tab.sel = Some(Selection { anchor: Pos { page: 0, index: 0 }, head: Pos { page: l.sizes.len() - 1, index: usize::MAX } });
                    want_text.extend(0..l.sizes.len());
                    ui.close();
                }
            });
            for p in l.visible(viewport.top(), viewport.height(), 0) {
                let size = vec2(l.sizes[p][0], l.sizes[p][1]);
                let left = origin.x + width / 2.0 + l.lefts[p];
                let rect = Rect::from_min_size(pos2(left, origin.y + l.tops[p]), size);
                let painter = ui.painter();
                painter.rect_filled(rect.translate(vec2(0.0, 2.0)).expand(1.0), 3, pal.shadow);
                painter.rect_filled(rect, 0, Color32::WHITE);
                if let Some(t) = tab.pages.get(&p) {
                    paint_turned(painter, t.tex.id(), rect, rot);
                } else if tab.blank.contains(&Job { page: p, size: picture(p), thumb: false }) {
                    let said = tr("This page cannot be drawn.", "Cette page ne peut pas être affichée.");
                    painter.text(rect.center(), Align2::CENTER_CENTER, said, FontId::proportional(14.0), Color32::from_gray(110));
                }
                if let (Some(sel), Some(t)) = (tab.sel, tab.texts.get(&p)) {
                    for r in select::line_boxes(t, sel.range_on(p, t.chars.len())) {
                        let r = layout::turn_rect(rot, r);
                        let hl = Rect::from_min_max(rect.min + vec2(r[0] * size.x, r[1] * size.y), rect.min + vec2(r[2] * size.x, r[3] * size.y));
                        painter.rect_filled(hl, 0, Color32::from_rgba_unmultiplied(0, 120, 215, 80));
                    }
                }
                if tab.find.open {
                    for i in search::on_page(&tab.find.hits, p) {
                        let current = tab.find.current == Some(i);
                        let fill = if current { Color32::from_rgba_unmultiplied(255, 140, 0, 120) } else { Color32::from_rgba_unmultiplied(255, 213, 0, 100) };
                        for &r in &tab.find.hits[i].rects {
                            let r = layout::turn_rect(rot, r);
                            let hl =
                                Rect::from_min_max(rect.min + vec2(r[0] * size.x, r[1] * size.y), rect.min + vec2(r[2] * size.x, r[3] * size.y)).expand(1.5);
                            painter.rect_filled(hl, 2, fill);
                            if current {
                                painter.rect_stroke(hl, 2, Stroke::new(1.5, Color32::from_rgb(230, 110, 0)), StrokeKind::Outside);
                            }
                        }
                    }
                }
            }
            // these pages, then the next ones, drawn ahead
            let ahead = if tab.spread == Spread::Single { 1 } else { 2 };
            tab.near = l.visible(viewport.top(), viewport.height(), ahead);
            let on_screen = l.visible(viewport.top(), viewport.height(), 0);
            for p in on_screen.clone().chain(tab.near.clone().filter(|p| !on_screen.contains(p))) {
                let size = picture(p);
                let job = Job { page: p, size, thumb: false };
                if !tab.blank.contains(&job) && !tab.pages.get(&p).is_some_and(|t| layout::sharp_enough(t.width, size[0])) {
                    jobs.push(job);
                }
            }
        });
        tab.shown_at = self.frame;
        if !(self.sidebar && active && tab.side == Side::Pages) {
            tab.thumbs_near = 0..0;
        }
        tab.scroll_y = out.state.clamped_offset().y;
        tab.view = [out.inner_rect.width(), out.inner_rect.height()];
        tab.ask_texts(&self.engine, want_text);
        if let Some(md) = copy_now {
            tab.ask_copy(md);
        }
        if let Some(url) = follow {
            follow_url(&self.screenshot, &mut self.status, &url);
        }
        let pending = tab.pending_copy();
        let copied = pending.and_then(|md| tab.take_copy(&self.engine, md));
        if pending.is_some() && copied.is_none() {
            self.status = Some((tr("Reading the text to copy…", "Lecture du texte à copier…").into(), Instant::now()));
        }
        if let (Some(md), Some(text)) = (pending, copied) {
            let n = text.chars().count();
            ui.ctx().copy_text(text);
            let said = if md {
                trf!("{} characters copied as Markdown", "{} caractères copiés en Markdown", n)
            } else {
                trf!("{} characters copied", "{} caractères copiés", n)
            };
            self.status = Some((said, Instant::now()));
        }
        let cur = l.current_page(tab.scroll_y, tab.view[1]);
        // facing pages: the one asked for stays the current one
        if !l.row(cur).contains(&tab.current) {
            tab.current = cur;
            tab.thumb_follow = true;
        }
        let keep = l.visible(tab.scroll_y, tab.view[1], 4);
        tab.pages.retain(|p, _| keep.contains(p));

        jobs.append(&mut tab.thumb_jobs);
        if jobs != tab.wanted {
            if let Ok(e) = &self.engine {
                e.send(Request::Want { doc: tab.id, jobs: jobs.clone(), seen: tab.seen });
            }
            tab.wanted = jobs;
        }
    }
}

impl RustyPdf {
    /// Lets go of the pictures farthest from what is being read, past a certain total.
    fn drop_pictures(&mut self) {
        let frame = self.frame;
        let mut all = Vec::new();
        for (i, t) in self.tabs.iter().enumerate() {
            // a document not shown any more comes after everything else, the oldest first
            let away = if t.shown_at == frame { 0 } else { HIDDEN + frame - t.shown_at };
            let far = |p: usize, near: &Range<usize>| {
                let pages = if near.contains(&p) { 0 } else { p.abs_diff(near.start).min(p.abs_diff(near.end)) as u64 + 1 };
                away + pages.min(HIDDEN - 1)
            };
            all.extend(t.pages.iter().map(|(&p, x)| Picture { key: (i, p, false), bytes: x.tex.byte_size(), far: far(p, &t.near) }));
            all.extend(t.thumbs.iter().map(|(&p, x)| Picture { key: (i, p, true), bytes: x.byte_size(), far: far(p, &t.thumbs_near) }));
        }
        for (i, page, thumb) in budget::to_drop(all, budget::PICTURES) {
            let t = &mut self.tabs[i];
            if thumb {
                t.thumbs.remove(&page);
            } else {
                t.pages.remove(&page);
            }
        }
    }
}

/// Farther than any page of a document on screen.
const HIDDEN: u64 = 1 << 32;

// ---------- search bar ----------

impl RustyPdf {
    fn find_bar(&mut self, ctx: &egui::Context, pal: &Palette) {
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        if !tab.find.open || !matches!(tab.state, DocState::Ready(_)) {
            return;
        }
        let width = 384.0;
        let pos = pos2((self.doc_rect.right() - width - 22.0).max(8.0), self.doc_rect.top() + 10.0);
        let mut changed = false;
        let mut close = false;
        egui::Area::new(Id::unique("find-bar")).order(egui::Order::Foreground).fixed_pos(pos).show(ctx, |ui| {
            egui::Frame::new()
                .fill(pal.window)
                .stroke(Stroke::new(1.0, pal.border))
                .corner_radius(8)
                .inner_margin(6)
                .shadow(egui::Shadow { offset: [0, 4], blur: 14, spread: 0, color: pal.shadow })
                .show(ui, |ui| {
                    ui.set_width(width - 12.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        let (field, _) = ui.allocate_exact_size(vec2(186.0, 30.0), Sense::hover());
                        ui.painter().rect_filled(field, 6, pal.field);
                        let id = Id::unique(("find-field", tab.id));
                        let edit = egui::TextEdit::singleline(&mut tab.find.query)
                            .id(id)
                            .frame(egui::Frame::NONE)
                            .hint_text(tr("Search in the PDF", "Rechercher dans le PDF"))
                            .text_color(pal.text)
                            .align(Align2::LEFT_CENTER);
                        let r = ui.put(field.shrink2(vec2(8.0, 3.0)), edit);
                        if std::mem::take(&mut tab.find.focus) {
                            r.request_focus();
                        }
                        if r.changed() {
                            changed = true;
                        }
                        // Enter: next match, Shift+Enter: previous; the field keeps the keyboard
                        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            let back = ui.input(|i| i.modifiers.shift);
                            tab.step_hit(!back);
                            r.request_focus();
                        }
                        let f = &tab.find;
                        let count = if f.query.is_empty() {
                            String::new()
                        } else if f.hits.is_empty() {
                            if f.done { tr("No result", "Aucun résultat").into() } else { tr("Searching…", "Recherche…").into() }
                        } else {
                            let more = if f.done { "" } else { "…" };
                            trf!("{} of {}{}", "{} sur {}{}", f.current.map_or(0, |i| i + 1), f.hits.len(), more)
                        };
                        let (label, _) = ui.allocate_exact_size(vec2(100.0, 30.0), Sense::hover());
                        let color = if f.done && f.hits.is_empty() && !f.query.is_empty() { pal.danger } else { pal.text2 };
                        ui.painter().text(label.center(), Align2::CENTER_CENTER, count, FontId::proportional(13.0), color);
                        let (up, _) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::hover());
                        if icon_button(ui, up, Icon::ChevronUp, 12.0, pal, tr("Previous (Shift+Enter)", "Précédent (Maj+Entrée)")).clicked() {
                            tab.step_hit(false);
                        }
                        let (down, _) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::hover());
                        if icon_button(ui, down, Icon::ChevronDown, 12.0, pal, tr("Next (Enter)", "Suivant (Entrée)")).clicked() {
                            tab.step_hit(true);
                        }
                        let (x, _) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::hover());
                        if icon_button(ui, x, Icon::Close, 9.0, pal, tr("Close (Esc)", "Fermer (Échap)")).clicked() {
                            close = true;
                        }
                    });
                });
        });
        if close {
            tab.find.open = false;
        }
        if changed {
            self.start_search();
        }
    }
}

// ---------- small widgets ----------

enum TabAction {
    None,
    Select,
    Close,
    Folder,
    CopyPath,
    /// Read the file again.
    Reload,
    /// Beside the active document, or not any more.
    Beside,
    /// This other document beside the active one.
    With(DocId),
    /// A PDF to pick on disk, beside the active one.
    OpenBeside,
    Leave,
}

/// Where a tab stands.
#[derive(Clone, Copy)]
struct TabLook {
    active: bool,
    /// Shown beside the active one.
    beside: bool,
    /// Two documents are shown.
    split: bool,
}

/// `hit` is where a click selects the tab: the whole height of the bar, so that the top edge
/// of the screen works in a maximized window.
fn tab_ui(ui: &mut Ui, rect: Rect, hit: Rect, tab: &Tab, look: TabLook, others: &[(DocId, String)], pal: &Palette) -> TabAction {
    let TabLook { active, beside, split } = look;
    let r = ui.interact(hit, Id::unique(("tab", tab.id)), Sense::click()).on_hover_text(tab.path.display().to_string());
    let painter = ui.painter();
    if active {
        painter.rect_filled(rect, 8, pal.tab_active);
        painter.rect_stroke(rect, 8, Stroke::new(1.0, pal.border), StrokeKind::Inside);
    } else if r.hovered() || beside {
        painter.rect_filled(rect, 8, pal.hover);
    }
    let icon_rect = Rect::from_center_size(pos2(rect.left() + 18.0, rect.center().y), vec2(16.0, 16.0));
    icons::paint(painter, icon_rect, Icon::Document, 14.0, pal.accent);
    let close = Rect::from_center_size(pos2(rect.right() - 16.0, rect.center().y), vec2(22.0, 22.0));
    // the name takes the place of the close button when it is not shown
    let closable = active || ui.rect_contains_pointer(hit);
    let text_right = if closable { close.left() - 4.0 } else { rect.right() - 10.0 };
    let text_w = (text_right - icon_rect.right() - 8.0).max(10.0);
    let mut job = egui::text::LayoutJob::single_section(
        tab.name.clone(),
        egui::TextFormat { font_id: FontId::proportional(14.0), color: if active || beside { pal.text } else { pal.text2 }, ..Default::default() },
    );
    job.wrap = egui::text::TextWrapping { max_width: text_w, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    ui.painter().galley(pos2(icon_rect.right() + 8.0, rect.center().y - galley.size().y / 2.0), galley, pal.text);

    let cr = ui.interact(close, Id::unique(("tab-close", tab.id)), Sense::click());
    if closable {
        if cr.hovered() {
            ui.painter().rect_filled(close, 4, pal.pressed);
        }
        icons::paint(ui.painter(), close, Icon::Close, 9.0, pal.text2);
    }
    let mut picked = TabAction::None;
    r.context_menu(|ui| {
        if beside || (active && split) {
            if menu_item(ui, pal, true, Icon::Document, tr("Stop showing side by side", "Ne plus afficher à côté"), "") {
                picked = TabAction::Leave;
            }
        } else if !active {
            if menu_item(ui, pal, true, Icon::TwoPages, tr("Show side by side", "Afficher à côté"), "") {
                picked = TabAction::Beside;
            }
        } else {
            // the document being read: beside which other one?
            match others {
                [] => {
                    if menu_item(ui, pal, true, Icon::TwoPages, tr("Open a PDF side by side…", "Ouvrir un PDF à côté…"), "") {
                        picked = TabAction::OpenBeside;
                    }
                }
                [(id, _)] => {
                    if menu_item(ui, pal, true, Icon::TwoPages, tr("Show side by side", "Afficher à côté"), "") {
                        picked = TabAction::With(*id);
                    }
                }
                _ => {
                    let slot = egui::Atom::custom(egui::IdSalt::new("menu-icon"), vec2(18.0, 16.0));
                    let r = ui.menu_button((slot, tr("Show side by side with", "Afficher à côté de")), |ui| {
                        for (id, name) in others {
                            if menu_item(ui, pal, true, Icon::Document, name, "") {
                                picked = TabAction::With(*id);
                            }
                        }
                    });
                    let b = r.response.rect;
                    let at = pos2(b.left() + ui.spacing().button_padding.x + 9.0, b.center().y + 1.0);
                    icons::paint(ui.painter(), Rect::from_center_size(at, vec2(16.0, 16.0)), Icon::TwoPages, 13.0, pal.text2);
                }
            }
        }
        ui.separator();
        if menu_item(ui, pal, true, Icon::Reload, tr("Reload", "Recharger"), "F5") {
            picked = TabAction::Reload;
        }
        path_menu(ui, pal, &mut picked);
        ui.separator();
        if menu_item(ui, pal, true, Icon::Close, tr("Close", "Fermer"), "") {
            picked = TabAction::Close;
        }
    });
    if !matches!(picked, TabAction::None) {
        picked
    } else if cr.clicked() || r.clicked_by(PointerButton::Middle) {
        TabAction::Close
    } else if r.clicked() {
        TabAction::Select
    } else {
        TabAction::None
    }
}

/// An entry of a menu: icon, text, shortcut (may be empty). True when it is clicked.
fn menu_item(ui: &mut Ui, pal: &Palette, enabled: bool, icon: Icon, text: &str, shortcut: &str) -> bool {
    ui.add_enabled_ui(enabled, |ui| {
        let slot = egui::IdSalt::new("menu-icon");
        let mut button = egui::Button::new((egui::Atom::custom(slot, vec2(18.0, 16.0)), text));
        if !shortcut.is_empty() {
            button = button.shortcut_text(shortcut);
        }
        let r = button.atom_ui(ui);
        if let Some(rect) = r.rect(slot) {
            let size = if matches!(icon, Icon::Close) { 9.0 } else { 13.0 };
            // on the letters, which sit a little under the middle of the row
            icons::paint(ui.painter(), rect.translate(vec2(0.0, 1.0)), icon, size, pal.text2);
        }
        r.clicked()
    })
    .inner
}

/// The menu entries about the file itself.
fn path_menu(ui: &mut Ui, pal: &Palette, picked: &mut TabAction) {
    if menu_item(ui, pal, true, Icon::Folder, tr("Open the folder", "Ouvrir le dossier"), "") {
        *picked = TabAction::Folder;
    }
    if menu_item(ui, pal, true, Icon::Path, tr("Copy the path", "Copier le chemin"), "") {
        *picked = TabAction::CopyPath;
    }
}

/// A page picture drawn into `rect`, turned `q` quarter turns clockwise.
fn paint_turned(painter: &egui::Painter, tex: egui::TextureId, rect: Rect, q: u8) {
    let corners = [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()];
    let shown = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let mut mesh = egui::Mesh::with_texture(tex);
    for (c, s) in corners.into_iter().zip(shown) {
        let [u, v] = layout::unturn_pt(q, s);
        mesh.vertices.push(egui::epaint::Vertex { pos: c, uv: pos2(u, v), color: Color32::WHITE });
    }
    mesh.indices.extend([0, 1, 2, 0, 2, 3]);
    painter.add(egui::Shape::mesh(mesh));
}

fn icon_button(ui: &mut Ui, rect: Rect, icon: Icon, size: f32, pal: &Palette, tip: &str) -> egui::Response {
    let r = ui.interact(rect, ui.next_auto_id(), Sense::click());
    ui.skip_ahead_auto_ids(1);
    if r.is_pointer_button_down_on() {
        ui.painter().rect_filled(rect, 6, pal.pressed);
    } else if r.hovered() {
        ui.painter().rect_filled(rect, 6, pal.hover);
    }
    icons::paint(ui.painter(), rect, icon, size, pal.text);
    r.on_hover_text(tip)
}

fn toggle_button(ui: &mut Ui, rect: Rect, icon: Icon, on: bool, pal: &Palette, tip: &str) -> egui::Response {
    if on {
        ui.painter().rect_filled(rect, 6, pal.pressed);
    }
    let r = icon_button(ui, rect, icon, 14.0, pal, tip);
    if on {
        ui.painter()
            .line_segment([pos2(rect.center().x - 6.0, rect.bottom() - 2.0), pos2(rect.center().x + 6.0, rect.bottom() - 2.0)], Stroke::new(2.0, pal.accent));
    }
    r
}

/// Shows a file in the Explorer (a test run writes it down instead).
fn show_folder(screenshot: &Option<PathBuf>, disk: &Disk, path: &Path) {
    if let Some(shot) = screenshot {
        let _ = std::fs::write(shot.with_extension("folder"), path.display().to_string());
    } else {
        disk.show_folder(path.to_path_buf());
    }
}

/// Opens a web address (in a test run, writes it down beside the screenshot instead).
fn follow_url(screenshot: &Option<PathBuf>, status: &mut Option<(String, Instant)>, url: &str) {
    if let Some(shot) = screenshot {
        let _ = std::fs::write(shot.with_extension("link"), url);
    } else if !links::open_url(url) {
        *status = Some((trf!("Link not opened: {}", "Lien non ouvert : {}", url), Instant::now()));
    }
}

/// A toggle showing a short text instead of an icon ("1:1").
fn text_toggle(ui: &mut Ui, rect: Rect, text: &str, on: bool, pal: &Palette, tip: &str) -> egui::Response {
    if on {
        ui.painter().rect_filled(rect, 6, pal.pressed);
    }
    let r = ui.interact(rect, ui.next_auto_id(), Sense::click());
    ui.skip_ahead_auto_ids(1);
    if r.hovered() && !on {
        ui.painter().rect_filled(rect, 6, pal.hover);
    }
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(12.5), pal.text);
    if on {
        ui.painter()
            .line_segment([pos2(rect.center().x - 6.0, rect.bottom() - 2.0), pos2(rect.center().x + 6.0, rect.bottom() - 2.0)], Stroke::new(2.0, pal.accent));
    }
    r.on_hover_text(tip)
}

/// "This file has changed", over the pages. True: reload it, false: leave it as it is.
fn changed_band(ui: &mut Ui, band: Rect, corner: u8, doc: DocId, pal: &Palette) -> Option<bool> {
    // as round as the pane when it is at its top
    let corners = egui::CornerRadius { nw: corner, ne: corner, sw: 0, se: 0 };
    ui.painter().rect_filled(band, corners, pal.accent.gamma_multiply(0.16));
    ui.painter().line_segment([band.left_bottom(), band.right_bottom()], Stroke::new(1.0, pal.divider));
    let mut picked = None;
    let mut right = band.right() - 10.0;
    for (reload, text) in [(false, tr("Ignore", "Ignorer")), (true, tr("Reload", "Recharger"))] {
        let color = if reload { pal.window } else { pal.text };
        let galley = ui.painter().layout_no_wrap(text.into(), FontId::proportional(13.0), color);
        let button = Rect::from_min_max(pos2(right - galley.size().x - 24.0, band.top() + 6.0), pos2(right, band.bottom() - 6.0));
        right = button.left() - 6.0;
        let r = ui.interact(button, Id::unique(("changed", doc, reload)), Sense::click());
        let fill = match (reload, r.hovered()) {
            (true, false) => pal.accent,
            (true, true) => pal.accent.gamma_multiply(0.85),
            (false, false) => pal.hover,
            (false, true) => pal.pressed,
        };
        ui.painter().rect_filled(button, 6, fill);
        ui.painter().galley(button.center() - galley.size() / 2.0, galley, color);
        if r.clicked() {
            picked = Some(reload);
        }
    }
    let said = tr("This file has changed. Reload it?", "Ce fichier a changé. Le recharger ?");
    let mut job = egui::text::LayoutJob::simple_singleline(said.into(), FontId::proportional(14.0), pal.text);
    job.wrap =
        egui::text::TextWrapping { max_width: (right - band.left() - 14.0).max(10.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    ui.painter().galley(pos2(band.left() + 14.0, band.center().y - galley.size().y / 2.0), galley, pal.text);
    picked
}

/// A protected document: its name, a field for the password. Returns what to try.
fn password_ui(ui: &mut Ui, pal: &Palette, tab: &mut Tab) -> Option<String> {
    let c = ui.max_rect().center();
    icons::paint(ui.painter(), Rect::from_center_size(c - vec2(0.0, 92.0), vec2(40.0, 40.0)), Icon::Lock, 32.0, pal.text3);
    ui.painter().text(c - vec2(0.0, 48.0), Align2::CENTER_CENTER, &tab.name, FontId::proportional(16.0), pal.text);
    ui.painter().text(
        c - vec2(0.0, 24.0),
        Align2::CENTER_CENTER,
        tr("This PDF is protected by a password.", "Ce PDF est protégé par un mot de passe."),
        FontId::proportional(14.0),
        pal.text2,
    );

    let (field_w, button_w, h) = (240.0, 72.0, 32.0);
    let row = Rect::from_center_size(c + vec2(0.0, 16.0), vec2(field_w + 8.0 + button_w, h));
    let field = Rect::from_min_size(row.min, vec2(field_w, h));
    let id = Id::unique(("password-field", tab.id));
    let refused = tab.password.sent && tab.password.typed.is_empty();
    let edge = if refused {
        pal.danger
    } else if ui.memory(|m| m.has_focus(id)) {
        pal.accent
    } else {
        pal.border
    };
    ui.painter().rect(field, 6, pal.field, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
    let edit = egui::TextEdit::singleline(&mut tab.password.typed)
        .id(id)
        .password(true)
        .frame(egui::Frame::NONE)
        .hint_text(tr("Password", "Mot de passe"))
        .text_color(pal.text)
        .align(Align2::LEFT_CENTER);
    let r = ui.put(field.shrink2(vec2(10.0, 3.0)), edit);
    if std::mem::take(&mut tab.password.focus) {
        r.request_focus();
    }
    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    let button = Rect::from_min_size(pos2(field.right() + 8.0, row.top()), vec2(button_w, h));
    let b = ui.interact(button, Id::unique(("password-open", tab.id)), Sense::click());
    ui.painter().rect_filled(button, 6, if b.hovered() { pal.pressed } else { pal.hover });
    ui.painter().rect_stroke(button, 6, Stroke::new(1.0, pal.border), egui::StrokeKind::Inside);
    ui.painter().text(button.center(), Align2::CENTER_CENTER, tr("Open", "Ouvrir"), FontId::proportional(14.0), pal.text);
    let clicked = b.clicked();
    if refused {
        ui.painter().text(
            pos2(c.x, row.bottom() + 20.0),
            Align2::CENTER_CENTER,
            tr("Wrong password, try again.", "Mot de passe incorrect, réessaie."),
            FontId::proportional(13.0),
            pal.text,
        );
    }
    if !(enter || clicked) {
        return None;
    }
    if tab.password.typed.is_empty() {
        tab.password.focus = true;
        return None;
    }
    Some(std::mem::take(&mut tab.password.typed))
}

enum RecentPick {
    Open(PathBuf),
    Forget(PathBuf),
    Folder(PathBuf),
}

const RECENT_ROW: f32 = 46.0;

/// No document open: how to open one, and the recent ones.
fn empty_state(ui: &mut Ui, pal: &Palette, recent: &[PathBuf]) -> Option<RecentPick> {
    let r = ui.max_rect();
    let list_h = if recent.is_empty() { 0.0 } else { 40.0 + recent.len() as f32 * RECENT_ROW };
    // the whole block centered: icon and hint, then the list
    let top = (r.center().y - (120.0 + list_h) / 2.0).max(r.top() + 16.0);
    let c = pos2(r.center().x, top);
    icons::paint(ui.painter(), Rect::from_center_size(c + vec2(0.0, 24.0), vec2(48.0, 48.0)), Icon::Document, 40.0, pal.text3);
    ui.painter().text(c + vec2(0.0, 76.0), Align2::CENTER_CENTER, tr("Drop a PDF here", "Glisse un PDF ici"), FontId::proportional(16.0), pal.text);
    ui.painter().text(
        c + vec2(0.0, 100.0),
        Align2::CENTER_CENTER,
        tr("or press Ctrl+O to choose one", "ou Ctrl+O pour en choisir un"),
        FontId::proportional(14.0),
        pal.text2,
    );
    if recent.is_empty() {
        return None;
    }
    let w = 520.0_f32.min(r.width() - 32.0);
    let left = r.center().x - w / 2.0;
    let mut y = top + 140.0;
    ui.painter().text(pos2(left + 12.0, y + 10.0), Align2::LEFT_CENTER, tr("Recent", "Récents"), FontId::proportional(13.0), pal.text2);
    y += 28.0;
    let mut pick = None;
    for (i, path) in recent.iter().enumerate() {
        let row = Rect::from_min_size(pos2(left, y), vec2(w, RECENT_ROW - 4.0));
        let resp = ui.interact(row, Id::unique(("recent", i)), Sense::click()).on_hover_text(path.display().to_string());
        if resp.hovered() {
            ui.painter().rect_filled(row, 6, pal.hover);
        }
        let icon = Rect::from_center_size(pos2(row.left() + 20.0, row.center().y), vec2(16.0, 16.0));
        icons::paint(ui.painter(), icon, Icon::Document, 14.0, pal.accent);
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let dir = path.parent().map(|d| d.display().to_string()).unwrap_or_default();
        let text_left = icon.right() + 10.0;
        let text_w = row.right() - text_left - 10.0;
        for (s, size, color, dy) in [(name, 14.0, pal.text, -9.0), (dir, 12.0, pal.text3, 10.0)] {
            let mut job = egui::text::LayoutJob::simple_singleline(s, FontId::proportional(size), color);
            job.wrap = egui::text::TextWrapping::truncate_at_width(text_w);
            let g = ui.painter().layout_job(job);
            ui.painter().galley(pos2(text_left, row.center().y + dy - g.size().y / 2.0), g, color);
        }
        if resp.clicked() {
            pick = Some(RecentPick::Open(path.clone()));
        }
        resp.context_menu(|ui| {
            if menu_item(ui, pal, true, Icon::Folder, tr("Open the folder", "Ouvrir le dossier"), "") {
                pick = Some(RecentPick::Folder(path.clone()));
            }
            if menu_item(ui, pal, true, Icon::Close, tr("Remove from the list", "Retirer de la liste"), "") {
                pick = Some(RecentPick::Forget(path.clone()));
            }
        });
        y += RECENT_ROW;
    }
    pick
}

/// Resizing from the window's edges (the window has no system frame).
fn resize_edges(ui: &mut Ui) {
    let rect = ui.ctx().content_rect();
    let Some(pos) = ui.input(|i| i.pointer.hover_pos()) else { return };
    let e = RESIZE_EDGE;
    let (l, r, t, b) = (pos.x - rect.left() < e, rect.right() - pos.x < e, pos.y - rect.top() < e, rect.bottom() - pos.y < e);
    let dir = match (l, r, t, b) {
        (true, _, true, _) => Some((ResizeDirection::NorthWest, CursorIcon::ResizeNorthWest)),
        (_, true, true, _) => Some((ResizeDirection::NorthEast, CursorIcon::ResizeNorthEast)),
        (true, _, _, true) => Some((ResizeDirection::SouthWest, CursorIcon::ResizeSouthWest)),
        (_, true, _, true) => Some((ResizeDirection::SouthEast, CursorIcon::ResizeSouthEast)),
        (true, ..) => Some((ResizeDirection::West, CursorIcon::ResizeWest)),
        (_, true, ..) => Some((ResizeDirection::East, CursorIcon::ResizeEast)),
        (_, _, true, _) => Some((ResizeDirection::North, CursorIcon::ResizeNorth)),
        (.., true) => Some((ResizeDirection::South, CursorIcon::ResizeSouth)),
        _ => None,
    };
    if let Some((dir, cursor)) = dir {
        ui.ctx().set_cursor_icon(cursor);
        if ui.input(|i| i.pointer.primary_pressed()) {
            ui.send_viewport_cmd(ViewportCommand::BeginResize(dir));
        }
    }
}

// ---------- helpers ----------

/// A shortcut and the same with Maj, told apart: egui ignores a Maj too many, so the one with it
/// has to be looked for first.
fn consume_both(i: &mut egui::InputState, modifiers: Modifiers, key: Key) -> (bool, bool) {
    let shifted = i.consume_key(modifiers | Modifiers::SHIFT, key);
    (i.consume_key(modifiers, key), shifted)
}

pub fn is_pdf(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

/// Forgets the copies still waiting in the documents not `shown`: coming back to them later must
/// not replace the clipboard.
fn forget_hidden_copies(tabs: &mut [Tab], shown: [Option<DocId>; 2]) {
    for t in tabs.iter_mut().filter(|t| !shown.contains(&Some(t.id))) {
        t.copy_pending = None;
    }
}

/// Two tabs on the same file: the place of the one opened last, and the other one.
fn twin(tabs: &[Tab]) -> Option<(usize, DocId)> {
    tabs.iter().enumerate().find_map(|(i, t)| {
        let first = tabs.iter().find(|o| o.id < t.id && t.real.is_some() && o.real == t.real)?;
        Some((i, first.id))
    })
}

/// The page asked for in the page number field, when the reader leaves it: only if the number
/// was changed, or on Enter. A click in the field and out again moves nothing.
fn page_typed(typed: &str, was: &str, enter: bool) -> Option<usize> {
    let page = typed.trim().parse::<usize>().ok()?;
    (enter || typed.trim() != was).then(|| page.saturating_sub(1))
}

/// The last folders of a path and its file name, for the toolbar.
fn breadcrumb(p: &Path) -> Vec<String> {
    let parts: Vec<String> = p
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            std::path::Component::Prefix(pre) => Some(pre.as_os_str().to_string_lossy().trim_end_matches('\\').to_string()),
            _ => None,
        })
        .collect();
    let skip = parts.len().saturating_sub(4);
    parts.into_iter().skip(skip).collect()
}

fn percent(zoom: f32) -> String {
    trf!("{}%", "{} %", (zoom * 100.0).round())
}

fn human_size(bytes: u64, french: bool) -> String {
    let b = bytes as f64;
    let [bytes_unit, kilo, mega] = if french { ["o", "Ko", "Mo"] } else { ["B", "KB", "MB"] };
    if b < 1024.0 {
        format!("{bytes} {bytes_unit}")
    } else if b < 1024.0 * 1024.0 {
        format!("{:.0} {kilo}", b / 1024.0)
    } else {
        let n = format!("{:.1}", b / 1024.0 / 1024.0);
        format!("{} {mega}", if french { n.replace('.', ",") } else { n })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_opened_document_starts_at_the_top() {
        let mut t = Tab::new(1, PathBuf::from("x.pdf"));
        t.ready(vec![[595.0, 842.0]; 3]);
        assert_eq!(t.jump, Some(0.0));
        assert_eq!(t.page_count(), 3);
    }

    /// Three pages, read down to the middle of the last one.
    fn reading() -> Tab {
        let mut t = Tab::new(1, PathBuf::from("x.pdf"));
        t.ready(vec![[595.0, 842.0]; 3]);
        t.zoom = 1.0;
        t.current = 2;
        let l = t.layout();
        t.scroll_y = l.anchor_to_y((2, 0.5)) - layout::MARGIN;
        t
    }

    #[test]
    fn a_document_read_again_stays_where_it_was() {
        let mut t = reading();
        t.texts_asked.insert(2);
        t.sel = Some(Selection { anchor: Pos { page: 2, index: 0 }, head: Pos { page: 2, index: 5 } });
        t.refreshed(vec![[595.0, 842.0]; 5], Vec::new());
        assert_eq!(t.page_count(), 5);
        let (page, frac) = t.reload_at.unwrap();
        assert!(page == 2 && (frac - 0.5).abs() < 0.01, "{page} {frac}");
        assert_eq!(t.current, 2);
        // nothing left of the version before
        assert!(t.texts_asked.is_empty() && t.sel.is_none());
    }

    #[test]
    fn a_document_now_shorter_shows_its_last_page() {
        let mut t = reading();
        t.refreshed(vec![[595.0, 842.0]; 2], Vec::new());
        assert_eq!((t.reload_at, t.current), (Some((1, 0.0)), 1));
    }

    #[test]
    fn a_protected_document_read_again_keeps_its_place_through_the_password() {
        let mut t = reading();
        t.reloading = true;
        t.locked();
        assert!(matches!(t.state, DocState::Locked) && !t.reloading);
        t.refreshed(vec![[595.0, 842.0]; 3], Vec::new());
        assert_eq!(t.reload_at.map(|a| a.0), Some(2));
    }

    #[test]
    fn a_search_done_again_does_not_move_the_page() {
        let mut t = reading();
        t.refreshed(vec![[595.0, 842.0]; 3], Vec::new());
        t.jump = None;
        t.find.hits.push(Hit { page: 0, rects: vec![[0.0, 0.0, 0.1, 0.1]] });
        t.first_hit(0);
        assert_eq!((t.find.current, t.jump), (Some(0), None));
        // a new search does
        t.find.still = false;
        t.first_hit(0);
        assert!(t.jump.is_some());
    }

    #[test]
    fn a_shortcut_with_maj_is_not_the_one_without() {
        let press = |modifiers| {
            let mut i = egui::InputState::default();
            i.events.push(egui::Event::Key { key: Key::R, physical_key: None, pressed: true, repeat: false, modifiers });
            consume_both(&mut i, Modifiers::COMMAND, Key::R)
        };
        let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
        assert_eq!(press(ctrl), (true, false));
        assert_eq!(press(ctrl | Modifiers::SHIFT), (false, true));
        assert_eq!(press(Modifiers::NONE), (false, false));
    }

    #[test]
    fn a_copy_still_waiting_does_not_take_the_next_selection() {
        let select = |index| Selection { anchor: Pos { page: 0, index: 0 }, head: Pos { page: 0, index } };
        let mut t = Tab::new(1, PathBuf::from("x.pdf"));
        t.sel = Some(select(5));
        t.ask_copy(true);
        assert_eq!(t.pending_copy(), Some(true));
        // Escape, then another selection
        t.sel = Some(select(9));
        assert_eq!(t.pending_copy(), None);
        t.sel = Some(select(5));
        assert_eq!(t.pending_copy(), None);
    }

    #[test]
    fn a_copy_waits_only_in_a_document_on_screen() {
        let mut tabs: Vec<Tab> = (1..=3).map(|id| Tab::new(id, PathBuf::from("x.pdf"))).collect();
        for t in &mut tabs {
            t.sel = Some(Selection { anchor: Pos { page: 0, index: 0 }, head: Pos { page: 0, index: 5 } });
            t.ask_copy(false);
        }
        // 2 is read, 1 is beside it
        forget_hidden_copies(&mut tabs, [Some(2), Some(1)]);
        assert_eq!(tabs.iter_mut().map(|t| t.pending_copy()).collect::<Vec<_>>(), vec![Some(false), Some(false), None]);
        // a new document opens alone
        forget_hidden_copies(&mut tabs, [Some(4), None]);
        assert!(tabs.iter_mut().all(|t| t.pending_copy().is_none()));
    }

    #[test]
    fn leaving_the_page_field_untouched_moves_nothing() {
        assert_eq!(page_typed("12", "12", false), None);
        assert_eq!(page_typed("14", "12", false), Some(13));
        // Enter on the same number: back to the top of the page
        assert_eq!(page_typed(" 12", "12", true), Some(11));
        assert_eq!(page_typed("0", "12", true), Some(0));
        assert_eq!(page_typed("", "12", true), None);
        assert_eq!(page_typed("douze", "12", true), None);
    }

    #[test]
    fn one_file_opened_two_ways_is_one_document() {
        let tab = |id, real: Option<&str>| {
            let mut t = Tab::new(id, PathBuf::from(format!("{id}.pdf")));
            t.real = real.map(PathBuf::from);
            t
        };
        // not known yet, or different
        assert_eq!(twin(&[tab(1, None), tab(2, None), tab(3, Some("a")), tab(4, Some("b"))]), None);
        // the later one goes, wherever its tab is
        assert_eq!(twin(&[tab(7, Some("a")), tab(3, Some("a"))]), Some((0, 3)));
    }

    #[test]
    fn only_pdf_files_are_taken() {
        assert!(is_pdf(Path::new("a.pdf")));
        assert!(is_pdf(Path::new("B.PDF")));
        assert!(!is_pdf(Path::new("c.docx")));
        assert!(!is_pdf(Path::new("pdf")));
    }

    #[test]
    fn breadcrumb_keeps_the_last_parts() {
        assert_eq!(breadcrumb(Path::new("/a/b/c/d/e/f.pdf")), vec!["c", "d", "e", "f.pdf"]);
        assert_eq!(breadcrumb(Path::new("/x/f.pdf")), vec!["x", "f.pdf"]);
    }

    #[test]
    fn sizes_read_like_explorer() {
        assert_eq!(human_size(500, true), "500 o");
        assert_eq!(human_size(2048, true), "2 Ko");
        assert_eq!(human_size(2_500_000, true), "2,4 Mo");
        assert_eq!(human_size(500, false), "500 B");
        assert_eq!(human_size(2_500_000, false), "2.4 MB");
    }
}
