//! Windows system print dialog, independent of the quick-print path.
use std::mem::size_of;
use std::path::Path;
use windows::core::{HSTRING, PCWSTR};
use windows::Data::Pdf::{PdfDocument, PdfPage, PdfPageRenderOptions};
use windows::Graphics::Imaging::{
    BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat, BitmapTransform, ColorManagementMode,
    ExifOrientationMode,
};
use windows::Storage::{StorageFile, Streams::InMemoryRandomAccessStream};
use windows::Win32::Foundation::{GlobalFree, HWND};
use windows::Win32::Graphics::Gdi::{
    DeleteDC, GetDeviceCaps, StretchDIBits, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, HDC,
    LOGPIXELSX, LOGPIXELSY, PHYSICALOFFSETX, PHYSICALOFFSETY, SRCCOPY,
};
use windows::Win32::Storage::Xps::{AbortDoc, EndDoc, EndPage, StartDocW, StartPage, DOCINFOW};
use windows::Win32::System::WinRT::{
    RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED, RO_INIT_SINGLETHREADED,
};
use windows::Win32::UI::Controls::Dialogs::{
    CommDlgExtendedError, PrintDlgW, PD_HIDEPRINTTOFILE, PD_NOSELECTION, PD_PAGENUMS, PD_RETURNDC,
    PD_USEDEVMODECOPIESANDCOLLATE, PRINTDLGW,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() };
    }
}

// PrintDlg allocates these handles even on some error paths.
struct Dialog(PRINTDLGW);
impl Drop for Dialog {
    fn drop(&mut self) {
        unsafe {
            if !self.0.hDC.is_invalid() {
                let _ = DeleteDC(self.0.hDC);
            }
            for memory in [self.0.hDevMode, self.0.hDevNames] {
                if !memory.is_invalid() {
                    let _ = GlobalFree(Some(memory));
                }
            }
        }
    }
}

struct Job(HDC);
impl Drop for Job {
    fn drop(&mut self) {
        unsafe { AbortDoc(self.0) };
    }
}

fn page_range(count: u16, from: u16, to: u16, selected: bool) -> Result<std::ops::Range<u32>> {
    if !selected {
        return Ok(0..u32::from(count));
    }
    if from == 0 || to < from || to > count {
        return Err("Invalid page range".into());
    }
    Ok(u32::from(from - 1)..u32::from(to))
}

// Only a confirmed PrintDlg can supply a printer DC. Use it for the whole
// job so the driver's paper settings, orientation and copies stay together.
pub fn print(owner: isize, path: &Path, title: &str, trace: fn(&str)) -> Result<bool> {
    trace("[PRINT] loading PDF for the system dialog");
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
    let _apartment = Apartment;
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path))?.get()?;
    let pdf = PdfDocument::LoadFromFileAsync(&file)?.get()?;
    let count = u16::try_from(pdf.PageCount()?)?;
    if count == 0 {
        return Err("Empty PDF".into());
    }
    // Keep WinRT async waits on the MTA worker. The shell UI and the
    // printer DC belong to one dedicated STA for their entire lifetime.
    // Neither the DC nor any driver-owned memory crosses threads.
    let (ask, requests) = std::sync::mpsc::sync_channel(0);
    let (answer, pages) = std::sync::mpsc::sync_channel(0);
    std::thread::scope(|scope| {
        let handle = std::thread::Builder::new()
            .name("print-dialog".into())
            .spawn_scoped(scope, move || {
                dialog(owner, title, count, trace, |index| {
                    ask.send(index).map_err(|_| "PDF renderer stopped")?;
                    pages.recv().map_err(|_| "PDF renderer stopped")?
                })
                .map_err(|e| e.to_string())
            })?;
        for index in requests {
            let rendered = render(&pdf, index).map_err(|e| e.to_string());
            if answer.send(rendered).is_err() {
                break;
            }
        }
        Ok(handle.join().map_err(|_| "Dialog thread stopped")??)
    })
}

