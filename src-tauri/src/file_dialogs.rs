// The native file dialogs. What the user chooses stays in PathGrants
// (path_grants.rs); the webview gets a token and the file name.

use crate::default_folders::{self, Dialog};
use crate::file_ops::AppState;
use crate::path_grants::{file_name, GrantKind, GrantedFile, PathGrants};
use std::path::{Path, PathBuf};
use tauri::{Manager, State};
use tauri_plugin_dialog::{
    DialogExt, FileDialogBuilder, MessageDialogBuilder, MessageDialogButtons, MessageDialogKind,
};

const ALL_FILES: [&str; 1] = ["*"];

// Every one of them converts to Editor.bin with x2t 10.0.0.169.
const OPEN_EXTENSIONS: [&str; 28] = [
    "docx", "doc", "docm", "dotx", "dotm", "odt", "ott", "fodt", "rtf", "txt",
    "xlsx", "xls", "xlsm", "xltx", "xlsb", "ods", "ots", "fods", "csv",
    "pptx", "ppt", "pptm", "ppsx", "potx", "odp", "otp", "fodp", "pdf",
];

// Offered by the same Open filter, but read as text by the Markdown page
// (markdown.rs), never converted.
use crate::markdown::{HTML_EXTENSIONS, MARKDOWN_EXTENSIONS};

// What the Open filter lists: the formats x2t converts, then Markdown.
fn open_dialog_extensions() -> Vec<&'static str> {
    OPEN_EXTENSIONS.iter().chain(MARKDOWN_EXTENSIONS.iter()).copied().collect()
}

// The start screen's Edit PDF.
const PDF_EXTENSIONS: [&str; 1] = ["pdf"];

// The formats Save As writes. A chosen name without one of them gets the
// format asked for.
const SAVE_EXTENSIONS: [&str; 16] = [
    "docx", "doc", "odt", "rtf", "txt", "xlsx", "xls", "ods", "csv", "pptx", "ppt", "odp", "pdf",
    "dotx", "xltx", "potx",
];

// The templates Save As writes. x2t 10.0.0.169 gives each one the template
// content type of its family (format ids 76, 262 and 135).
const TEMPLATE_EXTENSIONS: [&str; 3] = ["dotx", "xltx", "potx"];

// The templates a new document can start from: also the macro and OpenDocument
// ones, which x2t 10.0.0.169 reads but Save As does not write. The new document
// is saved in a document format, without macros.
const TEMPLATE_SOURCE_EXTENSIONS: [&str; 9] = [
    "dotx", "dotm", "ott", "xltx", "xltm", "ots", "potx", "potm", "otp",
];

// The formats Ctrl+S writes back to the document's own path. Its own list,
// not SAVE_EXTENSIONS: x2t 10 refuses to write .doc and .ppt (exit 80/88)
// and its .xls output is not checked against the original, so a .doc, .xls
// or .ppt goes through Save As. _EO_SAVE_IN_PLACE in src/bridge.js must match
// (scripts/test-bridge-save-unwritable-format.mjs checks it).
const SAVE_IN_PLACE_EXTENSIONS: [&str; 10] = [
    "docx", "odt", "rtf", "txt", "xlsx", "ods", "csv", "pptx", "odp", "pdf",
];

// The GTK file chooser rfd uses on Linux matches each "*.ext" pattern with
// the case it is given, so REPORT.XLSM is hidden by an "xlsm" filter. Windows
// and macOS dialogs ignore case. Mixed case (Report.Docx) is still hidden.
fn open_filter_extensions(extensions: &[&str]) -> Vec<String> {
    if cfg!(any(target_os = "windows", target_os = "macos")) {
        return extensions.iter().map(|ext| ext.to_string()).collect();
    }
    with_upper_case(extensions)
}

// Each extension followed by its upper-case form.
fn with_upper_case(extensions: &[&str]) -> Vec<String> {
    let mut both = Vec::with_capacity(extensions.len() * 2);
    for ext in extensions {
        both.push(ext.to_string());
        both.push(ext.to_uppercase());
    }
    both
}

// One kind of the editor's OpenFilenameDialog.
struct PickKind {
    filter_name: &'static str,
    extensions: &'static [&'static str],
    grant: GrantKind,
    // The editor writes the chosen path into the document (a hyperlink, an
    // external reference), so it gets the path as well as the token.
    reference: bool,
}

