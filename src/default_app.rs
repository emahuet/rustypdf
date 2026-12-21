//! Making rustyPDF the PDF reader of Windows. An app may not pick itself as the default: it
//! registers itself (current user only), then opens its page in Settings, where one click on
//! "Set default" does it. Firefox keeps its own setting for the PDFs it opens.

use std::ptr::null;

use crate::lang::{tr, trf};
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegDeleteTreeW, RegGetValueW, RegSetKeyValueW};
use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify, ShellExecuteW};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

pub const PROGID: &str = "rustyPDF.pdf";
pub const APP: &str = "rustyPDF";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// The registry values that describe rustyPDF to Windows, as (key, value name, data), under
/// `base` (normally "Software"). An empty value name is the key's default value.
pub fn entries(base: &str, exe: &str) -> Vec<(String, String, String)> {
    let open = format!("\"{exe}\" \"%1\"");
    // -2: resource id 2 in assets/rustypdf.rc, the file icon
    let icon = format!("\"{exe}\",-2");
    let caps = format!("{base}\\{APP}\\Capabilities");
    let v = |k: String, n: &str, d: &str| (k, n.to_string(), d.to_string());
    vec![
        v(format!("{base}\\Classes\\{PROGID}"), "", tr("PDF document", "Document PDF")),
        v(format!("{base}\\Classes\\{PROGID}\\DefaultIcon"), "", &icon),
        v(format!("{base}\\Classes\\{PROGID}\\shell\\open\\command"), "", &open),
        v(format!("{base}\\Classes\\.pdf\\OpenWithProgids"), PROGID, ""),
        v(caps.clone(), "ApplicationName", APP),
        v(caps.clone(), "ApplicationDescription", tr("PDF reader with tabs", "Lecteur PDF à onglets")),
        v(caps.clone(), "ApplicationIcon", &icon),
        v(format!("{caps}\\FileAssociations"), ".pdf", PROGID),
        v(format!("{base}\\RegisteredApplications"), APP, &caps),
    ]
}

/// Writes the entries for the current user and tells Explorer. False when they were already
/// there: nothing is written.
pub fn register(base: &str, exe: &str) -> Result<bool, String> {
    let missing: Vec<_> = entries(base, exe).into_iter().filter(|(key, name, data)| read(key, name).as_ref() != Some(data)).collect();
    if missing.is_empty() {
        return Ok(false);
    }
    for (key, name, data) in missing {
        let (k, d) = (wide(&key), wide(&data));
        let n = (!name.is_empty()).then(|| wide(&name));
        let err = unsafe {
            RegSetKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ref().map_or(null(), |n| n.as_ptr()), REG_SZ, d.as_ptr().cast(), (d.len() * 2) as u32)
        };
        if err != 0 {
            return Err(trf!("Cannot write to the registry ({}, code {})", "Écriture refusée dans le registre ({}, code {})", key, err));
        }
    }
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, null(), null()) };
    Ok(true)
}

/// Takes back everything `register` wrote.
pub fn unregister(base: &str) {
    delete_tree(&format!("{base}\\Classes\\{PROGID}"));
    delete_tree(&format!("{base}\\{APP}"));
    for (key, name) in [(format!("{base}\\Classes\\.pdf\\OpenWithProgids"), PROGID), (format!("{base}\\RegisteredApplications"), APP)] {
        let (k, n) = (wide(&key), wide(name));
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr()) };
    }
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, null(), null()) };
}

/// A text value of the current user's registry.
pub fn read(key: &str, name: &str) -> Option<String> {
    let (k, n) = (wide(key), wide(name));
    let mut buf = vec![0u16; 512];
    let mut size = (buf.len() * 2) as u32;
    let err = unsafe { RegGetValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut size) };
    if err != 0 {
        return None;
    }
    let len = (size as usize / 2).saturating_sub(1);
    Some(String::from_utf16_lossy(&buf[..len.min(buf.len())]))
}

fn delete_tree(key: &str) {
    let k = wide(key);
    unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, k.as_ptr()) };
}

