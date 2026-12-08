// What the app does to run x2t that needs no Tauri. The file uses only std and
// never names crate:: or tauri, so another crate can include it with #[path]
// and run x2t with exactly the app's code. Log lines go out through a `log`
// parameter, without the prefix the app adds.

#[path = "fallback_fonts.rs"]
pub mod fallback_fonts;

use fallback_fonts::FallbackFont;

// x2t is a console program; without this flag Windows opens a console window for it.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

// On Windows, resource_dir() and canonicalize() return \\?\C:\... paths. x2t
// copies whatever spelling it is given into its font cache, and its PDF export
// cannot open fonts listed under that prefix, so paths handed to x2t drop it.
// Only drive and UNC forms have a plain spelling (C:\..., \\server\...); any
// other form, such as \\?\Volume{GUID}\..., is kept as it is.
pub fn strip_extended_prefix(p: &std::path::Path) -> std::path::PathBuf {
    let s = p.to_string_lossy();
    let Some(rest) = s.strip_prefix(r"\\?\") else {
        return p.to_path_buf();
    };
    let bytes = rest.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        std::path::PathBuf::from(rest)
    } else if let Some(share) = rest
        .get(..4)
        .filter(|head| head.eq_ignore_ascii_case(r"UNC\"))
        .map(|_| &rest[4..])
    {
        std::path::PathBuf::from(format!(r"\\{}", share))
    } else {
        p.to_path_buf()
    }
}

pub fn is_x2t_binary(name: &str) -> bool {
    if cfg!(target_os = "windows") {
        (name.starts_with("x2t-") || name == "x2t.exe") && name.ends_with(".exe")
    } else {
        (name.starts_with("x2t-") && !name.contains('.')) || name == "x2t"
    }
}

// The x2t the PDF export and the font scan run, and on Windows and Linux every
// other conversion too: the first match in x2t_search_dirs.
pub fn find_x2t(
    binaries_dir: &std::path::Path,
    exe_dir: Option<&std::path::Path>,
) -> Result<std::path::PathBuf, String> {
    for dir in &x2t_search_dirs(binaries_dir, exe_dir) {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if is_x2t_binary(&name) {
                    return Ok(entry.path());
                }
            }
        }
    }
    Err("x2t executable not found".to_string())
}

// Windows: binaries\ only. x2t ships there with its libraries and the Visual
// C++ runtime, and the loader looks in the executable's own folder before
// System32, so an older runtime installed system-wide never wins.
// Elsewhere: binaries/, then its parent, then Contents/MacOS, then `exe_dir`
// (the folder of the app's executable). The .deb ships x2t in binaries/ only:
// x2t reads DoctRenderer.config from the folder its own file is in, links
// resolved, and that file ships in binaries/. A .app also has x2t in
// binaries/, so its PDF export and font scan never run the sidecar in
// Contents/MacOS that its other conversions use. A build run from the target
// folder has no binaries/ and finds the sidecar Tauri copies next to the app.
fn x2t_search_dirs(
    binaries_dir: &std::path::Path,
    exe_dir: Option<&std::path::Path>,
) -> Vec<std::path::PathBuf> {
    if cfg!(target_os = "windows") {
        return vec![binaries_dir.to_path_buf()];
    }
    let mut dirs = vec![
        binaries_dir.to_path_buf(),
        binaries_dir.parent().unwrap_or(binaries_dir).to_path_buf(),
    ];
    let macos_dir = binaries_dir
        .parent()
        .and_then(|resources| resources.parent())
        .map(|contents| contents.join("MacOS"));
    if let Some(macos_dir) = macos_dir.filter(|dir| dir.exists()) {
        dirs.push(macos_dir);
    }
    if let Some(exe_dir) = exe_dir {
        dirs.push(exe_dir.to_path_buf());
    }
    dirs
}

// The longest an x2t run may take before it is killed. The app also runs on a
// Raspberry Pi 3 with 1 GB of RAM, so both are far above what a run needs.
// A document conversion (open, save, export, print, PDF save) works on files
// of up to 512 MB as Editor.bin and 256 MB as PDF (protocol_limits.rs), which
// can take minutes there.
pub const DOCUMENT_TIME_LIMIT: std::time::Duration = std::time::Duration::from_secs(30 * 60);
// The font scan takes about 30 s on a Raspberry Pi (main.rs), more with many
// fonts installed.
pub const FONT_SCAN_TIME_LIMIT: std::time::Duration = std::time::Duration::from_secs(10 * 60);

// How often a running x2t is checked for its end: std has no wait with a time
// limit, so the wait polls.
const X2T_POLL: std::time::Duration = std::time::Duration::from_millis(20);

#[derive(Debug)]
pub enum X2tRunError {
    Spawn(std::io::Error),
    Wait(std::io::Error),
    TimedOut(std::time::Duration),
}

impl std::fmt::Display for X2tRunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            X2tRunError::Spawn(error) => write!(f, "Failed to spawn x2t: {}", error),
            X2tRunError::Wait(error) => write!(f, "Failed to wait for x2t: {}", error),
            X2tRunError::TimedOut(limit) => write!(f, "x2t timed out after {} s", limit.as_secs()),
        }
    }
}

// Runs `cmd` as Command::output does (empty stdin, stdout and stderr
// collected, exit status), but kills it once it has run for `limit`. Each pipe
// is read on its own thread, so x2t never blocks on a full pipe. A killed x2t
// is reaped before this returns, so whatever the caller holds for the run (the
// PDF work folder, fonts.lock) is released only once x2t is gone. Processes x2t
// itself started are not killed.
pub fn run_with_time_limit(
    cmd: &mut std::process::Command,
    limit: std::time::Duration,
) -> Result<std::process::Output, X2tRunError> {
    use std::process::Stdio;
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(X2tRunError::Spawn)?;
    let stdout = read_in_thread(child.stdout.take());
    let stderr = read_in_thread(child.stderr.take());
    // On an error the reader threads are left to end when the pipes close.
    let status = wait_with_limit(&mut child, limit)?;
    Ok(std::process::Output {
        status,
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    })
}

fn read_in_thread<R: std::io::Read + Send + 'static>(
    pipe: Option<R>,
) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut bytes);
        }
        bytes
    })
}

fn wait_with_limit(
    child: &mut std::process::Child,
    limit: std::time::Duration,
) -> Result<std::process::ExitStatus, X2tRunError> {
    let started = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => {}
            Err(error) => {
                kill_and_reap(child);
                return Err(X2tRunError::Wait(error));
            }
        }
        if started.elapsed() >= limit {
            kill_and_reap(child);
            return Err(X2tRunError::TimedOut(limit));
        }
        std::thread::sleep(X2T_POLL);
    }
}

// SIGKILL on Linux and macOS, TerminateProcess on Windows; wait() returns once
// the process is gone.
fn kill_and_reap(child: &mut std::process::Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// Where to write the params file x2t is invoked with. Every path inside the
/// XML is absolute, so the file does not need to sit next to the output; the
/// print path has always written it into temp_dir and works on all three
/// platforms. Keeping it there is what stops a PDF export from leaving
/// `x2t_params.xml` behind in the user's folder (#35), which the cleanup after
/// the run cannot guarantee on its own (a crash or a kill skips it). The name
/// is unique per call so two conversions in the same session cannot clobber
/// each other's params.
pub fn params_path(temp_dir: &std::path::Path, tag: &str) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU32, Ordering};
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
    temp_dir.join(format!(
        "x2t_params_{}_{}_{}.xml",
        tag,
        std::process::id(),
        unique
    ))
}

/// Start of the error a PDF export or print returns when there is no font
/// cache, so the frontend can say why instead of showing a generic error.
pub const FONT_CACHE_ERROR: &str = "font-cache-unavailable";

// The font list x2t gets for a PDF. Never the one bundled in binaries/: it has
// no font selection table, and a PDF made with it loses its text.
pub fn pdf_font_list(fontdata_dir: &std::path::Path) -> Result<std::path::PathBuf, String> {
    let allfonts_js = fontdata_dir.join("AllFonts.js");
    if is_nonempty_file(&allfonts_js) {
        Ok(allfonts_js)
    } else {
        Err(format!(
            "{}: {} is missing",
            FONT_CACHE_ERROR,
            allfonts_js.display()
        ))
    }
}

// The absolute path x2t gets in its params. Without the \\?\ prefix: x2t has
// no second place to look when it cannot open the font cache under it.
fn path_for_x2t(path: &std::path::Path) -> std::path::PathBuf {
    let absolute = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    strip_extended_prefix(&absolute)
}

fn path_error(action: &str, path: &std::path::Path, error: std::io::Error) -> String {
    format!("{} {}: {}", action, path.display(), error)
}

fn create_dir(path: &std::path::Path) -> Result<(), String> {
    std::fs::create_dir_all(path).map_err(|e| path_error("Failed to create directory", path, e))
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn copy_file(source: &std::path::Path, destination: &std::path::Path) -> Result<u64, String> {
    if source == destination {
        return std::fs::metadata(source)
            .map(|metadata| metadata.len())
            .map_err(|e| path_error("Failed to read source file", source, e));
    }
    if let (Ok(source_path), Ok(destination_path)) = (
        std::fs::canonicalize(source),
        std::fs::canonicalize(destination),
    ) {
        if source_path == destination_path {
            return std::fs::metadata(source)
                .map(|metadata| metadata.len())
                .map_err(|e| path_error("Failed to read source file", source, e));
        }
    }
    if let Some(parent) = destination.parent() {
        create_dir(parent)?;
    }
    std::fs::copy(source, destination).map_err(|e| {
        format!(
            "Failed to copy {} to {}: {}",
            source.display(),
            destination.display(),
            e
        )
    })
}

pub fn write_file(path: &std::path::Path, contents: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        create_dir(parent)?;
    }
    std::fs::write(path, contents).map_err(|e| path_error("Failed to write file", path, e))
}

fn is_nonempty_file(path: &std::path::Path) -> bool {
    std::fs::metadata(path)
        .map(|metadata| metadata.is_file() && metadata.len() > 0)
        .unwrap_or(false)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn symlink_path(source: &std::path::Path, destination: &std::path::Path) -> Result<(), String> {
    if let Some(parent) = destination.parent() {
        create_dir(parent)?;
    }
    std::os::unix::fs::symlink(source, destination).map_err(|e| {
        format!(
            "Failed to link {} to {}: {}",
            source.display(),
            destination.display(),
            e
        )
    })
}

// The folder that holds x2t's *.framework bundles: Contents/Frameworks of a
// .app, or binaries/ itself when the frameworks sit next to x2t, as
// get-x2t-ci.sh leaves them. None for an x2t that links plain dylibs.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn x2t_frameworks_dir(binaries_dir: &std::path::Path) -> Option<std::path::PathBuf> {
    let bundled = binaries_dir.parent()?.parent()?.join("Frameworks");
    if bundled.is_dir() {
        return Some(bundled);
    }
    let has_framework = std::fs::read_dir(binaries_dir).ok()?.flatten().any(|entry| {
        entry.path().is_dir() && entry.file_name().to_string_lossy().ends_with(".framework")
    });
    has_framework.then(|| binaries_dir.to_path_buf())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn reset_work_dir(work_dir: &std::path::Path) -> Result<(), String> {
    if work_dir.exists() {
        std::fs::remove_dir_all(work_dir)
            .map_err(|e| path_error("Failed to reset PDF work directory", work_dir, e))?;
    }
    create_dir(work_dir)
}

// Every PDF run on Linux and macOS rebuilds <temp>/x2t-workdir, removing it
// first, and its x2t then runs from that folder. Two runs in one instance (an
// export and a print at once) would remove the folder from under the first
// x2t, so the rebuild and the x2t run go one at a time per temp dir.
#[cfg(any(target_os = "linux", target_os = "macos"))]
static WORK_DIRS_IN_USE: std::sync::Mutex<std::collections::BTreeSet<std::path::PathBuf>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());
#[cfg(any(target_os = "linux", target_os = "macos"))]
static WORK_DIR_RELEASED: std::sync::Condvar = std::sync::Condvar::new();

// A hung x2t holds the folder until DOCUMENT_TIME_LIMIT kills it. A run that
// waits longer than this fails instead of waiting with it.
#[cfg(any(target_os = "linux", target_os = "macos"))]
const WORK_DIR_WAIT: std::time::Duration = std::time::Duration::from_secs(120);

#[cfg(any(target_os = "linux", target_os = "macos"))]
struct WorkDirHold {
    temp_dir: std::path::PathBuf,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl Drop for WorkDirHold {
    fn drop(&mut self) {
        let mut in_use = WORK_DIRS_IN_USE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        in_use.remove(&self.temp_dir);
        WORK_DIR_RELEASED.notify_all();
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn hold_work_dir(
    temp_dir: &std::path::Path,
    wait: std::time::Duration,
) -> Result<WorkDirHold, String> {
    let in_use = WORK_DIRS_IN_USE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (mut in_use, waited) = WORK_DIR_RELEASED
        .wait_timeout_while(in_use, wait, |in_use| in_use.contains(temp_dir))
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if waited.timed_out() {
        return Err(format!(
            "PDF work directory in {} still in use by another conversion after {}s",
            temp_dir.display(),
            wait.as_secs()
        ));
    }
    in_use.insert(temp_dir.to_path_buf());
    Ok(WorkDirHold {
        temp_dir: temp_dir.to_path_buf(),
    })
}

// The paths are relative to x2t's folder, where DoctRenderer looks for this
// file. Windows installs it as a resource; Linux and macOS write it to their
// work folder.
#[cfg(any(target_os = "linux", target_os = "macos", test))]
const DOCTRENDERER_CONFIG_PARENT: &str = include_str!("../resources/DoctRenderer.config");

const DOCTRENDERER_EDITOR_RESOURCES: [&str; 10] = [
    "sdkjs/common/Native/native.js",
    "sdkjs/common/Native/jquery_native.js",
    "sdkjs/common/libfont/engine/fonts_native.js",
    "sdkjs/word/sdk-all-min.js",
    "sdkjs/word/sdk-all.js",
    "sdkjs/cell/sdk-all-min.js",
    "sdkjs/cell/sdk-all.js",
    "sdkjs/slide/sdk-all-min.js",
    "sdkjs/slide/sdk-all.js",
    "web-apps/vendor/xregexp/xregexp-all-min.js",
];

fn validate_editor_resources(editors_dir: &std::path::Path) -> Result<(), String> {
    for relative_path in DOCTRENDERER_EDITOR_RESOURCES {
        let source = editors_dir.join(relative_path);
        if !is_nonempty_file(&source) {
            return Err(format!(
                "Missing or empty DoctRenderer resource: {}",
                source.display()
            ));
        }
    }
    Ok(())
}

// A path with &, < or > anywhere makes the params XML invalid and x2t exits 88
// without writing anything; x2t decodes the entities back, so the file keeps
// its literal name. Every value goes in element text, never in an attribute.
fn xml_escape(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            _ => escaped.push(c),
        }
    }
    escaped
}

// x2t loads nothing from the network or from local paths named inside a
// document. Every params XML the app writes ends with this block.
pub fn x2t_options_xml() -> &'static str {
    "<options>\n\
<allowPrivateIP>false</allowPrivateIP>\n\
<allowNetworkRequest>false</allowNetworkRequest>\n\
</options>\n"
}

// Windows takes "/" as a separator too. On Linux and macOS "\" is an ordinary
// character of a file name, so the path stays as it is.
fn x2t_path(path: &str) -> String {
    if cfg!(target_os = "windows") {
        return path.replace('\\', "/");
    }
    path.to_string()
}

// The format x2t writes when a document is opened or inserted.
pub const EDITOR_BIN_FORMAT: i32 = 8192;

// The x2t family of every spreadsheet format detect_format returns (257-266):
// AVS_OFFICESTUDIO_FILE_SPREADSHEET in core/Common/OfficeFileFormats.h.
const SPREADSHEET_FAMILY: i32 = 0x0100;

pub fn is_spreadsheet_format(format: i32) -> bool {
    format & 0xFF00 == SPREADSHEET_FAMILY
}

// The font folder for a conversion to Editor.bin. Without m_sFontDir x2t scans
// every system font file on each open; with it, it reads that folder's
// font_selection.bin and never writes there (core ApplicationFonts.cpp,
// InitializeFromFolder). Other conversions and a missing folder get nothing.
// Nor does a spreadsheet: it saves the column widths x2t computes from the
// metrics of its default font, and with the folder a quoted font name (as
// LibreOffice writes any name with a space) is measured with another font.
pub fn editor_bin_font_dir_xml(
    format_from: i32,
    format_to: i32,
    font_dir: Option<&std::path::Path>,
) -> String {
    if format_to != EDITOR_BIN_FORMAT {
        return String::new();
    }
    if is_spreadsheet_format(format_from) {
        return String::new();
    }
    let Some(font_dir) = font_dir else {
        return String::new();
    };
    let font_dir = strip_extended_prefix(font_dir);
    let path = x2t_path(&font_dir.to_string_lossy());
    format!("<m_sFontDir>{}</m_sFontDir>\n", xml_escape(&path))
}

// Paths are passed raw and escaped here, once. `extra` is already XML: the
// numeric CSV/TXT elements from TextOptions::xml_elements and the font folder
// from editor_bin_font_dir_xml.
pub fn convert_params_xml(
    input: &str,
    output: &str,
    format_to: i32,
    temp_dir: &str,
    extra: &str,
) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<TaskQueueDataConvert xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"
                      xmlns:xsd="http://www.w3.org/2001/XMLSchema">
<m_sFileFrom>{}</m_sFileFrom>
<m_sFileTo>{}</m_sFileTo>
<m_nFormatTo>{}</m_nFormatTo>
<m_sTempDir>{}</m_sTempDir>
{}{}</TaskQueueDataConvert>"#,
        xml_escape(&x2t_path(input)),
        xml_escape(&x2t_path(output)),
        format_to,
        xml_escape(&x2t_path(temp_dir)),
        extra,
        x2t_options_xml(),
    )
}

// x2t 10 writes "<this name>/<x2t version>" into what it saves: <Application>
// in docProps/app.xml, meta:generator in ODF and /Producer and /Creator in PDF.
// It reads the name from the APPLICATION_NAME variable, "ONLYOFFICE" without it.
pub const APPLICATION_NAME: &str = "Euro-Office-Lite";

// The variables every x2t run gets, on every platform.
pub fn x2t_common_env() -> Vec<(&'static str, std::ffi::OsString)> {
    vec![("APPLICATION_NAME", APPLICATION_NAME.into())]
}

// The variables the app sets when it runs x2t for an open, save or export:
// the common ones, and the library folder on Linux. The folder goes through
// to_string_lossy, as the sidecar call always passed it.
pub fn convert_env(binaries_dir: &std::path::Path) -> Vec<(&'static str, std::ffi::OsString)> {
    let mut env = x2t_common_env();
    #[cfg(target_os = "linux")]
    env.push((
        "LD_LIBRARY_PATH",
        binaries_dir.to_string_lossy().into_owned().into(),
    ));
    #[cfg(not(target_os = "linux"))]
    let _ = binaries_dir;
    env
}

fn pdf_params_xml(input: &str, output: &str, fonts_dir: &str, allfonts: &str) -> String {
    pdf_params_xml_with(input, output, fonts_dir, allfonts, "")
}

// x2t reads the editor's changes from changes/ next to the input PDF and
// writes the input with them applied. Its own scratch files go to `scratch`,
// and the changes stay out of the output folder.
fn pdf_changes_params(scratch: &str) -> String {
    format!(
        "<m_nFormatFrom>513</m_nFormatFrom>
<m_bFromChanges>true</m_bFromChanges>
<m_bDontSaveAdditional>true</m_bDontSaveAdditional>
<m_sTempDir>{}</m_sTempDir>
",
        xml_escape(&scratch.replace('\\', "/"))
    )
}

// Paths are passed raw and escaped here, once. `extra` is already XML.
fn pdf_params_xml_with(
    input: &str,
    output: &str,
    fonts_dir: &str,
    allfonts: &str,
    extra: &str,
) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<TaskQueueDataConvert xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"
                      xmlns:xsd="http://www.w3.org/2001/XMLSchema">
<m_sFileFrom>{}</m_sFileFrom>
<m_sFileTo>{}</m_sFileTo>
<m_nFormatTo>513</m_nFormatTo>
<m_bEmbeddedFonts>true</m_bEmbeddedFonts>
<m_sFontDir>{}</m_sFontDir>
<m_sAllFontsPath>{}</m_sAllFontsPath>
{}{}</TaskQueueDataConvert>"#,
        xml_escape(input),
        xml_escape(output),
        xml_escape(&fonts_dir.replace('\\', "/")),
        xml_escape(&allfonts.replace('\\', "/")),
        extra,
        x2t_options_xml(),
    )
}

// The LCIDs accepted for a spreadsheet's PDF: a language ID in the low 16 bits
// and a sort ID in the next 4, the most a Windows LCID holds (MAKELCID).
const LCID_RANGE: std::ops::RangeInclusive<i64> = 1..=0xF_FFFF;

// The locale chosen in the spreadsheet editor, as the bridge sends it. A value
// outside LCID_RANGE is refused.
pub fn checked_lcid(lcid: Option<i64>) -> Result<Option<u32>, String> {
    let Some(lcid) = lcid else {
        return Ok(None);
    };
    if !LCID_RANGE.contains(&lcid) {
        return Err(format!("Invalid locale id: {}", lcid));
    }
    Ok(Some(lcid as u32))
}

// Without m_nLcid x2t formats a spreadsheet's numbers and dates for en-US.
fn locale_params(lcid: Option<u32>) -> String {
    match lcid {
        Some(lcid) => format!("<m_nLcid>{}</m_nLcid>\n", lcid),
        None => String::new(),
    }
}

// Which sheets of a spreadsheet go into its PDF, as chosen in the editor's
// print panel or PDF export. The other editors have nothing to choose.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum SheetsInPdf {
    // What x2t prints when it is told nothing: the active sheet.
    #[default]
    Active,
    // Every visible sheet, in the order of the tabs. `ignore_print_area`
    // prints each one whole, not only the print area set on it.
    All { ignore_print_area: bool },
}

impl SheetsInPdf {
    // The choice as the bridge sends it: `all_sheets` for "All sheets", and
    // `ignore_print_area` when the editor said so with it.
    pub fn chosen(all_sheets: Option<bool>, ignore_print_area: Option<bool>) -> SheetsInPdf {
        if all_sheets != Some(true) {
            return SheetsInPdf::Active;
        }
        SheetsInPdf::All { ignore_print_area: ignore_print_area == Some(true) }
    }
}

// c_oAscPrintType.EntireWorkbook in sdkjs (common/commonDefines.js).
const PRINT_ENTIRE_WORKBOOK: u32 = 1;

// x2t hands m_sJsonParams to sdkjs as the options of the PDF (asc_nativePrint
// in cell/api.js). Without them sdkjs prints the active sheet and nothing
// else; with them, the sheets of the print type, hidden ones left out.
fn sheets_params(sheets: SheetsInPdf) -> String {
    let SheetsInPdf::All { ignore_print_area } = sheets else {
        return String::new();
    };
    format!(
        "<m_sJsonParams>{{\"spreadsheetLayout\":{{\"ignorePrintArea\":{}}},\"adjustOptions\":{{\"printType\":{}}}}}</m_sJsonParams>\n",
        ignore_print_area, PRINT_ENTIRE_WORKBOOK
    )
}

