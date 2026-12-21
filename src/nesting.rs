//! Some PDFs have a long outline all on one level. When its titles say how they nest ("2.1.3
//! Valeur", "CRITÈRE 2 : …"), the levels are put back. Otherwise it is left as it is: an outline
//! that already has levels is never touched. Pure data, tested on its own.

use std::collections::{HashMap, HashSet};

use crate::links::Target;
use crate::outline::Entry;

/// Shorter outlines read well enough on one level.
const MIN_ENTRIES: usize = 6;
/// A title seen this many times is a heading that comes back in every part.
const RECURRING: usize = 3;

/// Words that open a part when a number follows, the widest first. The words of a line are the same rank.
const PARTS: [&[&str]; 4] = [
    &["livre", "tome", "book", "volume"],
    &["partie", "titre", "part"],
    &["chapitre", "chapter", "module", "critère", "critere", "criterion", "lot", "unité", "unit"],
    &["section", "article", "leçon", "lesson", "séance", "étape", "step"],
];

/// Titles that stand on their own at the end of a document, whatever comes before.
const APART: [&str; 16] = [
    "annexe",
    "annexes",
    "appendix",
    "glossaire",
    "glossary",
    "lexique",
    "conclusion",
    "bibliographie",
    "bibliography",
    "index",
    "références",
    "references",
    "remerciements",
    "acknowledgements",
    "contents",
    "sommaire",
];

pub fn nest(e: Vec<Entry>) -> Vec<Entry> {
    if e.len() < MIN_ENTRIES || e.iter().any(|x| x.level > 0) {
        return e;
    }
    match by_number(&e) {
        Some(levels) => e.into_iter().zip(levels).map(|(x, level)| Entry { level, ..x }).collect(),
        None => by_part(e),
    }
}

/// How deep the number at the start of a title goes: 1 for "2. Procédure", 3 for "2.1.3 Valeur".
fn number_depth(title: &str) -> Option<usize> {
    let first = title.split_whitespace().next()?.trim_end_matches(['.', ')', ':', '-']);
    let mut depth = 0;
    for part in first.split('.') {
        // four digits are a year
        if part.is_empty() || part.len() > 3 || !part.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        depth += 1;
    }
    Some(depth)
}

/// The levels, when most titles are numbered and some under others.
fn by_number(e: &[Entry]) -> Option<Vec<usize>> {
    let depths: Vec<Option<usize>> = e.iter().map(|x| number_depth(&x.title)).collect();
    let numbered: Vec<usize> = depths.iter().flatten().copied().collect();
    let least = *numbered.iter().min()?;
    if numbered.len() * 10 < e.len() * 6 || numbered.iter().all(|&d| d == least) {
        return None;
    }
    let last = depths.iter().rposition(Option::is_some)?;
    let mut under = None;
    Some(
        depths
            .iter()
            .enumerate()
            .map(|(i, d)| match d {
                Some(d) => {
                    under = Some(d - least + 1);
                    d - least
                }
                // a title without a number belongs to the one before, except at both ends
                None if i > last || is_apart(&e[i].title) => 0,
                None => under.unwrap_or(0),
            })
            .collect(),
    )
}

fn first_word(title: &str) -> String {
    title.split(|c: char| !c.is_alphanumeric()).find(|w| !w.is_empty()).unwrap_or("").to_lowercase()
}

fn is_apart(title: &str) -> bool {
    APART.contains(&first_word(title).as_str())
}

/// "7", "VII" or "A" as a number.
fn ordinal(s: &str) -> Option<u32> {
    if let Ok(n) = s.parse() {
        return Some(n);
    }
    let mut total = 0;
    let mut before = 0;
    for c in s.chars().rev() {
        let v = match c {
            'I' => 1,
            'V' => 5,
            'X' => 10,
            'L' => 50,
            'C' => 100,
            _ if s.chars().count() == 1 && c.is_ascii_uppercase() => return Some(c as u32),
            _ => return None,
        };
        total = if v < before { total - v } else { total + v };
        before = before.max(v);
    }
    (total > 0).then_some(total as u32)
}

