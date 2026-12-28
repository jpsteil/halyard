//! Printing on Windows. It has no dependable way to print a PDF, so this draws
//! the pages on the printer itself, laid out exactly as the PDF would be.
use super::Printers;
use crate::pdf::{Fit, LEADING, MARGIN, ADVANCE, Paper, fit};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_CANCELLED, ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_PRINTER_NAME, ERROR_PRINT_CANCELLED, GetLastError};
use windows_sys::Win32::Graphics::{Gdi::*, Printing::*};
use windows_sys::Win32::Storage::Xps::{AbortDoc, DC_COPIES, DOCINFOW, DeviceCapabilitiesW, EndDoc, EndPage, StartDocW, StartPage};

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().filter(|&c| c != 0).chain([0]).collect() }
/// Why the last call failed, in Windows' own words.
fn why(doing: &str) -> String {
    // Safe: only reads this thread's last error.
    match unsafe { GetLastError() } {
        ERROR_CANCELLED | ERROR_PRINT_CANCELLED => "it was cancelled".into(),
        ERROR_ACCESS_DENIED => format!("{doing}: Windows refused access to the printer"),
        ERROR_INVALID_PRINTER_NAME => format!("{doing}: the printer is no longer there"),
        0 => format!("{doing}: the printer didn't say why"),
        e => format!("{doing}: {}", std::io::Error::from_raw_os_error(e as i32)),
    }
}
/// Safe to call only with a pointer to a null-terminated string, or null.
unsafe fn text(p: *const u16) -> String {
    if p.is_null() { return String::new(); }
    unsafe { String::from_utf16_lossy(std::slice::from_raw_parts(p, (0..).take_while(|&i| *p.add(i) != 0).count())) }
}

pub fn printers() -> Result<Printers, String> {
    let kinds = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
    let (mut need, mut n) = (0u32, 0u32);
    // In eights, so the records inside are aligned.
    let mut b: Vec<u64> = vec![];
    // The list can grow between asking its size and reading it.
    for _ in 0..5 {
        // Safe: the length given is the buffer's own.
        if unsafe { EnumPrintersW(kinds, null(), 4, b.as_mut_ptr().cast(), (b.len() * 8) as u32, &mut need, &mut n) } != 0 {
            // Safe: Windows filled in `n` records, whose text is in the same buffer.
            let mut names: Vec<String> = unsafe { std::slice::from_raw_parts(b.as_ptr().cast::<PRINTER_INFO_4W>(), if b.is_empty() { 0 } else { n as usize }).iter().map(|p| text(p.pPrinterName)).collect() };
            names.sort_by_key(|n| n.to_lowercase());
            let default = default_printer().filter(|d| names.contains(d));
            return Ok(Printers { names, default });
        }
        if unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER { break; }
        b = vec![0; (need as usize).div_ceil(8)];
    }
    Err(why("Couldn't list the printers"))
}
fn default_printer() -> Option<String> {
    let mut b = [0u16; 512];
    let mut n = b.len() as u32;
    // Safe: the length given is the buffer's own, and the result is terminated.
    unsafe { (GetDefaultPrinterW(b.as_mut_ptr(), &mut n) != 0).then(|| text(b.as_ptr())) }
}

/// The printer's own settings with our paper, direction and copies. Also says
/// how many times to send the pages, for printers that can't make copies.
fn settings(name: &[u16], f: &Fit, paper: Paper, copies: u32) -> Result<(Vec<u64>, u32), String> {
    let mut h = PRINTER_HANDLE { Value: null_mut() };
    // Safe: `name` is terminated, every buffer is as long as Windows asked for,
    // and the handle is closed on the way out.
    unsafe {
        if OpenPrinterW(name.as_ptr(), &mut h, null()) == 0 { return Err(why("Couldn't open the printer")); }
        let r = (|| {
            let size = DocumentPropertiesW(null_mut(), h, name.as_ptr(), null_mut(), null(), 0);
            if size < size_of::<DEVMODEW>() as i32 { return Err(why("Couldn't read the printer's settings")); }
            let mut b = vec![0u64; (size as usize).div_ceil(8)];
            let d = b.as_mut_ptr().cast::<DEVMODEW>();
            if DocumentPropertiesW(null_mut(), h, name.as_ptr(), d, null(), DM_OUT_BUFFER) < 0 { return Err(why("Couldn't read the printer's settings")); }
            let able = DeviceCapabilitiesW(name.as_ptr(), null(), DC_COPIES, null_mut(), null()).max(1) as u32;
            let by_printer = copies <= able;
            let page = &mut (*d).Anonymous1.Anonymous1;
            page.dmOrientation = if f.width > f.height { DMORIENT_LANDSCAPE } else { DMORIENT_PORTRAIT } as i16;
            page.dmPaperSize = match paper { Paper::Letter => DMPAPER_LETTER, Paper::A4 => DMPAPER_A4 } as i16;
            page.dmCopies = if by_printer { copies as i16 } else { 1 };
            (*d).dmCollate = DMCOLLATE_TRUE;
            (*d).dmFields = ((*d).dmFields & !(DM_PAPERLENGTH | DM_PAPERWIDTH | DM_FORMNAME)) | DM_ORIENTATION | DM_PAPERSIZE | DM_COPIES | DM_COLLATE;
            // Let the driver settle anything it can't do.
            if DocumentPropertiesW(null_mut(), h, name.as_ptr(), d, d, DM_IN_BUFFER | DM_OUT_BUFFER) < 0 { return Err(why("The printer refused the settings")); }
            Ok((b, if by_printer { 1 } else { copies }))
        })();
        ClosePrinter(h);
        r
    }
}

