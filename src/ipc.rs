//! One window for every PDF: the first rustyPDF listens on a named pipe of the Windows session,
//! and a PDF opened from Explorer while it runs is handed to it (a new tab) instead of opening
//! a second window. No network port: Windows lets only the same user write to the pipe.

use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::PathBuf;
use std::ptr::null;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, GetLastError, HWND, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION};
use windows_sys::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow, IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindowAsync};

const MAGIC: &str = "rustypdf/2";
/// The answer of the window that took the paths.
const TAKEN: &str = "taken";
/// Connections served at once; a stuck one only takes its own place.
const PLACES: u32 = 32;
/// Far more than the paths Explorer can pass.
const MAX_MESSAGE: u64 = 1024 * 1024;
/// How long to look for a window that is starting or closing, then to wait for its answer.
const LOOK: Duration = Duration::from_secs(2);
const ANSWER: Duration = Duration::from_secs(10);

/// The pipe of this user in this Windows session.
pub fn pipe_name() -> String {
    let mut session = 0;
    unsafe { ProcessIdToSessionId(std::process::id(), &mut session) };
    let user: String = std::env::var("USERNAME").unwrap_or_default().chars().filter(|c| c.is_alphanumeric()).collect();
    format!(r"\\.\pipe\rustypdf-{session}-{user}")
}

pub fn encode(paths: &[PathBuf]) -> String {
    let mut s = String::from(MAGIC);
    s.push('\n');
    for p in paths {
        s.push_str(&p.to_string_lossy());
        s.push('\n');
    }
    s.push('\n');
    s
}

/// The paths of a message, or None if it is not ours or stops before its empty line.
pub fn decode(lines: impl IntoIterator<Item = String>) -> Option<Vec<PathBuf>> {
    let mut it = lines.into_iter();
    if it.next()?.trim_end() != MAGIC {
        return None;
    }
    let mut paths = Vec::new();
    for l in it {
        let l = l.trim_end_matches(['\r', '\n']);
        if l.is_empty() {
            return Some(paths);
        }
        paths.push(PathBuf::from(l));
    }
    None
}

/// The pipe of the main window, before anyone is connected.
pub struct Listener {
    name: String,
    pipe: File,
}

/// One more place at the pipe. With `first`, only if nobody has this pipe yet.
fn place(name: &str, first: bool) -> Option<File> {
    let wide: Vec<u16> = std::ffi::OsStr::new(name).encode_wide().chain(Some(0)).collect();
    let access = PIPE_ACCESS_DUPLEX | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 };
    let mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
    // no security attributes: only this user, the administrators and Windows itself may write
    let h = unsafe { CreateNamedPipeW(wide.as_ptr(), access, mode, PLACES, 4096, 4096, 0, null()) };
    (h != INVALID_HANDLE_VALUE).then(|| unsafe { File::from_raw_handle(h) })
}

/// What this process is, next to a rustyPDF that may already run.
pub enum Role {
    /// The main window: it takes the PDFs opened from now on.
    Main(Listener),
    /// The running window has taken the paths: nothing left to do.
    HandedOver,
    /// Another window has the pipe and did not answer: a window of its own.
    Alone,
}

