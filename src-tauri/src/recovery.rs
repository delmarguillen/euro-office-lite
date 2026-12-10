// Crash recovery: everything the app writes so that a process that dies without
// closing can be offered back to the user on the next start.
//
// Modelled on the upstream desktop shell (desktop-sdk,
// ChromiumBasedEditors/lib/src/cefview.cpp): one folder per session under
// <app_config_dir>/recover/, holding the Editor.bin the document was OPENED
// with, a single append-only changes0.json, a doc.info metadata file and a
// rec.lock the process keeps open while it lives. A folder whose lock is free
// is a folder whose process died: that is the crash detection, and it survives
// a kill -9 because the OS releases the lock on its own.
//
// The changes file is byte-compatible with the upstream's: every change is
// written as "<payload>", so the whole file is a JSON array once wrapped in
// brackets. deleteIndex is honoured as a truncation, which is what sdkjs means
// by it (common/collaborativeHistory.js truncates Changes to it), and what
// keeps undo and save from leaving ghost changes behind.

use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager, State};

use crate::file_ops::{log_event, AppState};
use crate::temp_layout::{is_locked, take_lock};

// Around 84 bytes per typed character, so half an hour of continuous typing is
// well under a megabyte: this is a stop against a runaway loop filling the
// user's disk, not a working limit.
pub const MAX_CHANGES_BYTES: u64 = 64 * 1024 * 1024;

// A candidate older than this is not offered: a crash the user forgot about is
// work they have already redone, and recovering it would be the surprise.
pub const MAX_AGE_MS: u64 = 14 * 24 * 60 * 60 * 1000;

const LOCK_FILE: &str = "rec.lock";
const INFO_FILE: &str = "doc.info";
const BIN_FILE: &str = "Editor.bin";

// ---------------------------------------------------------------------------
// On-disk shapes
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct DocInfo {
    // None for a document that has never been written to disk.
    #[serde(default)]
    pub path: Option<String>,
    // x2t format id of `path`, None alongside it.
    #[serde(default)]
    pub format: Option<i32>,
    pub name: String,
    pub doc_type: String,
    #[serde(default)]
    pub app_version: String,
    // Number of changes that were already inside the saved file at the last
    // successful save. When it equals the number of changes on disk there is
    // nothing to recover and the folder is dropped on sight.
    #[serde(default)]
    pub saved_count: usize,
    #[serde(default)]
    pub created_ms: u64,
    // The instance whose temp folder holds the document's images (the
    // <millis>-<pid> of temp_layout). None in folders written before that.
    #[serde(default)]
    pub instance: Option<String>,
    // The file the content of a document with no file of its own came from:
    // the blank of a new document, or the template of one. The bridge reads
    // an ODF spreadsheet's columns by it (_eoIsOdfSheet).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    // The extension the first Save As of a document with no file offers
    // (new_document_format.rs). Apart from `source`: a template's format is
    // not the one chosen for documents made from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save_ext: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    pub id: String,
    pub name: String,
    pub path: Option<String>,
    pub doc_type: String,
    pub changes: usize,
    pub modified_ms: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadedSession {
    pub id: String,
    pub data: String,
    pub changes: Vec<String>,
    pub name: String,
    pub path: Option<String>,
    pub doc_type: String,
    pub source: Option<String>,
}

// ---------------------------------------------------------------------------
// Live session
// ---------------------------------------------------------------------------

pub struct RecoverySession {
    pub dir: PathBuf,
    // Held open for the whole life of the session. Dropping it is what makes
    // the folder look recoverable to the next process, so it is only dropped
    // when the session ends. Never read: the leading underscore says so, as in
    // `_held` in converter.rs.
    pub _lock: std::fs::File,
    // Changes already in the file when this session adopted it: 0 on a normal
    // open, n after a recovery. sdkjs numbers deleteIndex from the start of ITS
    // session, so every index it sends is read relative to this.
    pub base: usize,
    // Byte offset where each change record starts. Truncating to keep k
    // changes is a set_len to entries[k].
    pub entries: Vec<u64>,
    pub saved_count: usize,
    // The size cap is reported once, not on every batch.
    pub capped: bool,
    // A Markdown page session (see "Markdown sessions" below): no Editor.bin
    // and no changes, only the text.
    pub markdown: bool,
}

pub fn changes_path(dir: &Path) -> PathBuf {
    dir.join("changes").join("changes0.json")
}

// ---------------------------------------------------------------------------
// Pure primitives (the part under test)
// ---------------------------------------------------------------------------

// A change is either plain base64 or the "<length>;<base64>" form sdkjs also
// produces (bridge.js builds fonts the same way). Anything outside that
// alphabet is a partially written tail, not a change.
pub fn is_valid_change(value: &str) -> bool {
    let payload = match value.split_once(';') {
        Some((prefix, rest)) if !prefix.is_empty() && prefix.bytes().all(|b| b.is_ascii_digit()) => {
            rest
        }
        _ => value,
    };
    !payload.is_empty()
        && payload
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'-' | b'_'))
}

fn find_last(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    (0..=haystack.len() - needle.len()).rev().find(|&i| &haystack[i..i + needle.len()] == needle)
}

// Reads a changes file that may have been cut anywhere: the process can die
// between the opening quote and the trailing comma of the record it is writing.
// A lost change is acceptable, a broken editor is not, so this never fails: it
// walks back to the last record that closes cleanly and drops the tail from the
// first element that is not a change.
pub fn parse_changes_tolerant(raw: &[u8]) -> Vec<String> {
    // Records are written as "<payload>", so a complete one always ends with a
    // quote followed by a comma.
    let mut end = match find_last(raw, b"\",") {
        Some(index) => index + 1,
        None => return Vec::new(),
    };

    for _ in 0..4 {
        let mut json = Vec::with_capacity(end + 2);
        json.push(b'[');
        json.extend_from_slice(&raw[..end]);
        json.push(b']');

        if let Ok(values) = serde_json::from_slice::<Vec<String>>(&json) {
            let keep = values
                .iter()
                .position(|value| !is_valid_change(value))
                .unwrap_or(values.len());
            let mut values = values;
            values.truncate(keep);
            return values;
        }

        // Drop the last element and try again: the quote that closes the
        // previous record is the next candidate end.
        end = match find_last(&raw[..end.saturating_sub(1)], b"\",") {
            Some(index) => index + 1,
            None => return Vec::new(),
        };
    }

    Vec::new()
}

// Writes the file from scratch and returns the offsets of every record. Used
// when a session adopts a recovered folder: rewriting canonically is what makes
// the in-memory offsets match the bytes on disk after a partial tail was
// dropped.
pub fn write_changes_file(path: &Path, changes: &[String]) -> std::io::Result<Vec<u64>> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = std::fs::File::create(path)?;
    let mut entries = Vec::with_capacity(changes.len());
    let mut offset = 0u64;
    for change in changes {
        entries.push(offset);
        let record = format!("\"{}\",", change);
        file.write_all(record.as_bytes())?;
        offset += record.len() as u64;
    }
    file.sync_all()?;
    Ok(entries)
}

// deleteIndex means "keep the first `base + delete_index` changes and throw the
// rest away". It counts from the start of the EDITOR's session, so a recovered
// session that starts with `base` changes already on disk has to add them back.
pub fn truncate_changes(
    path: &Path,
    entries: &mut Vec<u64>,
    base: usize,
    delete_index: i64,
) -> std::io::Result<bool> {
    // The index is clamped before the base is added, not after: an index below
    // zero is nonsense from the editor, and it must fall back to "keep nothing
    // of this session", never to "drop the changes that were recovered".
    let keep = base + delete_index.max(0) as usize;
    if keep >= entries.len() {
        return Ok(false);
    }
    let offset = entries[keep];
    let file = std::fs::OpenOptions::new().write(true).open(path)?;
    file.set_len(offset)?;
    file.sync_all()?;
    entries.truncate(keep);
    Ok(true)
}

