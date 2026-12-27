//! Windows printing through a named printer or the system print dialog.
pub(crate) mod printers;

use std::mem::size_of;
use std::path::Path;
use windows::core::Interface;
use windows::core::{HSTRING, PCWSTR};
use windows::Data::Pdf::{PdfDocument, PdfPage};
use windows::Foundation::Size;
use windows::Storage::{FileAccessMode, Streams::IRandomAccessStream};
use windows::Win32::Foundation::{
    GetLastError, GlobalFree, SetLastError, ERROR_CANCELLED, ERROR_PRINT_CANCELLED, ERROR_SUCCESS,
    HWND,
};
use windows::Win32::Graphics::Gdi::{
    CreateDCW, DEVMODEW, DMORIENT_LANDSCAPE, DMORIENT_PORTRAIT, DMPAPER_A2, DMPAPER_A3, DMPAPER_A4,
    DMPAPER_A5, DMPAPER_A6, DMPAPER_LEGAL, DMPAPER_LETTER, DMPAPER_STATEMENT, DMPAPER_TABLOID,
    DM_FORMNAME, DM_IN_BUFFER, DM_ORIENTATION, DM_OUT_BUFFER, DM_PAPERLENGTH, DM_PAPERSIZE,
    DM_PAPERWIDTH, SP_USERABORT,
};
use windows::Win32::Graphics::Gdi::{
    DeleteDC, GetDeviceCaps, StretchDIBits, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, HDC,
    HORZRES, LOGPIXELSX, LOGPIXELSY, PHYSICALHEIGHT, PHYSICALOFFSETX, PHYSICALOFFSETY,
    PHYSICALWIDTH, SRCCOPY, VERTRES,
};
use windows::Win32::Graphics::Printing::{
    ClosePrinter, DocumentPropertiesW, OpenPrinterW, PRINTER_HANDLE,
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

struct Printer(PRINTER_HANDLE);

impl Drop for Printer {
    fn drop(&mut self) {
        unsafe {
            let _ = ClosePrinter(self.0);
        }
    }
}

struct PrinterDc(HDC);

impl Drop for PrinterDc {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.0);
        }
    }
}

// PDF sizes are DIPs. Drivers take custom forms in tenths of a millimetre,
// with width and length in portrait order even for a landscape job.
fn paper_request(size: Size) -> Result<(i16, i16, i16)> {
    fn tenths(dip: f32) -> Result<i16> {
        let n = (f64::from(dip) * 254.0 / 96.0).round();
        if !(1.0..=f64::from(i16::MAX)).contains(&n) {
            return Err("Invalid printer paper size".into());
        }
        Ok(n as i16)
    }
    let w = tenths(size.Width)?;
    let h = tenths(size.Height)?;
    let orientation = if w > h {
        DMORIENT_LANDSCAPE
    } else {
        DMORIENT_PORTRAIT
    };
    Ok((w.min(h), w.max(h), orientation as i16))
}

fn set_paper(mode: &mut DEVMODEW, size: Size) -> Result<()> {
    let (width, height, orientation) = paper_request(size)?;
    // Allow for page dimensions rounded to whole PDF points.
    let forms: [(i16, i16, u32); 9] = [
        (2100, 2970, DMPAPER_A4),
        (2159, 2794, DMPAPER_LETTER),
        (2159, 3556, DMPAPER_LEGAL),
        (2794, 4318, DMPAPER_TABLOID),
        (1397, 2159, DMPAPER_STATEMENT),
        (4200, 5940, DMPAPER_A2),
        (2970, 4200, DMPAPER_A3),
        (1480, 2100, DMPAPER_A5),
        (1050, 1480, DMPAPER_A6),
    ];
    mode.dmFields &= !(DM_FORMNAME | DM_PAPERSIZE | DM_PAPERWIDTH | DM_PAPERLENGTH);
    mode.dmFormName.fill(0);
    mode.dmFields |= DM_ORIENTATION;
    // DocumentPropertiesW returned a printer DEVMODE, so the printer arm is active.
    let fields = unsafe { &mut mode.Anonymous1.Anonymous1 };
    fields.dmOrientation = orientation;
    fields.dmPaperSize = 0;
    fields.dmPaperWidth = 0;
    fields.dmPaperLength = 0;
    for (w, h, paper) in forms {
        if (width - w).abs() <= 2 && (height - h).abs() <= 2 {
            fields.dmPaperSize = paper as i16;
            mode.dmFields |= DM_PAPERSIZE;
            return Ok(());
        }
    }
    fields.dmPaperWidth = width;
    fields.dmPaperLength = height;
    mode.dmFields |= DM_PAPERWIDTH | DM_PAPERLENGTH;
    Ok(())
}

