//! Printing through Windows: the system print dialog, then each page drawn by Pdfium at the
//! printer's resolution and sent as a picture. Landscape pages turn to fit portrait paper.

use std::path::Path;
use std::ptr::null;

use crate::lang::{tr, trf};
use pdfium_render::prelude::*;
use windows_sys::Win32::Foundation::{GlobalFree, HWND};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateDCW, DIB_RGB_COLORS, DeleteDC, GetDeviceCaps, HALFTONE, HDC, HORZRES, LOGPIXELSX, LOGPIXELSY, SRCCOPY,
    SetStretchBltMode, StretchDIBits, VERTRES,
};
use windows_sys::Win32::Storage::Xps::{AbortDoc, DOCINFOW, EndDoc, EndPage, StartDocW, StartPage};
use windows_sys::Win32::UI::Controls::Dialogs::{PD_NOSELECTION, PD_PAGENUMS, PD_RETURNDC, PD_USEDEVMODECOPIESANDCOLLATE, PRINTDLGW, PrintDlgW};

/// Longest side of a page picture sent to the printer (a 300 dpi A4 is 3508).
const MAX_SIDE: f32 = 4800.0;

/// A printer ready to receive a document, and the pages to print (0-based, inclusive).
pub struct Printer {
    hdc: usize,
    pub first: usize,
    pub last: usize,
    /// Where a "print to file" printer writes, so tests need no dialog.
    output: Option<Vec<u16>>,
}

