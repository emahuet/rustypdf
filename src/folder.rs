//! "Open the folder": the Explorer, with the PDF selected.

use std::ffi::OsString;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;

/// The Explorer of Windows by its whole path: not another explorer.exe found on the way.
fn explorer() -> Option<PathBuf> {
    let mut buf = [0_u16; 300];
    let n = unsafe { GetSystemWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    (n > 0 && n < buf.len()).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..n])).join("explorer.exe"))
}

/// What the Explorer is given: the file to select, or its folder when the file is gone.
fn arguments(path: &Path, exists: impl Fn(&Path) -> bool) -> Option<OsString> {
    let (flag, target) = if exists(path) { ("/select,", path) } else { ("", path.parent().filter(|p| exists(p))?) };
    let mut a = OsString::from(flag);
    // the Explorer reads its command line its own way: quotes around the path alone (a Windows
    // path has none inside)
    a.push("\"");
    a.push(target);
    a.push("\"");
    Some(a)
}

/// False when neither the file nor its folder is there any more.
pub fn show(path: &Path) -> bool {
    let Some(a) = arguments(path, Path::exists) else { return false };
    explorer().is_some_and(|e| Command::new(e).raw_arg(a).spawn().is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_explorer_selects_the_file() {
        let p = Path::new(r"C:\Mes docs\Devis, été & hiver.pdf");
        assert_eq!(arguments(p, |_| true), Some(r#"/select,"C:\Mes docs\Devis, été & hiver.pdf""#.into()));
        // moved or deleted since: its folder
        assert_eq!(arguments(p, |x| x == Path::new(r"C:\Mes docs")), Some(r#""C:\Mes docs""#.into()));
        assert_eq!(arguments(p, |_| false), None);
    }

    #[test]
    fn the_explorer_is_the_one_of_windows() {
        let e = explorer().unwrap();
        assert!(e.is_absolute() && e.is_file(), "{e:?}");
    }

    /// Opens a real Explorer window, so only with `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn shows_a_real_file() {
        let p = std::env::temp_dir().join("rustypdf dossier, été").join("a & b.pdf");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "x").unwrap();
        assert!(show(&p));
    }
}
