//! Text selection: where the pointer falls in a page's text, which characters a selection
//! covers, the boxes to paint and the text to copy. Pure data, no Pdfium, tested on its own.

/// The characters of one page, in Pdfium's order (the reading order of most PDFs), each with
/// its box as [left, top, right, bottom] fractions of the page, from its top-left corner.
/// Line breaks and spaces added by Pdfium have no box.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageText {
    pub chars: Vec<char>,
    pub rects: Vec<Option<[f32; 4]>>,
    /// Font size of each character, in points.
    pub sizes: Vec<f32>,
    pub bold: Vec<bool>,
}

/// One line of text: its characters (without the line break), its box, the usual font size
/// of its letters, and whether it is (nearly) all bold.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub range: std::ops::Range<usize>,
    pub rect: [f32; 4],
    pub size: f32,
    pub bold: bool,
}

/// The lines of a page, cut where Pdfium put a line break.
pub fn lines(t: &PageText) -> Vec<Line> {
    let mut out = Vec::new();
    let mut start = 0;
    for i in 0..=t.chars.len() {
        if i == t.chars.len() || matches!(t.chars[i], '\n' | '\r') {
            out.extend(make_line(t, start..i));
            start = i + 1;
        }
    }
    out
}

fn make_line(t: &PageText, range: std::ops::Range<usize>) -> Option<Line> {
    let mut rect: Option<[f32; 4]> = None;
    let mut sizes = Vec::new();
    let mut bold = 0;
    for i in range.clone() {
        if let Some(r) = t.rects.get(i).copied().flatten() {
            rect = Some(match rect {
                None => r,
                Some(a) => [a[0].min(r[0]), a[1].min(r[1]), a[2].max(r[2]), a[3].max(r[3])],
            });
        }
        if !t.chars[i].is_whitespace() {
            sizes.push(t.sizes.get(i).copied().unwrap_or(0.0));
            bold += usize::from(t.bold.get(i).copied().unwrap_or(false));
        }
    }
    if sizes.is_empty() {
        return None;
    }
    sizes.sort_by(f32::total_cmp);
    Some(Line { range, rect: rect?, size: sizes[sizes.len() / 2], bold: bold * 10 >= sizes.len() * 8 })
}

/// A bullet at the start of a line ("• ", " ", "- "...), or a number ("1. ", "2) ").
/// Returns the number of characters it takes, spaces included, and whether it is a number.
pub fn bullet(s: &str) -> Option<(usize, bool)> {
    let s2 = s.trim_start();
    let lead = s.chars().count() - s2.chars().count();
    let mut it = s2.chars();
    let first = it.next()?;
    let after_space = |n: usize| {
        let rest: String = s2.chars().skip(n).collect();
        let t = rest.trim_start();
        (t.len() < rest.len() && !t.is_empty()).then(|| lead + n + rest.chars().count() - t.chars().count())
    };
    if "•◦▪▫■□●○–-·*➢►✓\u{f0b7}\u{f0a7}\u{f0d8}".contains(first) {
        return after_space(1).map(|n| (n, false));
    }
    let digits = s2.chars().take_while(char::is_ascii_digit).count();
    if (1..=3).contains(&digits) && matches!(s2.chars().nth(digits), Some('.' | ')')) {
        return after_space(digits + 1).map(|n| (n, true));
    }
    None
}

/// The lines grouped in paragraphs (ranges of line numbers): a new one after a wider gap,
/// a change of size or weight, a jump to another column, or at a bullet.
pub fn paragraphs(t: &PageText, ls: &[Line]) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    for k in 1..=ls.len() {
        let cut = k == ls.len() || {
            let (a, b) = (&ls[k - 1], &ls[k]);
            let h = (a.rect[3] - a.rect[1]).max(1e-4);
            let gap = b.rect[1] - a.rect[3];
            let text: String = t.chars[b.range.clone()].iter().collect();
            gap > 0.6 * h
                || gap < -1.5 * h
                || (a.size - b.size).abs() > 0.15 * a.size.max(b.size)
                // bold to normal: a new block only when the bold line is a short one (a title)
                || (a.bold != b.bold && {
                    let (wa, wb) = (a.rect[2] - a.rect[0], b.rect[2] - b.rect[0]);
                    if a.bold { wa < 0.7 * wb } else { wb < 0.7 * wa }
                })
                || bullet(&text).is_some()
        };
        if cut {
            out.push(start..k);
            start = k;
        }
    }
    out
}

