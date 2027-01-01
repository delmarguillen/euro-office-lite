//! Windows system print dialog, independent of the quick-print path.
pub(crate) mod printers;

use std::mem::size_of;
use std::path::Path;
use windows::core::Interface;
use windows::core::{HSTRING, PCWSTR};
use windows::Data::Pdf::{PdfDocument, PdfPage};
use windows::Storage::{FileAccessMode, Streams::IRandomAccessStream};
use windows::Win32::Foundation::{GlobalFree, HWND};
use windows::Win32::Graphics::Gdi::{
    DeleteDC, GetDeviceCaps, StretchDIBits, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, HDC,
    HORZRES, LOGPIXELSX, LOGPIXELSY, PHYSICALHEIGHT, PHYSICALOFFSETX, PHYSICALOFFSETY,
    PHYSICALWIDTH, SRCCOPY, VERTRES,
};
use windows::Win32::Graphics::{
    Direct2D::Common::D2D_COLOR_F,
    Direct3D::D3D_DRIVER_TYPE_WARP,
    Direct3D11::*,
    Dxgi::{
        Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
        IDXGIDevice, IDXGISurface,
    },
};
use windows::Win32::Storage::Xps::{AbortDoc, EndDoc, EndPage, StartDocW, StartPage, DOCINFOW};
use windows::Win32::System::WinRT::Pdf::{
    IPdfRendererNative, PdfCreateRenderer, PDF_RENDER_PARAMS,
};
use windows::Win32::System::WinRT::{
    CreateRandomAccessStreamOnFile, RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED,
    RO_INIT_SINGLETHREADED,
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

fn open_pdf(path: &Path) -> Result<PdfDocument> {
    let name = HSTRING::from(path);
    let stream: IRandomAccessStream = unsafe {
        CreateRandomAccessStreamOnFile(PCWSTR(name.as_ptr()), FileAccessMode::Read.0 as u32)?
    };
    Ok(PdfDocument::LoadFromStreamAsync(&stream)?.get()?)
}

// Sumatra clamps out-of-range numbers. Check the final PDF before handing
// it a page selection, on the same blocking worker that starts the job.
pub(crate) fn page_count(path: &Path) -> Result<u32> {
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
    let _apartment = Apartment;
    let pdf = open_pdf(path)?;
    Ok(pdf.PageCount()?)
}

// Only a confirmed PrintDlg can supply a printer DC. Use it for the whole
// job so the driver's paper settings, orientation and copies stay together.
pub fn print(owner: isize, path: &Path, title: &str, trace: fn(&str)) -> Result<bool> {
    trace("[PRINT] loading PDF for the system dialog");
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
    let _apartment = Apartment;
    let pdf = open_pdf(path)?;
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
        let mut renderer = None;
        for index in requests {
            let rendered = render(&pdf, index, &mut renderer).map_err(|e| e.to_string());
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
    let mut pages = page_range(count, d.nFromPage, d.nToPage, d.Flags.contains(PD_PAGENUMS))?;
    let name = HSTRING::from(title);
    let info = DOCINFOW {
        cbSize: size_of::<DOCINFOW>() as i32,
        lpszDocName: PCWSTR(name.as_ptr()),
        ..Default::default()
    };
    // Do not start a job if the renderer or first page is unavailable.
    let first = page(pages.next().ok_or("Missing page")?)?;
    let dc = d.hDC;
    // The dialog supplies a single DC for the job. Validate its geometry
    // and the first page before creating anything in the spooler.
    let (x, y) = paper_caps(dc);
    let first_rect = placement(first.size, x, y)?;
    if unsafe { StartDocW(dc, &info) } <= 0 {
        return Err("Could not start print job".into());
    }
    let job = Job(dc);
    print_page(dc, first, first_rect)?;
    for index in pages {
        let next = page(index)?;
        let rect = placement(next.size, x, y)?;
        print_page(dc, next, rect)?;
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

fn render(pdf: &PdfDocument, index: u32, renderer: &mut Option<Renderer>) -> Result<Bitmap> {
    let page = pdf.GetPage(index)?;
    let result = render_page(&page, renderer);
    page.Close()?;
    result
}

// Use the software device for reproducible output without a GPU or a
// desktop-scale conversion. The target texture dimensions are pixels.
// Reuse one device per job, created only after the user has accepted.
struct Renderer {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    renderer: IPdfRendererNative,
}

impl Renderer {
    fn new() -> Result<Self> {
        let (mut device, mut context) = (None, None);
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                Default::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device = device.ok_or("Missing D3D device")?;
            let context = context.ok_or("Missing D3D context")?;
            let renderer = PdfCreateRenderer(&device.cast::<IDXGIDevice>()?)?;
            Ok(Self {
                device,
                context,
                renderer,
            })
        }
    }

    fn texture(&self, desc: &D3D11_TEXTURE2D_DESC) -> Result<ID3D11Texture2D> {
        let mut img = None;
        unsafe {
            self.device.CreateTexture2D(desc, None, Some(&mut img))?;
        }
        Ok(img.ok_or("Missing page texture")?)
    }
}

fn render_page(page: &PdfPage, renderer: &mut Option<Renderer>) -> Result<Bitmap> {
    let size = page.Size()?;
    let (w, h) = raster(size.Width, size.Height)?;
    let r = match renderer {
        Some(device) => device,
        None => renderer.insert(Renderer::new()?),
    };
    let params = PDF_RENDER_PARAMS {
        DestinationWidth: w,
        DestinationHeight: h,
        BackgroundColor: D2D_COLOR_F {
            r: 1.,
            g: 1.,
            b: 1.,
            a: 1.,
        },
        IgnoreHighContrast: true,
        ..Default::default()
    };
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
        ..Default::default()
    };
    let image = r.texture(&desc)?;
    let stage = r.texture(&D3D11_TEXTURE2D_DESC {
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        ..desc
    })?;
    let stride = w as usize * 4;
    let mut bytes = Vec::with_capacity(stride * h as usize);
    unsafe {
        r.renderer.RenderPageToSurface(
            page,
            &image.cast::<IDXGISurface>()?,
            Default::default(),
            Some(&params),
        )?;
        r.context.CopyResource(&stage, &image);
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        r.context
            .Map(&stage, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
        let pitch = map.RowPitch as usize;
        // Each mapped BGRA row may contain padding. The staging texture
        // has exactly h rows and must remain mapped until the copy ends.
        if !map.pData.is_null() && pitch >= stride {
            for row in 0..h as usize {
                bytes.extend_from_slice(std::slice::from_raw_parts(
                    map.pData.cast::<u8>().add(row * pitch),
                    stride,
                ));
            }
        }
        r.context.Unmap(&stage, 0);
    }
    if bytes.len() != stride * h as usize {
        return Err("Invalid page data".into());
    }
    Ok(Bitmap { size, w, h, bytes })
}

#[derive(Clone, Copy)]
struct PaperAxis {
    dpi: i32,
    offset: i32,
    paper: i32,
    printable: i32,
}

impl PaperAxis {
    fn printable_extent(self) -> Result<i32> {
        if self.dpi <= 0 || self.offset < 0 || self.offset >= self.paper || self.printable <= 0 {
            return Err("Invalid printer capabilities".into());
        }
        // The driver can round the offset and extent independently.
        let available = self.paper - self.offset;
        if self.printable - available > 1 {
            return Err("Printable area outside paper".into());
        }
        Ok(self.printable.min(available))
    }

    fn fits(self, pixels: i32) -> bool {
        // A4 can be reported as 595 x 842 whole points. Allow a quarter
        // millimetre per dimension, independent of the printer's DPI.
        let tolerance = (0.25 * f64::from(self.dpi) / 25.4).round() as i32;
        pixels - self.paper <= tolerance.max(1)
    }
}

fn placement(
    size: windows::Foundation::Size,
    x: PaperAxis,
    y: PaperAxis,
) -> Result<(i32, i32, i32, i32)> {
    let usable_w = x.printable_extent()?;
    let usable_h = y.printable_extent()?;
    let (left, width) = axis(size.Width, x.dpi, x.offset)?;
    let (top, height) = axis(size.Height, y.dpi, y.offset)?;
    // Preserve actual size and the physical origin for matching paper.
    if x.fits(width) && y.fits(height) {
        return Ok((left, top, width, height));
    }
    // The system dialog has a single paper orientation for the job.
    // Fit only oversized pages to the printable area, never enlarge or
    // rotate them. The printable origin is already the DC's (0, 0).
    let factor =
        (f64::from(usable_w) / f64::from(width)).min(f64::from(usable_h) / f64::from(height));
    let w = ((f64::from(width) * factor).round() as i32).clamp(1, usable_w);
    let h = ((f64::from(height) * factor).round() as i32).clamp(1, usable_h);
    Ok(((usable_w - w) / 2, (usable_h - h) / 2, w, h))
}

fn paper_caps(dc: HDC) -> (PaperAxis, PaperAxis) {
    let caps = |index| unsafe { GetDeviceCaps(Some(dc), index) };
    (
        PaperAxis {
            dpi: caps(LOGPIXELSX),
            offset: caps(PHYSICALOFFSETX),
            paper: caps(PHYSICALWIDTH),
            printable: caps(HORZRES),
        },
        PaperAxis {
            dpi: caps(LOGPIXELSY),
            offset: caps(PHYSICALOFFSETY),
            paper: caps(PHYSICALHEIGHT),
            printable: caps(VERTRES),
        },
    )
}

fn print_page(dc: HDC, bitmap: Bitmap, rect: (i32, i32, i32, i32)) -> Result<()> {
    let Bitmap { w, h, bytes, .. } = bitmap;
    let (x, y, width, height) = rect;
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
    fn queue_names_stay_in_the_enumeration_buffer() {
        let name = r#"\\server\Büro "A4" 🖨"#;
        let size = size_of::<windows::Win32::Graphics::Printing::PRINTER_INFO_4W>();
        let mut bytes = vec![0u8; size];
        for unit in name.encode_utf16().chain([0]) {
            bytes.extend_from_slice(&unit.to_ne_bytes());
        }
        let address = bytes.as_ptr() as usize + size;
        bytes[..size_of::<usize>()].copy_from_slice(&address.to_ne_bytes());
        assert_eq!(printers::queue_names(&bytes, 1).unwrap(), [name]);
        assert!(printers::queue_names(&[], 0).unwrap().is_empty());
        assert!(printers::queue_names(&[], 1).is_err());
        assert!(printers::queue_names(&bytes[..bytes.len() - 2], 1).is_err());
        bytes[..size_of::<usize>()].fill(0);
        assert!(printers::queue_names(&bytes, 1).is_err());
    }

    #[test]
    fn overlapping_lookups_share_only_panel_results() {
        use std::sync::{mpsc, Arc, Mutex};
        use std::time::{Duration, Instant};
        static SLOT: printers::InFlight = Mutex::new(None);
        let limit = Duration::from_secs(3);
        for (first_panel, next_panel, fail) in [
            (true, false, false),
            (false, true, false),
            (false, false, false),
            (true, true, false),
            (true, false, true),
        ] {
            let (started, ready) = mpsc::channel();
            let (release, held) = mpsc::channel();
            let first = std::thread::spawn(move || {
                printers::query(&SLOT, first_panel, limit, move || {
                    started.send(()).unwrap();
                    held.recv_timeout(limit).unwrap();
                    if fail {
                        return Err("Offline".into());
                    }
                    Ok(printers::Queues {
                        names: vec!["Old".into()],
                        default: first_panel.then(|| "Old".into()),
                    })
                })
            });
            ready.recv_timeout(limit).unwrap();
            let next = std::thread::spawn(move || {
                printers::query(&SLOT, next_panel, limit, move || {
                    Ok(printers::Queues {
                        names: vec!["Fresh".into()],
                        default: next_panel.then(|| "Fresh".into()),
                    })
                })
            });
            // Hold the first read until both callers reference the same
            // pending lookup, alongside the slot and worker. No timed sleeps.
            let until = Instant::now() + limit;
            while Arc::strong_count(SLOT.lock().unwrap().as_ref().unwrap()) < 4 {
                assert!(Instant::now() < until && !next.is_finished());
                std::thread::yield_now();
            }
            release.send(()).unwrap();
            let original = first.join().unwrap();
            let result = next.join().unwrap().unwrap();
            if fail {
                assert_eq!(original.unwrap_err(), "Offline");
            } else {
                assert_eq!(original.unwrap().names, ["Old"]);
            }
            let expected = if first_panel && next_panel { "Old" } else { "Fresh" };
            assert_eq!(result.names, [expected]);
            assert_eq!(result.default.as_deref(), next_panel.then_some(expected));
        }
    }

    #[test]
    fn waiting_caller_cannot_outlive_its_own_budget() {
        use std::sync::{mpsc, Mutex};
        use std::time::Duration;
        static SLOT: printers::InFlight = Mutex::new(None);
        let limit = Duration::from_secs(3);
        let (started, ready) = mpsc::channel();
        let (release, held) = mpsc::channel();
        let first = std::thread::spawn(move || {
            printers::query(&SLOT, true, limit, move || {
                started.send(()).unwrap();
                held.recv_timeout(limit).unwrap();
                Err("Offline".into())
            })
        });
        ready.recv_timeout(limit).unwrap();
        for panel in [true, false] {
            let (called, reads) = mpsc::channel();
            let retry = printers::query(&SLOT, panel, Duration::from_millis(30), move || {
                called.send(()).unwrap();
                Err("Unexpected second reader".into())
            });
            assert_eq!(retry.unwrap_err(), "Printer lookup timed out");
            assert!(reads.try_recv().is_err());
        }
        release.send(()).unwrap();
        assert_eq!(first.join().unwrap().unwrap_err(), "Offline");
    }

    #[test]
    fn late_discovery_cannot_dispatch_or_start_another_worker() {
        use std::sync::{mpsc, Mutex};
        use std::time::Duration;
        static SLOT: printers::InFlight = Mutex::new(None);
        let expired = printers::query(&SLOT, true, Duration::ZERO, || {
            Err("Unexpected reader".into())
        });
        assert_eq!(expired.unwrap_err(), "Printer lookup timed out");
        assert!(SLOT.lock().unwrap().is_none());

        let (release, held) = mpsc::channel();
        let lookup = printers::query(&SLOT, true, Duration::from_millis(500), move || {
            held.recv_timeout(Duration::from_secs(3)).unwrap();
            Ok(printers::Queues {
                names: vec!["Late".into()],
                default: Some("Late".into()),
            })
        });
        assert_eq!(lookup.unwrap_err(), "Printer lookup timed out");
        for panel in [true, false] {
            let retry = printers::query(&SLOT, panel, Duration::from_secs(3), || {
                panic!("lookup already running")
            });
            let expected = if panel {
                "Printer lookup timed out"
            } else {
                "Printer lookup already in progress"
            };
            assert_eq!(retry.unwrap_err(), expected);
        }
        release.send(()).unwrap();
    }

    #[test]
    fn printer_lookup_propagates_failure_then_allows_a_fresh_retry() {
        use std::sync::Mutex;
        use std::time::Duration;
        static SLOT: printers::InFlight = Mutex::new(None);
        let limit = Duration::from_secs(3);
        let failed = printers::query(&SLOT, false, limit, || Err("Offline".into()));
        assert_eq!(failed.unwrap_err(), "Offline");
        let retry = printers::query(&SLOT, false, limit, || {
            Ok(printers::Queues {
                names: Vec::new(),
                default: None,
            })
        });
        assert!(retry.unwrap().names.is_empty());
    }

    #[test]
    fn renders_a_page_without_a_printer() -> Result<()> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
        let _apartment = Apartment;
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("tests")
            .join("fixtures")
            .join("pdf-five-pages-table.pdf");
        let pdf = open_pdf(&path)?;
        assert_eq!(pdf.PageCount()?, 5);
        let mut renderer = None;
        let page = render(&pdf, 0, &mut renderer)?;
        assert_eq!((page.w, page.h), raster(page.size.Width, page.size.Height)?);
        assert!(page.bytes.chunks_exact(4).any(|pixel| pixel[0] > 245));
        assert!(page.bytes.chunks_exact(4).any(|pixel| pixel[0] < 200));
        drop(page);
        let last = render(&pdf, 4, &mut renderer)?;
        assert!(last.bytes.chunks_exact(4).any(|pixel| pixel[0] < 200));
        Ok(())
    }

    #[test]
    fn selected_paper_preserves_actual_size_or_fits_oversized_pages() {
        use windows::Foundation::Size;
        let x = PaperAxis {
            dpi: 300,
            offset: 60,
            paper: 2550,
            printable: 2400,
        };
        let y = PaperAxis {
            dpi: 300,
            offset: 40,
            paper: 3300,
            printable: 3200,
        };
        let rect = |w, h| {
            placement(
                Size {
                    Width: w,
                    Height: h,
                },
                x,
                y,
            )
            .unwrap()
        };
        assert_eq!(rect(816., 1056.), (-60, -40, 2550, 3300));
        assert_eq!(rect(816., 1056.32), (-60, -40, 2550, 3301));
        assert_eq!(rect(1280., 720.), (0, 925, 2400, 1350));
        assert_eq!(rect(1056., 816.), (0, 672, 2400, 1855));
        let (l, t, w, h) = rect(793.73, 1122.53);
        assert!(l > 0 && t == 0 && w <= 2400 && h == 3200);
        assert!((f64::from(w) / f64::from(h) - 210. / 297.).abs() < 0.001);
        let a4x = PaperAxis { paper: 2480, ..x };
        let a4y = PaperAxis { paper: 3508, ..y };
        let a4 = Size {
            Width: 793.73,
            Height: 1122.53,
        };
        assert_eq!(placement(a4, a4x, a4y).unwrap(), (-60, -40, 2480, 3508));
        assert!(placement(a4, PaperAxis { printable: 0, ..x }, y).is_err());
    }

    #[test]
    fn a4_rounded_to_whole_points_stays_at_actual_size_at_any_dpi() {
        let a4 = windows::Foundation::Size {
            Width: 793.73334,
            Height: 1122.5334,
        };
        let device = |points: f64, dpi: i32| {
            let paper = (points * f64::from(dpi) / 72.0).round() as i32;
            let offset = dpi / 6;
            PaperAxis {
                dpi,
                paper,
                offset,
                printable: paper - 2 * offset,
            }
        };
        for (dx, dy) in [(300, 300), (600, 600), (1200, 1200), (600, 1200)] {
            let x = device(595.0, dx);
            let y = device(842.0, dy);
            let (l, w) = axis(a4.Width, dx, x.offset).unwrap();
            let (t, h) = axis(a4.Height, dy, y.offset).unwrap();
            assert_eq!(placement(a4, x, y).unwrap(), (l, t, w, h));
            let too_wide = windows::Foundation::Size {
                Width: a4.Width + 96.0 / 25.4,
                ..a4
            };
            let (left, top, width, height) = placement(too_wide, x, y).unwrap();
            assert!(
                left >= 0 && top >= 0 && left + width <= x.printable && top + height <= y.printable
            );
        }
    }

    #[test]
    fn only_a_pixel_of_rounding_is_allowed_on_the_printable_edge() {
        let size = windows::Foundation::Size {
            Width: 960.0,
            Height: 960.0,
        };
        let d = PaperAxis {
            dpi: 300,
            offset: 30,
            paper: 3000,
            printable: 2970,
        };
        let rounded = PaperAxis {
            printable: 2971,
            ..d
        };
        assert_eq!(placement(size, rounded, d).unwrap(), (-30, -30, 3000, 3000));
        for invalid in [
            PaperAxis {
                printable: 2972,
                ..d
            },
            PaperAxis { offset: -1, ..d },
            PaperAxis { dpi: 0, ..d },
            PaperAxis { paper: 0, ..d },
        ] {
            assert!(placement(size, invalid, d).is_err());
            assert!(placement(size, d, invalid).is_err());
        }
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