// Appends a batch in the upstream's format. Returns false when the size cap
// stopped the write, so the caller can log it once.
pub fn append_changes(
    path: &Path,
    entries: &mut Vec<u64>,
    changes: &[String],
) -> std::io::Result<bool> {
    if changes.is_empty() {
        return Ok(true);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut offset = std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
    if offset >= MAX_CHANGES_BYTES {
        return Ok(false);
    }
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    for change in changes {
        entries.push(offset);
        let record = format!("\"{}\",", change);
        file.write_all(record.as_bytes())?;
        offset += record.len() as u64;
    }
    file.sync_all()?;
    Ok(true)
}

// The only ids that exist are the ones recovery_begin makes: <unix_millis>-<pid>.
// Anything else reaching a command came from somewhere other than our own
// listing, and it is a path fragment about to be joined onto the recovery root,
// so it is refused rather than sanitised. Path::starts_with would not catch it:
// it compares components, and `..` is a component like any other.
pub fn is_valid_session_id(id: &str) -> bool {
    match id.split_once('-') {
        Some((millis, pid)) => {
            !millis.is_empty()
                && !pid.is_empty()
                && millis.bytes().all(|b| b.is_ascii_digit())
                && pid.bytes().all(|b| b.is_ascii_digit())
        }
        None => false,
    }
}

// The first four bytes of Editor.bin name the editor that wrote it, which is
// also how the upstream shell reads the type. Fallback for an unreadable
// doc.info.
pub fn doc_type_from_magic(bin: &[u8]) -> Option<&'static str> {
    match bin.get(..4)? {
        b"DOCY" => Some("word"),
        b"XLSY" => Some("cell"),
        b"PPTY" => Some("slide"),
        _ => None,
    }
}

fn file_mtime_ms(path: &Path) -> u64 {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

// Walks the recovery root and decides, folder by folder, between "someone else
// is using this", "there is nothing here worth offering" (deleted on the spot,
// so the root does not grow forever) and "offer it".
//
// `is_locked` is a parameter rather than a call so the policy can be tested
// without taking real OS locks.
pub fn scan_candidates(
    root: &Path,
    now_ms: u64,
    is_locked: impl Fn(&Path) -> bool,
) -> Vec<Candidate> {
    let mut candidates = Vec::new();
    let Ok(entries) = std::fs::read_dir(root) else {
        return candidates;
    };

    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    dirs.sort();

    for dir in dirs {
        // A live process owns this folder: not ours to read, not ours to
        // delete. An orphan rec.lock with no process behind it opens fine, so
        // this is a statement about processes, not about the file existing.
        if is_locked(&dir.join(LOCK_FILE)) {
            continue;
        }

        if is_markdown_folder(&dir) {
            // The file already holds the copy's bytes: nothing to recover.
            // Only here is such a copy deleted without the page asking: the
            // folder is not locked, so no live process writes copies into it.
            if markdown_copy_is_in_its_file(&dir) {
                let _ = std::fs::remove_dir_all(&dir);
                continue;
            }
            match markdown_candidate(&dir) {
                Some(candidate) => candidates.push(candidate),
                // No text was ever written: nothing of the user's is here.
                None => {
                    let _ = std::fs::remove_dir_all(&dir);
                }
            }
            continue;
        }

        let changes_file = changes_path(&dir);
        let raw = std::fs::read(&changes_file).unwrap_or_default();
        let changes = parse_changes_tolerant(&raw);
        if changes.is_empty() {
            let _ = std::fs::remove_dir_all(&dir);
            continue;
        }

        let bin = std::fs::read(dir.join(BIN_FILE)).unwrap_or_default();
        let Some(magic_type) = doc_type_from_magic(&bin) else {
            // Under four bytes or an unknown magic: there is no document to
            // replay the changes onto.
            let _ = std::fs::remove_dir_all(&dir);
            continue;
        };

        let info = std::fs::read_to_string(dir.join(INFO_FILE))
            .ok()
            .and_then(|raw| serde_json::from_str::<DocInfo>(&raw).ok());

        // Everything the document was saved with is already inside the user's
        // file: the folder is a clean-close residue, not a crash.
        if let Some(info) = &info {
            if info.saved_count == changes.len() {
                let _ = std::fs::remove_dir_all(&dir);
                continue;
            }
        }

        let created_ms = info
            .as_ref()
            .map(|info| info.created_ms)
            .filter(|value| *value > 0)
            .unwrap_or_else(|| file_mtime_ms(&changes_file));
        if now_ms.saturating_sub(created_ms) > MAX_AGE_MS {
            let _ = std::fs::remove_dir_all(&dir);
            continue;
        }

        let id = dir
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        candidates.push(Candidate {
            name: info
                .as_ref()
                .map(|info| info.name.clone())
                .unwrap_or_else(|| id.clone()),
            path: info.as_ref().and_then(|info| info.path.clone()),
            doc_type: info
                .as_ref()
                .map(|info| info.doc_type.clone())
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| magic_type.to_string()),
            changes: changes.len(),
            modified_ms: file_mtime_ms(&changes_file),
            id,
        });
    }

    candidates
}

// The instances whose temp folders hold the images of a document that is
// still in a recovery folder, so the sweep of dead instances leaves them.
pub fn referenced_instances(root: &Path) -> std::collections::HashSet<String> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return std::collections::HashSet::new();
    };
    entries
        .flatten()
        .filter_map(|entry| read_doc_info(&entry.path()))
        .filter_map(|info| info.instance)
        .collect()
}

// ---------------------------------------------------------------------------
// Session plumbing
// ---------------------------------------------------------------------------

pub fn recover_root(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|e| e.to_string())?
        .join("recover");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

pub(crate) fn write_doc_info(dir: &Path, info: &DocInfo) -> Result<(), String> {
    let json = serde_json::to_string_pretty(info).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(INFO_FILE), json).map_err(|e| e.to_string())
}

pub(crate) fn read_doc_info(dir: &Path) -> Option<DocInfo> {
    std::fs::read_to_string(dir.join(INFO_FILE))
        .ok()
        .and_then(|raw| serde_json::from_str::<DocInfo>(&raw).ok())
}

// Ends whatever session is live. The lock is dropped before the folder goes:
// on Windows the file cannot be removed while this process still holds it open.
pub(crate) fn end_session(state: &AppState, discard: bool) -> Option<PathBuf> {
    end_live_session(&state.recovery, discard)
}

pub fn end_live_session(
    live: &std::sync::Mutex<Option<RecoverySession>>,
    discard: bool,
) -> Option<PathBuf> {
    let session = live.lock().unwrap().take()?;
    let dir = session.dir.clone();
    drop(session);
    if discard {
        let _ = std::fs::remove_dir_all(&dir);
    }
    Some(dir)
}

// Where the session's document lives, from the backend's own current file:
// the path, its x2t format and its file name. All None for a new document.
#[derive(Debug, PartialEq)]
pub struct SessionLocation {
    pub path: Option<String>,
    pub format: Option<i32>,
    pub name: Option<String>,
}

pub fn session_location(current: Option<&Path>) -> SessionLocation {
    let Some(current) = current else {
        return SessionLocation { path: None, format: None, name: None };
    };
    let format = crate::x2t_task::detect_format(current);
    SessionLocation {
        path: Some(current.to_string_lossy().to_string()),
        format: (format != 0).then_some(format),
        name: current.file_name().map(|name| name.to_string_lossy().to_string()),
    }
}

// A recovered document is not tied to the path it was saved under: the
// current file stays empty, so the first save asks where, and the old path
// is only offered as the suggestion.
pub fn recovered_paths(saved: Option<&str>) -> (Option<PathBuf>, Option<PathBuf>) {
    (None, saved.map(PathBuf::from))
}

// ---------------------------------------------------------------------------
// Markdown sessions
// ---------------------------------------------------------------------------
//
// The Markdown page (markdown.rs) has no Editor.bin and no changes. Its
// folder holds the bytes Save would write (BOM and line ends included),
// replaced whole while the document is modified, next to the same rec.lock
// and a doc.info whose doc_type is "markdown". The scan offers such a folder
// whenever it holds text that is not in its file, whatever its age: only the
// user discards it.