// `lcid` is the locale chosen in the spreadsheet editor, and `sheets` the
// sheets chosen there; None and Active for the other editors.
#[allow(clippy::too_many_arguments)]
pub fn convert_to_pdf(
    binaries_dir: &std::path::Path,
    exe_dir: Option<&std::path::Path>,
    input: &str,
    output: &str,
    temp_dir: &std::path::Path,
    fontdata_dir: &std::path::Path,
    log: &dyn Fn(&str),
    lcid: Option<u32>,
    sheets: SheetsInPdf,
) -> Result<String, String> {
    let extra = locale_params(lcid) + &sheets_params(sheets);
    run_x2t_to_pdf(
        binaries_dir,
        exe_dir,
        input,
        output,
        temp_dir,
        fontdata_dir,
        log,
        &extra,
        DOCUMENT_TIME_LIMIT,
    )
}

// Writes `source_pdf` with the editor's changes applied to `output`. The
// changes must already be in changes/ next to `source_pdf`.
pub fn apply_pdf_changes(
    binaries_dir: &std::path::Path,
    exe_dir: Option<&std::path::Path>,
    source_pdf: &str,
    output: &str,
    temp_dir: &std::path::Path,
    fontdata_dir: &std::path::Path,
    log: &dyn Fn(&str),
) -> Result<String, String> {
    let scratch = temp_dir.join("pdf_changes_tmp");
    reset_dir(&scratch)?;
    let result = run_x2t_to_pdf(
        binaries_dir,
        exe_dir,
        source_pdf,
        output,
        temp_dir,
        fontdata_dir,
        log,
        &pdf_changes_params(&scratch.to_string_lossy()),
        DOCUMENT_TIME_LIMIT,
    );
    let _ = std::fs::remove_dir_all(&scratch);
    result
}

fn reset_dir(dir: &std::path::Path) -> Result<(), String> {
    if dir.exists() {
        std::fs::remove_dir_all(dir).map_err(|e| path_error("Failed to reset directory", dir, e))?;
    }
    create_dir(dir)
}

#[allow(clippy::too_many_arguments)]
fn run_x2t_to_pdf(
    binaries_dir: &std::path::Path,
    exe_dir: Option<&std::path::Path>,
    input: &str,
    output: &str,
    temp_dir: &std::path::Path,
    fontdata_dir: &std::path::Path,
    log: &dyn Fn(&str),
    extra_params: &str,
    limit: std::time::Duration,
) -> Result<String, String> {
    let binaries_dir = &strip_extended_prefix(binaries_dir);
    let output_name = std::path::Path::new(output)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("unknown.pdf");
    log(&format!(
        "start platform={} output={}",
        std::env::consts::OS,
        output_name
    ));
    let x2t_exe = find_x2t(binaries_dir, exe_dir).map_err(|error| {
        log(&format!("x2t discovery failed: {}", error));
        error
    })?;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let fonts_dir = binaries_dir.join("fonts");
    let editors_dir = binaries_dir
        .parent()
        .unwrap_or(binaries_dir)
        .join("editors");

    let allfonts_js = pdf_font_list(fontdata_dir).map_err(|error| {
        log(&format!("setup failed: {}", error));
        error
    })?;

    let runtime_strategy = if cfg!(target_os = "windows") {
        "windows-direct"
    } else if cfg!(target_os = "macos") {
        "macos-workdir"
    } else {
        "linux-workdir"
    };

    validate_editor_resources(&editors_dir).map_err(|error| {
        log(&format!("setup failed: {}", error));
        error
    })?;

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let work_dir_hold = hold_work_dir(temp_dir, WORK_DIR_WAIT).map_err(|error| {
        log(&format!("setup failed: {}", error));
        error
    })?;

    #[cfg(target_os = "linux")]
    let runtime = setup_linux_workdir(
        binaries_dir,
        &x2t_exe,
        &fonts_dir,
        &fontdata_dir,
        &editors_dir,
        &allfonts_js,
        temp_dir,
    );

    #[cfg(target_os = "macos")]
    let runtime = setup_macos_workdir(
        binaries_dir,
        &x2t_exe,
        &fonts_dir,
        &fontdata_dir,
        &editors_dir,
        &allfonts_js,
        temp_dir,
    );

    #[cfg(target_os = "windows")]
    let runtime = setup_windows_direct(binaries_dir, &x2t_exe, fontdata_dir, &allfonts_js);

    let (run_dir, run_x2t, run_allfonts, run_fonts) = runtime.map_err(|error| {
        log(&format!("setup failed strategy={}: {}", runtime_strategy, error));
        error
    })?;

    let params_xml = params_path(temp_dir, "pdf");

    let fonts_dir_for_xml = path_for_x2t(&run_fonts);
    let allfonts_abs = path_for_x2t(&run_allfonts);

    let xml = pdf_params_xml_with(
        input,
        output,
        &fonts_dir_for_xml.to_string_lossy(),
        &allfonts_abs.to_string_lossy(),
        extra_params,
    );
    write_file(&params_xml, &xml)?;

    let mut cmd = pdf_command(&run_x2t, &run_dir, &params_xml, binaries_dir);
    let run = run_with_time_limit(&mut cmd, limit);
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    drop(work_dir_hold);
    let _ = std::fs::remove_file(&params_xml);
    let result = run.map_err(|error| {
        let message = error.to_string();
        log(&message);
        message
    })?;
    let code = result.status.code().unwrap_or(-999);
    let pdf_exists = std::path::Path::new(output).exists();
    let pdf_size = std::fs::metadata(output).map(|m| m.len()).unwrap_or(0);
    if result.status.success() {
        log(&format!("success pdf_size={}", pdf_size));
    } else {
        log(&format!(
            "failed exit={} pdf_exists={} pdf_size={}",
            code, pdf_exists, pdf_size
        ));
    }
    if !result.status.success() && !result.stdout.is_empty() {
        log(&format!("x2t stdout: {}", String::from_utf8_lossy(&result.stdout)));
    }
    if !result.status.success() && !result.stderr.is_empty() {
        log(&format!("x2t stderr: {}", String::from_utf8_lossy(&result.stderr)));
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = result.status.signal() {
            log(&format!("x2t killed by signal {}", sig));
        }
    }

    if result.status.success() {
        Ok("ok".to_string())
    } else {
        let stderr = String::from_utf8_lossy(&result.stderr);
        Err(format!(
            "x2t conversion failed (exit code {}): {}",
            code, stderr
        ))
    }
}

// The x2t run for a PDF export: from `run_dir`, with the libraries of
// `run_dir` first and those of `binaries_dir` after them on Linux.
fn pdf_command(
    run_x2t: &std::path::Path,
    run_dir: &std::path::Path,
    params_xml: &std::path::Path,
    binaries_dir: &std::path::Path,
) -> std::process::Command {
    let mut cmd = std::process::Command::new(run_x2t);
    cmd.current_dir(run_dir)
        .arg(params_xml.to_string_lossy().as_ref())
        .envs(x2t_common_env());
    #[cfg(target_os = "linux")]
    cmd.env(
        "LD_LIBRARY_PATH",
        format!("{}:{}", run_dir.display(), binaries_dir.display()),
    );
    #[cfg(target_os = "macos")]
    cmd.env("DYLD_LIBRARY_PATH", run_dir);
    #[cfg(not(target_os = "linux"))]
    let _ = binaries_dir;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Windows: x2t runs in place and nothing is written to the install folder,
/// which a Store package keeps read-only. DoctRenderer.config is installed
/// next to x2t, and the font list and font_selection.bin are read from the
/// font cache.
#[cfg(target_os = "windows")]
fn setup_windows_direct(
    binaries_dir: &std::path::Path,
    x2t_exe: &std::path::Path,
    fontdata_dir: &std::path::Path,
    allfonts_js: &std::path::Path,
) -> Result<
    (
        std::path::PathBuf,
        std::path::PathBuf,
        std::path::PathBuf,
        std::path::PathBuf,
    ),
    String,
> {
    let config = binaries_dir.join("DoctRenderer.config");
    if !is_nonempty_file(&config) {
        return Err(format!("{} is missing", config.display()));
    }
    Ok((
        binaries_dir.to_path_buf(),
        x2t_exe.to_path_buf(),
        allfonts_js.to_path_buf(),
        fontdata_dir.to_path_buf(),
    ))
}

/// Linux: build a writable work directory because installed resources are read-only.
#[cfg(target_os = "linux")]
fn setup_linux_workdir(
    binaries_dir: &std::path::Path,
    x2t_exe: &std::path::Path,
    fonts_dir: &std::path::Path,
    fontdata_dir: &std::path::Path,
    editors_dir: &std::path::Path,
    allfonts_js: &std::path::Path,
    temp_dir: &std::path::Path,
) -> Result<
    (
        std::path::PathBuf,
        std::path::PathBuf,
        std::path::PathBuf,
        std::path::PathBuf,
    ),
    String,
> {
    let work_dir = temp_dir.join("x2t-workdir");
    reset_work_dir(&work_dir)?;
    let work_binaries = work_dir.join("binaries");
    let work_editors = work_dir.join("editors");
    let work_dictionaries = work_dir.join("dictionaries");

    create_dir(&work_binaries)?;
    create_dir(&work_editors.join("sdkjs/common/Native"))?;
    create_dir(&work_editors.join("sdkjs/common/libfont/engine"))?;
    create_dir(&work_editors.join("sdkjs/word"))?;
    create_dir(&work_editors.join("web-apps/vendor/xregexp"))?;
    create_dir(&work_dictionaries)?;

    let work_x2t = work_binaries.join("x2t");
    symlink_path(x2t_exe, &work_x2t)?;

    let entries = std::fs::read_dir(binaries_dir)
        .map_err(|e| path_error("Failed to read binaries directory", binaries_dir, e))?;
    for entry in entries {
        let entry =
            entry.map_err(|e| path_error("Failed to read binaries entry", binaries_dir, e))?;
        let name = entry.file_name().to_string_lossy().to_string();
        if name.ends_with(".so")
            || name.contains(".so.")
            || name.ends_with(".dat")
            || name == "package.config"
        {
            symlink_path(&entry.path(), &work_binaries.join(&name))?;
        }
    }

    // A real folder, not a link to the installed one: the PDF export looks for
    // font_selection.bin in m_sFontDir, and without it falls back to the bundled
    // fonts only, so Arabic or Hebrew text loses its glyphs.
    let work_fonts = work_binaries.join("fonts");
    create_dir(&work_fonts)?;
    let font_entries = std::fs::read_dir(fonts_dir)
        .map_err(|e| path_error("Failed to read fonts directory", fonts_dir, e))?;
    for entry in font_entries {
        let entry = entry.map_err(|e| path_error("Failed to read fonts entry", fonts_dir, e))?;
        // The cache's copy goes in below; a link here would make that copy
        // write through it into the read-only install.
        if entry.path().is_file() && entry.file_name() != "font_selection.bin" {
            symlink_path(&entry.path(), &work_fonts.join(entry.file_name()))?;
        }
    }

    let fontsel_src = fontdata_dir.join("font_selection.bin");
    if is_nonempty_file(&fontsel_src) {
        copy_file(&fontsel_src, &work_binaries.join("font_selection.bin"))?;
        copy_file(&fontsel_src, &work_fonts.join("font_selection.bin"))?;
    }

    let work_allfonts = work_binaries.join("AllFonts.js");
    copy_file(allfonts_js, &work_allfonts)?;
    copy_file(allfonts_js, &work_editors.join("sdkjs/common/AllFonts.js"))?;
    write_file(
        &work_binaries.join("DoctRenderer.config"),
        DOCTRENDERER_CONFIG_PARENT,
    )?;
    link_editor_resources(editors_dir, &work_editors)?;

    Ok((work_binaries, work_x2t, work_allfonts, work_fonts))
}

/// macOS: never modify the signed .app bundle. Build the complete mutable
/// DoctRenderer layout in the application temp directory.
#[cfg(target_os = "macos")]
fn setup_macos_workdir(
    binaries_dir: &std::path::Path,
    x2t_exe: &std::path::Path,
    fonts_dir: &std::path::Path,
    fontdata_dir: &std::path::Path,
    editors_dir: &std::path::Path,
    allfonts_js: &std::path::Path,
    temp_dir: &std::path::Path,
) -> Result<
    (
        std::path::PathBuf,
        std::path::PathBuf,
        std::path::PathBuf,
        std::path::PathBuf,
    ),
    String,
> {
    let work_dir = temp_dir.join("x2t-workdir");
    reset_work_dir(&work_dir)?;
    let work_binaries = work_dir.join("binaries");
    let work_editors = work_dir.join("editors");
    let work_dictionaries = work_dir.join("dictionaries");
    let work_fonts = work_binaries.join("fonts");

    create_dir(&work_binaries)?;
    create_dir(&work_fonts)?;
    create_dir(&work_editors.join("sdkjs/common/Native"))?;
    create_dir(&work_editors.join("sdkjs/common/libfont/engine"))?;
    create_dir(&work_editors.join("sdkjs/word"))?;
    create_dir(&work_editors.join("web-apps/vendor/xregexp"))?;
    create_dir(&work_dictionaries)?;

    let work_x2t = work_binaries.join("x2t");
    copy_file(x2t_exe, &work_x2t)?;

    // x2t finds its frameworks through @executable_path/../Frameworks, which
    // for this copy is work_dir/Frameworks; a link keeps them in place.
    if let Some(frameworks) = x2t_frameworks_dir(binaries_dir) {
        symlink_path(&frameworks, &work_dir.join("Frameworks"))?;
    }

    let entries = std::fs::read_dir(binaries_dir)
        .map_err(|e| path_error("Failed to read macOS binaries directory", binaries_dir, e))?;
    for entry in entries {
        let entry = entry
            .map_err(|e| path_error("Failed to read macOS binaries entry", binaries_dir, e))?;
        let name = entry.file_name().to_string_lossy().to_string();
        let is_dependency = name.ends_with(".dylib")
            || name.ends_with(".dat")
            || (name.ends_with(".config") && name != "DoctRenderer.config");
        if is_dependency {
            copy_file(&entry.path(), &work_binaries.join(&name))?;
        }
    }

    let font_entries = std::fs::read_dir(fonts_dir)
        .map_err(|e| path_error("Failed to read macOS fonts directory", fonts_dir, e))?;
    for entry in font_entries {
        let entry =
            entry.map_err(|e| path_error("Failed to read macOS font entry", fonts_dir, e))?;
        if entry.path().is_file() {
            symlink_path(&entry.path(), &work_fonts.join(entry.file_name()))?;
        }
    }

    let fontsel_src = fontdata_dir.join("font_selection.bin");
    if is_nonempty_file(&fontsel_src) {
        copy_file(&fontsel_src, &work_binaries.join("font_selection.bin"))?;
        copy_file(&fontsel_src, &work_fonts.join("font_selection.bin"))?;
    }

    let work_allfonts = work_binaries.join("AllFonts.js");
    copy_file(allfonts_js, &work_allfonts)?;
    copy_file(allfonts_js, &work_editors.join("sdkjs/common/AllFonts.js"))?;
    write_file(
        &work_binaries.join("DoctRenderer.config"),
        DOCTRENDERER_CONFIG_PARENT,
    )?;
    link_editor_resources(editors_dir, &work_editors)?;

    Ok((work_binaries, work_x2t, work_allfonts, work_fonts))
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn link_editor_resources(
    editors_dir: &std::path::Path,
    work_editors: &std::path::Path,
) -> Result<(), String> {
    for relative_path in DOCTRENDERER_EDITOR_RESOURCES {
        let source = editors_dir.join(relative_path);
        symlink_path(&source, &work_editors.join(relative_path))?;
    }
    Ok(())
}

// x2t format ids, shared with the editors: web-apps uses the same numbers in
// utils.defines.FileFormat to pick the icon and to filter the Open Recent list.
// Values from core/Common/OfficeFileFormats.h at v10.0.0.169.
pub fn detect_format(path: &std::path::Path) -> i32 {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase());
    match ext.as_deref() {
        Some("docx") => 65,
        Some("doc") => 66,
        Some("odt") => 67,
        Some("rtf") => 68,
        Some("txt") => 69,
        Some("docm") => 75,
        Some("dotx") => 76,
        Some("dotm") => 77,
        Some("fodt") => 78,
        Some("ott") => 79,
        Some("xlsx") => 257,
        Some("xls") => 258,
        Some("ods") => 259,
        Some("csv") => 260,
        Some("xlsm") => 261,
        Some("xltx") => 262,
        Some("xltm") => 263,
        Some("xlsb") => 264,
        Some("fods") => 265,
        Some("ots") => 266,
        Some("pptx") => 129,
        Some("ppt") => 130,
        Some("odp") => 131,
        Some("ppsx") => 132,
        Some("pptm") => 133,
        Some("ppsm") => 134,
        Some("potx") => 135,
        Some("potm") => 136,
        Some("fodp") => 137,
        Some("otp") => 138,
        Some("pdf") => 513,
        _ => 0,
    }
}

// File managers on Linux create 0-byte files from their "New document" menu and
// opening one is an ordinary desktop flow, so an empty file is treated as a new
// document that saves back to that path (#33, proposed by the reporter).
// The blank template only decides which editor opens: the format written on the
// first save comes from detect_format on the destination, so a 0-byte .odt is
// edited in Word and saved as ODT.
//
// Deliberately absent: pdf (nothing to edit) and the legacy doc/xls/ppt
// (writing those back is not validated), which keep the plain rejection; and
// txt and csv, which x2t refuses when empty (exit 88), so they get the open
// error too.
pub fn blank_template_for(path: &std::path::Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_lowercase();
    match ext.as_str() {
        "docx" | "odt" | "rtf" => Some("templates/blank.docx"),
        "xlsx" | "ods" => Some("templates/blank.xlsx"),
        "pptx" | "odp" => Some("templates/blank.pptx"),
        _ => None,
    }
}

pub fn is_empty_file(path: &std::path::Path) -> bool {
    std::fs::metadata(path)
        .map(|metadata| metadata.len() == 0)
        .unwrap_or(false)
}

// The extensions the app converts to Editor.bin: those the open dialog offers,
// but PDF (open_pdf reads it as it is), those the insert, compare and merge
// dialogs offer (file_dialogs.rs), and xltm, potm and ppsm, which x2t converts
// like the others of their family. A file under any other is refused.
pub const CONVERTED_EXTENSIONS: [&str; 30] = [
    "docx", "doc", "docm", "dotx", "dotm", "odt", "ott", "fodt", "rtf", "txt",
    "xlsx", "xls", "xlsm", "xltx", "xltm", "xlsb", "ods", "ots", "fods", "csv",
    "pptx", "ppt", "pptm", "ppsx", "ppsm", "potx", "potm", "odp", "otp", "fodp",
];

pub fn is_converted_extension(path: &std::path::Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    CONVERTED_EXTENSIONS.contains(&ext.to_lowercase().as_str())
}

// x2t picks the format of a file that is not a CFB from its first
// MIN_SIZE_BUFFER (4096) bytes, and looks for the end of an HTML document in
// its last 4096 (core/Common/OfficeFileFormatChecker2.cpp at v10.0.0.169,
// isOfficeFile).
pub const X2T_HEAD_LEN: usize = 4096;
// minizip looks for the end of a ZIP's central directory in the last 0xFFFF
// bytes of a file (core/OfficeUtils/src/zlib-1.2.11/contrib/minizip/unzip.c,
// unz64local_SearchCentralDir), plus the 22 bytes of the record itself.
pub const ZIP_END_SEARCH_LEN: usize = 0xFFFF + 22;

// The bytes of a file the content check reads: those x2t reads to pick its
// format.
pub struct ContentSample {
    // The first X2T_HEAD_LEN bytes.
    pub head: Vec<u8>,
    // The last ZIP_END_SEARCH_LEN bytes, the whole file when it is shorter.
    pub tail: Vec<u8>,
}

impl ContentSample {
    pub fn read(path: &std::path::Path) -> std::io::Result<ContentSample> {
        use std::io::{Read, Seek, SeekFrom};
        let mut file = std::fs::File::open(path)?;
        let mut head = Vec::new();
        (&mut file).take(X2T_HEAD_LEN as u64).read_to_end(&mut head)?;
        let size = file.metadata()?.len();
        file.seek(SeekFrom::Start(size.saturating_sub(ZIP_END_SEARCH_LEN as u64)))?;
        let mut tail = Vec::new();
        file.read_to_end(&mut tail)?;
        Ok(ContentSample { head, tail })
    }

    // minizip opens a file that starts like a ZIP or has the end of a central
    // directory in its tail: only such a file can hold a package.
    pub fn may_hold_a_package(&self) -> bool {
        is_zip(&self.head) || has_zip_end(&self.tail)
    }

    pub fn starts_like_a_cfb(&self) -> bool {
        is_cfb(&self.head)
    }

    #[cfg(test)]
    pub fn of(bytes: &[u8]) -> ContentSample {
        ContentSample {
            head: bytes[..bytes.len().min(X2T_HEAD_LEN)].to_vec(),
            tail: bytes[bytes.len().saturating_sub(ZIP_END_SEARCH_LEN)..].to_vec(),
        }
    }
}

const ZIP_SIGNATURE: &[u8] = b"PK\x03\x04";
const CFB_SIGNATURE: &[u8] = &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
const ZIP_END_SIGNATURE: &[u8] = b"PK\x05\x06";
const ZIP64_END_LOCATOR_SIGNATURE: &[u8] = b"PK\x06\x07";

// A container format must start like one; x2t would otherwise pick the format
// from the content. OOXML is a ZIP, or a CFB when it has a password; xlsb is
// always a ZIP. ODF is always a ZIP, flat ODF an XML document whose root is
// office:document. Word 97-2003, Excel 97-2003 and PowerPoint 97-2003 are
// CFB; the legacy extensions also take the other content x2t converts under
// them, noted on their lines below. HTML is never
// accepted, because x2t picks the format from the content. An .rtf starts
// like one, after an optional BOM and blank space. A TXT or CSV is read from
// its UTF-32 or UTF-16 copy (text_import::prepare_read_copy). An extension outside
// CONVERTED_EXTENSIONS, or none, is refused. A file that starts like a ZIP
// must also open as one (converter.rs). Content that is neither a CFB nor a
// ZIP must not hold what x2t would read as another format first.
pub fn content_matches_extension(path: &std::path::Path, content: &ContentSample) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let head = content.head.as_slice();
    let zip = is_zip(head);
    let cfb = is_cfb(head);
    let ext = ext.to_lowercase();
    let text = !zip && !cfb && !x2t_finds_another_format(&ext, content);
    match ext.as_str() {
        "docx" | "docm" | "dotx" | "dotm" => zip || cfb,
        "xlsx" | "xlsm" | "xltx" | "xltm" => zip || cfb,
        "pptx" | "pptm" | "potx" | "potm" | "ppsx" | "ppsm" => zip || cfb,
        "xlsb" => zip,
        "odt" | "ods" | "odp" | "ott" | "ots" | "otp" => zip,
        // Word 97-2003 (CFB), a DOCX renamed to .doc (ZIP) or an RTF saved as .doc.
        "doc" => cfb || zip || (text && starts_with_rtf(head)),
        // Excel 97-2003 (CFB), an XLSX renamed to .xls (ZIP) or Excel 2003 XML.
        "xls" => cfb || zip || (text && is_spreadsheet_ml(head)),
        // PowerPoint 97-2003 (CFB) or a PPTX renamed to .ppt (ZIP).
        "ppt" => cfb || zip,
        "rtf" => text && starts_with_rtf(head),
        "fodt" | "fods" | "fodp" => text && is_flat_odf(head),
        "txt" | "csv" => text,
        _ => false,
    }
}