fn direct_dc(printer: &str, size: Size) -> Result<PrinterDc> {
    if printer.is_empty() || printer.contains('\0') {
        return Err("Invalid printer name".into());
    }
    let name = HSTRING::from(printer);
    let device = PCWSTR(name.as_ptr());
    let mut handle = PRINTER_HANDLE::default();
    unsafe { OpenPrinterW(device, &mut handle, None)? };
    let printer = Printer(handle);
    // Keep the driver's private data after the aligned public DEVMODE.
    // DocumentProperties merges our paper request without changing defaults.
    let len = unsafe { DocumentPropertiesW(None, printer.0, device, None, None, 0) };
    if len < size_of::<DEVMODEW>() as i32 || len > 2 * i32::from(u16::MAX) {
        return Err("Invalid printer settings size".into());
    }
    let slots = (len as usize).div_ceil(size_of::<DEVMODEW>());
    let mut buffer = vec![DEVMODEW::default(); slots];
    let mode = buffer.as_mut_ptr();
    const IDOK: i32 = 1;
    let read =
        unsafe { DocumentPropertiesW(None, printer.0, device, Some(mode), None, DM_OUT_BUFFER.0) };
    if read != IDOK || !valid_mode(&buffer[0], len) {
        return Err("Could not read printer settings".into());
    }
    set_paper(&mut buffer[0], size)?;
    let mode = buffer.as_mut_ptr();
    let merged = unsafe {
        DocumentPropertiesW(
            None,
            printer.0,
            device,
            Some(mode),
            Some(mode),
            (DM_IN_BUFFER | DM_OUT_BUFFER).0,
        )
    };
    if merged != IDOK || !valid_mode(&buffer[0], len) {
        return Err("Printer rejected page settings".into());
    }
    let dc = unsafe {
        CreateDCW(
            PCWSTR::null(),
            device,
            PCWSTR::null(),
            Some(buffer.as_ptr()),
        )
    };
    if dc.is_invalid() {
        return Err("Could not create printer device context".into());
    }
    Ok(PrinterDc(dc))
}

fn valid_mode(mode: &DEVMODEW, len: i32) -> bool {
    usize::from(mode.dmSize) >= size_of::<DEVMODEW>()
        && i32::from(mode.dmSize) + i32::from(mode.dmDriverExtra) <= len
}

// Direct and quick print use one named DC per job. No dialog or default
// printer fallback if the selected device disappears or rejects the job.
pub fn print_direct(printer: &str, path: &Path, title: &str) -> Result<bool> {
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
    let _apartment = Apartment;
    let pdf = open_pdf(path)?;
    let count = pdf.PageCount()?;
    if count == 0 {
        return Err("Empty PDF".into());
    }
    let mut renderer = None;
    let first = render(&pdf, 0, &mut renderer)?;
    let dc = direct_dc(printer, first.size)?;
    spool(dc.0, title, Layout::Direct, first, 1..count, |index| {
        render(&pdf, index, &mut renderer).map_err(|e| e.to_string())
    })
}

// Use the confirmed dialog DC for the entire job, including driver options.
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
    let first = page(pages.next().ok_or("Missing page")?)?;
    spool(d.hDC, title, Layout::Dialog, first, pages, page)
}

#[derive(Clone, Copy, PartialEq)]
enum Layout {
    Dialog,
    Direct,
}

fn spool(
    dc: HDC,
    title: &str,
    layout: Layout,
    first: Bitmap,
    pages: std::ops::Range<u32>,
    mut page: impl FnMut(u32) -> std::result::Result<Bitmap, String>,
) -> Result<bool> {
    let name = HSTRING::from(title);
    let info = DOCINFOW {
        cbSize: size_of::<DOCINFOW>() as i32,
        lpszDocName: PCWSTR(name.as_ptr()),
        ..Default::default()
    };
    // Validate the first page against the actual DC before creating a job.
    let (x, y) = paper_caps(dc);
    let (first, rect) = layout.prepare(first, x, y)?;
    if !spool_step(|| unsafe { StartDocW(dc, &info) }, "start print job")? {
        return Ok(false);
    }
    let job = Job(dc);
    if !print_page(dc, first, rect)? {
        return Ok(false);
    }
    for index in pages {
        let (next, rect) = layout.prepare(page(index)?, x, y)?;
        if !print_page(dc, next, rect)? {
            return Ok(false);
        }
    }
    if !spool_step(|| unsafe { EndDoc(dc) }, "finish print job")? {
        return Ok(false);
    }
    std::mem::forget(job);
    Ok(true)
}