/// A title that opens a part.
#[derive(PartialEq)]
struct Part {
    rank: usize,
    number: u32,
    /// The words after the number.
    name: String,
}

fn part(title: &str) -> Option<Part> {
    let mut words = title.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty());
    let word = words.next()?.to_lowercase();
    let rank = PARTS.iter().position(|r| r.contains(&word.as_str()))?;
    let number = ordinal(words.next()?)?;
    Some(Part { rank, number, name: words.collect::<Vec<_>>().join(" ").to_lowercase() })
}

fn is_caps(title: &str) -> bool {
    title.chars().filter(|c| c.is_alphabetic()).count() >= 3 && !title.chars().any(char::is_lowercase)
}

fn page(e: &Entry) -> Option<usize> {
    match e.target {
        Some(Target::Page { page, .. }) => Some(page),
        _ => None,
    }
}

/// Parts ("CRITÈRE 2 : …"), the headings that come back in each, and what is under these.
fn by_part(e: Vec<Entry>) -> Vec<Entry> {
    let parts: Vec<Option<Part>> = e.iter().map(|x| part(&x.title)).collect();
    let mut ranks: Vec<usize> = parts.iter().flatten().map(|p| p.rank).collect();
    let count = ranks.len();
    ranks.sort_unstable();
    ranks.dedup();
    // one kind of part and nothing else: one level is right
    if count < 2 || (ranks.len() == 1 && count == e.len()) {
        return e;
    }
    let mut seen: HashMap<String, usize> = HashMap::new();
    for (x, _) in e.iter().zip(&parts).filter(|(_, p)| p.is_none()) {
        *seen.entry(x.title.to_lowercase()).or_default() += 1;
    }
    let recurring: HashSet<String> = seen.into_iter().filter(|(_, n)| *n >= RECURRING).map(|(t, _)| t).collect();

    let mut out: Vec<Entry> = Vec::with_capacity(e.len() + 16);
    // the level under the part being filled, and whether one of its headings has come
    let mut under = None;
    let mut heading = false;
    // the last part opened: the same one can go on over several pages
    let mut open: Option<&Part> = None;
    for (i, x) in e.iter().enumerate() {
        let level = if let Some(p) = &parts[i] {
            let level = ranks.iter().position(|r| *r == p.rank).unwrap_or(0);
            let goes_on = open == Some(p) || parts[i + 1..].iter().flatten().next() == Some(p);
            if goes_on && open != Some(p) {
                out.push(Entry { level, ..x.clone() });
            }
            open = Some(p);
            heading = false;
            under = Some(level + if goes_on { 2 } else { 1 });
            if goes_on {
                // the same part again on another page: one entry for the part, its pages under it
                let title = page(x).map_or_else(|| x.title.clone(), |n| format!("Page {}", n + 1));
                out.push(Entry { title, level: level + 1, target: x.target.clone() });
                continue;
            }
            level
        } else if is_apart(&x.title) {
            under = None;
            0
        } else {
            match under {
                None => 0,
                Some(u) if recurring.is_empty() => u,
                Some(u) => {
                    let main = is_caps(&x.title) || recurring.contains(&x.title.to_lowercase());
                    heading |= main;
                    if main || !heading { u } else { u + 1 }
                }
            }
        };
        out.push(Entry { level, ..x.clone() });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One title per line, on pages 1, 2, 3…
    fn flat(titles: &[&str]) -> Vec<Entry> {
        titles.iter().enumerate().map(|(i, t)| Entry { title: t.to_string(), level: 0, target: Some(Target::Page { page: i, top: None }) }).collect()
    }

    fn tree(titles: &[&str]) -> Vec<(usize, String)> {
        nest(flat(titles)).into_iter().map(|e| (e.level, e.title)).collect()
    }

    fn levels(titles: &[&str]) -> Vec<usize> {
        tree(titles).into_iter().map(|(l, _)| l).collect()
    }

    #[test]
    fn numbered_titles() {
        let t = ["Avant-propos", "1. Acheteur", "1.1. Acheteur", "2. Procédure", "2.1. Procédure", "2.1.1. Objet", "Un détail", "2.1.2. Lieu", "Annexe"];
        assert_eq!(levels(&t), [0, 0, 1, 0, 1, 2, 3, 2, 0]);
        // numbered all on one level, or hardly numbered: left alone
        assert_eq!(levels(&["1. A", "2. B", "3. C", "4. D", "5. E", "6. F"]), [0; 6]);
        assert_eq!(levels(&["Bilan", "Compte", "2025.1 Actif", "Passif", "1.1 Note", "Fin", "Solde"]), [0; 7]);
    }

    #[test]
    fn parts_and_what_they_hold() {
        let t = ["Préambule", "Partie I", "Chapitre 1 : Débuts", "Contexte", "Chapitre 2", "Partie II", "Chapitre 3", "Suite", "Glossaire"];
        assert_eq!(levels(&t), [0, 0, 1, 2, 1, 0, 1, 2, 0]);
    }

    #[test]
    fn headings_that_come_back_in_every_part() {
        let t = [
            "CRITÈRE 1 : public",
            "NON-CONFORMITÉ",
            "PREUVES",
            "Tous supports",
            "Sous-traitance",
            "CRITÈRE 2 : objectifs",
            "NON-CONFORMITÉ",
            "Sous-traitance",
            "CRITÈRE 3 : moyens",
            "NON-CONFORMITÉ",
            "Sous-traitance",
            "GLOSSAIRE",
        ];
        assert_eq!(levels(&t), [0, 1, 1, 2, 1, 0, 1, 1, 0, 1, 1, 0]);
    }

    #[test]
    fn a_part_repeated_on_every_page_is_one_part() {
        let t = ["CRITÈRE I : public", "PREUVES", "CRITÈRE 1 : public", "PREUVES", "CRITÈRE 2 : objectifs", "PREUVES"];
        let want = [(0, "CRITÈRE I : public"), (1, "Page 1"), (2, "PREUVES"), (1, "Page 3"), (2, "PREUVES"), (0, "CRITÈRE 2 : objectifs"), (1, "PREUVES")];
        assert_eq!(tree(&t), want.map(|(l, s)| (l, s.to_string())));
    }

    #[test]
    fn nothing_to_go_by() {
        // slides, letters, or lines taken for chapters
        assert_eq!(levels(&["Diapositive 1", "Diapositive 2", "Diapositive 3", "Diapositive 4", "Diapositive 5", "Diapositive 6"]), [0; 6]);
        assert_eq!(levels(&["Article 1", "Article 2", "Article 3", "Article 4", "Article 5", "Article 6"]), [0; 6]);
        assert_eq!(levels(&["A - Acheteur", "B - Objet", "C - Objet", "D - Titulaire", "E - Sous-traitant", "F - Nature"]), [0; 6]);
        assert_eq!(levels(&["Nom du client", "MAISON BLANCHE", "12345 VILLE", "Total", "Nom du client", "MAISON BLANCHE"]), [0; 6]);
        // levels of its own: respected
        let mut e = flat(&["1. A", "1.1 B", "1.2 C", "2. D", "2.1 E", "2.2 F"]);
        e[3].level = 1;
        assert_eq!(nest(e.clone()), e);
    }

    #[test]
    fn roman_numbers() {
        assert_eq!(["I", "IV", "IX", "XIV", "7"].map(ordinal), [Some(1), Some(4), Some(9), Some(14), Some(7)]);
        assert_eq!(ordinal("Mix"), None);
    }
}
