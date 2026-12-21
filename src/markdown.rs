//! The selected text as Markdown: headings from the font size, bold, bullet lists, and the
//! lines of a paragraph joined again. Pure data, tested on its own.

use crate::select::{self, Line, PageText, Selection};

/// The usual font size of a page: the one most of its letters have.
fn body_size(t: &PageText) -> f32 {
    let mut counts: Vec<(i32, usize)> = Vec::new();
    for (c, s) in t.chars.iter().zip(&t.sizes) {
        if c.is_whitespace() {
            continue;
        }
        let k = (s * 2.0).round() as i32;
        match counts.iter_mut().find(|(v, _)| *v == k) {
            Some((_, n)) => *n += 1,
            None => counts.push((k, 1)),
        }
    }
    counts.iter().max_by_key(|(_, n)| *n).map_or(12.0, |(v, _)| *v as f32 / 2.0)
}

const SOFT: char = '\u{AD}';

/// The text of characters `range`, bold runs between ** unless `plain`.
fn inline(t: &PageText, range: std::ops::Range<usize>, plain: bool) -> String {
    let mut out = String::new();
    let mut in_bold = false;
    for i in range {
        let c = t.chars[i];
        let c = match c {
            '\u{2}' => SOFT,
            c if c.is_control() => continue,
            c => c,
        };
        let b = !plain && t.bold.get(i).copied().unwrap_or(false) && !c.is_whitespace();
        if b != in_bold && !c.is_whitespace() {
            if in_bold {
                // close before the spaces just written
                let trimmed = out.trim_end().len();
                let spaces = out.split_off(trimmed);
                out.push_str("**");
                out.push_str(&spaces);
            } else {
                out.push_str("**");
            }
            in_bold = b;
        }
        out.push(c);
    }
    if in_bold {
        let trimmed = out.trim_end().len();
        out.truncate(trimmed);
        out.push_str("**");
    }
    out
}

/// Adds a line to the text of a paragraph: glued after a cut word, else after a space.
fn join(acc: &mut String, line: &str) {
    let line = line.trim();
    if line.is_empty() {
        return;
    }
    if acc.ends_with(SOFT) {
        acc.pop();
    } else if !acc.is_empty() && !acc.ends_with('\n') {
        acc.push(' ');
    }
    acc.push_str(line);
}

fn heading_level(size: f32, body: f32) -> Option<usize> {
    let r = size / body.max(1.0);
    if r >= 1.6 {
        Some(1)
    } else if r >= 1.3 {
        Some(2)
    } else if r >= 1.12 {
        Some(3)
    } else {
        None
    }
}

/// One paragraph (lines `ls`, each cut to the selection) as a Markdown block.
fn block(t: &PageText, ls: &[(Line, std::ops::Range<usize>)], body: f32) -> String {
    let first = &ls[0].0;
    let all_bold = ls.iter().all(|(l, _)| l.bold);
    let raw: String = t.chars[ls[0].1.clone()].iter().collect();
    // a list: each bullet starts an item, the lines after it go on with it
    if select::bullet(&raw).is_some() {
        let mut items: Vec<String> = Vec::new();
        for (_, r) in ls {
            let s = inline(t, r.clone(), all_bold);
            match select::bullet(&s) {
                Some((n, numbered)) => {
                    let rest: String = s.chars().skip(n).collect();
                    let mark = if numbered { s.split_whitespace().next().unwrap_or("1.").to_string() } else { "-".into() };
                    items.push(format!("{mark} {}", rest.trim()));
                }
                None => match items.last_mut() {
                    Some(it) => join(it, &s),
                    None => items.push(s.trim().to_string()),
                },
            }
        }
        return items.join("\n");
    }
    let mut text = String::new();
    let plain = heading_level(first.size, body).is_some() || all_bold;
    // a line that stops well before the right edge of its paragraph ends there (forms, addresses)
    let left = ls.iter().map(|(l, _)| l.rect[0]).fold(1.0, f32::min);
    let right = ls.iter().map(|(l, _)| l.rect[2]).fold(0.0, f32::max);
    let mut short = false;
    for (l, r) in ls {
        if short && !text.ends_with(SOFT) {
            text.push('\n');
        }
        join(&mut text, &inline(t, r.clone(), plain));
        short = l.rect[2] < right - 0.15 * (right - left);
    }
    // a bold run going on to the next line stays one run
    let text = text.replace(SOFT, "-").replace("** **", " ");
    if let Some(level) = heading_level(first.size, body) {
        return format!("{} {text}", "#".repeat(level));
    }
    // a short bold line on its own, not a sentence: a small heading
    if all_bold && ls.len() == 1 && text.chars().count() < 100 && !text.ends_with(['.', ':', ';', ',']) {
        return format!("### {text}");
    }
    if all_bold {
        return format!("**{text}**");
    }
    text
}