impl Drop for Printer {
    fn drop(&mut self) {
        unsafe { DeleteDC(self.hdc as HDC) };
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Shows the Windows print dialog. `None` when the reader cancels.
pub fn ask(owner: isize, pages: usize) -> Option<Printer> {
    if pages == 0 {
        return None;
    }
    let max = pages.min(u16::MAX as usize) as u16;
    let mut pd: PRINTDLGW = unsafe { std::mem::zeroed() };
    pd.lStructSize = size_of::<PRINTDLGW>() as u32;
    pd.hwndOwner = owner as HWND;
    pd.Flags = PD_RETURNDC | PD_NOSELECTION | PD_USEDEVMODECOPIESANDCOLLATE;
    pd.nMinPage = 1;
    pd.nMaxPage = max;
    pd.nFromPage = 1;
    pd.nToPage = max;
    pd.nCopies = 1;
    let ok = unsafe { PrintDlgW(&mut pd) } != 0;
    unsafe {
        if !pd.hDevMode.is_null() {
            GlobalFree(pd.hDevMode);
        }
        if !pd.hDevNames.is_null() {
            GlobalFree(pd.hDevNames);
        }
    }
    if !ok || pd.hDC.is_null() {
        return None;
    }
    let (first, last) = if pd.Flags & PD_PAGENUMS != 0 { (pd.nFromPage.max(1) as usize - 1, pd.nToPage.max(1) as usize - 1) } else { (0, pages - 1) };
    Some(Printer { hdc: pd.hDC as usize, first: first.min(pages - 1), last: last.clamp(first, pages - 1), output: None })
}

/// A printer picked by name, without a dialog (used by `--print-to`).
pub fn named(name: &str, output: Option<&Path>, pages: usize) -> Result<Printer, String> {
    let (driver, device) = (wide("WINSPOOL"), wide(name));
    let hdc = unsafe { CreateDCW(driver.as_ptr(), device.as_ptr(), null(), null()) };
    if hdc.is_null() {
        return Err(trf!("Printer not found: {}", "Imprimante introuvable : {}", name));
    }
    let output = output.map(|p| wide(&p.to_string_lossy()));
    Ok(Printer { hdc: hdc as usize, first: 0, last: pages.saturating_sub(1), output })
}

/// Where a page lands on the paper, in printer pixels.
#[derive(Debug, PartialEq)]
pub struct Placement {
    pub rotate: bool,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// Picture pixels per PDF point.
    pub render_scale: f32,
}

/// Fits a page (`page_pt` in points) in the printable `area` (pixels at `dpi`): turned a
/// quarter if its orientation differs from the paper, centered, shrunk if too big, never enlarged.
pub fn fit(page_pt: [f32; 2], area: [i32; 2], dpi: [i32; 2]) -> Placement {
    let (aw, ah) = (area[0].max(1) as f32, area[1].max(1) as f32);
    let rotate = (page_pt[0] > page_pt[1] && ah > aw) || (page_pt[1] > page_pt[0] && aw > ah);
    let (pw, ph) = if rotate { (page_pt[1], page_pt[0]) } else { (page_pt[0], page_pt[1]) };
    let (pw, ph) = (pw.max(1.0), ph.max(1.0));
    // the page's real size, in printer pixels
    let (nw, nh) = (pw / 72.0 * dpi[0].max(1) as f32, ph / 72.0 * dpi[1].max(1) as f32);
    let k = (aw / nw).min(ah / nh).min(1.0);
    let (w, h) = (nw * k, nh * k);
    let render_scale = (w / pw).min(MAX_SIDE / pw.max(ph));
    Placement { rotate, x: ((aw - w) / 2.0).round() as i32, y: ((ah - h) / 2.0).round() as i32, w: w.round() as i32, h: h.round() as i32, render_scale }
}

/// A document on its way to the printer, one page at a time so that the engine can do other
/// things in between.
pub struct Run {
    printer: Printer,
    area: [i32; 2],
    dpi: [i32; 2],
    next: usize,
    /// Windows waits for the end of the document.
    open: bool,
}

impl Run {
    pub fn start(printer: Printer, title: &str) -> Result<Self, String> {
        let hdc = printer.hdc as HDC;
        let (area, dpi) = unsafe {
            (
                [GetDeviceCaps(hdc, HORZRES as i32), GetDeviceCaps(hdc, VERTRES as i32)],
                [GetDeviceCaps(hdc, LOGPIXELSX as i32), GetDeviceCaps(hdc, LOGPIXELSY as i32)],
            )
        };
        let name = wide(title);
        let info = DOCINFOW {
            cbSize: size_of::<DOCINFOW>() as i32,
            lpszDocName: name.as_ptr(),
            lpszOutput: printer.output.as_ref().map_or(null(), |o| o.as_ptr()),
            lpszDatatype: null(),
            fwType: 0,
        };
        if unsafe { StartDocW(hdc, &info) } <= 0 {
            return Err(tr("The printer refused the document.", "L'imprimante a refusé le document.").into());
        }
        Ok(Self { next: printer.first, printer, area, dpi, open: true })
    }

    /// Prints the next page of `doc`. Once over, how many went to the printer.
    pub fn step(&mut self, doc: &PdfDocument<'_>) -> Option<Result<usize, String>> {
        let hdc = self.printer.hdc as HDC;
        if self.next <= self.printer.last {
            if let Err(e) = print_page(doc, hdc, self.next, self.area, self.dpi) {
                return Some(Err(trf!("Printing stopped at page {}: {}", "Impression arrêtée à la page {} : {}", self.next + 1, e)));
            }
            self.next += 1;
        }
        if self.next <= self.printer.last {
            return None;
        }
        self.open = false;
        if unsafe { EndDoc(hdc) } <= 0 {
            return Some(Err(tr("The printer did not take the end of the document.", "L'imprimante n'a pas pris la fin du document.").into()));
        }
        Some(Ok(self.next - self.printer.first))
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        if self.open {
            unsafe { AbortDoc(self.printer.hdc as HDC) };
        }
    }
}

fn print_page(doc: &PdfDocument<'_>, hdc: HDC, index: usize, area: [i32; 2], dpi: [i32; 2]) -> Result<(), String> {
    let page = doc.pages().get(index as PdfPageIndex).map_err(|e| format!("{e:?}"))?;
    let at = fit([page.width().value, page.height().value], area, dpi);
    let rotation = if at.rotate { PdfPageRenderRotation::Degrees90 } else { PdfPageRenderRotation::None };
    let config = PdfRenderConfig::new()
        .scale_page_by_factor(at.render_scale)
        .rotate(rotation, false)
        .render_form_data(true)
        .render_annotations(true)
        .use_print_quality(true);
    let bitmap = page.render_with_config(&config).map_err(|e| format!("{e:?}"))?;
    let (bw, bh) = (bitmap.width(), bitmap.height());
    let bytes = bitmap.as_raw_bytes();
    let mut bmi: BITMAPINFO = unsafe { std::mem::zeroed() };
    bmi.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: bw,
        biHeight: -bh, // rows from the top
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        ..unsafe { std::mem::zeroed() }
    };
    unsafe {
        if StartPage(hdc) <= 0 {
            return Err(tr("page refused", "page refusée").into());
        }
        SetStretchBltMode(hdc, HALFTONE);
        // 0 lines copied: out of memory, or the driver gave up; better an error than a white page
        if StretchDIBits(hdc, at.x, at.y, at.w, at.h, 0, 0, bw, bh, bytes.as_ptr().cast(), &bmi, DIB_RGB_COLORS, SRCCOPY) <= 0 {
            return Err(tr("picture refused", "image refusée").into());
        }
        if EndPage(hdc) <= 0 {
            return Err(tr("page refused", "page refusée").into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const A4: [f32; 2] = [595.0, 842.0];
    // printable area of an A4 at 600 dpi, a few millimetres of margin
    const AREA: [i32; 2] = [4760, 6814];
    const DPI: [i32; 2] = [600, 600];

    #[test]
    fn a4_on_a4_is_shrunk_to_the_printable_area_and_centered() {
        let p = fit(A4, AREA, DPI);
        assert!(!p.rotate);
        assert!(p.w <= AREA[0] && p.h <= AREA[1]);
        assert!(p.w == AREA[0] || p.h == AREA[1]);
        assert_eq!(p.x, (AREA[0] - p.w) / 2);
        // the picture is never bigger than the cap
        assert!(p.render_scale * 842.0 <= MAX_SIDE + 0.5);
    }

    #[test]
    fn landscape_page_turns_on_portrait_paper() {
        let p = fit([842.0, 595.0], AREA, DPI);
        assert!(p.rotate);
        assert!(p.h > p.w);
    }

    #[test]
    fn small_page_keeps_its_real_size() {
        // a postcard, 148 x 105 mm, landscape, on portrait A4: turned, not enlarged
        let p = fit([420.0, 298.0], AREA, DPI);
        assert!(p.rotate);
        assert_eq!(p.w, (298.0f32 / 72.0 * 600.0).round() as i32);
        assert_eq!(p.h, (420.0f32 / 72.0 * 600.0).round() as i32);
    }
}
