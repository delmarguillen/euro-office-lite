use tauri::AppHandle;
use tauri::Manager;
use tauri_plugin_shell::ShellExt;

use crate::x2t_task::{self, convert_params_xml, params_path, write_file, FONT_CACHE_ERROR};

// A conversion to Editor.bin (8192) takes the path of an EditorInput: the copy
// prepare_editor_input checked.
pub async fn convert_file(
    app: &AppHandle,
    input: &str,
    output: &str,
    format_from: i32,
    format_to: i32,
    temp_dir: &str,
    text_options: Option<crate::text_import::TextOptions>,
    // The locale and the sheets chosen in the spreadsheet editor: only the
    // PDF export reads them.
    pdf_lcid: Option<u32>,
    pdf_sheets: x2t_task::SheetsInPdf,
) -> Result<String, String> {
    let resource_dir = app.path().resource_dir().map_err(|e| e.to_string())?;
    let binaries_dir = resource_dir.join("binaries");

    if format_to == 513 {
        let input = input.to_string();
        let output = output.to_string();
        let temp_dir = std::path::PathBuf::from(temp_dir);
        return run_pdf_job(app, binaries_dir, move |binaries_dir, exe_dir, fontdata| {
            x2t_task::convert_to_pdf(
                binaries_dir,
                exe_dir,
                &input,
                &output,
                &temp_dir,
                fontdata,
                &log_pdf,
                pdf_lcid,
                pdf_sheets,
            )
        })
        .await;
    }

    let params_path = params_path(std::path::Path::new(temp_dir), "convert");

    // Only set for CSV and TXT: x2t will not read them without an encoding
    // and, for CSV, a delimiter (exit 89), and writes with these too.
    let mut extra = text_options
        .map(|options| options.xml_elements())
        .unwrap_or_default();
    // The generation this process holds until it ends, the one its editor
    // reads; before it is ready, and for a spreadsheet, x2t scans the system
    // fonts as before.
    let font_dir = app.state::<crate::file_ops::AppState>().fonts.generation_dir();
    log_editor_bin_fonts(format_from, format_to, font_dir.as_deref());
    extra.push_str(&x2t_task::editor_bin_font_dir_xml(
        format_from,
        format_to,
        font_dir.as_deref(),
    ));

    let xml = convert_params_xml(input, output, format_to, temp_dir, &extra);
    write_file(&params_path, &xml)?;

    // The std command keeps what the shell plugin set up: the path of x2t and,
    // on Windows, CREATE_NO_WINDOW.
    let mut command: std::process::Command = x2t_command(app, &binaries_dir)?
        .current_dir(&binaries_dir)
        .args([params_path.to_string_lossy().as_ref()])
        .envs(x2t_task::convert_env(&binaries_dir))
        .into();
    // Waiting for x2t blocks, so it does not hold a thread of the async runtime.
    let run = tauri::async_runtime::spawn_blocking(move || {
        x2t_task::run_with_time_limit(&mut command, x2t_task::DOCUMENT_TIME_LIMIT)
    })
    .await
    .map_err(|e| format!("x2t task failed: {}", e))?;

    let _ = std::fs::remove_file(&params_path);

    let result = run.map_err(|error| {
        let message = x2t_stopped_error(&error.to_string());
        crate::temp_layout::append_log(&format!("[X2T] {}", message));
        message
    })?;

    if result.status.success() {
        return Ok("ok".to_string());
    }
    let stderr = String::from_utf8_lossy(&result.stderr);
    Err(conversion_error(result.status.code(), &stderr))
}

// Start of the error of an x2t run that ended without x2t's own verdict on the
// document: it did not start, ran out of time or was killed. The bridge has a
// message for it (_eoIsConverterStopped).
pub const X2T_STOPPED_ERROR: &str = "x2t-stopped";

fn x2t_stopped_error(detail: &str) -> String {
    format!("{}: {}", X2T_STOPPED_ERROR, detail)
}

// x2t ends with a small code of its own (80 to 96). A killed x2t has no code
// on Linux and macOS; one that crashed on Windows has a negative one.
fn conversion_error(code: Option<i32>, stderr: &str) -> String {
    match code {
        None => x2t_stopped_error("x2t was killed by a signal"),
        Some(code) if code < 0 => x2t_stopped_error(&format!("x2t crashed with code {:#X}", code)),
        Some(code) => format!("x2t conversion failed (exit code {}): {}", code, stderr),
    }
}

// Applies the PDF editor's changes to `source_pdf` and writes the result to
// `output`. The changes are in changes/ next to `source_pdf`.
pub async fn apply_pdf_changes(
    app: &AppHandle,
    source_pdf: &std::path::Path,
    output: &std::path::Path,
    temp_dir: &std::path::Path,
) -> Result<String, String> {
    let resource_dir = app.path().resource_dir().map_err(|e| e.to_string())?;
    let source_pdf = source_pdf.to_string_lossy().into_owned();
    let output = output.to_string_lossy().into_owned();
    let temp_dir = temp_dir.to_path_buf();
    run_pdf_job(app, resource_dir.join("binaries"), move |binaries_dir, exe_dir, fontdata| {
        x2t_task::apply_pdf_changes(
            binaries_dir,
            exe_dir,
            &source_pdf,
            &output,
            &temp_dir,
            fontdata,
            &log_pdf,
        )
    })
    .await
}

// Runs an x2t job that writes a PDF, handing it the font cache generation it
// reads: the one this instance's editor shows, or else one held for this job.
async fn run_pdf_job<F>(
    app: &AppHandle,
    binaries_dir: std::path::PathBuf,
    job: F,
) -> Result<String, String>
where
    F: FnOnce(&std::path::Path, Option<&std::path::Path>, &std::path::Path) -> Result<String, String>
        + Send
        + 'static,
{
    let (font_root, instance_id, fonts) = {
        let state = app.state::<crate::file_ops::AppState>();
        (state.font_root.clone(), state.instance.id.clone(), state.fonts.clone())
    };
    let exe_dir = crate::app_exe_dir();
    // Building the font cache can wait up to FONT_CACHE_WAIT and x2t takes
    // seconds: neither should hold a thread of the async runtime.
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(fontdata) = fonts.generation_dir() {
            return job(&binaries_dir, exe_dir.as_deref(), &fontdata);
        }
        let generation = ensure_pdf_font_cache(
            &font_root,
            &instance_id,
            |fontdata: &std::path::Path| crate::generate_fonts(fontdata, &binaries_dir),
            crate::FONT_CACHE_WAIT,
            crate::FONT_CACHE_POLL,
        )?;
        job(&binaries_dir, exe_dir.as_deref(), generation.dir())
    })
    .await
    .map_err(|e| format!("PDF conversion task failed: {}", e))?
}

// Windows and Linux run the same x2t as the PDF export, the one in binaries/
// (see x2t_task::find_x2t); macOS keeps the sidecar.
#[cfg(not(target_os = "macos"))]
fn x2t_command(
    app: &AppHandle,
    binaries_dir: &std::path::Path,
) -> Result<tauri_plugin_shell::process::Command, String> {
    let binaries_dir = x2t_task::strip_extended_prefix(binaries_dir);
    let exe_dir = crate::app_exe_dir();
    let x2t = x2t_task::find_x2t(&binaries_dir, exe_dir.as_deref())?;
    Ok(app.shell().command(x2t))
}

#[cfg(target_os = "macos")]
fn x2t_command(
    app: &AppHandle,
    _binaries_dir: &std::path::Path,
) -> Result<tauri_plugin_shell::process::Command, String> {
    app.shell().sidecar("x2t").map_err(|e| e.to_string())
}

fn log_pdf(msg: &str) {
    crate::temp_layout::append_log(&format!("[PDF] {}", msg));
}

fn log_editor_bin_fonts(format_from: i32, format_to: i32, font_dir: Option<&std::path::Path>) {
    if format_to != x2t_task::EDITOR_BIN_FORMAT {
        return;
    }
    let source = editor_bin_fonts_source(format_from, font_dir);
    crate::temp_layout::append_log(&format!("[X2T] Editor.bin fonts={}", source));
}

// The same choice as x2t_task::editor_bin_font_dir_xml, in words.
fn editor_bin_fonts_source(format_from: i32, font_dir: Option<&std::path::Path>) -> &'static str {
    if x2t_task::is_spreadsheet_format(format_from) {
        return "system fonts (spreadsheet)";
    }
    if font_dir.is_none() {
        return "system fonts (no font cache yet)";
    }
    "font cache"
}

// Without the font cache x2t still exits 0 but the PDF loses its text: the font
// list bundled with the app has no font selection table, and the renderer
// needs one. So a missing cache is built here, and without it there is no PDF.
fn ensure_pdf_font_cache(
    font_root: &std::path::Path,
    instance_id: &str,
    generate: impl FnOnce(&std::path::Path) -> bool,
    wait: std::time::Duration,
    poll: std::time::Duration,
) -> Result<crate::temp_layout::FontGeneration, String> {
    if let Some(generation) = crate::temp_layout::current_font_generation(font_root) {
        return Ok(generation);
    }
    log_pdf("font cache missing, building it before the export");
    let outcome =
        crate::temp_layout::ensure_font_cache(font_root, instance_id, generate, wait, poll);
    use crate::temp_layout::FontCache;
    match outcome {
        FontCache::Ready(generation)
        | FontCache::Generated(generation)
        | FontCache::GeneratedByOther(generation) => {
            log_pdf(&format!("font cache ready: {:?}", generation));
            Ok(generation)
        }
        failed => {
            let error = format!(
                "{}: the font cache could not be built ({:?})",
                FONT_CACHE_ERROR, failed
            );
            log_pdf(&error);
            Err(error)
        }
    }
}

// What x2t converts to Editor.bin when a document is opened or inserted: a copy
// in the instance's folder, made from one read of the user's file. The checks
// read that copy, and x2t reads the same bytes. Every copy is removed when this
// is dropped, whether the conversion worked or not.
pub struct EditorInput {
    copies: Vec<std::path::PathBuf>,
    // The options x2t reads a TXT or CSV copy with.
    pub options: Option<crate::text_import::TextOptions>,
}

impl EditorInput {
    // The last copy made: an OOXML package's root targets are rewritten, and an
    // ODF package's references emptied, in a copy of the one before.
    pub fn path(&self) -> &std::path::Path {
        self.copies.last().expect("an EditorInput holds at least one copy")
    }
}

impl Drop for EditorInput {
    fn drop(&mut self) {
        for copy in &self.copies {
            let _ = std::fs::remove_file(copy);
        }
    }
}

// The TXT and CSV copy (text_import::prepare_read_copy) is already one; every
// other document gets a copy of its own. The copy goes in `work_dir`.
pub fn prepare_editor_input(
    source: &std::path::Path,
    work_dir: &std::path::Path,
    text_kind: Option<crate::text_import::TextKind>,
    text_options: Option<crate::text_import::TextOptions>,
) -> Result<EditorInput, String> {
    let places = CopyPlaces { work_dir, spill: None, volume: &volume_of };
    prepare_editor_input_in(source, &places, text_kind, text_options)
}

// Where the copy of an EditorInput may go. x2t always works in `work_dir`;
// the copy goes in `spill` (a folder in the user's cache) when the file
// system of `work_dir` has no room for both.
pub struct CopyPlaces<'a> {
    pub work_dir: &'a std::path::Path,
    pub spill: Option<Spill<'a>>,
    // The file system of a folder, None when that cannot be told.
    pub volume: &'a (dyn Fn(&std::path::Path) -> Option<Volume> + Sync),
}