fn dialog(
    owner: isize,
    title: &str,
    count: u16,
    trace: fn(&str),
    mut page: impl FnMut(u32) -> std::result::Result<Bitmap, String>,
) -> Result<bool> {
    trace("[PRINT] initializing dialog apartment");
    unsafe { RoInitialize(RO_INIT_SINGLETHREADED)? };
    let _apartment = Apartment;
    let mut dialog = Dialog(PRINTDLGW {
        lStructSize: size_of::<PRINTDLGW>() as u32,
        hwndOwner: HWND(owner as _),
        Flags: PD_RETURNDC | PD_NOSELECTION | PD_HIDEPRINTTOFILE | PD_USEDEVMODECOPIESANDCOLLATE,
        nMinPage: 1,
        nMaxPage: count,
        nFromPage: 1,
        nToPage: count,
        nCopies: 1,
        ..Default::default()
    });
    let d = &mut dialog.0;
    trace("[PRINT] opening Windows print dialog");
    if !unsafe { PrintDlgW(d) }.as_bool() {
        let error = unsafe { CommDlgExtendedError() }.0;
        if error == 0 {
            return Ok(false);
        }
        return Err(format!("Print dialog failed: {error}").into());
    }
    if d.hDC.is_invalid() {
        return Err("Missing printer device context".into());
    }
    trace("[PRINT] Windows print dialog accepted");
    let pages = page_range(count, d.nFromPage, d.nToPage, d.Flags.contains(PD_PAGENUMS))?;
    let name = HSTRING::from(title);
    let info = DOCINFOW {
        cbSize: size_of::<DOCINFOW>() as i32,
        lpszDocName: PCWSTR(name.as_ptr()),
        ..Default::default()
    };
    let dc = d.hDC;
    if unsafe { StartDocW(dc, &info) } <= 0 {
        return Err("Could not start print job".into());
    }
    let job = Job(dc);
    for index in pages {
        print_page(dc, page(index)?)?;
    }
    if unsafe { EndDoc(dc) } <= 0 {
        return Err("Could not finish print job".into());
    }
    std::mem::forget(job);
    Ok(true)
}

// PDF dimensions are in 96-dpi units. The DC's origin is at the printable
// corner, so the paper origin is the negative of the hardware margin.
fn axis(size: f32, dpi: i32, margin: i32) -> Result<(i32, i32)> {
    let pixels = (f64::from(size) * f64::from(dpi) / 96.0).round();
    if dpi <= 0 || margin < 0 || !(1.0..=f64::from(i32::MAX)).contains(&pixels) {
        return Err("Invalid paper geometry".into());
    }
    Ok((-margin, pixels as i32))
}

fn raster(width: f32, height: f32) -> Result<(u32, u32)> {
    let (width, height) = (f64::from(width), f64::from(height));
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return Err("Invalid PDF page".into());
    }
    // Limit each page to 300 dpi and 16 megapixels, also for large slides.
    let scale = (16_000_000.0 / (width * height)).sqrt().min(300.0 / 96.0);
    let w = (width * scale).floor() as u32;
    let h = (height * scale).floor() as u32;
    if w == 0 || h == 0 || w > 16384 || h > 16384 {
        return Err("Unsupported PDF proportions".into());
    }
    Ok((w, h))
}

struct Bitmap {
    size: windows::Foundation::Size,
    w: u32,
    h: u32,
    bytes: Vec<u8>,
}

fn render(pdf: &PdfDocument, index: u32) -> Result<Bitmap> {
    let page = pdf.GetPage(index)?;
    let result = render_page(&page);
    page.Close()?;
    result
}

