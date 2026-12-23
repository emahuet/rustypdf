#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! rustyPDF: a PDF viewer with tabs, and nothing else.

mod app;
mod budget;
mod default_app;
mod disk;
mod engine;
mod facing;
mod folder;
mod icons;
mod inbox;
mod ipc;
mod lang;
mod layout;
mod leaving;
mod links;
mod markdown;
mod nesting;
mod outline;
mod panes;
mod print;
mod resume;
mod search;
mod select;
mod tabbar;
mod theme;
mod watch;

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Default, PartialEq)]
struct Args {
    files: Vec<PathBuf>,
    /// Saves a picture of the window there once the pages are drawn, then quits (for tests).
    screenshot: Option<PathBuf>,
    sidebar: Option<bool>,
    size: Option<[f32; 2]>,
    page: Option<usize>,
    /// "dark" or "light" instead of following Windows (for tests).
    theme: Option<String>,
    /// Prints to this printer without a dialog, then quits (for tests).
    print_to: Option<String>,
    /// File written by a "print to file" printer such as Microsoft Print to PDF.
    print_out: Option<PathBuf>,
    /// Opens the search bar with this text (for tests).
    find: Option<String>,
    /// Only registers rustyPDF with Windows, then quits.
    register: bool,
    /// Takes that back, then quits.
    unregister: bool,
    /// "en" or "fr" instead of the language of Windows.
    lang: Option<String>,
    /// A mouse drag from x1,y1 to x2,y2 (window points) before the screenshot (for tests).
    drag: Option<[f32; 4]>,
    /// A single click there before the screenshot (for tests).
    click: Option<[f32; 2]>,
    /// That click is made with the right button.
    right: bool,
    /// Clicks made after the first one, in order (for tests).
    then: Vec<[f32; 2]>,
    /// Shows the first two PDFs side by side.
    beside: bool,
    /// Down arrow presses after the click (for tests).
    down: u32,
    /// Typed in the password field of a protected PDF, then Enter (for tests).
    password: Option<String>,
    /// File of the reading positions, instead of the usual one (for tests).
    state: Option<PathBuf>,
    /// Milliseconds to wait before the clicks and the screenshot (for tests).
    wait: u64,
}

fn parse_args(args: impl IntoIterator<Item = OsString>) -> Args {
    let mut a = Args::default();
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        match arg.to_str() {
            Some("--screenshot") => a.screenshot = it.next().map(PathBuf::from),
            Some("--sidebar") => a.sidebar = Some(true),
            Some("--no-sidebar") => a.sidebar = Some(false),
            Some("--theme") => a.theme = it.next().and_then(|s| s.into_string().ok()),
            Some("--print-to") => a.print_to = it.next().and_then(|s| s.into_string().ok()),
            Some("--then") => a.then.extend(it.next().and_then(|s| {
                let v: Vec<f32> = s.to_str()?.split(',').filter_map(|n| n.trim().parse().ok()).collect();
                <[f32; 2]>::try_from(v).ok()
            })),
            Some("--beside") => a.beside = true,
            Some("--register") => a.register = true,
            Some("--unregister") => a.unregister = true,
            Some("--lang") => a.lang = it.next().and_then(|s| s.into_string().ok()),
            Some("--find") => a.find = it.next().and_then(|s| s.into_string().ok()),
            Some("--print-out") => a.print_out = it.next().map(PathBuf::from),
            Some("--drag") => {
                a.drag = it.next().and_then(|s| {
                    let v: Vec<f32> = s.to_str()?.split(',').filter_map(|n| n.trim().parse().ok()).collect();
                    <[f32; 4]>::try_from(v).ok()
                })
            }
            Some(o @ ("--click" | "--right-click")) => {
                a.right = o == "--right-click";
                a.click = it.next().and_then(|s| {
                    let v: Vec<f32> = s.to_str()?.split(',').filter_map(|n| n.trim().parse().ok()).collect();
                    <[f32; 2]>::try_from(v).ok()
                })
            }
            Some("--wait") => a.wait = it.next().and_then(|s| s.to_str()?.parse().ok()).unwrap_or(0),
            Some("--state") => a.state = it.next().map(PathBuf::from),
            Some("--password") => a.password = it.next().and_then(|s| s.into_string().ok()),
            Some("--down") => a.down = it.next().and_then(|s| s.to_str()?.parse().ok()).unwrap_or(0),
            Some("--page") => a.page = it.next().and_then(|s| s.to_str()?.parse().ok()),
            Some("--size") => {
                a.size = it.next().and_then(|s| {
                    let (w, h) = s.to_str()?.split_once('x')?;
                    Some([w.parse().ok()?, h.parse().ok()?])
                })
            }
            _ => a.files.push(PathBuf::from(arg)),
        }
    }
    a
}