// A virtual printer can show its own Save As prompt even in direct mode.
fn spool_step(call: impl FnOnce() -> i32, action: &str) -> Result<bool> {
    unsafe { SetLastError(ERROR_SUCCESS) };
    let result = call();
    if result > 0 {
        return Ok(true);
    }
    let error = unsafe { GetLastError() };
    if result == SP_USERABORT || error == ERROR_CANCELLED || error == ERROR_PRINT_CANCELLED {
        return Ok(false);
    }
    Err(format!("Could not {action} (GDI {result}, Windows {})", error.0).into())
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
// Reuse one device per job, created on the first page request.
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
    let mut bytes = Vec::new();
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
        // Mapping waits for the copy. Release the render target before
        // allocating another full BGRA page for GDI.
        drop(image);
        let pitch = map.RowPitch as usize;
        // Each mapped BGRA row may contain padding. The staging texture
        // has exactly h rows and must remain mapped until the copy ends.
        if !map.pData.is_null() && pitch >= stride {
            bytes.reserve_exact(stride * h as usize);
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
    Ok(fit(width, height, usable_w, usable_h))
}

// Center in the printable area without enlarging smaller pages.
fn fit(width: i32, height: i32, usable_w: i32, usable_h: i32) -> PageRect {
    let factor = (f64::from(usable_w) / f64::from(width))
        .min(f64::from(usable_h) / f64::from(height))
        .min(1.0);
    let w = ((f64::from(width) * factor).round() as i32).clamp(1, usable_w);
    let h = ((f64::from(height) * factor).round() as i32).clamp(1, usable_h);
    ((usable_w - w) / 2, (usable_h - h) / 2, w, h)
}

type PageRect = (i32, i32, i32, i32);

impl Layout {
    fn prepare(self, mut page: Bitmap, x: PaperAxis, y: PaperAxis) -> Result<(Bitmap, PageRect)> {
        if self == Layout::Direct {
            // A mixed-orientation PDF still has one driver DC. Compare
            // physical lengths, since horizontal and vertical DPI may differ.
            let paper_w = i64::from(x.paper) * i64::from(y.dpi);
            let paper_h = i64::from(y.paper) * i64::from(x.dpi);
            if paper_w > paper_h && page.size.Width < page.size.Height {
                page.rotate(true);
            } else if paper_w < paper_h && page.size.Width > page.size.Height {
                page.rotate(false);
            }
        }
        // The editor already scaled the PDF. With matching paper, even a
        // full-bleed background must not move or shrink the page content.
        let rect = placement(page.size, x, y)?;
        Ok((page, rect))
    }
}

impl Bitmap {
    // Rotate whole BGRA pixels without resampling. The render textures
    // have already been released before this temporary copy is needed.
    fn rotate(&mut self, clockwise: bool) {
        let w = self.w as usize;
        let h = self.h as usize;
        let mut rotated = vec![0; self.bytes.len()];
        for (i, pixel) in self.bytes.chunks_exact(4).enumerate() {
            let (x, y) = (i % w, i / w);
            let dest = if clockwise {
                x * h + (h - 1 - y)
            } else {
                (w - 1 - x) * h + y
            };
            rotated[dest * 4..dest * 4 + 4].copy_from_slice(pixel);
        }
        self.bytes = rotated;
        std::mem::swap(&mut self.w, &mut self.h);
        std::mem::swap(&mut self.size.Width, &mut self.size.Height);
    }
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

fn print_page(dc: HDC, bitmap: Bitmap, rect: (i32, i32, i32, i32)) -> Result<bool> {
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
    if !spool_step(|| unsafe { StartPage(dc) }, "start page")? {
        return Ok(false);
    }
    let draw = || unsafe {
        StretchDIBits(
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
        )
    };
    if !spool_step(draw, "draw page")? {
        return Ok(false);
    }
    spool_step(|| unsafe { EndPage(dc) }, "finish page")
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
    fn late_discovery_cannot_dispatch_or_start_another_worker() {
        use std::sync::{mpsc, Mutex};
        use std::time::Duration;
        static SLOT: printers::InFlight = Mutex::new(None);
        let (release, held) = mpsc::channel();
        let lookup = printers::query(&SLOT, true, Duration::ZERO, move || {
            held.recv().unwrap();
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

    // Single A4 page with a 2.25 pt frame. The second variant adds the
    // unpainted Helvetica space at the top left seen in issue #95.
    fn frame_pdf(space: bool) -> Result<PdfDocument> {
        use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};
        let mut page = String::from("2.25 w 56.7 44.77 481.9 739.3 re S\n");
        if space {
            page.push_str("BT /F1 12 Tf 0 841.9 Td <20> Tj ET\n");
        }
        let content = format!("<< /Length {} >>\nstream\n{page}endstream", page.len());
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Count 1 /Kids [3 0 R] >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595.3 841.9] \
             /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>",
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
            &content,
        ];
        let mut data = String::from("%PDF-1.4\n");
        let mut table = String::from("xref\n0 6\n0000000000 65535 f \n");
        for (i, object) in objects.iter().enumerate() {
            table.push_str(&format!("{:010} 00000 n \n", data.len()));
            data.push_str(&format!("{} 0 obj\n{object}\nendobj\n", i + 1));
        }
        let start = data.len();
        data.push_str(&table);
        data.push_str(&format!(
            "trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n"
        ));
        let stream = InMemoryRandomAccessStream::new()?;
        let writer = DataWriter::CreateDataWriter(&stream.GetOutputStreamAt(0)?)?;
        writer.WriteBytes(data.as_bytes())?;
        assert_eq!(writer.StoreAsync()?.get()? as usize, data.len());
        writer.DetachStream()?;
        stream.Seek(0)?;
        Ok(PdfDocument::LoadFromStreamAsync(&stream)?.get()?)
    }

    fn axis_600(paper: i32, offset: i32, trailing: i32) -> PaperAxis {
        PaperAxis {
            dpi: 600,
            paper,
            offset,
            printable: paper - offset - trailing,
        }
    }

    // Measure the middle of each stroke in physical paper coordinates.
    fn margins(page: &Bitmap, rect: PageRect, x: PaperAxis, y: PaperAxis) -> [f64; 4] {
        let (left, top, width, height) = rect;
        let (w, h) = (page.w as usize, page.h as usize);
        let dark = |col: usize, row: usize| page.bytes[(row * w + col) * 4] < 128;
        let midpoint = |length: usize, horizontal: bool, far: bool| {
            let range = if far {
                length / 2..length
            } else {
                0..length / 2
            };
            let mut n = 0i32;
            let mut sum = 0.0;
            for i in range {
                let black = if horizontal {
                    dark(i, h / 2)
                } else {
                    dark(w / 2, i)
                };
                if black {
                    n += 1;
                    sum += i as f64 + 0.5;
                }
            }
            assert!(n > 0);
            sum / f64::from(n) / length as f64
        };
        let px = |f: f64| f64::from(x.offset + left) + f * f64::from(width);
        let py = |f: f64| f64::from(y.offset + top) + f * f64::from(height);
        [
            px(midpoint(w, true, false)) * 25.4 / f64::from(x.dpi),
            py(midpoint(h, false, false)) * 25.4 / f64::from(y.dpi),
            (f64::from(x.paper) - px(midpoint(w, true, true))) * 25.4 / f64::from(x.dpi),
            (f64::from(y.paper) - py(midpoint(h, false, true))) * 25.4 / f64::from(y.dpi),
        ]
    }

    #[test]
    fn direct_a4_frame_ignores_space_at_origin_and_fits_letter() -> Result<()> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
        let _apartment = Apartment;
        let x = axis_600(4961, 84, 96);
        let y = axis_600(7016, 131, 103);
        let mut renderer = None;
        for space in [false, true] {
            let pdf = frame_pdf(space)?;
            let page = render(&pdf, 0, &mut renderer)?;
            let (page, rect) = Layout::Direct.prepare(page, x, y)?;
            assert_eq!(rect, (-84, -131, 4961, 7016));
            let actual = margins(&page, rect, x, y);
            for (mm, target) in actual.into_iter().zip([20., 20.4, 20., 15.79]) {
                assert!((mm - target).abs() <= 0.2, "{actual:?}");
            }
            let letter_x = axis_600(5100, 100, 100);
            let letter_y = axis_600(6600, 100, 100);
            let (_, (l, t, w, h)) = Layout::Direct.prepare(page, letter_x, letter_y)?;
            assert_eq!((t, h), (0, 6400));
            assert!((2 * l + w - 4900).abs() <= 1);
            assert!((f64::from(w) / f64::from(h) - 210. / 297.).abs() < 0.001);
        }
        Ok(())
    }

    #[test]
    fn named_job_requests_first_sheet_without_stale_form_fields() -> Result<()> {
        let mut mode = DEVMODEW {
            dmFields: DM_FORMNAME | DM_PAPERWIDTH | DM_PAPERLENGTH,
            ..Default::default()
        };
        mode.dmFormName[0] = 65;
        let a4 = Size {
            Width: 793.73,
            Height: 1122.53,
        };
        set_paper(&mut mode, a4)?;
        assert!(mode.dmFields.contains(DM_PAPERSIZE | DM_ORIENTATION));
        assert_eq!(mode.dmFormName[0], 0);
        let fields = unsafe { mode.Anonymous1.Anonymous1 };
        assert_eq!(fields.dmPaperSize, DMPAPER_A4 as i16);
        assert_eq!(fields.dmOrientation, DMORIENT_PORTRAIT as i16);
        let letter = Size {
            Width: 1056.,
            Height: 816.,
        };
        set_paper(&mut mode, letter)?;
        let fields = unsafe { mode.Anonymous1.Anonymous1 };
        assert_eq!(fields.dmPaperSize, DMPAPER_LETTER as i16);
        assert_eq!(fields.dmOrientation, DMORIENT_LANDSCAPE as i16);
        let custom = Size {
            Width: 384.,
            Height: 576.,
        };
        set_paper(&mut mode, custom)?;
        let fields = unsafe { mode.Anonymous1.Anonymous1 };
        assert_eq!(fields.dmPaperSize, 0);
        assert_eq!((fields.dmPaperWidth, fields.dmPaperLength), (1016, 1524));
        assert!(!mode.dmFields.contains(DM_PAPERSIZE));
        assert!(mode.dmFields.contains(DM_PAPERWIDTH | DM_PAPERLENGTH));
        assert!(set_paper(
            &mut mode,
            Size {
                Width: f32::NAN,
                ..a4
            }
        )
        .is_err());
        Ok(())
    }

    #[test]
    fn ink_outside_the_printable_area_does_not_rescale_the_page() -> Result<()> {
        let x = axis_600(5100, 100, 100);
        let y = axis_600(6600, 100, 100);
        for (col, row) in [(0usize, 50usize), (99, 50), (50, 0), (50, 99)] {
            let page = Bitmap {
                size: Size {
                    Width: 816.,
                    Height: 1056.,
                },
                w: 100,
                h: 100,
                bytes: vec![255; 40000],
            };
            let (mut page, rect) = Layout::Direct.prepare(page, x, y)?;
            assert_eq!(rect, (-100, -100, 5100, 6600));
            page.bytes[(row * 100 + col) * 4] = 0;
            let (page, rect) = Layout::Dialog.prepare(page, x, y)?;
            assert_eq!(rect, (-100, -100, 5100, 6600));
            let (_, direct) = Layout::Direct.prepare(page, x, y)?;
            assert_eq!(direct, rect);
        }
        Ok(())
    }

    #[test]
    fn mixed_orientation_rotates_pixel_rows_without_another_scale() -> Result<()> {
        let page = Bitmap {
            size: Size {
                Width: 1056.,
                Height: 816.,
            },
            w: 3,
            h: 2,
            bytes: (1..=6).flat_map(|i| [i; 4]).collect(),
        };
        let x = axis_600(5100, 0, 0);
        let y = axis_600(6600, 0, 0);
        let (page, rect) = Layout::Direct.prepare(page, x, y)?;
        assert_eq!(rect, (0, 0, 5100, 6600));
        assert_eq!((page.w, page.h), (2, 3));
        fn colors(page: &Bitmap) -> Vec<u8> {
            page.bytes.iter().step_by(4).copied().collect()
        }
        assert_eq!(colors(&page), [3, 6, 2, 5, 1, 4]);
        let (page, rect) = Layout::Direct.prepare(page, y, x)?;
        assert_eq!(rect, (0, 0, 6600, 5100));
        assert_eq!(colors(&page), [1, 2, 3, 4, 5, 6]);
        Ok(())
    }

    #[test]
    fn driver_cancellation_is_distinct_from_failure() -> Result<()> {
        assert!(spool_step(|| 1, "start")?);
        assert!(!spool_step(|| SP_USERABORT, "start")?);
        let cancel = || {
            unsafe { SetLastError(ERROR_CANCELLED) };
            -1
        };
        assert!(!spool_step(cancel, "start")?);
        assert!(spool_step(|| -1, "start").is_err());
        Ok(())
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
