use base64::{engine::general_purpose::STANDARD, Engine};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use crate::open_phases::OpenPhases;
use crate::path_grants::{GrantKind, GrantedFile};
use tauri::{Manager, State};

pub use crate::x2t_task::{blank_template_for, detect_format, is_empty_file};

pub struct AppState {
    pub current_file: Mutex<Option<PathBuf>>,
    // This instance's own folder: everything that belongs to the open
    // document (temp_layout.rs).
    pub temp_dir: PathBuf,
    // Shared by every instance: the logs and the leftovers of other instances.
    pub temp_root: PathBuf,
    // The other folders a root can be (temp_layout::RootChoice): only looked
    // into for what instances that ran there left.
    pub other_temp_roots: Vec<PathBuf>,
    // Shared by every instance: the font cache.
    pub font_root: PathBuf,
    // This instance's folder in the user's cache for a read copy the temp
    // root has no room for (converter::CopyPlaces). None without a cache.
    pub read_copies: Option<crate::temp_layout::ReadCopies>,
    // Whether that cache is built yet (fonts_state.rs).
    pub fonts: std::sync::Arc<crate::fonts_state::FontsState>,
    pub instance: crate::temp_layout::Instance,
    // Number of the document open in this instance: part of its images'
    // addresses (temp_layout.rs, "Document images").
    pub doc_seq: std::sync::atomic::AtomicU64,
    pub modified: Mutex<bool>,
    // Save IDs in flight: the page adds one as each begins and
    // takes one away as each ends (set_save_pending), and a reloaded Markdown
    // page starts from none once it has reported its modified flag
    // (markdown.rs, end_saves_before_reload). sdkjs reports the
    // document as saved when a save begins, so until the last one ends
    // `modified` can be false with nothing written (app_quit::has_unsaved_changes).
    pub saves_pending: Mutex<std::collections::HashSet<u64>>,
    // The writes of the open Markdown file under way, counted by the backend
    // (markdown.rs, RunningWrites).
    pub markdown_writes: crate::markdown::RunningWrites,
    // Held by a write of the Markdown file from its start to its end
    // (markdown.rs, store_markdown), so two never overlap.
    pub markdown_write: Mutex<()>,
    // The reloads of the Markdown page and the page of the last one
    // (markdown.rs, PageReloads).
    pub markdown_reloads: Mutex<crate::markdown::PageReloads>,
    // The path a 0-byte file was opened from (#33). It is not in the recent
    // list yet: the file still has no content, and an entry that opens to
    // nothing is worse than no entry. The first save that actually writes it
    // records it.
    pub pending_recent: Mutex<Option<PathBuf>>,
    // Crash recovery session of the open document, if any (recovery.rs).
    pub recovery: Mutex<Option<crate::recovery::RecoverySession>>,
    // Files the frontend has not opened yet: the launch argument and, on
    // macOS, the files the system hands over later (pending_open.rs).
    pub pending_open: crate::pending_open::PendingOpens,
    // The files the webview may name by token (path_grants.rs).
    pub grants: crate::path_grants::PathGrants,
    // Encoding, delimiter and line breaks detected when the open document came
    // from a CSV or TXT, so saving it back writes the file the way it was read.
    pub text_options: Mutex<Option<crate::text_import::TextOptions>>,
    // The PDF the last successful print wrote: the only file open_pdf_viewer
    // hands to the system viewer. Cleared when a print starts.
    pub last_print_pdf: Mutex<Option<PathBuf>>,
    // Image files pasted from the clipboard that grant_pasted_image found on
    // it: the only absolute paths copy-to-media reads.
    pub pasted_images: Mutex<Vec<PathBuf>>,
    // Where a recovered document was saved before the crash: offered by the
    // first Save As, never written to without asking.
    pub save_suggestion: Mutex<Option<PathBuf>>,
    // The extension a new document was created for (new_document_format.rs),
    // until it has a file: its first Save As offers that format.
    pub new_document_ext: Mutex<Option<&'static str>>,
    // The images of the open document the editor was served from media/: a
    // save checks they are still there (save_images.rs).
    pub shown_images: Mutex<crate::save_images::ShownImages>,
    // The title bar options this process was started with, for the processes
    // it starts (new_window.rs).
    pub title_bar_args: Vec<&'static str>,
}

// Every change of the open file goes through here, so the other windows can
// see it (temp_layout.rs, "The file each instance has open"). A failed write
// is only logged: it must never stop an open or a save.
pub(crate) fn set_current_file(state: &AppState, path: Option<PathBuf>) {
    let published = crate::temp_layout::publish_open_document(&state.instance.dir, path.as_deref());
    if let Err(e) = published {
        log_event(state, &format!("[OPEN-DOCUMENT] could not publish: {e}"));
    }
    *state.current_file.lock().unwrap() = path;
    *state.new_document_ext.lock().unwrap() = None;
}

// How the bridge names an image chosen in the insert dialog to copy-to-media.
pub const IMAGE_GRANT_PREFIX: &str = "eo-grant:";

pub(crate) fn log_event(_state: &AppState, msg: &str) {
    println!("{}", msg);
    crate::temp_layout::append_log(msg);
}

// The root of this instance first, then the others that pass the checks.
pub(crate) fn roots_to_look_into(state: &AppState) -> Vec<&Path> {
    let others = state
        .other_temp_roots
        .iter()
        .map(PathBuf::as_path)
        .filter(|root| crate::temp_layout::is_usable_root(root));
    std::iter::once(state.temp_root.as_path()).chain(others).collect()
}

// docmedia/ served `image` from media/ for document `seq`.
pub(crate) fn note_shown_image(state: &AppState, seq: u64, image: &Path) {
    let Some(name) = image.file_name().and_then(|name| name.to_str()) else {
        return;
    };
    state.shown_images.lock().unwrap().note(seq, name);
}

// Err when an image the editor showed and Editor.bin still uses is gone from
// media/: x2t would write the document without it and report nothing.
fn check_images_present(state: &AppState) -> Result<(), String> {
    let seq = state.doc_seq.load(std::sync::atomic::Ordering::SeqCst);
    let shown = state.shown_images.lock().unwrap().of(seq);
    crate::save_images::check_present(
        &state.temp_dir.join("Editor.bin"),
        &state.temp_dir.join("media"),
        &shown,
    )
}

pub(crate) fn open_document(state: &AppState) -> crate::temp_layout::OpenDocument<'_> {
    crate::temp_layout::OpenDocument {
        root: &state.temp_root,
        id: &state.instance.id,
        dir: &state.temp_dir,
        seq: state.doc_seq.load(std::sync::atomic::Ordering::SeqCst),
    }
}

// The instance is about to hold another document. Its images get a new
// address, the outgoing ones stay pasteable under theirs, and the rest of the
// outgoing document's files go as before. Err stops the open: media/ could not
// be emptied, and the next document must not land among the old images.
pub(crate) fn switch_document(state: &AppState) -> Result<(), String> {
    use std::sync::atomic::Ordering;
    let old = state.doc_seq.load(Ordering::SeqCst);
    match crate::temp_layout::begin_document(&state.temp_dir, old, old + 1) {
        Ok(outcome) => {
            if let crate::temp_layout::OutgoingImages::Dropped(reason) = outcome {
                log_event(
                    state,
                    &format!("[OPEN] previous document's images not kept: {}", reason),
                );
            }
            state.doc_seq.store(old + 1, Ordering::SeqCst);
        }
        Err(error) => {
            log_event(state, &format!("[OPEN] failed error={}", error));
            return Err(error);
        }
    }
    clear_document_temp(&state.temp_dir);
    *state.save_suggestion.lock().unwrap() = None;
    Ok(())
}