fn render_page(page: &PdfPage) -> Result<Bitmap> {
    let size = page.Size()?;
    let (w, h) = raster(size.Width, size.Height)?;
    let options = PdfPageRenderOptions::new()?;
    options.SetDestinationWidth(w)?;
    options.SetDestinationHeight(h)?;
    options.SetBackgroundColor(windows::UI::Color {
        A: 255,
        R: 255,
        G: 255,
        B: 255,
    })?;
    let stream = InMemoryRandomAccessStream::new()?;
    page.RenderWithOptionsToStreamAsync(&stream, &options)?
        .get()?;
    stream.Seek(0)?;
    let decoder = BitmapDecoder::CreateAsync(&stream)?.get()?;
    if decoder.PixelWidth()? != w || decoder.PixelHeight()? != h {
        return Err("Unexpected PDF raster dimensions".into());
    }
    let data = decoder
        .GetPixelDataTransformedAsync(
            BitmapPixelFormat::Bgra8,
            BitmapAlphaMode::Ignore,
            &BitmapTransform::new()?,
            ExifOrientationMode::IgnoreExifOrientation,
            ColorManagementMode::DoNotColorManage,
        )?
        .get()?;
    let bytes = data.DetachPixelData()?;
    if bytes.len() != w as usize * h as usize * 4 {
        return Err("Unexpected PDF raster length".into());
    }
    Ok(Bitmap {
        size,
        w,
        h,
        bytes: bytes.to_vec(),
    })
}

fn print_page(dc: HDC, bitmap: Bitmap) -> Result<()> {
    let Bitmap { size, w, h, bytes } = bitmap;
    let caps = |index| unsafe { GetDeviceCaps(Some(dc), index) };
    let (x, width) = axis(size.Width, caps(LOGPIXELSX), caps(PHYSICALOFFSETX))?;
    let (y, height) = axis(size.Height, caps(LOGPIXELSY), caps(PHYSICALOFFSETY))?;
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w as i32,
            biHeight: -(h as i32),
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    // The buffer holds exactly h top-down rows of w BGRA pixels.
    unsafe {
        if StartPage(dc) <= 0 {
            return Err("Could not start page".into());
        }
        let lines = StretchDIBits(
            dc,
            x,
            y,
            width,
            height,
            0,
            0,
            w as i32,
            h as i32,
            Some(bytes.as_ptr().cast()),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
        if lines <= 0 || EndPage(dc) <= 0 {
            return Err("Could not print page".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_a_page_without_a_printer() -> Result<()> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
        let _apartment = Apartment;
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("tests/fixtures/pdf-three-pages-x2t.pdf");
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_path()))?.get()?;
        let pdf = PdfDocument::LoadFromFileAsync(&file)?.get()?;
        assert_eq!(pdf.PageCount()?, 3);
        let page = render(&pdf, 0)?;
        assert!(page.w > 0 && page.h > 0);
        assert!(page.bytes.chunks_exact(4).any(|pixel| pixel[0] < 200));
        Ok(())
    }

    #[test]
    fn hardware_margins_do_not_move_the_page() {
        assert_eq!(axis(960.0, 600, 189).unwrap(), (-189, 6000));
        assert_eq!(axis(960.0, 300, 0).unwrap(), (0, 3000));
        assert!(axis(f32::NAN, 600, 0).is_err());
        assert!(axis(100.0, 0, 0).is_err());
    }

    #[test]
    fn inclusive_print_range_is_zero_based_in_pdf() {
        assert_eq!(page_range(9, 2, 4, true).unwrap(), 1..4);
        assert_eq!(page_range(9, 0, 0, false).unwrap(), 0..9);
        assert!(page_range(9, 4, 2, true).is_err());
        assert!(page_range(9, 1, 10, true).is_err());
        assert!(page_range(9, 0, 1, true).is_err());
    }

    #[test]
    fn raster_is_bounded_and_independent_of_printer_dpi() {
        assert_eq!(raster(960.0, 480.0).unwrap(), (3000, 1500));
        assert_eq!(raster(9600.0, 9600.0).unwrap(), (4000, 4000));
        assert!(raster(0.0, 100.0).is_err());
        assert!(raster(f32::INFINITY, 100.0).is_err());
    }
}