fn pick_kind(kind: &str) -> PickKind {
    let insert = |filter_name, extensions| PickKind {
        filter_name,
        extensions,
        grant: GrantKind::Insert,
        reference: false,
    };
    match kind {
        "images" => PickKind {
            filter_name: "Images",
            extensions: &crate::protocol_limits::IMAGE_EXTENSIONS,
            grant: GrantKind::Image,
            reference: false,
        },
        "word" => insert("Documents", &["docx", "doc", "odt", "rtf", "txt"]),
        "video" => insert("Video", &["mp4", "avi", "mov", "wmv", "mkv", "webm"]),
        "audio" => insert("Audio", &["mp3", "wav", "ogg", "flac", "aac", "wma"]),
        "csv/txt" => insert("CSV / Text", &["csv", "txt"]),
        "(*.xml)" => insert("XML", &["xml"]),
        "cell" => PickKind {
            reference: true,
            ..insert("Spreadsheets", &["xlsx", "xls", "ods", "csv"])
        },
        _ => PickKind {
            reference: true,
            ..insert("All files", &ALL_FILES)
        },
    }
}

#[derive(serde::Deserialize)]
pub struct DialogFilter {
    name: String,
    extensions: Vec<String>,
}

#[derive(Debug, serde::Serialize)]
pub struct PickedFile {
    token: String,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
}

fn file_dialog(window: &tauri::WebviewWindow) -> FileDialogBuilder<tauri::Wry> {
    window.dialog().file().set_parent(window)
}

// A dialog that starts where default_folders.rs says. Only a starting point:
// the grant still comes from the path the user picks.
fn file_dialog_for(window: &tauri::WebviewWindow, which: Dialog) -> FileDialogBuilder<tauri::Wry> {
    let dialog = file_dialog(window);
    match default_folders::dialog_start(window.app_handle(), which) {
        Some(folder) => dialog.set_directory(folder),
        None => dialog,
    }
}

async fn pick_one(dialog: FileDialogBuilder<tauri::Wry>) -> Result<Option<PathBuf>, String> {
    let picked = tauri::async_runtime::spawn_blocking(move || dialog.blocking_pick_file())
        .await
        .map_err(|e| e.to_string())?;
    Ok(picked.and_then(|choice| choice.into_path().ok()))
}

async fn pick_many(dialog: FileDialogBuilder<tauri::Wry>) -> Result<Vec<PathBuf>, String> {
    let picked = tauri::async_runtime::spawn_blocking(move || dialog.blocking_pick_files())
        .await
        .map_err(|e| e.to_string())?;
    let paths = picked
        .unwrap_or_default()
        .into_iter()
        .filter_map(|choice| choice.into_path().ok())
        .collect();
    Ok(paths)
}

async fn pick_save(dialog: FileDialogBuilder<tauri::Wry>) -> Result<Option<PathBuf>, String> {
    let picked = tauri::async_runtime::spawn_blocking(move || dialog.blocking_save_file())
        .await
        .map_err(|e| e.to_string())?;
    Ok(picked.and_then(|choice| choice.into_path().ok()))
}

// The start screen's Open and the editor's File > Open.
#[tauri::command]
pub async fn pick_document(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    documents: String,
    all: String,
) -> Result<Option<GrantedFile>, String> {
    let extensions = open_filter_extensions(&open_dialog_extensions());
    let extensions: Vec<&str> = extensions.iter().map(String::as_str).collect();
    let dialog = file_dialog_for(&window, Dialog::Open)
        .add_filter(documents, &extensions)
        .add_filter(all, &ALL_FILES);
    let Some(path) = pick_one(dialog).await? else {
        return Ok(None);
    };
    Ok(Some(state.grants.grant(path, GrantKind::Open)))
}

// The start screen's Edit PDF: PDFs first, then everything. Whatever is
// chosen is granted like Open's choice, so a non-PDF opens as Open would.
#[tauri::command]
pub async fn pick_pdf(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    pdf_label: String,
    all: String,
) -> Result<Option<GrantedFile>, String> {
    let extensions = open_filter_extensions(&PDF_EXTENSIONS);
    let extensions: Vec<&str> = extensions.iter().map(String::as_str).collect();
    let dialog = file_dialog_for(&window, Dialog::Open)
        .add_filter(pdf_label, &extensions)
        .add_filter(all, &ALL_FILES);
    let Some(path) = pick_one(dialog).await? else {
        return Ok(None);
    };
    Ok(Some(state.grants.grant(path, GrantKind::Open)))
}

// The start screen's New from template: only templates, since
// create_from_template refuses anything else.
#[tauri::command]
pub async fn pick_template(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    templates: String,
) -> Result<Option<GrantedFile>, String> {
    let extensions = open_filter_extensions(&TEMPLATE_SOURCE_EXTENSIONS);
    let extensions: Vec<&str> = extensions.iter().map(String::as_str).collect();
    let dialog = file_dialog_for(&window, Dialog::Template).add_filter(templates, &extensions);
    let Some(path) = pick_one(dialog).await? else {
        return Ok(None);
    };
    Ok(Some(state.grants.grant(path, GrantKind::Open)))
}