// media/ holds the images inserted from disk (copy-to-media in main.rs) and x2t
// resolves them from there on every export, so it must outlive a PDF export and
// only goes away when the open document changes. Clearing it before an export
// left x2t unable to load them, and the editor drew each one as a solid black
// rectangle (#31).
// insert_tmp/ and downloads/ hold what the previous document pulled in from a
// compare, a merge or a url. They belong to that document just like media/ does,
// and nothing else ever emptied them: the temp dir is fixed, so they grew across
// documents and across sessions, and a stale image stayed reachable through
// ascdesktop://abs/ while a different document was open.
// changes/ is in the list only to sweep what older versions left there: the
// editor's changes now live in the recovery session folder (recovery.rs), never
// in the temp dir.
// pdf_open/ and pdf_save/ hold the opened PDF and a save in progress, and
// belong to the open document as well.
pub(crate) fn clear_document_temp(temp_dir: &std::path::Path) {
    for dir in ["changes", "media", "insert_tmp", "downloads", "pdf_open", "pdf_save"] {
        let path = temp_dir.join(dir);
        if path.exists() {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
    clear_x2t_scratch(temp_dir);
}

// x2t unpacks the document it is converting into <ext>_unpacked/ inside the temp
// dir it is given, under a name that depends only on the extension, and leaves it
// there. The folder outlives each document, so that directory is still sitting
// there the next time a document of the same type is opened.
//
// That is what made opening a 0-byte file show the previous document (#33):
// x2t cannot unpack an empty file, but it finds the leftover docx_unpacked/,
// converts THAT, and exits 0 — so the conversion reports success and hands back
// an Editor.bin holding the previous document. Verified on the test machine with
// the same binary and the same params: a clean temp dir exits 80 and writes
// nothing, one holding the previous docx_unpacked/ exits 0 and writes the
// previous document byte for byte.
fn clear_x2t_scratch(temp_dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(temp_dir) else {
        return;
    };
    for entry in entries.flatten() {
        if !entry.path().is_dir() {
            continue;
        }
        if is_x2t_scratch_dir(&entry.file_name().to_string_lossy()) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

// The app's own directories in the temp dir (media, changes, fontdata,
// x2t-workdir, insert_tmp, downloads) must survive this: they are cleared, kept
// or rebuilt on their own terms. Only what x2t scatters goes.
fn is_x2t_scratch_dir(name: &str) -> bool {
    // docx_unpacked, xlsx_unpacked, pptx_unpacked...
    name.ends_with("_unpacked")
        // Randomly named scratch dirs x2t creates per run (asc9gz1zK and the
        // like). Nothing of ours starts with "asc".
        || name.starts_with("asc")
}

// Stages an image into media/, where x2t resolves it from on every export, and
// returns the name the document must reference.
//
// The name is not always the source's: media/ is shared by everything the
// document pulls in, and x2t already fills it with image1.png, image2.png...
// when opening a document, so two unrelated images landing on the same name is
// the common case, not the rare one. Copying over the existing file would break
// the document that referenced it first, and skipping the copy (what
// copy-to-media did until now) served the first image in place of the second.
// So: same content under that name means it is already staged and the name is
// reused, which keeps repeated calls for the same source idempotent; different
// content gets a _1, _2... suffix.
pub fn stage_into_media(media_dir: &std::path::Path, src: &std::path::Path) -> Option<String> {
    let file_name = src.file_name()?.to_string_lossy().to_string();
    let bytes = std::fs::read(src).ok()?;
    stage_bytes_into_media(media_dir, &file_name, &bytes)
}

// Same staging, for callers that already hold the bytes and have no file to
// read: a downloaded image only becomes a file once it has a name, and the name
// is what this decides.
pub fn stage_bytes_into_media(
    media_dir: &std::path::Path,
    file_name: &str,
    bytes: &[u8],
) -> Option<String> {
    let file_name = file_name.to_string();

    let (stem, ext) = match file_name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{}", e)),
        _ => (file_name.clone(), String::new()),
    };

    let mut candidate = file_name;
    let mut n = 0u32;
    loop {
        let dest = media_dir.join(&candidate);
        match std::fs::read(&dest) {
            // Free name: stage it here.
            Err(_) => {
                std::fs::write(&dest, bytes).ok()?;
                return Some(candidate);
            }
            // Already staged, byte for byte. Reusing the name is what makes a
            // second call for the same file return the same answer.
            Ok(existing) if existing == bytes => return Some(candidate),
            Ok(_) => {
                n += 1;
                candidate = format!("{}_{}{}", stem, n, ext);
            }
        }
    }
}

// Copies the images x2t extracted from an inserted document into the media/ the
// exporter reads, and reports each one as (name the inserted binary references,
// name it ended up under). The two differ whenever the host document already
// staged something else under that name, which is the normal case: x2t numbers
// media image1, image2... per document, so an inserted document arrives with the
// same names the host document already used.
//
// Copies rather than moves, on purpose. sdkjs does not always register the map
// this feeds it and then asks copy-to-media for the bare name instead, which is
// resolved against insert_tmp/media/ (main.rs): the original has to still be
// sitting there for that second request to find anything. Content keying is what
// makes it answer with the name assigned here instead of staging a duplicate.
pub fn stage_insert_media(
    insert_media_dir: &std::path::Path,
    doc_media_dir: &std::path::Path,
) -> Vec<(String, String)> {
    let mut staged = Vec::new();
    let Ok(entries) = std::fs::read_dir(insert_media_dir) else {
        return staged;
    };
    let _ = std::fs::create_dir_all(doc_media_dir);
    // Sorted, so image1, image2... keep their order and a rerun of the same
    // insert reproduces the same names.
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for img_path in paths {
        let name = img_path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        if let Some(final_name) = stage_into_media(doc_media_dir, &img_path) {
            staged.push((name, final_name));
        }
    }
    staged
}

// A PDF goes to the editor as it is on disk: the PDF editor reads the file
// itself, so there is no x2t conversion and no Editor.bin.
#[tauri::command]
pub async fn open_pdf(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    token: String,
    open_id: Option<String>,
) -> Result<String, String> {
    let mut phases = OpenPhases::begin(&state, open_id);
    let opened = open_granted_pdf(app, state.clone(), token, &mut phases);
    phases.finish(&state, &opened);
    opened
}

fn open_granted_pdf(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    token: String,
    phases: &mut OpenPhases,
) -> Result<String, String> {
    let input = pdf_to_open(&state.grants, &token)?;
    let claim = crate::new_window::claim_for_open(&state, &input)?;
    let path = input.to_string_lossy().to_string();
    let file_name = input
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("unknown")
        .to_string();
    let bytes = read_pdf(&input).map_err(|error| {
        log_event(
            &state,
            &format!("[OPEN] failed file={} error={}", file_name, error),
        );
        error
    })?;

    clear_pending_recent(&state.pending_recent);
    crate::recovery::end_session(&state, true);
    switch_document(&state)?;
    keep_opened_pdf(&state.temp_dir, &bytes)?;
    phases.mark(&state, "copy");

    log_event(
        &state,
        &format!(
            "[OPEN] success file={} pdf={} bytes",
            file_name,
            bytes.len()
        ),
    );

    set_current_file(&state, Some(input));
    drop(claim);
    crate::app_quit::mark_document_clean(&state);
    *state.text_options.lock().unwrap() = None;
    super::recent::record(&app, &path);

    let b64 = STANDARD.encode(&bytes);
    phases.mark(&state, "encode");
    Ok(b64)
}

// The PDF the webview chose to open, by the token the open dialog, the launch
// argument or the recent list gave it.
fn pdf_to_open(grants: &crate::path_grants::PathGrants, token: &str) -> Result<PathBuf, String> {
    grants.resolve(token, GrantKind::Open)
}

// The PDF editor's changes always describe the file as it was opened, so
// every save applies them to this copy, never to a file saved since.
pub(crate) fn opened_pdf(temp_dir: &Path) -> PathBuf {
    temp_dir.join("pdf_open").join("opened.pdf")
}

fn keep_opened_pdf(temp_dir: &Path, bytes: &[u8]) -> Result<(), String> {
    let copy = opened_pdf(temp_dir);
    if let Some(dir) = copy.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(&copy, bytes).map_err(|e| e.to_string())
}

// Reads a PDF after checking its path and size, and that it is one.
fn read_pdf(path: &Path) -> Result<Vec<u8>, String> {
    let metadata = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if !metadata.is_file() {
        return Err("not a file".to_string());
    }
    crate::protocol_limits::check_pdf_open(path, metadata.len())?;
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    // The size is checked again: the file may have grown since the stat.
    crate::protocol_limits::check_pdf_open(path, bytes.len() as u64)?;
    if !crate::protocol_limits::has_pdf_header(&bytes) {
        return Err("the file is not a PDF".to_string());
    }
    Ok(bytes)
}

#[tauri::command]
pub async fn open_file(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    token: String,
    open_id: Option<String>,
) -> Result<String, String> {
    let mut phases = OpenPhases::begin(&state, open_id);
    let opened = open_granted_file(app, state.clone(), token, &mut phases).await;
    phases.finish(&state, &opened);
    opened
}

async fn open_granted_file(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    token: String,
    phases: &mut OpenPhases,
) -> Result<String, String> {
    let path = state.grants.resolve(&token, GrantKind::Open)?;
    let claim = crate::new_window::claim_for_open(&state, &path)?;
    let path_text = path.to_string_lossy().to_string();
    let opened = open_file_inner(app, state, path_text, OpenKind::Edit, phases).await;
    // On success open_file_inner has published the file by now.
    drop(claim);
    opened
}

// What the window does with the file open_file_inner converts.
#[derive(Clone, Copy, Debug, PartialEq)]
enum OpenKind {
    // Edits it: the file becomes current_file and enters the recent list.
    Edit,
    // Starts a new document from it (the bundled blank, a template): the
    // window has no file, so the first save asks where, and the source is
    // never published as open nor recorded.
    NewFrom,
}

#[derive(Debug, PartialEq)]
enum RecentEntry {
    Record,
    // An empty file: recorded by the first save that gives it content (#33).
    AfterFirstSave,
    Skip,
}

// The file the window edits after the open, and what the recent list gets.
#[derive(Debug, PartialEq)]
struct OpenedState {
    current_file: Option<PathBuf>,
    recent: RecentEntry,
}

fn opened_state(kind: OpenKind, input: &Path, opened_blank: bool) -> OpenedState {
    if kind == OpenKind::NewFrom {
        return OpenedState { current_file: None, recent: RecentEntry::Skip };
    }
    let recent = if opened_blank { RecentEntry::AfterFirstSave } else { RecentEntry::Record };
    OpenedState { current_file: Some(input.to_path_buf()), recent }
}

// Every frontend open path funnels through open_file, so the recent list is fed
// here rather than in JS. A new document converts its source through the same
// code (OpenKind::NewFrom).
async fn open_file_inner(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    path: String,
    kind: OpenKind,
    phases: &mut OpenPhases,
) -> Result<String, String> {
    let input = PathBuf::from(&path);
    let output = state.temp_dir.join("Editor.bin");

    clear_pending_recent(&state.pending_recent);

    // The document on screen is being replaced, so its recovery folder goes
    // with it: by this point the frontend has confirmed there was nothing to
    // lose, or the user chose to discard. The new document opens its own
    // session from the bridge, once the editor has the bytes.
    crate::recovery::end_session(&state, true);

    // An empty file has nothing to convert, so a blank template of the matching
    // type is converted instead and current_file still points at the file the
    // user opened: the first save writes the document there, in the format its
    // extension asks for (#33). The check is a stat taken here, so a file that
    // stopped being empty between the double click and this call opens normally.
    let mut source = path.clone();
    let mut opened_blank = false;
    if is_empty_file(&input) {
        if let Some(template) = blank_template_for(&input) {
            let template_path = app
                .path()
                .resource_dir()
                .map_err(|e| e.to_string())?
                .join(template);
            source = template_path.to_string_lossy().to_string();
            opened_blank = true;
        }
    }

    switch_document(&state)?;

    // Editor.bin also outlives the process, and it is read back after the
    // conversion. Dropping it first means a conversion that reports success
    // without writing anything can no longer serve the previous document (#33):
    // there is nothing left to serve.
    let _ = std::fs::remove_file(&output);

    let format_from = detect_format(&PathBuf::from(&source));
    let format_to = 8192;
    let file_name = input
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("unknown");

    let text_kind = crate::text_import::TextKind::for_path(Path::new(&source));
    let text_options = match text_kind {
        Some(kind) => Some(
            crate::text_import::detect_file(Path::new(&source), kind).map_err(|e| {
                log_event(
                    &state,
                    &format!("[OPEN] failed file={} error=detect: {}", file_name, e),
                );
                e.to_string()
            })?,
        ),
        None => None,
    };

    log_event(
        &state,
        &format!(
            "[OPEN] start file={} format={}{}{}",
            file_name,
            format_from,
            if opened_blank { " empty=blank" } else { "" },
            text_options
                .map(|o| format!(
                    " encoding={} delimiter={:?} crlf={} trailing_breaks={}",
                    o.encoding, o.delimiter, o.crlf, o.trailing_breaks
                ))
                .unwrap_or_default()
        ),
    );
    phases.mark(&state, "start");

    // x2t reads a checked copy in the temp dir. current_file and the recent list
    // keep the original path, and saving keeps the original's options; only the
    // conversion sees the copy.
    let places = super::converter::CopyPlaces {
        work_dir: &state.temp_dir,
        spill: state.read_copies.as_ref().map(super::converter::Spill::in_instance_dir),
        volume: &super::converter::volume_of,
    };
    let input_copy = super::converter::prepare_editor_input_in(
        Path::new(&source),
        &places,
        text_kind,
        text_options,
    )
    .map_err(|error| {
        log_event(
            &state,
            &format!("[OPEN] failed file={} error={}", file_name, error),
        );
        error
    })?;
    phases.mark(&state, "copy");

    let converted = super::converter::convert_file(
        &app,
        &input_copy.path().to_string_lossy(),
        &output.to_string_lossy(),
        format_from,
        format_to,
        &state.temp_dir.to_string_lossy(),
        input_copy.options.or(text_options),
        None,
        crate::x2t_task::SheetsInPdf::Active,
    )
    .await;
    drop(input_copy);
    converted.map_err(|error| {
        log_event(
            &state,
            &format!("[OPEN] failed file={} error={}", file_name, error),
        );
        error
    })?;
    phases.mark(&state, "convert");

    let bin_size = std::fs::metadata(&output)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    // A successful exit code is not proof that there is a document to show.
    if bin_size == 0 {
        let error = format!("{} could not be opened: it has no content", file_name);
        log_event(
            &state,
            &format!("[OPEN] failed file={} error=empty Editor.bin", file_name),
        );
        return Err(error);
    }
    // Nor is it proof that x2t read a TXT or CSV as the text it is.
    if let Some(kind) = text_kind {
        super::converter::check_text_editor_bin(kind, &output).map_err(|error| {
            log_event(
                &state,
                &format!("[OPEN] failed file={} error={}", file_name, error),
            );
            // What is not the document must not be left for a save or a print.
            let _ = std::fs::remove_file(&output);
            error
        })?;
    }
    let media_count = std::fs::read_dir(state.temp_dir.join("media"))
        .map(|entries| entries.filter_map(Result::ok).count())
        .unwrap_or(0);
    log_event(
        &state,
        &format!(
            "[OPEN] success editor_bin={} bytes media_files={}",
            bin_size, media_count
        ),
    );

    let bin_data = std::fs::read(&output).map_err(|e| e.to_string())?;
    let b64 = STANDARD.encode(&bin_data);
    phases.mark(&state, "encode");

    let opened = opened_state(kind, &input, opened_blank);
    set_current_file(&state, opened.current_file);
    crate::app_quit::mark_document_clean(&state);
    // None for anything that is not CSV or TXT: the options of the previous
    // document must not leak into how this one is saved.
    *state.text_options.lock().unwrap() = text_options;

    match opened.recent {
        // Nothing is on disk yet, so the entry waits for the first real save.
        RecentEntry::AfterFirstSave => arm_pending_recent(&state.pending_recent, &input),
        RecentEntry::Record => super::recent::record(&app, &path),
        RecentEntry::Skip => {}
    }

    Ok(b64)
}

#[tauri::command]
pub async fn save_file(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    _data: String,
) -> Result<String, String> {
    let current = state.current_file.lock().unwrap().clone();
    let dest = in_place_destination(current)?;
    // x2t only reports a failed write as a generic exit code.
    crate::save_target::check_writable_destination(&dest)?;

    let format_to = detect_format(&dest);
    let active = crate::x2t_task::SheetsInPdf::Active;
    save_editor_bin(&app, &state, &dest, format_to, None, active).await?;

    // The 0-byte file this document was opened from now holds a real document,
    // so it earns its place in the recent list (#33).
    if let Some(recorded) = take_pending_recent(&state.pending_recent, &dest) {
        super::recent::record(&app, &recorded.to_string_lossy());
    }

    Ok("ok".to_string())
}

// Ctrl+S writes only over the open file, and only in a format it can write
// back. A document with no file, or a template, goes through Save As.
fn in_place_destination(current: Option<PathBuf>) -> Result<PathBuf, String> {
    let Some(dest) = current else {
        return Err("No file is currently open".to_string());
    };
    if !crate::file_dialogs::saves_in_place(&dest) {
        return Err(format!("{} can only be saved with Save As", dest.display()));
    }
    Ok(dest)
}

#[tauri::command]
pub async fn save_file_as(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    token: String,
    // The locale chosen in the spreadsheet editor, for a PDF export.
    lcid: Option<i64>,
    // "All sheets" in the spreadsheet editor's PDF export, and whether print
    // areas are ignored with it.
    all_sheets: Option<bool>,
    ignore_print_area: Option<bool>,
    // File > Export: a copy in any format, the window keeps its document.
    copy: Option<bool>,
) -> Result<String, String> {
    let lcid = crate::x2t_task::checked_lcid(lcid)?;
    let sheets = crate::x2t_task::SheetsInPdf::chosen(all_sheets, ignore_print_area);
    let dest = state.grants.resolve(&token, GrantKind::Save)?;
    let claim = crate::new_window::claim_for_save(&state, &dest)?;
    crate::save_target::check_writable_destination(&dest)?;
    let path = dest.to_string_lossy().to_string();
    let current = state.current_file.lock().unwrap().clone();
    let asked = SaveAsKind::asked(copy);
    let plan = save_as_plan(current.as_deref(), &dest, asked);
    save_editor_bin(&app, &state, &dest, plan.format_to, lcid, sheets).await?;

    // A copy leaves the document itself untouched (current_file keeps pointing
    // at the editable file), so it does not belong in the list either.
    if plan.copy {
        return Ok(SAVED_COPY.to_string());
    }
    // Same reason a copy does not end the pending 0-byte entry, while a real
    // Save As does: record below files the path actually written, which when
    // the entry is consumed is that same path (#33).
    end_pending_recent(&state.pending_recent, &dest);
    set_current_file(&state, Some(dest));
    super::recent::record(&app, &path);
    drop(claim);
    Ok("ok".to_string())
}

// What save_file_as answers when the open document stays where it was and as
// modified as it was. _EO_SAVED_COPY in src/bridge.js must match.
pub const SAVED_COPY: &str = "copy";

// What the page asked for: Save As, or Export, which writes a copy.
#[derive(Clone, Copy, Debug, PartialEq)]
enum SaveAsKind {
    SaveAs,
    Export,
}

impl SaveAsKind {
    fn asked(copy: Option<bool>) -> Self {
        if copy == Some(true) {
            return SaveAsKind::Export;
        }
        SaveAsKind::SaveAs
    }
}

// What a Save As to `dest` writes, and whether the window keeps its document.
// The format comes from the destination's name and nothing else, so x2t never
// writes a template under a document's name or a document under a template's.
#[derive(Debug, PartialEq)]
struct SaveAsPlan {
    format_to: i32,
    copy: bool,
}

// An Export is always a copy. A Save As is one only where the window could
// not go on editing what it wrote: a PDF, or a template.
fn save_as_plan(current: Option<&Path>, dest: &Path, asked: SaveAsKind) -> SaveAsPlan {
    let format_to = detect_format(dest);
    let copy = asked == SaveAsKind::Export || writes_a_copy(format_to, current, dest);
    SaveAsPlan { format_to, copy }
}

// A PDF export and a template are copies: the window keeps the document it had.
// A template written over the open template itself is that document's save.
fn writes_a_copy(format_to: i32, current: Option<&Path>, dest: &Path) -> bool {
    if format_to == 513 {
        return true;
    }
    if !crate::file_dialogs::is_template(dest) {
        return false;
    }
    !current.is_some_and(|open| same_path(open, dest))
}

// Converts Editor.bin to `format_to` (513 is the PDF export) and puts the
// result at `dest`. x2t writes into the instance folder, never the user's: the
// PDF export gives x2t no m_sTempDir, so x2t makes its asc… scratch folder
// next to the output file.
async fn save_editor_bin(
    app: &tauri::AppHandle,
    state: &AppState,
    dest: &Path,
    format_to: i32,
    pdf_lcid: Option<u32>,
    pdf_sheets: crate::x2t_task::SheetsInPdf,
) -> Result<(), String> {
    check_images_present(state)?;
    let input = state.temp_dir.join("Editor.bin");
    let temp_dir = state.temp_dir.to_string_lossy().to_string();
    let text_options = text_options_for_save(state, dest);
    let convert = |output: PathBuf| async move {
        super::converter::convert_file(
            app,
            &input.to_string_lossy(),
            &output.to_string_lossy(),
            8192,
            format_to,
            &temp_dir,
            text_options,
            pdf_lcid,
            pdf_sheets,
        )
        .await
    };
    let reshape = |staged: &Path| finish_text_save(state, staged, text_options);
    let staging_dir = save_staging_dir(&state.temp_dir);
    let space = crate::save_space::SaveSpace {
        needed: crate::save_space::needed_for_save(&state.temp_dir, format_to),
        volume: &super::converter::volume_of,
    };
    crate::save_target::convert_and_place(&staging_dir, dest, &space, convert, reshape).await
}

fn save_staging_dir(temp_dir: &Path) -> PathBuf {
    temp_dir.join("save_output")
}

// Saves the open PDF: x2t applies the PDF editor's changes (`data`, base64)
// onto the PDF as it was opened, and the result goes to `path`, or over the
// open file when there is none. The destination is only replaced once x2t has
// written a complete PDF.
#[tauri::command]
pub async fn save_pdf(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    data: String,
    token: Option<String>,
) -> Result<String, String> {
    let result = save_pdf_inner(&app, &state, &data, token).await;
    if let Err(error) = &result {
        log_event(&state, &format!("[SAVE] pdf failed: {}", error));
    }
    result
}

async fn save_pdf_inner(
    app: &tauri::AppHandle,
    state: &AppState,
    data: &str,
    token: Option<String>,
) -> Result<String, String> {
    let changes = decode_pdf_changes(data)?;
    let current = open_pdf_file(state)?;
    let dest = pdf_save_destination(&state.grants, token.as_deref(), &current)?;
    let claim = if dest != current {
        Some(crate::new_window::claim_for_save(state, &dest)?)
    } else {
        None
    };
    crate::protocol_limits::check_pdf_save_target(&dest)?;
    // Refused before x2t runs; write_beside_and_rename checks again.
    crate::save_target::check_writable_destination(&dest)?;

    let work = PdfSaveWork::new(&state.temp_dir);
    let opened = opened_pdf(&state.temp_dir);
    work.stage(&opened, &changes, Some(&state.temp_dir.join("media")))?;
    let applied = super::converter::apply_pdf_changes(
        app,
        &work.source(),
        &work.output(),
        &state.temp_dir,
    )
    .await;
    finish_pdf_save(&work, applied, &dest)?;

    log_event(
        state,
        &format!("[SAVE] pdf success changes={} bytes", changes.len()),
    );
    if dest != current {
        set_current_file(state, Some(dest.clone()));
        super::recent::record(app, &dest.to_string_lossy());
    }
    drop(claim);
    Ok("ok".to_string())
}

// Save writes over the open PDF; Save As writes exactly the file its token
// names, which the dialog confirmed. A name not ending in .pdf is refused, not
// renamed: the renamed file was never confirmed and may already exist.
fn pdf_save_destination(
    grants: &crate::path_grants::PathGrants,
    token: Option<&str>,
    current: &Path,
) -> Result<PathBuf, String> {
    let Some(token) = token else {
        return Ok(current.to_path_buf());
    };
    let chosen = grants.resolve(token, GrantKind::Save)?;
    if !crate::protocol_limits::has_pdf_extension(&chosen) {
        return Err("a PDF can only be saved to a name ending in .pdf".to_string());
    }
    Ok(chosen)
}

// Replaces `dest` only when x2t succeeded and wrote the changed PDF. The work
// folder goes either way.
fn finish_pdf_save(
    work: &PdfSaveWork,
    applied: Result<String, String>,
    dest: &Path,
) -> Result<(), String> {
    let finished = applied.and_then(|_| work.finish(dest));
    work.clear();
    finished
}

fn decode_pdf_changes(data: &str) -> Result<Vec<u8>, String> {
    use crate::protocol_limits::{check_base64_size, is_pdf_changes, PDF_CHANGES_MAX_BYTES};
    check_base64_size("PDF changes", data, PDF_CHANGES_MAX_BYTES)?;
    let changes = STANDARD.decode(data).map_err(|e| e.to_string())?;
    if !is_pdf_changes(&changes) {
        return Err("not PDF editor changes".to_string());
    }
    Ok(changes)
}

// Where the open PDF lives now: the file it was read from, or where it was
// last saved as.
fn open_pdf_file(state: &AppState) -> Result<PathBuf, String> {
    let current = state.current_file.lock().unwrap().clone();
    let Some(source) = current else {
        return Err("No file is currently open".to_string());
    };
    crate::protocol_limits::check_pdf_save_target(&source)?;
    Ok(source)
}

// The folder in the instance's temp dir where a PDF save is prepared: a copy
// of the opened PDF with the changes in changes/ beside it, as x2t expects,
// and the PDF x2t writes.
pub(crate) struct PdfSaveWork {
    dir: PathBuf,
}

impl PdfSaveWork {
    pub(crate) fn new(temp_dir: &Path) -> Self {
        PdfSaveWork {
            dir: temp_dir.join("pdf_save"),
        }
    }

    // A folder of its own for cutting the printed PDF down to a page range,
    // so that it never meets a save of the open PDF.
    #[cfg(target_os = "linux")]
    pub(crate) fn for_print_pages(temp_dir: &Path) -> Self {
        PdfSaveWork {
            dir: temp_dir.join("print_pages"),
        }
    }

    pub(crate) fn source(&self) -> PathBuf {
        self.dir.join("source.pdf")
    }

    pub(crate) fn output(&self) -> PathBuf {
        self.dir.join("output.pdf")
    }

    // Images the editor placed are looked up in media/ next to the source.
    // `media` is None for changes that place none.
    pub(crate) fn stage(
        &self,
        source: &Path,
        changes: &[u8],
        media: Option<&Path>,
    ) -> Result<(), String> {
        self.clear();
        let changes_dir = self.dir.join("changes");
        std::fs::create_dir_all(&changes_dir).map_err(|e| e.to_string())?;
        std::fs::copy(source, self.source()).map_err(|e| e.to_string())?;
        std::fs::write(changes_dir.join("changes0.bin"), changes).map_err(|e| e.to_string())?;
        match media {
            Some(media) => copy_media(media, &self.dir.join("media")),
            None => Ok(()),
        }
    }

    // Puts the PDF x2t wrote at `dest`. x2t writes the source back unchanged
    // when it cannot apply the changes, so that counts as a failure too.
    pub(crate) fn finish(&self, dest: &Path) -> Result<(), String> {
        let output = std::fs::read(self.output()).map_err(|e| e.to_string())?;
        if !crate::protocol_limits::has_pdf_header(&output) {
            return Err("x2t did not write a PDF".to_string());
        }
        let source = std::fs::read(self.source()).map_err(|e| e.to_string())?;
        if output == source {
            return Err("x2t did not apply the changes".to_string());
        }
        crate::save_target::write_beside_and_rename(&self.output(), dest)
    }

    pub(crate) fn clear(&self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn copy_media(from: &Path, to: &Path) -> Result<(), String> {
    let Ok(entries) = std::fs::read_dir(from) else {
        return Ok(());
    };
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    for entry in entries.flatten() {
        if !entry.path().is_file() {
            continue;
        }
        std::fs::copy(entry.path(), to.join(entry.file_name())).map_err(|e| e.to_string())?;
    }
    Ok(())
}

// Without this, x2t writes every CSV as UTF-8 with commas, so saving over a
// semicolon or windows-1252 file would rewrite it in another dialect. A Save As
// to CSV or TXT reuses the options too: it is the same data, and whatever reads
// the original most likely expects the copy in the same shape. A document that
// did not come from CSV or TXT keeps x2t's defaults.
fn text_options_for_save(state: &AppState, dest: &Path) -> Option<crate::text_import::TextOptions> {
    let kind = crate::text_import::TextKind::for_path(dest)?;
    state
        .text_options
        .lock()
        .unwrap()
        .map(|options| options.for_kind(kind))
}

// x2t does not write CSV and TXT back the way they were read (BOM, line
// endings, final breaks, and for TXT the encoding), so the saved file is put
// back into the original's shape, in the instance folder before it is placed.
// x2t's output is complete by now, so a failure here is only logged, except
// on a full disk: the file would be placed with x2t's encoding and line ends.
fn finish_text_save(
    state: &AppState,
    saved: &Path,
    text_options: Option<crate::text_import::TextOptions>,
) -> Result<(), String> {
    let (Some(options), Some(kind)) = (text_options, crate::text_import::TextKind::for_path(saved))
    else {
        return Ok(());
    };
    let reshaped = crate::text_import::finish_saved_text(saved, kind, options);
    let (message, result) = text_save_outcome(saved, reshaped);
    if let Some(message) = message {
        log_event(state, &message);
    }
    result
}

// What goes to the log after the saved text was put back into shape, and
// whether the save goes on.
pub(crate) fn text_save_outcome(
    saved: &Path,
    reshaped: std::io::Result<usize>,
) -> (Option<String>, Result<(), String>) {
    let error = match reshaped {
        Ok(0) => return (None, Ok(())),
        Ok(unmappable) => return (Some(unmappable_message(unmappable)), Ok(())),
        Err(error) => error,
    };
    let message = format!("[SAVE] could not restore the original text format: {}", error);
    if !crate::save_space::is_out_of_space(&error) {
        return (Some(message), Ok(()));
    }
    let refused = crate::save_space::no_space_error(saved, &error.to_string());
    (Some(message), Err(refused))
}

fn unmappable_message(unmappable: usize) -> String {
    format!(
        "[SAVE] {} characters windows-1252 cannot hold were written as '?'",
        unmappable
    )
}

#[tauri::command]
pub async fn write_editor_bin(
    state: State<'_, AppState>,
    data: String,
) -> Result<String, String> {
    crate::protocol_limits::check_base64_size(
        "Editor.bin",
        &data,
        crate::protocol_limits::EDITOR_BIN_MAX_BYTES,
    )?;
    let bin_data = STANDARD.decode(&data).map_err(|e| e.to_string())?;
    replace_editor_bin(&state.temp_dir, &bin_data)?;
    Ok("ok".to_string())
}

// Editor.bin is written beside itself and renamed, never rewritten in place.
// A save and a print can overlap, and x2t makes an empty document, without
// an error, of the part of an Editor.bin it reads while the rest is written.
pub(crate) fn replace_editor_bin(temp_dir: &Path, bytes: &[u8]) -> Result<(), String> {
    static WRITES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let write = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let staged = temp_dir.join(format!("Editor.bin.{}.new", write));
    let placed = std::fs::write(&staged, bytes)
        .and_then(|_| std::fs::rename(&staged, temp_dir.join("Editor.bin")));
    if placed.is_err() {
        let _ = std::fs::remove_file(&staged);
    }
    placed.map_err(|error| editor_bin_error(temp_dir, error))
}

// A full disk gives the save-no-space error, as every write of a save does.
fn editor_bin_error(temp_dir: &Path, error: std::io::Error) -> String {
    crate::save_target::work_file_error(&temp_dir.join("Editor.bin"), error)
}

// `pdf_changes` is set when a PDF is open: what prints is that PDF with the
// editor's changes applied. Otherwise the Editor.bin written before, with
// `lcid`, the locale chosen in the spreadsheet editor, when there is one, and
// with every sheet when its print panel said "All sheets" (`all_sheets`,
// and `ignore_print_area` with it).
#[tauri::command]
pub async fn print_document(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    pdf_changes: Option<String>,
    lcid: Option<i64>,
    all_sheets: Option<bool>,
    ignore_print_area: Option<bool>,
) -> Result<String, String> {
    let lcid = crate::x2t_task::checked_lcid(lcid)?;
    let sheets = crate::x2t_task::SheetsInPdf::chosen(all_sheets, ignore_print_area);
    // A failed print leaves nothing for the viewer to open.
    *state.last_print_pdf.lock().unwrap() = None;

    if let Some(data) = pdf_changes {
        return print_pdf(&app, &state, &data).await.map_err(|error| {
            log_event(&state, &format!("[PRINT] failed: {}", error));
            error
        });
    }

    let editor_bin = state.temp_dir.join("Editor.bin");
    if !editor_bin.exists() {
        log_event(&state, "[PRINT] failed: Editor.bin not found");
        return Err("Editor.bin not found".to_string());
    }

    let bin_size = std::fs::metadata(&editor_bin)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    log_event(
        &state,
        &format!("[PRINT] start editor_bin={} bytes", bin_size),
    );

    let pdf_path = state.temp_dir.join(PRINT_PDF_NAME);
    if pdf_path.exists() {
        let _ = std::fs::remove_file(&pdf_path);
    }
    super::converter::convert_file(
        &app,
        &editor_bin.to_string_lossy(),
        &pdf_path.to_string_lossy(),
        8192,
        513,
        &state.temp_dir.to_string_lossy(),
        None,
        lcid,
        sheets,
    )
    .await
    .map_err(|error| {
        log_event(&state, &format!("[PRINT] failed: {}", error));
        error
    })?;

    let pdf_size = std::fs::metadata(&pdf_path)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    if pdf_size == 0 {
        log_event(&state, "[PRINT] failed: generated PDF is empty");
        return Err("PDF file is empty".to_string());
    }

    log_event(
        &state,
        &format!("[PRINT] success pdf_size={} bytes", pdf_size),
    );
    *state.last_print_pdf.lock().unwrap() = Some(pdf_path.clone());
    Ok(pdf_path.to_string_lossy().to_string())
}

const PRINT_PDF_NAME: &str = "print_output.pdf";

async fn print_pdf(
    app: &tauri::AppHandle,
    state: &AppState,
    data: &str,
) -> Result<String, String> {
    let changes = decode_pdf_changes(data)?;
    let pdf_path = state.temp_dir.join(PRINT_PDF_NAME);
    let work = PdfSaveWork::new(&state.temp_dir);
    work.stage(&opened_pdf(&state.temp_dir), &changes, Some(&state.temp_dir.join("media")))?;
    let applied = super::converter::apply_pdf_changes(
        app,
        &work.source(),
        &work.output(),
        &state.temp_dir,
    )
    .await;
    finish_pdf_save(&work, applied, &pdf_path)?;

    log_event(state, "[PRINT] success pdf with changes applied");
    *state.last_print_pdf.lock().unwrap() = Some(pdf_path.clone());
    Ok(pdf_path.to_string_lossy().to_string())
}

// The only file the viewer and the printer commands hand on: the PDF the last
// print wrote, still a regular file (not a link) directly inside this
// instance's folder.
pub(crate) fn last_printed_pdf(
    last_print: Option<&Path>,
    temp_dir: &Path,
) -> Result<PathBuf, String> {
    let pdf = last_print.ok_or("No printed PDF to open")?;
    if pdf.file_name() != Some(std::ffi::OsStr::new(PRINT_PDF_NAME)) {
        return Err("Not the printed PDF".to_string());
    }
    let is_file = std::fs::symlink_metadata(pdf)
        .map(|meta| meta.file_type().is_file())
        .unwrap_or(false);
    if !is_file {
        return Err("The printed PDF is gone".to_string());
    }
    let dir = temp_dir.canonicalize().map_err(|e| e.to_string())?;
    let parent = pdf
        .canonicalize()
        .map_err(|e| e.to_string())?
        .parent()
        .map(Path::to_path_buf);
    if parent.as_deref() != Some(dir.as_path()) {
        return Err("The printed PDF is outside the instance folder".to_string());
    }
    // The path as print_document built it: the canonical form on Windows is a
    // \\?\ path, which not every program takes.
    Ok(pdf.to_path_buf())
}

#[tauri::command]
pub async fn open_pdf_viewer(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let last_print = state.last_print_pdf.lock().unwrap().clone();
    let path = last_printed_pdf(last_print.as_deref(), &state.temp_dir).map_err(|e| {
        log_event(&state, &format!("[PRINT] viewer refused: {}", e));
        e
    })?;
    let opened = open_in_viewer(&window, &path).await;
    match &opened {
        Ok(how) => log_event(&state, &format!("[PRINT] viewer: {}", how)),
        Err(e) => log_event(&state, &format!("[PRINT] viewer failed: {}", e)),
    }
    opened.map(|_| "ok".to_string())
}

// Asks the portal, which says whether the viewer opened. xdg-open does not,
// so it is only used where there is no portal to ask. Answers how it went.
#[cfg(target_os = "linux")]
async fn open_in_viewer(window: &tauri::WebviewWindow, pdf: &Path) -> Result<&'static str, String> {
    use crate::print_portal::{Dialog, Failure};

    let parent = PortalParent::of(window).await;
    let (portal_pdf, portal_parent) = (pdf.to_path_buf(), parent.name.clone());
    let opened =
        blocking(move || crate::print_portal::open_in_viewer(&portal_pdf, &portal_parent)).await;
    parent.release();
    match opened? {
        Ok(Dialog::Accepted(())) => Ok("opened by the portal"),
        Ok(Dialog::Cancelled) => Ok("the choice of a viewer was cancelled"),
        Err(Failure::Failed(reason)) => Err(reason),
        Err(Failure::Unavailable(_)) => start_viewer(pdf).map(|_| "started without a portal"),
    }
}

#[cfg(not(target_os = "linux"))]
async fn open_in_viewer(_window: &tauri::WebviewWindow, pdf: &Path) -> Result<&'static str, String> {
    start_viewer(pdf).map(|_| "started")
}

// Starts the default program for a PDF and does not wait for it.
fn start_viewer(pdf: &Path) -> Result<(), String> {
    // explorer opens the file with its default program and, unlike cmd, does
    // not read & ^ % in the path as its own syntax.
    #[cfg(target_os = "windows")]
    let result = std::process::Command::new("explorer.exe")
        .arg(pdf)
        .spawn();

    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open")
        .arg(pdf)
        .spawn();

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let result = std::process::Command::new("xdg-open")
        .arg(pdf)
        .spawn();

    result.map(|_| ()).map_err(|e| e.to_string())
}

// List queues for the panel and mark only the configured Windows default.
#[cfg(any(target_os = "windows", test))]
fn printer_list_json(names: &[String], default: Option<&str>) -> String {
    let mut entries = Vec::with_capacity(names.len());
    for name in names {
        entries.push(serde_json::json!({
            "Name": name,
            "IsDefault": default == Some(name.as_str()),
        }));
    }
    serde_json::Value::Array(entries).to_string()
}

#[tauri::command]
pub async fn list_printers() -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        let queues = discover_printers(true).await?;
        Ok(printer_list_json(&queues.names, queues.default.as_deref()))
    }
    #[cfg(not(target_os = "windows"))]
    Err("Listing printers is only available on Windows".to_string())
}

#[cfg(target_os = "windows")]
async fn discover_printers(panel: bool) -> Result<crate::print_windows::printers::Queues, String> {
    tauri::async_runtime::spawn_blocking(move || crate::print_windows::printers::discover(panel))
        .await
        .map_err(|e| e.to_string())?
}

// A printer is only printed to when Windows lists it under exactly that name.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn listed_printer(requested: &str, names: &[String]) -> Result<String, String> {
    names
        .iter()
        .find(|name| name.as_str() == requested)
        .cloned()
        .ok_or_else(|| "Not a listed printer".to_string())
}