fn main() -> eframe::Result {
    let args = parse_args(std::env::args_os().skip(1));
    lang::init(args.lang.as_deref());
    if args.unregister {
        default_app::unregister("Software");
        return Ok(());
    }
    if args.register {
        let exe = std::env::current_exe().map_err(|e| eframe::Error::AppCreation(e.to_string().into()))?;
        if let Err(e) = default_app::register("Software", &exe.to_string_lossy()) {
            eprintln!("{e}");
        }
        return Ok(());
    }
    let files: Vec<PathBuf> = args.files.iter().map(|p| std::path::absolute(p).unwrap_or_else(|_| p.clone())).collect();

    // one window for every PDF: if rustyPDF already runs, hand the files over and stop
    let unattended = args.screenshot.is_some() || args.print_to.is_some();
    let (slot, inbox) = inbox::inbox();
    if !unattended {
        match ipc::join(&ipc::pipe_name(), &files) {
            // at once: the window takes a moment to open, others may already be waiting
            ipc::Role::Main(l) => ipc::serve(l, move |paths| slot.put(paths)),
            ipc::Role::HandedOver => return Ok(()),
            ipc::Role::Alone => {}
        }
    }

    let viewport = eframe::egui::ViewportBuilder::default()
        .with_title("rustyPDF")
        .with_app_id("rustypdf")
        .with_inner_size(args.size.unwrap_or([1180.0, 860.0]))
        .with_min_inner_size([520.0, 360.0])
        .with_decorations(false)
        .with_transparent(true)
        .with_drag_and_drop(true)
        .with_icon(window_icon());
    let options = eframe::NativeOptions {
        viewport,
        // a test screenshot must not reuse the size of the last session
        persist_window: !unattended,
        ..Default::default()
    };
    // keep rustyPDF known to Windows ("Open with", default apps), at its current place
    if !unattended {
        std::thread::spawn(|| {
            if let Ok(exe) = std::env::current_exe() {
                let _ = default_app::register("Software", &exe.to_string_lossy());
            }
        });
    }
    let print_out = args.print_out.map(|p| std::path::absolute(&p).unwrap_or(p));
    let opts = app::Options {
        files,
        screenshot: args.screenshot,
        sidebar: args.sidebar,
        page: args.page,
        theme: args.theme,
        print_to: args.print_to.map(|name| (name, print_out)),
        find: args.find,
        drag: args.drag.or(args.click.map(|[x, y]| [x, y, x, y])),
        click: args.click.is_some(),
        right: args.right,
        beside: args.beside,
        then: args.then,
        down: args.down,
        wait: Duration::from_millis(args.wait),
        password: args.password.filter(|_| unattended),
        // a test run keeps away from the real reading positions
        positions: if unattended { args.state } else { args.state.or_else(app::positions_file) },
    };
    eframe::run_native(
        "rustyPDF",
        options,
        Box::new(move |cc| {
            let (ctx, window) = (cc.egui_ctx.clone(), app::window_of(cc));
            inbox.wake_with(move || {
                // a minimized window draws nothing, so it would not see the paths
                ipc::bring_forward(window);
                ctx.request_repaint();
            });
            Ok(Box::new(app::RustyPdf::new(cc, opts, inbox)))
        }),
    )
}