/// The paragraph around character `index` (a triple click), as a range of characters.
pub fn paragraph_at(t: &PageText, index: usize) -> Option<std::ops::Range<usize>> {
    let ls = lines(t);
    let k = ls.iter().position(|l| index <= l.range.end).unwrap_or(ls.len().checked_sub(1)?);
    let p = paragraphs(t, &ls).into_iter().find(|p| p.contains(&k))?;
    Some(ls[p.start].range.start..ls[p.end - 1].range.end)
}

/// A caret: before character `index` of `page` (`index` may be the page length).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
    pub page: usize,
    pub index: usize,
}

/// `anchor` is where the drag started, `head` where the pointer is now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Selection {
    pub anchor: Pos,
    pub head: Pos,
}

impl Selection {
    pub fn at(p: Pos) -> Self {
        Self { anchor: p, head: p }
    }

    pub fn ordered(&self) -> (Pos, Pos) {
        if self.anchor <= self.head { (self.anchor, self.head) } else { (self.head, self.anchor) }
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    /// The pages it spans.
    pub fn pages(&self) -> std::ops::RangeInclusive<usize> {
        let (a, b) = self.ordered();
        a.page..=b.page
    }

    /// The characters it covers on `page`, a page of `len` characters.
    pub fn range_on(&self, page: usize, len: usize) -> std::ops::Range<usize> {
        let (a, b) = self.ordered();
        if page < a.page || page > b.page {
            return 0..0;
        }
        let start = if page == a.page { a.index.min(len) } else { 0 };
        let end = if page == b.page { b.index.min(len) } else { len };
        start..end.max(start)
    }
}

/// The caret nearest to point `pt` (fractions of the page). On a character, the caret goes
/// before or after it depending on which half is hit; elsewhere, on the line at that height,
/// or else at the nearest character.
pub fn caret(text: &PageText, pt: [f32; 2]) -> Option<usize> {
    let i = nearest(text, pt)?;
    let r = text.rects[i]?;
    Some(if pt[0] > (r[0] + r[2]) / 2.0 { i + 1 } else { i })
}

/// The character nearest to `pt`: on the line at that height if there is one.
pub fn nearest(text: &PageText, pt: [f32; 2]) -> Option<usize> {
    let [x, y] = pt;
    let mut best: Option<(f32, usize)> = None;
    for (i, r) in text.rects.iter().enumerate() {
        let Some(r) = r else { continue };
        let on_line = y >= r[1] && y <= r[3];
        let dx = if x < r[0] {
            r[0] - x
        } else if x > r[2] {
            x - r[2]
        } else {
            0.0
        };
        let dy = if on_line { 0.0 } else { (r[1] - y).abs().min((y - r[3]).abs()) };
        // a character on the same line always beats one above or below
        let d = dx + dy * 100.0;
        if best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, i));
        }
    }
    best.map(|(_, i)| i)
}

/// True when `pt` is on a character (to show the text cursor).
pub fn over_text(text: &PageText, pt: [f32; 2]) -> bool {
    text.rects.iter().flatten().any(|r| pt[0] >= r[0] && pt[0] <= r[2] && pt[1] >= r[1] && pt[1] <= r[3])
}

/// The word around character `index` (a double click), as a range of characters.
pub fn word(text: &PageText, index: usize) -> std::ops::Range<usize> {
    let n = text.chars.len();
    if index >= n {
        return n..n;
    }
    let in_word = |c: char| c.is_alphanumeric() || c == '_' || c == '\'' || c == '’' || c == '-';
    if !in_word(text.chars[index]) {
        return index..index + 1;
    }
    let mut start = index;
    while start > 0 && in_word(text.chars[start - 1]) {
        start -= 1;
    }
    let mut end = index + 1;
    while end < n && in_word(text.chars[end]) {
        end += 1;
    }
    start..end
}