// Prints the PDF the last print wrote on a printer Windows lists.
#[tauri::command]
pub async fn print_to_printer(
    state: State<'_, AppState>,
    printer: String,
    copies: Option<i32>,
    pages: Option<String>,
) -> Result<String, String> {
    let last_print = state.last_print_pdf.lock().unwrap().clone();
    let result = match last_printed_pdf(last_print.as_deref(), &state.temp_dir) {
        Ok(pdf) => send_to_printer(&printer, &pdf, copies, pages).await,
        Err(e) => Err(e),
    };
    match &result {
        Ok(()) => log_event(&state, "[PRINT] sent to printer"),
        Err(e) => log_event(&state, &format!("[PRINT] printer refused: {}", e)),
    }
    // As the plugin call this replaces did, the PDF goes once the printer has
    // it; a refused request leaves it in place.
    if let (Ok(()), Some(pdf)) = (&result, last_print) {
        let _ = std::fs::remove_file(pdf);
        *state.last_print_pdf.lock().unwrap() = None;
    }
    result.map(|()| "ok".to_string())
}

// The panel accepts single pages, closed ranges and either end left open.
// Build the command from checked numbers. Sumatra ignores unknown options
// and prints the entire document if it recognizes no page ranges.
#[cfg(any(target_os = "windows", test))]
fn direct_page_ranges(pages: &str, count: u32) -> Result<String, String> {
    if count == 0 || count > i32::MAX as u32 {
        return Err("Invalid print page count".to_string());
    }
    let checked_page = |value: &str| -> Result<u32, String> {
        let value = value.trim();
        if !value.bytes().all(|b| b.is_ascii_digit()) {
            return Err("Invalid page number".to_string());
        }
        let page = value.parse::<u32>().map_err(|_| "Invalid page number")?;
        if page == 0 || page > count {
            return Err("Page outside the print document".to_string());
        }
        Ok(page)
    };

    let mut ranges = Vec::new();
    for item in pages.split(',') {
        let Some((left, right)) = item.split_once('-') else {
            ranges.push(checked_page(item)?.to_string());
            continue;
        };
        let first = left.trim();
        let last = right.trim();
        if first.is_empty() && last.is_empty() {
            return Err("Empty print range".to_string());
        }
        let from = if first.is_empty() { 1 } else { checked_page(first)? };
        let to = if last.is_empty() { count } else { checked_page(last)? };
        ranges.push(format!("{}-{}", from.min(to), from.max(to)));
    }
    Ok(ranges.join(","))
}