fn is_zip(head: &[u8]) -> bool {
    head.starts_with(ZIP_SIGNATURE)
}

fn is_cfb(head: &[u8]) -> bool {
    head.starts_with(CFB_SIGNATURE)
}

// What x2t looks for before it gets to the format the extension names, in a
// file that is neither a CFB nor a ZIP: a ZIP after other data, an Office
// document in a single XML, which only an .xls of Excel 2003 XML may be, and
// HTML or MHT, refused even where x2t would find RTF first.
fn x2t_finds_another_format(ext: &str, content: &ContentSample) -> bool {
    has_zip_end(&content.tail)
        || flat_ooxml_under_another_extension(ext, &content.head)
        || x2t_reads_as_html(content)
        || x2t_reads_as_mht(&content.head)
}

fn flat_ooxml_under_another_extension(ext: &str, head: &[u8]) -> bool {
    match x2t_flat_ooxml(head) {
        None => false,
        Some(FlatOoxml::Excel2003) => ext != "xls",
        Some(_) => true,
    }
}

// x2t takes a file for HTML when isHtmlFormatFile (OfficeFileFormatChecker2.cpp:156)
// finds an html tag in its first bytes, then a closing html or body tag in
// its last X2T_HEAD_LEN bytes, the whole file when shorter (:887-899). It
// checks this before flat ODF.
fn x2t_reads_as_html(content: &ContentSample) -> bool {
    let end = &content.tail[content.tail.len().saturating_sub(X2T_HEAD_LEN)..];
    html_start(&content.head) && html_end(end)
}

// "html", in any case, inside a tag opened in the first 100 bytes.
fn html_start(head: &[u8]) -> bool {
    if head.len() < 4 {
        return false;
    }
    let mut tag_open = false;
    for i in 0..(head.len() - 4).min(100) {
        match head[i] {
            b'<' => tag_open = true,
            b'>' => tag_open = false,
            _ if tag_open && head[i..i + 4].eq_ignore_ascii_case(b"html") => return true,
            _ => {}
        }
    }
    false
}

// "</html" in any case, or "</body>" in lower case.
fn html_end(bytes: &[u8]) -> bool {
    if bytes.len() <= 6 {
        return false;
    }
    (0..bytes.len() - 6).any(|i| {
        let window = &bytes[i..];
        window[..6].eq_ignore_ascii_case(b"</html") || window.starts_with(b"</body>")
    })
}

// isMultiPartsHtmlFormatFile (OfficeFileFormatChecker2.cpp:113): both headers
// anywhere in the first X2T_HEAD_LEN bytes.
fn x2t_reads_as_mht(head: &[u8]) -> bool {
    contains(head, b"Content-Type: multipart/related") && contains(head, b"Content-Type: text/html")
}

// A format x2t 10.0.0.169 finds in the first X2T_HEAD_LEN bytes of a file.
struct HeadSignature {
    name: &'static str,
    found: fn(&[u8]) -> bool,
}

// The checks of COfficeFileFormatChecker::isOfficeFile that come before the
// HTML one, in its order (core/Common/OfficeFileFormatChecker2.cpp).
const HEAD_SIGNATURES_BEFORE_HTML: [HeadSignature; 8] = [
    // isBinaryDoctFormatFile, :199, called at :852.
    HeadSignature { name: "an editor document (DOCY)", found: |head| head.starts_with(b"DOCY") },
    // isBinaryXlstFormatFile, :209, called at :856.
    HeadSignature { name: "an editor spreadsheet (XLSY)", found: |head| head.starts_with(b"XLSY") },
    // isBinaryPpttFormatFile, :219, called at :860.
    HeadSignature { name: "an editor presentation (PPTY)", found: |head| head.starts_with(b"PPTY") },
    // isBinaryVsdtFormatFile, :229, called at :864.
    HeadSignature { name: "an editor drawing (VSDY)", found: |head| head.starts_with(b"VSDY") },
    // isOOXFlatFormatFile, :1656, called at :868.
    HeadSignature { name: "an Office document in a single XML", found: |head| x2t_flat_ooxml(head).is_some() },
    // isRtfFormatFile, :103, called at :872.
    HeadSignature { name: "RTF", found: |head| head.starts_with(RTF_START) },
    // isPdfFormatFile, :239, called at :876.
    HeadSignature { name: "PDF", found: holds_pdf_header },
    // isDjvuFormatFile, :2091, called at :883.
    HeadSignature { name: "DjVu", found: |head| head.starts_with(b"AT&TFORM") },
];

// The checks that follow the HTML one, in the same order.
const HEAD_SIGNATURES_AFTER_HTML: [HeadSignature; 6] = [
    // isFB2FormatFile, :2114, called at :900.
    HeadSignature { name: "FictionBook", found: fb2_start },
    // isOpenOfficeFlatFormatFile, :1597, called at :904.
    HeadSignature { name: "flat ODF", found: holds_flat_odf_lines },
    // isDocFlatFormatFile, :522, called at :908.
    HeadSignature { name: "Word 97-2003 without a container", found: starts_like_doc_flat },
    // isXlsFlatFormatFile, :532, called at :912.
    HeadSignature { name: "Excel 97-2003 without a container", found: starts_like_xls_flat },
    // isMultiPartsHtmlFormatFile, :113, called at :916.
    HeadSignature { name: "MHT", found: x2t_reads_as_mht },
    // isHwpmlFile, :1635, called at :920.
    HeadSignature { name: "HWPML", found: holds_hwpml_tag },
];

// "%PDF-" anywhere in the head but its last byte, which x2t overwrites, unless
// the head starts with "PK".
fn holds_pdf_header(head: &[u8]) -> bool {
    if head.len() < 5 || head.starts_with(b"PK") {
        return false;
    }
    contains(&head[..head.len() - 1], b"%PDF-")
}

// "FictionBook" inside a tag opened in the first 100 bytes.
fn fb2_start(head: &[u8]) -> bool {
    const NAME: &[u8] = b"FictionBook";
    if head.len() < NAME.len() {
        return false;
    }
    let mut tag_open = false;
    for i in 0..(head.len() - NAME.len()).min(100) {
        match head[i] {
            b'<' => tag_open = true,
            b'>' => tag_open = false,
            _ if tag_open && head[i..].starts_with(NAME) => return true,
            _ => {}
        }
    }
    false
}

const FLAT_ODF_NAMESPACE: &[u8] = b"xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\"";
const FLAT_ODF_TYPES: [&[u8]; 3] = [
    b"application/vnd.oasis.opendocument.text",
    b"application/vnd.oasis.opendocument.spreadsheet",
    b"application/vnd.oasis.opendocument.presentation",
];

// The root name, the office namespace and one of the three document types,
// each anywhere in a head of 78 bytes or more.
fn holds_flat_odf_lines(head: &[u8]) -> bool {
    if head.len() < 78 {
        return false;
    }
    let named = contains(head, b"office:document") && contains(head, FLAT_ODF_NAMESPACE);
    named && FLAT_ODF_TYPES.iter().any(|kind| contains(head, kind))
}

// The first two bytes of a Word 97-2003 stream (wIdent of its FIB).
fn starts_like_doc_flat(head: &[u8]) -> bool {
    matches!(head, [0xEC | 0xDC | 0xDB, 0xA5, ..])
}

// The first bytes of an Excel BOF record of BIFF8, BIFF4, BIFF3 or BIFF2.
fn starts_like_xls_flat(head: &[u8]) -> bool {
    matches!(head, [0x09, 0x08 | 0x04 | 0x02, ..] | [0x09, 0x00, 0x04, 0x00, ..])
}

// "<!DOCTYPE HWPML" or "<HWPML" starting anywhere but in the last 8 bytes.
fn holds_hwpml_tag(head: &[u8]) -> bool {
    let searched = head.len().saturating_sub(8);
    (0..searched).any(|i| {
        let tag = &head[i..];
        tag.starts_with(b"<!DOCTYPE HWPML") || tag.starts_with(b"<HWPML")
    })
}

// What isOfficeFile finds in the bytes it reads, before it looks at the
// extension. An html tag in the first bytes ends its search there, whether or
// not the file also ends like HTML (:887-899).
fn head_signature(content: &ContentSample) -> Option<&'static str> {
    let head = content.head.as_slice();
    if let Some(signature) = HEAD_SIGNATURES_BEFORE_HTML.iter().find(|signature| (signature.found)(head)) {
        return Some(signature.name);
    }
    if html_start(head) {
        return x2t_reads_as_html(content).then_some("HTML");
    }
    let signature = HEAD_SIGNATURES_AFTER_HTML.iter().find(|signature| (signature.found)(head))?;
    Some(signature.name)
}

// The containers isOfficeFile opens before it reads any byte itself: a CFB
// (POLE::Storage::open, :715) and a ZIP (COfficeUtils::IsArchive, :790).
fn container_signature(content: &ContentSample) -> Option<&'static str> {
    if is_cfb(&content.head) {
        return Some("a compound file");
    }
    if content.may_hold_a_package() {
        return Some("a ZIP");
    }
    None
}

const UTF16_LE_BOM: &[u8] = &[0xFF, 0xFE];
const UTF16_BE_BOM: &[u8] = &[0xFE, 0xFF];

// x2t's TXT and CSV readers take a BOM over the encoding they are given
// (TxtFile/Source/TxtFormat/TxtFile.cpp:64-66,
// OOXML/Binary/Sheets/Reader/CSVReader.cpp:242-251).
fn bom_of_another_encoding(head: &[u8], own_bom: &[u8]) -> Option<&'static str> {
    let boms = [(UTF8_BOM, "UTF-8"), (UTF16_LE_BOM, "UTF-16 LE"), (UTF16_BE_BOM, "UTF-16 BE")];
    let (_, name) = boms.iter().find(|(bom, _)| *bom != own_bom && head.starts_with(bom))?;
    Some(name)
}

// The text libxml2 reads from a file without a BOM that starts with "<?" in
// UTF-16 LE, the only start it takes for UTF-16 there (xmlDetectCharEncoding).
// XmlLiteReader::FromFile skips the 00, line feed, tab and space bytes before
// it (DesktopEditor/xml/src/xmllight_private.h:110-118), so UTF-16 BE reads the
// same from its second byte.
fn xml_libxml2_decodes(head: &[u8]) -> Option<Vec<u8>> {
    let start = head.iter().position(|byte| !matches!(byte, 0x00 | b'\n' | b'\t' | b' '))?;
    let stream = &head[start..];
    if !stream.starts_with(&[b'<', 0, b'?', 0]) {
        return None;
    }
    let units: Vec<u16> = stream
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    Some(String::from_utf16_lossy(&units).into_bytes())
}

// The name, without its prefix, of the first element of an XML text: past the
// declaration, processing instructions, comments and a DOCTYPE before it.
fn first_element_local_name(xml: &[u8]) -> Option<&[u8]> {
    let mut rest = skip_space(xml);
    loop {
        let skipped = match rest {
            [b'<', b'?', ..] => skip_past(&rest[2..], b"?>"),
            [b'<', b'!', b'-', b'-', ..] => skip_past(&rest[4..], b"-->"),
            [b'<', b'!', ..] => skip_past(&rest[2..], b">"),
            _ => break,
        };
        rest = skip_space(skipped?);
    }
    let tag = rest.strip_prefix(b"<")?;
    let end = tag
        .iter()
        .position(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'/'))?;
    tag[..end].rsplit(|&byte| byte == b':').next()
}

// iXmlFile (:130, called at :942) takes a file for HTML or SVG when the first
// element libxml2 reads from it has that name. A file with any other first
// element it goes on to read by its extension.
fn xml_signature(head: &[u8]) -> Option<&'static str> {
    let xml = xml_libxml2_decodes(head)?;
    match first_element_local_name(&xml)? {
        b"html" => Some("HTML"),
        b"svg" => Some("SVG"),
        _ => None,
    }
}

// What x2t 10.0.0.169 would read the copy of a TXT or CSV as, instead of the
// text it is told to read; None when it reads it as that text. `own_bom` is the
// BOM the copy was written with, empty for none.
//
// libxml2 does not decode UTF-32 without a BOM, so iXmlFile never reads such a
// copy. It decodes UTF-16 after a BOM, and reads an element or not depending
// on all the markup of its first block: that copy, only made for a CSV, is
// taken for XML when its text starts with "<", and the type of the Editor.bin
// x2t writes from it is still checked.
pub fn text_copy_signature(content: &ContentSample, own_bom: &[u8]) -> Option<&'static str> {
    bom_of_another_encoding(&content.head, own_bom)
        .or_else(|| container_signature(content))
        .or_else(|| head_signature(content))
        .or_else(|| xml_signature(&content.head))
        .or_else(|| utf16_bom_xml_signature(&content.head, own_bom))
}

// The blank characters XML allows before its first element.
fn is_xml_space(unit: u16) -> bool {
    matches!(unit, 0x20 | 0x09 | 0x0D | 0x0A)
}

// A copy written with a UTF-16 LE BOM whose text starts with "<", past blank
// space: libxml2 may read an element from it, and x2t then reads the copy as
// XML, HTML or SVG instead of the CSV it is.
fn utf16_bom_xml_signature(head: &[u8], own_bom: &[u8]) -> Option<&'static str> {
    if own_bom != UTF16_LE_BOM {
        return None;
    }
    let text = head.strip_prefix(UTF16_LE_BOM)?;
    let first = text
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .find(|&unit| !is_xml_space(unit))?;
    (first == u16::from(b'<')).then_some("XML")
}

// The Office documents in a single XML isOOXFlatFormatFile finds
// (OfficeFileFormatChecker2.cpp:1656), in the order it looks for them.
#[derive(Debug, PartialEq, Eq)]
enum FlatOoxml {
    Word2003,
    Excel2003,
    // An OOXML package (Flat OPC) of Word, Excel or PowerPoint.
    Package,
}

const WORD_2003_LINE: &[u8] = b"xmlns:w=\"http://schemas.microsoft.com/office/word/2003/wordml\"";
const EXCEL_2003_LINE: &[u8] = b"xmlns:ss=\"urn:schemas-microsoft-com:office:spreadsheet\"";
const PACKAGE_LINE: &[u8] = b"xmlns:pkg=\"http://schemas.microsoft.com/office/2006/xmlPackage\"";
const PACKAGE_PROGIDS: [&[u8]; 3] = [
    b"progid=\"Word.Document\"",
    b"progid=\"Excel.Sheet\"",
    b"progid=\"PowerPoint.Show\"",
];

// isOOXFlatFormatFile on the first X2T_HEAD_LEN bytes: the strings it looks
// for anywhere in them, read as UTF-16 after a UTF-16 BOM.
fn x2t_flat_ooxml(head: &[u8]) -> Option<FlatOoxml> {
    if head.len() < 8 {
        return None;
    }
    let text = text_x2t_searches(head);
    if contains(&text, WORD_2003_LINE) {
        return Some(FlatOoxml::Word2003);
    }
    let workbook = contains(&text, b"<Workbook") || !contains(&text, b"<html");
    if contains(&text, EXCEL_2003_LINE) && workbook {
        return Some(FlatOoxml::Excel2003);
    }
    let packaged = PACKAGE_PROGIDS.iter().any(|progid| contains(&text, progid));
    if contains(&text, PACKAGE_LINE) && packaged {
        return Some(FlatOoxml::Package);
    }
    None
}

// x2t turns the bytes into UTF-8 when they start with a UTF-16 BOM, and takes
// them as they are otherwise.
fn text_x2t_searches(head: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    let units = head.chunks_exact(2);
    let decoded: Vec<u16> = match head {
        [0xFF, 0xFE, ..] => units.map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect(),
        [0xFE, 0xFF, ..] => units.map(|pair| u16::from_be_bytes([pair[0], pair[1]])).collect(),
        _ => return std::borrow::Cow::Borrowed(head),
    };
    std::borrow::Cow::Owned(String::from_utf16_lossy(&decoded).into_bytes())
}

// minizip opens a file as a ZIP when it finds the end of a central directory,
// or the Zip64 locator of one, in its last bytes, whatever comes before it.
fn has_zip_end(tail: &[u8]) -> bool {
    contains(tail, ZIP_END_SIGNATURE) || contains(tail, ZIP64_END_LOCATOR_SIGNATURE)
}

const UTF8_BOM: &[u8] = &[0xEF, 0xBB, 0xBF];
const XML_DECLARATION: &[u8] = b"<?xml";
const XML_DECLARATION_END: &[u8] = b"?>";
const FLAT_ODF_ROOT: &[u8] = b"<office:document";
const RTF_START: &[u8] = b"{\\rtf";
const SPREADSHEET_ML_NAMESPACE: &[u8] = b"urn:schemas-microsoft-com:office:spreadsheet";
const SPREADSHEET_ML_PROGID: &[u8] = b"progid=\"Excel.Sheet\"";

// The head without an optional UTF-8 BOM and the whitespace after it.
fn skip_bom_and_space(head: &[u8]) -> &[u8] {
    let without_bom = head.strip_prefix(UTF8_BOM).unwrap_or(head);
    let first_non_space = without_bom
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .unwrap_or(without_bom.len());
    &without_bom[first_non_space..]
}

// An XML document's first bytes: an optional UTF-8 BOM, optional whitespace,
// then "<?xml".
fn starts_with_xml_declaration(head: &[u8]) -> bool {
    skip_bom_and_space(head).starts_with(XML_DECLARATION)
}

fn skip_space(bytes: &[u8]) -> &[u8] {
    let first_non_space = bytes
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    &bytes[first_non_space..]
}

// A flat ODF's first bytes: an optional UTF-8 BOM and whitespace, the XML
// declaration, whitespace, then the root element, as LibreOffice writes it.
// Anything else between the declaration and the root is not a flat ODF.
fn is_flat_odf(head: &[u8]) -> bool {
    let document = skip_bom_and_space(head);
    if !document.starts_with(XML_DECLARATION) {
        return false;
    }
    let Some(end) = document
        .windows(XML_DECLARATION_END.len())
        .position(|window| window == XML_DECLARATION_END)
    else {
        return false;
    };
    let after_declaration = skip_space(&document[end + XML_DECLARATION_END.len()..]);
    let Some(after_root) = after_declaration.strip_prefix(FLAT_ODF_ROOT) else {
        return false;
    };
    matches!(after_root.first(), Some(b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'/'))
}

// An RTF document's first bytes: an optional UTF-8 BOM, optional whitespace,
// then "{\rtf".
fn starts_with_rtf(head: &[u8]) -> bool {
    skip_bom_and_space(head).starts_with(RTF_START)
}

// Excel 2003 XML (SpreadsheetML): an XML document whose root element is
// <Workbook>, with the <?mso-application progid="Excel.Sheet"?> instruction or
// the SpreadsheetML namespace in its first bytes. Any other XML, XHTML
// included, is not.
fn is_spreadsheet_ml(head: &[u8]) -> bool {
    if !starts_with_xml_declaration(head) {
        return false;
    }
    let marked = contains(head, SPREADSHEET_ML_PROGID) || contains(head, SPREADSHEET_ML_NAMESPACE);
    marked && root_element_is(head, b"Workbook")
}

// Whether the first element of an XML document is `name`, past the BOM, the
// declaration, processing instructions, comments and blank space before it.
fn root_element_is(head: &[u8], name: &[u8]) -> bool {
    let mut rest = skip_bom_and_space(head);
    loop {
        let skipped = match rest {
            [b'<', b'?', ..] => skip_past(&rest[2..], b"?>"),
            [b'<', b'!', b'-', b'-', ..] => skip_past(&rest[4..], b"-->"),
            _ => break,
        };
        let Some(after) = skipped else {
            return false;
        };
        rest = skip_space(after);
    }
    let Some(after_name) = rest.strip_prefix(b"<").and_then(|tag| tag.strip_prefix(name)) else {
        return false;
    };
    matches!(after_name.first(), Some(b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'/'))
}

// The bytes after the first `end`.
fn skip_past<'a>(bytes: &'a [u8], end: &[u8]) -> Option<&'a [u8]> {
    let position = bytes.windows(end.len()).position(|window| window == end)?;
    Some(&bytes[position + end.len()..])
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|window| window == needle)
}

// x2t does not use fontconfig: it scans a fixed list of directories
// (/usr/share/fonts, /usr/share/X11/fonts, /usr/local/share/fonts and a couple more),
// so fonts installed per user or exposed by the Flatpak host mounts are invisible to
// the editor even though fc-list finds them (issue #29). Passing them explicitly is
// safe: x2t deduplicates directories it already scans.
#[cfg(target_os = "linux")]
fn extra_font_dirs() -> Vec<std::path::PathBuf> {
    let mut dirs: Vec<std::path::PathBuf> = vec![
        // Flatpak host font mounts
        std::path::PathBuf::from("/run/host/fonts"),
        std::path::PathBuf::from("/run/host/local-fonts"),
        std::path::PathBuf::from("/run/host/user-fonts"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        let home = std::path::PathBuf::from(home);
        dirs.push(home.join(".local/share/fonts"));
        dirs.push(home.join(".fonts"));
    }
    dirs.retain(|dir| dir.is_dir());
    dirs
}

#[cfg(not(target_os = "linux"))]
fn extra_font_dirs() -> Vec<std::path::PathBuf> {
    Vec::new()
}

#[cfg(target_os = "linux")]
const FONT_EXTENSIONS: [&str; 5] = ["ttf", "otf", "ttc", "pfb", "pfa"];

#[cfg(target_os = "linux")]
fn has_font_extension(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| {
            let ext = ext.to_ascii_lowercase();
            FONT_EXTENSIONS.contains(&ext.as_str())
        })
        .unwrap_or(false)
}

// x2t's font scanner skips symlink entries when it lists a directory, so fonts
// installed as links (on NixOS every font is one) never reach the editor.
// Resolving the links and handing over their real directories is safe: x2t
// deduplicates directories it already scans.
#[cfg(target_os = "linux")]
fn symlink_font_target_dirs(roots: &[std::path::PathBuf]) -> Vec<std::path::PathBuf> {
    const MAX_DEPTH: usize = 8;

    let mut found: Vec<std::path::PathBuf> = Vec::new();
    // Walking with an explicit stack and symlink_metadata: following directory
    // links while walking can loop forever.
    let mut stack: Vec<(std::path::PathBuf, usize)> =
        roots.iter().map(|root| (root.clone(), 0usize)).collect();

    while let Some((dir, depth)) = stack.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.filter_map(|entry| entry.ok()) {
            let path = entry.path();
            let link_meta = match std::fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                Err(_) => continue,
            };
            if link_meta.file_type().is_symlink() {
                let target = match std::fs::canonicalize(&path) {
                    Ok(target) => target,
                    Err(_) => continue,
                };
                let target_meta = match std::fs::metadata(&target) {
                    Ok(meta) => meta,
                    Err(_) => continue,
                };
                if target_meta.is_dir() {
                    found.push(target);
                } else if has_font_extension(&target) {
                    if let Some(parent) = target.parent() {
                        found.push(parent.to_path_buf());
                    }
                }
            } else if link_meta.is_dir() && depth + 1 < MAX_DEPTH {
                stack.push((path, depth + 1));
            }
        }
    }

    found.sort();
    found.dedup();
    // A target under a root is already covered: x2t scans the roots recursively,
    // and handing it the same font twice shows a duplicate in the font list.
    let roots: Vec<std::path::PathBuf> = roots
        .iter()
        .filter_map(|root| std::fs::canonicalize(root).ok())
        .collect();
    found.retain(|dir| !roots.iter().any(|root| dir.starts_with(root)));
    found
}