/// The selection as Markdown, paragraphs apart by a blank line.
pub fn markdown<'a>(sel: &Selection, texts: impl Fn(usize) -> Option<&'a PageText>) -> String {
    let mut out = String::new();
    let mut last_was_item = false;
    for page in sel.pages() {
        let Some(t) = texts(page) else { continue };
        let body = body_size(t);
        let r = sel.range_on(page, t.chars.len());
        let ls = select::lines(t);
        for p in select::paragraphs(t, &ls) {
            let cut: Vec<(Line, std::ops::Range<usize>)> = ls[p]
                .iter()
                .filter_map(|l| {
                    let s = l.range.start.max(r.start);
                    let e = l.range.end.min(r.end);
                    (s < e).then(|| (l.clone(), s..e))
                })
                .collect();
            if !cut.is_empty() {
                let b = block(t, &cut, body);
                if b.trim().is_empty() {
                    continue;
                }
                // the items of a list follow each other, the other blocks have a blank line
                let item = select::bullet(&b).is_some();
                if !out.is_empty() {
                    out.push_str(if item && last_was_item { "\n" } else { "\n\n" });
                }
                out.push_str(&b);
                last_was_item = item;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::select::Pos;

    fn page(spec: &[(f32, f32, f32, bool, &str)]) -> PageText {
        crate::select::tests::page(spec)
    }

    fn all(t: &PageText) -> String {
        let sel = Selection { anchor: Pos { page: 0, index: 0 }, head: Pos { page: 0, index: usize::MAX } };
        markdown(&sel, |_| Some(t))
    }

    #[test]
    fn a_page_in_markdown() {
        let t = page(&[
            (0.1, 0.05, 24.0, true, "Le titre"),
            (0.1, 0.10, 11.0, false, "Une phrase qui conti\u{2}"),
            (0.1, 0.115, 11.0, false, "nue ici."),
            (0.1, 0.16, 11.0, false, "• premier point"),
            (0.1, 0.175, 11.0, false, "• second point"),
            (0.1, 0.19, 11.0, false, "sur deux lignes"),
            (0.1, 0.23, 11.0, true, "Sous-partie"),
            (0.1, 0.26, 11.0, false, "Fin."),
        ]);
        assert_eq!(all(&t), "# Le titre\n\nUne phrase qui continue ici.\n\n- premier point\n- second point sur deux lignes\n\n### Sous-partie\n\nFin.");
    }

    #[test]
    fn bold_words_inside_a_line() {
        let mut t = page(&[(0.1, 0.1, 11.0, false, "un mot gras ici")]);
        t.bold[3..6].fill(true);
        assert_eq!(all(&t), "un **mot** gras ici");
    }

    #[test]
    fn short_lines_keep_their_break() {
        // a label and a value, then a long line: the short ones are not glued
        let t = page(&[
            (0.1, 0.1, 11.0, false, "Nom : Eric"),
            (0.1, 0.115, 11.0, false, "Ville : Toulouse, une ligne bien plus longue"),
            (0.1, 0.13, 11.0, false, "qui continue."),
        ]);
        assert_eq!(all(&t), "Nom : Eric\nVille : Toulouse, une ligne bien plus longue qui continue.");
    }

    #[test]
    fn a_bold_start_does_not_cut_the_paragraph() {
        let mut t = page(&[(0.1, 0.1, 11.0, true, "Tout en gras sur la ligne"), (0.1, 0.115, 11.0, false, "puis normal sur la suite.")]);
        t.bold[0] = true;
        assert_eq!(all(&t), "**Tout en gras sur la ligne** puis normal sur la suite.");
    }

    #[test]
    fn a_bold_run_over_two_lines_is_one_run() {
        let mut t = page(&[(0.1, 0.1, 11.0, false, "aa bb cc dd"), (0.1, 0.115, 11.0, false, "ee ff gg hh")]);
        for i in [6, 7, 8, 9, 10, 13, 14] {
            t.bold[i] = true;
        }
        assert_eq!(all(&t), "aa bb **cc dd ee** ff gg hh");
    }

    #[test]
    fn numbered_lists_keep_their_numbers() {
        let t = page(&[(0.1, 0.1, 11.0, false, "1. un"), (0.1, 0.115, 11.0, false, "2. deux")]);
        assert_eq!(all(&t), "1. un\n2. deux");
    }

    #[test]
    fn only_the_selected_part() {
        let t = page(&[(0.1, 0.1, 11.0, false, "abc def"), (0.1, 0.115, 11.0, false, "ghi")]);
        let sel = Selection { anchor: Pos { page: 0, index: 4 }, head: Pos { page: 0, index: 12 } };
        assert_eq!(markdown(&sel, |_| Some(&t)), "def ghi");
    }
}