#[cfg(any(target_os = "windows", test))]
fn direct_print_settings(copies: Option<i32>, selection: Option<(&str, u32)>) -> Result<String, String> {
    let mut settings = Vec::new();
    if let Some((pages, count)) = selection {
        // Only validation before starting the print program can promise
        // that nothing was sent to the printer.
        let ranges = direct_page_ranges(pages, count).map_err(|_| "invalid-print-page-range")?;
        settings.push(ranges);
    }
    // Sumatra silently ignores counts outside 1..=999.
    if let Some(n) = copies {
        if !(1..=999).contains(&n) {
            return Err("The number of copies must be between 1 and 999".to_string());
        }
        settings.push(format!("{n}x"));
    }
    if settings.is_empty() {
        return Ok("{}".to_string());
    }
    Ok(settings.join(","))
}

// Runs the SumatraPDF copy the printer plugin unpacks into the system temp
// folder at startup. No shell sits between the arguments and the program.
#[cfg(target_os = "windows")]
async fn send_to_printer(
    printer: &str,
    pdf: &Path,
    copies: Option<i32>,
    pages: Option<String>,
) -> Result<(), String> {
    let queues = discover_printers(false).await?;
    let printer = listed_printer(printer, &queues.names)?;

    let sumatra = std::env::temp_dir().join("sm.exe");
    let target = pdf.to_path_buf();
    let status = tauri::async_runtime::spawn_blocking(move || {
        let selection = match pages.as_deref() {
            Some(range) => {
                let count = crate::print_windows::page_count(&target).map_err(|e| e.to_string())?;
                Some((range, count))
            }
            None => None,
        };
        let settings = direct_print_settings(copies, selection)?;
        std::process::Command::new(&sumatra)
            .arg("-print-to")
            .arg(&printer)
            .args(["-print-settings", settings.as_str(), "-silent"])
            .arg(&target)
            .status()
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    if status.success() {
        Ok(())
    } else {
        Err(format!("the print program ended with {}", status))
    }
}

#[cfg(not(target_os = "windows"))]
async fn send_to_printer(
    _printer: &str,
    _pdf: &Path,
    _copies: Option<i32>,
    _pages: Option<String>,
) -> Result<(), String> {
    Err("Printing to a named printer is only available on Windows".to_string())
}

// Prints the PDF the last print wrote through the print dialog of the desktop.
// Answers "printed", "cancelled", or "unavailable" when there is no such
// dialog and the caller should open the PDF viewer instead.
#[tauri::command]
pub async fn print_with_system_dialog(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    requested: Option<bool>,
) -> Result<String, String> {
    // Without an explicit request Windows keeps its existing viewer fallback.
    #[cfg(target_os = "windows")]
    if requested != Some(true) {
        return Ok(PrintDialog::Unavailable.answer().to_string());
    }
    #[cfg(not(target_os = "windows"))]
    let _ = requested;
    let last_print = state.last_print_pdf.lock().unwrap().clone();
    let pdf = last_printed_pdf(last_print.as_deref(), &state.temp_dir).map_err(|e| {
        log_event(&state, &format!("[PRINT] dialog refused: {}", e));
        e
    })?;
    let title = print_title(state.current_file.lock().unwrap().as_deref());
    let shown = show_print_dialog(&app, &window, &pdf, title).await;
    log_event(&state, &format!("[PRINT] system dialog: {:?}", shown));
    // As in print_to_printer, the PDF goes once the printer has it.
    if shown == Ok(PrintDialog::Printed) {
        let _ = std::fs::remove_file(&pdf);
        *state.last_print_pdf.lock().unwrap() = None;
    }
    shown.map(|dialog| dialog.answer().to_string())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PrintDialog {
    Printed,
    Cancelled,
    Unavailable,
}

impl PrintDialog {
    fn answer(self) -> &'static str {
        match self {
            PrintDialog::Printed => "printed",
            PrintDialog::Cancelled => "cancelled",
            PrintDialog::Unavailable => "unavailable",
        }
    }
}

// The title of the print dialog: the name of the document, once it has one.
pub(crate) fn print_title(current_file: Option<&Path>) -> String {
    current_file
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Euro-Office Lite".to_string())
}

// Shows the print dialog of the desktop and prints what was picked in it.
#[cfg(target_os = "linux")]
async fn show_print_dialog(
    app: &tauri::AppHandle,
    window: &tauri::WebviewWindow,
    pdf: &Path,
    title: String,
) -> Result<PrintDialog, String> {
    use crate::print_portal::{Dialog, Failure};

    let parent = PortalParent::of(window).await;
    let (dialog_title, dialog_parent) = (title.clone(), parent.name.clone());
    let shown =
        blocking(move || crate::print_portal::show_print_dialog(&dialog_title, &dialog_parent)).await;
    let printed = match shown {
        Ok(Ok(Dialog::Accepted(choice))) => print_as_picked(app, pdf, title, &parent.name, choice).await,
        Ok(Ok(Dialog::Cancelled)) => Ok(PrintDialog::Cancelled),
        Ok(Err(Failure::Unavailable(_))) => Ok(PrintDialog::Unavailable),
        Ok(Err(Failure::Failed(reason))) => Err(reason),
        Err(reason) => Err(reason),
    };
    parent.release();
    printed
}

// Sends `pdf`, or only the pages picked in the dialog, to the printer picked
// there.
#[cfg(target_os = "linux")]
async fn print_as_picked(
    app: &tauri::AppHandle,
    pdf: &Path,
    title: String,
    parent: &str,
    choice: crate::print_portal::PrintChoice,
) -> Result<PrintDialog, String> {
    use crate::print_portal::Failure;

    let pages = match &choice.page_ranges {
        Some(ranges) => cut_to_pages(app, pdf, ranges).await?,
        None => None,
    };
    let to_print = pages.clone().unwrap_or_else(|| pdf.to_path_buf());
    let parent = parent.to_string();
    let sent = blocking(move || crate::print_portal::print(&to_print, &title, &parent, &choice)).await;
    // The portal has its own handle to the file by now.
    if let Some(pages) = pages {
        let _ = std::fs::remove_file(pages);
    }
    match sent? {
        Ok(()) => Ok(PrintDialog::Printed),
        Err(Failure::Unavailable(reason) | Failure::Failed(reason)) => Err(reason),
    }
}

#[cfg(target_os = "linux")]
const PRINT_PAGES_PDF_NAME: &str = "print_pages.pdf";

// A copy of `pdf` with only the pages of `ranges`, which x2t cuts out the way
// it deletes pages for the PDF editor. None when the ranges cover the whole
// document: `pdf` prints as it is.
#[cfg(target_os = "linux")]
async fn cut_to_pages(
    app: &tauri::AppHandle,
    pdf: &Path,
    ranges: &str,
) -> Result<Option<PathBuf>, String> {
    let state = app.state::<AppState>();
    let page_count = crate::pdf_pages::page_count(&std::fs::read(pdf).map_err(|e| e.to_string())?)?;
    let kept = crate::print_pages::pages_in_ranges(ranges, page_count);
    log_event(
        &state,
        &format!("[PRINT] page ranges {}: {} of {} pages", ranges, kept.len(), page_count),
    );
    if kept.is_empty() {
        return Err("the page ranges are outside the document".to_string());
    }
    if kept.len() == page_count {
        return Ok(None);
    }
    let work = PdfSaveWork::for_print_pages(&state.temp_dir);
    work.stage(pdf, &crate::print_pages::changes_keeping(&kept, page_count), None)?;
    let applied =
        super::converter::apply_pdf_changes(app, &work.source(), &work.output(), &state.temp_dir).await;
    let cut = state.temp_dir.join(PRINT_PAGES_PDF_NAME);
    finish_pdf_save(&work, applied, &cut)?;
    Ok(Some(cut))
}

// How long the name of the app window is waited for. A Wayland compositor
// that never answers leaves the dialog without a window to open over.
#[cfg(target_os = "linux")]
const PARENT_NAME_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

// The app window as the portal names it (portal_window.rs), for the time a
// dialog of the portal is open. Empty where the window has no such name: the
// dialog then opens on its own.
#[cfg(target_os = "linux")]
struct PortalParent {
    window: tauri::WebviewWindow,
    name: String,
}

#[cfg(target_os = "linux")]
impl PortalParent {
    // GTK is only used on the main thread; the name is waited for off it.
    async fn of(window: &tauri::WebviewWindow) -> PortalParent {
        let (sender, receiver) = std::sync::mpsc::channel();
        let main_window = window.clone();
        let asked = window.run_on_main_thread(move || {
            if let Ok(gtk_window) = main_window.gtk_window() {
                crate::portal_window::send_name(&gtk_window, sender);
            }
        });
        let name = match asked {
            Ok(()) => blocking(move || receiver.recv_timeout(PARENT_NAME_WAIT).unwrap_or_default())
                .await
                .unwrap_or_default(),
            Err(_) => String::new(),
        };
        PortalParent { window: window.clone(), name }
    }

    // A Wayland handle is given back to the compositor; an X11 id needs
    // nothing.
    fn release(self) {
        if !self.name.starts_with("wayland:") {
            return;
        }
        let main_window = self.window.clone();
        let _ = self.window.run_on_main_thread(move || {
            if let Ok(gtk_window) = main_window.gtk_window() {
                crate::portal_window::forget_name(&gtk_window);
            }
        });
    }
}

// Runs a call that blocks off the threads of the async runtime.
#[cfg(target_os = "linux")]
async fn blocking<T: Send + 'static>(call: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(call)
        .await
        .map_err(|e| e.to_string())
}

#[cfg(target_os = "windows")]
async fn show_print_dialog(
    _app: &tauri::AppHandle,
    window: &tauri::WebviewWindow,
    pdf: &Path,
    title: String,
) -> Result<PrintDialog, String> {
    let owner = window.hwnd().map_err(|e| e.to_string())?.0 as isize;
    let path = pdf.to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        match crate::print_windows::print(owner, &path, &title, crate::temp_layout::append_log) {
            Ok(true) => Ok(PrintDialog::Printed),
            Ok(false) => Ok(PrintDialog::Cancelled),
            Err(error) => Err(error.to_string()),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
async fn show_print_dialog(
    _app: &tauri::AppHandle,
    _window: &tauri::WebviewWindow,
    _pdf: &Path,
    _title: String,
) -> Result<PrintDialog, String> {
    Ok(PrintDialog::Unavailable)
}

// The open document, as a token that reopens it. None until it is saved.
#[tauri::command]
pub fn current_document(state: State<'_, AppState>) -> Option<GrantedFile> {
    let path = state.current_file.lock().unwrap().clone()?;
    Some(state.grants.grant(path, GrantKind::Open))
}

// The page is going back to the start screen while this process lives on, so
// the other windows must stop seeing the file as open here, and the title
// stops naming it.
#[tauri::command]
pub fn close_document(window: tauri::WebviewWindow, state: State<'_, AppState>) {
    set_current_file(&state, None);
    state.markdown_reloads.lock().unwrap().end();
    // Only the title: the document is closed whether or not it changes.
    let _ = crate::bridge::set_title(&window, crate::bridge::WINDOW_TITLE);
}

// Asked once by the frontend; "fonts-ready" carries the change after that.
#[tauri::command]
pub fn fonts_status(state: State<'_, AppState>) -> crate::fonts_state::FontsStatus {
    state.fonts.status()
}

// A waiting file as the page gets it. newDocument: start a new document from
// this template (create_from_template) instead of editing it.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingOpenFile {
    token: String,
    name: String,
    new_document: bool,
}

// Hands over the next waiting file once: a page reload must not open it again.
#[tauri::command]
pub fn take_pending_open_file(state: State<'_, AppState>) -> Option<PendingOpenFile> {
    let pending = state.pending_open.take()?;
    let granted = state.grants.grant(pending.path, GrantKind::Open);
    Some(PendingOpenFile {
        token: granted.token,
        name: granted.name,
        new_document: pending.new_document,
    })
}

// The extension of the format a document with no file was created for, so
// its first Save As offers it, after a recovery too (restore_new_document_ext).
// None once it has a file.
#[tauri::command]
pub fn unsaved_document_extension(state: State<'_, AppState>) -> Option<&'static str> {
    unsaved_extension(&state)
}

pub(crate) fn unsaved_extension(state: &AppState) -> Option<&'static str> {
    if state.current_file.lock().unwrap().is_some() {
        return None;
    }
    *state.new_document_ext.lock().unwrap()
}

// A recovered document with no file takes back the format it was created
// for, which its recovery folder kept. One with a file, or a folder that kept
// none, has none.
pub(crate) fn restore_new_document_ext(state: &AppState, ext: Option<&str>) {
    if state.current_file.lock().unwrap().is_some() {
        return;
    }
    let offered = ext.and_then(crate::new_document_format::offered_extension);
    *state.new_document_ext.lock().unwrap() = offered;
}

// The type of the blank document this window was started with
// (new_blank_in_new_window), once: a page reload goes to the start screen.
#[tauri::command]
pub fn take_pending_blank_document(state: State<'_, AppState>) -> Option<String> {
    state.pending_open.take_blank().map(String::from)
}

#[tauri::command]
pub async fn create_new(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    doc_type: String,
    language: Option<String>,
) -> Result<String, String> {
    let format = crate::new_document_format::load(&app);
    let template = format.blank_template(&doc_type)?;
    let ext = format.extension(&doc_type)?;

    let template_path = app
        .path()
        .resource_dir()
        .map_err(|e| e.to_string())?
        .join(template);

    let blank = crate::blank_language::prepare(
        &template_path,
        &state.temp_dir,
        ext,
        language.as_deref().unwrap_or_default(),
    )
    .map_err(|e| e.to_string())?;
    let source = blank.as_ref().map_or(template_path.as_path(), |copy| copy.path());
    let mut phases = OpenPhases::untracked();
    open_as_new_document(app, state, source, ext, &mut phases).await
}

// A new document that starts as a copy of a template of the user's. The
// template is only read: it is not claimed, so other windows can start
// documents from it too, and it never becomes the window's file.
#[tauri::command]
pub async fn create_from_template(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    token: String,
    open_id: Option<String>,
) -> Result<String, String> {
    let mut phases = OpenPhases::begin(&state, open_id);
    let opened = new_from_granted_template(app, state.clone(), token, &mut phases).await;
    phases.finish(&state, &opened);
    opened
}

async fn new_from_granted_template(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    token: String,
    phases: &mut OpenPhases,
) -> Result<String, String> {
    let template = template_source(&state.grants, &token)?;
    let doc_type = crate::new_document_format::doc_type_of(&template);
    let ext = crate::new_document_format::load(&app).extension(doc_type)?;
    open_as_new_document(app, state, &template, ext, phases).await
}

fn template_source(grants: &crate::path_grants::PathGrants, token: &str) -> Result<PathBuf, String> {
    let path = grants.resolve(token, GrantKind::Open)?;
    if !crate::file_dialogs::is_template_source(&path) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        return Err(format!("{name} is not a template"));
    }
    Ok(path)
}

// The window drops its file before the conversion and has none after it.
// `ext` is the format its first Save As offers (unsaved_document_extension).
async fn open_as_new_document(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    source: &Path,
    ext: &'static str,
    phases: &mut OpenPhases,
) -> Result<String, String> {
    set_current_file(&state, None);
    *state.save_suggestion.lock().unwrap() = None;
    crate::app_quit::mark_document_clean(&state);
    let source = source.to_string_lossy().to_string();
    let opened = open_file_inner(app, state.clone(), source, OpenKind::NewFrom, phases).await;
    // After the open, which ends by giving the window no file and so drops
    // any format noted before it.
    if opened.is_ok() {
        *state.new_document_ext.lock().unwrap() = Some(ext);
    }
    opened
}

#[tauri::command]
pub async fn convert_for_insert(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    token: String,
) -> Result<serde_json::Value, String> {
    let input = state.grants.resolve(&token, GrantKind::Insert)?;
    let insert = InsertDir::create(&state.temp_dir, state.read_copies.as_ref())
        .map_err(|e| e.to_string())?;
    let insert_dir = insert.dir.clone();

    let output = insert_dir.join("Editor.bin");

    let format_from = detect_format(&input);
    let format_to = 8192;

    // The same copies opening uses, so the inserted file is read as what it is.
    // x2t still gets no options here: it refuses a TXT or CSV without them, as
    // it has always done when inserting one.
    let text_kind = crate::text_import::TextKind::for_path(&input);
    let text_options = match text_kind {
        Some(kind) => {
            Some(crate::text_import::detect_file(&input, kind).map_err(|e| e.to_string())?)
        }
        None => None,
    };
    let places = insert.copy_places(&super::converter::volume_of);
    let input_copy =
        super::converter::prepare_editor_input_in(&input, &places, text_kind, text_options)?;

    let converted = super::converter::convert_file(
        &app,
        &input_copy.path().to_string_lossy(),
        &output.to_string_lossy(),
        format_from,
        format_to,
        &insert_dir.to_string_lossy(),
        None,
        None,
        crate::x2t_task::SheetsInPdf::Active,
    )
    .await;
    drop(input_copy);
    converted?;

    let bin_data = std::fs::read(&output).map_err(|e| e.to_string())?;
    let b64 = STANDARD.encode(&bin_data);

    // x2t drops the inserted document's images in media/ of the insert's folder,
    // but the exporter only ever looks in temp_dir/media/, so anything left there came out
    // of the PDF as a black rectangle: the same #31 mechanism through another
    // door. Staging them into media/ is what makes them exportable, and it has to
    // go through the collision-safe primitive rather than copy under the original
    // name, because collision is the normal case here and not an edge one: x2t
    // names these image1.png, image2.png... per document, which is exactly what it
    // already named the host document's own images.
    let mut images = serde_json::Map::new();
    for (name, staged) in stage_insert_media(&insert_dir.join("media"), &state.temp_dir.join("media"))
    {
        // Under the open document's address, or sdkjs would take it for an
        // image of another document.
        let doc = open_document(&state);
        let img_url = format!(
            "ascdesktop://docmedia/{}/media/{}",
            crate::temp_layout::doc_key(doc.id, doc.seq),
            staged
        );
        images.insert(name, serde_json::Value::String(img_url));
    }
    keep_insert_media(&insert_dir.join("media"), &state.temp_dir.join("insert_tmp").join("media"));

    Ok(serde_json::json!({
        "data": b64,
        "images": images
    }))
}

// Each insert converts in a folder of its own under insert_tmp/, so two inserts
// at the same time never share the copy, Editor.bin or x2t's scratch files.
// A copy the temp root has no room for goes in a folder of the same name in
// the instance's read copies folder. Both are removed when this is dropped.
struct InsertDir<'a> {
    dir: PathBuf,
    read_copies: Option<&'a crate::temp_layout::ReadCopies>,
    // Made only when the copy goes there (converter::choose_copy_dir).
    spill_dir: Option<PathBuf>,
}