// A folder for one conversion's copy in the user's cache: the instance's
// folder for read copies, or a folder directly inside it.
pub struct Spill<'a> {
    pub read_copies: &'a crate::temp_layout::ReadCopies,
    pub dir: &'a std::path::Path,
}

impl<'a> Spill<'a> {
    pub fn in_instance_dir(read_copies: &'a crate::temp_layout::ReadCopies) -> Spill<'a> {
        Spill { read_copies, dir: read_copies.dir() }
    }
}

// The file system a folder is on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volume {
    // The same for two folders on one file system: st_dev, or on Windows the
    // volume's serial number.
    pub device: u64,
    // Bytes free for this user.
    pub free: u64,
}

pub fn prepare_editor_input_in(
    source: &std::path::Path,
    places: &CopyPlaces,
    text_kind: Option<crate::text_import::TextKind>,
    text_options: Option<crate::text_import::TextOptions>,
) -> Result<EditorInput, String> {
    // Nothing is copied under an extension the app does not convert.
    if !x2t_task::is_converted_extension(source) {
        return Err(not_valid_error(source));
    }
    // x2t refuses an empty file with exit 88, which does not say why.
    if x2t_task::is_empty_file(source) {
        return Err(EMPTY_FILE_ERROR.to_string());
    }
    let copy_dir = copy_dir_for(source, places, text_kind.is_some())?;
    let mut input = read_copy(source, &copy_dir, text_kind, text_options)?;
    let mut content = x2t_task::ContentSample::read(input.path()).map_err(|e| e.to_string())?;
    // The checks below read the copy x2t reads.
    if let Some(root_copy) = crate::package_relationships::root_targets_copy(input.path(), &content, &copy_dir) {
        input.copies.push(root_copy);
        content = x2t_task::ContentSample::read(input.path()).map_err(|e| e.to_string())?;
    }
    let copy = input.path().to_path_buf();
    if check_container_content(&copy, &content)? == PackageFilters::Skipped {
        return Ok(input);
    }
    if let Some(package_copy) = package_images_copy(&copy, &content, &copy_dir)? {
        input.copies.push(package_copy);
    }
    Ok(input)
}

// A TXT or CSV copy is at most UTF-32: up to four bytes for each byte of the file.
const TEXT_COPY_FACTOR: u64 = 4;

fn copy_dir_for(
    source: &std::path::Path,
    places: &CopyPlaces,
    is_text: bool,
) -> Result<std::path::PathBuf, String> {
    let source_len = std::fs::metadata(source)
        .map_err(|e| format!("read copy: {}", e))?
        .len();
    let copy_len = match is_text {
        true => source_len.saturating_mul(TEXT_COPY_FACTOR),
        false => source_len,
    };
    // What x2t unpacks and writes is taken to be about the size of the file.
    let copy_dir = choose_copy_dir(copy_len, source_len, places)?;
    if copy_dir != places.work_dir {
        log_spilled_copy(copy_len, &copy_dir);
    }
    Ok(copy_dir)
}

fn log_spilled_copy(copy_len: u64, copy_dir: &std::path::Path) {
    crate::temp_layout::append_log(&format!(
        "[OPEN] read copy of {} bytes in {}: no room in the temp folder",
        copy_len,
        copy_dir.display()
    ));
}

// The work folder when its file system holds the copy and x2t's work, or when
// that cannot be told; else the spill folder when it holds the copy and the
// work folder still holds x2t's work. Err when neither does: nothing is
// written.
pub fn choose_copy_dir(
    copy_len: u64,
    x2t_work: u64,
    places: &CopyPlaces,
) -> Result<std::path::PathBuf, String> {
    let work_dir = places.work_dir.to_path_buf();
    let Some(work) = (places.volume)(places.work_dir) else {
        return Ok(work_dir);
    };
    let both = copy_len.saturating_add(x2t_work);
    if work.free >= both {
        return Ok(work_dir);
    }
    if let Some(spill_dir) = usable_spill_dir(copy_len, x2t_work, work, places) {
        return Ok(spill_dir);
    }
    Err(no_space_error(both, places.work_dir))
}

fn usable_spill_dir(
    copy_len: u64,
    x2t_work: u64,
    work: Volume,
    places: &CopyPlaces,
) -> Option<std::path::PathBuf> {
    let spill = places.spill.as_ref()?;
    let cache = (places.volume)(spill.dir)?;
    if work.free < x2t_work {
        return None;
    }
    // On one file system the copy and x2t's work come out of the same space.
    let needed = match cache.device == work.device {
        true => copy_len.saturating_add(x2t_work),
        false => copy_len,
    };
    if cache.free < needed {
        return None;
    }
    spill.read_copies.make_private(spill.dir).ok()?;
    Some(spill.dir.to_path_buf())
}

pub const NO_SPACE_ERROR: &str = "Not enough free space to open this file";

fn no_space_error(needed: u64, dir: &std::path::Path) -> String {
    let megabytes = needed.div_ceil(1_000_000);
    format!(
        "{}: it needs about {} MB in {}",
        NO_SPACE_ERROR,
        megabytes,
        dir.display()
    )
}

// The file system of `dir`, or of the nearest folder above it that exists,
// with the space statvfs reports for this user.
#[cfg(unix)]
pub fn volume_of(dir: &std::path::Path) -> Option<Volume> {
    use std::os::unix::fs::MetadataExt;
    let existing = dir.ancestors().find(|folder| folder.exists())?;
    let device = std::fs::metadata(existing).ok()?.dev();
    let free = statvfs_free(existing)?;
    Some(Volume { device, free })
}

#[cfg(unix)]
fn statvfs_free(dir: &std::path::Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(path.as_ptr(), &mut stats) } != 0 {
        return None;
    }
    Some((stats.f_bavail as u64).saturating_mul(stats.f_frsize as u64))
}

// The volume of `dir`, or of the nearest folder above it that exists, with the
// space Windows reports free for this user (disk quotas included). The device
// is the volume's serial number.
#[cfg(windows)]
pub fn volume_of(dir: &std::path::Path) -> Option<Volume> {
    let existing = dir.ancestors().find(|folder| folder.exists())?;
    let root = windows_volume::root_of(existing)?;
    let device = windows_volume::serial_number(&root)?;
    let free = windows_volume::free_for_caller(&root)?;
    Some(Volume { device: u64::from(device), free })
}

#[cfg(not(any(unix, windows)))]
pub fn volume_of(_dir: &std::path::Path) -> Option<Volume> {
    None
}

// kernel32 calls behind volume_of. Each gives None when Windows refuses.
#[cfg(windows)]
mod windows_volume {
    use std::os::windows::ffi::OsStrExt;

    const MAX_PATH: usize = 260;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetVolumePathNameW(file_name: *const u16, volume_path_name: *mut u16, buffer_length: u32) -> i32;
        fn GetVolumeInformationW(
            root_path_name: *const u16,
            volume_name_buffer: *mut u16,
            volume_name_size: u32,
            volume_serial_number: *mut u32,
            maximum_component_length: *mut u32,
            file_system_flags: *mut u32,
            file_system_name_buffer: *mut u16,
            file_system_name_size: u32,
        ) -> i32;
        fn GetDiskFreeSpaceExW(
            directory_name: *const u16,
            free_bytes_available_to_caller: *mut u64,
            total_number_of_bytes: *mut u64,
            total_number_of_free_bytes: *mut u64,
        ) -> i32;
    }

    // `path` as a NUL-terminated UTF-16 string; None when it holds a NUL,
    // which would cut it short.
    fn wide(path: &std::ffi::OsStr) -> Option<Vec<u16>> {
        let mut units: Vec<u16> = path.encode_wide().collect();
        if units.contains(&0) {
            return None;
        }
        units.push(0);
        Some(units)
    }

    // The root of the volume `path` is on, with its trailing backslash: "C:\",
    // a mount folder, "\\server\share\" or "\\?\C:\".
    pub fn root_of(path: &std::path::Path) -> Option<Vec<u16>> {
        let path = wide(path.as_os_str())?;
        // A relative path is made absolute, so it may grow by a current folder.
        let mut root = vec![0u16; path.len() + MAX_PATH];
        let length = u32::try_from(root.len()).ok()?;
        if unsafe { GetVolumePathNameW(path.as_ptr(), root.as_mut_ptr(), length) } == 0 {
            return None;
        }
        let end = root.iter().position(|unit| *unit == 0)?;
        root.truncate(end + 1);
        Some(root)
    }

    pub fn serial_number(root: &[u16]) -> Option<u32> {
        use std::ptr::null_mut;
        let mut serial = 0u32;
        let read = unsafe {
            GetVolumeInformationW(root.as_ptr(), null_mut(), 0, &mut serial, null_mut(), null_mut(), null_mut(), 0)
        };
        if read == 0 {
            return None;
        }
        Some(serial)
    }

    // lpFreeBytesAvailableToCaller: what this user may still write there.
    pub fn free_for_caller(root: &[u16]) -> Option<u64> {
        use std::ptr::null_mut;
        let mut free = 0u64;
        if unsafe { GetDiskFreeSpaceExW(root.as_ptr(), &mut free, null_mut(), null_mut()) } == 0 {
            return None;
        }
        Some(free)
    }
}

fn read_copy(
    source: &std::path::Path,
    work_dir: &std::path::Path,
    text_kind: Option<crate::text_import::TextKind>,
    text_options: Option<crate::text_import::TextOptions>,
) -> Result<EditorInput, String> {
    let text_copy = crate::text_import::prepare_read_copy(source, work_dir, text_kind, text_options)
        .map_err(read_copy_error)?;
    if let Some(copy) = text_copy {
        return Ok(EditorInput { copies: vec![copy.path], options: Some(copy.options) });
    }
    let copy = crate::text_import::document_read_copy(source, work_dir)
        .map_err(|e| format!("read copy: {}", e))?;
    Ok(EditorInput { copies: vec![copy], options: None })
}

// The error of a file of 0 bytes that no blank template stands in for. The
// bridge has a message for it (_eoOpenErrorText).
pub const EMPTY_FILE_ERROR: &str = "empty-file";

// Start of the error of a TXT or CSV that is not opened because x2t would not
// read the text it holds: text that is not valid in its encoding, a NUL, a
// text x2t would read as another format from any copy, or one it did read as
// another kind of document.
// The bridge has a message for it (_eoOpenErrorText).
pub const TEXT_NOT_READABLE_ERROR: &str = "text-not-readable";

// The same for a TXT with characters outside the BMP, where x2t loses them.
pub const TEXT_OUTSIDE_BMP_ERROR: &str = "text-outside-bmp";

// text_import refuses a text with InvalidData; anything else is a failed read
// or write of the copy.
fn read_copy_error(error: std::io::Error) -> String {
    if crate::text_import::is_txt_outside_the_bmp(&error) {
        return format!("{}: {}", TEXT_OUTSIDE_BMP_ERROR, error);
    }
    if error.kind() == std::io::ErrorKind::InvalidData {
        return format!("{}: {}", TEXT_NOT_READABLE_ERROR, error);
    }
    format!("read copy: {}", error)
}