// The editor's OpenFilenameDialog: images, documents to insert, compare or
// merge, and files a hyperlink or an external reference points to.
#[tauri::command]
pub async fn pick_files(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    kind: String,
    multiple: bool,
) -> Result<Vec<PickedFile>, String> {
    let kind = pick_kind(&kind);
    let mut dialog = file_dialog(&window).add_filter(kind.filter_name, kind.extensions);
    if kind.grant != GrantKind::Image {
        dialog = dialog.add_filter("All files", &ALL_FILES);
    }
    let paths = if multiple {
        pick_many(dialog).await?
    } else {
        pick_one(dialog).await?.into_iter().collect()
    };
    let picked = paths
        .into_iter()
        .map(|path| picked_file(&state.grants, path, &kind))
        .collect();
    Ok(picked)
}

fn picked_file(grants: &PathGrants, path: PathBuf, kind: &PickKind) -> PickedFile {
    let shown = kind.reference.then(|| path.to_string_lossy().to_string());
    let granted = grants.grant(path, kind.grant);
    PickedFile {
        token: granted.token,
        name: granted.name,
        path: shown,
    }
}

// A document names a file the user has not chosen in this session (an
// external reference saved in it): the user finds it, starting from its name.
#[tauri::command]
pub async fn locate_linked_file(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    title: String,
    name: String,
) -> Result<Option<GrantedFile>, String> {
    let dialog = file_dialog(&window)
        .set_title(title)
        .set_file_name(file_name(Path::new(&name)))
        .add_filter("All files", &ALL_FILES);
    let Some(path) = pick_one(dialog).await? else {
        return Ok(None);
    };
    Ok(Some(state.grants.grant(path, GrantKind::Insert)))
}

// Save As and Export. The filters come from the editor; where the dialog
// starts and the extension the chosen name ends with are decided here.
#[tauri::command]
pub async fn pick_save_target(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    filters: Vec<DialogFilter>,
    requested_ext: Option<String>,
    suggested_name: Option<String>,
) -> Result<Option<GrantedFile>, String> {
    let own = save_start(&state, requested_ext.as_deref());
    let fallback_ext = save_fallback_ext(requested_ext.as_deref(), own.as_deref(), &filters);
    let mut dialog = file_dialog_for(&window, Dialog::SaveAs { own: own.as_deref() });
    for filter in &filters {
        let extensions: Vec<&str> = filter.extensions.iter().map(String::as_str).collect();
        dialog = dialog.add_filter(&filter.name, &extensions);
    }
    if let Some(name) = offered_name(own.as_deref(), suggested_name.as_deref()) {
        dialog = dialog.set_file_name(name);
    }
    let Some(chosen) = pick_save(dialog).await? else {
        return Ok(None);
    };
    let path = with_save_extension(chosen.clone(), &fallback_ext);
    if asks_before_replacing(&chosen, &path) && !confirm_replace(&window, &path).await? {
        return Ok(None);
    }
    Ok(Some(state.grants.grant(path, GrantKind::Save)))
}

// The name Save As offers: the document's own file in the format asked for,
// else the one suggested for a document with no file yet.
fn offered_name(own: Option<&Path>, suggested: Option<&str>) -> Option<String> {
    if let Some(file) = own {
        return Some(file_name(file));
    }
    suggested.and_then(plain_file_name).map(str::to_string)
}

// A name the dialog may show for a document with no file yet (Untitled.md):
// a file name only, never a path, so it cannot pick the dialog's folder.
// ':' is refused for a Windows drive ("C:name").
fn plain_file_name(name: &str) -> Option<&str> {
    let has_separator = name.contains(['/', '\\', ':', '\0']);
    if name.is_empty() || name == "." || name == ".." || has_separator {
        return None;
    }
    Some(name)
}

// Asked from here, not from the webview: the answer decides the grant.
async fn confirm_replace(window: &tauri::WebviewWindow, path: &Path) -> Result<bool, String> {
    let dialog = replace_dialog(window, path);
    tauri::async_runtime::spawn_blocking(move || dialog.blocking_show())
        .await
        .map_err(|e| e.to_string())
}

fn replace_dialog(window: &tauri::WebviewWindow, path: &Path) -> MessageDialogBuilder<tauri::Wry> {
    let buttons = MessageDialogButtons::OkCancelCustom("Replace".into(), "Cancel".into());
    window
        .dialog()
        .message(replace_question(path))
        .title("Replace file?")
        .kind(MessageDialogKind::Warning)
        .buttons(buttons)
        .parent(window)
}

fn replace_question(path: &Path) -> String {
    format!(
        "\"{}\" already exists. Do you want to replace it?",
        file_name(path)
    )
}

fn first_extension(filters: &[DialogFilter]) -> Option<String> {
    filters.first()?.extensions.first().cloned()
}