impl<'a> InsertDir<'a> {
    fn create(
        temp_dir: &Path,
        read_copies: Option<&'a crate::temp_layout::ReadCopies>,
    ) -> std::io::Result<InsertDir<'a>> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let parent = temp_dir.join("insert_tmp");
        std::fs::create_dir_all(&parent)?;
        loop {
            let name = format!("convert-{}", NEXT.fetch_add(1, Ordering::Relaxed));
            let dir = parent.join(&name);
            match std::fs::create_dir(&dir) {
                Ok(()) => {
                    let spill_dir = read_copies.map(|copies| copies.dir().join(&name));
                    return Ok(InsertDir { dir, read_copies, spill_dir });
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
    }

    // Where this insert's copy may go: x2t works in the insert's own folder.
    fn copy_places<'b>(
        &'b self,
        volume: &'b (dyn Fn(&Path) -> Option<super::converter::Volume> + Sync),
    ) -> super::converter::CopyPlaces<'b> {
        let spill = self
            .read_copies
            .zip(self.spill_dir.as_deref())
            .map(|(read_copies, dir)| super::converter::Spill { read_copies, dir });
        super::converter::CopyPlaces { work_dir: &self.dir, spill, volume }
    }
}

impl Drop for InsertDir<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
        if let Some(spill_dir) = &self.spill_dir {
            let _ = std::fs::remove_dir_all(spill_dir);
        }
    }
}

// copy-to-media resolves a bare image name against insert_tmp/media/ (main.rs,
// copy_source), so the images of the last insert stay there once its own
// folder is gone, as they did when every insert used insert_tmp/ itself.
fn keep_insert_media(insert_media_dir: &Path, kept_dir: &Path) {
    let Ok(entries) = std::fs::read_dir(insert_media_dir) else {
        return;
    };
    let _ = std::fs::create_dir_all(kept_dir);
    for entry in entries.flatten() {
        let kept = kept_dir.join(entry.file_name());
        let _ = std::fs::remove_file(&kept);
        let _ = std::fs::rename(entry.path(), &kept);
    }
}

// A sync command runs on the main thread, so it never waits for the build:
// the editor only asks once the status has settled (bridge.js), and an early
// call gets this error and the bundled list (font-patches.js).
#[tauri::command]
pub fn get_system_fonts(state: State<'_, AppState>) -> Result<String, String> {
    let Some(path) = state.fonts.generated_list() else {
        return Err(format!("The font cache is not usable: {:?}", state.fonts.status()));
    };
    std::fs::read_to_string(path).map_err(|e| format!("Cannot read AllFonts.js: {}", e))
}

// The folder of the bundled fonts, with forward slashes: the page reads each
// of them from there through the abs/ route of the ascdesktop protocol.
#[tauri::command]
pub fn bundled_fonts_dir(app: tauri::AppHandle) -> String {
    let dir = crate::bundled_fonts_dir(&app);
    crate::protocol_limits::font_path_key(&dir.to_string_lossy())
}

// Case-insensitive on Windows only, even though the default macOS filesystem is
// case-insensitive too. Both paths compared here come from the same source (the
// path the document was opened from, and the destination the save writes), so
// they differ in case only if the user retyped one by hand in the Save As
// dialog. On Windows that is one drive-letter case away and worth covering; on
// macOS it would mean also honouring the per-volume setting, which is a real
// filesystem query for a case that costs a missing recent-list entry.
fn same_path(a: &Path, b: &Path) -> bool {
    #[cfg(target_os = "windows")]
    {
        a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
    }
    #[cfg(not(target_os = "windows"))]
    {
        a == b
    }
}

fn arm_pending_recent(pending: &Mutex<Option<PathBuf>>, path: &Path) {
    *pending.lock().unwrap() = Some(path.to_path_buf());
}

// Cleared on every open: the pending path belongs to the document that is on
// screen, and opening another one ends that document. Without this, saving the
// next document would file the abandoned 0-byte path in the recent list.
fn clear_pending_recent(pending: &Mutex<Option<PathBuf>>) {
    *pending.lock().unwrap() = None;
}

// Consumed only by a save that writes the pending path itself. A Save As to a
// different path is a different file, and the 0-byte one was never filled.
fn take_pending_recent(pending: &Mutex<Option<PathBuf>>, dest: &Path) -> Option<PathBuf> {
    let mut slot = pending.lock().unwrap();
    match slot.as_ref() {
        Some(path) if same_path(path, dest) => slot.take(),
        _ => None,
    }
}

// How a Save As ends the pending entry, either way: saving onto the 0-byte file
// itself materialises it and consumes the entry, saving anywhere else leaves it
// empty and drops it. Returns what was consumed so the caller can tell the two
// apart; save_file_as needs no more than that its record call, which files the
// path actually written, is the only one that runs.
fn end_pending_recent(pending: &Mutex<Option<PathBuf>>, dest: &Path) -> Option<PathBuf> {
    let consumed = take_pending_recent(pending, dest);
    if consumed.is_none() {
        clear_pending_recent(pending);
    }
    consumed
}

// An AppState for tests in any module: no document open, the instance folder
// under `root`.
#[cfg(test)]
pub(crate) fn test_state(root: &Path) -> AppState {
    let instance = crate::temp_layout::unlocked_instance(root, 1, std::process::id());
    test_state_for(root, instance)
}