/// The icon of the window and of the taskbar button (the exe's own icon comes from build.rs).
fn window_icon() -> eframe::egui::IconData {
    let img = image::load_from_memory(include_bytes!("../assets/rustypdf.png")).expect("PNG icon").to_rgba8();
    let (width, height) = img.dimensions();
    eframe::egui::IconData { rgba: img.into_raw(), width, height }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(v: &[&str]) -> Vec<OsString> {
        v.iter().map(OsString::from).collect()
    }

    #[test]
    fn files_and_options() {
        let a = parse_args(os(&["a.pdf", "--no-sidebar", "--size", "800x600", "b.pdf", "--page", "3"]));
        assert_eq!(a.files, vec![PathBuf::from("a.pdf"), PathBuf::from("b.pdf")]);
        assert_eq!(a.sidebar, Some(false));
        assert_eq!(a.size, Some([800.0, 600.0]));
        assert_eq!(a.page, Some(3));
        assert_eq!(a.screenshot, None);
    }

    #[test]
    fn screenshot_takes_its_path() {
        let a = parse_args(os(&["--screenshot", "out.png", "--wait", "4000", "x.pdf"]));
        assert_eq!((a.wait, a.files.len()), (4000, 1));
        assert_eq!(a.screenshot, Some(PathBuf::from("out.png")));
        assert_eq!(parse_args(os(&["--theme", "dark"])).theme.as_deref(), Some("dark"));
        assert_eq!(a.files, vec![PathBuf::from("x.pdf")]);
    }

    #[test]
    fn print_options() {
        let a = parse_args(os(&["--print-to", "Microsoft Print to PDF", "--print-out", "o.pdf", "x.pdf"]));
        assert_eq!(a.print_to.as_deref(), Some("Microsoft Print to PDF"));
        assert_eq!(a.print_out, Some(PathBuf::from("o.pdf")));
        assert_eq!(a.files, vec![PathBuf::from("x.pdf")]);
        assert_eq!(parse_args(os(&["--find", "bonjour"])).find.as_deref(), Some("bonjour"));
        assert_eq!(parse_args(os(&["--drag", "10,20.5,300,40"])).drag, Some([10.0, 20.5, 300.0, 40.0]));
        assert_eq!(parse_args(os(&["--drag", "10,20"])).drag, None);
        assert_eq!(parse_args(os(&["--click", "10,20"])).click, Some([10.0, 20.0]));
        assert_eq!(parse_args(os(&["--down", "3"])).down, 3);
        assert_eq!(parse_args(os(&["--state", "p.txt"])).state, Some(PathBuf::from("p.txt")));
        let r = parse_args(os(&["--right-click", "5,6"]));
        assert_eq!((r.click, r.right), (Some([5.0, 6.0]), true));
        assert_eq!(parse_args(os(&["--password", "été"])).password.as_deref(), Some("été"));
        assert!(parse_args(os(&["--register"])).register);
        assert!(parse_args(os(&["--unregister"])).unregister);
        assert_eq!(parse_args(os(&["--lang", "en"])).lang.as_deref(), Some("en"));
        assert_eq!(parse_args(os(&["--then", "1,2", "--then", "3,4"])).then, vec![[1.0, 2.0], [3.0, 4.0]]);
        assert!(parse_args(os(&["a.pdf", "--beside", "b.pdf"])).beside);
    }

    #[test]
    fn the_window_icon_decodes() {
        let icon = window_icon();
        assert_eq!((icon.width, icon.height), (256, 256));
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);
    }

    #[test]
    fn no_arguments_opens_an_empty_window() {
        assert_eq!(parse_args(os(&[])), Args::default());
    }
}
