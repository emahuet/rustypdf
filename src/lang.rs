//! The language of the interface: French when Windows is in French, English otherwise.
//! Both texts are written where they are used, so neither can be forgotten.

use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;

/// English until `init` is called, so tests do not depend on the machine.
static FRENCH: AtomicBool = AtomicBool::new(false);

/// `asked` is the `--lang` option; otherwise the display language of Windows.
pub fn init(asked: Option<&str>) {
    let french = asked.and_then(parse).unwrap_or_else(|| is_french(unsafe { GetUserDefaultUILanguage() }));
    FRENCH.store(french, Ordering::Relaxed);
}

pub fn french() -> bool {
    FRENCH.load(Ordering::Relaxed)
}

pub fn tr(en: &'static str, fr: &'static str) -> &'static str {
    if french() { fr } else { en }
}

/// `tr` for a text with values in it: the English format, the French one, then the values.
macro_rules! trf {
    ($en:literal, $fr:literal $(, $arg:expr)* $(,)?) => {
        if $crate::lang::french() { format!($fr $(, $arg)*) } else { format!($en $(, $arg)*) }
    };
}
pub(crate) use trf;

fn parse(code: &str) -> Option<bool> {
    match code {
        "fr" => Some(true),
        "en" => Some(false),
        _ => None,
    }
}

/// The low ten bits of a Windows language id are the language, the others the country.
fn is_french(langid: u16) -> bool {
    langid & 0x3ff == 0x0c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn french_of_any_country() {
        assert!(is_french(0x040c), "France");
        assert!(is_french(0x0c0c), "Canada");
        assert!(!is_french(0x0409), "English, United States");
        assert!(!is_french(0x0407), "German");
    }

    #[test]
    fn only_two_languages_can_be_asked() {
        assert_eq!(parse("fr"), Some(true));
        assert_eq!(parse("en"), Some(false));
        assert_eq!(parse("de"), None);
    }

    #[test]
    fn english_by_default() {
        assert_eq!(tr("Open", "Ouvrir"), "Open");
        assert_eq!(trf!("Page {} of {}", "Page {} sur {}", 2, 9), "Page 2 of 9");
    }
}