pub const MARKDOWN_DOC_TYPE: &str = "markdown";
const MARKDOWN_TEXT_FILE: &str = "document.md";
// The name a document with no file yet is offered under.
const MARKDOWN_NEW_NAME: &str = "Untitled.md";

pub fn markdown_text_path(dir: &Path) -> PathBuf {
    dir.join(MARKDOWN_TEXT_FILE)
}

// doc.info is written before the text, so a folder with text has it too;
// the text alone is enough to tell, should doc.info be unreadable.
pub fn is_markdown_folder(dir: &Path) -> bool {
    if markdown_text_path(dir).exists() {
        return true;
    }
    read_doc_info(dir).is_some_and(|info| info.doc_type == MARKDOWN_DOC_TYPE)
}

fn markdown_candidate(dir: &Path) -> Option<Candidate> {
    let text = markdown_text_path(dir);
    if !text.is_file() {
        return None;
    }
    let id = dir.file_name()?.to_string_lossy().to_string();
    let info = read_doc_info(dir);
    Some(Candidate {
        name: info
            .as_ref()
            .map(|info| info.name.clone())
            .unwrap_or_else(|| id.clone()),
        path: info.and_then(|info| info.path),
        doc_type: MARKDOWN_DOC_TYPE.to_string(),
        changes: 0,
        modified_ms: file_mtime_ms(&text),
        id,
    })
}

// Whether both files can be read and hold the same bytes.
fn same_bytes(one: &Path, other: &Path) -> bool {
    let (Ok(one_meta), Ok(other_meta)) = (std::fs::metadata(one), std::fs::metadata(other)) else {
        return false;
    };
    if one_meta.len() != other_meta.len() {
        return false;
    }
    let (Ok(one_bytes), Ok(other_bytes)) = (std::fs::read(one), std::fs::read(other)) else {
        return false;
    };
    one_bytes == other_bytes
}

// Whether `file` can be read and holds exactly `bytes`.
pub fn file_holds(file: &Path, bytes: &[u8]) -> bool {
    let Ok(meta) = std::fs::metadata(file) else {
        return false;
    };
    if meta.len() != bytes.len() as u64 {
        return false;
    }
    std::fs::read(file).is_ok_and(|held| held == bytes)
}

// Whether the folder's copy holds the bytes of the file doc.info names: a
// save wrote the file and the process ended before the copy was dropped. A
// document with no file never matches.
fn markdown_copy_is_in_its_file(dir: &Path) -> bool {
    let Some(path) = read_doc_info(dir).and_then(|info| info.path) else {
        return false;
    };
    same_bytes(&markdown_text_path(dir), Path::new(&path))
}

// The name doc.info gives the document.
pub fn recovered_name(dir: &Path) -> Option<String> {
    read_doc_info(dir).map(|info| info.name)
}

// A new folder under `root` for the Markdown document at `current` (None
// for a document not saved yet), locked for as long as the session lives.
pub fn begin_markdown_session(
    root: &Path,
    current: Option<&Path>,
    app_version: &str,
    instance: &str,
) -> Result<RecoverySession, String> {
    let id = format!("{}-{}", now_ms(), std::process::id());
    let dir = root.join(&id);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let lock = take_lock(&dir.join(LOCK_FILE)).map_err(|e| e.to_string())?;
    let name = current
        .and_then(|path| path.file_name())
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| MARKDOWN_NEW_NAME.to_string());
    write_doc_info(
        &dir,
        &DocInfo {
            path: current.map(|path| path.to_string_lossy().to_string()),
            format: None,
            name,
            doc_type: MARKDOWN_DOC_TYPE.to_string(),
            app_version: app_version.to_string(),
            saved_count: 0,
            created_ms: now_ms(),
            instance: Some(instance.to_string()),
            source: None,
            save_ext: None,
        },
    )?;
    Ok(markdown_session(dir, lock))
}

fn markdown_session(dir: PathBuf, lock: std::fs::File) -> RecoverySession {
    RecoverySession {
        dir,
        _lock: lock,
        base: 0,
        entries: Vec::new(),
        saved_count: 0,
        capped: false,
        markdown: true,
    }
}

// Makes doc.info name `current`, the file the session's copy is of. A save
// keeps the session (markdown.rs, store_markdown), and a Save As changes the
// file. A document with no file keeps its doc.info: for a recovered one it
// names the file it was last saved to.
pub fn name_markdown_session(session: &RecoverySession, current: Option<&Path>) -> Result<(), String> {
    let Some(current) = current else {
        return Ok(());
    };
    let path = current.to_string_lossy().to_string();
    let mut info = read_doc_info(&session.dir).ok_or("doc.info cannot be read")?;
    if info.path.as_deref() == Some(path.as_str()) {
        return Ok(());
    }
    if let Some(name) = current.file_name() {
        info.name = name.to_string_lossy().to_string();
    }
    info.path = Some(path);
    write_doc_info(&session.dir, &info)
}

// Replaced in one step: a crash mid-write leaves the previous copy.
pub fn write_markdown_copy(session: &RecoverySession, bytes: &[u8]) -> Result<(), String> {
    crate::save_target::write_bytes_beside_and_rename(bytes, &markdown_text_path(&session.dir))
}

// The Markdown folder `id` names under `root`, refused unless it is one.
pub fn markdown_recovery_dir(root: &Path, id: &str) -> Result<PathBuf, String> {
    if !is_valid_session_id(id) {
        return Err(format!("Not a recovery session id: {}", id));
    }
    let dir = root.join(id);
    if !dir.is_dir() || !markdown_text_path(&dir).is_file() {
        return Err(format!("No Markdown recovery session named {}", id));
    }
    Ok(dir)
}

// Takes over a folder found by the scan, as recovery_load does for the
// editors. Fails, leaving the folder as it is, while another process holds it.
pub fn adopt_markdown_session(dir: &Path) -> Result<(RecoverySession, Option<String>), String> {
    let lock = take_lock(&dir.join(LOCK_FILE)).map_err(|e| e.to_string())?;
    let path = read_doc_info(dir).and_then(|info| info.path);
    Ok((markdown_session(dir.to_path_buf(), lock), path))
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn recovery_begin(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
    doc_type: String,
    data: String,
    source: Option<String>,
) -> Result<String, String> {
    crate::protocol_limits::check_base64_size(
        "Recovery document",
        &data,
        crate::protocol_limits::EDITOR_BIN_MAX_BYTES,
    )?;

    // Changing documents ends the previous session: either it had no changes
    // or the user was asked and chose to discard.
    end_session(&state, true);

    let root = recover_root(&app)?;
    let id = format!("{}-{}", now_ms(), std::process::id());
    let dir = root.join(&id);
    std::fs::create_dir_all(dir.join("changes")).map_err(|e| e.to_string())?;

    let lock = take_lock(&dir.join(LOCK_FILE)).map_err(|e| e.to_string())?;

    let bin = STANDARD.decode(&data).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(BIN_FILE), &bin).map_err(|e| e.to_string())?;
    std::fs::write(changes_path(&dir), b"").map_err(|e| e.to_string())?;

    let current = state.current_file.lock().unwrap().clone();
    let location = session_location(current.as_deref());
    let name = location.name.unwrap_or(name);

    write_doc_info(
        &dir,
        &DocInfo {
            path: location.path,
            format: location.format,
            name,
            doc_type,
            app_version: app.package_info().version.to_string(),
            saved_count: 0,
            created_ms: now_ms(),
            instance: Some(state.instance.id.clone()),
            source: source_name(current.as_deref(), source),
            save_ext: crate::file_ops::unsaved_extension(&state).map(str::to_string),
        },
    )?;

    log_event(
        &state,
        &format!("[RECOVER] begin session={} bytes={}", id, bin.len()),
    );

    *state.recovery.lock().unwrap() = Some(RecoverySession {
        dir,
        _lock: lock,
        base: 0,
        entries: Vec::new(),
        saved_count: 0,
        capped: false,
        markdown: false,
    });

    Ok(id)
}