// The first bytes of the Editor.bin x2t writes for the document editor and for
// the spreadsheet editor.
const DOCUMENT_EDITOR_BIN: &[u8] = b"DOCY";
const SPREADSHEET_EDITOR_BIN: &[u8] = b"XLSY";

// x2t picks what a file is from its bytes and can exit with 0 after reading a
// TXT as a sheet or a CSV as a document. Such an Editor.bin does not hold the
// text, and saving it would replace the file.
pub fn check_text_editor_bin(
    kind: crate::text_import::TextKind,
    editor_bin: &std::path::Path,
) -> Result<(), String> {
    use crate::text_import::TextKind;
    use std::io::Read;
    let (expected, read_as) = match kind {
        TextKind::Txt => (DOCUMENT_EDITOR_BIN, "x2t did not read the TXT as a text document"),
        TextKind::Csv => (SPREADSHEET_EDITOR_BIN, "x2t did not read the CSV as a spreadsheet"),
    };
    let file = std::fs::File::open(editor_bin).map_err(|e| e.to_string())?;
    let mut start = Vec::new();
    file.take(expected.len() as u64)
        .read_to_end(&mut start)
        .map_err(|e| e.to_string())?;
    if start == expected {
        return Ok(());
    }
    Err(format!("{}: {}", TEXT_NOT_READABLE_ERROR, read_as))
}

// The copy x2t reads an ODF package from when one of its picture references has
// been emptied, or None to read the one it was given.
fn package_images_copy(
    path: &std::path::Path,
    content: &x2t_task::ContentSample,
    temp_dir: &std::path::Path,
) -> Result<Option<std::path::PathBuf>, String> {
    use crate::odf_links::PackageImages;
    match crate::odf_links::prepare(path, content, temp_dir) {
        PackageImages::Unchanged => Ok(None),
        PackageImages::Copy(copy) => Ok(Some(copy)),
        PackageImages::NotAllowed => Err(not_valid_error(path)),
        PackageImages::TooManyCells => Err("ods-cell-limit".to_string()),
    }
}

// What open_file and convert_for_insert reject an OOXML document with a
// password with, before x2t. The bridge shows the generic message of a failed
// open (_eoShowOpenError) or insert (_eoShowInsertError) for it.
const PASSWORD_ERROR: &str = "This file has a password";

fn not_valid_error(path: &std::path::Path) -> String {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
    format!("This file is not a valid .{}", ext.to_lowercase())
}

// Whether the package checks (package_relationships, odf_links) apply to a
// file the content check accepts.
#[derive(Debug, PartialEq)]
enum PackageFilters {
    Applied,
    // A Word, Excel or PowerPoint 97-2003 document: x2t converts it as one and
    // never opens it as a package, whatever documents its streams hold.
    Skipped,
}

// Opening and inserting convert the user's file to Editor.bin (8192); this runs
// on the copy x2t reads, before x2t is launched for them.
fn check_container_content(
    path: &std::path::Path,
    content: &x2t_task::ContentSample,
) -> Result<PackageFilters, String> {
    if !x2t_task::content_matches_extension(path, content) {
        return Err(not_valid_error(path));
    }
    if check_cfb_directory(path)?.is_some() {
        return Ok(PackageFilters::Skipped);
    }
    if opens_if_it_starts_like_a_zip(path, &content.head)
        && crate::package_relationships::relationships_are_allowed(path, content)
        && crate::package_family::matches_extension(path, content)
        && crate::content_parts::are_whole(path, content)
    {
        return Ok(PackageFilters::Applied);
    }
    Err(not_valid_error(path))
}

// A CFB whose directory cannot be read whole is not valid, whatever its
// extension. An OOXML document with a password, a CFB with EncryptionInfo and
// EncryptedPackage at its root, gets the password error: x2t opens one without
// being given a password when it has Excel's default one
// (OfficeCryptReader/source/ECMACryptFile.cpp:973), and then converts the
// package inside whatever the extension (X2tConverter/src/lib/crypt.h:57-133);
// with any other password it fails with exit 90. Refusing it here treats it the
// same whichever password it has. Any other readable CFB gives the binary
// format x2t takes it for, if any.
fn check_cfb_directory(
    path: &std::path::Path,
) -> Result<Option<crate::cfb_directory::BinaryFormat>, String> {
    use crate::cfb_directory::CfbDirectory;
    match crate::cfb_directory::read(path) {
        CfbDirectory::NotCfb => Ok(None),
        CfbDirectory::Readable { holds_encrypted_package: true, .. } => Err(PASSWORD_ERROR.to_string()),
        CfbDirectory::Readable { holds_encrypted_package: false, binary_format } => Ok(binary_format),
        CfbDirectory::Unreadable => Err(not_valid_error(path)),
    }
}