// The extension a chosen name with no known one gets: the format asked for,
// else the one of the file Save As offered when the dialog offers it, else the
// first of the dialog. The macOS panel gets the offered name without its
// extension when there are several formats, so Save on it keeps the format.
fn save_fallback_ext(requested: Option<&str>, offered: Option<&Path>, filters: &[DialogFilter]) -> String {
    if let Some(ext) = requested {
        return ext.to_string();
    }
    let offered_ext = offered
        .and_then(|path| path.extension())
        .map(|ext| ext.to_string_lossy().to_lowercase());
    let in_filters = |ext: &String| filters.iter().any(|filter| filter.extensions.contains(ext));
    if let Some(ext) = offered_ext.filter(in_filters) {
        return ext;
    }
    first_extension(filters).unwrap_or_else(|| "docx".to_string())
}

fn save_start(state: &AppState, requested_ext: Option<&str>) -> Option<PathBuf> {
    let current = state.current_file.lock().unwrap().clone();
    let suggestion = state.save_suggestion.lock().unwrap().clone();
    save_start_path(current.as_deref(), suggestion.as_deref(), requested_ext)
}

// The file the document already has, in the format asked for: the open
// document, else where a recovered document was saved before. Save As starts in
// its folder and offers its name. Only a starting point: the grant still comes
// from the path the user picks.
fn save_start_path(
    current: Option<&Path>,
    suggestion: Option<&Path>,
    requested_ext: Option<&str>,
) -> Option<PathBuf> {
    let start = current.or(suggestion)?;
    Some(suggestion_with_ext(start, requested_ext))
}

// The path with its file name's extension replaced by `ext`, or added when the
// name has none.
pub fn suggestion_with_ext(path: &Path, ext: Option<&str>) -> PathBuf {
    let Some(ext) = ext else {
        return path.to_path_buf();
    };
    path.with_extension(ext)
}