/// Becomes the main window, or hands `paths` to it. Explorer starts one process per file when
/// several are opened at once, and the main window may be starting, or closing: it looks for
/// it for a while.
pub fn join(name: &str, paths: &[PathBuf]) -> Role {
    let start = Instant::now();
    loop {
        match connect(name) {
            Ok(pipe) => match hand_over(pipe, encode(paths)) {
                Answer::Taken => return Role::HandedOver,
                Answer::Silence => return Role::Alone,
                // it is closing: its place is free in a moment
                Answer::Refused => {}
            },
            Err(e) if e.raw_os_error() == Some(ERROR_FILE_NOT_FOUND as i32) => {
                if let Some(pipe) = place(name, true) {
                    return Role::Main(Listener { name: name.into(), pipe });
                }
                // another one took it just now: next time round, it is there to connect to
            }
            // every place taken for the moment
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {}
            Err(_) => return Role::Alone,
        }
        if start.elapsed() > LOOK {
            return Role::Alone;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn connect(name: &str) -> io::Result<File> {
    // whoever listens may know who we are, not act in our name
    OpenOptions::new().read(true).write(true).security_qos_flags(SECURITY_IDENTIFICATION).open(name)
}

enum Answer {
    Taken,
    /// Refused, not understood, or the other side is gone.
    Refused,
    Silence,
}

/// Sends the message and waits for the answer, on a thread left behind if it never comes.
fn hand_over(mut pipe: File, msg: String) -> Answer {
    // Explorer has just started us: we may come to the front, and lend that right to the window
    unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut answer = String::new();
        let ok = pipe.write_all(msg.as_bytes()).is_ok() && BufReader::new(pipe.take(64)).read_line(&mut answer).is_ok() && answer.trim_end() == TAKEN;
        let _ = tx.send(ok);
    });
    match rx.recv_timeout(ANSWER) {
        Ok(true) => Answer::Taken,
        Ok(false) => Answer::Refused,
        Err(_) => Answer::Silence,
    }
}

/// Shows the window, minimized or not, above the others.
pub fn bring_forward(window: isize) {
    let h = window as HWND;
    unsafe {
        if IsIconic(h) != 0 {
            ShowWindowAsync(h, SW_RESTORE);
        }
        SetForegroundWindow(h);
    }
}

/// Answers each message on a thread of its own: a slow one does not hold the others. `on_paths`
/// says whether it takes them.
pub fn serve(listener: Listener, on_paths: impl Fn(Vec<PathBuf>) -> bool + Send + Sync + 'static) {
    let on_paths = Arc::new(on_paths);
    std::thread::spawn(move || {
        let Listener { name, mut pipe } = listener;
        loop {
            let connected = unsafe { ConnectNamedPipe(pipe.as_raw_handle(), std::ptr::null_mut()) != 0 || GetLastError() == ERROR_PIPE_CONNECTED };
            // the next place first, so that the pipe never disappears
            let next = loop {
                match place(&name, false) {
                    Some(p) => break p,
                    None => std::thread::sleep(Duration::from_millis(100)),
                }
            };
            let current = std::mem::replace(&mut pipe, next);
            if connected {
                let on_paths = on_paths.clone();
                std::thread::spawn(move || answer(current, &*on_paths));
            }
        }
    });
}

fn answer(mut pipe: File, on_paths: &dyn Fn(Vec<PathBuf>) -> bool) {
    let lines = BufReader::new((&pipe).take(MAX_MESSAGE)).lines().map_while(Result::ok);
    if let Some(paths) = decode(lines) {
        let _ = writeln!(pipe, "{}", if on_paths(paths) { TAKEN } else { "closing" });
        // until the other side has read it
        let _ = pipe.sync_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_name(what: &str) -> String {
        format!(r"\\.\pipe\rustypdf-test-{what}-{}", std::process::id())
    }

    fn main_window(name: &str) -> mpsc::Receiver<Vec<PathBuf>> {
        let Role::Main(listener) = join(name, &[]) else { panic!("the pipe is free") };
        let (tx, rx) = mpsc::channel();
        serve(listener, move |p| tx.send(p).is_ok());
        rx
    }

    #[test]
    fn round_trip_keeps_paths() {
        let paths = vec![PathBuf::from(r"C:\Docs\a b\été.pdf"), PathBuf::from("x.pdf")];
        let msg = encode(&paths);
        let back = decode(msg.lines().map(String::from)).unwrap();
        assert_eq!(back, paths);
    }

    #[test]
    fn foreign_message_is_ignored() {
        assert_eq!(decode(["GET / HTTP/1.1".to_string()]), None);
        assert_eq!(decode(Vec::<String>::new()), None);
        // cut short: a path may be missing its end
        assert_eq!(decode([MAGIC.to_string(), "C:\\Do".to_string()]), None);
    }

    #[test]
    fn second_instance_hands_over_to_the_first() {
        let name = test_name("hand-over");
        let rx = main_window(&name);
        for file in ["a.pdf", "b.pdf"] {
            assert!(matches!(join(&name, &[PathBuf::from(file)]), Role::HandedOver));
            // already there when the second instance gets its answer
            assert_eq!(rx.try_recv().unwrap(), vec![PathBuf::from(file)]);
        }
    }

    #[test]
    fn a_silent_connection_does_not_hold_the_others() {
        let name = test_name("silent");
        let rx = main_window(&name);
        let _silent = connect(&name).unwrap();
        let start = Instant::now();
        assert!(matches!(join(&name, &[PathBuf::from("a.pdf")]), Role::HandedOver));
        assert!(start.elapsed() < Duration::from_secs(2));
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap(), vec![PathBuf::from("a.pdf")]);
    }

    #[test]
    fn someone_else_on_the_pipe_does_not_swallow_the_paths() {
        let name = test_name("someone-else");
        let mut theirs = place(&name, true).unwrap();
        std::thread::spawn(move || {
            unsafe { ConnectNamedPipe(theirs.as_raw_handle(), std::ptr::null_mut()) };
            let _ = theirs.write_all(b"HTTP/1.1 400\n");
            std::thread::sleep(LOOK * 2);
        });
        assert!(matches!(join(&name, &[PathBuf::from("a.pdf")]), Role::Alone));
    }

    #[test]
    fn a_window_that_closes_is_replaced() {
        let name = test_name("closing");
        // it reads the paths, then goes away without a word
        let theirs = place(&name, true).unwrap();
        std::thread::spawn(move || {
            unsafe { ConnectNamedPipe(theirs.as_raw_handle(), std::ptr::null_mut()) };
            let mut line = String::new();
            let _ = BufReader::new(&theirs).read_line(&mut line);
        });
        assert!(matches!(join(&name, &[PathBuf::from("a.pdf")]), Role::Main(_)));
    }

    #[test]
    fn a_window_that_refuses_does_not_get_the_paths() {
        let name = test_name("refuses");
        let Role::Main(listener) = join(&name, &[]) else { panic!("the pipe is free") };
        serve(listener, |_| false);
        assert!(matches!(join(&name, &[PathBuf::from("a.pdf")]), Role::Alone));
    }
}