// x2t picks the format of a file that starts like a ZIP but does not open as
// one from the rest of its bytes.
fn opens_if_it_starts_like_a_zip(path: &std::path::Path, head: &[u8]) -> bool {
    if !head.starts_with(b"PK\x03\x04") {
        return true;
    }
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    zip::ZipArchive::new(file).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::x2t_task::pdf_font_list;

    const WAIT: std::time::Duration = std::time::Duration::from_secs(5);
    const POLL: std::time::Duration = std::time::Duration::from_millis(10);

    fn scratch_root() -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "eo-converter-test-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn content_check(name: &str, content: &[u8]) -> Result<(), String> {
        let path = scratch_root().join(name);
        std::fs::write(&path, content).unwrap();
        check_container_content(&path, &x2t_task::ContentSample::read(&path).unwrap()).map(|_| ())
    }

    fn zip_with(name: &str, content: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        writer.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        writer.write_all(content).unwrap();
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn a_file_that_starts_like_a_zip_but_does_not_open_as_one_is_refused() {
        let mut broken = b"PK\x03\x04".to_vec();
        broken.extend_from_slice(&[0u8; 60]);
        broken.extend_from_slice(b"<html><body>text</body></html>");
        for name in ["broken.docx", "broken.odt", "broken.xlsb", "broken.doc"] {
            assert!(content_check(name, &broken).is_err(), "{name}");
        }
        assert_eq!(content_check("whole.docx", &zip_with("word/document.xml", b"<w:document/>")), Ok(()));
    }

    #[test]
    fn an_rtf_or_a_flat_odf_followed_by_a_zip_is_refused() {
        let package = zip_with("[Content_Types].xml", b"<Types/>");
        let starts: [(&str, &[u8]); 2] = [
            ("joined.rtf", b"{\\rtf1\\ansi Some text\\par}\n"),
            ("joined.fodt", b"<?xml version=\"1.0\"?><office:document office:version=\"1.3\"></office:document>\n"),
        ];
        for (name, start) in starts {
            assert_eq!(content_check(name, start), Ok(()), "{name}");
            let mut joined = start.to_vec();
            joined.extend_from_slice(&package);
            assert!(content_check(name, &joined).is_err(), "{name}");
        }
    }

    #[test]
    fn a_word_97_doc_holding_a_zip_is_accepted() {
        let mut doc = include_bytes!("../../tests/fixtures/word97.doc").to_vec();
        doc.extend_from_slice(&zip_with("embedded.xml", b"<a/>"));
        assert_eq!(content_check("embedded.doc", &doc), Ok(()));
    }

    #[test]
    fn a_text_file_named_doc_or_fodt_is_refused_before_x2t() {
        let text = b"Hello, this is plain text.\n";
        assert_eq!(
            content_check("fake.doc", text),
            Err("This file is not a valid .doc".to_string())
        );
        assert_eq!(
            content_check("fake.FODT", text),
            Err("This file is not a valid .fodt".to_string())
        );
    }

    #[test]
    fn a_flat_odf_after_a_bom_and_blank_lines_is_accepted() {
        let mut content = b"\xEF\xBB\xBF".to_vec();
        content.extend_from_slice(&[b'\n'; 40]);
        content.extend_from_slice(b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<office:document/>");
        assert_eq!(content_check("flat.fodt", &content), Ok(()));
    }

    #[test]
    fn a_package_with_a_local_image_link_is_refused_before_x2t() {
        use std::io::Write;
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        writer.start_file("word/_rels/document.xml.rels", options).unwrap();
        writer
            .write_all(
                b"<Relationships><Relationship Id=\"r\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"/a/b.png\" TargetMode=\"External\"/></Relationships>",
            )
            .unwrap();
        let bytes = writer.finish().unwrap().into_inner();
        assert_eq!(
            content_check("linked.docx", &bytes),
            Err("This file is not a valid .docx".to_string())
        );
    }

    fn zip_of(parts: &[(&str, &[u8])]) -> Vec<u8> {
        use std::io::Write;
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, content) in parts {
            writer.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            writer.write_all(content).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    // The extensions that take a ZIP, by the editor the window opens for them.
    const WORD_EXTENSIONS: [&str; 7] = ["docx", "docm", "dotx", "dotm", "odt", "ott", "doc"];
    const CELL_EXTENSIONS: [&str; 8] = ["xlsx", "xlsm", "xltx", "xltm", "xlsb", "ods", "ots", "xls"];
    const SLIDE_EXTENSIONS: [&str; 9] = ["pptx", "pptm", "potx", "potm", "ppsx", "ppsm", "odp", "otp", "ppt"];

    const ZIP_FAMILIES: [&[&str]; 3] = [&WORD_EXTENSIONS, &CELL_EXTENSIONS, &SLIDE_EXTENSIONS];

    fn zip_extensions() -> Vec<&'static str> {
        ZIP_FAMILIES.concat()
    }

    // The extensions of the editor that opens `ext`.
    fn family_of(ext: &str) -> &'static [&'static str] {
        ZIP_FAMILIES.into_iter().find(|family| family.contains(&ext)).unwrap()
    }

    // The package passes under every extension of `family` and is not valid
    // under any other extension that takes a ZIP.
    fn assert_opens_only_under(family: &[&str], package: &[u8], what: &str) {
        for ext in zip_extensions() {
            let name = format!("renamed.{ext}");
            let expected = match family.contains(&ext) {
                true => Ok(()),
                false => Err(not_valid_error(std::path::Path::new(&name))),
            };
            assert_eq!(content_check(&name, package), expected, "{what} as {name}");
        }
    }

    const CONTENT_TYPES: &str = "[Content_Types].xml";
    const OOXML: &str = "application/vnd.openxmlformats-officedocument.";
    const XLSX_MAIN: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml";
    const DOCX_MAIN: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";

    fn content_types(main_types: &[&str]) -> Vec<u8> {
        let overrides: String = main_types
            .iter()
            .map(|main_type| format!("<Override PartName=\"/main.xml\" ContentType=\"{main_type}\"/>"))
            .collect();
        format!("<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">{overrides}</Types>").into_bytes()
    }

    const ROOT_RELS: &[u8] = b"<Relationships><Relationship Id=\"rId1\" Target=\"main.xml\" \
        Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\"/></Relationships>";
    // The main part of an OOXML package, with the relationship that names it.
    const MAIN_PART: [(&str, &[u8]); 2] = [("_rels/.rels", ROOT_RELS), ("main.xml", b"<main/>")];
    // The part an ODF package keeps its content in.
    const ODF_CONTENT: (&str, &[u8]) = ("content.xml", b"<content/>");

    // An OOXML package as x2t tells one: [Content_Types].xml with the content
    // type of the main part, and a main part.
    fn ooxml_package(main_type: &str) -> Vec<u8> {
        ooxml_package_of(&[main_type])
    }

    fn ooxml_package_of(main_types: &[&str]) -> Vec<u8> {
        let types = content_types(main_types);
        zip_of(&[(CONTENT_TYPES, &types), MAIN_PART[0], MAIN_PART[1]])
    }

    // An ODF package as x2t tells one: the mimetype part, and its content.
    fn odf_package(mimetype: &str) -> Vec<u8> {
        zip_of(&[("mimetype", mimetype.as_bytes()), ODF_CONTENT])
    }

    #[test]
    fn oversized_odf_sheets_are_refused_before_conversion_and_leave_no_copy() {
        let body = br#"<?xml version="1.0" encoding="UTF-8"?>
            <office:document xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" office:mimetype="application/vnd.oasis.opendocument.spreadsheet"><office:body><office:spreadsheet><table:table>
            <table:table-row table:number-rows-repeated="1048576"><table:table-cell table:number-columns-repeated="16384" office:value="7"/></table:table-row>
            </table:table></office:spreadsheet></office:body></office:document>"#;
        let package = zip_of(&[("mimetype", b"application/vnd.oasis.opendocument.spreadsheet"), ("content.xml", body)]);
        for name in ["dense.ODS", "dense.ots", "renamed.xlsx", "dense.fods"] {
            let bytes: &[u8] = if name.ends_with(".fods") { body } else { &package };
            let (original, work_dir) = original_and_work_dir(name, bytes);
            let result = prepare_editor_input(&original, &work_dir, None, None);
            assert_eq!(result.err().as_deref(), Some("ods-cell-limit"), "{name}");
            assert_eq!(std::fs::read(original).unwrap(), bytes);
            assert_eq!(files_in(&work_dir), 0);
        }
    }

    // The harness case docx-xlsx-content.
    #[test]
    fn a_workbook_named_docx_is_refused_before_x2t_and_leaves_no_copy() {
        let workbook = ooxml_package(XLSX_MAIN);
        let (original, work_dir) = original_and_work_dir("sheet-inside.docx", &workbook);

        let refused = prepare_editor_input(&original, &work_dir, None, None);

        assert_eq!(refused.err(), Some("This file is not a valid .docx".to_string()));
        assert_eq!(files_in(&work_dir), 0);
        assert_eq!(content_check("sheet-inside.xlsx", &workbook), Ok(()));
    }

    // The harness cases docx-document-cut, docx-document-text and
    // docx-document-missing.
    #[test]
    fn a_document_whose_main_part_x2t_cannot_read_whole_is_refused_before_x2t_and_leaves_no_copy() {
        let types = content_types(&[DOCX_MAIN]);
        let damaged: [(&str, Vec<(&str, &[u8])>); 3] = [
            ("cut", vec![(CONTENT_TYPES, &types), MAIN_PART[0], ("main.xml", b"<main><p>Paragraph 0</p><p>Parag")]),
            ("plain text", vec![(CONTENT_TYPES, &types), MAIN_PART[0], ("main.xml", b"Paragraph 0\n")]),
            ("missing", vec![(CONTENT_TYPES, &types), MAIN_PART[0]]),
        ];
        for (what, parts) in damaged {
            let (original, work_dir) = original_and_work_dir("damaged.docx", &zip_of(&parts));

            let refused = prepare_editor_input(&original, &work_dir, None, None);

            assert_eq!(refused.err(), Some("This file is not a valid .docx".to_string()), "{what}");
            assert_eq!(files_in(&work_dir), 0, "{what}");
        }
    }

    // The harness case docx-empty.
    #[test]
    fn a_document_with_no_text_passes_the_content_check() {
        let empty = zip_of(&[(CONTENT_TYPES, &content_types(&[DOCX_MAIN])), MAIN_PART[0], ("main.xml", b"<main><body/></main>")]);
        assert_eq!(content_check("empty.docx", &empty), Ok(()));
    }

    #[test]
    fn an_ooxml_package_opens_only_under_the_extensions_of_its_editor() {
        let word = ["wordprocessingml.document", "wordprocessingml.template"];
        let cell = ["spreadsheetml.sheet", "spreadsheetml.template"];
        let slide = ["presentationml.presentation", "presentationml.slideshow", "presentationml.template"];
        for (family, kinds) in [(&WORD_EXTENSIONS[..], &word[..]), (&CELL_EXTENSIONS[..], &cell[..]), (&SLIDE_EXTENSIONS[..], &slide[..])] {
            for kind in kinds {
                let main_type = format!("{OOXML}{kind}.main+xml");
                assert_opens_only_under(family, &ooxml_package(&main_type), &main_type);
            }
        }
    }

    #[test]
    fn an_ooxml_package_with_macros_or_a_form_opens_only_under_the_extensions_of_its_editor() {
        let word = [
            "application/vnd.ms-word.document.macroEnabled.main+xml",
            "application/vnd.ms-word.template.macroEnabledTemplate.main+xml",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document.oform",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document.docxf",
        ];
        let cell = [
            "application/vnd.ms-excel.sheet.macroEnabled.main+xml",
            "application/vnd.ms-excel.template.macroEnabled.main+xml",
            "application/vnd.ms-excel.sheet.binary.macroEnabled.main",
        ];
        let slide = [
            "application/vnd.ms-powerpoint.presentation.macroEnabled.main+xml",
            "application/vnd.ms-powerpoint.slideshow.macroEnabled.main+xml",
            "application/vnd.ms-powerpoint.template.macroEnabled.main+xml",
        ];
        for (family, main_types) in [(&WORD_EXTENSIONS[..], &word[..]), (&CELL_EXTENSIONS[..], &cell[..]), (&SLIDE_EXTENSIONS[..], &slide[..])] {
            for main_type in main_types {
                assert_opens_only_under(family, &ooxml_package(main_type), main_type);
            }
        }
    }

    #[test]
    fn an_odf_package_opens_only_under_the_extensions_of_its_editor() {
        for (family, kind) in [(&WORD_EXTENSIONS[..], "text"), (&CELL_EXTENSIONS[..], "spreadsheet"), (&SLIDE_EXTENSIONS[..], "presentation")] {
            for suffix in ["", "-template"] {
                let mimetype = format!("application/vnd.oasis.opendocument.{kind}{suffix}");
                assert_opens_only_under(family, &odf_package(&mimetype), &mimetype);
            }
        }
    }

    // x2t converts a drawing as a presentation and an EPUB as a text document.
    #[test]
    fn a_package_with_another_mimetype_x2t_looks_for_opens_only_under_the_extensions_of_its_editor() {
        let mimetypes = [
            (&WORD_EXTENSIONS[..], "application/vnd.sun.xml.writer"),
            (&CELL_EXTENSIONS[..], "application/vnd.sun.xml.calc"),
            (&SLIDE_EXTENSIONS[..], "application/vnd.sun.xml.impress"),
            (&SLIDE_EXTENSIONS[..], "application/vnd.oasis.opendocument.graphics"),
            (&WORD_EXTENSIONS[..], "application/epub+zip"),
        ];
        for (family, mimetype) in mimetypes {
            assert_opens_only_under(family, &odf_package(mimetype), mimetype);
        }
    }

    // The files of a folder of the repository that are a ZIP under an
    // extension that takes one, each with its content.
    fn packages_in(folder: &str) -> Vec<(std::path::PathBuf, Vec<u8>)> {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(folder);
        let files = std::fs::read_dir(&folder).unwrap().map(|entry| entry.unwrap().path());
        files
            .filter(|file| zip_extensions().contains(&extension_of(file)))
            .map(|file| (file.clone(), std::fs::read(&file).unwrap()))
            .filter(|(_, content)| content.starts_with(b"PK\x03\x04"))
            .collect()
    }

    fn extension_of(file: &std::path::Path) -> &str {
        file.extension().and_then(|ext| ext.to_str()).unwrap_or_default()
    }

    // The documents LibreOffice exported for the corpus and the blank ones a
    // new document starts from.
    #[test]
    fn the_documents_of_the_repository_open_only_under_the_extensions_of_their_editor() {
        let documents = [packages_in("../tests/corpus"), packages_in("templates")].concat();
        assert!(documents.len() >= 19, "{}", documents.len());
        for (document, content) in documents {
            let family = family_of(extension_of(&document));
            assert_opens_only_under(family, &content, &document.display().to_string());
        }
    }

    // x2t converts as its extension says a package whose [Content_Types].xml
    // and mimetype tell it nothing.
    #[test]
    fn a_package_is_of_another_editor_only_by_the_parts_x2t_tells_it_from() {
        let untold: [(&str, Vec<u8>); 5] = [
            ("the main part alone", zip_with("xl/workbook.xml", b"<workbook/>")),
            ("a content type x2t does not look for", ooxml_package("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")),
            ("the part under a name in lower case", zip_with("[content_types].xml", &content_types(&[XLSX_MAIN]))),
            ("a mimetype x2t does not look for", odf_package("application/vnd.oasis.opendocument.chart")),
            ("a mimetype part in a folder", zip_with("sub/mimetype", b"application/vnd.oasis.opendocument.spreadsheet")),
        ];
        for (what, package) in untold {
            assert_eq!(content_check("untold.docx", &package), Ok(()), "{what}");
        }
        assert_eq!(
            content_check("told.docx", &ooxml_package(XLSX_MAIN)),
            Err("This file is not a valid .docx".to_string())
        );
    }

    // x2t reads mimetype only when [Content_Types].xml names no main part it
    // looks for, and looks for the main parts of Word before those of Excel.
    #[test]
    fn the_editor_of_a_package_is_the_one_x2t_finds_first() {
        let text_mimetype: &[u8] = b"application/vnd.oasis.opendocument.text";
        let sheet_mimetype: &[u8] = b"application/vnd.oasis.opendocument.spreadsheet";
        let workbook_types = content_types(&[XLSX_MAIN]);
        let workbook_with_a_text_mimetype = zip_of(&[(CONTENT_TYPES, &workbook_types), ("mimetype", text_mimetype), MAIN_PART[0], MAIN_PART[1]]);
        let sheet_with_other_content_types = zip_of(&[(CONTENT_TYPES, &content_types(&["application/xml"])), ("mimetype", sheet_mimetype), ODF_CONTENT]);
        let workbook_and_document = ooxml_package_of(&[XLSX_MAIN, DOCX_MAIN]);

        assert_opens_only_under(&CELL_EXTENSIONS, &workbook_with_a_text_mimetype, "content types before mimetype");
        assert_opens_only_under(&CELL_EXTENSIONS, &sheet_with_other_content_types, "mimetype after content types");
        assert_opens_only_under(&WORD_EXTENSIONS, &workbook_and_document, "Word before Excel");
    }

    const ENCRYPTED_DOCX: &[u8] = include_bytes!("../../tests/fixtures/encrypted-test.docx");

    // Every extension that takes a CFB, as x2t converts what it decrypts
    // whatever the extension.
    const CFB_EXTENSIONS: [&str; 17] = [
        "docx", "docm", "dotx", "dotm", "xlsx", "xlsm", "xltx", "xltm", "pptx", "pptm", "potx",
        "potm", "ppsx", "ppsm", "doc", "xls", "ppt",
    ];

    #[test]
    fn a_document_with_a_password_gets_the_password_error_under_every_cfb_extension() {
        for ext in CFB_EXTENSIONS {
            let name = format!("protected.{ext}");
            assert_eq!(content_check(&name, ENCRYPTED_DOCX), Err(PASSWORD_ERROR.to_string()), "{name}");
        }
    }

    #[test]
    fn a_document_with_a_password_gets_the_password_error_whatever_the_case_of_its_extension() {
        for name in ["protected.XLSX", "protected.Pptx", "protected.DOCX", "protected.XLS"] {
            assert_eq!(content_check(name, ENCRYPTED_DOCX), Err(PASSWORD_ERROR.to_string()), "{name}");
        }
    }

    #[test]
    fn a_document_with_a_password_is_refused_before_x2t_and_leaves_no_copy() {
        for name in ["protected.xlsx", "protected.pptx", "protected.docx"] {
            let (original, work_dir) = original_and_work_dir(name, ENCRYPTED_DOCX);

            let refused = prepare_editor_input(&original, &work_dir, None, None);

            assert_eq!(refused.err(), Some(PASSWORD_ERROR.to_string()), "{name}");
            assert_eq!(files_in(&work_dir), 0, "{name}");
        }
    }

    #[test]
    fn a_document_with_a_password_under_an_odf_extension_stays_not_valid() {
        assert_eq!(
            content_check("protected.odt", ENCRYPTED_DOCX),
            Err("This file is not a valid .odt".to_string())
        );
    }

    #[test]
    fn a_cfb_with_only_one_of_the_two_streams_is_left_to_x2t() {
        use crate::cfb_directory::test_cfb::with_root_streams;
        for streams in [["EncryptionInfo", "Other"], ["EncryptedPackage", "Other"]] {
            for name in ["one.xlsx", "one.doc"] {
                assert_eq!(content_check(name, &with_root_streams(&streams)), Ok(()), "{name} {streams:?}");
            }
        }
    }

    fn assert_not_valid_before_x2t(content: &[u8]) {
        for ext in ["xlsx", "doc"] {
            let name = format!("unreadable.{ext}");
            let (original, work_dir) = original_and_work_dir(&name, content);

            let refused = prepare_editor_input(&original, &work_dir, None, None);

            assert_eq!(refused.err(), Some(format!("This file is not a valid .{ext}")), "{name}");
            assert_eq!(files_in(&work_dir), 0, "{name}");
        }
    }

    #[test]
    fn a_cfb_with_only_its_header_is_not_valid() {
        assert_not_valid_before_x2t(&crate::cfb_directory::test_cfb::header_only());
    }

    #[test]
    fn a_cfb_whose_index_has_more_entries_than_the_limit_is_not_valid() {
        use crate::cfb_directory::test_cfb::directory_of_sectors;
        assert_not_valid_before_x2t(&directory_of_sectors((1 << 16) / 32 + 1));
    }

    #[test]
    fn a_cfb_whose_index_needs_more_difat_sectors_than_the_limit_is_not_valid() {
        use crate::cfb_directory::test_cfb::directory_behind_difat_sector;
        assert_not_valid_before_x2t(&directory_behind_difat_sector(1024));
    }

    #[test]
    fn a_cfb_whose_index_starts_past_the_end_of_the_file_is_not_valid() {
        assert_not_valid_before_x2t(&crate::cfb_directory::test_cfb::directory_past_the_end());
    }

    #[test]
    fn a_cfb_whose_index_cannot_be_read_whole_is_not_valid_under_every_cfb_extension() {
        let header_only = crate::cfb_directory::test_cfb::header_only();
        for ext in CFB_EXTENSIONS {
            let name = format!("unreadable.{ext}");
            assert_eq!(content_check(&name, &header_only), Err(not_valid_error(std::path::Path::new(&name))), "{name}");
        }
    }

    #[test]
    fn a_word_97_doc_without_those_streams_passes_under_its_cfb_extensions() {
        let doc = include_bytes!("../../tests/fixtures/word97.doc");
        for name in ["word97.doc", "word97.xls", "word97.ppt", "WORD97.DOC"] {
            assert_eq!(content_check(name, doc), Ok(()), "{name}");
        }
    }

    #[test]
    fn a_real_word_97_doc_passes_the_content_check() {
        let doc = include_bytes!("../../tests/fixtures/word97.doc");
        assert_eq!(content_check("word97.doc", doc), Ok(()));
    }

    // A package with a picture linked from a local path: the relationship
    // check refuses it.
    fn package_with_a_local_link() -> Vec<u8> {
        zip_with(
            "word/_rels/document.xml.rels",
            b"<Relationships><Relationship Id=\"r\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"/a/b.png\" TargetMode=\"External\"/></Relationships>",
        )
    }

    // A stream of 4096 bytes or more that ends with the package, so the
    // package is the last thing in the file.
    fn stream_ending_with(package: &[u8]) -> Vec<u8> {
        let len = package.len().div_ceil(512).max(8) * 512;
        let mut stream = vec![0u8; len - package.len()];
        stream.extend_from_slice(package);
        stream
    }

    const BINARY_STREAMS: [(&str, &str); 3] =
        [("book.xls", "Workbook"), ("slides.ppt", "PowerPoint Document"), ("letter.doc", "WordDocument")];

    fn cfb_holding(binary_stream: &str, package: &[u8]) -> Vec<u8> {
        use crate::cfb_directory::test_cfb::with_root_stream_contents;
        let binary = vec![1u8; 4096];
        with_root_stream_contents(&[(binary_stream, &binary), ("Embedded", &stream_ending_with(package))])
    }

    // empty.xls from Apache POI's test-data: Excel keeps its theme as a
    // package in a stream.
    #[test]
    fn a_real_excel_97_2003_workbook_with_its_theme_in_a_stream_opens() {
        let xls = include_bytes!("../../tests/fixtures/poi-empty.xls");
        assert_eq!(content_check("empty.xls", xls), Ok(()));
    }

    #[test]
    fn a_97_2003_document_holding_a_package_in_a_stream_opens() {
        for (name, binary_stream) in BINARY_STREAMS {
            let cfb = cfb_holding(binary_stream, &package_with_a_local_link());
            assert_eq!(content_check(name, &cfb), Ok(()), "{name}");
        }
    }

    #[test]
    fn a_cfb_without_a_97_2003_stream_holding_that_package_is_refused() {
        for (name, _) in BINARY_STREAMS {
            let cfb = cfb_holding("Other", &package_with_a_local_link());
            assert_eq!(content_check(name, &cfb), Err(not_valid_error(std::path::Path::new(name))), "{name}");
        }
    }

    #[test]
    fn a_cfb_without_a_97_2003_stream_followed_by_that_package_is_refused() {
        use crate::cfb_directory::test_cfb::with_root_streams;
        let mut joined = with_root_streams(&["Other"]);
        joined.extend_from_slice(&package_with_a_local_link());
        for name in ["joined.doc", "joined.xls", "joined.ppt", "joined.docx"] {
            assert_eq!(content_check(name, &joined), Err(not_valid_error(std::path::Path::new(name))), "{name}");
        }
    }

    // x2t takes a CFB with an Ole and a LinkInfo stream, and no CompObj, for a
    // linked object, whatever other streams it has.
    #[test]
    fn a_linked_object_with_a_word_stream_holding_that_package_is_refused() {
        use crate::cfb_directory::test_cfb::with_root_stream_contents;
        let binary = vec![1u8; 4096];
        let cfb = with_root_stream_contents(&[
            ("WordDocument", &binary),
            ("\u{1}Ole", &binary),
            ("LinkInfo", &binary),
            ("Embedded", &stream_ending_with(&package_with_a_local_link())),
        ]);
        assert_eq!(content_check("letter.doc", &cfb), Err("This file is not a valid .doc".to_string()));
    }

    #[test]
    fn a_97_2003_document_holding_an_odf_package_is_converted_as_it_is() {
        let odt = {
            use std::io::Write;
            let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            let options = zip::write::SimpleFileOptions::default();
            writer.start_file("mimetype", options).unwrap();
            writer.write_all(b"application/vnd.oasis.opendocument.text").unwrap();
            writer.start_file("content.xml", options).unwrap();
            writer
                .write_all(b"<office:document-content xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" xmlns:draw=\"urn:oasis:names:tc:opendocument:xmlns:drawing:1.0\" xmlns:xlink=\"http://www.w3.org/1999/xlink\"><draw:image xlink:href=\"../near.png\"/></office:document-content>")
                .unwrap();
            writer.finish().unwrap().into_inner()
        };
        let cfb = cfb_holding("WordDocument", &odt);
        let (original, work_dir) = original_and_work_dir("letter.doc", &cfb);

        let input = prepare_editor_input(&original, &work_dir, None, None).unwrap();

        assert_eq!(std::fs::read(input.path()).unwrap(), cfb);
        assert_eq!(files_in(&work_dir), 1, "no package copy");
    }

    // The original in one folder, the instance's work folder next to it.
    fn original_and_work_dir(name: &str, content: &[u8]) -> (std::path::PathBuf, std::path::PathBuf) {
        let root = scratch_root();
        let original = root.join(name);
        std::fs::write(&original, content).unwrap();
        let work_dir = root.join("work");
        std::fs::create_dir_all(&work_dir).unwrap();
        (original, work_dir)
    }

    fn files_in(dir: &std::path::Path) -> usize {
        std::fs::read_dir(dir).unwrap().count()
    }

    const DOCX: &[u8] = include_bytes!("../../tests/corpus/rich.docx");

    const MB: u64 = 1_000_000;

    const WORK_DISK: u64 = 1;
    const CACHE_DISK: u64 = 2;

    // Two file systems with the free space a test sets: `work` for the work
    // folder's, `spill` for the one anything else is on.
    fn space(work_dir: &std::path::Path, work: Option<u64>, spill: Option<u64>)
        -> impl Fn(&std::path::Path) -> Option<Volume> + Sync + '_ {
        move |dir| match dir == work_dir {
            true => work.map(|free| Volume { device: WORK_DISK, free }),
            false => spill.map(|free| Volume { device: CACHE_DISK, free }),
        }
    }

    fn read_copies_for(work_dir: &std::path::Path) -> crate::temp_layout::ReadCopies {
        let root = work_dir.parent().unwrap().join("cache/read-copies");
        crate::temp_layout::ReadCopies::new(&root, "1-1")
    }

    // The instance's own folder in the cache: where an opened document's copy
    // goes.
    fn spill_dir_for(work_dir: &std::path::Path) -> std::path::PathBuf {
        read_copies_for(work_dir).dir().to_path_buf()
    }

    fn prepare_with(
        original: &std::path::Path,
        work_dir: &std::path::Path,
        spill_dir: &std::path::Path,
        volume: &(dyn Fn(&std::path::Path) -> Option<Volume> + Sync),
    ) -> Result<EditorInput, String> {
        let read_copies = read_copies_for(work_dir);
        let spill = Spill { read_copies: &read_copies, dir: spill_dir };
        let places = CopyPlaces { work_dir, spill: Some(spill), volume };
        let kind = crate::text_import::TextKind::for_path(original);
        let options = kind.map(|kind| crate::text_import::detect_file(original, kind).unwrap());
        prepare_editor_input_in(original, &places, kind, options)
    }

    #[test]
    fn the_copy_stays_in_the_work_folder_when_it_holds_the_copy_and_the_x2t_work() {
        let (original, work_dir) = original_and_work_dir("Report.docx", DOCX);
        let spill_dir = spill_dir_for(&work_dir);
        let free = space(&work_dir, Some(2 * DOCX.len() as u64), Some(100 * MB));

        let input = prepare_with(&original, &work_dir, &spill_dir, &free).unwrap();

        assert_eq!(input.path().parent(), Some(work_dir.as_path()));
        assert!(!spill_dir.exists());
    }

    #[test]
    fn the_copy_goes_to_the_cache_when_the_work_folder_cannot_hold_it_and_the_x2t_work() {
        let (original, work_dir) = original_and_work_dir("Report.docx", DOCX);
        let spill_dir = spill_dir_for(&work_dir);
        let free = space(&work_dir, Some(2 * DOCX.len() as u64 - 1), Some(100 * MB));

        let input = prepare_with(&original, &work_dir, &spill_dir, &free).unwrap();

        assert_eq!(input.path().parent(), Some(spill_dir.as_path()));
        assert_eq!(std::fs::read(input.path()).unwrap(), DOCX);
        assert_eq!(files_in(&work_dir), 0);
        let copy = input.path().to_path_buf();
        drop(input);
        assert!(!copy.exists(), "the copy in the cache is removed after x2t");
    }

    #[cfg(unix)]
    #[test]
    fn the_copy_in_the_cache_is_in_a_private_folder() {
        use std::os::unix::fs::PermissionsExt;
        let (original, work_dir) = original_and_work_dir("Report.docx", DOCX);
        let spill_dir = spill_dir_for(&work_dir);
        let free = space(&work_dir, Some(DOCX.len() as u64), Some(100 * MB));

        let _input = prepare_with(&original, &work_dir, &spill_dir, &free).unwrap();

        let mode = std::fs::metadata(&spill_dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0);
    }

    #[cfg(unix)]
    #[test]
    fn an_insert_before_an_open_leaves_the_instances_cache_folder_private() {
        use std::os::unix::fs::PermissionsExt;
        let (original, work_dir) = original_and_work_dir("Report.docx", DOCX);
        let instance_dir = spill_dir_for(&work_dir);
        let insert_dir = instance_dir.join("insert");
        let free = space(&work_dir, Some(DOCX.len() as u64), Some(100 * MB));

        let inserted = prepare_with(&original, &work_dir, &insert_dir, &free).unwrap();
        let opened = prepare_with(&original, &work_dir, &instance_dir, &free).unwrap();

        assert_eq!(inserted.path().parent(), Some(insert_dir.as_path()));
        assert_eq!(opened.path().parent(), Some(instance_dir.as_path()));
        for dir in [&instance_dir, &insert_dir] {
            let mode = std::fs::metadata(dir).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700, "{}", dir.display());
        }
    }

    #[test]
    fn a_spill_folder_outside_the_instances_is_not_used() {
        let (original, work_dir) = original_and_work_dir("Report.docx", DOCX);
        let elsewhere = work_dir.parent().unwrap().join("cache/elsewhere");
        let free = space(&work_dir, Some(DOCX.len() as u64), Some(100 * MB));

        let refused = prepare_with(&original, &work_dir, &elsewhere, &free);

        let error = refused.err().expect("no folder for the copy");
        assert!(error.starts_with(NO_SPACE_ERROR), "{}", error);
        assert!(!elsewhere.exists());
    }

    #[test]
    fn no_space_for_the_copy_anywhere_is_a_space_error_and_writes_nothing() {
        let (original, work_dir) = original_and_work_dir("Report.docx", DOCX);
        let spill_dir = spill_dir_for(&work_dir);
        let free = space(&work_dir, Some(DOCX.len() as u64 - 1), Some(DOCX.len() as u64 - 1));

        let refused = prepare_with(&original, &work_dir, &spill_dir, &free);

        let error = refused.err().expect("no room for the copy");
        assert!(error.starts_with(NO_SPACE_ERROR), "{}", error);
        assert_eq!(files_in(&work_dir), 0);
        assert!(!spill_dir.exists());
        assert_eq!(std::fs::read(&original).unwrap(), DOCX);
    }

    fn refused_for_space(refused: Result<std::path::PathBuf, String>) {
        let error = refused.err().expect("no room for the copy and x2t's work");
        assert!(error.starts_with(NO_SPACE_ERROR), "{}", error);
    }

    #[test]
    fn a_cache_on_the_work_folders_file_system_has_to_hold_the_copy_and_the_x2t_work() {
        let root = scratch_root();
        let (work_dir, spill_dir) = (root.join("work"), root.join("cache/read-copies/1-1"));
        let one_disk = |_: &std::path::Path| Some(Volume { device: WORK_DISK, free: 150 });
        let read_copies = read_copies_for(&work_dir);
        let spill = Spill { read_copies: &read_copies, dir: &spill_dir };
        let places = CopyPlaces { work_dir: &work_dir, spill: Some(spill), volume: &one_disk };

        refused_for_space(choose_copy_dir(100, 100, &places));

        assert!(!spill_dir.exists());
    }

    #[test]
    fn a_cache_with_room_for_the_copy_is_refused_when_the_work_folder_cannot_hold_the_x2t_work() {
        let root = scratch_root();
        let (work_dir, spill_dir) = (root.join("work"), root.join("cache/read-copies/1-1"));
        let free = space(&work_dir, Some(99), Some(100 * MB));
        let read_copies = read_copies_for(&work_dir);
        let spill = Spill { read_copies: &read_copies, dir: &spill_dir };
        let places = CopyPlaces { work_dir: &work_dir, spill: Some(spill), volume: &free };

        refused_for_space(choose_copy_dir(100, 100, &places));

        assert!(!spill_dir.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_cache_on_another_file_system_holds_the_copy_while_the_work_folder_holds_the_x2t_work() {
        let root = scratch_root();
        let (work_dir, spill_dir) = (root.join("work"), root.join("cache/read-copies/1-1"));
        let free = space(&work_dir, Some(100), Some(100));
        let read_copies = read_copies_for(&work_dir);
        let spill = Spill { read_copies: &read_copies, dir: &spill_dir };
        let places = CopyPlaces { work_dir: &work_dir, spill: Some(spill), volume: &free };

        assert_eq!(choose_copy_dir(100, 100, &places), Ok(spill_dir));
    }

    #[test]
    fn without_room_in_the_cache_a_work_folder_that_only_holds_the_copy_is_a_space_error() {
        let (original, work_dir) = original_and_work_dir("Report.docx", DOCX);
        let spill_dir = spill_dir_for(&work_dir);
        let free = space(&work_dir, Some(2 * DOCX.len() as u64 - 1), Some(0));

        let refused = prepare_with(&original, &work_dir, &spill_dir, &free);

        let error = refused.err().expect("no room for the copy and x2t's work");
        assert!(error.starts_with(NO_SPACE_ERROR), "{}", error);
        assert_eq!(files_in(&work_dir), 0);
    }

    #[test]
    fn free_space_that_cannot_be_told_keeps_the_copy_in_the_work_folder() {
        let (original, work_dir) = original_and_work_dir("Report.docx", DOCX);
        let spill_dir = spill_dir_for(&work_dir);
        let free = space(&work_dir, None, Some(100 * MB));

        let input = prepare_with(&original, &work_dir, &spill_dir, &free).unwrap();

        assert_eq!(input.path().parent(), Some(work_dir.as_path()));
    }

    #[test]
    fn a_csv_counts_its_utf32_copy_at_four_bytes_per_byte() {
        let csv = b"a;b\n1;2\n".repeat(100);
        let (original, work_dir) = original_and_work_dir("data.csv", &csv);
        let spill_dir = spill_dir_for(&work_dir);
        // Room for the file twice over, not for its UTF-32 copy and x2t's work.
        let free = space(&work_dir, Some(4 * csv.len() as u64), Some(100 * MB));

        let input = prepare_with(&original, &work_dir, &spill_dir, &free).unwrap();

        assert_eq!(input.path().parent(), Some(spill_dir.as_path()));
    }

    #[test]
    fn the_file_system_is_read_for_a_folder_that_does_not_exist_yet() {
        let root = scratch_root();

        // Other tests write while this one runs, so only the device is compared.
        let device = |dir: &std::path::Path| volume_of(dir).map(|volume| volume.device);
        assert_eq!(device(&root.join("not/yet")), device(&root));
        assert!(device(&root).is_some());
    }

    #[test]
    fn two_folders_on_one_volume_have_the_same_device() {
        let (first, second) = (scratch_root(), scratch_root());

        let device = |dir: &std::path::Path| volume_of(dir).map(|volume| volume.device);
        assert!(device(&first).is_some());
        assert_eq!(device(&first), device(&second));
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_on_a_drive_that_does_not_exist_cannot_be_told() {
        let missing = (b'D'..=b'Z')
            .map(|letter| format!("{}:\\", letter as char))
            .find(|root| !std::path::Path::new(root).exists())
            .expect("every drive letter is taken");

        assert_eq!(volume_of(&std::path::Path::new(&missing).join("folder")), None);
    }

    // std::fs::canonicalize gives Windows paths with the \\?\ prefix.
    #[cfg(windows)]
    #[test]
    fn a_folder_with_the_verbatim_prefix_is_on_the_same_volume() {
        let root = scratch_root();
        let verbatim = std::fs::canonicalize(&root).unwrap();
        assert!(verbatim.to_string_lossy().starts_with(r"\\?\"), "{}", verbatim.display());

        let (plain, prefixed) = (volume_of(&root).unwrap(), volume_of(&verbatim).unwrap());
        assert_eq!(plain.device, prefixed.device);
        // Other tests write while this one runs.
        assert!(plain.free.abs_diff(prefixed.free) < 64 * MB, "{:?} {:?}", plain, prefixed);
    }


    #[test]
    fn the_conversion_reads_a_copy_in_the_work_folder_not_the_original() {
        let (original, work_dir) = original_and_work_dir("Report.docx", DOCX);

        let input = prepare_editor_input(&original, &work_dir, None, None).unwrap();

        assert_ne!(input.path(), original.as_path());
        assert_eq!(input.path().parent(), Some(work_dir.as_path()));
        assert_eq!(std::fs::read(input.path()).unwrap(), DOCX);
        assert_eq!(input.options, None);
    }

    #[test]
    fn the_copy_is_removed_when_the_conversion_ends_whatever_its_outcome() {
        for outcome in [Ok(()), Err("x2t conversion failed (exit code 89)")] {
            let (original, work_dir) = original_and_work_dir("Report.docx", DOCX);
            let input = prepare_editor_input(&original, &work_dir, None, None).unwrap();
            let copy = input.path().to_path_buf();

            assert!(copy.exists());
            // What open_file and convert_for_insert do once x2t returns.
            let converted: Result<(), &str> = outcome;
            drop(input);

            assert!(!copy.exists(), "{:?}", converted);
            assert_eq!(files_in(&work_dir), 0, "{:?}", converted);
            assert_eq!(std::fs::read(&original).unwrap(), DOCX, "the original stays");
        }
    }

    #[test]
    fn no_copy_stays_when_the_copy_is_refused() {
        let (original, work_dir) = original_and_work_dir("fake.doc", b"Hello, plain text.\n");

        let refused = prepare_editor_input(&original, &work_dir, None, None);

        assert_eq!(refused.err(), Some("This file is not a valid .doc".to_string()));
        assert_eq!(files_in(&work_dir), 0);
    }

    fn text_editor_input(name: &str, content: &[u8]) -> (Result<EditorInput, String>, std::path::PathBuf) {
        let (original, work_dir) = original_and_work_dir(name, content);
        let kind = crate::text_import::TextKind::for_path(&original);
        let options = kind.map(|kind| crate::text_import::detect_file(&original, kind).unwrap());
        (prepare_editor_input(&original, &work_dir, kind, options), work_dir)
    }

    const TXT_OUTSIDE_THE_BMP: [&str; 2] = ["hello \u{1F600}\n", "\u{20000}\r\n"];

    #[cfg(target_os = "linux")]
    #[test]
    fn on_linux_a_txt_outside_the_bmp_opens_from_a_utf16_copy() {
        for text in TXT_OUTSIDE_THE_BMP {
            let (input, _) = text_editor_input("notes.txt", text.as_bytes());

            let options = input.unwrap().options.unwrap();
            assert_eq!(options.encoding, crate::text_import::ENCODING_UTF16_LE, "{:?}", text);
        }
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn a_txt_x2t_would_read_without_its_text_is_refused_for_it_and_leaves_no_copy() {
        for text in TXT_OUTSIDE_THE_BMP {
            let (refused, work_dir) = text_editor_input("notes.txt", text.as_bytes());

            let error = refused.err().expect(text);
            assert!(error.starts_with(TEXT_OUTSIDE_BMP_ERROR), "{:?}: {}", text, error);
            assert_eq!(files_in(&work_dir), 0, "{:?}", text);
        }
    }

    #[test]
    fn an_empty_file_is_refused_as_empty_and_leaves_no_copy() {
        for name in ["notes.txt", "data.csv", "old.doc", "old.xls"] {
            let (original, work_dir) = original_and_work_dir(name, b"");
            let kind = crate::text_import::TextKind::for_path(&original);
            let options = kind.map(|kind| crate::text_import::detect_file(&original, kind).unwrap());

            let refused = prepare_editor_input(&original, &work_dir, kind, options);

            assert_eq!(refused.err(), Some(EMPTY_FILE_ERROR.to_string()), "{name}");
            assert_eq!(files_in(&work_dir), 0, "{name}");
        }
    }

    #[test]
    fn an_x2t_that_gave_no_verdict_is_reported_as_stopped() {
        let killed = conversion_error(None, "");
        assert_eq!(killed, "x2t-stopped: x2t was killed by a signal");
        // STATUS_ACCESS_VIOLATION, as Windows reports a crash.
        let crashed = conversion_error(Some(0xC0000005u32 as i32), "");
        assert_eq!(crashed, "x2t-stopped: x2t crashed with code 0xC0000005");
        let refused = conversion_error(Some(88), "detail");
        assert_eq!(refused, "x2t conversion failed (exit code 88): detail");
    }

    #[test]
    fn a_text_that_is_not_what_x2t_would_read_is_refused_as_not_readable() {
        let invalid_utf16: &[u8] = &[0xFF, 0xFE, 0x61, 0x00, 0x00, 0xD8, 0x62, 0x00];
        let cases: [(&str, &[u8], &str); 3] = [
            ("lone.txt", invalid_utf16, "not valid UTF-16 text: unpaired surrogate D800 at code unit 1"),
            ("nul.txt", b"hello world\0", "NUL character at code unit 11"),
            ("bom.csv", b"\xEF\xBB\xBFa;\xFF\n", "not valid UTF-8 text: invalid sequence at byte 2"),
        ];
        for (name, content, detail) in cases {
            let (refused, work_dir) = text_editor_input(name, content);

            assert_eq!(refused.err(), Some(format!("{}: {}", TEXT_NOT_READABLE_ERROR, detail)), "{name}");
            assert_eq!(files_in(&work_dir), 0, "{name}");
        }
    }

    #[test]
    fn a_text_whose_utf32_le_copy_starts_like_a_sheet_opens_from_utf32_be() {
        for name in ["people.txt", "people.csv"] {
            let (input, _) = text_editor_input(name, "\u{409}\u{443}\u{434}\u{438},1\n".as_bytes());

            let options = input.unwrap().options.unwrap();
            assert_eq!(options.encoding, crate::text_import::ENCODING_UTF32_BE, "{name}");
        }
    }

    #[test]
    fn a_csv_x2t_would_read_as_another_format_is_not_readable_and_leaves_no_copy() {
        let namespace = "xmlns:w=\"http://schemas.microsoft.com/office/word/2003/wordml\"";
        let text = format!("\u{409}\u{443},\u{1F600}\n{namespace},2\n");

        let (refused, work_dir) = text_editor_input("people.csv", text.as_bytes());

        let detail = "a text x2t would read as an Office document in a single XML";
        assert_eq!(refused.err(), Some(format!("{}: {}", TEXT_NOT_READABLE_ERROR, detail)));
        assert_eq!(files_in(&work_dir), 0);
    }

    fn editor_bin_check(name: &str, content: &[u8]) -> Result<(), String> {
        use crate::text_import::TextKind;
        let (editor_bin, _) = original_and_work_dir("Editor.bin", content);
        let kind = TextKind::for_path(std::path::Path::new(name)).unwrap();
        check_text_editor_bin(kind, &editor_bin)
    }

    #[test]
    fn the_editor_bin_of_a_txt_is_a_document_and_that_of_a_csv_a_spreadsheet() {
        assert_eq!(editor_bin_check("a.txt", b"DOCY;v10;0;AAAA"), Ok(()));
        assert_eq!(editor_bin_check("a.csv", b"XLSY;v10;0;AAAA"), Ok(()));
        assert_eq!(editor_bin_check("A.TXT", b"DOCY;v10;0;AAAA"), Ok(()));
    }

    #[test]
    fn an_editor_bin_of_another_editor_is_refused_as_text_that_is_not_readable() {
        let txt = Err(format!("{}: x2t did not read the TXT as a text document", TEXT_NOT_READABLE_ERROR));
        let csv = Err(format!("{}: x2t did not read the CSV as a spreadsheet", TEXT_NOT_READABLE_ERROR));
        assert_eq!(editor_bin_check("a.txt", b"XLSY;v10;0;AAAA"), txt);
        assert_eq!(editor_bin_check("a.txt", b"PPTY;v10;0;AAAA"), txt);
        assert_eq!(editor_bin_check("a.csv", b"DOCY;v10;0;AAAA"), csv);
        assert_eq!(editor_bin_check("a.txt", b"DOC"), txt);
        assert_eq!(editor_bin_check("a.csv", b""), csv);
    }

    #[test]
    fn a_csv_with_an_emoji_still_opens_from_utf32() {
        let (input, _) = text_editor_input("icons.csv", "name,icon\nsmile,\u{1F600}\n".as_bytes());

        let options = input.unwrap().options.unwrap();
        assert_eq!(options.encoding, crate::text_import::ENCODING_UTF32_LE);
    }

    #[test]
    fn an_rtf_or_a_doc_after_blank_space_or_a_bom_is_converted_from_its_first_brace() {
        let rtf = b"{\\rtf1\\ansi Some text\\par}";
        for prefix in [&b"  \r\n"[..], b"\xEF\xBB\xBF", b"\xEF\xBB\xBF\t "] {
            for name in ["a.rtf", "a.doc"] {
                let mut content = prefix.to_vec();
                content.extend_from_slice(rtf);
                let (original, work_dir) = original_and_work_dir(name, &content);

                let input = prepare_editor_input(&original, &work_dir, None, None).unwrap();

                assert_eq!(std::fs::read(input.path()).unwrap(), rtf, "{name} {prefix:?}");
            }
        }
    }

    #[test]
    fn an_extension_outside_the_list_is_refused_before_any_copy() {
        for name in ["data.xml", "page.html", "Book.xlam", "noextension"] {
            let (original, work_dir) = original_and_work_dir(name, DOCX);

            let refused = prepare_editor_input(&original, &work_dir, None, None);

            assert!(refused.is_err(), "{name}");
            assert_eq!(files_in(&work_dir), 0, "{name}");
        }
        let (original, work_dir) = original_and_work_dir("data.xml", b"<?xml version=\"1.0\"?><a/>");
        let refused = prepare_editor_input(&original, &work_dir, None, None);
        assert_eq!(refused.err(), Some("This file is not a valid .xml".to_string()));
    }

    const CUSTOM_XML_ITEM: &str = "customXml/item1.xml";

    fn relationship_xml(kind: &str, target: &str, mode: &str) -> String {
        format!("<Relationship Id=\"r{kind}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}\" Target=\"{target}\"{mode}/>")
    }

    fn relationships_xml(body: &str) -> String {
        format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{body}</Relationships>")
    }

    // A workbook with the part customXml/item1.xml and `custom_xml`, a
    // relationship, in _rels/.rels; `from_workbook` is one of the workbook's.
    fn workbook_with_custom_xml(custom_xml: &str, from_workbook: &str) -> Vec<u8> {
        use std::io::Write;
        let root_rels = relationships_xml(&format!("{}{custom_xml}", relationship_xml("officeDocument", "xl/workbook.xml", "")));
        let workbook_rels = relationships_xml(&format!("{}{from_workbook}", relationship_xml("worksheet", "worksheets/sheet1.xml", "")));
        let parts = [
            ("_rels/.rels", root_rels.as_str()),
            ("xl/workbook.xml", "<workbook/>"),
            ("xl/_rels/workbook.xml.rels", workbook_rels.as_str()),
            ("xl/worksheets/sheet1.xml", "<worksheet/>"),
            (CUSTOM_XML_ITEM, "<item/>"),
        ];
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, content) in parts {
            writer.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            writer.write_all(content.as_bytes()).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn parts_of(package: &std::path::Path) -> Vec<(String, String)> {
        use std::io::Read;
        let mut archive = zip::ZipArchive::new(std::fs::File::open(package).unwrap()).unwrap();
        let mut parts = Vec::new();
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index).unwrap();
            let mut content = String::new();
            entry.read_to_string(&mut content).unwrap();
            parts.push((entry.name().to_string(), content));
        }
        parts
    }

    #[test]
    fn a_root_target_one_folder_above_a_part_is_read_from_a_copy_that_names_the_part() {
        let custom_xml = relationship_xml("customXml", "../customXml/item1.xml", "");
        let xlsx = workbook_with_custom_xml(&custom_xml, "");
        let (original, work_dir) = original_and_work_dir("saved.xlsx", &xlsx);

        let input = prepare_editor_input(&original, &work_dir, None, None).unwrap();

        assert_eq!(input.path().parent(), Some(work_dir.as_path()));
        let written = parts_of(&original);
        let read_by_x2t = parts_of(input.path());
        let named = relationship_xml("customXml", CUSTOM_XML_ITEM, "");
        assert_eq!(read_by_x2t.len(), written.len());
        for ((name, content), (written_name, written_content)) in read_by_x2t.iter().zip(&written) {
            assert_eq!(name, written_name);
            assert!(!content.contains(".."), "{name}: {content}");
            let expected = if name == "_rels/.rels" { written_content.replace(&custom_xml, &named) } else { written_content.clone() };
            assert_eq!(content, &expected, "{name}");
        }
        assert_eq!(std::fs::read(&original).unwrap(), xlsx, "the original stays");
        drop(input);
        assert_eq!(files_in(&work_dir), 0);
    }

    #[test]
    fn a_root_target_that_names_its_part_is_read_as_it_is() {
        for target in [CUSTOM_XML_ITEM, "/customXml/item1.xml"] {
            let xlsx = workbook_with_custom_xml(&relationship_xml("customXml", target, ""), "");
            let (original, work_dir) = original_and_work_dir("saved.xlsx", &xlsx);

            let input = prepare_editor_input(&original, &work_dir, None, None).unwrap();

            assert_eq!(std::fs::read(input.path()).unwrap(), xlsx, "{target}");
            assert_eq!(files_in(&work_dir), 1, "{target}");
        }
    }

    #[test]
    fn a_relationship_that_names_no_part_of_the_package_is_still_refused() {
        let external = " TargetMode=\"External\"";
        let from_root = [
            ("../outside.xml", ""),
            ("../customXml/item2.xml", ""),
            ("../../customXml/item1.xml", ""),
            ("../xl/../../customXml/item1.xml", ""),
            ("..\\customXml\\item1.xml", ""),
            ("/../customXml/item1.xml", ""),
            ("../customXml/item1.xml", external),
        ];
        for (target, mode) in from_root {
            let xlsx = workbook_with_custom_xml(&relationship_xml("customXml", target, mode), "");
            let (original, work_dir) = original_and_work_dir("saved.xlsx", &xlsx);

            let refused = prepare_editor_input(&original, &work_dir, None, None);

            assert_eq!(refused.err(), Some("This file is not a valid .xlsx".to_string()), "{target}{mode}");
            assert_eq!(files_in(&work_dir), 0, "{target}{mode}");
        }
        for target in ["../../customXml/item1.xml", "../../x", "../../../customXml/item1.xml"] {
            let xlsx = workbook_with_custom_xml("", &relationship_xml("customXml", target, ""));
            let (original, work_dir) = original_and_work_dir("saved.xlsx", &xlsx);

            let refused = prepare_editor_input(&original, &work_dir, None, None);

            assert_eq!(refused.err(), Some("This file is not a valid .xlsx".to_string()), "{target}");
            assert_eq!(files_in(&work_dir), 0, "{target}");
        }
    }

    // The same target from xl/_rels/workbook.xml.rels names the part: xl has
    // the package root above it.
    #[test]
    fn a_target_one_folder_above_a_part_in_a_folder_is_read_as_it_is() {
        let xlsx = workbook_with_custom_xml("", &relationship_xml("customXml", "../customXml/item1.xml", ""));
        let (original, work_dir) = original_and_work_dir("saved.xlsx", &xlsx);

        let input = prepare_editor_input(&original, &work_dir, None, None).unwrap();

        assert_eq!(std::fs::read(input.path()).unwrap(), xlsx);
    }

    // LibreOffice 24.2 names customXml/item1.xml from _rels/.rels as
    // "../customXml/item1.xml".
    #[test]
    fn a_libreoffice_xlsx_with_custom_xml_is_read_from_a_copy_that_names_the_part() {
        let xlsx = include_bytes!("../../tests/fixtures/libreoffice-custom-xml.xlsx");
        let (original, work_dir) = original_and_work_dir("saved.xlsx", xlsx);

        let input = prepare_editor_input(&original, &work_dir, None, None).unwrap();

        let (written_root, written_others) = root_rels_and_others(parts_of(&original));
        let (read_root, read_others) = root_rels_and_others(parts_of(input.path()));
        let named = written_root.replace("\"../customXml/item1.xml\"", "\"customXml/item1.xml\"");
        assert_ne!(named, written_root);
        assert_eq!(read_root, named);
        assert_eq!(read_others, written_others);
    }

    // The content of _rels/.rels, and every other part in the order stored.
    fn root_rels_and_others(parts: Vec<(String, String)>) -> (String, Vec<(String, String)>) {
        let (root, others): (Vec<_>, Vec<_>) = parts.into_iter().partition(|(name, _)| name == "_rels/.rels");
        (root[0].1.clone(), others)
    }

    #[test]
    fn a_word_97_doc_is_converted_from_a_copy_as_it_is() {
        let doc = include_bytes!("../../tests/fixtures/word97.doc");
        let (original, work_dir) = original_and_work_dir("word97.doc", doc);

        let input = prepare_editor_input(&original, &work_dir, None, None).unwrap();

        assert_eq!(std::fs::read(input.path()).unwrap(), doc);
    }

    #[test]
    fn a_flat_odf_is_converted_from_a_copy_with_its_local_references_emptied() {
        let image = |href: &str| {
            format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<office:document xmlns:office=\"o\" xmlns:draw=\"d\" xmlns:xlink=\"x\"><draw:image xlink:href=\"{href}\"/></office:document>")
        };
        let (original, work_dir) = original_and_work_dir("linked.fodt", image("Pictures/a.png").as_bytes());

        let input = prepare_editor_input(&original, &work_dir, None, None).unwrap();

        assert_eq!(input.path().parent(), Some(work_dir.as_path()));
        assert_eq!(std::fs::read_to_string(input.path()).unwrap(), image(""));
        assert_eq!(std::fs::read_to_string(&original).unwrap(), image("Pictures/a.png"), "the original stays");
        drop(input);
        assert_eq!(files_in(&work_dir), 0);
    }

    #[test]
    fn a_txt_is_read_from_its_utf32_copy_only() {
        use crate::text_import::{detect_file, TextKind, ENCODING_UTF32_LE};
        let (original, work_dir) = original_and_work_dir("notes.txt", b"line one\nline two\n");
        let options = detect_file(&original, TextKind::Txt).unwrap();

        let input = prepare_editor_input(&original, &work_dir, Some(TextKind::Txt), Some(options)).unwrap();

        assert_eq!(input.path().parent(), Some(work_dir.as_path()));
        assert_eq!(input.options.map(|o| o.encoding), Some(ENCODING_UTF32_LE));
        assert_eq!(files_in(&work_dir), 1, "no second copy");
    }

    // A temp root whose font cache is missing, next to an app folder whose
    // binaries/ holds the bundled list, as an installed app has.
    fn root_without_cache() -> (std::path::PathBuf, std::path::PathBuf) {
        let base = scratch_root();
        let root = base.join("temp");
        std::fs::create_dir_all(&root).unwrap();
        let binaries = base.join("binaries");
        std::fs::create_dir_all(&binaries).unwrap();
        std::fs::write(binaries.join("AllFonts.js"), b"bundled").unwrap();
        (base, root)
    }

    fn write_cache(fontdata: &std::path::Path, contents: &[u8]) {
        std::fs::create_dir_all(fontdata).unwrap();
        std::fs::write(fontdata.join("AllFonts.js"), contents).unwrap();
        std::fs::write(fontdata.join("font_selection.bin"), contents).unwrap();
    }

    // A generation an earlier start built, no longer held. Returns its folder.
    fn built_cache(root: &std::path::Path, contents: &[u8]) -> std::path::PathBuf {
        let outcome = crate::temp_layout::ensure_font_cache(
            root,
            "0-1",
            |dir: &std::path::Path| {
                write_cache(dir, contents);
                true
            },
            WAIT,
            POLL,
        );
        let crate::temp_layout::FontCache::Generated(generation) = outcome else {
            panic!("not built: {:?}", outcome);
        };
        generation.dir().to_path_buf()
    }

    // What convert_file does before x2t runs: the font list the PDF would be
    // made with, read, or the error that stops the export.
    fn pdf_list_for_export(
        root: &std::path::Path,
        generate: impl FnOnce(&std::path::Path) -> bool,
        wait: std::time::Duration,
    ) -> Result<Vec<u8>, String> {
        let generation = ensure_pdf_font_cache(root, "1-1", generate, wait, POLL)?;
        let list = pdf_font_list(generation.dir())?;
        Ok(std::fs::read(list).unwrap())
    }

    #[test]
    fn an_existing_font_cache_is_used_without_building_it() {
        let (base, root) = root_without_cache();
        built_cache(&root, b"cache");

        let list = pdf_list_for_export(&root, |_: &std::path::Path| panic!("built again"), WAIT);

        assert_eq!(list, Ok(b"cache".to_vec()));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_missing_font_cache_is_built_before_the_pdf() {
        let (base, root) = root_without_cache();

        let list = pdf_list_for_export(
            &root,
            |fontdata: &std::path::Path| {
                write_cache(fontdata, b"new");
                true
            },
            WAIT,
        );

        assert_eq!(list, Ok(b"new".to_vec()));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn no_pdf_when_the_font_cache_cannot_be_built() {
        let (base, root) = root_without_cache();

        let list = pdf_list_for_export(&root, |_: &std::path::Path| false, WAIT);

        let error = list.expect_err("a PDF without the font cache loses its text");
        assert!(error.starts_with(FONT_CACHE_ERROR), "{}", error);
        assert!(error.contains("Failed"), "{}", error);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn no_pdf_when_another_instance_keeps_building_past_the_wait() {
        let (base, root) = root_without_cache();
        let _held = crate::temp_layout::take_lock(&root.join("fonts.lock")).unwrap();

        let list = pdf_list_for_export(
            &root,
            |_: &std::path::Path| panic!("built while another instance holds the lock"),
            std::time::Duration::from_millis(200),
        );

        let error = list.expect_err("a PDF without the font cache loses its text");
        assert!(error.starts_with(FONT_CACHE_ERROR), "{}", error);
        assert!(error.contains("GaveUp"), "{}", error);
        let _ = std::fs::remove_dir_all(&base);
    }

    // A generation that lost font_selection.bin is incomplete: a new one is
    // built, not that one used.
    #[test]
    fn a_cache_without_its_selection_file_is_rebuilt() {
        let (base, root) = root_without_cache();
        let old = built_cache(&root, b"old");
        std::fs::remove_file(old.join("font_selection.bin")).unwrap();

        assert!(crate::temp_layout::current_font_generation(&root).is_none());
        let list = pdf_list_for_export(
            &root,
            |fontdata: &std::path::Path| {
                write_cache(fontdata, b"new");
                true
            },
            WAIT,
        );

        assert_eq!(list, Ok(b"new".to_vec()));
        let current = crate::temp_layout::current_font_generation(&root).unwrap();
        assert_eq!(std::fs::read(current.dir().join("font_selection.bin")).unwrap(), b"new");
        let _ = std::fs::remove_dir_all(&base);
    }

    // The files land but the run still fails (here its marker cannot be
    // written): the generation is not published, so nothing passes for ready.
    #[test]
    fn no_pdf_when_the_new_generation_cannot_be_published() {
        let (base, root) = root_without_cache();

        let list = pdf_list_for_export(
            &root,
            |fontdata: &std::path::Path| {
                write_cache(fontdata, b"new");
                // The marker is renamed into place; a folder there refuses it.
                std::fs::create_dir(fontdata.join(crate::temp_layout::FONTS_MARKER)).unwrap();
                true
            },
            WAIT,
        );

        assert!(crate::temp_layout::current_font_generation(&root).is_none());
        let error = list.expect_err("a failed build is not a usable cache");
        assert!(error.starts_with(FONT_CACHE_ERROR), "{}", error);
        assert!(error.contains("Failed"), "{}", error);
        let _ = std::fs::remove_dir_all(&base);
    }
}