// Whether Ctrl+S may write the open document back to its own path. Formats
// outside SAVE_IN_PLACE_EXTENSIONS (a .doc, a .dotx, an .xlsm, a .fodt) go
// through Save As: the bridge never sends them here, and save_file refuses them.
pub fn saves_in_place(path: &Path) -> bool {
    let ext = path
        .extension()
        .map(|ext| ext.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    SAVE_IN_PLACE_EXTENSIONS.contains(&ext.as_str())
}

// Whether a save to this path writes a template.
pub fn is_template(path: &Path) -> bool {
    let ext = path
        .extension()
        .map(|ext| ext.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    TEMPLATE_EXTENSIONS.contains(&ext.as_str())
}

// Whether a new document can start from this file.
pub fn is_template_source(path: &Path) -> bool {
    let ext = path
        .extension()
        .map(|ext| ext.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    TEMPLATE_SOURCE_EXTENSIONS.contains(&ext.as_str())
}

// A name typed without a known extension gets the format's: x2t picks the
// format from the extension.
pub fn with_save_extension(path: PathBuf, fallback_ext: &str) -> PathBuf {
    let ext = path
        .extension()
        .map(|ext| ext.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if keeps_its_extension(&ext, fallback_ext) {
        return path;
    }
    let mut name = path.into_os_string();
    name.push(".");
    name.push(fallback_ext);
    PathBuf::from(name)
}

// A Markdown Save As keeps .md and .markdown, and only those: the page writes
// text, never an office format. Its Export as HTML keeps .html and .htm, which
// export_markdown_html accepts. Every other Save As keeps the formats x2t writes.
fn keeps_its_extension(ext: &str, fallback_ext: &str) -> bool {
    if MARKDOWN_EXTENSIONS.contains(&fallback_ext) {
        return MARKDOWN_EXTENSIONS.contains(&ext);
    }
    if HTML_EXTENSIONS.contains(&fallback_ext) {
        return HTML_EXTENSIONS.contains(&ext);
    }
    SAVE_EXTENSIONS.contains(&ext)
}

// The native dialog asks before replacing the name it returns. A name the app
// extended afterwards is another file the dialog never checked.
pub fn needs_replace_confirmation(chosen: &Path, final_path: &Path, exists: bool) -> bool {
    if chosen == final_path {
        return false;
    }
    exists
}

// Whether the final path holds something the save would replace. The link
// itself is read, not followed: a link counts even when broken. A folder does
// not count: saving onto it fails later, as before.
fn replace_target_exists(final_path: &Path) -> bool {
    let Ok(metadata) = std::fs::symlink_metadata(final_path) else {
        return false;
    };
    !metadata.is_dir()
}

fn asks_before_replacing(chosen: &Path, final_path: &Path) -> bool {
    needs_replace_confirmation(chosen, final_path, replace_target_exists(final_path))
}

// The NULL check of the rfd copy in vendor/rfd. That crate's tests do not run
// with this one's, so the file is built here as well and its tests with it.
#[cfg(test)]
#[path = "../vendor/rfd/src/backend/gtk3/file_dialog/filename.rs"]
mod rfd_filename;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_file_name_is_suggested() {
        assert_eq!(plain_file_name("Untitled.md"), Some("Untitled.md"));
        for name in ["", ".", "..", "../x.md", "/tmp/x.md", "a\\b.md", "C:x.md", "a\0.md"] {
            assert_eq!(plain_file_name(name), None, "{name:?}");
        }
    }

    #[test]
    fn save_as_offers_the_name_of_the_file_the_document_has() {
        let own = Path::new("/home/u/Docs/Budget.pdf");
        assert_eq!(offered_name(Some(own), None), Some("Budget.pdf".to_string()));
        assert_eq!(
            offered_name(Some(own), Some("Untitled.md")),
            Some("Budget.pdf".to_string())
        );
    }

    #[test]
    fn save_as_of_a_document_with_no_file_offers_the_suggested_name_only() {
        assert_eq!(offered_name(None, Some("Letter.docx")), Some("Letter.docx".to_string()));
        assert_eq!(offered_name(None, Some("../Letter.docx")), None);
        assert_eq!(offered_name(None, None), None);
    }

    #[test]
    fn the_suggestion_takes_the_extension_asked_for() {
        assert_eq!(
            suggestion_with_ext(Path::new("/docs/report.v2.docx"), Some("pdf")),
            PathBuf::from("/docs/report.v2.pdf")
        );
        assert_eq!(
            suggestion_with_ext(Path::new("/home/u/my.docs/report"), Some("odt")),
            PathBuf::from("/home/u/my.docs/report.odt")
        );
        assert_eq!(
            suggestion_with_ext(Path::new("/docs/report.docx"), None),
            PathBuf::from("/docs/report.docx")
        );
    }

    #[test]
    fn the_open_filter_offers_the_legacy_and_variant_office_formats() {
        let offered = [
            "doc", "docm", "dotx", "dotm", "ott", "fodt", "xls", "xlsm", "xltx", "xlsb",
            "ots", "fods", "ppt", "pptm", "ppsx", "potx", "otp", "fodp",
        ];
        for ext in offered {
            assert!(OPEN_EXTENSIONS.contains(&ext), "{}", ext);
        }
        for ext in OPEN_EXTENSIONS {
            let path = std::path::PathBuf::from(format!("/tmp/a.{}", ext));
            assert_ne!(crate::x2t_task::detect_format(&path), 0, "{}", ext);
        }
    }

    #[test]
    fn every_document_the_dialogs_offer_is_converted_and_nothing_else() {
        use crate::x2t_task::CONVERTED_EXTENSIONS;
        let mut offered: Vec<&str> = OPEN_EXTENSIONS.into_iter().filter(|ext| *ext != "pdf").collect();
        for kind in ["word", "cell", "csv/txt"] {
            offered.extend(pick_kind(kind).extensions);
        }
        for ext in &offered {
            assert!(CONVERTED_EXTENSIONS.contains(ext), "{}", ext);
        }
        // Converted when opened another way, as before the list was closed.
        let not_offered = ["xltm", "potm", "ppsm"];
        for ext in CONVERTED_EXTENSIONS {
            assert!(offered.contains(&ext) || not_offered.contains(&ext), "{}", ext);
        }
    }

    #[test]
    fn only_the_formats_save_as_writes_are_saved_in_place() {
        for name in ["a.docx", "a.DOCX", "a.xlsx", "a.pptx", "a.odt", "a.csv", "a.pdf"] {
            assert!(saves_in_place(Path::new(name)), "{}", name);
        }
        for name in ["a.dotx", "a.docm", "a.xlsm", "a.xlsb", "a.pptm", "a.fodt", "a.ots", "a"] {
            assert!(!saves_in_place(Path::new(name)), "{}", name);
        }
    }

    #[test]
    fn legacy_binary_formats_go_through_save_as() {
        for name in ["a.doc", "a.DOC", "a.xls", "a.ppt"] {
            assert!(!saves_in_place(Path::new(name)), "{}", name);
        }
    }

    #[test]
    fn legacy_binary_formats_stay_save_as_targets() {
        for ext in ["doc", "xls", "ppt"] {
            assert!(SAVE_EXTENSIONS.contains(&ext), "{}", ext);
        }
        for ext in SAVE_IN_PLACE_EXTENSIONS {
            assert!(SAVE_EXTENSIONS.contains(&ext), "{}", ext);
        }
    }

    #[test]
    fn a_saved_name_keeps_a_known_extension_and_gains_one_otherwise() {
        assert_eq!(
            with_save_extension(PathBuf::from("/docs/other.ODT"), "docx"),
            PathBuf::from("/docs/other.ODT")
        );
        assert_eq!(
            with_save_extension(PathBuf::from("/docs/report"), "pdf"),
            PathBuf::from("/docs/report.pdf")
        );
        assert_eq!(
            with_save_extension(PathBuf::from("/docs/v1.2"), "docx"),
            PathBuf::from("/docs/v1.2.docx")
        );
    }

    #[test]
    fn a_markdown_save_as_keeps_md_and_markdown_only() {
        for name in ["/d/notes.md", "/d/notes.MD", "/d/notes.markdown"] {
            assert_eq!(with_save_extension(PathBuf::from(name), "md"), PathBuf::from(name));
        }
        assert_eq!(
            with_save_extension(PathBuf::from("/d/notes"), "md"),
            PathBuf::from("/d/notes.md")
        );
        assert_eq!(
            with_save_extension(PathBuf::from("/d/notes.docx"), "md"),
            PathBuf::from("/d/notes.docx.md")
        );
        assert_eq!(
            with_save_extension(PathBuf::from("/d/notes.md"), "docx"),
            PathBuf::from("/d/notes.md.docx"),
            "the other formats are as before"
        );
    }

    #[test]
    fn an_html_export_keeps_html_and_htm_only() {
        for name in ["/d/report.html", "/d/report.HTML", "/d/report.htm"] {
            assert_eq!(with_save_extension(PathBuf::from(name), "html"), PathBuf::from(name));
        }
        assert_eq!(
            with_save_extension(PathBuf::from("/d/report"), "html"),
            PathBuf::from("/d/report.html")
        );
        assert_eq!(
            with_save_extension(PathBuf::from("/d/report.md"), "html"),
            PathBuf::from("/d/report.md.html")
        );
        assert_eq!(
            with_save_extension(PathBuf::from("/d/report.html"), "docx"),
            PathBuf::from("/d/report.html.docx"),
            "the other formats are as before"
        );
    }

    #[test]
    fn the_open_filter_also_offers_markdown() {
        let offered = open_dialog_extensions();
        for ext in ["md", "markdown", "docx", "pdf"] {
            assert!(offered.contains(&ext), "{ext}");
        }
        assert_eq!(offered.len(), OPEN_EXTENSIONS.len() + 2);
    }

    #[test]
    fn reference_dialogs_give_the_path_and_the_others_do_not() {
        assert!(pick_kind("any").reference);
        assert!(pick_kind("cell").reference);
        for kind in ["images", "word", "video", "audio", "csv/txt", "(*.xml)"] {
            assert!(!pick_kind(kind).reference, "{kind}");
        }
        assert_eq!(pick_kind("images").grant, GrantKind::Image);
        assert_eq!(pick_kind("word").grant, GrantKind::Insert);
    }

    #[test]
    fn a_reference_path_handed_back_is_not_accepted() {
        let grants = PathGrants::default();
        let picked = picked_file(
            &grants,
            PathBuf::from("/home/u/book.xlsx"),
            &pick_kind("cell"),
        );
        let shown = picked.path.clone().expect("a reference gets its path");
        assert_eq!(shown, "/home/u/book.xlsx");
        for kind in [
            GrantKind::Open,
            GrantKind::Save,
            GrantKind::Insert,
            GrantKind::Image,
        ] {
            assert!(grants.resolve(&shown, kind).is_err());
        }
        assert!(grants.resolve(&picked.token, GrantKind::Insert).is_ok());
    }

    #[test]
    fn the_upper_case_form_follows_each_extension() {
        assert_eq!(with_upper_case(&["xlsm", "pdf"]), ["xlsm", "XLSM", "pdf", "PDF"]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_linux_open_filters_show_upper_case_names() {
        let documents = open_filter_extensions(&OPEN_EXTENSIONS);
        for ext in ["xlsm", "XLSM", "docx", "DOCX", "fodt", "FODT"] {
            assert!(documents.contains(&ext.to_string()), "{}", ext);
        }
        assert_eq!(documents.len(), OPEN_EXTENSIONS.len() * 2);
        assert_eq!(open_filter_extensions(&PDF_EXTENSIONS), ["pdf", "PDF"]);
    }

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    #[test]
    fn the_windows_and_macos_open_filters_are_not_doubled() {
        assert_eq!(open_filter_extensions(&PDF_EXTENSIONS), ["pdf"]);
    }

    #[test]
    fn pdf_filter_lists_only_pdf() {
        assert_eq!(PDF_EXTENSIONS, ["pdf"]);
    }

    #[test]
    fn open_filter_also_accepts_pdf() {
        assert!(OPEN_EXTENSIONS.contains(&"pdf"));
    }

    #[test]
    fn an_extended_name_that_exists_asks_before_replacing() {
        let chosen = PathBuf::from("/docs/Budget");
        let final_path = with_save_extension(chosen.clone(), "docx");
        assert_eq!(final_path, PathBuf::from("/docs/Budget.docx"));
        assert!(needs_replace_confirmation(&chosen, &final_path, true));
    }

    #[test]
    fn an_extended_name_that_does_not_exist_does_not_ask() {
        let chosen = PathBuf::from("/docs/Budget");
        let final_path = with_save_extension(chosen.clone(), "docx");
        assert!(!needs_replace_confirmation(&chosen, &final_path, false));
    }

    #[test]
    fn a_name_the_dialog_returned_unchanged_is_not_asked_again() {
        let chosen = PathBuf::from("/docs/Budget.docx");
        let final_path = with_save_extension(chosen.clone(), "docx");
        assert_eq!(final_path, chosen);
        assert!(!needs_replace_confirmation(&chosen, &final_path, true));
    }

    #[test]
    fn an_upper_case_extension_keeps_the_name_and_is_not_asked_again() {
        let chosen = PathBuf::from("/docs/Budget.DOCX");
        let final_path = with_save_extension(chosen.clone(), "docx");
        assert_eq!(final_path, chosen);
        assert!(!needs_replace_confirmation(&chosen, &final_path, true));
    }

    // .dotm is not a format Save As writes, so the name gains .docx.
    #[test]
    fn an_unknown_extension_gains_the_format_and_asks_if_that_exists() {
        let chosen = PathBuf::from("/docs/plantilla.dotm");
        let final_path = with_save_extension(chosen.clone(), "docx");
        assert_eq!(final_path, PathBuf::from("/docs/plantilla.dotm.docx"));
        assert!(needs_replace_confirmation(&chosen, &final_path, true));
    }

    #[test]
    fn a_template_name_keeps_its_extension() {
        for name in ["/docs/Letter.dotx", "/docs/Budget.XLTX", "/docs/Deck.potx"] {
            let chosen = PathBuf::from(name);
            assert_eq!(with_save_extension(chosen.clone(), "docx"), chosen, "{name}");
        }
    }

    #[test]
    fn a_name_without_extension_gains_the_template_asked_for() {
        let cases = [("dotx", "/docs/Letter.dotx"), ("xltx", "/docs/Letter.xltx"), ("potx", "/docs/Letter.potx")];
        for (ext, expected) in cases {
            let final_path = with_save_extension(PathBuf::from("/docs/Letter"), ext);
            assert_eq!(final_path, PathBuf::from(expected));
        }
    }

    #[test]
    fn the_three_templates_are_templates_and_the_macro_ones_are_not() {
        for name in ["a.dotx", "a.xltx", "a.potx", "A.DOTX"] {
            assert!(is_template(Path::new(name)), "{name}");
        }
        for name in ["a.docx", "a.dotm", "a.xltm", "a.potm", "a.ott", "a.pdf", "dotx"] {
            assert!(!is_template(Path::new(name)), "{name}");
        }
    }

    // Every template Save As writes can start a new document, and so can the
    // macro and OpenDocument ones, which x2t converts.
    #[test]
    fn a_new_document_starts_from_every_template_x2t_reads() {
        for ext in TEMPLATE_EXTENSIONS {
            assert!(TEMPLATE_SOURCE_EXTENSIONS.contains(&ext), "{ext}");
        }
        for ext in TEMPLATE_SOURCE_EXTENSIONS {
            let path = PathBuf::from(format!("/t/Model.{ext}"));
            assert!(is_template_source(&path), "{ext}");
            assert_ne!(crate::x2t_task::detect_format(&path), 0, "{ext}");
        }
        assert!(is_template_source(Path::new("/t/MODEL.XLTM")));
        for name in ["a.docx", "a.docm", "a.xlsm", "a.pptx", "a.odt", "a.pdf", "a.md", "dotx"] {
            assert!(!is_template_source(Path::new(name)), "{name}");
        }
    }

    // Ctrl+S never writes a template back: it goes through Save As.
    #[test]
    fn a_template_is_not_saved_in_place() {
        for name in ["a.dotx", "a.xltx", "a.potx"] {
            assert!(!saves_in_place(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn a_template_is_offered_next_to_the_open_document() {
        let current = Path::new("/home/u/Docs/Letter.docx");
        assert_eq!(
            save_start_path(Some(current), None, Some("dotx")),
            Some(PathBuf::from("/home/u/Docs/Letter.dotx"))
        );
    }

    #[test]
    fn the_question_names_the_file_and_not_its_folder() {
        let question = replace_question(Path::new("/home/u/docs/Budget.docx"));
        assert_eq!(
            question,
            "\"Budget.docx\" already exists. Do you want to replace it?"
        );
    }

    #[test]
    fn an_existing_file_asks_and_an_existing_folder_does_not() {
        let dir = std::env::temp_dir().join(format!("eo-replace-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Report.docx")).unwrap();
        std::fs::write(dir.join("Budget.docx"), b"kept").unwrap();

        let budget = dir.join("Budget");
        let budget_docx = with_save_extension(budget.clone(), "docx");
        assert!(asks_before_replacing(&budget, &budget_docx));

        let report = dir.join("Report");
        let report_docx = with_save_extension(report.clone(), "docx");
        assert!(!asks_before_replacing(&report, &report_docx));

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_open_document_starts_in_its_folder_with_the_format_asked_for() {
        let current = Path::new("/home/u/Docs/Budget.docx");
        assert_eq!(
            save_start_path(Some(current), None, Some("pdf")),
            Some(PathBuf::from("/home/u/Docs/Budget.pdf"))
        );
    }

    #[test]
    fn an_open_document_without_a_format_starts_on_its_own_name() {
        let current = Path::new("/home/u/Docs/Budget.docx");
        assert_eq!(
            save_start_path(Some(current), None, None),
            Some(PathBuf::from("/home/u/Docs/Budget.docx"))
        );
    }

    #[test]
    fn an_open_document_wins_over_a_recovery_suggestion() {
        let current = Path::new("/home/u/Docs/Budget.docx");
        let suggestion = Path::new("/old/report.docx");
        assert_eq!(
            save_start_path(Some(current), Some(suggestion), Some("pdf")),
            Some(PathBuf::from("/home/u/Docs/Budget.pdf"))
        );
    }

    #[test]
    fn after_a_recovery_the_suggestion_starts_in_the_format_asked_for() {
        let suggestion = Path::new("/old/report.docx");
        assert_eq!(
            save_start_path(None, Some(suggestion), Some("pdf")),
            Some(PathBuf::from("/old/report.pdf"))
        );
    }

    #[test]
    fn without_a_document_or_a_suggestion_there_is_no_start() {
        assert_eq!(save_start_path(None, None, Some("pdf")), None);
    }

    fn word_filters() -> Vec<DialogFilter> {
        let filter = |name: &str, ext: &str| DialogFilter { name: name.into(), extensions: vec![ext.into()] };
        vec![filter("Word", "docx"), filter("OpenDocument Text", "odt"), filter("PDF", "pdf")]
    }

    #[test]
    fn a_name_without_an_extension_gets_the_format_of_the_offered_file() {
        let filters = word_filters();
        let odt = Path::new("/home/u/Docs/Minutes.odt");
        assert_eq!(save_fallback_ext(None, Some(odt), &filters), "odt");
        assert_eq!(save_fallback_ext(Some("pdf"), Some(odt), &filters), "pdf");
        assert_eq!(save_fallback_ext(None, None, &filters), "docx");
        let rtf = Path::new("/home/u/Docs/Old.rtf");
        assert_eq!(save_fallback_ext(None, Some(rtf), &filters), "docx", "not offered by the dialog");
    }

    fn temp_dir_for(test: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("eo-{test}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[cfg(unix)]
    #[test]
    fn a_broken_link_on_the_extended_name_asks_before_replacing() {
        let dir = temp_dir_for("broken-link");
        let link = dir.join("Budget.pdf");
        std::os::unix::fs::symlink(dir.join("missing.pdf"), &link).unwrap();
        assert!(!link.exists());

        let chosen = dir.join("Budget");
        let final_path = with_save_extension(chosen.clone(), "pdf");
        assert_eq!(final_path, link);
        assert!(asks_before_replacing(&chosen, &final_path));

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_file_counts_as_existing() {
        let dir = temp_dir_for("file-link");
        std::fs::write(dir.join("target.pdf"), b"kept").unwrap();
        let link = dir.join("Budget.pdf");
        std::os::unix::fs::symlink(dir.join("target.pdf"), &link).unwrap();
        assert!(replace_target_exists(&link));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_counts_as_existing_and_a_folder_or_nothing_does_not() {
        let dir = temp_dir_for("exists");
        std::fs::write(dir.join("Budget.pdf"), b"kept").unwrap();
        std::fs::create_dir_all(dir.join("Report.pdf")).unwrap();

        assert!(replace_target_exists(&dir.join("Budget.pdf")));
        assert!(!replace_target_exists(&dir.join("Report.pdf")));
        assert!(!replace_target_exists(&dir.join("Missing.pdf")));

        std::fs::remove_dir_all(&dir).unwrap();
    }

    // One [[package]] entry of a Cargo.lock.
    fn lock_package<'a>(lock: &'a str, name: &str) -> Option<&'a str> {
        let wanted = format!("name = \"{name}\"");
        lock.split("[[package]]")
            .find(|entry| entry.lines().any(|line| line.trim() == wanted))
    }

    // rfd 0.16.0 as published reads the NULL the GTK file chooser returns
    // when it accepts with no file. A package from crates.io has a "source"
    // line in the lock; the copy in vendor/rfd has none.
    #[test]
    fn rfd_is_the_copy_in_vendor() {
        let lock = include_str!("../Cargo.lock");
        let rfd = lock_package(lock, "rfd").expect("rfd in Cargo.lock");
        assert!(!rfd.contains("source = "), "{rfd}");
    }
}
