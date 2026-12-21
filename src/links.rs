//! Links of a page: the PDF's own (to a page, or to a web address) and the web addresses
//! written as plain text. Where they are, what they lead to, and opening them.

use crate::lang::trf;
use crate::select::{self, PageText};

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// A page of the document; `top`: the point to show at the top, a fraction of the page.
    Page {
        page: usize,
        top: Option<f32>,
    },
    Url(String),
}

/// A clickable box, as [left, top, right, bottom] fractions of the page.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub rect: [f32; 4],
    pub target: Target,
}

impl Target {
    /// What the hover bubble says.
    pub fn label(&self) -> String {
        match self {
            Target::Page { page, .. } => trf!("Go to page {}", "Aller à la page {}", page + 1),
            Target::Url(u) => u.clone(),
        }
    }
}

/// Only web and mail addresses are opened: a PDF can hold any command line in a link.
pub fn is_safe_url(u: &str) -> bool {
    let l = u.trim().to_ascii_lowercase();
    ["http://", "https://", "mailto:"].iter().any(|p| l.starts_with(p)) && !l.contains(char::is_whitespace)
}

/// The web addresses written in the text (http://, https://, www.), one link per line box.
pub fn text_urls(t: &PageText) -> Vec<Link> {
    let mut out = Vec::new();
    let n = t.chars.len();
    let lower: Vec<char> = t.chars.iter().map(|c| c.to_ascii_lowercase()).collect();
    let starts = |i: usize, p: &str| p.chars().enumerate().all(|(k, c)| lower.get(i + k) == Some(&c));
    let mut i = 0;
    while i < n {
        let begins = (i == 0 || !t.chars[i - 1].is_alphanumeric()) && (starts(i, "http://") || starts(i, "https://") || starts(i, "www."));
        if !begins {
            i += 1;
            continue;
        }
        let mut end = i;
        while end < n && !t.chars[end].is_whitespace() && !t.chars[end].is_control() && !"<>\"«»".contains(t.chars[end]) {
            end += 1;
        }
        // the punctuation after an address is not part of it
        while end > i && ".,;:!?)]}'’".contains(t.chars[end - 1]) {
            end -= 1;
        }
        let text: String = t.chars[i..end].iter().collect();
        if text.len() > 4 && text.contains('.') {
            let url = if starts(i, "www.") { format!("https://{text}") } else { text };
            for rect in select::line_boxes(t, i..end) {
                out.push(Link { rect, target: Target::Url(url.clone()) });
            }
        }
        i = end.max(i + 1);
    }
    out
}

/// The PDF's links first; an address in the text under one of them is left out.
pub fn merge(mut annots: Vec<Link>, text: Vec<Link>) -> Vec<Link> {
    for l in text {
        let (cx, cy) = ((l.rect[0] + l.rect[2]) / 2.0, (l.rect[1] + l.rect[3]) / 2.0);
        if !annots.iter().any(|a| contains(a.rect, [cx, cy], 0.0)) {
            annots.push(l);
        }
    }
    annots
}

fn contains(r: [f32; 4], p: [f32; 2], pad: f32) -> bool {
    p[0] >= r[0] - pad && p[0] <= r[2] + pad && p[1] >= r[1] - pad && p[1] <= r[3] + pad
}

/// The link under point `p` (fractions of the page).
pub fn at(links: &[Link], p: [f32; 2]) -> Option<&Link> {
    links.iter().find(|l| contains(l.rect, p, 0.002))
}

/// Opens a web or mail address with the default browser or mail app.
pub fn open_url(url: &str) -> bool {
    if !is_safe_url(url) {
        return false;
    }
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (op, u) = (wide("open"), wide(url));
    let r = unsafe { ShellExecuteW(std::ptr::null_mut(), op.as_ptr(), u.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) };
    r as usize > 32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(text: &str) -> PageText {
        crate::select::tests::page(&[(0.1, 0.1, 11.0, false, text)])
    }

    fn urls(text: &str) -> Vec<String> {
        text_urls(&page(text))
            .into_iter()
            .map(|l| match l.target {
                Target::Url(u) => u,
                t => panic!("{t:?}"),
            })
            .collect()
    }

    #[test]
    fn addresses_in_the_text() {
        assert_eq!(urls("voir https://a.fr/x?y=1, merci"), vec!["https://a.fr/x?y=1"]);
        assert_eq!(urls("(www.example.org/doc)."), vec!["https://www.example.org/doc"]);
        assert_eq!(urls("rien ici, ni dans awww.truc"), Vec::<String>::new());
        assert_eq!(urls("http://x.fr et https://y.fr"), vec!["http://x.fr", "https://y.fr"]);
    }

    #[test]
    fn a_text_address_under_a_pdf_link_is_dropped() {
        let t = page("https://a.fr");
        let text = text_urls(&t);
        let annot = Link { rect: [0.0, 0.0, 1.0, 1.0], target: Target::Page { page: 3, top: None } };
        assert_eq!(merge(vec![annot.clone()], text.clone()), vec![annot]);
        assert_eq!(merge(vec![], text.clone()), text);
    }

    #[test]
    fn only_web_and_mail_addresses_open() {
        assert!(is_safe_url("https://a.fr"));
        assert!(is_safe_url("mailto:x@y.fr"));
        assert!(!is_safe_url("file:///C:/Windows/System32/cmd.exe"));
        assert!(!is_safe_url("javascript:alert(1)"));
        assert!(!is_safe_url("C:\\x.exe"));
        assert!(!is_safe_url("https://a.fr\" /c calc"));
    }

    #[test]
    fn hit_and_label() {
        let l = Link { rect: [0.1, 0.1, 0.2, 0.2], target: Target::Page { page: 0, top: None } };
        assert!(at(std::slice::from_ref(&l), [0.15, 0.15]).is_some());
        assert!(at(std::slice::from_ref(&l), [0.5, 0.5]).is_none());
        assert_eq!(l.target.label(), "Go to page 1");
    }
}