// One batch of editor changes. The bridge splits the string sdkjs joins with
// `","`, so that branch and the raw-array one arrive here in the same shape.
#[tauri::command]
pub fn save_changes(
    state: State<'_, AppState>,
    changes: Vec<String>,
    delete_index: Option<i64>,
    count: i64,
) -> Result<String, String> {
    let _ = count;
    // Everything that touches the file happens under the lock; the log lines it
    // produced are emitted after, because logging needs the state too.
    let (result, logs) = {
        let mut guard = state.recovery.lock().unwrap();
        let Some(session) = guard.as_mut() else {
            // No session: nothing is being recovered, and dropping the batch is
            // better than writing it where nobody will look for it.
            return Ok("no-session".to_string());
        };

        let path = changes_path(&session.dir);
        let mut logs: Vec<String> = Vec::new();

        // A save and an undo both arrive as an empty batch carrying only the
        // index: the truncation is the whole point of them.
        if let Some(delete_index) = delete_index {
            let base = session.base;
            let truncated = truncate_changes(&path, &mut session.entries, base, delete_index)
                .map_err(|e| e.to_string())?;
            if truncated {
                logs.push(format!(
                    "[RECOVER] truncate deleteIndex={} kept={}",
                    delete_index,
                    session.entries.len()
                ));
            }
        }

        let outcome = if changes.is_empty() {
            "ok"
        } else if append_changes(&path, &mut session.entries, &changes)
            .map_err(|e| e.to_string())?
        {
            "ok"
        } else {
            if !session.capped {
                session.capped = true;
                logs.push(
                    "[RECOVER] size cap reached: changes are no longer recorded for this session"
                        .to_string(),
                );
            }
            "capped"
        };

        (outcome.to_string(), logs)
    };

    for line in logs {
        log_event(&state, &line);
    }
    Ok(result)
}

// After a save that wrote the user's file, everything on disk is inside it. The
// count is recorded rather than the file emptied: sdkjs keeps numbering
// deleteIndex from the start of its session, not from the last save, so
// emptying would leave the next index pointing past the end.
#[tauri::command]
pub fn recovery_mark_saved(state: State<'_, AppState>) -> Result<String, String> {
    let mut guard = state.recovery.lock().unwrap();
    let Some(session) = guard.as_mut() else {
        return Ok("no-session".to_string());
    };

    let saved_count = session.entries.len();
    session.saved_count = saved_count;
    let dir = session.dir.clone();
    drop(guard);

    let current = state.current_file.lock().unwrap().clone();
    if let Some(mut info) = read_doc_info(&dir) {
        info.saved_count = saved_count;
        // Save As moves the document: the folder has to point at where it
        // really lives now, or a recovery would offer to write the old path.
        let location = session_location(current.as_deref());
        if location.path.is_some() {
            info.path = location.path;
            info.format = location.format;
        }
        if let Some(name) = location.name {
            info.name = name;
        }
        write_doc_info(&dir, &info)?;
    }

    log_event(&state, &format!("[RECOVER] saved changes={}", saved_count));
    Ok("ok".to_string())
}

#[tauri::command]
pub fn recovery_end(state: State<'_, AppState>, discard: bool) -> Result<String, String> {
    match end_session(&state, discard) {
        Some(_) => {
            log_event(&state, &format!("[RECOVER] end discard={}", discard));
            Ok("ok".to_string())
        }
        None => Ok("no-session".to_string()),
    }
}