// The same, with the instance the test gives: a second one under the same
// root, or one holding its lock.
#[cfg(test)]
pub(crate) fn test_state_for(root: &Path, instance: crate::temp_layout::Instance) -> AppState {
    AppState {
        current_file: Mutex::new(None),
        temp_dir: instance.dir.clone(),
        temp_root: root.to_path_buf(),
        other_temp_roots: Vec::new(),
        font_root: root.join("fonts"),
        read_copies: None,
        fonts: std::sync::Arc::new(crate::fonts_state::FontsState::pending()),
        instance,
        doc_seq: std::sync::atomic::AtomicU64::new(1),
        modified: Mutex::new(false),
        saves_pending: Default::default(),
        markdown_writes: crate::markdown::RunningWrites::default(),
        markdown_write: Mutex::new(()),
        markdown_reloads: Mutex::new(crate::markdown::PageReloads::default()),
        pending_recent: Mutex::new(None),
        recovery: Mutex::new(None),
        pending_open: crate::pending_open::PendingOpens::default(),
        grants: crate::path_grants::PathGrants::default(),
        text_options: Mutex::new(None),
        last_print_pdf: Mutex::new(None),
        pasted_images: Mutex::new(Vec::new()),
        save_suggestion: Mutex::new(None),
        new_document_ext: Mutex::new(None),
        shown_images: Mutex::new(crate::save_images::ShownImages::default()),
        title_bar_args: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    // A document started from a template has no file: Ctrl+S asks where
    // (in_place_destination refuses None), and the template never becomes the
    // file a save writes to, nor a recent entry. An empty one neither.
    #[test]
    fn a_new_document_from_a_template_has_no_file_and_no_recent_entry() {
        let template = Path::new("/d/Letter.dotx");
        for opened_blank in [false, true] {
            let opened = opened_state(OpenKind::NewFrom, template, opened_blank);
            assert_eq!(opened, OpenedState { current_file: None, recent: RecentEntry::Skip });
            assert!(in_place_destination(opened.current_file).is_err());
        }
    }

    #[test]
    fn an_edited_file_is_the_window_s_file_and_a_recent_entry() {
        let file = Path::new("/d/Letter.dotx");
        let opened = opened_state(OpenKind::Edit, file, false);
        assert_eq!(opened, OpenedState { current_file: Some(file.to_path_buf()), recent: RecentEntry::Record });
        let empty = opened_state(OpenKind::Edit, file, true);
        assert_eq!(empty.recent, RecentEntry::AfterFirstSave);
    }

    #[test]
    fn a_new_document_starts_from_any_template_and_from_nothing_else() {
        let grants = crate::path_grants::PathGrants::default();
        for name in ["/d/a.dotx", "/d/a.DOTM", "/d/a.ott", "/d/a.xltx", "/d/a.xltm", "/d/a.ots", "/d/a.potx", "/d/a.potm", "/d/a.otp"] {
            let file = grants.grant(PathBuf::from(name), GrantKind::Open);
            assert_eq!(template_source(&grants, &file.token), Ok(PathBuf::from(name)));
        }
        for name in ["/d/a.docx", "/d/a.xlsx", "/d/a.pdf", "/d/a.md"] {
            let file = grants.grant(PathBuf::from(name), GrantKind::Open);
            assert!(template_source(&grants, &file.token).is_err(), "{name}");
        }
        let saved = grants.grant(PathBuf::from("/d/a.dotx"), GrantKind::Save);
        assert!(template_source(&grants, &saved.token).is_err(), "a save grant");
    }

    // Open refuses a file another window has open; a new document from it does
    // not ask, so two windows can start documents from one template.
    #[test]
    fn a_template_open_in_another_window_still_starts_a_new_document() {
        let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("eo-from-template-{}-{}", std::process::id(), unique));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let template = root.join("Letter.dotx");
        std::fs::write(&template, b"x").unwrap();
        let own = test_state_for(&root, crate::temp_layout::begin_instance(&root, 1000, 1).unwrap());
        let other = crate::temp_layout::begin_instance(&root, 1000, 2).unwrap();
        crate::temp_layout::publish_open_document(&other.dir, Some(&template)).unwrap();

        assert!(crate::new_window::claim_for_open(&own, &template).is_err());
        let file = own.grants.grant(template.clone(), GrantKind::Open);
        assert_eq!(template_source(&own.grants, &file.token), Ok(template));

        drop((own, other));
        let _ = std::fs::remove_dir_all(&root);
    }

    fn plan_for(current: Option<&str>, dest: &str) -> SaveAsPlan {
        save_as_plan(current.map(Path::new), Path::new(dest), SaveAsKind::SaveAs)
    }

    fn copy_when_saved_to(current: Option<&str>, dest: &str) -> bool {
        plan_for(current, dest).copy
    }

    // The documents a Save As starts from: none yet, a document, the template
    // the window is editing (Ctrl+S on it goes through Save As).
    const OPEN_DOCUMENTS: [Option<&str>; 5] = [
        None,
        Some("/d/Letter.docx"),
        Some("/d/Letter.dotx"),
        Some("/d/Budget.xltx"),
        Some("/d/Deck.potx"),
    ];

    #[test]
    fn save_as_writes_the_format_its_destination_is_named_after() {
        let names = [("docx", 65), ("dotx", 76), ("xlsx", 257), ("xltx", 262), ("pptx", 129), ("potx", 135)];
        for (ext, format) in names {
            for current in OPEN_DOCUMENTS {
                let lower = format!("/d/Out.{ext}");
                let upper = format!("/d/Out.{}", ext.to_uppercase());
                assert_eq!(plan_for(current, &lower).format_to, format, "{lower} from {current:?}");
                assert_eq!(plan_for(current, &upper).format_to, format, "{upper} from {current:?}");
            }
        }
    }

    // A template name typed in a document's Save As writes a template, beside
    // the document; a document name typed in a template's Save As writes a
    // document, which the window then edits.
    #[test]
    fn the_typed_name_decides_between_template_and_document() {
        let families = [("docx", 65, "dotx", 76), ("xlsx", 257, "xltx", 262), ("pptx", 129, "potx", 135)];
        for (document_ext, document_format, template_ext, template_format) in families {
            let open = format!("/d/Open.{document_ext}");
            let typed = format!("/d/Model.{template_ext}");
            let dest = crate::file_dialogs::with_save_extension(PathBuf::from(&typed), document_ext);
            assert_eq!(dest, PathBuf::from(&typed));
            let plan = save_as_plan(Some(Path::new(&open)), &dest, SaveAsKind::SaveAs);
            assert_eq!(plan, SaveAsPlan { format_to: template_format, copy: true }, "{typed}");

            let typed = format!("/d/Model.{document_ext}");
            let dest = crate::file_dialogs::with_save_extension(PathBuf::from(&typed), template_ext);
            assert_eq!(dest, PathBuf::from(&typed));
            let plan = save_as_plan(Some(Path::new(&open)), &dest, SaveAsKind::SaveAs);
            assert_eq!(plan, SaveAsPlan { format_to: document_format, copy: false }, "{typed}");
        }
    }

    #[test]
    fn ctrl_s_never_writes_without_an_open_file_or_over_a_template() {
        assert!(in_place_destination(None).is_err());
        for name in ["/d/Letter.dotx", "/d/Budget.XLTX", "/d/Deck.potx", "/d/Macros.dotm", "/d/Odf.ott"] {
            assert!(in_place_destination(Some(PathBuf::from(name))).is_err(), "{name}");
        }
        let open = PathBuf::from("/d/Letter.docx");
        assert_eq!(in_place_destination(Some(open.clone())), Ok(open));
    }

    #[test]
    fn a_template_saved_from_a_document_is_a_copy() {
        for dest in ["/d/Letter.dotx", "/d/Budget.xltx", "/d/Deck.potx"] {
            assert!(copy_when_saved_to(Some("/d/Letter.docx"), dest), "{dest}");
            assert!(copy_when_saved_to(None, dest), "{dest} from an unsaved document");
        }
    }

    #[test]
    fn a_template_saved_from_another_template_is_a_copy() {
        assert!(copy_when_saved_to(Some("/d/Letter.dotx"), "/d/Letter 2.dotx"));
    }

    #[test]
    fn a_template_saved_over_the_open_template_is_a_save() {
        assert!(!copy_when_saved_to(Some("/d/Letter.dotx"), "/d/Letter.dotx"));
    }

    #[test]
    fn a_pdf_is_a_copy_and_a_document_is_a_save() {
        assert!(copy_when_saved_to(Some("/d/Letter.docx"), "/d/Letter.pdf"));
        assert!(!copy_when_saved_to(Some("/d/Letter.docx"), "/d/Copy.docx"));
        assert!(!copy_when_saved_to(Some("/d/Letter.dotx"), "/d/Letter.docx"));
        assert!(!copy_when_saved_to(None, "/d/Letter.odt"));
    }

    // A new document offers the format it was created for until it has a
    // file; a file, or the next open, ends that.
    #[test]
    fn a_new_document_offers_its_format_until_it_has_a_file() {
        let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("eo-new-ext-{}-{}", std::process::id(), unique));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let state = test_state(&root);
        assert_eq!(unsaved_extension(&state), None);

        *state.new_document_ext.lock().unwrap() = Some("odt");
        assert_eq!(unsaved_extension(&state), Some("odt"));

        set_current_file(&state, Some(root.join("Saved.odt")));
        assert_eq!(unsaved_extension(&state), None);
        set_current_file(&state, None);
        assert_eq!(unsaved_extension(&state), None, "a document opened next has no format of its own");

        drop(state);
        let _ = std::fs::remove_dir_all(&root);
    }

    fn export_to(current: Option<&str>, dest: &str) -> SaveAsPlan {
        save_as_plan(current.map(Path::new), Path::new(dest), SaveAsKind::Export)
    }

    // Export leaves the window on its document in any format, the document's
    // own included, and writes the format its destination is named after.
    #[test]
    fn an_export_is_a_copy_in_every_format() {
        let names = [("docx", 65), ("odt", 67), ("rtf", 68), ("txt", 69), ("xlsx", 257), ("ods", 259), ("csv", 260), ("pptx", 129), ("odp", 131), ("pdf", 513), ("dotx", 76)];
        for (ext, format) in names {
            for current in OPEN_DOCUMENTS {
                let dest = format!("/d/Out.{ext}");
                let plan = export_to(current, &dest);
                assert_eq!(plan, SaveAsPlan { format_to: format, copy: true }, "{dest} from {current:?}");
            }
        }
    }

    #[test]
    fn an_export_over_the_open_file_is_still_a_copy() {
        assert!(export_to(Some("/d/Letter.docx"), "/d/Letter.docx").copy);
        assert!(export_to(Some("/d/Letter.dotx"), "/d/Letter.dotx").copy);
    }

    // Only an explicit true is an Export: an older page that sends nothing,
    // or false, still gets a Save As.
    #[test]
    fn only_copy_true_asks_for_an_export() {
        assert_eq!(SaveAsKind::asked(Some(true)), SaveAsKind::Export);
        assert_eq!(SaveAsKind::asked(Some(false)), SaveAsKind::SaveAs);
        assert_eq!(SaveAsKind::asked(None), SaveAsKind::SaveAs);
    }

    #[test]
    fn save_file_as_takes_the_copy_flag_and_no_path() {
        let parameters = command_parameters("save_file_as");
        assert!(parameters.contains("copy: Option<bool>"), "{parameters}");
        assert!(!parameters.contains("path"), "{parameters}");
    }

    // A throwaway temp dir laid out like the app's: media/ with one inserted
    // image, plus the changes/ an older version left behind.
    fn temp_dir_with_changes_and_media() -> PathBuf {
        let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "eo-file-ops-test-{}-{}",
            std::process::id(),
            unique
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("changes")).unwrap();
        std::fs::create_dir_all(dir.join("media")).unwrap();
        std::fs::write(dir.join("changes/change_0.json"), b"[]").unwrap();
        std::fs::write(dir.join("media/image1.png"), b"not really a png").unwrap();
        dir
    }

    fn empty_test_dir(label: &str) -> PathBuf {
        let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "eo-file-ops-{}-{}-{}",
            label,
            std::process::id(),
            unique
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn read_pdf_returns_the_file_as_it_is() {
        let dir = empty_test_dir("pdf-ok");
        let path = dir.join("doc.pdf");
        std::fs::write(&path, b"%PDF-1.7\n%%EOF\n").unwrap();
        assert_eq!(read_pdf(&path).unwrap(), b"%PDF-1.7\n%%EOF\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_pdf_refuses_a_pdf_name_without_pdf_content() {
        let dir = empty_test_dir("pdf-fake");
        let path = dir.join("doc.pdf");
        std::fs::write(&path, b"PK\x03\x04 not a pdf").unwrap();
        assert!(read_pdf(&path).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_pdf_refuses_other_extensions_directories_and_missing_files() {
        let dir = empty_test_dir("pdf-paths");
        let docx = dir.join("doc.docx");
        std::fs::write(&docx, b"%PDF-1.7\n").unwrap();
        let folder = dir.join("folder.pdf");
        std::fs::create_dir_all(&folder).unwrap();
        assert!(read_pdf(&docx).is_err());
        assert!(read_pdf(&folder).is_err());
        assert!(read_pdf(&dir.join("missing.pdf")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    // Switching documents does invalidate the images, so the full reset still
    // has to take media/ with it. Nothing else may: x2t resolves the images
    // from media/ on every export, and an export that finds it emptied draws
    // each one as a solid black rectangle (#31).
    #[test]
    fn clear_document_temp_drops_media() {
        let dir = temp_dir_with_changes_and_media();

        clear_document_temp(&dir);

        assert!(!dir.join("changes").exists());
        assert!(
            !dir.join("media").exists(),
            "opening another document must not leave the previous document's images behind"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    // The #33 regression: x2t leaves docx_unpacked/ in the temp dir, and given a
    // 0-byte file it converts that leftover instead of failing, exits 0 and hands
    // back the previous document. Opening another document has to take it.
    #[test]
    fn clear_document_temp_drops_x2t_unpacked_dirs() {
        let dir = temp_dir_with_changes_and_media();
        for scratch in ["docx_unpacked", "xlsx_unpacked", "pptx_unpacked", "asc9gz1zK"] {
            std::fs::create_dir_all(dir.join(scratch)).unwrap();
            std::fs::write(dir.join(scratch).join("document.xml"), b"<w:document/>").unwrap();
        }

        clear_document_temp(&dir);

        for scratch in ["docx_unpacked", "xlsx_unpacked", "pptx_unpacked", "asc9gz1zK"] {
            assert!(
                !dir.join(scratch).exists(),
                "{} must not survive into the next document: x2t converts it and \
                 reports success when the file it was given is empty (#33)",
                scratch
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    // The scratch sweep runs over the whole temp dir, so it has to leave what the
    // app itself keeps there. fontdata/ and x2t-workdir/ in particular are
    // rebuilt per export, not per document.
    #[test]
    fn clear_document_temp_keeps_the_apps_own_directories() {
        let dir = temp_dir_with_changes_and_media();
        for kept in ["fontdata", "x2t-workdir"] {
            std::fs::create_dir_all(dir.join(kept)).unwrap();
            std::fs::write(dir.join(kept).join("AllFonts.js"), b"//").unwrap();
        }
        std::fs::write(dir.join("js-debug.log"), b"log").unwrap();

        clear_document_temp(&dir);

        for kept in ["fontdata", "x2t-workdir"] {
            assert!(
                dir.join(kept).join("AllFonts.js").exists(),
                "{} belongs to the app, not to the open document",
                kept
            );
        }
        assert!(dir.join("js-debug.log").exists(), "the log is not scratch");

        let _ = std::fs::remove_dir_all(&dir);
    }

    // Runs on a temp dir that a fresh profile has not created yet.
    #[test]
    fn clearing_is_a_noop_when_nothing_exists() {
        let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "eo-file-ops-test-empty-{}-{}",
            std::process::id(),
            unique
        ));
        std::fs::create_dir_all(&dir).unwrap();

        clear_document_temp(&dir);

        assert!(dir.exists(), "clearing must not remove the temp dir itself");

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn staging_dir() -> PathBuf {
        let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "eo-stage-test-{}-{}",
            std::process::id(),
            unique
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("media")).unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        dir
    }

    // Two different images that happen to share a file name. Skipping the copy
    // (what copy-to-media did) answered with the same name twice and the second
    // image was shown, and exported, as the first one.
    #[test]
    fn staging_a_colliding_name_keeps_both_images() {
        let dir = staging_dir();
        let media = dir.join("media");
        std::fs::create_dir_all(dir.join("src/a")).unwrap();
        std::fs::create_dir_all(dir.join("src/b")).unwrap();
        std::fs::write(dir.join("src/a/photo.png"), b"red image").unwrap();
        std::fs::write(dir.join("src/b/photo.png"), b"blue image").unwrap();

        let first = stage_into_media(&media, &dir.join("src/a/photo.png")).unwrap();
        let second = stage_into_media(&media, &dir.join("src/b/photo.png")).unwrap();

        assert_eq!(first, "photo.png");
        assert_ne!(
            second, first,
            "a different image must not be handed the name of one already staged"
        );
        assert_eq!(second, "photo_1.png");
        assert_eq!(std::fs::read(media.join(&first)).unwrap(), b"red image");
        assert_eq!(std::fs::read(media.join(&second)).unwrap(), b"blue image");

        let _ = std::fs::remove_dir_all(&dir);
    }

    // The skip that caused the bug above was there for a reason: sdkjs asks for
    // the same file more than once and must keep getting the same name back.
    #[test]
    fn staging_the_same_file_twice_returns_the_same_name() {
        let dir = staging_dir();
        let media = dir.join("media");
        let src = dir.join("src/photo.png");
        std::fs::write(&src, b"red image").unwrap();

        assert_eq!(stage_into_media(&media, &src).unwrap(), "photo.png");
        assert_eq!(stage_into_media(&media, &src).unwrap(), "photo.png");
        assert_eq!(
            std::fs::read_dir(&media).unwrap().count(),
            1,
            "an unchanged source must not pile up copies"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    // The realistic collision: x2t names a document's own media image1.png,
    // image2.png..., so anything inserted under those names lands on top.
    #[test]
    fn staging_walks_past_every_taken_name() {
        let dir = staging_dir();
        let media = dir.join("media");
        std::fs::write(media.join("image1.png"), b"host document image").unwrap();
        std::fs::write(media.join("image1_1.png"), b"another one").unwrap();
        let src = dir.join("src/image1.png");
        std::fs::write(&src, b"inserted image").unwrap();

        assert_eq!(stage_into_media(&media, &src).unwrap(), "image1_2.png");
        assert_eq!(
            std::fs::read(media.join("image1.png")).unwrap(),
            b"host document image",
            "the host document's own image must survive untouched"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn staging_handles_names_without_an_extension() {
        let dir = staging_dir();
        let media = dir.join("media");
        std::fs::write(media.join("clip"), b"first").unwrap();
        let src = dir.join("src/clip");
        std::fs::write(&src, b"second").unwrap();

        assert_eq!(stage_into_media(&media, &src).unwrap(), "clip_1");

        let _ = std::fs::remove_dir_all(&dir);
    }

    // An unreadable source must report failure, not a name pointing at nothing:
    // the caller answers 500 and the bridge falls back to the original url.
    // download-to-media used to write the downloaded bytes straight over
    // media/<name>, so a download named like an image already in there replaced
    // it, and the reply still carried the original name.
    #[test]
    fn staging_bytes_never_overwrites_a_staged_image() {
        let dir = staging_dir();
        let media = dir.join("media");
        std::fs::write(media.join("image1.png"), b"host document image").unwrap();

        let name = stage_bytes_into_media(&media, "image1.png", b"downloaded image").unwrap();

        assert_eq!(name, "image1_1.png");
        assert_eq!(
            std::fs::read(media.join("image1.png")).unwrap(),
            b"host document image"
        );
        assert_eq!(
            std::fs::read(media.join(&name)).unwrap(),
            b"downloaded image"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    // Both entry points have to agree, or a file staged from disk and the same
    // file downloaded would end up duplicated under two names.
    #[test]
    fn staging_bytes_and_staging_a_file_agree() {
        let dir = staging_dir();
        let media = dir.join("media");
        let src = dir.join("src/photo.png");
        std::fs::write(&src, b"same image").unwrap();

        let from_file = stage_into_media(&media, &src).unwrap();
        let from_bytes = stage_bytes_into_media(&media, "photo.png", b"same image").unwrap();

        assert_eq!(from_file, from_bytes);
        assert_eq!(std::fs::read_dir(&media).unwrap().count(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn staging_a_missing_source_fails() {
        let dir = staging_dir();
        assert!(stage_into_media(&dir.join("media"), &dir.join("src/gone.png")).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    // The residual of #31: images of a compared or merged document stayed in
    // insert_tmp/media/, which the exporter never reads, so they came out of the
    // PDF as black rectangles.
    #[test]
    fn insert_media_lands_where_the_exporter_reads_it() {
        let dir = staging_dir();
        let media = dir.join("media");
        let insert = dir.join("insert_tmp/media");
        std::fs::create_dir_all(&insert).unwrap();
        std::fs::write(insert.join("image1.png"), b"compared image").unwrap();

        let staged = stage_insert_media(&insert, &media);

        assert_eq!(staged, vec![("image1.png".into(), "image1.png".into())]);
        assert_eq!(
            std::fs::read(media.join("image1.png")).unwrap(),
            b"compared image",
            "x2t only resolves media/ when exporting, not insert_tmp/media/"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    // Copying under the original name would look fine against a blank host
    // document and quietly serve the wrong image against a real one: x2t numbers
    // both documents' images image1, image2...
    #[test]
    fn insert_media_does_not_take_over_the_host_document_names() {
        let dir = staging_dir();
        let media = dir.join("media");
        let insert = dir.join("insert_tmp/media");
        std::fs::create_dir_all(&insert).unwrap();
        std::fs::write(media.join("image1.png"), b"host image").unwrap();
        std::fs::write(insert.join("image1.png"), b"compared image").unwrap();
        std::fs::write(insert.join("image2.png"), b"second compared image").unwrap();

        let staged = stage_insert_media(&insert, &media);

        assert_eq!(
            staged,
            vec![
                ("image1.png".to_string(), "image1_1.png".to_string()),
                ("image2.png".to_string(), "image2.png".to_string()),
            ],
            "the map has to report the name each image ended up under"
        );
        assert_eq!(
            std::fs::read(media.join("image1.png")).unwrap(),
            b"host image",
            "the host document must keep its own image"
        );
        assert_eq!(
            std::fs::read(media.join("image1_1.png")).unwrap(),
            b"compared image"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    // sdkjs does not register the url map after a compare and asks for the bare
    // name instead, which lands back on staging through copy-to-media. Content
    // keying is what makes that second request answer with the name already
    // assigned rather than a fresh copy.
    #[test]
    fn asking_again_for_an_inserted_image_returns_the_staged_name() {
        let dir = staging_dir();
        let media = dir.join("media");
        let insert = dir.join("insert_tmp/media");
        std::fs::create_dir_all(&insert).unwrap();
        std::fs::write(media.join("image1.png"), b"host image").unwrap();
        std::fs::write(insert.join("image1.png"), b"compared image").unwrap();

        let staged = stage_insert_media(&insert, &media);
        let asked_again = stage_into_media(&media, &insert.join("image1.png")).unwrap();

        assert_eq!(asked_again, staged[0].1);
        assert_eq!(
            std::fs::read_dir(&media).unwrap().count(),
            2,
            "the second request must not add a third file"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_inserts_at_the_same_time_convert_in_different_folders() {
        let dir = staging_dir();

        let first = InsertDir::create(&dir, None).unwrap();
        let second = InsertDir::create(&dir, None).unwrap();

        assert_ne!(first.dir, second.dir);
        assert!(first.dir.is_dir() && second.dir.is_dir());
        assert_eq!(first.dir.parent(), Some(dir.join("insert_tmp").as_path()));
        let (first_dir, second_dir) = (first.dir.clone(), second.dir.clone());
        drop(first);
        drop(second);
        assert!(!first_dir.exists() && !second_dir.exists(), "each folder goes with its insert");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn two_inserts_at_the_same_time_keep_their_own_copies_in_the_cache() {
        use crate::converter::{prepare_editor_input_in, Volume};
        let dir = staging_dir();
        let read_copies = crate::temp_layout::ReadCopies::new(&dir.join("cache/read-copies"), "1-1");
        let documents: [(&str, &[u8]); 2] =
            [("first.rtf", b"{\\rtf1 first document}"), ("second.rtf", b"{\\rtf1 other document}")];
        for (name, bytes) in documents {
            std::fs::write(dir.join(name), bytes).unwrap();
        }
        // The temp root holds x2t's work and not the copy with it; the cache
        // is on another file system, with room.
        let work_free = documents[0].1.len() as u64;
        let volume = |folder: &Path| match folder.starts_with(read_copies.dir()) {
            true => Some(Volume { device: 2, free: 1_000_000 }),
            false => Some(Volume { device: 1, free: work_free }),
        };

        let first = InsertDir::create(&dir, Some(&read_copies)).unwrap();
        let second = InsertDir::create(&dir, Some(&read_copies)).unwrap();
        let first_copy =
            prepare_editor_input_in(&dir.join("first.rtf"), &first.copy_places(&volume), None, None).unwrap();
        let second_copy =
            prepare_editor_input_in(&dir.join("second.rtf"), &second.copy_places(&volume), None, None).unwrap();

        assert!(first_copy.path().starts_with(read_copies.dir()));
        assert!(second_copy.path().starts_with(read_copies.dir()));
        assert_eq!(std::fs::read(first_copy.path()).unwrap(), documents[0].1);
        assert_eq!(std::fs::read(second_copy.path()).unwrap(), documents[1].1);
        let (first_spill, second_spill) = (first.spill_dir.clone().unwrap(), second.spill_dir.clone().unwrap());
        drop(first_copy);
        drop(first);
        assert!(!first_spill.exists(), "each folder in the cache goes with its insert");
        assert_eq!(std::fs::read(second_copy.path()).unwrap(), documents[1].1);
        drop(second_copy);
        drop(second);
        assert!(!second_spill.exists());
        assert!(read_copies.dir().is_dir());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_images_of_an_insert_stay_where_a_bare_name_is_resolved() {
        let dir = staging_dir();
        let insert = InsertDir::create(&dir, None).unwrap();
        std::fs::create_dir_all(insert.dir.join("media")).unwrap();
        std::fs::write(insert.dir.join("media/image1.png"), b"inserted").unwrap();
        let kept = dir.join("insert_tmp/media");
        std::fs::create_dir_all(&kept).unwrap();
        std::fs::write(kept.join("image1.png"), b"earlier insert").unwrap();

        keep_insert_media(&insert.dir.join("media"), &kept);
        drop(insert);

        assert_eq!(std::fs::read(kept.join("image1.png")).unwrap(), b"inserted");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn insert_media_is_a_noop_without_images() {
        let dir = staging_dir();
        assert!(stage_insert_media(&dir.join("insert_tmp/media"), &dir.join("media")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    // insert_tmp/ and downloads/ belong to the open document just like media/,
    // and until now nothing ever emptied them.
    #[test]
    fn clear_document_temp_drops_inserted_and_downloaded_files() {
        let dir = temp_dir_with_changes_and_media();
        std::fs::create_dir_all(dir.join("insert_tmp/media")).unwrap();
        std::fs::create_dir_all(dir.join("downloads")).unwrap();
        std::fs::write(dir.join("insert_tmp/media/image1.png"), b"compared").unwrap();
        std::fs::write(dir.join("downloads/photo.png"), b"downloaded").unwrap();

        clear_document_temp(&dir);

        assert!(!dir.join("insert_tmp").exists());
        assert!(!dir.join("downloads").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    // Leak 1: the pending path must not outlive its document. Opening another
    // file ends the 0-byte one, and saving THAT document would otherwise file
    // the abandoned empty path in the recent list.
    #[test]
    fn opening_another_document_drops_the_pending_recent_entry() {
        let pending = Mutex::new(None);
        let empty = PathBuf::from("/home/user/nuevo.docx");

        arm_pending_recent(&pending, &empty);
        clear_pending_recent(&pending); // what every open does first

        let other = PathBuf::from("/home/user/informe.docx");
        assert_eq!(
            take_pending_recent(&pending, &other),
            None,
            "saving the next document must not record the abandoned empty path"
        );
        assert_eq!(
            take_pending_recent(&pending, &empty),
            None,
            "the entry is gone for its own path too: that document was closed"
        );
    }

    // Leak 2: Save As writes somewhere else, so the 0-byte file stays empty and
    // stops being this document's path. Its entry is dropped, not consumed, and
    // a later plain save must not resurrect it.
    #[test]
    fn save_as_elsewhere_drops_the_pending_recent_entry() {
        let pending = Mutex::new(None);
        let empty = PathBuf::from("/home/user/nuevo.docx");
        arm_pending_recent(&pending, &empty);

        let elsewhere = PathBuf::from("/home/user/copia.docx");
        assert_eq!(
            end_pending_recent(&pending, &elsewhere),
            None,
            "a different destination is a different file"
        );

        assert_eq!(
            take_pending_recent(&pending, &empty),
            None,
            "the empty file was never written, so it never enters the list"
        );
    }

    // The sub-case of leak 2: Save As can also pick the 0-byte file itself, and
    // then the file IS materialised. Its entry is consumed, not dropped, and the
    // record call that follows in save_file_as files that same path.
    #[test]
    fn save_as_onto_the_empty_file_consumes_the_pending_entry() {
        let pending = Mutex::new(None);
        let empty = PathBuf::from("/home/user/nuevo.docx");
        arm_pending_recent(&pending, &empty);

        assert_eq!(
            end_pending_recent(&pending, &empty),
            Some(empty.clone()),
            "saving onto the empty file writes it, so the entry is earned \
             rather than dropped with the rest of the Save As branch"
        );
        assert_eq!(
            end_pending_recent(&pending, &empty),
            None,
            "and it is spent: later saves must not record it again"
        );
    }

    // The path the whole fix exists for, and it fires exactly once.
    #[test]
    fn saving_the_empty_file_itself_records_it_once() {
        let pending = Mutex::new(None);
        let empty = PathBuf::from("/home/user/nuevo.odt");
        arm_pending_recent(&pending, &empty);

        assert_eq!(take_pending_recent(&pending, &empty), Some(empty.clone()));
        assert_eq!(
            take_pending_recent(&pending, &empty),
            None,
            "every later save would otherwise re-record the same file"
        );
    }

    fn print_dir() -> PathBuf {
        let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "eo-print-test-{}-{}",
            std::process::id(),
            unique
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    // What x2t does: it opens Editor.bin and reads it while the app goes on.
    #[cfg(unix)]
    #[test]
    fn a_conversion_keeps_the_whole_editor_bin_it_opened_when_the_next_one_is_written() {
        use std::io::Read;
        let dir = print_dir();
        let first = vec![b'a'; 1024 * 1024];
        replace_editor_bin(&dir, &first).unwrap();
        let mut conversion = std::fs::File::open(dir.join("Editor.bin")).unwrap();
        let mut read = vec![0; first.len() / 2];
        conversion.read_exact(&mut read).unwrap();

        replace_editor_bin(&dir, b"next").unwrap();

        conversion.read_to_end(&mut read).unwrap();
        assert!(read == first, "the conversion read {} of {} bytes", read.len(), first.len());
        assert_eq!(std::fs::read(dir.join("Editor.bin")).unwrap(), b"next");
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left, vec![std::ffi::OsString::from("Editor.bin")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_full_disk_while_writing_editor_bin_is_the_save_no_space_error() {
        let full = std::io::Error::from(std::io::ErrorKind::StorageFull);
        let error = editor_bin_error(Path::new("/tmp/instance"), full);
        assert!(error.starts_with(crate::save_target::SAVE_NO_SPACE_ERROR), "{}", error);
        let other = editor_bin_error(Path::new("/tmp/instance"), std::io::Error::from(std::io::ErrorKind::NotFound));
        assert!(!other.starts_with(crate::save_target::SAVE_NO_SPACE_ERROR), "{}", other);
    }

    #[test]
    fn the_print_dialog_is_titled_after_the_document() {
        assert_eq!(print_title(Some(Path::new("/home/ana/report.docx"))), "report.docx");
        assert_eq!(print_title(None), "Euro-Office Lite");
    }

    #[test]
    fn the_print_dialog_answers_in_words_the_bridge_reads() {
        assert_eq!(PrintDialog::Printed.answer(), "printed");
        assert_eq!(PrintDialog::Cancelled.answer(), "cancelled");
        assert_eq!(PrintDialog::Unavailable.answer(), "unavailable");
    }

    #[test]
    fn a_text_put_back_into_shape_goes_on_without_a_log_line() {
        let (message, result) = text_save_outcome(Path::new("/tmp/notes.txt"), Ok(0));

        assert_eq!((message, result), (None, Ok(())));
    }

    #[test]
    fn characters_the_encoding_cannot_hold_are_logged_and_the_save_goes_on() {
        let (message, result) = text_save_outcome(Path::new("/tmp/notes.txt"), Ok(3));

        assert!(message.unwrap().contains("3 characters"));
        assert_eq!(result, Ok(()));
    }

    // The staged file is still as x2t wrote it: UTF-8 with a BOM.
    #[test]
    fn a_text_not_put_back_into_shape_for_lack_of_space_fails_the_save() {
        let full = std::io::Error::from(std::io::ErrorKind::StorageFull);

        let (message, result) = text_save_outcome(Path::new("/tmp/notes.txt"), Err(full));

        assert!(message.unwrap().contains("could not restore the original text format"));
        let error = result.unwrap_err();
        assert!(error.starts_with("save-no-space: /tmp/notes.txt: "), "{}", error);
    }

    #[test]
    fn any_other_failure_to_put_a_text_back_into_shape_is_only_logged() {
        let missing = std::io::Error::from(std::io::ErrorKind::NotFound);

        let (message, result) = text_save_outcome(Path::new("/tmp/notes.txt"), Err(missing));

        assert!(message.unwrap().contains("could not restore the original text format"));
        assert_eq!(result, Ok(()));
    }

    #[test]
    fn printed_pdf_is_handed_on() {
        let dir = print_dir();
        let pdf = dir.join(PRINT_PDF_NAME);
        std::fs::write(&pdf, b"%PDF-1.7").unwrap();
        assert_eq!(last_printed_pdf(Some(&pdf), &dir).unwrap(), pdf);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn printed_pdf_refused_without_a_print() {
        let dir = print_dir();
        // A leftover from an earlier run is not this print's output.
        std::fs::write(dir.join(PRINT_PDF_NAME), b"%PDF-1.7").unwrap();
        assert!(last_printed_pdf(None, &dir).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn printed_pdf_refuses_any_other_file() {
        let dir = print_dir();
        let exe = dir.join("tool.exe");
        std::fs::write(&exe, b"MZ").unwrap();
        assert!(last_printed_pdf(Some(&exe), &dir).is_err());

        let other = print_dir();
        let outside = other.join(PRINT_PDF_NAME);
        std::fs::write(&outside, b"%PDF-1.7").unwrap();
        assert!(last_printed_pdf(Some(&outside), &dir).is_err());

        let sub = dir.join("downloads");
        std::fs::create_dir_all(&sub).unwrap();
        let nested = sub.join(PRINT_PDF_NAME);
        std::fs::write(&nested, b"%PDF-1.7").unwrap();
        assert!(last_printed_pdf(Some(&nested), &dir).is_err());

        let dotted = dir.join("downloads").join("..").join(PRINT_PDF_NAME);
        std::fs::write(dir.join(PRINT_PDF_NAME), b"%PDF-1.7").unwrap();
        assert!(
            last_printed_pdf(Some(&dotted), &dir).is_ok(),
            "the same file reached through .. is still the printed PDF"
        );

        // Gone since the print: nothing to open.
        let _ = std::fs::remove_file(dir.join(PRINT_PDF_NAME));
        assert!(last_printed_pdf(Some(&dir.join(PRINT_PDF_NAME)), &dir).is_err());

        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&other);
    }

    #[cfg(unix)]
    #[test]
    fn printed_pdf_refuses_a_link_in_its_place() {
        let dir = print_dir();
        let target = dir.join("tool.sh");
        std::fs::write(&target, b"#!/bin/sh").unwrap();
        let pdf = dir.join(PRINT_PDF_NAME);
        std::os::unix::fs::symlink(&target, &pdf).unwrap();
        assert!(last_printed_pdf(Some(&pdf), &dir).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn two_printers() -> Vec<String> {
        vec!["Microsoft Print to PDF".into(), "Office \"Laser\"".into()]
    }

    #[test]
    fn printer_list_marks_only_the_real_default() {
        let names = two_printers();
        assert_eq!(printer_list_json(&[], None), "[]");
        for default in [None, Some("Removed"), Some("microsoft print to pdf")] {
            let json = printer_list_json(&names[..1], default);
            let rows: serde_json::Value = serde_json::from_str(&json).unwrap();
            assert_eq!(rows, serde_json::json!([
                {"Name": "Microsoft Print to PDF", "IsDefault": false}
            ]));
        }
        let json = printer_list_json(&names, Some(&names[1]));
        let rows: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(rows, serde_json::json!([
            {"Name": "Microsoft Print to PDF", "IsDefault": false},
            {"Name": "Office \"Laser\"", "IsDefault": true}
        ]));
    }

    #[test]
    fn direct_print_settings_only_override_an_explicit_valid_count() {
        assert_eq!(direct_print_settings(None, None).unwrap(), "{}");
        assert_eq!(direct_print_settings(Some(1), None).unwrap(), "1x");
        assert_eq!(direct_print_settings(Some(2), None).unwrap(), "2x");
        assert_eq!(direct_print_settings(Some(999), None).unwrap(), "999x");
        for copies in [-1, 0, 1000, 32767, i32::MAX] {
            assert!(direct_print_settings(Some(copies), None).is_err());
        }
    }

    #[test]
    fn direct_print_uses_checked_pages_of_the_final_pdf() {
        assert_eq!(direct_print_settings(Some(1), Some(("2", 3))).unwrap(), "2,1x");
        assert_eq!(direct_print_settings(Some(2), Some(("2-4", 5))).unwrap(), "2-4,2x");
        assert_eq!(direct_print_settings(None, Some((" -2, 04 ,7-5,9- ", 10))).unwrap(), "1-2,4,5-7,9-10");
        assert!(direct_print_settings(None, Some(("1-", 0))).is_err());
        assert!(direct_print_settings(None, Some(("1-", u32::MAX))).is_err());
        for pages in [
            "", " ", "-", " - ", "all", "0", "4", "2,4", "2-4", "5-", "-0", "1--2", "1-2-3",
            "2,", ",2", "1,,2", "1,2x", "1,odd", "+1", "2.0", "2 3", "2\0", "4294967297",
        ] {
            let error = direct_print_settings(Some(2), Some((pages, 3))).unwrap_err();
            assert_eq!(error, "invalid-print-page-range", "{pages:?}");
        }
    }

    #[test]
    fn printing_takes_a_listed_printer() {
        let names = two_printers();
        assert_eq!(
            listed_printer("Microsoft Print to PDF", &names).unwrap(),
            "Microsoft Print to PDF"
        );
        assert_eq!(listed_printer("Office \"Laser\"", &names).unwrap(), "Office \"Laser\"");
    }

    #[test]
    fn printing_refuses_any_other_printer_name() {
        let names = two_printers();
        for requested in [
            "Missing printer",
            "",
            "default",
            "microsoft print to pdf",
            "Microsoft Print to PDF ",
            "Microsoft Print to PDF\"; calc; \"",
            "Microsoft Print to PDF; calc",
            "$(calc)",
            "Microsoft Print to PDF$(calc)",
            "x\" -silent \"C:\\Windows\\win.ini",
        ] {
            assert!(listed_printer(requested, &names).is_err(), "{:?}", requested);
        }
        assert!(listed_printer("Microsoft Print to PDF", &[]).is_err());
    }

    // An instance folder with an opened PDF and the file it was opened from.
    fn pdf_save_scratch() -> (PathBuf, PathBuf, PdfSaveWork) {
        let root = std::env::temp_dir().join(format!(
            "eol-pdf-save-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("instance/media")).unwrap();
        std::fs::write(root.join("instance/media/image1.png"), b"png").unwrap();
        let original = root.join("doc.pdf");
        std::fs::write(&original, b"%PDF-1.7 original").unwrap();
        let work = PdfSaveWork::new(&root.join("instance"));
        work.stage(&original, b"%PDF\x01changes", Some(&root.join("instance/media")))
            .unwrap();
        (root, original, work)
    }

    #[test]
    fn a_pdf_save_stages_the_source_changes_and_media_for_x2t() {
        let (root, _original, work) = pdf_save_scratch();
        assert_eq!(std::fs::read(work.source()).unwrap(), b"%PDF-1.7 original");
        let changes = work.source().with_file_name("changes").join("changes0.bin");
        assert_eq!(std::fs::read(changes).unwrap(), b"%PDF\x01changes");
        let image = work.source().with_file_name("media").join("image1.png");
        assert_eq!(std::fs::read(image).unwrap(), b"png");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_failed_x2t_leaves_the_original_untouched() {
        let (root, original, work) = pdf_save_scratch();
        std::fs::write(work.output(), b"%PDF-1.7 half written").unwrap();

        let result = finish_pdf_save(&work, Err("x2t exit 89".to_string()), &original);

        assert_eq!(result, Err("x2t exit 89".to_string()));
        assert_eq!(std::fs::read(&original).unwrap(), b"%PDF-1.7 original");
        assert!(!root.join("instance/pdf_save").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn x2t_writing_the_source_back_unchanged_is_a_failure() {
        let (root, original, work) = pdf_save_scratch();
        std::fs::copy(work.source(), work.output()).unwrap();
        std::fs::write(&original, b"%PDF-1.7 edited elsewhere").unwrap();

        let result = finish_pdf_save(&work, Ok("ok".to_string()), &original);

        assert!(result.is_err());
        assert_eq!(std::fs::read(&original).unwrap(), b"%PDF-1.7 edited elsewhere");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_output_that_is_not_a_pdf_leaves_the_original_untouched() {
        let (root, original, work) = pdf_save_scratch();
        std::fs::write(work.output(), b"garbage").unwrap();

        assert!(finish_pdf_save(&work, Ok("ok".to_string()), &original).is_err());
        assert_eq!(std::fs::read(&original).unwrap(), b"%PDF-1.7 original");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_successful_pdf_save_replaces_the_destination() {
        let (root, original, work) = pdf_save_scratch();
        std::fs::write(work.output(), b"%PDF-1.7 original + update").unwrap();

        finish_pdf_save(&work, Ok("ok".to_string()), &original).unwrap();

        assert_eq!(std::fs::read(&original).unwrap(), b"%PDF-1.7 original + update");
        assert!(!root.join("instance/pdf_save").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn pdf_changes_without_their_signature_are_refused() {
        assert!(decode_pdf_changes(&STANDARD.encode(b"%PDF\x01")).is_ok());
        assert!(decode_pdf_changes(&STANDARD.encode(b"PK\x03\x04")).is_err());
        assert!(decode_pdf_changes("not base64!").is_err());
    }

    #[test]
    fn the_opened_pdf_is_kept_until_the_document_changes() {
        let (root, _original, _work) = pdf_save_scratch();
        let instance = root.join("instance");

        keep_opened_pdf(&instance, b"%PDF-1.7 as opened").unwrap();
        assert_eq!(std::fs::read(opened_pdf(&instance)).unwrap(), b"%PDF-1.7 as opened");

        clear_document_temp(&instance);
        assert!(!opened_pdf(&instance).exists());
        assert!(!instance.join("pdf_save").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    fn expired_grant(grants: &crate::path_grants::PathGrants, kind: GrantKind) -> String {
        let long_ago = std::time::Instant::now()
            .checked_sub(crate::path_grants::GRANT_TTL * 2)
            .expect("the clock goes back far enough");
        grants
            .grant_at(PathBuf::from("/home/u/old.pdf"), kind, long_ago)
            .token
    }

    #[test]
    fn opening_a_pdf_takes_only_an_open_token() {
        let grants = crate::path_grants::PathGrants::default();
        let open = grants.grant(PathBuf::from("/home/u/a.pdf"), GrantKind::Open);
        assert_eq!(pdf_to_open(&grants, &open.token), Ok(PathBuf::from("/home/u/a.pdf")));

        assert!(pdf_to_open(&grants, "0123456789abcdef0123456789abcdef").is_err());
        assert!(pdf_to_open(&grants, "/home/u/a.pdf").is_err());
        assert!(pdf_to_open(&grants, &expired_grant(&grants, GrantKind::Open)).is_err());
        let save = grants.grant(PathBuf::from("/home/u/b.pdf"), GrantKind::Save);
        assert!(pdf_to_open(&grants, &save.token).is_err());
        let insert = grants.grant(PathBuf::from("/home/u/c.pdf"), GrantKind::Insert);
        assert!(pdf_to_open(&grants, &insert.token).is_err());
    }

    #[test]
    fn saving_a_pdf_as_takes_only_a_save_token() {
        let grants = crate::path_grants::PathGrants::default();
        let current = Path::new("/home/u/open.pdf");
        let save = grants.grant(PathBuf::from("/home/u/copy.pdf"), GrantKind::Save);
        assert_eq!(
            pdf_save_destination(&grants, Some(&save.token), current),
            Ok(PathBuf::from("/home/u/copy.pdf"))
        );
        assert_eq!(pdf_save_destination(&grants, None, current), Ok(current.to_path_buf()));

        let unknown = Some("0123456789abcdef0123456789abcdef");
        assert!(pdf_save_destination(&grants, unknown, current).is_err());
        assert!(pdf_save_destination(&grants, Some("/home/u/copy.pdf"), current).is_err());
        let expired = expired_grant(&grants, GrantKind::Save);
        assert!(pdf_save_destination(&grants, Some(&expired), current).is_err());
        let open = grants.grant(PathBuf::from("/home/u/other.pdf"), GrantKind::Open);
        assert!(pdf_save_destination(&grants, Some(&open.token), current).is_err());
    }

    #[test]
    fn a_pdf_saved_as_another_name_is_refused() {
        let grants = crate::path_grants::PathGrants::default();
        let current = Path::new("/home/u/open.pdf");
        let save = grants.grant(PathBuf::from("/home/u/copy.docx"), GrantKind::Save);
        assert!(pdf_save_destination(&grants, Some(&save.token), current).is_err());
        let upper = grants.grant(PathBuf::from("/home/u/COPY.PDF"), GrantKind::Save);
        assert_eq!(
            pdf_save_destination(&grants, Some(&upper.token), current),
            Ok(PathBuf::from("/home/u/COPY.PDF"))
        );
    }

    // The parameters of a command, from its signature in this file.
    fn command_parameters(name: &str) -> String {
        let source = include_str!("file_ops.rs");
        let start = source
            .find(&format!("pub async fn {}(", name))
            .or_else(|| source.find(&format!("pub fn {}(", name)))
            .unwrap_or_else(|| panic!("no command {}", name));
        let signature = &source[start..];
        let end = signature.find(") ->").expect("a signature ends with its return type");
        signature[..end].to_string()
    }

    #[test]
    fn no_pdf_command_takes_a_path() {
        for name in ["open_pdf", "save_pdf", "print_document", "open_pdf_viewer"] {
            let parameters = command_parameters(name);
            assert!(!parameters.contains("path"), "{}: {}", name, parameters);
        }
        assert!(command_parameters("open_pdf").contains("token: String"));
        assert!(command_parameters("save_pdf").contains("token: Option<String>"));
    }

    // What save_pdf does once x2t has applied the changes, from the token on:
    // the x2t step is stood in for by writing its output.
    fn save_pdf_without_x2t(
        grants: &crate::path_grants::PathGrants,
        token: &str,
        current: &Path,
        work: &PdfSaveWork,
    ) -> Result<PathBuf, String> {
        let dest = pdf_save_destination(grants, Some(token), current)?;
        crate::save_target::check_writable_destination(&dest)?;
        std::fs::write(work.output(), b"%PDF-1.7 original + update").unwrap();
        finish_pdf_save(work, Ok("ok".to_string()), &dest)?;
        Ok(dest)
    }

    #[test]
    fn a_pdf_save_token_writes_the_file_and_an_open_token_writes_nothing() {
        let (root, original, work) = pdf_save_scratch();
        let grants = crate::path_grants::PathGrants::default();
        let copy = root.join("copy.pdf");

        let save = grants.grant(copy.clone(), GrantKind::Save);
        let written = save_pdf_without_x2t(&grants, &save.token, &original, &work).unwrap();
        assert_eq!(written, copy);
        assert_eq!(std::fs::read(&copy).unwrap(), b"%PDF-1.7 original + update");

        let refused = root.join("refused.pdf");
        let work = PdfSaveWork::new(&root.join("instance"));
        work.stage(&original, b"%PDF\x01changes", Some(&root.join("instance/media")))
            .unwrap();
        let open = grants.grant(refused.clone(), GrantKind::Open);
        assert!(save_pdf_without_x2t(&grants, &open.token, &original, &work).is_err());
        assert!(!refused.exists());
        assert_eq!(std::fs::read(&original).unwrap(), b"%PDF-1.7 original");
        work.clear();
        let _ = std::fs::remove_dir_all(&root);
    }
}