#[cfg(not(target_os = "linux"))]
fn symlink_font_target_dirs(_roots: &[std::path::PathBuf]) -> Vec<std::path::PathBuf> {
    Vec::new()
}

// The directories x2t scans on its own. It skips their symlinks too, so they
// are walked here even though they are not passed as extra arguments.
#[cfg(target_os = "linux")]
fn symlink_scan_roots() -> Vec<std::path::PathBuf> {
    let mut roots = extra_font_dirs();
    for standard in [
        "/usr/share/fonts",
        "/usr/local/share/fonts",
        "/usr/share/X11/fonts",
    ] {
        let dir = std::path::PathBuf::from(standard);
        if dir.is_dir() {
            roots.push(dir);
        }
    }
    roots
}

#[cfg(not(target_os = "linux"))]
fn symlink_scan_roots() -> Vec<std::path::PathBuf> {
    Vec::new()
}

// The folders x2t's own scan reads on Windows (CApplicationFonts::
// GetSetupFontFiles in ONLYOFFICE core): C:\Windows\Fonts, and for the current
// user AppData\Local\Microsoft\Windows\Fonts and its FontCache\4\CloudFonts.
// The HKLM font entries it also reads point into the Fonts folder or are full
// paths. x2t spells the folders out from C:\Windows and C:\Users\<name>; the
// fingerprint takes them from %WINDIR% and %LOCALAPPDATA%.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn windows_font_dirs(
    windir: Option<&std::path::Path>,
    local_app_data: Option<&std::path::Path>,
) -> Vec<std::path::PathBuf> {
    let mut dirs = Vec::new();
    if let Some(windir) = windir {
        dirs.push(windir.join("Fonts"));
    }
    if let Some(local) = local_app_data {
        dirs.push(local.join("Microsoft").join("Windows").join("Fonts"));
        dirs.push(local.join("Microsoft").join("FontCache").join("4").join("CloudFonts"));
    }
    dirs
}

// The folders x2t's own scan reads on macOS: /Library/Fonts and
// /System/Library/Fonts, plus every font CoreText lists, which takes in the
// user's ~/Library/Fonts.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn macos_font_dirs(home: Option<&std::path::Path>) -> Vec<std::path::PathBuf> {
    let mut dirs = vec![
        std::path::PathBuf::from("/System/Library/Fonts"),
        std::path::PathBuf::from("/Library/Fonts"),
    ];
    if let Some(home) = home {
        dirs.push(home.join("Library").join("Fonts"));
    }
    dirs
}

// A folder that does not exist yet stays in the list: the fingerprint writes
// it as missing, so creating it changes the marker.
#[cfg(windows)]
fn platform_font_dirs() -> Vec<std::path::PathBuf> {
    let windir = std::env::var_os("WINDIR").map(std::path::PathBuf::from);
    let local_app_data = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from);
    windows_font_dirs(windir.as_deref(), local_app_data.as_deref())
}

#[cfg(target_os = "macos")]
fn platform_font_dirs() -> Vec<std::path::PathBuf> {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    macos_font_dirs(home.as_deref())
}

#[cfg(not(any(windows, target_os = "macos")))]
fn platform_font_dirs() -> Vec<std::path::PathBuf> {
    Vec::new()
}