/// Frees the printer and font however printing ends.
struct Canvas { dc: HDC, font: HFONT }
impl Drop for Canvas {
    // Safe: both are ours, and the font goes after what was using it.
    fn drop(&mut self) { unsafe { DeleteDC(self.dc); if !self.font.is_null() { DeleteObject(self.font); } } }
}

pub fn print(printer: &str, copies: u32, title: &str, pages: &[String], paper: Paper) -> Result<(), String> {
    let f = fit(pages, paper);
    let (name, title) = (wide(printer), wide(title));
    let (mode, times) = settings(&name, &f, paper, copies)?;
    // Safe: every string is terminated and outlives its call, and `Canvas` owns
    // the device and the font.
    unsafe {
        let mut c = Canvas { dc: CreateDCW(null(), name.as_ptr(), null(), mode.as_ptr().cast()), font: null_mut() };
        if c.dc.is_null() { return Err(why("Couldn't open the printer")); }
        let cap = |i| GetDeviceCaps(c.dc, i as i32) as f32;
        // Dots per point.
        let (mut x, mut y) = (cap(LOGPIXELSX) / 72.0, cap(LOGPIXELSY) / 72.0);
        // A label or receipt printer keeps its own paper, so shrink to that.
        let scale = (cap(PHYSICALWIDTH) / (f.width * x)).min(cap(PHYSICALHEIGHT) / (f.height * y));
        if scale > 0.0 && scale < 0.98 { x *= scale; y *= scale; }
        // Positions count from where the printer can first reach, not the edge.
        let (left, top) = (cap(PHYSICALOFFSETX), cap(PHYSICALOFFSETY));
        let face = wide("Courier New");
        c.font = CreateFontW(-(f.font * y).round() as i32, 0, 0, 0, FW_NORMAL as i32, 0, 0, 0, DEFAULT_CHARSET as u32, OUT_TT_ONLY_PRECIS as u32, 0, 0, (FIXED_PITCH | FF_MODERN) as u32, face.as_ptr());
        let job = DOCINFOW { cbSize: size_of::<DOCINFOW>() as i32, lpszDocName: title.as_ptr(), ..Default::default() };
        if StartDocW(c.dc, &job) <= 0 { return Err(why("Couldn't start the job")); }
        let draw = || -> Result<(), String> {
            for _ in 0..times { for p in pages {
                if StartPage(c.dc) <= 0 { return Err(why("Couldn't start a page")); }
                // Some drivers forget these between pages.
                SelectObject(c.dc, c.font);
                SetTextAlign(c.dc, TA_BASELINE);
                SetBkMode(c.dc, TRANSPARENT as i32);
                for (i, l) in p.trim_end().lines().enumerate() {
                    let (t, dx) = line(l.trim_end(), f.font * ADVANCE * x);
                    if t.is_empty() { continue; }
                    let (px, py) = (MARGIN * x - left, (MARGIN + f.font + i as f32 * f.font * LEADING) * y - top);
                    if ExtTextOutW(c.dc, px.round() as i32, py.round() as i32, 0, null(), t.as_ptr(), t.len() as u32, dx.as_ptr()) == 0 { return Err(why("Couldn't draw a page")); }
                }
                if EndPage(c.dc) <= 0 { return Err(why("Couldn't finish a page")); }
            } }
            Ok(())
        };
        if let Err(e) = draw() { AbortDoc(c.dc); return Err(e); }
        if EndDoc(c.dc) <= 0 { return Err(why("Couldn't finish the job")); }
        Ok(())
    }
}
/// A line's characters and the dots from each to the next. Setting these keeps
/// columns straight whatever the font, with no rounding error building up.
fn line(l: &str, advance: f32) -> (Vec<u16>, Vec<i32>) {
    let t: Vec<u16> = l.chars().map(|c| if c.is_control() || c as u32 > 0xffff { b'?' as u16 } else { c as u32 as u16 }).collect();
    let at = |i: usize| (i as f32 * advance).round() as i32;
    let dx = (0..t.len()).map(|i| at(i + 1) - at(i)).collect();
    (t, dx)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn columns_stay_in_step() {
        let (t, dx) = line(&"é\u{1}😀X".repeat(50), 7.3);
        assert_eq!((t.len(), dx.iter().sum::<i32>()), (200, 1460));
        assert_eq!(t[..4], [0xe9, 63, 63, 88]);
    }
}