/// Whether a ProgId chosen by the user for .pdf is rustyPDF.
pub fn is_ours(progid: &str) -> bool {
    progid.eq_ignore_ascii_case(PROGID) || progid.eq_ignore_ascii_case("Applications\\rustypdf.exe")
}

/// The reader Windows uses for .pdf (recent Windows keep it under UserChoiceLatest).
pub fn is_default() -> bool {
    let exts = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts\\.pdf";
    let choice = read(&format!("{exts}\\UserChoiceLatest\\ProgId"), "ProgId").or_else(|| read(&format!("{exts}\\UserChoice"), "ProgId"));
    choice.is_some_and(|p| is_ours(&p))
}

/// Opens rustyPDF's page in Settings > Apps > Default apps.
pub fn open_settings() {
    let (op, uri) = (wide("open"), wide(&format!("ms-settings:defaultapps?registeredAppUser={APP}")));
    unsafe { ShellExecuteW(std::ptr::null_mut(), op.as_ptr(), uri.as_ptr(), null(), null(), SW_SHOWNORMAL) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_point_at_the_exe() {
        let e = entries("Software", r"C:\Apps\rustypdf.exe");
        let get = |k: &str, n: &str| e.iter().find(|(key, name, _)| key == k && name == n).map(|(_, _, d)| d.as_str());
        assert_eq!(get(r"Software\Classes\rustyPDF.pdf\shell\open\command", ""), Some(r#""C:\Apps\rustypdf.exe" "%1""#));
        assert_eq!(get(r"Software\rustyPDF\Capabilities\FileAssociations", ".pdf"), Some("rustyPDF.pdf"));
        assert_eq!(get(r"Software\RegisteredApplications", "rustyPDF"), Some(r"Software\rustyPDF\Capabilities"));
        assert_eq!(get(r"Software\Classes\.pdf\OpenWithProgids", "rustyPDF.pdf"), Some(""));
    }

    #[test]
    fn our_progids_are_recognised() {
        assert!(is_ours("rustyPDF.pdf"));
        assert!(is_ours("Applications\\rustypdf.exe"));
        assert!(!is_ours("FirefoxPDF-308046B0AF4A39CB"));
        assert!(!is_ours("SumatraPDF.pdf"));
    }

    /// Writes for real, under a throwaway key, then removes it.
    #[test]
    fn registry_round_trip() {
        let base = r"Software\rustyPDF-test";
        delete_tree(base);
        assert_eq!(register(base, r"C:\old\rustypdf.exe"), Ok(true));
        // moved: written again, once
        assert_eq!(register(base, r"C:\x\rustypdf.exe"), Ok(true));
        assert_eq!(register(base, r"C:\x\rustypdf.exe"), Ok(false));
        assert_eq!(read(&format!(r"{base}\rustyPDF\Capabilities"), "ApplicationName").as_deref(), Some("rustyPDF"));
        assert_eq!(read(&format!(r"{base}\Classes\rustyPDF.pdf\DefaultIcon"), "").as_deref(), Some(r#""C:\x\rustypdf.exe",-2"#));
        assert_eq!(read(&format!(r"{base}\RegisteredApplications"), "rustyPDF").as_deref(), Some(r"Software\rustyPDF-test\rustyPDF\Capabilities"));

        // another reader's entry for .pdf stays
        let progids = wide(&format!(r"{base}\Classes\.pdf\OpenWithProgids"));
        let empty = wide("");
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, progids.as_ptr(), wide("Other.pdf").as_ptr(), REG_SZ, empty.as_ptr().cast(), 2) };
        unregister(base);
        assert_eq!(read(&format!(r"{base}\rustyPDF\Capabilities"), "ApplicationName"), None);
        assert_eq!(read(&format!(r"{base}\Classes\rustyPDF.pdf\DefaultIcon"), ""), None);
        assert_eq!(read(&format!(r"{base}\RegisteredApplications"), "rustyPDF"), None);
        assert_eq!(read(&format!(r"{base}\Classes\.pdf\OpenWithProgids"), "rustyPDF.pdf"), None);
        assert_eq!(read(&format!(r"{base}\Classes\.pdf\OpenWithProgids"), "Other.pdf"), Some(String::new()));
        delete_tree(base);
    }
}