/// The boxes to paint for characters `range`: one per line, joining the characters' boxes.
pub fn line_boxes(text: &PageText, range: std::ops::Range<usize>) -> Vec<[f32; 4]> {
    let mut out: Vec<[f32; 4]> = Vec::new();
    for r in text.rects[range.start.min(text.rects.len())..range.end.min(text.rects.len())].iter().flatten() {
        let mid = (r[1] + r[3]) / 2.0;
        match out.last_mut() {
            // same line: the middle of this box is inside the line so far, and it goes right
            Some(l) if mid >= l[1] && mid <= l[3] && r[0] >= l[0] - 0.002 => {
                l[0] = l[0].min(r[0]);
                l[1] = l[1].min(r[1]);
                l[2] = l[2].max(r[2]);
                l[3] = l[3].max(r[3]);
            }
            _ => out.push(*r),
        }
    }
    out
}

/// The selected text: pages joined by a line break, Pdfium's \r\n made \n.
/// `texts(page)` gives a page's text; a page not read yet counts as empty.
pub fn text<'a>(sel: &Selection, texts: impl Fn(usize) -> Option<&'a PageText>) -> String {
    let mut out = String::new();
    for page in sel.pages() {
        let Some(t) = texts(page) else { continue };
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        for &c in &t.chars[sel.range_on(page, t.chars.len())] {
            match c {
                '\r' => {}
                // Pdfium's mark for a word cut at the end of a line
                '\u{2}' => out.push('-'),
                c if c.is_control() && c != '\n' && c != '\t' => {}
                c => out.push(c),
            }
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// "ab cd" on one line, then a generated line break, then "ef" below.
    fn sample() -> PageText {
        let line1 = 0.10..0.12;
        let line2 = 0.20..0.22;
        let b = |x: f32, l: &std::ops::Range<f32>| Some([x, l.start, x + 0.02, l.end]);
        PageText {
            chars: "ab cd\r\nef".chars().collect(),
            rects: vec![b(0.10, &line1), b(0.12, &line1), b(0.14, &line1), b(0.16, &line1), b(0.18, &line1), None, None, b(0.10, &line2), b(0.12, &line2)],
            sizes: vec![12.0; 9],
            bold: vec![false; 9],
        }
    }

    /// A page from lines (x, top, size, bold, text), one char box every 0.01, line breaks between.
    pub fn page(spec: &[(f32, f32, f32, bool, &str)]) -> PageText {
        let mut t = PageText::default();
        for (k, &(x, top, size, bold, text)) in spec.iter().enumerate() {
            if k > 0 {
                for c in ['\r', '\n'] {
                    t.chars.push(c);
                    t.rects.push(None);
                    t.sizes.push(size);
                    t.bold.push(false);
                }
            }
            let h = size / 842.0;
            for (i, c) in text.chars().enumerate() {
                let l = x + i as f32 * 0.01;
                t.chars.push(c);
                t.rects.push((c != ' ').then_some([l, top, l + 0.009, top + h]));
                t.sizes.push(size);
                t.bold.push(bold);
            }
        }
        t
    }

    fn doc() -> PageText {
        // title, a paragraph on two lines, a gap, a bullet list, a bold heading line
        page(&[
            (0.1, 0.05, 24.0, true, "Le titre"),
            (0.1, 0.10, 11.0, false, "Une phrase qui conti\u{2}"),
            (0.1, 0.115, 11.0, false, "nue ici."),
            (0.1, 0.16, 11.0, false, "• premier point"),
            (0.1, 0.175, 11.0, false, "• second point"),
            (0.1, 0.19, 11.0, false, "sur deux lignes"),
            (0.1, 0.23, 11.0, true, "Sous-partie"),
            (0.1, 0.26, 11.0, false, "Fin."),
        ])
    }

    #[test]
    fn lines_and_paragraphs() {
        let t = doc();
        let ls = lines(&t);
        assert_eq!(ls.len(), 8);
        assert!(ls[0].bold && ls[0].size == 24.0);
        let ps = paragraphs(&t, &ls);
        assert_eq!(ps, vec![0..1, 1..3, 3..4, 4..6, 6..7, 7..8]);
    }

    #[test]
    fn a_triple_click_takes_the_paragraph() {
        let t = doc();
        let ls = lines(&t);
        // a char of "nue ici." gives the two lines of the paragraph
        let r = paragraph_at(&t, ls[2].range.start + 2).unwrap();
        assert_eq!(r, ls[1].range.start..ls[2].range.end);
    }

    #[test]
    fn bullets() {
        assert_eq!(bullet("• point"), Some((2, false)));
        assert_eq!(bullet("\u{f0b7}  point"), Some((3, false)));
        assert_eq!(bullet("12. point"), Some((4, true)));
        assert_eq!(bullet("2026 était"), None);
        assert_eq!(bullet("-5 degrés"), None);
    }

    #[test]
    fn the_caret_goes_by_the_half_hit() {
        let t = sample();
        // left half of "b", right half of "b"
        assert_eq!(caret(&t, [0.125, 0.11]), Some(1));
        assert_eq!(caret(&t, [0.135, 0.11]), Some(2));
        // far right of line 1: after "d", not on line 2
        assert_eq!(caret(&t, [0.9, 0.11]), Some(5));
        // under the last line: the nearest character, "f"
        assert_eq!(caret(&t, [0.135, 0.9]), Some(9));
        assert_eq!(caret(&PageText::default(), [0.5, 0.5]), None);
    }

    #[test]
    fn over_text_only_on_a_character() {
        let t = sample();
        assert!(over_text(&t, [0.11, 0.11]));
        assert!(!over_text(&t, [0.5, 0.5]));
    }

    #[test]
    fn a_double_click_takes_the_word() {
        let t = sample();
        assert_eq!(word(&t, 3), 3..5);
        assert_eq!(word(&t, 0), 0..2);
        // on the space: just the space
        assert_eq!(word(&t, 2), 2..3);
        assert_eq!(word(&t, 99), 9..9);
    }

    #[test]
    fn one_box_per_line() {
        let t = sample();
        let boxes = line_boxes(&t, 1..9);
        assert_eq!(boxes.len(), 2);
        assert!((boxes[0][0] - 0.12).abs() < 1e-6 && (boxes[0][2] - 0.20).abs() < 1e-6);
        assert!((boxes[1][0] - 0.10).abs() < 1e-6 && (boxes[1][2] - 0.14).abs() < 1e-6);
    }

    #[test]
    fn a_selection_backwards_is_the_same() {
        let a = Selection { anchor: Pos { page: 2, index: 4 }, head: Pos { page: 0, index: 1 } };
        assert_eq!(a.ordered().0, Pos { page: 0, index: 1 });
        assert_eq!(a.range_on(0, 10), 1..10);
        assert_eq!(a.range_on(1, 7), 0..7);
        assert_eq!(a.range_on(2, 10), 0..4);
        assert_eq!(a.range_on(3, 10), 0..0);
        // "all" ends past the page length
        let all = Selection { anchor: Pos { page: 0, index: 0 }, head: Pos { page: 0, index: usize::MAX } };
        assert_eq!(all.range_on(0, 9), 0..9);
    }

    #[test]
    fn copied_text_across_lines_and_pages() {
        let t = sample();
        let mut other = sample();
        other.chars[0] = 'X';
        other.chars[1] = '\u{2}';
        let sel = Selection { anchor: Pos { page: 0, index: 3 }, head: Pos { page: 1, index: 2 } };
        let got = text(&sel, |p| Some(if p == 0 { &t } else { &other }));
        assert_eq!(got, "cd\nef\nX-");
        // a page not read yet is skipped
        assert_eq!(text(&sel, |p| (p == 0).then_some(&t)), "cd\nef");
    }
}