// x2t writes the font paths exactly as it receives them into AllFonts.js and
// font_selection.bin, and the PDF export reads them back from there, so the
// scan never gets the \\?\ form of the bundled fonts folder.
pub fn font_scan_command(
    x2t_exe: &std::path::Path,
    fontdata_dir: &std::path::Path,
    binaries_dir: &std::path::Path,
) -> std::process::Command {
    let binaries_dir = strip_extended_prefix(binaries_dir);
    let mut cmd = std::process::Command::new(strip_extended_prefix(x2t_exe));
    cmd.current_dir(&binaries_dir)
        .arg("-create-allfonts")
        .arg(fontdata_dir)
        .arg(binaries_dir.join("fonts"))
        .envs(x2t_common_env());
    #[cfg(target_os = "linux")]
    cmd.env("LD_LIBRARY_PATH", &binaries_dir);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

// Every font folder the scan reads: the bundled one, those passed to x2t and
// the standard ones x2t scans on its own. A change in any of them changes
// the font cache marker.
pub fn font_scan_dirs(binaries_dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut dirs = vec![strip_extended_prefix(binaries_dir).join("fonts")];
    let roots = symlink_scan_roots();
    dirs.extend(symlink_font_target_dirs(&roots));
    dirs.extend(roots);
    dirs.extend(platform_font_dirs());
    dirs.sort();
    dirs.dedup();
    dirs
}

// Runs x2t's font scan into `fontdata_dir` and reports whether it succeeded.
pub fn generate_fonts(
    fontdata_dir: &std::path::Path,
    binaries_dir: &std::path::Path,
    exe_dir: Option<&std::path::Path>,
    log: &dyn Fn(&str),
) -> bool {
    log("First-run font generation starting...");

    let x2t_exe = match find_x2t(binaries_dir, exe_dir) {
        Ok(p) => p,
        Err(_) => {
            log("ERROR: x2t executable not found, cannot generate fonts");
            return false;
        }
    };

    let first = fallback_fonts::scanned_first(std::env::consts::OS).to_vec();
    let mut scan =
        |fallback: &[FallbackFont]| scan_fonts(&x2t_exe, fontdata_dir, binaries_dir, fallback, log);
    let still_needed =
        |scanned: &[FallbackFont]| fallback_fonts_still_needed(fontdata_dir, scanned);
    scan_with_fallback(first, &mut scan, &still_needed, log)
}

// Scans with `fallback`, and once more with the fonts `still_needed` names:
// those whose probes the first scan left without a font.
fn scan_with_fallback(
    mut fallback: Vec<FallbackFont>,
    scan: &mut dyn FnMut(&[FallbackFont]) -> bool,
    still_needed: &dyn Fn(&[FallbackFont]) -> Vec<FallbackFont>,
    log: &dyn Fn(&str),
) -> bool {
    if !scan(&fallback) {
        return false;
    }
    let needed = still_needed(&fallback);
    if needed.is_empty() {
        return true;
    }
    log(&format!(
        "No font found for the probes of {:?}: scanning again with them",
        needed
    ));
    fallback.extend(needed);
    scan(&fallback)
}

// What the scan that just wrote AllFonts.js into `fontdata_dir` still needs.
fn fallback_fonts_still_needed(
    fontdata_dir: &std::path::Path,
    scanned: &[FallbackFont],
) -> Vec<FallbackFont> {
    let Ok(all_fonts_js) = std::fs::read(fontdata_dir.join("AllFonts.js")) else {
        return Vec::new();
    };
    fallback_fonts::still_needed(scanned, &String::from_utf8_lossy(&all_fonts_js))
}

// Puts `fallback` in the generation's own folder and hands that folder to
// the scan. Without a font the command stays as it was.
fn add_fallback_fonts(
    cmd: &mut std::process::Command,
    fontdata_dir: &std::path::Path,
    fallback: &[FallbackFont],
    log: &dyn Fn(&str),
) -> bool {
    if fallback.is_empty() {
        return true;
    }
    let dir = match fallback_fonts::write_into(fontdata_dir, fallback) {
        Ok(dir) => dir,
        Err(error) => {
            log(&format!("ERROR: cannot write the fallback fonts: {}", error));
            return false;
        }
    };
    log(&format!("Fallback font directory: {} {:?}", dir.display(), fallback));
    cmd.arg(strip_extended_prefix(&dir));
    true
}

// One run of x2t's font scan into `fontdata_dir`.
fn scan_fonts(
    x2t_exe: &std::path::Path,
    fontdata_dir: &std::path::Path,
    binaries_dir: &std::path::Path,
    fallback: &[FallbackFont],
    log: &dyn Fn(&str),
) -> bool {
    let mut cmd = font_scan_command(x2t_exe, fontdata_dir, binaries_dir);
    if !add_fallback_fonts(&mut cmd, fontdata_dir, fallback, log) {
        return false;
    }
    for dir in extra_font_dirs() {
        log(&format!("Extra font directory: {}", dir.display()));
        cmd.arg(dir);
    }
    let symlink_dirs = symlink_font_target_dirs(&symlink_scan_roots());
    for dir in &symlink_dirs {
        log(&format!("Symlink font target directory: {}", dir.display()));
        cmd.arg(dir);
    }
    if !symlink_dirs.is_empty() {
        log(&format!(
            "Symlink font target directories resolved: {}",
            symlink_dirs.len()
        ));
    }
    match run_with_time_limit(&mut cmd, FONT_SCAN_TIME_LIMIT) {
        Ok(result) => {
            let code = result.status.code().unwrap_or(-1);
            if result.status.success() {
                let allfonts_size = std::fs::metadata(fontdata_dir.join("AllFonts.js"))
                    .map(|metadata| metadata.len())
                    .unwrap_or(0);
                let selection_size = std::fs::metadata(fontdata_dir.join("font_selection.bin"))
                    .map(|metadata| metadata.len())
                    .unwrap_or(0);
                log(&format!(
                    "Font generation complete: AllFonts.js={} bytes, font_selection.bin={} bytes",
                    allfonts_size, selection_size
                ));
                true
            } else {
                log(&format!(
                    "ERROR: Font generation failed (exit code {}): {}",
                    code,
                    String::from_utf8_lossy(&result.stderr).trim()
                ));
                false
            }
        }
        Err(e) => {
            log(&format!("ERROR: Font generation failed: {}", e));
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_dir(name: &str) -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "eo-x2t-task-{}-{}-{}",
            name,
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(path: &std::path::Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"x").unwrap();
    }

    // The name is_x2t_binary accepts for an installed x2t on this platform.
    fn x2t_name() -> &'static str {
        if cfg!(target_os = "windows") {
            "x2t.exe"
        } else {
            "x2t"
        }
    }

    // A shell script that stands in for a slow, failing or hung x2t. sh reads
    // it rather than the script being executed: executing a file just written
    // fails now and then with "Text file busy" while other tests spawn.
    #[cfg(unix)]
    fn script(dir: &std::path::Path, body: &str) -> std::process::Command {
        let path = dir.join("x2t.sh");
        std::fs::write(&path, body).unwrap();
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.arg(path);
        cmd
    }

    // run_with_time_limit on another thread: a run that does not return in
    // time fails the test instead of hanging it.
    #[cfg(unix)]
    fn run_or_fail(
        mut cmd: std::process::Command,
        limit: std::time::Duration,
    ) -> Result<std::process::Output, X2tRunError> {
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(run_with_time_limit(&mut cmd, limit));
        });
        receiver
            .recv_timeout(limit + std::time::Duration::from_secs(10))
            .expect("the x2t run did not return after its time limit")
    }

    #[cfg(unix)]
    fn is_running(pid: &str) -> bool {
        std::process::Command::new("kill")
            .args(["-0", pid])
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap()
            .success()
    }

    #[cfg(unix)]
    const TEST_LIMIT: std::time::Duration = std::time::Duration::from_secs(20);

    #[cfg(unix)]
    #[test]
    fn a_run_that_ends_in_time_keeps_its_output_and_exit_code() {
        let dir = scratch_dir("run-ok");
        let body = "echo out; echo err >&2; exit 0";

        let output = run_or_fail(script(&dir, body), TEST_LIMIT).unwrap();

        assert_eq!(output, script(&dir, body).output().unwrap());
        assert!(output.status.success());
        assert_eq!(output.stdout, b"out\n");
        assert_eq!(output.stderr, b"err\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_run_that_fails_in_time_reports_as_before() {
        let dir = scratch_dir("run-fails");
        let body = "echo out; echo err >&2; exit 89";

        let output = run_or_fail(script(&dir, body), TEST_LIMIT).unwrap();

        assert_eq!(output, script(&dir, body).output().unwrap());
        assert_eq!(output.status.code(), Some(89));
        assert_eq!(output.stdout, b"out\n");
        assert_eq!(output.stderr, b"err\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_hung_run_is_killed_at_its_limit() {
        let dir = scratch_dir("run-hangs");
        let pid_file = dir.join("pid");
        let body = format!("echo $$ > '{}'; exec sleep 600", pid_file.display());
        let limit = std::time::Duration::from_secs(1);
        let started = std::time::Instant::now();

        let error = run_or_fail(script(&dir, &body), limit).unwrap_err();

        assert!(started.elapsed() >= limit);
        assert_eq!(error.to_string(), "x2t timed out after 1 s");
        let pid = std::fs::read_to_string(&pid_file).unwrap();
        assert!(!is_running(pid.trim()), "x2t is still running");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // 1 MB on each pipe: far more than a pipe buffer (64 KB on Linux), so an
    // unread pipe would stop x2t before it exits.
    #[cfg(unix)]
    #[test]
    fn a_run_with_more_output_than_a_pipe_holds_does_not_block() {
        let dir = scratch_dir("run-chatty");
        let body = "head -c 1048576 /dev/zero; head -c 1048576 /dev/zero >&2; exit 0";

        let output = run_or_fail(script(&dir, body), TEST_LIMIT).unwrap();

        assert!(output.status.success());
        assert_eq!(output.stdout.len(), 1048576);
        assert_eq!(output.stderr.len(), 1048576);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // The #35 regression: convert_to_pdf used to drop the params file next to
    // the PDF it was writing, so every export left an x2t_params.xml in the
    // user's folder. The params file belongs in the app temp directory.
    #[test]
    fn params_stay_out_of_the_output_folder() {
        let temp_dir = std::path::Path::new("/tmp/eo-app");
        let output_dir = std::path::Path::new("/home/user/Documents");

        for tag in ["pdf", "convert"] {
            let path = params_path(temp_dir, tag);

            assert_eq!(
                path.parent(),
                Some(temp_dir),
                "params must be written to temp_dir, never beside the output (#35)"
            );
            assert_ne!(
                path.parent(),
                Some(output_dir),
                "params must never land in the folder the user picked (#35)"
            );
        }
    }

    // Two exports in the same session must not share a params file: the second
    // would overwrite the first while x2t is still reading it.
    #[test]
    fn params_path_is_unique_per_call() {
        let temp_dir = std::path::Path::new("/tmp/eo-app");

        let first = params_path(temp_dir, "pdf");
        let second = params_path(temp_dir, "pdf");

        assert_ne!(first, second, "each conversion needs its own params file");
    }

    // Plain strings, so it runs anywhere: only the spelling is under test.
    #[test]
    fn the_extended_prefix_is_dropped_only_where_a_plain_form_exists() {
        use std::path::{Path, PathBuf};
        let cases = [
            (r"\\?\C:\App\binaries", r"C:\App\binaries"),
            (
                r"\\?\UNC\server\share\App\binaries",
                r"\\server\share\App\binaries",
            ),
            (
                r"\\?\Volume{0b1c2d3e-0000-0000-0000-000000000000}\App\binaries",
                r"\\?\Volume{0b1c2d3e-0000-0000-0000-000000000000}\App\binaries",
            ),
            (r"C:\App\binaries", r"C:\App\binaries"),
        ];
        let wrong: Vec<(&str, PathBuf)> = cases
            .iter()
            .map(|(given, expected)| (*given, *expected, strip_extended_prefix(Path::new(given))))
            .filter(|(_, expected, got)| got != &PathBuf::from(expected))
            .map(|(given, _, got)| (given, got))
            .collect();
        assert!(wrong.is_empty(), "wrong spellings: {:?}", wrong);
    }

    #[test]
    fn x2t_names_and_decoys() {
        let windows = cfg!(target_os = "windows");
        assert_eq!(is_x2t_binary("x2t.exe"), windows);
        assert_eq!(is_x2t_binary("x2t-x86_64-pc-windows-msvc.exe"), windows);
        assert_eq!(is_x2t_binary("x2t"), !windows);
        assert_eq!(is_x2t_binary("x2t-x86_64-unknown-linux-gnu"), !windows);
        for decoy in ["x2t.dll", "x2t.pdb", "x2t.exe.config", "libx2t.so", "x2tool"] {
            assert!(!is_x2t_binary(decoy), "{} is not x2t", decoy);
        }
    }

    // .deb: the only x2t is in binaries/, next to DoctRenderer.config and its
    // libraries; usr/bin holds the app alone.
    #[test]
    fn the_deb_layout_finds_its_only_x2t_in_binaries() {
        let root = scratch_dir("deb");
        let binaries = root.join("usr/lib/Euro-Office-Lite/binaries");
        let exe_dir = root.join("usr/bin");
        touch(&binaries.join(x2t_name()));
        touch(&binaries.join("DoctRenderer.config"));
        touch(&binaries.join("libkernel.so"));
        touch(&exe_dir.join("euro-office-lite"));

        assert_eq!(
            find_x2t(&binaries, Some(&exe_dir)),
            Ok(binaries.join(x2t_name()))
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    // Flatpak: the same layout under /app.
    #[test]
    fn the_flatpak_layout_finds_its_only_x2t_in_binaries() {
        let root = scratch_dir("flatpak");
        let binaries = root.join("app/lib/Euro-Office-Lite/binaries");
        let exe_dir = root.join("app/bin");
        touch(&binaries.join(x2t_name()));
        touch(&exe_dir.join("euro-office-lite"));

        assert_eq!(
            find_x2t(&binaries, Some(&exe_dir)),
            Ok(binaries.join(x2t_name()))
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    // An x2t in usr/bin, where earlier packages installed the sidecar, is
    // not the one run while binaries/ has its own.
    #[test]
    fn an_x2t_in_usr_bin_does_not_win_over_the_one_in_binaries() {
        let root = scratch_dir("deb-sidecar");
        let binaries = root.join("usr/lib/Euro-Office-Lite/binaries");
        let exe_dir = root.join("usr/bin");
        touch(&binaries.join(x2t_name()));
        touch(&binaries.join("libkernel.so"));
        touch(&exe_dir.join(x2t_name()));
        touch(&exe_dir.join("euro-office-lite"));

        assert_eq!(
            find_x2t(&binaries, Some(&exe_dir)),
            Ok(binaries.join(x2t_name()))
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    // A build run from the target folder has no binaries/: x2t is the
    // sidecar tauri-build copies next to the app.
    #[cfg(not(target_os = "windows"))]
    #[test]
    fn a_build_run_from_the_target_folder_finds_the_sidecar_next_to_the_app() {
        let root = scratch_dir("target");
        let exe_dir = root.join("target/debug");
        let binaries = exe_dir.join("binaries");
        touch(&exe_dir.join(x2t_name()));
        touch(&exe_dir.join("euro-office-lite"));

        assert_eq!(
            find_x2t(&binaries, Some(&exe_dir)),
            Ok(exe_dir.join(x2t_name()))
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    // .app: Contents/Resources/binaries/x2t wins over the sidecar in
    // Contents/MacOS.
    #[test]
    fn macos_layout_finds_the_copy_in_binaries() {
        let root = scratch_dir("app");
        let contents = root.join("Euro-Office-Lite.app/Contents");
        let binaries = contents.join("Resources/binaries");
        let macos = contents.join("MacOS");
        touch(&binaries.join(x2t_name()));
        touch(&macos.join(x2t_name()));
        touch(&macos.join("euro-office-lite"));

        assert_eq!(
            find_x2t(&binaries, Some(&macos)),
            Ok(binaries.join(x2t_name()))
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    // .app: Contents/Frameworks, even with a framework left next to x2t.
    #[test]
    fn an_app_keeps_x2t_frameworks_in_contents_frameworks() {
        let root = scratch_dir("fw-app");
        let contents = root.join("Euro-Office-Lite.app/Contents");
        let binaries = contents.join("Resources/binaries");
        touch(&binaries.join(x2t_name()));
        touch(&binaries.join("graphics.framework/Versions/A/graphics"));
        touch(&contents.join("Frameworks/kernel.framework/Versions/A/kernel"));

        assert_eq!(
            x2t_frameworks_dir(&binaries),
            Some(contents.join("Frameworks"))
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    // Dev and CI trees: get-x2t-ci.sh unzips the frameworks next to x2t.
    #[test]
    fn frameworks_next_to_x2t_are_used_outside_an_app() {
        let root = scratch_dir("fw-dev");
        let binaries = root.join("src-tauri/binaries");
        touch(&binaries.join(x2t_name()));
        touch(&binaries.join("DoctRenderer.config"));
        touch(&binaries.join("kernel.framework/Versions/A/kernel"));

        assert_eq!(x2t_frameworks_dir(&binaries), Some(binaries.clone()));
        let _ = std::fs::remove_dir_all(&root);
    }

    // An x2t with plain dylibs (8.2) has no frameworks; a file that only
    // looks like one does not count.
    #[test]
    fn an_x2t_without_frameworks_gets_no_frameworks_dir() {
        let root = scratch_dir("fw-none");
        let contents = root.join("Euro-Office-Lite.app/Contents");
        let binaries = contents.join("Resources/binaries");
        touch(&binaries.join(x2t_name()));
        touch(&binaries.join("libkernel.dylib"));
        touch(&binaries.join("notes.framework"));
        std::fs::create_dir_all(contents.join("MacOS")).unwrap();

        assert_eq!(x2t_frameworks_dir(&binaries), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    // NSIS: x2t sits in binaries\ with its libraries and the Visual C++
    // runtime; the install folder holds only the app.
    #[cfg(target_os = "windows")]
    #[test]
    fn windows_layout_finds_the_one_in_binaries() {
        let root = scratch_dir("nsis");
        let binaries = root.join("binaries");
        touch(&binaries.join("kernel.dll"));
        touch(&binaries.join("msvcp140.dll"));
        touch(&binaries.join("x2t.dll"));
        touch(&binaries.join("x2t.pdb"));
        touch(&binaries.join("x2t.exe"));
        touch(&root.join("euro-office-lite.exe"));

        assert_eq!(find_x2t(&binaries, Some(&root)), Ok(binaries.join("x2t.exe")));
        let _ = std::fs::remove_dir_all(&root);
    }

    // An x2t in the install folder (the sidecar of earlier installers) would
    // load an older Visual C++ runtime from System32 before the one in
    // binaries\, so Windows never runs it, even when it is the only one.
    #[cfg(target_os = "windows")]
    #[test]
    fn windows_never_runs_an_x2t_in_the_install_folder() {
        let root = scratch_dir("nsis-root-x2t");
        let binaries = root.join("binaries");
        touch(&binaries.join("kernel.dll"));
        touch(&root.join("x2t.exe"));
        touch(&root.join("euro-office-lite.exe"));

        assert_eq!(
            find_x2t(&binaries, Some(&root)),
            Err("x2t executable not found".to_string())
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn the_search_order_is_binaries_parent_macos_then_exe_dir() {
        let root = scratch_dir("order");
        let contents = root.join("Contents");
        let binaries = contents.join("Resources/binaries");
        let parent = contents.join("Resources");
        let macos = contents.join("MacOS");
        let exe_dir = root.join("exe");
        std::fs::create_dir_all(&binaries).unwrap();
        std::fs::create_dir_all(&macos).unwrap();
        touch(&exe_dir.join(x2t_name()));

        assert_eq!(find_x2t(&binaries, Some(&exe_dir)), Ok(exe_dir.join(x2t_name())));
        touch(&macos.join(x2t_name()));
        assert_eq!(find_x2t(&binaries, Some(&exe_dir)), Ok(macos.join(x2t_name())));
        touch(&parent.join(x2t_name()));
        assert_eq!(find_x2t(&binaries, Some(&exe_dir)), Ok(parent.join(x2t_name())));
        touch(&binaries.join(x2t_name()));
        assert_eq!(find_x2t(&binaries, Some(&exe_dir)), Ok(binaries.join(x2t_name())));
        let _ = std::fs::remove_dir_all(&root);
    }

    // A dev build names the sidecar after the target triple.
    #[test]
    fn a_target_triple_name_is_found() {
        let root = scratch_dir("triple");
        let binaries = root.join("binaries");
        let name = if cfg!(target_os = "windows") {
            "x2t-x86_64-pc-windows-msvc.exe"
        } else {
            "x2t-x86_64-unknown-linux-gnu"
        };
        touch(&binaries.join(name));

        assert_eq!(find_x2t(&binaries, None), Ok(binaries.join(name)));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn without_x2t_the_error_is_the_one_the_logs_show() {
        let root = scratch_dir("none");
        let binaries = root.join("binaries");
        touch(&binaries.join("x2t.dll"));
        touch(&binaries.join("x2t.pdb"));

        assert_eq!(
            find_x2t(&binaries, Some(&root.join("missing"))),
            Err("x2t executable not found".to_string())
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn xml_escape_covers_the_three_markup_characters() {
        assert_eq!(
            xml_escape("/home/u/Q&A/R&D.docx"),
            "/home/u/Q&amp;A/R&amp;D.docx"
        );
        assert_eq!(
            xml_escape("/home/u/a<b>/c<d>.pdf"),
            "/home/u/a&lt;b&gt;/c&lt;d&gt;.pdf"
        );
        // Quotes stay: every value is element text.
        assert_eq!(xml_escape(r#"/it's "q".docx"#), r#"/it's "q".docx"#);
        assert_eq!(xml_escape("/home/u/plain.docx"), "/home/u/plain.docx");
    }

    // A name that already looks escaped is still a literal name, so its & is
    // escaped like any other and x2t gets back exactly A&amp;B.docx.
    #[test]
    fn xml_escape_runs_once_on_entity_lookalikes() {
        assert_eq!(xml_escape("/d/A&amp;B.docx"), "/d/A&amp;amp;B.docx");
        assert_eq!(xml_escape("/d/x&lt;y.docx"), "/d/x&amp;lt;y.docx");
    }

    #[test]
    fn plain_paths_give_the_same_pdf_params_as_before() {
        let xml = pdf_params_xml(
            "/home/u/Doc.docx",
            "/home/u/Doc.pdf",
            r"C:\eo\fonts",
            r"C:\eo\AllFonts.js",
        );
        assert_eq!(
            xml,
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
<TaskQueueDataConvert xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"\n                      \
xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\">\n\
<m_sFileFrom>/home/u/Doc.docx</m_sFileFrom>\n\
<m_sFileTo>/home/u/Doc.pdf</m_sFileTo>\n\
<m_nFormatTo>513</m_nFormatTo>\n\
<m_bEmbeddedFonts>true</m_bEmbeddedFonts>\n\
<m_sFontDir>C:/eo/fonts</m_sFontDir>\n\
<m_sAllFontsPath>C:/eo/AllFonts.js</m_sAllFontsPath>\n\
<options>\n\
<allowPrivateIP>false</allowPrivateIP>\n\
<allowNetworkRequest>false</allowNetworkRequest>\n\
</options>\n\
</TaskQueueDataConvert>"
        );
    }

    #[test]
    fn pdf_params_escape_every_path_in_name_and_folder() {
        let xml = pdf_params_xml(
            "/home/u/Q&A/R&D.docx",
            "/home/u/Q&A/p<e>.pdf",
            "/opt/R&D/fonts",
            "/opt/R&D/AllFonts.js",
        );
        assert!(xml.contains("<m_sFileFrom>/home/u/Q&amp;A/R&amp;D.docx</m_sFileFrom>"));
        assert!(xml.contains("<m_sFileTo>/home/u/Q&amp;A/p&lt;e&gt;.pdf</m_sFileTo>"));
        assert!(xml.contains("<m_sFontDir>/opt/R&amp;D/fonts</m_sFontDir>"));
        assert!(xml.contains("<m_sAllFontsPath>/opt/R&amp;D/AllFonts.js</m_sAllFontsPath>"));
    }

    #[test]
    fn pdf_params_escape_an_entity_lookalike_once() {
        let xml = pdf_params_xml("/d/A&amp;B.docx", "/d/A&amp;B.pdf", "/f", "/f/AllFonts.js");
        assert!(xml.contains("<m_sFileFrom>/d/A&amp;amp;B.docx</m_sFileFrom>"));
        assert!(xml.contains("<m_sFileTo>/d/A&amp;amp;B.pdf</m_sFileTo>"));
    }

    #[test]
    fn a_spreadsheet_pdf_uses_the_locale_chosen_in_the_editor() {
        let xml = pdf_params_xml_with("/d/in.bin", "/d/out.pdf", "/f", "/f/AllFonts.js", &locale_params(Some(1053)));
        assert!(xml.contains("<m_nLcid>1053</m_nLcid>\n"), "{}", xml);
    }

    #[test]
    fn a_pdf_without_a_locale_from_the_editor_has_no_lcid() {
        let without = pdf_params_xml_with("/d/in.bin", "/d/out.pdf", "/f", "/f/AllFonts.js", &locale_params(None));
        assert!(!without.contains("m_nLcid"), "{}", without);
        assert_eq!(without, pdf_params_xml("/d/in.bin", "/d/out.pdf", "/f", "/f/AllFonts.js"));
    }

    #[test]
    fn a_locale_from_the_editor_outside_the_lcid_range_is_refused() {
        for lcid in [0, -1, -1053, 0x10_0000, i64::from(u32::MAX) + 1] {
            assert!(checked_lcid(Some(lcid)).is_err(), "{lcid}");
        }
    }

    #[test]
    fn a_locale_from_the_editor_inside_the_lcid_range_is_kept() {
        assert_eq!(checked_lcid(None), Ok(None));
        for lcid in [1, 1031, 1053, 0x1_0407, 0xF_FFFF] {
            assert_eq!(checked_lcid(Some(lcid)), Ok(Some(lcid as u32)), "{lcid}");
        }
    }

    #[test]
    fn pdf_change_params_ask_for_the_changes_and_no_extra_files() {
        let extra = pdf_changes_params("/t/R&D/tmp");
        let xml = pdf_params_xml_with("/t/src.pdf", "/t/out.pdf", "/f", "/f/AllFonts.js", &extra);
        assert!(xml.contains("<m_nFormatFrom>513</m_nFormatFrom>"));
        assert!(xml.contains("<m_bFromChanges>true</m_bFromChanges>"));
        assert!(xml.contains("<m_bDontSaveAdditional>true</m_bDontSaveAdditional>"));
        let expected_end = format!(
            "<m_sTempDir>/t/R&amp;D/tmp</m_sTempDir>\n{}</TaskQueueDataConvert>",
            x2t_options_xml()
        );
        assert!(xml.ends_with(&expected_end), "{}", xml);
    }

    // An app folder whose binaries/ holds the bundled font list and a font
    // cache folder that is still empty.
    fn app_without_cache(
        name: &str,
    ) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
        let root = scratch_dir(name);
        let binaries = root.join("app/binaries");
        touch(&binaries.join("AllFonts.js"));
        let fontdata = root.join("temp/fontdata");
        std::fs::create_dir_all(&fontdata).unwrap();
        (root, binaries, fontdata)
    }

    fn logged(run: impl FnOnce(&dyn Fn(&str))) -> Vec<String> {
        let lines = std::cell::RefCell::new(Vec::new());
        run(&|line: &str| lines.borrow_mut().push(line.to_string()));
        lines.into_inner()
    }

    #[test]
    fn the_bundled_font_list_is_never_the_pdf_list() {
        let (root, _binaries, fontdata) = app_without_cache("bundled");

        let error = pdf_font_list(&fontdata).expect_err("only the font cache makes a good PDF");

        assert!(error.starts_with(FONT_CACHE_ERROR), "{}", error);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn all_sheets_of_a_spreadsheet_are_asked_of_x2t_as_the_entire_workbook() {
        let all = SheetsInPdf::All { ignore_print_area: false };
        assert_eq!(
            sheets_params(all),
            "<m_sJsonParams>{\"spreadsheetLayout\":{\"ignorePrintArea\":false},\"adjustOptions\":{\"printType\":1}}</m_sJsonParams>\n"
        );
        let whole = SheetsInPdf::All { ignore_print_area: true };
        assert!(sheets_params(whole).contains("\"ignorePrintArea\":true"));
        let xml = pdf_params_xml_with("/d/in.bin", "/d/out.pdf", "/f", "/f/AllFonts.js", &sheets_params(all));
        assert!(xml.contains("</m_sAllFontsPath>\n<m_sJsonParams>"), "{xml}");
        assert!(xml.contains("</m_sJsonParams>\n<options>"), "{xml}");
    }

    // x2t prints the active sheet when it gets no options at all: the active
    // sheets and the selection of the editor are left as they were.
    #[test]
    fn the_active_sheet_is_asked_of_x2t_with_no_options() {
        assert_eq!(sheets_params(SheetsInPdf::Active), "");
        let xml = pdf_params_xml_with("/d/in.bin", "/d/out.pdf", "/f", "/f/AllFonts.js", &sheets_params(SheetsInPdf::Active));
        assert!(!xml.contains("m_sJsonParams"), "{xml}");
    }

    #[test]
    fn all_sheets_are_only_what_the_editor_asked_for_in_so_many_words() {
        assert_eq!(SheetsInPdf::chosen(None, None), SheetsInPdf::Active);
        assert_eq!(SheetsInPdf::chosen(Some(false), Some(true)), SheetsInPdf::Active);
        assert_eq!(SheetsInPdf::chosen(None, Some(true)), SheetsInPdf::Active);
        assert_eq!(SheetsInPdf::chosen(Some(true), None), SheetsInPdf::All { ignore_print_area: false });
        assert_eq!(SheetsInPdf::chosen(Some(true), Some(false)), SheetsInPdf::All { ignore_print_area: false });
        assert_eq!(SheetsInPdf::chosen(Some(true), Some(true)), SheetsInPdf::All { ignore_print_area: true });
    }

    #[test]
    fn a_pdf_without_x2t_logs_the_discovery_failure() {
        let (root, binaries, fontdata) = app_without_cache("pdf-no-x2t");
        let temp = root.join("temp/1-1");

        let mut result = None;
        let lines = logged(|log| {
            result = Some(convert_to_pdf(
                &binaries, None, "/d/in.docx", "/d/out.pdf", &temp, &fontdata, log, None,
                SheetsInPdf::Active,
            ));
        });

        assert_eq!(result, Some(Err("x2t executable not found".to_string())));
        assert_eq!(
            lines,
            vec![
                format!("start platform={} output=out.pdf", std::env::consts::OS),
                "x2t discovery failed: x2t executable not found".to_string(),
            ]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    // The fallback to binaries/AllFonts.js is gone: without the cache the
    // export stops before x2t runs, with the error the frontend recognises.
    #[test]
    fn a_pdf_without_the_font_cache_stops_even_with_the_bundled_list() {
        let (root, binaries, fontdata) = app_without_cache("pdf-no-cache");
        touch(&binaries.join(x2t_name()));
        let temp = root.join("temp/1-1");

        let mut result = None;
        let lines = logged(|log| {
            result = Some(convert_to_pdf(
                &binaries, None, "/d/in.docx", "/d/out.pdf", &temp, &fontdata, log, None,
                SheetsInPdf::Active,
            ));
        });

        let error = format!(
            "{}: {} is missing",
            FONT_CACHE_ERROR,
            fontdata.join("AllFonts.js").display()
        );
        assert_eq!(result, Some(Err(error.clone())));
        assert_eq!(
            lines,
            vec![
                format!("start platform={} output=out.pdf", std::env::consts::OS),
                format!("setup failed: {}", error),
            ]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    // An installed app folder: binaries/ with x2t and its fonts, editors/ with
    // the DoctRenderer files, and a font cache next to it.
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    fn installed_app(
        name: &str,
    ) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
        let root = scratch_dir(name);
        let binaries = root.join("app/binaries");
        touch(&binaries.join(x2t_name()));
        touch(&binaries.join("fonts/LiberationSerif-Regular.ttf"));
        for relative in DOCTRENDERER_EDITOR_RESOURCES {
            touch(&root.join("app/editors").join(relative));
        }
        let fontdata = root.join("temp/fontdata");
        std::fs::create_dir_all(&fontdata).unwrap();
        std::fs::write(fontdata.join("AllFonts.js"), b"cache").unwrap();
        std::fs::write(fontdata.join("font_selection.bin"), b"selection").unwrap();
        (root, binaries, fontdata)
    }

    // Every file under `dir`, relative to it.
    #[cfg(target_os = "windows")]
    fn files_under(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
        let mut found = Vec::new();
        let mut pending = vec![dir.to_path_buf()];
        while let Some(current) = pending.pop() {
            for entry in std::fs::read_dir(&current).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    pending.push(path);
                } else {
                    found.push(path.strip_prefix(dir).unwrap().to_path_buf());
                }
            }
        }
        found.sort();
        found
    }

    // x2t gets the font list and the fonts folder of the cache, and the
    // install folder keeps exactly the files it had.
    #[cfg(target_os = "windows")]
    #[test]
    fn windows_runs_x2t_in_place_and_writes_nothing_in_the_install() {
        let (root, binaries, fontdata) = installed_app("win-direct");
        let app = root.join("app");
        touch(&app.join("editors/sdkjs/common/AllFonts.js"));
        std::fs::write(binaries.join("DoctRenderer.config"), DOCTRENDERER_CONFIG_PARENT).unwrap();
        let installed = files_under(&app);

        let run = setup_windows_direct(
            &binaries,
            &binaries.join("x2t.exe"),
            &fontdata,
            &fontdata.join("AllFonts.js"),
        );

        assert_eq!(
            run,
            Ok((
                binaries.clone(),
                binaries.join("x2t.exe"),
                fontdata.join("AllFonts.js"),
                fontdata.clone()
            ))
        );
        assert_eq!(files_under(&app), installed);
        assert_eq!(std::fs::read(app.join("editors/sdkjs/common/AllFonts.js")).unwrap(), b"x");
        let _ = std::fs::remove_dir_all(&root);
    }

    // canonicalize() adds the prefix on Windows; the params must not carry it.
    #[cfg(target_os = "windows")]
    #[test]
    fn x2t_gets_the_font_cache_path_without_the_extended_prefix() {
        let (root, _binaries, fontdata) = installed_app("win-plain-path");

        let given = path_for_x2t(&fontdata);

        assert!(!given.to_string_lossy().starts_with(r"\\?\"), "{}", given.display());
        assert!(given.join("font_selection.bin").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    // An install without its DoctRenderer.config is refused instead of
    // getting one written.
    #[cfg(target_os = "windows")]
    #[test]
    fn windows_refuses_an_install_without_the_renderer_config() {
        let (root, binaries, fontdata) = installed_app("win-no-config");

        let run = setup_windows_direct(
            &binaries,
            &binaries.join("x2t.exe"),
            &fontdata,
            &fontdata.join("AllFonts.js"),
        );

        let config = binaries.join("DoctRenderer.config");
        assert_eq!(run, Err(format!("{} is missing", config.display())));
        assert!(!config.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    // A .app with or without Contents/Frameworks, its font cache and the
    // instance temp folder the work dir goes in.
    #[cfg(target_os = "macos")]
    fn macos_app(name: &str, with_frameworks: bool) -> (std::path::PathBuf, std::path::PathBuf) {
        let root = scratch_dir(name);
        let contents = root.join("Euro-Office-Lite.app/Contents");
        let resources = contents.join("Resources");
        touch(&resources.join("binaries/x2t"));
        touch(&resources.join("binaries/fonts/LiberationSerif-Regular.ttf"));
        for relative in DOCTRENDERER_EDITOR_RESOURCES {
            touch(&resources.join("editors").join(relative));
        }
        if with_frameworks {
            touch(&contents.join("Frameworks/kernel.framework/Versions/A/kernel"));
        }
        touch(&root.join("temp/fontdata/AllFonts.js"));
        (root, contents)
    }

    #[cfg(target_os = "macos")]
    fn macos_work_dir(root: &std::path::Path, contents: &std::path::Path) -> std::path::PathBuf {
        let binaries = contents.join("Resources/binaries");
        let fontdata = root.join("temp/fontdata");
        setup_macos_workdir(
            &binaries,
            &binaries.join("x2t"),
            &binaries.join("fonts"),
            &fontdata,
            &contents.join("Resources/editors"),
            &fontdata.join("AllFonts.js"),
            &root.join("temp"),
        )
        .unwrap();
        root.join("temp/x2t-workdir")
    }

    // The work copy of x2t is work_dir/binaries/x2t, so its
    // @executable_path/../Frameworks is work_dir/Frameworks.
    #[cfg(target_os = "macos")]
    #[test]
    fn macos_work_dir_links_the_app_frameworks() {
        let (root, contents) = macos_app("mac-fw-link", true);

        let work_dir = macos_work_dir(&root, &contents);

        assert_eq!(
            std::fs::read_link(work_dir.join("Frameworks")).unwrap(),
            contents.join("Frameworks")
        );
        assert!(work_dir.join("Frameworks/kernel.framework").is_dir());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_work_dir_has_no_frameworks_link_without_frameworks() {
        let (root, contents) = macos_app("mac-fw-none", false);

        let work_dir = macos_work_dir(&root, &contents);

        assert!(std::fs::symlink_metadata(work_dir.join("Frameworks")).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_builds_a_work_dir_of_links_and_copies() {
        let (root, binaries, fontdata) = installed_app("linux-workdir");
        let libraries = ["libkernel.so", "libicuuc.so.58", "icudt58l.dat", "package.config"];
        for name in libraries {
            touch(&binaries.join(name));
        }
        touch(&binaries.join("notes.txt"));
        let editors = root.join("app/editors");
        let fonts = binaries.join("fonts");
        touch(&fonts.join("DejaVuSans.ttf"));
        // Only files are linked; a folder under fonts/ is left out, as on macOS.
        std::fs::create_dir_all(fonts.join("extra")).unwrap();
        let temp = root.join("temp/1-1");

        let run = setup_linux_workdir(
            &binaries,
            &binaries.join("x2t"),
            &fonts,
            &fontdata,
            &editors,
            &fontdata.join("AllFonts.js"),
            &temp,
        );

        let work = temp.join("x2t-workdir");
        let work_binaries = work.join("binaries");
        assert_eq!(
            run,
            Ok((
                work_binaries.clone(),
                work_binaries.join("x2t"),
                work_binaries.join("AllFonts.js"),
                work_binaries.join("fonts")
            ))
        );
        let link = |p: std::path::PathBuf| std::fs::read_link(p).ok();
        assert_eq!(link(work_binaries.join("x2t")), Some(binaries.join("x2t")));
        for name in libraries {
            assert_eq!(link(work_binaries.join(name)), Some(binaries.join(name)), "{}", name);
        }
        assert!(!work_binaries.join("notes.txt").exists());
        // fonts/ is a real folder with one link per bundled font and the cache's
        // font_selection.bin, which x2t reads from m_sFontDir for the PDF.
        let work_fonts = work_binaries.join("fonts");
        let fonts_meta = std::fs::symlink_metadata(&work_fonts).unwrap();
        assert!(fonts_meta.is_dir() && !fonts_meta.file_type().is_symlink());
        for name in ["LiberationSerif-Regular.ttf", "DejaVuSans.ttf"] {
            assert_eq!(link(work_fonts.join(name)), Some(fonts.join(name)), "{}", name);
        }
        assert!(!work_fonts.join("extra").exists());
        assert_eq!(std::fs::read(work_fonts.join("font_selection.bin")).unwrap(), b"selection");
        assert_eq!(link(work_fonts.join("font_selection.bin")), None);
        for relative in DOCTRENDERER_EDITOR_RESOURCES {
            assert_eq!(
                link(work.join("editors").join(relative)),
                Some(editors.join(relative)),
                "{}",
                relative
            );
        }
        let read = |p: std::path::PathBuf| std::fs::read(p).unwrap();
        assert_eq!(read(work_binaries.join("AllFonts.js")), b"cache");
        assert_eq!(read(work.join("editors/sdkjs/common/AllFonts.js")), b"cache");
        assert_eq!(read(work_binaries.join("font_selection.bin")), b"selection");
        assert_eq!(
            read(work_binaries.join("DoctRenderer.config")),
            DOCTRENDERER_CONFIG_PARENT.as_bytes()
        );
        assert!(work.join("dictionaries").is_dir());
        let _ = std::fs::remove_dir_all(&root);
    }

    // An install that ships its own font_selection.bin: the work folder gets
    // the cache's, and the installed one is never written.
    #[cfg(target_os = "linux")]
    #[test]
    fn linux_work_fonts_take_the_cache_selection_over_the_installed_one() {
        let (root, binaries, fontdata) = installed_app("linux-fontsel");
        let fonts = binaries.join("fonts");
        std::fs::write(fonts.join("font_selection.bin"), b"installed").unwrap();
        let temp = root.join("temp/1-1");

        setup_linux_workdir(
            &binaries,
            &binaries.join("x2t"),
            &fonts,
            &fontdata,
            &root.join("app/editors"),
            &fontdata.join("AllFonts.js"),
            &temp,
        )
        .unwrap();

        let work_fonts = temp.join("x2t-workdir/binaries/fonts");
        assert_eq!(std::fs::read_link(work_fonts.join("font_selection.bin")).ok(), None);
        assert_eq!(std::fs::read(work_fonts.join("font_selection.bin")).unwrap(), b"selection");
        assert_eq!(std::fs::read(fonts.join("font_selection.bin")).unwrap(), b"installed");
        let _ = std::fs::remove_dir_all(&root);
    }

    // Stands in for x2t: says it started, holds its run for `seconds`, then
    // reads its work folder the way DoctRenderer does, relative to the folder
    // it was started in, and writes the PDF only if the folder is still there.
    #[cfg(target_os = "linux")]
    fn fake_x2t(binaries: &std::path::Path, started: &std::path::Path, seconds: &str) {
        use std::os::unix::fs::PermissionsExt;
        let script = format!(
            "#!/bin/sh\n\
             touch '{}'\n\
             sleep {}\n\
             test -f DoctRenderer.config && test -f AllFonts.js || exit 1\n\
             out=$(sed -n 's:.*<m_sFileTo>\\(.*\\)</m_sFileTo>.*:\\1:p' \"$1\")\n\
             echo pdf > \"$out\"\n",
            started.display(),
            seconds
        );
        let x2t = binaries.join("x2t");
        std::fs::write(&x2t, script).unwrap();
        std::fs::set_permissions(&x2t, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(target_os = "linux")]
    fn wait_for(path: &std::path::Path) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !path.exists() {
            assert!(std::time::Instant::now() < deadline, "{} never appeared", path.display());
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    #[cfg(target_os = "linux")]
    fn pdf_in(
        root: &std::path::Path,
        binaries: &std::path::Path,
        fontdata: &std::path::Path,
        temp: &std::path::Path,
        name: &str,
    ) -> Result<String, String> {
        let output = root.join(name);
        convert_to_pdf(
            binaries,
            None,
            "/d/in.docx",
            &output.to_string_lossy(),
            temp,
            fontdata,
            &|_: &str| {},
            None,
            SheetsInPdf::Active,
        )
    }

    // An export and a print at once in the same instance: the second run used
    // to remove x2t-workdir while the first x2t was still reading from it.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_second_pdf_run_leaves_the_work_dir_of_the_first_alone() {
        let (root, binaries, fontdata) = installed_app("pdf-overlap");
        let started = root.join("first-x2t-started");
        fake_x2t(&binaries, &started, "1");
        let temp = root.join("temp/1-1");

        let first = {
            let (root, binaries, fontdata, temp) =
                (root.clone(), binaries.clone(), fontdata.clone(), temp.clone());
            std::thread::spawn(move || pdf_in(&root, &binaries, &fontdata, &temp, "first.pdf"))
        };
        wait_for(&started);
        let second = pdf_in(&root, &binaries, &fontdata, &temp, "second.pdf");
        let first = first.join().unwrap();

        assert_eq!(first, Ok("ok".to_string()), "the first x2t lost its work folder");
        assert_eq!(second, Ok("ok".to_string()));
        assert!(root.join("first.pdf").exists());
        assert!(root.join("second.pdf").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn two_pdf_runs_in_a_row_both_write_their_pdf() {
        let (root, binaries, fontdata) = installed_app("pdf-in-a-row");
        fake_x2t(&binaries, &root.join("started"), "0");
        let temp = root.join("temp/1-1");

        let first = pdf_in(&root, &binaries, &fontdata, &temp, "first.pdf");
        let second = pdf_in(&root, &binaries, &fontdata, &temp, "second.pdf");

        assert_eq!(first, Ok("ok".to_string()));
        assert_eq!(second, Ok("ok".to_string()));
        assert!(root.join("first.pdf").exists());
        assert!(root.join("second.pdf").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    // Stands in for an x2t that hangs: writes its pid, says it started and
    // sleeps as that same process.
    #[cfg(target_os = "linux")]
    fn hung_x2t(binaries: &std::path::Path, started: &std::path::Path, pid: &std::path::Path) {
        use std::os::unix::fs::PermissionsExt;
        let script = format!(
            "#!/bin/sh\necho $$ > '{}'\ntouch '{}'\nexec sleep 600\n",
            pid.display(),
            started.display()
        );
        let x2t = binaries.join("x2t");
        std::fs::write(&x2t, script).unwrap();
        std::fs::set_permissions(&x2t, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    // A hung PDF run used to keep x2t-workdir for good, so every later PDF of
    // the instance gave up after WORK_DIR_WAIT. Now the hung x2t is killed at
    // its limit and the next PDF, already waiting, goes ahead.
    #[cfg(target_os = "linux")]
    #[test]
    fn after_a_hung_pdf_run_the_next_one_does_not_wait_for_the_work_dir() {
        let (root, binaries, fontdata) = installed_app("pdf-hung");
        let started = root.join("hung-x2t-started");
        let pid_file = root.join("hung-x2t-pid");
        hung_x2t(&binaries, &started, &pid_file);
        let temp = root.join("temp/1-1");
        let limit = std::time::Duration::from_secs(2);

        let hung = {
            let (root, binaries, fontdata, temp) =
                (root.clone(), binaries.clone(), fontdata.clone(), temp.clone());
            std::thread::spawn(move || {
                run_x2t_to_pdf(
                    &binaries,
                    None,
                    "/d/in.docx",
                    &root.join("hung.pdf").to_string_lossy(),
                    &temp,
                    &fontdata,
                    &|_: &str| {},
                    "",
                    limit,
                )
            })
        };
        wait_for(&started);
        // The hung x2t already runs; the next run starts this one.
        let quick = root.join("quick");
        std::fs::create_dir_all(&quick).unwrap();
        fake_x2t(&quick, &root.join("next-x2t-started"), "0");
        std::fs::rename(quick.join("x2t"), binaries.join("x2t")).unwrap();
        let (sender, receiver) = std::sync::mpsc::channel();
        {
            let (root, binaries, fontdata, temp) =
                (root.clone(), binaries.clone(), fontdata.clone(), temp.clone());
            std::thread::spawn(move || {
                let _ = sender.send(pdf_in(&root, &binaries, &fontdata, &temp, "next.pdf"));
            });
        }
        let next = receiver
            .recv_timeout(limit + std::time::Duration::from_secs(20))
            .expect("the next PDF still waits for the work folder");
        let hung = hung.join().unwrap();

        assert_eq!(hung, Err("x2t timed out after 2 s".to_string()));
        let pid = std::fs::read_to_string(&pid_file).unwrap();
        assert!(!is_running(pid.trim()), "the hung x2t is still running");
        assert_eq!(next, Ok("ok".to_string()));
        assert!(root.join("next.pdf").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    // PDF runs leave one work folder in the instance, x2t-workdir, which the
    // document cleanup keeps and the end of the instance removes with the rest
    // (temp_layout: ending_an_instance_removes_its_folder). A plain folder
    // stands in for the instance: the corpus builds this file without
    // temp_layout.
    #[cfg(target_os = "linux")]
    #[test]
    fn pdf_runs_leave_one_work_folder_in_the_instance() {
        let (root, binaries, fontdata) = installed_app("pdf-instance-end");
        fake_x2t(&binaries, &root.join("started"), "0");
        let instance_dir = root.join("temp").join("instance");
        std::fs::create_dir_all(&instance_dir).unwrap();

        pdf_in(&root, &binaries, &fontdata, &instance_dir, "first.pdf").unwrap();
        pdf_in(&root, &binaries, &fontdata, &instance_dir, "second.pdf").unwrap();

        let work_folders = |dir: &std::path::Path| -> Vec<String> {
            std::fs::read_dir(dir)
                .map(|entries| {
                    entries
                        .flatten()
                        .map(|entry| entry.file_name().to_string_lossy().into_owned())
                        .filter(|name| name.starts_with("x2t-workdir"))
                        .collect()
                })
                .unwrap_or_default()
        };
        assert_eq!(work_folders(&instance_dir), vec!["x2t-workdir".to_string()]);
        let _ = std::fs::remove_dir_all(&root);
    }

    // A hung x2t keeps the folder: the next run in that instance gives up after
    // the wait, and a run in another instance does not wait at all.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_held_work_dir_makes_the_next_run_give_up_after_the_wait() {
        let root = scratch_dir("work-dir-hold");
        let instance = root.join("1-1");
        let other = root.join("2-2");
        let wait = std::time::Duration::from_millis(200);

        let held = hold_work_dir(&instance, wait).unwrap();
        let started = std::time::Instant::now();
        let error = hold_work_dir(&instance, wait).err().expect("the folder is held");

        assert!(started.elapsed() >= wait);
        assert!(error.contains("still in use"), "{}", error);
        assert!(hold_work_dir(&other, wait).is_ok(), "another instance does not wait");
        drop(held);
        assert!(hold_work_dir(&instance, wait).is_ok(), "the end of the run frees it");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn plain_paths_give_the_same_convert_params_as_before() {
        let xml = convert_params_xml(
            r"C:\Users\u\Doc.docx",
            r"C:\Temp\eo\Editor.bin",
            8192,
            r"C:\Temp\eo",
            "<m_nCsvTxtEncoding>46</m_nCsvTxtEncoding>\n",
        );
        assert_eq!(
            xml,
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
<TaskQueueDataConvert xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"\n                      \
xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\">\n\
<m_sFileFrom>C:/Users/u/Doc.docx</m_sFileFrom>\n\
<m_sFileTo>C:/Temp/eo/Editor.bin</m_sFileTo>\n\
<m_nFormatTo>8192</m_nFormatTo>\n\
<m_sTempDir>C:/Temp/eo</m_sTempDir>\n\
<m_nCsvTxtEncoding>46</m_nCsvTxtEncoding>\n\
<options>\n\
<allowPrivateIP>false</allowPrivateIP>\n\
<allowNetworkRequest>false</allowNetworkRequest>\n\
</options>\n\
</TaskQueueDataConvert>"
        );
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn convert_params_keep_a_backslash_that_is_part_of_a_name() {
        let xml = convert_params_xml(
            "/home/u/a\\b.docx",
            "/tmp/eo\\1/Editor.bin",
            8192,
            "/tmp/eo\\1",
            "",
        );
        assert!(xml.contains("<m_sFileFrom>/home/u/a\\b.docx</m_sFileFrom>"), "{}", xml);
        assert!(xml.contains("<m_sFileTo>/tmp/eo\\1/Editor.bin</m_sFileTo>"), "{}", xml);
        assert!(xml.contains("<m_sTempDir>/tmp/eo\\1</m_sTempDir>"), "{}", xml);
    }

    #[test]
    fn convert_params_escape_every_path_in_name_and_folder() {
        let xml = convert_params_xml(
            "/home/u/Q&A/R&D.docx",
            "/tmp/a<b>/s<r>.docx",
            65,
            "/tmp/T&C",
            "",
        );
        assert!(xml.contains("<m_sFileFrom>/home/u/Q&amp;A/R&amp;D.docx</m_sFileFrom>"));
        assert!(xml.contains("<m_sFileTo>/tmp/a&lt;b&gt;/s&lt;r&gt;.docx</m_sFileTo>"));
        assert!(xml.contains("<m_sTempDir>/tmp/T&amp;C</m_sTempDir>"));
        assert!(!xml.contains("Q&A") && !xml.contains("a<b>") && !xml.contains("T&C"));
    }

    #[test]
    fn convert_params_keep_the_text_options_as_markup() {
        let extra =
            "<m_nCsvTxtEncoding>46</m_nCsvTxtEncoding>\n<m_nCsvDelimiter>2</m_nCsvDelimiter>\n";
        let xml = convert_params_xml("/d/A&amp;B.csv", "/t/Editor.bin", 8192, "/t", extra);
        assert!(xml.contains(extra));
        assert!(xml.contains("<m_sFileFrom>/d/A&amp;amp;B.csv</m_sFileFrom>"));
    }

    #[test]
    fn the_convert_env_names_the_app_and_adds_the_library_folder_on_linux_only() {
        use std::ffi::OsString;
        let library_dir = "/opt/Euro Office/binaries";
        let env = convert_env(std::path::Path::new(library_dir));
        let app_name = ("APPLICATION_NAME", OsString::from(APPLICATION_NAME));
        if cfg!(target_os = "linux") {
            let library_path = ("LD_LIBRARY_PATH", OsString::from(library_dir));
            assert_eq!(env, vec![app_name, library_path]);
        } else {
            assert_eq!(env, vec![app_name]);
        }
    }

    // The value of `name` that `cmd` sets for x2t, if it sets one.
    pub(super) fn env_value<'a>(
        cmd: &'a std::process::Command,
        name: &str,
    ) -> Option<&'a std::ffi::OsStr> {
        cmd.get_envs()
            .find(|(key, _)| *key == name)
            .and_then(|(_, value)| value)
    }

    fn pdf_test_command() -> std::process::Command {
        pdf_command(
            std::path::Path::new("/tmp/eo/work/x2t"),
            std::path::Path::new("/tmp/eo/work"),
            std::path::Path::new("/tmp/eo/pdf.xml"),
            std::path::Path::new("/opt/Euro Office/binaries"),
        )
    }

    #[test]
    fn the_pdf_export_names_the_app() {
        let cmd = pdf_test_command();
        assert_eq!(
            env_value(&cmd, "APPLICATION_NAME"),
            Some(std::ffi::OsStr::new(APPLICATION_NAME))
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn the_pdf_export_loads_the_work_dir_libraries_first() {
        let cmd = pdf_test_command();
        assert_eq!(
            env_value(&cmd, "LD_LIBRARY_PATH"),
            Some(std::ffi::OsStr::new("/tmp/eo/work:/opt/Euro Office/binaries"))
        );
    }

    #[test]
    fn convert_params_without_text_options_have_no_extra_elements() {
        let xml = convert_params_xml("/d/in.docx", "/t/Editor.bin", 8192, "/t", "");
        let expected_end = format!("<m_sTempDir>/t</m_sTempDir>\n{}</TaskQueueDataConvert>", x2t_options_xml());
        assert!(xml.ends_with(&expected_end), "{}", xml);
    }

    #[test]
    fn the_options_block_turns_off_network_and_outside_files() {
        let options = x2t_options_xml();
        assert!(options.starts_with("<options>"), "{}", options);
        assert!(options.contains("<allowPrivateIP>false</allowPrivateIP>"), "{}", options);
        assert!(options.contains("<allowNetworkRequest>false</allowNetworkRequest>"), "{}", options);
        assert!(options.ends_with("</options>\n"), "{}", options);
    }

    #[test]
    fn pdf_params_end_with_the_options_block() {
        let xml = pdf_params_xml("/d/in.docx", "/d/out.pdf", "/f", "/f/AllFonts.js");
        let expected_end = format!("{}</TaskQueueDataConvert>", x2t_options_xml());
        assert!(xml.ends_with(&expected_end), "{}", xml);
    }

    #[test]
    fn convert_params_end_with_the_options_block() {
        let expected_end = format!("{}</TaskQueueDataConvert>", x2t_options_xml());
        let plain = convert_params_xml("/d/in.docx", "/t/Editor.bin", 8192, "/t", "");
        assert!(plain.ends_with(&expected_end), "{}", plain);
        let text = "<m_nCsvTxtEncoding>46</m_nCsvTxtEncoding>\n";
        let with_text = convert_params_xml("/d/in.csv", "/t/Editor.bin", 8192, "/t", text);
        assert!(with_text.ends_with(&expected_end), "{}", with_text);
    }

    const DOCX: i32 = 65;

    fn font_dir_for(file_name: &str) -> String {
        let folder = std::path::Path::new("/c/fonts/gen-1");
        let format_from = detect_format(std::path::Path::new(file_name));
        editor_bin_font_dir_xml(format_from, EDITOR_BIN_FORMAT, Some(folder))
    }

    #[test]
    fn a_spreadsheet_opens_without_the_font_folder() {
        let spreadsheets = [
            "a.xlsx", "a.xls", "a.xlsm", "a.xltx", "a.xltm", "a.xlsb", "a.ods", "a.ots",
            "a.fods", "a.csv", "A.ODS",
        ];
        for name in spreadsheets {
            assert_eq!(font_dir_for(name), "", "{}", name);
        }
    }

    #[test]
    fn a_document_and_a_presentation_open_with_the_font_folder() {
        for name in ["a.docx", "a.odt", "a.txt", "a.pptx", "a.odp"] {
            assert!(font_dir_for(name).contains("<m_sFontDir>"), "{}", name);
        }
    }

    #[test]
    fn only_the_spreadsheet_formats_are_spreadsheets() {
        let mut spreadsheets = Vec::new();
        for ext in CONVERTED_EXTENSIONS {
            let format = detect_format(std::path::Path::new(&format!("a.{}", ext)));
            if is_spreadsheet_format(format) {
                spreadsheets.push(ext);
            }
        }
        let expected = ["xlsx", "xls", "xlsm", "xltx", "xltm", "xlsb", "ods", "ots", "fods", "csv"];
        assert_eq!(spreadsheets, expected);
        assert!(!is_spreadsheet_format(EDITOR_BIN_FORMAT));
        assert!(!is_spreadsheet_format(513));
        assert!(!is_spreadsheet_format(0));
    }

    #[test]
    fn an_open_names_the_font_cache_folder() {
        let folder = std::path::Path::new("/c/fonts/gen-1");
        let fonts = editor_bin_font_dir_xml(DOCX, EDITOR_BIN_FORMAT, Some(folder));
        assert_eq!(fonts, "<m_sFontDir>/c/fonts/gen-1</m_sFontDir>\n");
        let xml = convert_params_xml("/d/in.docx", "/t/Editor.bin", EDITOR_BIN_FORMAT, "/t", &fonts);
        let expected_end = format!("{}{}</TaskQueueDataConvert>", fonts, x2t_options_xml());
        assert!(xml.ends_with(&expected_end), "{}", xml);
    }

    #[test]
    fn without_a_font_cache_an_open_scans_the_system_fonts() {
        assert_eq!(editor_bin_font_dir_xml(DOCX, EDITOR_BIN_FORMAT, None), "");
    }

    #[test]
    fn a_save_gets_no_font_folder() {
        let folder = std::path::Path::new("/c/fonts/gen-1");
        assert_eq!(editor_bin_font_dir_xml(EDITOR_BIN_FORMAT, 65, Some(folder)), "");
        assert_eq!(editor_bin_font_dir_xml(EDITOR_BIN_FORMAT, 513, Some(folder)), "");
    }

    #[test]
    fn the_font_folder_is_escaped_once() {
        let folder = std::path::Path::new("/opt/R&D <x>/fonts");
        let fonts = editor_bin_font_dir_xml(DOCX, EDITOR_BIN_FORMAT, Some(folder));
        assert_eq!(fonts, "<m_sFontDir>/opt/R&amp;D &lt;x&gt;/fonts</m_sFontDir>\n");
    }

    #[test]
    fn the_font_folder_loses_the_extended_prefix() {
        let folder = std::path::Path::new(r"\\?\C:\Users\me\fonts");
        let fonts = editor_bin_font_dir_xml(DOCX, EDITOR_BIN_FORMAT, Some(folder));
        assert!(!fonts.contains('?'), "{}", fonts);
        assert!(fonts.contains("C:"), "{}", fonts);
    }

    #[test]
    fn every_params_xml_has_the_options_block_once() {
        let all = [
            pdf_params_xml("/d/in.docx", "/d/out.pdf", "/f", "/f/AllFonts.js"),
            pdf_params_xml_with("/d/in.pdf", "/d/out.pdf", "/f", "/f/AllFonts.js", &pdf_changes_params("/t")),
            convert_params_xml("/d/in.docx", "/t/Editor.bin", 8192, "/t", ""),
            convert_params_xml("/t/Editor.bin", "/d/out.docx", 65, "/t", ""),
        ];
        for xml in all {
            assert_eq!(xml.matches("<options>").count(), 1, "{}", xml);
            assert_eq!(xml.matches("<allowPrivateIP>false</allowPrivateIP>").count(), 1, "{}", xml);
            assert_eq!(xml.matches("<allowNetworkRequest>false</allowNetworkRequest>").count(), 1, "{}", xml);
        }
    }

    const HTML_HEAD: &[u8] = b"<html><body>";
    const OOXML_EXTENSIONS: &[&str] = &[
        "docx", "docm", "dotx", "dotm", "xlsx", "xlsm", "xltx", "xltm", "pptx", "pptm", "potx", "potm",
        "ppsx", "ppsm",
    ];
    const ODF_EXTENSIONS: &[&str] = &["odt", "ods", "odp", "ott", "ots", "otp"];

    fn matches(name: &str, bytes: &[u8]) -> bool {
        content_matches_extension(std::path::Path::new(name), &ContentSample::of(bytes))
    }

    // The smallest end of a central directory: an empty ZIP.
    const EMPTY_ZIP: &[u8] = b"PK\x05\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";

    fn followed_by(first: &[u8], then: &[u8]) -> Vec<u8> {
        let mut bytes = first.to_vec();
        bytes.extend_from_slice(then);
        bytes
    }

    #[test]
    fn an_rtf_or_a_flat_odf_with_a_zip_after_it_is_refused() {
        let rtf = b"{\\rtf1\\ansi Some text\\par}".as_slice();
        let fodt = b"<?xml version=\"1.0\"?><office:document office:version=\"1.3\"/>".as_slice();
        let zip64_locator = b"PK\x06\x07\0\0\0\0\0\0\0\0\0\0\0\0\x01\0\0\0".as_slice();
        for (name, start) in [("/d/a.rtf", rtf), ("/d/a.doc", rtf), ("/d/a.fodt", fodt)] {
            assert!(matches(name, start), "{name}");
            assert!(!matches(name, &followed_by(start, EMPTY_ZIP)), "{name}");
            assert!(!matches(name, &followed_by(start, zip64_locator)), "{name}");
        }
        assert!(!matches("/d/a.txt", &followed_by(b"text", EMPTY_ZIP)));
    }

    #[test]
    fn a_zip_end_further_back_than_minizip_looks_is_not_a_zip() {
        let rtf = followed_by(b"{\\rtf1\\ansi ", EMPTY_ZIP);
        let mut far = rtf.clone();
        far.extend(std::iter::repeat(b' ').take(ZIP_END_SEARCH_LEN));
        assert!(matches("/d/a.rtf", &far));
        let mut near = rtf;
        near.extend(std::iter::repeat(b' ').take(0xFFFF - EMPTY_ZIP.len()));
        assert!(!matches("/d/a.rtf", &near));
    }

    #[test]
    fn a_cfb_with_a_zip_inside_is_still_accepted() {
        let doc = followed_by(WORD97_DOC, EMPTY_ZIP);
        assert!(matches("/d/a.doc", &doc));
        assert!(matches("/d/a.docx", &followed_by(CFB_SIGNATURE, EMPTY_ZIP)));
    }

    #[test]
    fn container_extensions_accept_a_zip() {
        for ext in OOXML_EXTENSIONS.iter().chain(ODF_EXTENSIONS) {
            assert!(matches(&format!("/d/a.{ext}"), b"PK\x03\x04rest"), "{ext}");
        }
    }

    #[test]
    fn ooxml_extensions_accept_a_cfb_and_odf_ones_do_not() {
        for ext in OOXML_EXTENSIONS {
            assert!(matches(&format!("/d/a.{ext}"), CFB_SIGNATURE), "{ext}");
        }
        for ext in ODF_EXTENSIONS {
            assert!(!matches(&format!("/d/a.{ext}"), CFB_SIGNATURE), "{ext}");
        }
    }

    #[test]
    fn container_extensions_reject_html_and_an_empty_file() {
        for ext in OOXML_EXTENSIONS.iter().chain(ODF_EXTENSIONS) {
            assert!(!matches(&format!("/d/a.{ext}"), HTML_HEAD), "{ext}");
            assert!(!matches(&format!("/d/a.{ext}"), b""), "{ext}");
        }
    }

    #[test]
    fn container_extension_check_ignores_case() {
        assert!(!matches("/d/A.DOCX", HTML_HEAD));
        assert!(matches("/d/A.DOCX", b"PK\x03\x04"));
    }

    #[test]
    fn txt_and_csv_take_any_text() {
        for name in ["/d/a.txt", "/d/a.CSV"] {
            assert!(matches(name, b"a,b\n1,2\n"), "{name}");
        }
    }

    #[test]
    fn an_extension_outside_the_list_is_refused() {
        let contents: [&[u8]; 4] = [b"PK\x03\x04rest", CFB_SIGNATURE, b"just some text\n", b"<?xml version=\"1.0\"?><a/>"];
        for name in ["/d/a.xml", "/d/a.html", "/d/a.mht", "/d/a.xlam", "/d/a.ppam", "/d/a.pdf", "/d/a"] {
            assert!(!is_converted_extension(std::path::Path::new(name)), "{name}");
            for content in contents {
                assert!(!matches(name, content), "{name}");
            }
        }
    }

    #[test]
    fn xltm_potm_and_ppsm_are_converted_like_the_others_of_their_family() {
        for ext in ["xltm", "potm", "ppsm", "XLTM"] {
            let name = format!("/d/a.{ext}");
            assert!(is_converted_extension(std::path::Path::new(&name)), "{ext}");
            assert!(matches(&name, b"PK\x03\x04rest"), "{ext}");
            assert!(matches(&name, CFB_SIGNATURE), "{ext}");
            assert!(!matches(&name, b"just some text\n"), "{ext}");
        }
    }

    // One content each listed extension takes, so none falls to the refusal.
    #[test]
    fn every_listed_extension_has_a_content_it_takes() {
        let contents: [&[u8]; 6] = [
            b"PK\x03\x04rest",
            CFB_SIGNATURE,
            b"{\\rtf1\\ansi",
            b"<?xml version=\"1.0\"?><office:document>",
            EXCEL_2003_XML_HEAD,
            b"just some text\n",
        ];
        for ext in CONVERTED_EXTENSIONS {
            let name = format!("/d/a.{ext}");
            assert!(is_converted_extension(std::path::Path::new(&name)), "{ext}");
            assert!(contents.iter().any(|content| matches(&name, content)), "{ext}");
        }
    }

    #[test]
    fn an_rtf_must_start_like_one() {
        let heads: [&[u8]; 4] = [HTML_HEAD, b"just some text\n", b"", b"<!DOCTYPE html><html>"];
        for head in heads {
            assert!(!matches("/d/a.rtf", head), "{}", String::from_utf8_lossy(head));
            assert!(!matches("/d/A.RTF", head), "{}", String::from_utf8_lossy(head));
        }
    }

    #[test]
    fn an_rtf_is_accepted_with_or_without_a_bom_and_blank_space() {
        let heads: [&[u8]; 4] = [
            b"{\\rtf1\\ansi\\deff0",
            b"\xEF\xBB\xBF{\\rtf1\\ansi",
            b"\xEF\xBB\xBF\r\n {\\rtf1\\ansi",
            b"\r\n{\\rtf1\\ansi",
        ];
        for head in heads {
            assert!(matches("/d/a.rtf", head), "{}", String::from_utf8_lossy(head));
        }
    }

    #[test]
    fn legacy_binary_extensions_accept_a_cfb_or_a_zip() {
        for name in ["/d/a.doc", "/d/a.xls", "/d/a.ppt", "/d/A.DOC"] {
            assert!(matches(name, CFB_SIGNATURE), "{name}");
            assert!(matches(name, b"PK\x03\x04rest"), "{name}");
            assert!(!matches(name, b"just some text\n"), "{name}");
            assert!(!matches(name, HTML_HEAD), "{name}");
            assert!(!matches(name, b""), "{name}");
        }
    }

    #[test]
    fn legacy_extensions_reject_html() {
        let doctype = b"<!DOCTYPE html><html><body>";
        let spaced = b"\xEF\xBB\xBF\n<html xmlns:x=\"urn:schemas-microsoft-com:office:excel\">";
        for name in ["/d/a.doc", "/d/a.xls", "/d/a.ppt"] {
            assert!(!matches(name, HTML_HEAD), "{name}");
            assert!(!matches(name, doctype), "{name}");
            assert!(!matches(name, spaced), "{name}");
        }
    }

    fn utf32le(text: &str) -> Vec<u8> {
        text.chars().flat_map(|c| (c as u32).to_le_bytes()).collect()
    }

    fn utf32be(text: &str) -> Vec<u8> {
        text.chars().flat_map(|c| (c as u32).to_be_bytes()).collect()
    }

    fn utf16le_with_bom(text: &str) -> Vec<u8> {
        let units = text.encode_utf16().flat_map(u16::to_le_bytes);
        UTF16_LE_BOM.iter().copied().chain(units).collect()
    }

    // What x2t would read a copy without a BOM holding `bytes` as.
    fn signature(bytes: &[u8]) -> Option<&'static str> {
        text_copy_signature(&ContentSample::of(bytes), &[])
    }

    const WORD_FLAT: &str = "Word 97-2003 without a container";
    const EXCEL_FLAT: &str = "Excel 97-2003 without a container";

    // Texts that start like a format, with what x2t finds in them as plain bytes.
    const TEXTS_LIKE_A_FORMAT: [(&str, &str); 14] = [
        ("DOCY;v10;0;AAAA", "an editor document (DOCY)"),
        ("XLSY;v10;0;AAAA", "an editor spreadsheet (XLSY)"),
        ("PPTY;v10;0;AAAA", "an editor presentation (PPTY)"),
        ("VSDY;v10;0;AAAA", "an editor drawing (VSDY)"),
        (
            "<w:wordDocument xmlns:w=\"http://schemas.microsoft.com/office/word/2003/wordml\">",
            "an Office document in a single XML",
        ),
        ("{\\rtf1\\ansi hello}", "RTF"),
        ("text, then %PDF-1.4", "PDF"),
        ("AT&TFORM and more", "DjVu"),
        ("<html><body>x</body></html>", "HTML"),
        ("<?xml version=\"1.0\"?><FictionBook>x</FictionBook>", "FictionBook"),
        (
            "<office:document xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" \
             office:mimetype=\"application/vnd.oasis.opendocument.text\">",
            "flat ODF",
        ),
        ("Content-Type: multipart/related\nContent-Type: text/html\n", "MHT"),
        ("<?xml version=\"1.0\"?><HWPML Version=\"2.8\">text</HWPML>", "HWPML"),
        ("PK\x03\x04 and more", "a ZIP"),
    ];

    #[test]
    fn x2t_finds_each_format_in_the_plain_bytes_of_a_text() {
        for (text, format) in TEXTS_LIKE_A_FORMAT {
            assert_eq!(signature(text.as_bytes()), Some(format), "{text}");
        }
    }

    #[test]
    fn a_utf32_copy_of_the_same_texts_is_read_as_text() {
        for (text, _) in TEXTS_LIKE_A_FORMAT {
            assert_eq!(signature(&utf32le(text)), None, "{text}");
            assert_eq!(signature(&utf32be(text)), None, "{text}");
        }
    }

    // The first characters whose UTF-32 LE bytes start like a format.
    const SIGNATURE_STARTS: [(char, &str); 7] = [
        ('\u{409}', EXCEL_FLAT),
        ('\u{809}', EXCEL_FLAT),
        ('\u{209}', EXCEL_FLAT),
        ('\u{40009}', EXCEL_FLAT),
        ('\u{A5DB}', WORD_FLAT),
        ('\u{A5DC}', WORD_FLAT),
        ('\u{A5EC}', WORD_FLAT),
    ];

    #[test]
    fn a_utf32_le_copy_that_starts_with_some_characters_is_read_as_a_sheet_or_a_document() {
        for (first, format) in SIGNATURE_STARTS {
            let text = format!("{first}abc\n");
            assert_eq!(signature(&utf32le(&text)), Some(format), "{first:?}");
        }
    }

    #[test]
    fn the_other_copies_of_those_texts_are_read_as_text() {
        for (first, _) in SIGNATURE_STARTS {
            let text = format!("{first}abc\n");
            assert_eq!(signature(&utf32be(&text)), None, "{first:?}");
            let utf16 = ContentSample::of(&utf16le_with_bom(&text));
            assert_eq!(text_copy_signature(&utf16, UTF16_LE_BOM), None, "{first:?}");
        }
    }

    #[test]
    fn the_same_characters_past_the_start_are_read_as_text() {
        for (second, _) in SIGNATURE_STARTS {
            let text = format!("a{second}bc\n");
            assert_eq!(signature(&utf32le(&text)), None, "{second:?}");
        }
    }

    #[test]
    fn a_copy_that_starts_with_the_bom_of_another_encoding_is_read_in_that_encoding() {
        assert_eq!(signature(&utf32le("\u{FFFE}abc")), Some("UTF-16 BE"));
        assert_eq!(signature(&utf32le("\u{FEFF}abc")), Some("UTF-16 LE"));
        assert_eq!(signature(b"\xEF\xBB\xBFabc"), Some("UTF-8"));
        assert_eq!(signature(&utf32be("\u{FFFE}abc")), None);
        assert_eq!(signature(&utf32be("\u{FEFF}abc")), None);
    }

    #[test]
    fn a_utf16_copy_is_read_after_its_own_bom() {
        let copy = ContentSample::of(&utf16le_with_bom("a,\u{1F600}\n\u{20000},1"));
        assert_eq!(text_copy_signature(&copy, UTF16_LE_BOM), None);
        assert_eq!(text_copy_signature(&copy, &[]), Some("UTF-16 LE"));
    }

    #[test]
    fn a_utf16_copy_with_a_bom_that_starts_with_markup_may_be_read_as_xml() {
        for text in ["<html>,x\nsmile,\u{1F600}", " \r\n<a>,\u{1F600}", "<5,\u{1F600}"] {
            let copy = ContentSample::of(&utf16le_with_bom(text));
            assert_eq!(text_copy_signature(&copy, UTF16_LE_BOM), Some("XML"), "{text:?}");
        }
        let later = ContentSample::of(&utf16le_with_bom("a,<html>\n\u{1F600},1"));
        assert_eq!(text_copy_signature(&later, UTF16_LE_BOM), None);
    }

    // libxml2 takes UTF-16 LE without a BOM only when it starts with "<?".
    #[test]
    fn a_utf16_copy_without_a_bom_that_starts_with_an_element_is_read_as_text() {
        assert_eq!(signature(&utf16le("<html>,x\nsmile,\u{1F600}")), None);
    }

    #[test]
    fn x2t_decodes_a_utf16_copy_to_look_for_an_office_document_in_a_single_xml() {
        let namespace = "xmlns:w=\"http://schemas.microsoft.com/office/word/2003/wordml\"";
        let copy = ContentSample::of(&utf16le_with_bom(&format!("a,{namespace}\n")));
        assert_eq!(text_copy_signature(&copy, UTF16_LE_BOM), Some("an Office document in a single XML"));
    }

    // U+5025 U+4644 "-" in UTF-16 LE are the bytes of "%PDF-" and one more.
    #[test]
    fn x2t_finds_a_pdf_in_the_code_units_of_a_utf16_copy() {
        let copy = ContentSample::of(&utf16le_with_bom("a,\u{5025}\u{4644}-\n"));
        assert_eq!(text_copy_signature(&copy, UTF16_LE_BOM), Some("PDF"));
        assert_eq!(signature(&utf32le("a,\u{5025}\u{4644}-\n")), None);
    }

    #[test]
    fn a_pdf_header_counts_anywhere_but_at_the_very_end_or_after_pk() {
        assert_eq!(signature(b"some text %PDF-1.4 more"), Some("PDF"));
        assert_eq!(signature(b"some text %PDF-"), None);
        assert_eq!(signature(b"PK is not a ZIP here %PDF-1.4"), None);
    }

    #[test]
    fn an_html_tag_at_the_start_ends_the_search_when_the_file_does_not_end_like_html() {
        let mht = "<html>\nContent-Type: multipart/related\nContent-Type: text/html\n";
        assert_eq!(signature(mht.as_bytes()), None);
        assert_eq!(signature(&mht.as_bytes()[1..]), Some("MHT"));
    }

    #[test]
    fn the_end_of_a_zip_or_the_start_of_a_compound_file_is_a_container() {
        assert_eq!(signature(&[b"text before ", EMPTY_ZIP].concat()), Some("a ZIP"));
        assert_eq!(signature(&[CFB_SIGNATURE, b"text after"].concat()), Some("a compound file"));
    }

    fn utf16le(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    fn utf16be(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_be_bytes).collect()
    }

    // U+2020 is 20 20 in UTF-16, two of the bytes skipped before the markup.
    const XML_TEXTS: [(&str, Option<&str>); 11] = [
        ("<?xml version='1.0'?><html><body>x</body></html>", Some("HTML")),
        ("<?xml version='1.0'?>\n<!-- c --><!DOCTYPE html>\n<x:html xmlns:x='u'>", Some("HTML")),
        ("<?php echo 1; ?>\n<html>x", Some("HTML")),
        ("<?xml version='1.0'?><svg width='1'/>", Some("SVG")),
        (" \n\t<?xml version='1.0'?><svg>x", Some("SVG")),
        ("\u{2020}<?xml version='1.0'?><svg>x", Some("SVG")),
        ("<?xml version='1.0'?><a>b</a>", None),
        ("<?xml version='1.0'?><HTML>x", None),
        ("<?php echo 1; ?>", None),
        ("\r\n<?xml version='1.0'?><html>x", None),
        ("<html><body>x</body></html>", None),
    ];

    #[test]
    fn a_utf16_copy_without_a_bom_that_starts_with_xml_markup_is_read_by_its_first_element() {
        for (text, format) in XML_TEXTS {
            assert_eq!(signature(&utf16le(text)), format, "LE {text:?}");
            assert_eq!(signature(&utf16be(text)), format, "BE {text:?}");
        }
    }

    #[test]
    fn the_utf32_copies_of_the_same_xml_are_read_as_text() {
        for (text, _) in XML_TEXTS {
            assert_eq!(signature(&utf32le(text)), None, "LE {text:?}");
            assert_eq!(signature(&utf32be(text)), None, "BE {text:?}");
        }
    }

    // "{\rtf1" as the code units U+5C7B U+7472 U+3166.
    #[test]
    fn a_utf16_le_copy_without_a_bom_starts_like_a_format_where_utf16_be_does_not() {
        let cases = [
            ("\u{5C7B}\u{7472}\u{3166}\u{1F600}", "RTF"),
            ("\u{409}\u{443} \u{1F600}", EXCEL_FLAT),
            ("\u{A5DB}a \u{1F600}", WORD_FLAT),
            ("\u{BBEF}\u{BF} \u{1F600}", "UTF-8"),
        ];
        for (text, format) in cases {
            assert_eq!(signature(&utf16le(text)), Some(format), "{text:?}");
            assert_eq!(signature(&utf16be(text)), None, "{text:?}");
        }
    }

    #[test]
    fn a_utf16_copy_without_a_bom_that_starts_with_u_fffe_is_read_after_a_bom_either_way() {
        assert_eq!(signature(&utf16le("\u{FFFE}a \u{1F600}")), Some("UTF-16 BE"));
        assert_eq!(signature(&utf16be("\u{FFFE}a \u{1F600}")), Some("UTF-16 LE"));
    }

    #[test]
    fn ordinary_text_is_read_as_text_in_every_copy() {
        for text in ["abc\nxyz\n", "\u{443}\u{431}\u{430}\u{432}\n", "\u{4E2D}\u{6587}\n", "\t\u{4}b\n"] {
            assert_eq!(signature(&utf32le(text)), None, "{text:?}");
            assert_eq!(signature(&utf32be(text)), None, "{text:?}");
            let utf16 = ContentSample::of(&utf16le_with_bom(text));
            assert_eq!(text_copy_signature(&utf16, UTF16_LE_BOM), None, "{text:?}");
        }
    }

    #[test]
    fn an_rtf_doc_is_accepted_with_or_without_a_bom() {
        assert!(matches("/d/a.doc", b"{\\rtf1\\ansi\\deff0"));
        assert!(matches("/d/a.doc", b"\xEF\xBB\xBF{\\rtf1\\ansi"));
        assert!(matches("/d/a.doc", b"\xEF\xBB\xBF\r\n {\\rtf1\\ansi"));
    }

    #[test]
    fn rtf_is_only_accepted_as_doc() {
        assert!(!matches("/d/a.xls", b"{\\rtf1\\ansi"));
        assert!(!matches("/d/a.ppt", b"{\\rtf1\\ansi"));
    }

    // The first bytes Excel 2003 writes for "XML Spreadsheet 2003".
    const EXCEL_2003_XML_HEAD: &[u8] = b"<?xml version=\"1.0\"?>\r\n\
<?mso-application progid=\"Excel.Sheet\"?>\r\n\
<Workbook xmlns=\"urn:schemas-microsoft-com:office:spreadsheet\"\r\n\
 xmlns:o=\"urn:schemas-microsoft-com:office:office\"\r\n\
 xmlns:x=\"urn:schemas-microsoft-com:office:excel\"\r\n\
 xmlns:ss=\"urn:schemas-microsoft-com:office:spreadsheet\"\r\n\
 xmlns:html=\"http://www.w3.org/TR/REC-html40\">\r\n";

    #[test]
    fn an_excel_2003_xml_xls_is_accepted() {
        assert!(matches("/d/a.xls", EXCEL_2003_XML_HEAD));
        assert!(matches("/d/A.XLS", EXCEL_2003_XML_HEAD));
    }

    #[test]
    fn spreadsheet_ml_markers_fit_in_the_bytes_read_before_conversion() {
        let head = &EXCEL_2003_XML_HEAD[..EXCEL_2003_XML_HEAD.len().min(256)];
        assert!(matches("/d/a.xls", head));
    }

    #[test]
    fn spreadsheet_ml_is_recognised_by_either_marker() {
        let only_namespace = b"\xEF\xBB\xBF<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<Workbook xmlns=\"urn:schemas-microsoft-com:office:spreadsheet\">";
        let only_progid = b"  <?xml version=\"1.0\"?><?mso-application progid=\"Excel.Sheet\"?><Workbook>";
        assert!(matches("/d/a.xls", only_namespace));
        assert!(matches("/d/a.xls", only_progid));
    }

    #[test]
    fn spreadsheet_ml_is_only_accepted_as_xls() {
        assert!(!matches("/d/a.doc", EXCEL_2003_XML_HEAD));
        assert!(!matches("/d/a.ppt", EXCEL_2003_XML_HEAD));
    }

    #[test]
    fn an_xml_xls_that_is_not_spreadsheet_ml_is_rejected() {
        let xhtml = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE html PUBLIC \"-//W3C//DTD XHTML 1.0 Strict//EN\" \"http://www.w3.org/TR/xhtml1/DTD/xhtml1-strict.dtd\">\n\
<html xmlns=\"http://www.w3.org/1999/xhtml\"><body><img src=\"/etc/passwd\"/></body></html>";
        let other_xml = b"<?xml version=\"1.0\"?><root/>";
        assert!(!matches("/d/a.xls", xhtml));
        assert!(!matches("/d/a.xls", other_xml));
    }

    const FLAT_OPC: &str = "<?xml version=\"1.0\" standalone=\"yes\"?>\r\n\
<?mso-application progid=\"Excel.Sheet\"?>\r\n\
<pkg:package xmlns:pkg=\"http://schemas.microsoft.com/office/2006/xmlPackage\">\
<pkg:part pkg:name=\"/xl/workbook.xml\"/></pkg:package>";

    #[test]
    fn a_flat_opc_package_is_refused_under_any_extension() {
        for name in ["/d/a.xls", "/d/a.xml", "/d/a.fods", "/d/a.txt", "/d/a.rtf"] {
            assert!(!matches(name, FLAT_OPC.as_bytes()), "{name}");
        }
        let word = FLAT_OPC.replace("Excel.Sheet", "Word.Document");
        assert!(!matches("/d/a.doc", word.as_bytes()));
        assert_eq!(x2t_flat_ooxml(FLAT_OPC.as_bytes()), Some(FlatOoxml::Package));
    }

    #[test]
    fn the_flat_opc_strings_are_found_past_the_first_256_bytes() {
        let padding = " ".repeat(3000);
        let rtf = format!("{{\\rtf1\\ansi{padding} {}", FLAT_OPC.replace("Excel.Sheet", "PowerPoint.Show"));
        assert!(!matches("/d/a.rtf", rtf.as_bytes()));
        let fodt = format!("<?xml version=\"1.0\"?><office:document>{padding}<!-- {EXCEL_2003_LINE_TEXT} -->");
        assert!(!matches("/d/a.fodt", fodt.as_bytes()));
    }

    const EXCEL_2003_LINE_TEXT: &str = "xmlns:ss=\"urn:schemas-microsoft-com:office:spreadsheet\"";

    #[test]
    fn a_flat_opc_package_is_found_in_utf16_too() {
        let utf16: Vec<u8> = "\u{FEFF}".chars().chain(FLAT_OPC.chars())
            .flat_map(|c| (c as u16).to_le_bytes())
            .collect();
        assert_eq!(x2t_flat_ooxml(&utf16), Some(FlatOoxml::Package));
    }

    #[test]
    fn a_spreadsheet_ml_marker_in_a_comment_of_another_root_is_refused() {
        let commented = b"<?xml version=\"1.0\"?>\n\
<!-- <Workbook xmlns=\"urn:schemas-microsoft-com:office:spreadsheet\"> progid=\"Excel.Sheet\" -->\n\
<root><item/></root>";
        assert!(!matches("/d/a.xls", commented));
        let instruction_then_other_root = b"<?xml version=\"1.0\"?><?mso-application progid=\"Excel.Sheet\"?><Book/>";
        assert!(!matches("/d/a.xls", instruction_then_other_root));
        let commented_then_workbook = b"<?xml version=\"1.0\"?><!-- note --><?mso-application progid=\"Excel.Sheet\"?>\n<Workbook>";
        assert!(matches("/d/a.xls", commented_then_workbook));
    }

    #[test]
    fn a_flat_odf_or_an_rtf_x2t_takes_for_html_is_refused() {
        let fodt = b"<?xml version=\"1.0\"?><office:document xmlns:h=\"html\"><x/></office:document><!-- </html> -->";
        let rtf = b"{\\rtf1\\ansi <html><body>Some text</body></html>}";
        assert!(!matches("/d/a.fodt", fodt));
        assert!(!matches("/d/a.rtf", rtf));
        assert!(!matches("/d/a.doc", rtf));
        assert!(!matches("/d/a.txt", rtf));
    }

    #[test]
    fn html_is_only_what_x2t_takes_for_it() {
        let late_tag = format!("{{\\rtf1\\ansi{}<html></html>}}", " ".repeat(100));
        assert!(matches("/d/a.rtf", late_tag.as_bytes()), "the tag is past the first 100 bytes");
        let unclosed = format!("{{\\rtf1 <HTML>{}}}", " ".repeat(5000));
        assert!(matches("/d/a.rtf", unclosed.as_bytes()), "no closing tag in the last bytes");
        let closed = format!("{}</Html>", unclosed);
        assert!(!matches("/d/a.rtf", closed.as_bytes()));
        let closed_far_back = format!("{{\\rtf1 <HTML></HTML>{}}}", " ".repeat(5000));
        assert!(matches("/d/a.rtf", closed_far_back.as_bytes()), "the closing tag is before the last 4096 bytes");
    }

    #[test]
    fn mht_headers_are_refused() {
        let headers = "Content-Type: multipart/related; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: text/html\r\n";
        let rtf = format!("{{\\rtf1\\ansi {headers}}}");
        let fodt = format!("<?xml version=\"1.0\"?><office:document><!-- {headers} -->");
        assert!(!matches("/d/a.rtf", rtf.as_bytes()));
        assert!(!matches("/d/a.fodt", fodt.as_bytes()));
        let one_header = format!("{{\\rtf1\\ansi Content-Type: text/html}}");
        assert!(matches("/d/a.rtf", one_header.as_bytes()));
    }

    // The root LibreOffice writes: xmlns:xhtml is one of many namespaces, well
    // past the first 100 bytes x2t looks for an html tag in.
    const FLAT_ODF_WITH_XHTML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\n\
<office:document xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" \
xmlns:style=\"urn:oasis:names:tc:opendocument:xmlns:style:1.0\" \
xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" \
xmlns:xlink=\"http://www.w3.org/1999/xlink\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
xmlns:xhtml=\"http://www.w3.org/1999/xhtml\" xmlns:grddl=\"http://www.w3.org/2003/g/data-view#\" \
office:version=\"1.3\" office:mimetype=\"application/vnd.oasis.opendocument.text\">\n\
<office:body><office:text><text:p xhtml:about=\"#p1\">Text</text:p></office:text></office:body>\n\
</office:document>\n";

    #[test]
    fn a_flat_odf_whose_root_declares_xhtml_is_accepted() {
        assert!(!html_start(FLAT_ODF_WITH_XHTML.as_bytes()));
        for name in ["/d/a.fodt", "/d/a.fods", "/d/a.fodp"] {
            assert!(matches(name, FLAT_ODF_WITH_XHTML.as_bytes()), "{name}");
        }
    }

    #[test]
    fn spreadsheet_ml_markers_without_an_xml_declaration_are_rejected() {
        let html = b"<html><body>urn:schemas-microsoft-com:office:spreadsheet</body></html>";
        assert!(!matches("/d/a.xls", html));
    }

    #[test]
    fn a_text_file_renamed_to_doc_is_rejected() {
        assert!(!matches("/d/fake.doc", b"Hello, this is plain text.\n"));
    }

    #[test]
    fn xlsb_needs_a_zip() {
        assert!(matches("/d/a.xlsb", b"PK\x03\x04rest"));
        assert!(!matches("/d/a.xlsb", CFB_SIGNATURE));
        assert!(!matches("/d/a.xlsb", b"just some text\n"));
    }

    const FLAT_ODF_EXTENSIONS: [&str; 4] = ["fodt", "fods", "fodp", "FODT"];
    const ROOT_ELEMENT: &str = "<office:document xmlns:office=\"urn:x\" office:version=\"1.3\">";

    #[test]
    fn flat_odf_extensions_accept_an_office_document_root() {
        let declaration = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>";
        let accepted = [
            format!("{declaration}{ROOT_ELEMENT}"),
            format!("{declaration}\n{ROOT_ELEMENT}"),
            format!("{declaration}\n\n{ROOT_ELEMENT}"),
            format!("\u{FEFF}{declaration}\n{ROOT_ELEMENT}"),
            format!(" \r\n\t{declaration}\r\n{ROOT_ELEMENT}"),
            format!("{declaration}<office:document/>"),
            format!("{declaration}<office:document>"),
        ];
        for ext in FLAT_ODF_EXTENSIONS {
            let name = format!("/d/a.{ext}");
            for head in &accepted {
                assert!(matches(&name, head.as_bytes()), "{ext}: {head}");
            }
        }
    }

    #[test]
    fn flat_odf_extensions_refuse_anything_else() {
        let declaration = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>";
        let refused = [
            declaration.to_string(),
            format!("{declaration}\n"),
            format!("{declaration}<html xmlns=\"http://www.w3.org/1999/xhtml\"><body>"),
            format!("{declaration}<!-- padding --><office:document>"),
            format!("{declaration}<!DOCTYPE html><office:document>"),
            format!("{declaration}<office:document-content>"),
            format!("{declaration}<other:document>"),
            "<?xml version=\"1.0\" <office:document>".to_string(),
            "just some text\n".to_string(),
            "PK\u{3}\u{4}rest".to_string(),
            "\u{FEFF}".to_string(),
            String::new(),
        ];
        for ext in FLAT_ODF_EXTENSIONS {
            let name = format!("/d/a.{ext}");
            for head in &refused {
                assert!(!matches(&name, head.as_bytes()), "{ext}: {head}");
            }
        }
    }

    #[test]
    fn the_flat_odf_documents_of_the_corpus_are_accepted() {
        let documents: [(&str, &[u8]); 3] = [
            ("/d/a.fodt", include_bytes!("../../tests/corpus/src/basic.fodt")),
            ("/d/a.fods", include_bytes!("../../tests/corpus/src/basic.fods")),
            ("/d/a.fodp", include_bytes!("../../tests/corpus/src/basic.fodp")),
        ];
        for (name, bytes) in documents {
            assert!(matches(name, bytes), "{name}");
        }
    }

    const WORD97_DOC: &[u8] = include_bytes!("../../tests/fixtures/word97.doc");
    const ENCRYPTED_DOCX: &[u8] = include_bytes!("../../tests/fixtures/encrypted-test.docx");

    #[test]
    fn real_fixtures_start_with_the_cfb_signature() {
        assert!(WORD97_DOC.starts_with(CFB_SIGNATURE));
        assert!(ENCRYPTED_DOCX.starts_with(CFB_SIGNATURE));
    }

    #[test]
    fn a_real_word_97_doc_is_accepted() {
        assert!(matches("/d/a.doc", WORD97_DOC));
    }

    #[test]
    fn a_real_encrypted_docx_is_accepted_as_docx_but_not_as_odt() {
        assert!(matches("/d/a.docx", ENCRYPTED_DOCX));
        assert!(!matches("/d/a.odt", ENCRYPTED_DOCX));
    }

    #[test]
    fn detect_format_maps_pdf_to_the_x2t_export_id() {
        // 513 is the value both PDF paths branch on before calling the converter.
        assert_eq!(detect_format(std::path::Path::new("/tmp/out.pdf")), 513);
        assert_eq!(detect_format(std::path::Path::new("/tmp/out.docx")), 65);
        assert_eq!(detect_format(std::path::Path::new("/tmp/out.unknown")), 0);
    }

    #[test]
    fn detect_format_ignores_the_case_of_the_extension() {
        assert_eq!(detect_format(std::path::Path::new("/tmp/REPORT.DOCX")), 65);
        assert_eq!(detect_format(std::path::Path::new("/tmp/Budget.Xls")), 258);
        assert_eq!(detect_format(std::path::Path::new("/tmp/SLIDES.PDF")), 513);
    }

    #[test]
    fn detect_format_knows_the_office_variants_the_open_dialog_offers() {
        let cases = [
            ("docm", 75), ("dotx", 76), ("dotm", 77), ("fodt", 78), ("ott", 79),
            ("xlsm", 261), ("xltx", 262), ("xlsb", 264), ("fods", 265), ("ots", 266),
            ("ppsx", 132), ("pptm", 133), ("potx", 135), ("fodp", 137), ("otp", 138),
        ];
        for (ext, code) in cases {
            let path = std::path::PathBuf::from(format!("/tmp/a.{}", ext));
            assert_eq!(detect_format(&path), code, "{}", ext);
        }
    }

    // AVS_OFFICESTUDIO_FILE_SPREADSHEET_XLTM, _PRESENTATION_POTM and
    // _PRESENTATION_PPSM (core/Common/OfficeFileFormats.h at v10.0.0.169).
    #[test]
    fn detect_format_knows_the_macro_templates_and_shows_opened_another_way() {
        let cases = [("xltm", 263), ("potm", 136), ("ppsm", 134)];
        for (ext, code) in cases {
            for name in [format!("/tmp/a.{}", ext), format!("/tmp/A.{}", ext.to_uppercase())] {
                assert_eq!(detect_format(std::path::Path::new(&name)), code, "{}", name);
            }
        }
    }

    #[test]
    fn blank_template_covers_the_three_editors_and_nothing_else() {
        let template = |name: &str| blank_template_for(std::path::Path::new(name));

        assert_eq!(template("/tmp/empty.docx"), Some("templates/blank.docx"));
        // The editor comes from the extension, and ODF and RTF are edited in the
        // same one: the format is only decided when the document is written.
        assert_eq!(template("/tmp/empty.odt"), Some("templates/blank.docx"));
        assert_eq!(template("/tmp/EMPTY.ODS"), Some("templates/blank.xlsx"));
        assert_eq!(template("/tmp/empty.odp"), Some("templates/blank.pptx"));

        // Out of scope on purpose: these keep failing the open instead.
        for unsupported in ["/tmp/empty.txt", "/tmp/empty.csv", "/tmp/empty.pdf",
                            "/tmp/empty.doc", "/tmp/empty.xyz", "/tmp/empty"] {
            assert_eq!(template(unsupported), None, "{} must not open blank", unsupported);
        }
    }

    #[test]
    fn the_font_scan_without_x2t_logs_why_and_fails() {
        let root = scratch_dir("fonts-no-x2t");
        let binaries = root.join("app/binaries");
        touch(&binaries.join("fonts/LiberationSans-Regular.ttf"));
        let fontdata = root.join("temp/fontdata.new-1-1");

        let mut generated = None;
        let lines = logged(|log| generated = Some(generate_fonts(&fontdata, &binaries, None, log)));

        assert_eq!(generated, Some(false));
        assert_eq!(
            lines,
            vec![
                "First-run font generation starting...",
                "ERROR: x2t executable not found, cannot generate fonts",
            ]
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}

// The walker only has a body on Linux, so the assertions are gated the same way
// even though the symlink APIs they use exist on every unix.
#[cfg(all(test, target_os = "linux"))]
mod symlink_tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> TempDir {
            let unique = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir().join(format!("eo-fonts-{}-{}", name, unique));
            std::fs::create_dir_all(&path).expect("create temp dir");
            TempDir(path)
        }

        fn join(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn setup(name: &str) -> (TempDir, PathBuf, PathBuf) {
        let temp = TempDir::new(name);
        let root = temp.join("root");
        let store = temp.join("store");
        std::fs::create_dir_all(&root).expect("create root");
        std::fs::create_dir_all(&store).expect("create store");
        (temp, root, store)
    }

    fn resolve(root: &PathBuf) -> Vec<PathBuf> {
        symlink_font_target_dirs(&[root.clone()])
    }

    #[test]
    fn symlink_to_font_file_yields_target_parent() {
        let (_temp, root, store) = setup("file");
        std::fs::write(store.join("Sans.ttf"), b"font").expect("write font");
        symlink(store.join("Sans.ttf"), root.join("Sans.ttf")).expect("link");

        let expected = std::fs::canonicalize(&store).expect("canonicalize store");
        assert_eq!(resolve(&root), vec![expected]);
    }

    #[test]
    fn symlink_to_directory_yields_that_directory() {
        let (_temp, root, store) = setup("dir");
        std::fs::write(store.join("Sans.otf"), b"font").expect("write font");
        symlink(&store, root.join("linked")).expect("link");

        let expected = std::fs::canonicalize(&store).expect("canonicalize store");
        assert_eq!(resolve(&root), vec![expected]);
    }

    #[test]
    fn real_font_file_yields_nothing() {
        let (_temp, root, _store) = setup("real");
        std::fs::write(root.join("Sans.ttf"), b"font").expect("write font");

        assert!(resolve(&root).is_empty());
    }

    #[test]
    fn broken_symlink_yields_nothing() {
        let (_temp, root, store) = setup("broken");
        symlink(store.join("Missing.ttf"), root.join("Missing.ttf")).expect("link");

        assert!(resolve(&root).is_empty());
    }

    #[test]
    fn symlink_to_non_font_file_yields_nothing() {
        let (_temp, root, store) = setup("nonfont");
        std::fs::write(store.join("notes.txt"), b"text").expect("write file");
        symlink(store.join("notes.txt"), root.join("notes.txt")).expect("link");

        assert!(resolve(&root).is_empty());
    }

    #[test]
    fn two_symlinks_to_same_target_yield_one_directory() {
        let (_temp, root, store) = setup("dedup");
        std::fs::write(store.join("Sans.ttf"), b"font").expect("write font");
        std::fs::write(store.join("Serif.TTF"), b"font").expect("write font");
        symlink(store.join("Sans.ttf"), root.join("Sans.ttf")).expect("link");
        symlink(store.join("Serif.TTF"), root.join("Serif.TTF")).expect("link");

        let expected = std::fs::canonicalize(&store).expect("canonicalize store");
        assert_eq!(resolve(&root), vec![expected]);
    }

    #[test]
    fn target_inside_the_root_yields_nothing() {
        let (_temp, root, _store) = setup("inside");
        let other = root.join("b");
        std::fs::create_dir_all(&other).expect("create subdir");
        std::fs::create_dir_all(root.join("a")).expect("create subdir");
        std::fs::write(other.join("Sans.ttf"), b"font").expect("write font");
        symlink(other.join("Sans.ttf"), root.join("a/Sans.ttf")).expect("link");

        assert!(resolve(&root).is_empty());
    }

    #[test]
    fn nested_directories_are_walked() {
        let (_temp, root, store) = setup("nested");
        let nested = root.join("a/b");
        std::fs::create_dir_all(&nested).expect("create nested");
        std::fs::write(store.join("Sans.ttf"), b"font").expect("write font");
        symlink(store.join("Sans.ttf"), nested.join("Sans.ttf")).expect("link");

        let expected = std::fs::canonicalize(&store).expect("canonicalize store");
        assert_eq!(resolve(&root), vec![expected]);
    }
}

#[cfg(test)]
mod font_scan_tests {
    use super::tests::env_value;
    use super::{font_scan_command, APPLICATION_NAME};
    use std::path::{Path, PathBuf};

    #[test]
    fn the_font_scan_names_the_app() {
        let cmd = font_scan_command(
            Path::new("/opt/Euro Office/binaries/x2t"),
            Path::new("/tmp/fontdata"),
            Path::new("/opt/Euro Office/binaries"),
        );
        assert_eq!(
            env_value(&cmd, "APPLICATION_NAME"),
            Some(std::ffi::OsStr::new(APPLICATION_NAME))
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn the_font_scan_loads_the_libraries_of_the_binaries_folder() {
        let cmd = font_scan_command(
            Path::new("/opt/Euro Office/binaries/x2t"),
            Path::new("/tmp/fontdata"),
            Path::new("/opt/Euro Office/binaries"),
        );
        assert_eq!(
            env_value(&cmd, "LD_LIBRARY_PATH"),
            Some(std::ffi::OsStr::new("/opt/Euro Office/binaries"))
        );
    }

    // resource_dir() on Windows: the scan used to receive this spelling and
    // x2t wrote it into the cache as /?/C:/... and \\?\C:\... An install on a
    // network share comes as \\?\UNC\server\... and must stay absolute.
    #[test]
    fn the_font_scan_never_sees_the_extended_prefix() {
        let cases = [
            (r"\\?\C:\Apps\Euro-Office-Lite", r"C:\Apps\Euro-Office-Lite"),
            (
                r"\\?\UNC\server\share\Euro-Office-Lite",
                r"\\server\share\Euro-Office-Lite",
            ),
        ];
        for (given, plain) in cases {
            let given = PathBuf::from(given);
            let plain = PathBuf::from(plain);
            let cmd = font_scan_command(
                &given.join("x2t.exe"),
                Path::new(r"C:\Temp\euro-office-lite\fontdata.new-1-2"),
                &given.join("binaries"),
            );

            let args: Vec<PathBuf> = cmd.get_args().map(PathBuf::from).collect();
            assert_eq!(
                args,
                vec![
                    PathBuf::from("-create-allfonts"),
                    PathBuf::from(r"C:\Temp\euro-office-lite\fontdata.new-1-2"),
                    plain.join("binaries").join("fonts"),
                ]
            );
            assert_eq!(Path::new(cmd.get_program()), plain.join("x2t.exe"));
            assert_eq!(cmd.get_current_dir(), Some(plain.join("binaries").as_path()));
        }
    }
}

#[cfg(test)]
mod fallback_scan_tests {
    use super::fallback_fonts::{self, FallbackFont};
    use super::{add_fallback_fonts, font_scan_command, scan_with_fallback};
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};

    fn scratch_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("eo-fallback-scan-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    // Runs scan_with_fallback with a scan that succeeds `successes` times and
    // returns what each scan was given.
    fn scans(
        first: &[FallbackFont],
        needed: &[FallbackFont],
        successes: usize,
    ) -> (bool, Vec<Vec<FallbackFont>>) {
        let seen = RefCell::new(Vec::new());
        let mut scan = |fallback: &[FallbackFont]| {
            seen.borrow_mut().push(fallback.to_vec());
            seen.borrow().len() <= successes
        };
        let still_needed = |_: &[FallbackFont]| needed.to_vec();
        let done = scan_with_fallback(first.to_vec(), &mut scan, &still_needed, &|_| {});
        (done, seen.into_inner())
    }

    #[test]
    fn a_scan_that_needs_nothing_more_runs_once() {
        let (done, seen) = scans(&[FallbackFont::Emoji], &[], 2);
        assert!(done);
        assert_eq!(seen, vec![vec![FallbackFont::Emoji]]);
    }

    #[test]
    fn a_scan_that_left_probes_without_a_font_runs_again_with_that_font() {
        let (done, seen) = scans(&[FallbackFont::Emoji], &[FallbackFont::Signs], 2);
        assert!(done);
        assert_eq!(
            seen,
            vec![
                vec![FallbackFont::Emoji],
                vec![FallbackFont::Emoji, FallbackFont::Signs],
            ]
        );
    }

    #[test]
    fn a_failed_scan_is_not_run_again() {
        let (done, seen) = scans(&[], &[FallbackFont::Signs], 0);
        assert!(!done);
        assert_eq!(seen, vec![Vec::<FallbackFont>::new()]);
    }

    #[test]
    fn a_failed_second_scan_fails_the_generation() {
        let (done, seen) = scans(&[], &[FallbackFont::Signs], 1);
        assert!(!done);
        assert_eq!(seen.len(), 2);
    }

    fn scan_args(fontdata: &Path, fallback: &[FallbackFont]) -> Vec<PathBuf> {
        let binaries = Path::new("/opt/eo/binaries");
        let mut cmd = font_scan_command(&binaries.join("x2t"), fontdata, binaries);
        assert!(add_fallback_fonts(&mut cmd, fontdata, fallback, &|_| {}));
        cmd.get_args().map(PathBuf::from).collect()
    }

    #[test]
    fn the_scan_is_given_the_fallback_folder_of_the_generation() {
        let fontdata = scratch_dir("given");

        let args = scan_args(&fontdata, &[FallbackFont::Emoji]);

        let folder = fontdata.join(fallback_fonts::DIR_NAME);
        assert_eq!(
            args,
            vec![
                PathBuf::from("-create-allfonts"),
                fontdata.clone(),
                PathBuf::from("/opt/eo/binaries/fonts"),
                folder.clone(),
            ]
        );
        assert!(folder.join("EOLiteEmoji.ttf").is_file());
        assert!(!folder.join("EOLiteSigns.ttf").exists());
        let _ = std::fs::remove_dir_all(&fontdata);
    }

    #[test]
    fn a_scan_without_fallback_fonts_gets_no_folder() {
        let fontdata = scratch_dir("none");

        let args = scan_args(&fontdata, &[]);

        assert_eq!(args.len(), 3);
        assert!(!fontdata.join(fallback_fonts::DIR_NAME).exists());
        let _ = std::fs::remove_dir_all(&fontdata);
    }

    // The two tests below scan with a real x2t. Ignored by default: they need
    // x2t and its libraries in EO_X2T_BINARIES, as get-x2t-ci.sh unpacks them.
    // Run: EO_X2T_BINARIES=/path/binaries cargo test -- --ignored real_x2t
    fn real_scan(name: &str) -> (PathBuf, String) {
        let Ok(binaries) = std::env::var("EO_X2T_BINARIES") else {
            panic!("EO_X2T_BINARIES is not set");
        };
        let fontdata = scratch_dir(name);
        let log = |line: &str| eprintln!("{}", line);
        assert!(super::generate_fonts(&fontdata, Path::new(&binaries), None, &log));
        let list = std::fs::read(fontdata.join("AllFonts.js")).unwrap();
        (fontdata, String::from_utf8_lossy(&list).into_owned())
    }

    #[test]
    #[ignore]
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn real_x2t_lists_the_emoji_font_from_the_folder_it_scanned() {
        let (fontdata, list) = real_scan("real-emoji");

        let font = fontdata.join("fallback-fonts").join("EOLiteEmoji.ttf");
        assert!(font.is_file(), "{} is missing", font.display());
        let listed = format!("{}\"", font.display());
        assert!(list.contains(&listed), "{} not in AllFonts.js", listed);
        let _ = std::fs::remove_dir_all(&fontdata);
    }

    // Whatever fonts the machine has: with none for a probe the scan runs
    // again with the fallback font that has it.
    #[test]
    #[ignore]
    fn real_x2t_leaves_no_probe_without_a_font() {
        let (fontdata, list) = real_scan("real-probes");

        assert_eq!(fallback_fonts::still_needed(&[], &list), Vec::new());
        let _ = std::fs::remove_dir_all(&fontdata);
    }

    #[test]
    fn fallback_fonts_that_cannot_be_written_fail_the_scan() {
        let fontdata = scratch_dir("blocked");
        std::fs::write(fontdata.join(fallback_fonts::DIR_NAME), b"a file, not a folder").unwrap();
        let binaries = Path::new("/opt/eo/binaries");
        let mut cmd = font_scan_command(&binaries.join("x2t"), &fontdata, binaries);

        assert!(!add_fallback_fonts(&mut cmd, &fontdata, &[FallbackFont::Emoji], &|_| {}));

        assert_eq!(cmd.get_args().count(), 3);
        let _ = std::fs::remove_dir_all(&fontdata);
    }
}

#[cfg(test)]
mod platform_font_dir_tests {
    use super::{macos_font_dirs, windows_font_dirs};
    use std::path::{Path, PathBuf};

    #[test]
    fn windows_dirs_come_from_windir_and_local_app_data() {
        let dirs = windows_font_dirs(
            Some(Path::new(r"C:\Windows")),
            Some(Path::new(r"C:\Users\ana\AppData\Local")),
        );
        assert_eq!(
            dirs,
            vec![
                Path::new(r"C:\Windows").join("Fonts"),
                Path::new(r"C:\Users\ana\AppData\Local")
                    .join("Microsoft")
                    .join("Windows")
                    .join("Fonts"),
                Path::new(r"C:\Users\ana\AppData\Local")
                    .join("Microsoft")
                    .join("FontCache")
                    .join("4")
                    .join("CloudFonts"),
            ]
        );
    }

    #[test]
    fn windows_dirs_without_the_variables_are_empty() {
        assert!(windows_font_dirs(None, None).is_empty());
        assert_eq!(
            windows_font_dirs(Some(Path::new("W")), None),
            vec![Path::new("W").join("Fonts")]
        );
    }

    #[test]
    fn macos_dirs_add_the_user_folder_when_home_is_known() {
        let system = vec![
            PathBuf::from("/System/Library/Fonts"),
            PathBuf::from("/Library/Fonts"),
        ];
        assert_eq!(macos_font_dirs(None), system);
        let mut with_home = system.clone();
        with_home.push(Path::new("/Users/ana").join("Library").join("Fonts"));
        assert_eq!(macos_font_dirs(Some(Path::new("/Users/ana"))), with_home);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_scan_dirs_hold_no_windows_or_macos_folders() {
        use super::font_scan_dirs;
        let dirs = font_scan_dirs(Path::new("/opt/eo/binaries"));
        assert_eq!(dirs[0], Path::new("/opt/eo/binaries").join("fonts"));
        for dir in &dirs {
            assert!(!dir.starts_with("/System/Library"), "{}", dir.display());
            assert!(!dir.starts_with("/Library"), "{}", dir.display());
            assert!(!dir.ends_with("Library/Fonts"), "{}", dir.display());
        }
    }
}