#[tauri::command]
pub fn recovery_candidates(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<Candidate>, String> {
    let root = recover_root(&app)?;
    let candidates = scan_candidates(&root, now_ms(), |path| is_locked(path));
    log_event(
        &state,
        &format!("[RECOVER] candidates={}", candidates.len()),
    );
    Ok(candidates)
}

// Hands the frontend everything the replay needs and adopts the folder as this
// process's session, so editing continues writing into the same file with
// `base` set to the changes that were replayed.
#[tauri::command]
pub fn recovery_load(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<LoadedSession, String> {
    if !is_valid_session_id(&id) {
        return Err(format!("Not a recovery session id: {}", id));
    }
    let root = recover_root(&app)?;
    load_session(&state, &root, id)
}

// recovery_load with the recover folder given, so tests need no app.
fn load_session(state: &AppState, root: &Path, id: String) -> Result<LoadedSession, String> {
    let dir = root.join(&id);
    if !dir.is_dir() {
        return Err(format!("No recovery session named {}", id));
    }
    // The Markdown page loads its own (markdown_recovery_load).
    if is_markdown_folder(&dir) {
        return Err(format!("Recovery session {} is a Markdown document", id));
    }

    end_session(&state, true);

    let lock = take_lock(&dir.join(LOCK_FILE)).map_err(|e| e.to_string())?;

    let bin = std::fs::read(dir.join(BIN_FILE)).map_err(|e| e.to_string())?;
    let raw = std::fs::read(changes_path(&dir)).unwrap_or_default();
    let changes = parse_changes_tolerant(&raw);

    // Rewritten from what was actually accepted: a partially written tail must
    // not stay on disk under offsets that no longer describe it.
    let entries = write_changes_file(&changes_path(&dir), &changes).map_err(|e| e.to_string())?;

    let info = read_doc_info(&dir);
    let doc_type = info
        .as_ref()
        .map(|info| info.doc_type.clone())
        .filter(|value| !value.is_empty())
        .or_else(|| doc_type_from_magic(&bin).map(|value| value.to_string()))
        .unwrap_or_else(|| "word".to_string());
    let name = info
        .as_ref()
        .map(|info| info.name.clone())
        .unwrap_or_else(|| id.clone());
    let path = info.as_ref().and_then(|info| info.path.clone());
    let source = info.as_ref().and_then(|info| info.source.clone());

    // The folder only holds the document and its changes; the images it
    // points at are in the temp folder of the instance that had it open. The
    // recovered document replaces whatever this instance had, so its images
    // are cleared like any open does, then the crashed instance's copied in.
    crate::file_ops::switch_document(&state)?;

    let (current, suggestion) = recovered_paths(path.as_deref());
    crate::file_ops::set_current_file(&state, current);
    *state.save_suggestion.lock().unwrap() = suggestion;
    // After set_current_file, which drops the format of a new document. A
    // document that was saved before offers its file instead (save_suggestion).
    let save_ext = info
        .as_ref()
        .filter(|_| path.is_none())
        .and_then(|info| info.save_ext.as_deref());
    crate::file_ops::restore_new_document_ext(&state, save_ext);

    match copy_recovered_images(&state, info.as_ref()) {
        Ok(copied) => log_event(&state, &format!("[RECOVER] images copied={}", copied)),
        Err(e) => log_event(&state, &format!("[RECOVER] images not copied: {}", e)),
    }
    // From now on the images live here, and the crashed instance's folder is
    // free to go.
    if let Some(mut info) = info.clone() {
        info.instance = Some(state.instance.id.clone());
        let _ = write_doc_info(&dir, &info);
    }

    log_event(
        &state,
        &format!(
            "[RECOVER] load session={} changes={} bytes={}",
            id,
            changes.len(),
            bin.len()
        ),
    );

    *state.recovery.lock().unwrap() = Some(RecoverySession {
        dir,
        _lock: lock,
        base: changes.len(),
        entries,
        saved_count: info.as_ref().map(|info| info.saved_count).unwrap_or(0),
        capped: false,
        markdown: false,
    });

    Ok(LoadedSession {
        id,
        data: STANDARD.encode(&bin),
        changes,
        name,
        path,
        doc_type,
        source,
    })
}

// Only a document with no file keeps where its content came from: one with a
// file is read by that file's name. A name only, never a path.
fn source_name(current: Option<&Path>, source: Option<String>) -> Option<String> {
    if current.is_some() {
        return None;
    }
    let source = source?;
    let name = Path::new(&source).file_name()?.to_string_lossy().to_string();
    Some(name)
}

// Copies the images of a recovered document from the folder of the instance
// that had it open into this instance's media/. Returns how many it copied.
// That instance may have run under another root than this one.
pub(crate) fn copy_recovered_images(state: &AppState, info: Option<&DocInfo>) -> std::io::Result<usize> {
    let instance = info.and_then(|info| info.instance.as_deref());
    let roots = crate::file_ops::roots_to_look_into(state);
    let Some(source) = crate::temp_layout::find_recovery_media(&roots, instance) else {
        return Ok(0);
    };
    crate::temp_layout::copy_media(&source, &state.temp_dir.join("media"))
}

// `id` absent means "all of them": the start screen offers a discard-all next
// to the per-row discard. A folder held by a live instance is left alone.
#[tauri::command]
pub fn recovery_discard(
    app: AppHandle,
    state: State<'_, AppState>,
    id: Option<String>,
) -> Result<String, String> {
    let root = recover_root(&app)?;
    match id {
        Some(id) => {
            if !is_valid_session_id(&id) {
                log_event(&state, &format!("[RECOVER] discard ignored id={}", id));
                return Ok("ok".to_string());
            }
            let dir = root.join(&id);
            if dir.is_dir() && !is_locked(&dir.join(LOCK_FILE)) {
                std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
            }
            log_event(&state, &format!("[RECOVER] discard session={}", id));
        }
        None => {
            let mut dropped = 0;
            if let Ok(entries) = std::fs::read_dir(&root) {
                for entry in entries.flatten() {
                    let dir = entry.path();
                    if dir.is_dir() && !is_locked(&dir.join(LOCK_FILE)) {
                        if std::fs::remove_dir_all(&dir).is_ok() {
                            dropped += 1;
                        }
                    }
                }
            }
            log_event(&state, &format!("[RECOVER] discard all={}", dropped));
        }
    }
    Ok("ok".to_string())
}

// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_with_no_file_keeps_the_name_of_its_source() {
        assert_eq!(source_name(None, Some("blank.ods".into())), Some("blank.ods".to_string()));
        assert_eq!(source_name(None, Some("/t/Budget.ots".into())), Some("Budget.ots".to_string()));
        assert_eq!(source_name(None, None), None);
        assert_eq!(source_name(Some(Path::new("/d/a.ods")), Some("blank.ods".into())), None);
    }

    // Folders written before the field have none, and a folder without one
    // is written as it was.
    #[test]
    fn the_source_is_read_back_and_optional() {
        let dir = std::env::temp_dir().join(format!("eo-recovery-source-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut info = DocInfo {
            path: None,
            format: None,
            name: "New spreadsheet".into(),
            doc_type: "cell".into(),
            app_version: String::new(),
            saved_count: 0,
            created_ms: 1,
            instance: None,
            source: None,
            save_ext: None,
        };
        write_doc_info(&dir, &info).unwrap();
        let raw = std::fs::read_to_string(dir.join(INFO_FILE)).unwrap_or_default();
        assert!(!raw.contains("source"), "{raw}");
        assert_eq!(read_doc_info(&dir).unwrap().source, None);
        info.source = Some("blank.ods".into());
        write_doc_info(&dir, &info).unwrap();
        assert_eq!(read_doc_info(&dir).unwrap().source.as_deref(), Some("blank.ods"));
        let _ = std::fs::remove_dir_all(&dir);
    }
    use std::sync::atomic::{AtomicU32, Ordering};

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    fn scratch() -> PathBuf {
        let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "eo-recovery-test-{}-{}",
            std::process::id(),
            unique
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn read(path: &Path) -> String {
        String::from_utf8(std::fs::read(path).unwrap()).unwrap()
    }

    // --- append -----------------------------------------------------------

    // The format is the upstream's, byte for byte: every change is a quoted
    // record with a trailing comma, so the file is a JSON array once wrapped.
    #[test]
    fn appending_batches_writes_the_upstream_record_format() {
        let dir = scratch();
        let path = changes_path(&dir);
        let mut entries = Vec::new();

        append_changes(&path, &mut entries, &["aa".into(), "bb".into()]).unwrap();
        append_changes(&path, &mut entries, &["cc".into()]).unwrap();

        assert_eq!(read(&path), r#""aa","bb","cc","#);
        assert_eq!(entries, vec![0, 5, 10]);
        assert_eq!(parse_changes_tolerant(&std::fs::read(&path).unwrap()), vec!["aa", "bb", "cc"]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_empty_batch_writes_nothing() {
        let dir = scratch();
        let path = changes_path(&dir);
        let mut entries = Vec::new();

        append_changes(&path, &mut entries, &[]).unwrap();

        assert!(entries.is_empty());
        assert!(!path.exists(), "an empty batch must not even create the file");

        let _ = std::fs::remove_dir_all(&dir);
    }

    // --- truncation -------------------------------------------------------

    // What sdkjs means by deleteIndex: keep the first N, drop the rest. An undo
    // arrives in exactly this shape.
    #[test]
    fn delete_index_truncates_to_that_many_changes() {
        let dir = scratch();
        let path = changes_path(&dir);
        let mut entries = Vec::new();
        append_changes(&path, &mut entries, &["a".into(), "b".into(), "c".into(), "d".into()])
            .unwrap();

        assert!(truncate_changes(&path, &mut entries, 0, 2).unwrap());

        assert_eq!(read(&path), r#""a","b","#);
        assert_eq!(entries.len(), 2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    // The whole reason `base` exists: after a recovery the editor starts
    // counting from zero again, while the file already holds the replayed
    // changes. Ignoring the base would throw them away on the first batch.
    #[test]
    fn delete_index_counts_on_top_of_the_recovered_base() {
        let dir = scratch();
        let path = changes_path(&dir);
        let mut entries = write_changes_file(&path, &["r1".into(), "r2".into()]).unwrap();
        append_changes(&path, &mut entries, &["n1".into(), "n2".into()]).unwrap();

        // The editor says "keep 1": one of ITS changes, on top of the two that
        // were replayed.
        assert!(truncate_changes(&path, &mut entries, 2, 1).unwrap());

        assert_eq!(read(&path), r#""r1","r2","n1","#);
        assert_eq!(entries.len(), 3);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_negative_delete_index_clamps_to_the_base() {
        let dir = scratch();
        let path = changes_path(&dir);
        let mut entries = write_changes_file(&path, &["r1".into(), "n1".into()]).unwrap();

        assert!(truncate_changes(&path, &mut entries, 1, -5).unwrap());

        assert_eq!(read(&path), r#""r1","#, "the recovered base is never dropped");
        assert_eq!(entries.len(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    // The first batch of a session always carries null, because sdkjs has no
    // saved index yet. Truncating on it would empty the file every time.
    #[test]
    fn a_null_delete_index_truncates_nothing() {
        let dir = scratch();
        let path = changes_path(&dir);
        let mut entries = Vec::new();
        append_changes(&path, &mut entries, &["a".into(), "b".into()]).unwrap();

        // A null index never reaches truncate_changes; what it must not do is
        // behave like a 0. This asserts the two are different.
        let before = read(&path);
        truncate_changes(&path, &mut entries.clone(), 0, 0).unwrap();
        assert_eq!(
            before,
            r#""a","b","#,
            "a delete index of 0 empties the file, so null must not be mapped to it"
        );
        assert_eq!(read(&path), "");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_delete_index_past_the_end_leaves_the_file_alone() {
        let dir = scratch();
        let path = changes_path(&dir);
        let mut entries = Vec::new();
        append_changes(&path, &mut entries, &["a".into(), "b".into()]).unwrap();

        assert!(!truncate_changes(&path, &mut entries, 0, 9).unwrap());

        assert_eq!(read(&path), r#""a","b","#);
        assert_eq!(entries.len(), 2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    // --- tolerant parsing -------------------------------------------------

    #[test]
    fn a_complete_file_parses_whole() {
        assert_eq!(
            parse_changes_tolerant(br#""aa","bb","cc","#),
            vec!["aa", "bb", "cc"]
        );
    }

    // Cut 1: the process died after the opening quote of a new record.
    #[test]
    fn a_tail_cut_after_the_opening_quote_is_dropped() {
        assert_eq!(parse_changes_tolerant(br#""aa","bb",""#), vec!["aa", "bb"]);
    }

    // Cut 2: died mid-payload.
    #[test]
    fn a_tail_cut_mid_payload_is_dropped() {
        assert_eq!(parse_changes_tolerant(br#""aa","bb","ccc"#), vec!["aa", "bb"]);
    }

    // Cut 3: died between the closing quote and the comma, which is the one
    // case where the record looks complete to a careless reader.
    #[test]
    fn a_tail_cut_before_the_trailing_comma_is_dropped() {
        assert_eq!(parse_changes_tolerant(br#""aa","bb","cc""#), vec!["aa", "bb"]);
    }

    #[test]
    fn an_empty_or_headless_file_yields_no_changes() {
        assert!(parse_changes_tolerant(b"").is_empty());
        assert!(parse_changes_tolerant(br#""half"#).is_empty());
    }

    // The payload sdkjs writes can carry a length prefix (`64;AgAAADEA...`), so
    // the validation has to accept that shape and still reject a record whose
    // bytes are not a payload at all.
    #[test]
    fn the_tail_is_dropped_from_the_first_record_that_is_not_a_change() {
        let raw = br#""64;AgAAADEA//8BANlRq","AgAAADEA","not a change!","AgAA","#;
        assert_eq!(
            parse_changes_tolerant(raw),
            vec!["64;AgAAADEA//8BANlRq", "AgAAADEA"],
            "everything after a corrupt record is suspect, not just that record"
        );
    }

    // --- session ids ------------------------------------------------------

    #[test]
    fn the_ids_we_generate_are_the_ones_accepted() {
        assert!(is_valid_session_id(&format!("{}-{}", 1_756_000_000_000u64, 4321)));
        assert!(is_valid_session_id("0-1"));
    }

    // The id is joined onto the recovery root, so anything that could walk out
    // of it, or name a file instead of a session, has to be refused outright.
    #[test]
    fn an_id_that_is_not_ours_is_refused() {
        for bad in [
            "..",
            "../../recent-files.json",
            "123-45/../..",
            r"123-45\..",
            "12 34-5",
            "abc-1",
            "123-",
            "-45",
            "123",
            "",
        ] {
            assert!(!is_valid_session_id(bad), "{} must not pass for a session id", bad);
        }
    }

    // --- magic ------------------------------------------------------------

    #[test]
    fn the_editor_type_comes_out_of_the_first_four_bytes() {
        assert_eq!(doc_type_from_magic(b"DOCY;v10;0;"), Some("word"));
        assert_eq!(doc_type_from_magic(b"XLSY;v10;0;"), Some("cell"));
        assert_eq!(doc_type_from_magic(b"PPTY;v10;0;"), Some("slide"));
        assert_eq!(doc_type_from_magic(b"PK\x03\x04"), None);
        assert_eq!(doc_type_from_magic(b"DOC"), None, "under four bytes is not a document");
        assert_eq!(doc_type_from_magic(b""), None);
    }

    // --- scanning ---------------------------------------------------------

    struct Folder {
        dir: PathBuf,
    }

    impl Folder {
        fn new(root: &Path, id: &str) -> Folder {
            let dir = root.join(id);
            std::fs::create_dir_all(dir.join("changes")).unwrap();
            Folder { dir }
        }
        fn bin(self, magic: &[u8]) -> Folder {
            std::fs::write(self.dir.join(BIN_FILE), magic).unwrap();
            self
        }
        fn changes(self, n: usize) -> Folder {
            let values: Vec<String> = (0..n).map(|i| format!("AAAA{}", i)).collect();
            write_changes_file(&changes_path(&self.dir), &values).unwrap();
            self
        }
        fn info(self, saved_count: usize, created_ms: u64) -> Folder {
            write_doc_info(
                &self.dir,
                &DocInfo {
                    path: Some("/home/user/informe.docx".into()),
                    format: Some(65),
                    name: "informe.docx".into(),
                    doc_type: "word".into(),
                    app_version: "0.17.19-alpha".into(),
                    saved_count,
                    created_ms,
                    instance: None,
                    source: None,
                    save_ext: None,
                },
            )
            .unwrap();
            self
        }
    }

    // Real wall clock: a folder whose doc.info is missing dates itself from the
    // mtime of its own changes file, so a made-up "now" would read every such
    // folder as ancient.
    fn now() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
    }

    fn scan_unlocked(root: &Path) -> Vec<Candidate> {
        scan_candidates(root, now(), |_| false)
    }

    #[test]
    fn a_crashed_session_with_changes_is_offered() {
        let root = scratch();
        Folder::new(&root, "s1").bin(b"DOCY;v10").changes(3).info(0, now() - 1000);

        let found = scan_unlocked(&root);

        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "s1");
        assert_eq!(found[0].name, "informe.docx");
        assert_eq!(found[0].doc_type, "word");
        assert_eq!(found[0].changes, 3);
        assert_eq!(found[0].path.as_deref(), Some("/home/user/informe.docx"));

        let _ = std::fs::remove_dir_all(&root);
    }

    // A live instance owns its folder. Skipping is not enough: deleting it
    // would pull the recovery data out from under a running editor.
    #[test]
    fn a_locked_folder_is_neither_offered_nor_deleted() {
        let root = scratch();
        Folder::new(&root, "live").bin(b"DOCY;v10").changes(3).info(0, now() - 1000);

        let found = scan_candidates(&root, now(), |_| true);

        assert!(found.is_empty());
        assert!(root.join("live").exists(), "another instance is still using it");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_folder_without_changes_is_deleted() {
        let root = scratch();
        Folder::new(&root, "empty").bin(b"DOCY;v10").changes(0).info(0, now() - 1000);

        assert!(scan_unlocked(&root).is_empty());
        assert!(!root.join("empty").exists(), "there is nothing to recover from it");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_folder_without_a_usable_editor_bin_is_deleted() {
        let root = scratch();
        Folder::new(&root, "short").bin(b"DO").changes(3).info(0, now() - 1000);
        Folder::new(&root, "alien").bin(b"PK\x03\x04zip").changes(3).info(0, now() - 1000);

        assert!(scan_unlocked(&root).is_empty());
        assert!(!root.join("short").exists());
        assert!(
            !root.join("alien").exists(),
            "changes cannot be replayed onto something that is not a document"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    // The clean-close residue: the last save wrote every change into the
    // user's file, so offering it back would be offering a copy of what they
    // already have.
    #[test]
    fn a_folder_whose_changes_are_all_saved_is_deleted() {
        let root = scratch();
        Folder::new(&root, "saved").bin(b"DOCY;v10").changes(3).info(3, now() - 1000);

        assert!(scan_unlocked(&root).is_empty());
        assert!(!root.join("saved").exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    // One change past the last save is still work worth offering.
    #[test]
    fn a_folder_with_one_change_past_the_last_save_is_offered() {
        let root = scratch();
        Folder::new(&root, "dirty").bin(b"DOCY;v10").changes(4).info(3, now() - 1000);

        let found = scan_unlocked(&root);

        assert_eq!(found.len(), 1);
        assert_eq!(found[0].changes, 4);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_folder_older_than_the_age_limit_is_deleted() {
        let root = scratch();
        Folder::new(&root, "old")
            .bin(b"DOCY;v10")
            .changes(3)
            .info(0, now() - MAX_AGE_MS - 1);
        Folder::new(&root, "fresh")
            .bin(b"DOCY;v10")
            .changes(3)
            .info(0, now() - MAX_AGE_MS + 60_000);

        let found = scan_unlocked(&root);

        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "fresh");
        assert!(!root.join("old").exists(), "a crash from a fortnight ago has been redone");

        let _ = std::fs::remove_dir_all(&root);
    }

    // doc.info is the metadata, not the evidence: a folder that lost it still
    // holds a replayable document, and the type is in the binary anyway.
    #[test]
    fn a_folder_without_doc_info_is_still_offered_with_the_type_from_the_magic() {
        let root = scratch();
        Folder::new(&root, "s1").bin(b"XLSY;v10").changes(2);

        let found = scan_unlocked(&root);

        assert_eq!(found.len(), 1);
        assert_eq!(found[0].doc_type, "cell");
        assert_eq!(found[0].path, None);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn scanning_a_root_that_does_not_exist_yet_is_a_noop() {
        let root = scratch().join("never-created");
        assert!(scan_unlocked(&root).is_empty());
    }

    #[test]
    fn the_session_location_comes_from_the_current_file() {
        let location = session_location(Some(Path::new("/home/u/Docs/report.docx")));
        assert_eq!(
            location,
            SessionLocation {
                path: Some("/home/u/Docs/report.docx".to_string()),
                format: Some(65),
                name: Some("report.docx".to_string()),
            }
        );
    }

    #[test]
    fn a_new_document_has_no_location() {
        assert_eq!(
            session_location(None),
            SessionLocation { path: None, format: None, name: None }
        );
        assert_eq!(session_location(Some(Path::new("/tmp/notes.xyz"))).format, None);
    }

    #[test]
    fn a_recovered_path_is_a_suggestion_not_the_current_file() {
        assert_eq!(
            recovered_paths(Some("/home/u/Docs/report.docx")),
            (None, Some(PathBuf::from("/home/u/Docs/report.docx")))
        );
        assert_eq!(recovered_paths(None), (None, None));
    }

    // --- Markdown sessions ------------------------------------------------

    fn markdown_session_in(root: &Path, current: Option<&Path>) -> RecoverySession {
        begin_markdown_session(root, current, "0.0.0", "1-1").unwrap()
    }

    #[test]
    fn a_markdown_session_writes_doc_info_and_replaces_its_copy() {
        let root = scratch();
        let session = markdown_session_in(&root, Some(Path::new("/home/u/notes.md")));
        assert!(session.markdown);
        let info = read_doc_info(&session.dir).unwrap();
        assert_eq!(info.doc_type, MARKDOWN_DOC_TYPE);
        assert_eq!(info.name, "notes.md");
        assert_eq!(info.path.as_deref(), Some("/home/u/notes.md"));
        write_markdown_copy(&session, b"\xEF\xBB\xBF# one\r\n").unwrap();
        write_markdown_copy(&session, b"\xEF\xBB\xBF# two\r\n").unwrap();
        assert_eq!(std::fs::read(markdown_text_path(&session.dir)).unwrap(), b"\xEF\xBB\xBF# two\r\n");
        let names: Vec<_> = std::fs::read_dir(&session.dir).unwrap().flatten()
            .map(|entry| entry.file_name().to_string_lossy().to_string()).collect();
        assert_eq!(names.len(), 3, "rec.lock, doc.info and the copy, no temporary file: {names:?}");
    }

    #[test]
    fn a_markdown_session_kept_through_a_save_as_names_the_new_file() {
        let root = scratch();
        let session = markdown_session_in(&root, Some(Path::new("/home/u/notes.md")));
        write_markdown_copy(&session, b"text").unwrap();

        name_markdown_session(&session, Some(Path::new("/home/u/copy.md"))).unwrap();

        let info = read_doc_info(&session.dir).unwrap();
        assert_eq!(info.path.as_deref(), Some("/home/u/copy.md"));
        assert_eq!(info.name, "copy.md");
        assert_eq!(info.doc_type, MARKDOWN_DOC_TYPE);
        assert_eq!(std::fs::read(markdown_text_path(&session.dir)).unwrap(), b"text");
    }

    #[test]
    fn a_markdown_session_of_a_document_with_no_file_keeps_its_doc_info() {
        let root = scratch();
        let session = markdown_session_in(&root, Some(Path::new("/home/u/notes.md")));
        let before = read_doc_info(&session.dir).unwrap();

        name_markdown_session(&session, None).unwrap();

        assert_eq!(read_doc_info(&session.dir).unwrap(), before);
    }

    #[test]
    fn a_new_markdown_document_is_named_untitled() {
        let root = scratch();
        let session = markdown_session_in(&root, None);
        let info = read_doc_info(&session.dir).unwrap();
        assert_eq!(info.name, "Untitled.md");
        assert_eq!(info.path, None);
    }

    #[test]
    fn a_crashed_markdown_session_is_offered_and_kept() {
        let root = scratch();
        let session = markdown_session_in(&root, Some(Path::new("/home/u/notes.md")));
        write_markdown_copy(&session, b"text").unwrap();
        let dir = session.dir.clone();
        // A live process: neither offered nor touched.
        let live = scan_candidates(&root, now(), |path| is_locked(path));
        assert!(live.is_empty());
        assert!(dir.is_dir());
        // The process dies: the OS drops the lock.
        drop(session);
        let offered = scan_candidates(&root, now(), |path| is_locked(path));
        assert_eq!(offered.len(), 1);
        assert_eq!(offered[0].doc_type, MARKDOWN_DOC_TYPE);
        assert_eq!(offered[0].name, "notes.md");
        assert_eq!(offered[0].path.as_deref(), Some("/home/u/notes.md"));
        // Offering it does not remove it: it is offered again next time.
        assert_eq!(scan_unlocked(&root).len(), 1);
        assert!(markdown_text_path(&dir).is_file());
    }

    // A Markdown session of `file`, its process gone, with `copy` as its text.
    fn crashed_markdown_folder(root: &Path, file: Option<&Path>, copy: &[u8]) -> PathBuf {
        let session = markdown_session_in(root, file);
        write_markdown_copy(&session, copy).unwrap();
        session.dir.clone()
    }

    #[test]
    fn a_markdown_copy_with_the_bytes_of_its_file_is_dropped_not_offered() {
        let root = scratch();
        let file = root.join("notes.md");
        std::fs::write(&file, b"\xEF\xBB\xBF# saved\r\n").unwrap();
        let recover = root.join("recover");
        let dir = crashed_markdown_folder(&recover, Some(&file), b"\xEF\xBB\xBF# saved\r\n");

        assert!(scan_unlocked(&recover).is_empty());
        assert!(!dir.exists());
        assert_eq!(std::fs::read(&file).unwrap(), b"\xEF\xBB\xBF# saved\r\n");
    }

    #[test]
    fn a_markdown_copy_that_differs_from_its_file_is_offered() {
        let root = scratch();
        let file = root.join("notes.md");
        std::fs::write(&file, b"# saved\n").unwrap();
        let recover = root.join("recover");
        // The same length as the file, and one byte longer.
        for copy in [&b"# typed\n"[..], &b"# saved\n\n"[..]] {
            let dir = crashed_markdown_folder(&recover, Some(&file), copy);
            let offered = scan_unlocked(&recover);
            assert_eq!(offered.len(), 1, "{copy:?}");
            assert_eq!(std::fs::read(markdown_text_path(&dir)).unwrap(), copy);
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn a_markdown_copy_whose_file_is_gone_or_was_never_saved_is_offered() {
        let root = scratch();
        let recover = root.join("recover");
        let gone = crashed_markdown_folder(&recover, Some(&root.join("gone.md")), b"text");
        assert_eq!(scan_unlocked(&recover).len(), 1);
        std::fs::remove_dir_all(&gone).unwrap();

        let unsaved = crashed_markdown_folder(&recover, None, b"");
        assert_eq!(scan_unlocked(&recover).len(), 1);
        assert!(unsaved.is_dir());
    }

    #[test]
    fn files_are_the_same_only_when_both_are_read_and_equal() {
        let root = scratch();
        let one = root.join("one");
        let other = root.join("other");
        std::fs::write(&one, b"text").unwrap();
        assert!(!same_bytes(&one, &other), "the other is missing");
        std::fs::write(&other, b"text").unwrap();
        assert!(same_bytes(&one, &other));
        std::fs::write(&other, b"tex!").unwrap();
        assert!(!same_bytes(&one, &other));
        assert!(!same_bytes(&one, &root), "a folder is not a file");
    }

    #[test]
    fn an_old_markdown_copy_is_still_offered_not_deleted() {
        let root = scratch();
        let session = markdown_session_in(&root, None);
        write_markdown_copy(&session, b"").unwrap();
        let dir = session.dir.clone();
        drop(session);
        let much_later = now() + MAX_AGE_MS * 10;
        let offered = scan_candidates(&root, much_later, |_| false);
        assert_eq!(offered.len(), 1, "an empty text is still the user's text");
        assert!(dir.is_dir());
    }

    #[test]
    fn a_markdown_folder_without_text_has_nothing_to_offer() {
        let root = scratch();
        let session = markdown_session_in(&root, None);
        let dir = session.dir.clone();
        drop(session);
        assert!(scan_unlocked(&root).is_empty());
        assert!(!dir.exists());
    }

    #[test]
    fn saving_or_discarding_ends_the_markdown_session_and_removes_the_copy() {
        let root = scratch();
        let live = std::sync::Mutex::new(Some(markdown_session_in(&root, None)));
        let dir = live.lock().unwrap().as_ref().unwrap().dir.clone();
        write_markdown_copy(live.lock().unwrap().as_ref().unwrap(), b"x").unwrap();
        assert_eq!(end_live_session(&live, true), Some(dir.clone()));
        assert!(!dir.exists());
        assert!(live.lock().unwrap().is_none());
        assert_eq!(end_live_session(&live, true), None);
    }

    #[test]
    fn a_markdown_copy_is_loaded_only_by_its_own_id() {
        let root = scratch();
        let session = markdown_session_in(&root, Some(Path::new("/home/u/notes.md")));
        write_markdown_copy(&session, b"text").unwrap();
        let id = session.dir.file_name().unwrap().to_string_lossy().to_string();
        // Held by a live process: found, but not adopted, and left as it is.
        let dir = markdown_recovery_dir(&root, &id).unwrap();
        assert!(adopt_markdown_session(&dir).is_err());
        drop(session);
        let (adopted, path) = adopt_markdown_session(&dir).unwrap();
        assert!(adopted.markdown);
        assert_eq!(path.as_deref(), Some("/home/u/notes.md"));
        assert_eq!(recovered_name(&dir).as_deref(), Some("notes.md"));
        for bad in ["../x", "", "abc", "1-2/..", "999-999"] {
            assert!(markdown_recovery_dir(&root, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_editor_folder_is_not_a_markdown_folder() {
        let root = scratch();
        let dir = root.join("1-2");
        std::fs::create_dir_all(dir.join("changes")).unwrap();
        std::fs::write(dir.join(BIN_FILE), b"DOCYxxxx").unwrap();
        assert!(!is_markdown_folder(&dir));
        assert!(markdown_recovery_dir(&root, "1-2").is_err());
    }

    // --- loading ----------------------------------------------------------

    // A new document's folder as recovery_begin writes it: no file, its
    // source, and the format chosen for it when it was created, if any.
    fn new_document_folder(recover_root: &Path, id: &str, save_ext: Option<&str>) {
        let folder = Folder::new(recover_root, id).bin(b"XLSY;v10").changes(1);
        let mut info = read_doc_info(&folder.info(0, now()).dir).unwrap();
        info.path = None;
        info.format = None;
        info.name = "New spreadsheet".into();
        info.doc_type = "cell".into();
        info.source = Some("blank.ods".into());
        info.save_ext = save_ext.map(str::to_string);
        write_doc_info(&recover_root.join(id), &info).unwrap();
    }

    fn recovered_offer(save_ext: Option<&str>) -> Option<&'static str> {
        let temp_root = scratch();
        let state = crate::file_ops::test_state(&temp_root);
        let recover_root = temp_root.join("recover");
        new_document_folder(&recover_root, "2000-4", save_ext);
        let loaded = load_session(&state, &recover_root, "2000-4".to_string()).unwrap();
        assert_eq!(loaded.source.as_deref(), Some("blank.ods"));
        let offered = crate::file_ops::unsaved_extension(&state);
        end_session(&state, true);
        offered
    }

    #[test]
    fn a_recovered_new_document_offers_the_format_chosen_for_it() {
        assert_eq!(recovered_offer(Some("ods")), Some("ods"));
        assert_eq!(recovered_offer(Some("xlsx")), Some("xlsx"));
    }

    // A folder written before the field, or with a value the app never
    // writes, offers what it did before: the doc type's default.
    #[test]
    fn a_folder_without_the_format_offers_none() {
        assert_eq!(recovered_offer(None), None);
        assert_eq!(recovered_offer(Some("pdf")), None);
        assert_eq!(recovered_offer(Some("../ods")), None);
    }

    // It is offered its file on the first Save As (save_suggestion), whatever
    // format a new document had before that file.
    #[test]
    fn a_recovered_document_with_a_file_keeps_none() {
        let temp_root = scratch();
        let file = temp_root.join("Budget.ods");
        std::fs::write(&file, b"x").unwrap();
        let state = crate::file_ops::test_state(&temp_root);
        let recover_root = temp_root.join("recover");
        new_document_folder(&recover_root, "2000-5", Some("ods"));
        let mut info = read_doc_info(&recover_root.join("2000-5")).unwrap();
        info.path = Some(file.to_string_lossy().to_string());
        write_doc_info(&recover_root.join("2000-5"), &info).unwrap();
        load_session(&state, &recover_root, "2000-5".to_string()).unwrap();
        assert_eq!(*state.save_suggestion.lock().unwrap(), Some(file));
        assert_eq!(crate::file_ops::unsaved_extension(&state), None);
        end_session(&state, true);
    }

    #[test]
    fn the_format_is_written_only_when_there_is_one() {
        let dir = scratch().join("2000-6");
        std::fs::create_dir_all(&dir).unwrap();
        let mut info = DocInfo {
            path: None,
            format: None,
            name: "New document".into(),
            doc_type: "word".into(),
            app_version: String::new(),
            saved_count: 0,
            created_ms: 1,
            instance: None,
            source: Some("blank.odt".into()),
            save_ext: None,
        };
        write_doc_info(&dir, &info).unwrap();
        let raw = std::fs::read_to_string(dir.join(INFO_FILE)).unwrap();
        assert!(!raw.contains("save_ext"), "{raw}");
        info.save_ext = Some("odt".into());
        write_doc_info(&dir, &info).unwrap();
        let read = read_doc_info(&dir).unwrap();
        assert_eq!(read.save_ext.as_deref(), Some("odt"));
        assert_eq!(read.source.as_deref(), Some("blank.odt"));
    }

    #[test]
    fn recovering_a_file_open_in_another_window_leaves_it_to_that_window() {
        use crate::temp_layout::{begin_instance, open_in_another_instance, publish_open_document};
        let temp_root = scratch();
        let file = temp_root.join("a.docx");
        std::fs::write(&file, b"x").unwrap();
        let other = begin_instance(&temp_root, 1000, 2).unwrap();
        publish_open_document(&other.dir, Some(&file)).unwrap();
        let own = crate::file_ops::test_state_for(&temp_root, begin_instance(&temp_root, 1000, 1).unwrap());
        let recover_root = temp_root.join("recover");
        let folder = Folder::new(&recover_root, "2000-3").bin(b"DOCY;v10").changes(1);
        let mut info = read_doc_info(&folder.info(0, now()).dir).unwrap();
        info.path = Some(file.to_string_lossy().to_string());
        write_doc_info(&recover_root.join("2000-3"), &info).unwrap();

        let loaded = load_session(&own, &recover_root, "2000-3".to_string()).unwrap();

        assert_eq!(loaded.path, info.path);
        assert_eq!(*own.current_file.lock().unwrap(), None);
        assert_eq!(*own.save_suggestion.lock().unwrap(), Some(file.clone()));
        assert!(!open_in_another_instance(&temp_root, &other.id, &file));
        assert_eq!(
            crate::new_window::claim_for_save(&own, &file).err(),
            Some(crate::new_window::OPEN_ELSEWHERE.to_string())
        );
        end_session(&own, true);
    }
}
