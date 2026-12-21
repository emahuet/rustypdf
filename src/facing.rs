//! Which side the odd pages go on, when the PDF says so: the /PageLayout of its catalog. Pdfium
//! does not give it, so it is looked for in the file itself, compressed objects included. Few
//! PDFs have it; an encrypted one with compressed objects cannot be read this way.

use std::io::Read;
use std::path::Path;

use crate::layout::Spread;

/// More than any real object stream, against files made to blow up: for one of them, and for
/// all of them together.
const MAX_STREAM: u64 = 32 * 1024 * 1024;
const MAX_TOTAL: u64 = 128 * 1024 * 1024;
/// The whole file is held in memory for a moment: not a huge one.
const MAX_FILE: u64 = 512 * 1024 * 1024;
/// Between /ObjStm and its data there is only the end of a dictionary.
const MAX_DICT: usize = 4096;

/// What the PDF at `path` says (nothing when it is huge or cannot be read).
pub fn declared_in(path: &Path) -> Option<Spread> {
    let mut pdf = Vec::new();
    std::fs::File::open(path).ok()?.take(MAX_FILE + 1).read_to_end(&mut pdf).ok()?;
    if pdf.len() as u64 > MAX_FILE { None } else { declared(&pdf) }
}

/// The way the PDF pairs its pages, None when it does not say.
pub fn declared(pdf: &[u8]) -> Option<Spread> {
    declared_within(pdf, MAX_TOTAL)
}

/// The same, reading at most `room` bytes of compressed objects once inflated.
fn declared_within(pdf: &[u8], mut room: u64) -> Option<Spread> {
    // the last one in the file wins: a PDF is edited by adding to its end
    let plain = last_layout(pdf);
    let packed = find_all(pdf, b"/ObjStm")
        .filter_map(|at| {
            let content = object_stream(&pdf[at..], room.min(MAX_STREAM))?;
            room -= content.len() as u64;
            last_layout(&content).map(|(_, s)| (at, s))
        })
        .last();
    plain.into_iter().chain(packed).max_by_key(|(at, _)| *at).map(|(_, s)| s)
}

fn find_all<'a>(data: &'a [u8], what: &'a [u8]) -> impl Iterator<Item = usize> + 'a {
    data.windows(what.len()).enumerate().filter(move |(_, w)| *w == what).map(|(i, _)| i)
}

/// The last page layout with two pages side by side, and where it is.
fn last_layout(data: &[u8]) -> Option<(usize, Spread)> {
    const KEY: &[u8] = b"/PageLayout";
    find_all(data, KEY)
        .filter_map(|at| {
            let value = data[at + KEY.len()..].trim_ascii_start().strip_prefix(b"/")?;
            let end = value.iter().position(|c| !c.is_ascii_alphanumeric()).unwrap_or(value.len());
            match &value[..end] {
                b"TwoPageRight" | b"TwoColumnRight" => Some((at, Spread::Book)),
                b"TwoPageLeft" | b"TwoColumnLeft" => Some((at, Spread::Pairs)),
                _ => None,
            }
        })
        .last()
}

/// The content of the object stream whose dictionary is at the start of `data`, `room` bytes at most.
fn object_stream(data: &[u8], room: u64) -> Option<Vec<u8>> {
    if room == 0 {
        return None;
    }
    let at = find_all(&data[..data.len().min(MAX_DICT)], b"stream").next()? + b"stream".len();
    let body = &data[at..];
    let body = body.strip_prefix(b"\r\n").or_else(|| body.strip_prefix(b"\n"))?;
    let mut out = Vec::new();
    // what was read before an error is still worth a look
    let _ = flate2::read::ZlibDecoder::new(body).take(room).read_to_end(&mut out);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn a_layout_in_plain_sight() {
        assert_eq!(declared(b"<< /Type /Catalog /PageLayout /TwoPageRight >>"), Some(Spread::Book));
        assert_eq!(declared(b"<</Type/Catalog/PageLayout/TwoColumnLeft/Pages 2 0 R>>"), Some(Spread::Pairs));
        assert_eq!(declared(b"<</PageLayout/OneColumn>>"), None);
        assert_eq!(declared(b"/PageLayout"), None);
        // edited since: the last one counts
        assert_eq!(declared(b"/PageLayout/TwoPageRight ... /PageLayout/TwoPageLeft"), Some(Spread::Pairs));
    }

    #[test]
    fn a_layout_in_a_compressed_object() {
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(b"1 0 <</Type/Catalog/PageLayout/TwoPageLeft/Pages 2 0 R>>").unwrap();
        let mut pdf = b"5 0 obj <</Type/ObjStm/Filter/FlateDecode>>stream\r\n".to_vec();
        pdf.extend(z.finish().unwrap());
        pdf.extend(b"\nendstream endobj");
        assert_eq!(declared(&pdf), Some(Spread::Pairs));
        // not compressed data after all: nothing found, no panic
        assert_eq!(declared(b"<</Type/ObjStm>>stream\nnimporte quoi"), None);
    }

    fn packed(content: &[u8]) -> Vec<u8> {
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(content).unwrap();
        let mut obj = b"5 0 obj <</Type/ObjStm/Filter/FlateDecode>>stream\r\n".to_vec();
        obj.extend(z.finish().unwrap());
        obj.extend(b"\nendstream endobj\n");
        obj
    }

    #[test]
    fn many_streams_that_blow_up_stop_at_the_limit() {
        let mut pdf = packed(&vec![b' '; 1000]).repeat(10);
        pdf.extend(packed(b"/PageLayout/TwoPageLeft"));
        assert_eq!(declared_within(&pdf, 20_000), Some(Spread::Pairs));
        // the room is for all of them together: nothing left for the last one
        assert_eq!(declared_within(&pdf, 5_000), None);
    }

    #[test]
    fn dictionaries_without_data_are_looked_at_quickly() {
        // each one used to look for its data to the end of the file
        let pdf = b"/ObjStm ".repeat(500_000);
        let start = std::time::Instant::now();
        assert_eq!(declared(&pdf[..200_000]), None);
        assert!(start.elapsed().as_secs() < 20);
        assert!(object_stream(&[&b"/ObjStm "[..], &[b' '; MAX_DICT], b"stream\n"].concat(), 100).is_none());
    }

    #[test]
    fn a_pdf_that_says_nothing() {
        assert_eq!(declared(include_bytes!("../tests/fixtures/deux-pages.pdf")), None);
    }
}
