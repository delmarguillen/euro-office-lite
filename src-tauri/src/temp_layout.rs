// Where the app keeps its temporary files.
//
// The root is shared by every running instance and only holds what is safe
// to share: the logs and the lock instances announce their files under. It
// is a folder of the app in the user's cache, which no cleanup of the system
// empties while the app runs (see "Root"). Everything that belongs to the open
// document (the Editor.bin the editor saves from, the images x2t resolves
// next to it, x2t's own scratch) lives in instances/<millis>-<pid>/, one
// folder per process. A folder is alive while its process holds the lock
// inside it; the OS drops that lock when the process dies, even on a kill,
// which is what lets the next start tell leftovers from live work.

use std::collections::HashSet;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

pub const INSTANCES_DIR: &str = "instances";
const INSTANCE_LOCK: &str = "instance.lock";
// The canonical path of the file an instance has open, for the other
// instances to read. Absent while it has none.
const OPEN_DOCUMENT: &str = "open-document";
// The same for the file an instance is opening or saving to, from before x2t
// converts it until open-document names it or the attempt ends.
const CLAIMED_DOCUMENT: &str = "claimed-document";
// Held by one instance at a time while it announces a file and checks the
// others; never while x2t converts.
const DOCUMENTS_LOCK: &str = "documents.lock";
const DOCUMENTS_LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(1);
const DOCUMENTS_LOCK_POLL: std::time::Duration = std::time::Duration::from_millis(5);
// Each build of the font cache is a generation: a folder of its own under
// font-generations/, never written again once its marker is in it.
const FONT_GENERATIONS_DIR: &str = "font-generations";
// Written last into a generation, so a folder that has it is complete.
pub const FONTS_MARKER: &str = ".fonts_generated";
// Every process reading a generation holds a shared lock on this file in it.
const GENERATION_IN_USE: &str = "in-use.lock";
// What the marker holds when the app version was never set, as in tests. It
// matches no release.
const VERSION_UNSET: &str = "unset";
const FONTS_LOCK: &str = "fonts.lock";
// Earlier versions kept one cache in fontdata/, with FONTS_MARKER next to it
// in the root, and built it in fontdata.new-<id>/.
const LEGACY_FONTDATA_DIR: &str = "fontdata";
const LEGACY_STAGING_PREFIX: &str = "fontdata.new-";
const LOG_PREFIX: &str = "js-debug-";
const LOG_SUFFIX: &str = ".log";

// Logs of dead instances kept for reading after a crash.
pub const LOGS_KEPT: usize = 10;

// A folder without its lock file is either being created this instant or was
// left by a start that died between creating it and locking it. Only its age,
// which the id carries, tells the two apart.
pub const UNLOCKED_GRACE_MS: u64 = 24 * 60 * 60 * 1000;

// No folder younger than this is removed, lock or not: on Unix the lock file
// is created a moment before it is locked, and in that moment a starting
// instance looks exactly like a dead one.
pub const MIN_SWEEP_AGE_MS: u64 = 60 * 1000;

// ---------------------------------------------------------------------------
// Locks
// ---------------------------------------------------------------------------

// No crate for this on purpose: a file-locking crate would be a dependency for
// two calls. Windows gets it from the share mode, Unix from flock.
#[cfg(target_os = "windows")]
fn open_locked(path: &Path, create: bool) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(create)
        .share_mode(0)
        .open(path)
}

#[cfg(not(target_os = "windows"))]
fn open_locked(path: &Path, create: bool) -> std::io::Result<File> {
    use std::os::unix::io::AsRawFd;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(create)
        .open(path)?;
    // Non-blocking: a lock that is taken has to answer "taken" right away.
    let taken = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if taken != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(file)
}

// Shared: any number of holders at once, and while one holds it, open_locked
// on the same file fails. Never creates the file.
#[cfg(target_os = "windows")]
fn open_shared(path: &Path) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 0x0000_0001;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
}

#[cfg(not(target_os = "windows"))]
fn open_shared(path: &Path) -> std::io::Result<File> {
    use std::os::unix::io::AsRawFd;
    let file = File::open(path)?;
    let taken = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) };
    if taken != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(file)
}

pub fn take_lock(path: &Path) -> std::io::Result<File> {
    open_locked(path, true)
}

// The lock on `path`, given only while the file locked is still the one at
// `path`. For a lock file whose folder a sweep may remove: flock locks the
// open file, and that file can leave the folder between the open and the
// lock.
fn take_lock_in_place(path: &Path, create: bool) -> std::io::Result<File> {
    let lock = open_locked(path, create)?;
    if !is_file_at(&lock, path) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "the lock file is no longer in its folder",
        ));
    }
    Ok(lock)
}

#[cfg(unix)]
fn is_file_at(file: &File, path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let (Ok(held), Ok(at_path)) = (file.metadata(), std::fs::symlink_metadata(path)) else {
        return false;
    };
    held.dev() == at_path.dev() && held.ino() == at_path.ino()
}

// Windows does not remove or replace a file that open_locked holds.
#[cfg(not(unix))]
fn is_file_at(_file: &File, _path: &Path) -> bool {
    true
}

// A missing lock file is not a live process, and this must not create one:
// checking would then turn every folder it looked at into one holding a lock.
pub fn is_locked(path: &Path) -> bool {
    if !path.exists() {
        return false;
    }
    open_locked(path, false).is_err()
}

// ---------------------------------------------------------------------------
// Instances
// ---------------------------------------------------------------------------

// <unix_millis>-<pid>: sorts by start time and stays unique when the OS reuses
// a pid.
fn parse_id(id: &str) -> Option<(u64, u32)> {
    let (millis, pid) = id.split_once('-')?;
    if millis.is_empty() || !millis.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if pid.is_empty() || !pid.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((millis.parse().ok()?, pid.parse().ok()?))
}

pub fn instance_dir(root: &Path, id: &str) -> PathBuf {
    root.join(INSTANCES_DIR).join(id)
}

pub struct Instance {
    pub id: String,
    pub dir: PathBuf,
    // Held for the whole life of the process: releasing it is what marks the
    // folder as a leftover.
    lock: Mutex<Option<File>>,
}

impl Instance {
    pub fn holds_lock(&self) -> bool {
        self.lock.lock().map(|lock| lock.is_some()).unwrap_or(false)
    }

    // Ends the instance on a normal exit. The lock goes first: on Windows a
    // folder cannot be removed while this process still holds a file in it.
    pub fn end(&self) {
        if let Ok(mut lock) = self.lock.lock() {
            lock.take();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub fn begin_instance(root: &Path, now_ms: u64, pid: u32) -> std::io::Result<Instance> {
    let id = format!("{}-{}", now_ms, pid);
    let dir = instance_dir(root, &id);
    std::fs::create_dir_all(&dir)?;
    let lock = take_lock(&dir.join(INSTANCE_LOCK))?;
    Ok(Instance {
        id,
        dir,
        lock: Mutex::new(Some(lock)),
    })
}

// Last resort when the lock cannot be taken: the folder still works, and the
// grace period keeps other instances from removing it for a day.
pub fn unlocked_instance(root: &Path, now_ms: u64, pid: u32) -> Instance {
    let id = format!("{}-{}", now_ms, pid);
    let dir = instance_dir(root, &id);
    let _ = std::fs::create_dir_all(&dir);
    Instance {
        id,
        dir,
        lock: Mutex::new(None),
    }
}

pub fn instance_alive(root: &Path, id: &str) -> bool {
    is_locked(&instance_dir(root, id).join(INSTANCE_LOCK))
}

// Removes the folders of instances that are gone. In doubt a folder stays: a
// leftover only takes disk space, removing a live one loses the document's
// images. `referenced` are the instances whose images a crashed document still
// needs to be recovered with.
pub fn sweep_dead_instances(
    root: &Path,
    now_ms: u64,
    referenced: &HashSet<String>,
    is_locked: impl Fn(&Path) -> bool,
) -> Vec<String> {
    let mut removed = Vec::new();
    let Ok(entries) = std::fs::read_dir(root.join(INSTANCES_DIR)) else {
        return removed;
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        // Only folders begin_instance makes.
        let Some((created_ms, _)) = parse_id(&name) else {
            continue;
        };
        if now_ms.saturating_sub(created_ms) < MIN_SWEEP_AGE_MS {
            continue;
        }
        let lock = dir.join(INSTANCE_LOCK);
        if !lock.exists() {
            if now_ms.saturating_sub(created_ms) < UNLOCKED_GRACE_MS {
                continue;
            }
        } else if is_locked(&lock) {
            continue;
        }
        if referenced.contains(&name) {
            continue;
        }
        if std::fs::remove_dir_all(&dir).is_ok() {
            removed.push(name);
        }
    }
    removed
}

// ---------------------------------------------------------------------------
// Shared font cache
// ---------------------------------------------------------------------------

// The version from tauri.conf.json, which every release bumps. The crate
// version in Cargo.toml never changes, so it cannot tell two releases apart.
static APP_VERSION: OnceLock<String> = OnceLock::new();

pub fn set_app_version(version: String) {
    store_version(&APP_VERSION, version);
}

// The version the font cache marker records: the one set at startup.
pub fn app_version() -> &'static str {
    stored_version(&APP_VERSION)
}

// Only the first call sets it: one process is one version.
fn store_version(cell: &OnceLock<String>, version: String) {
    let _ = cell.set(version);
}

fn stored_version(cell: &OnceLock<String>) -> &str {
    cell.get().map(String::as_str).unwrap_or(VERSION_UNSET)
}

// What the font scan read besides the app version: the bundled binaries
// folder (AllFonts.js holds absolute paths into it) and a fingerprint of each
// font folder x2t is given. Set once at startup; empty until then, as in tests.
static FONT_SOURCES: OnceLock<String> = OnceLock::new();

pub fn set_font_sources(sources: String) {
    let _ = FONT_SOURCES.set(sources);
}

// The marker a cache built by this process carries and a usable cache must
// match: another version, another install or a change in the font folders
// each make it differ, and the cache is rebuilt.
pub fn expected_marker() -> String {
    marker_text(app_version(), FONT_SOURCES.get().map(String::as_str).unwrap_or(""))
}

fn marker_text(version: &str, sources: &str) -> String {
    format!("{}\n{}", version, sources)
}

// One line for the binaries folder, one for the fallback fonts built into
// the app, then one per font folder. The folder limit is shared by all of them.
pub fn font_sources_text(binaries_dir: &Path, font_dirs: &[PathBuf]) -> String {
    let binaries = std::fs::canonicalize(binaries_dir).unwrap_or_else(|_| binaries_dir.to_path_buf());
    let mut text = format!("binaries\t{}\n", binaries.display());
    text.push_str(&format!("fallback\t{}\n", crate::x2t_task::fallback_fonts::fingerprint()));
    let mut budget = FINGERPRINT_MAX_DIRS;
    for dir in font_dirs {
        text.push_str(&font_dir_fingerprint(dir, &mut budget));
        text.push('\n');
    }
    text
}

// Fonts sit in subfolders (a package puts each family in its own), and adding
// or removing a file changes only the time of the folder that holds it. So
// the fingerprint walks folders, never files, and keeps the newest time and
// how many folders it saw. The walk is bounded for slow disks; when it stops
// early the line says so, and the same tree still gives the same line.
const FINGERPRINT_MAX_DEPTH: usize = 4;
const FINGERPRINT_MAX_DIRS: usize = 2000;

struct TreeScan {
    newest: u128,
    dirs: usize,
    truncated: bool,
}

fn font_dir_fingerprint(dir: &Path, budget: &mut usize) -> String {
    let Ok(meta) = std::fs::metadata(dir) else {
        return format!("{}\tmissing", dir.display());
    };
    let mut scan = TreeScan {
        newest: modified_nanos(&meta),
        dirs: 1,
        truncated: false,
    };
    let mut level = vec![dir.to_path_buf()];
    for _ in 0..FINGERPRINT_MAX_DEPTH {
        level = scan_level(&level, &mut scan, budget);
    }
    if level.iter().any(|deepest| !subfolders(deepest).is_empty()) {
        scan.truncated = true;
    }
    let mut line = format!("{}\t{}\t{}", dir.display(), scan.newest, scan.dirs);
    if scan.truncated {
        line.push_str("\ttruncated");
    }
    line
}

// Adds the folders one level below `parents` to the scan, within the budget,
// and returns them.
fn scan_level(parents: &[PathBuf], scan: &mut TreeScan, budget: &mut usize) -> Vec<PathBuf> {
    let mut next = Vec::new();
    for parent in parents {
        for (path, modified) in subfolders(parent) {
            if *budget == 0 {
                scan.truncated = true;
                return next;
            }
            *budget -= 1;
            scan.dirs += 1;
            scan.newest = scan.newest.max(modified);
            next.push(path);
        }
    }
    next
}

// Sorted by name, so a cut at the limit falls in the same place every time.
fn subfolders(dir: &Path) -> Vec<(PathBuf, u128)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<(PathBuf, u128)> = entries.flatten().filter_map(subfolder).collect();
    found.sort();
    found
}

// The entry's own type, so a link to a folder is not one.
fn subfolder(entry: std::fs::DirEntry) -> Option<(PathBuf, u128)> {
    let kind = entry.file_type().ok()?;
    if !kind.is_dir() {
        return None;
    }
    let meta = entry.metadata().ok()?;
    Some((entry.path(), modified_nanos(&meta)))
}

fn modified_nanos(meta: &std::fs::Metadata) -> u128 {
    let Ok(modified) = meta.modified() else {
        return 0;
    };
    modified
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0)
}

fn generations_dir(root: &Path) -> PathBuf {
    root.join(FONT_GENERATIONS_DIR)
}

// Sorted by name, last first. Generations whose marker matches were built from
// the same fonts and binaries, so the order does not change what is read: it
// only makes every instance pick the same one.
fn generation_folders(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(generations_dir(root)) else {
        return Vec::new();
    };
    let mut folders: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    folders.sort();
    folders.reverse();
    folders
}

// <instance id>-<attempt>: no other process or attempt uses the same name.
fn new_generation_dir(root: &Path, instance_id: &str) -> PathBuf {
    static ATTEMPTS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let attempt = ATTEMPTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    generations_dir(root).join(format!("{}-{}", instance_id, attempt))
}

// A complete generation, held for reading. Nothing writes into it once it is
// published, and no cleanup removes it while any process holds it.
pub struct FontGeneration {
    dir: PathBuf,
    _in_use: File,
}

impl FontGeneration {
    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

impl std::fmt::Debug for FontGeneration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("FontGeneration").field(&self.dir).finish()
    }
}

// The generation this version reads, held, or None when there is none.
pub fn current_font_generation(root: &Path) -> Option<FontGeneration> {
    adopt_generation(root, &expected_marker())
}

// The lock comes before the check: once it is held, no cleanup can unpublish
// the folder, so what the check saw stays true.
fn adopt_generation(root: &Path, expected: &str) -> Option<FontGeneration> {
    for dir in generation_folders(root) {
        let Ok(in_use) = open_shared(&dir.join(GENERATION_IN_USE)) else {
            continue;
        };
        if generation_ready(&dir, expected) {
            return Some(FontGeneration { dir, _in_use: in_use });
        }
    }
    None
}

// x2t's scan always writes both files and the PDF export uses both, so a
// generation missing either is incomplete; so is one that lost a fallback
// font its list names. One whose marker differs does not count either: the
// scan can change with the bundled x2t and fonts, and with the fonts installed.
fn generation_ready(dir: &Path, expected: &str) -> bool {
    let Ok(marker) = std::fs::read(dir.join(FONTS_MARKER)) else {
        return false;
    };
    if !marker_matches(&marker, expected) {
        return false;
    }
    if !is_nonempty(&dir.join("AllFonts.js")) {
        return false;
    }
    if !is_nonempty(&dir.join("font_selection.bin")) {
        return false;
    }
    if !crate::x2t_task::fallback_fonts::listed_are_present(dir) {
        return false;
    }
    !(cfg!(target_os = "windows") && has_extended_paths(dir))
}

// Markers written before they held a version say "generated", and those
// that held only the version have no sources: neither ever matches.
fn marker_matches(contents: &[u8], expected: &str) -> bool {
    contents == expected.as_bytes()
}

fn is_nonempty(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|metadata| metadata.len() > 0)
        .unwrap_or(false)
}

// Windows caches built from the \\?\ form of the bundled fonts folder list
// those fonts as /?/C:/... (AllFonts.js) and \\?\C:\... (font_selection.bin).
// The PDF export cannot open them and substitutes another font, so such a
// cache counts as missing and is rebuilt once.
fn has_extended_paths(fontdata: &Path) -> bool {
    let contains = |name: &str, needle: &[u8]| {
        std::fs::read(fontdata.join(name))
            .map(|bytes| bytes.windows(needle.len()).any(|window| window == needle))
            .unwrap_or(false)
    };
    contains("AllFonts.js", b"\"/?/") || contains("font_selection.bin", br"\\?\")
}

fn remove_file_if_present(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

// Fails when the folder is already there, so the generator never writes into
// a folder it did not make.
fn create_generation_dir(dir: &Path) -> std::io::Result<()> {
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::create_dir(dir)
}

// x2t writes straight into the generation's own folder, which never moves, so
// any path it records there stays valid. The lock is held before the marker
// is written: the generation is never published without a holder.
fn build_generation(
    dir: &Path,
    expected: &str,
    tag: &str,
    generate: impl FnOnce(&Path) -> bool,
) -> Option<FontGeneration> {
    if !generate(dir) {
        return None;
    }
    let in_use_path = dir.join(GENERATION_IN_USE);
    std::fs::write(&in_use_path, b"").ok()?;
    let in_use = open_shared(&in_use_path).ok()?;
    write_replacing(&dir.join(FONTS_MARKER), expected.as_bytes(), tag).ok()?;
    if !generation_ready(dir, expected) {
        return None;
    }
    Some(FontGeneration {
        dir: dir.to_path_buf(),
        _in_use: in_use,
    })
}

// Removes one generation unless a process holds it. The exclusive lock fails
// while any does; under it the marker goes, and from then on no process takes
// the folder, so the rest goes after the lock is let go (Windows cannot
// delete a file this process has open). A folder without the lock file was
// never published.
fn remove_generation(dir: &Path) -> bool {
    let in_use = dir.join(GENERATION_IN_USE);
    if in_use.exists() {
        let Ok(exclusive) = open_locked(&in_use, false) else {
            return false;
        };
        if remove_file_if_present(&dir.join(FONTS_MARKER)).is_err() {
            return false;
        }
        drop(exclusive);
    }
    std::fs::remove_dir_all(dir).is_ok()
}

// Only while holding fonts.lock: nobody else is generating, so a folder
// without its marker is what a generator that died left behind.
fn remove_unpublished_generations(root: &Path) {
    for dir in generation_folders(root) {
        if !dir.join(FONTS_MARKER).exists() {
            remove_generation(&dir);
        }
    }
}

// Only while holding fonts.lock. Every generation but `keep` that no process
// holds.
fn remove_unused_generations(root: &Path, keep: Option<&Path>) -> usize {
    let mut removed = 0;
    for dir in generation_folders(root) {
        if Some(dir.as_path()) == keep {
            continue;
        }
        if remove_generation(&dir) {
            removed += 1;
        }
    }
    removed
}

#[derive(Debug)]
pub enum FontCache {
    Ready(FontGeneration),
    Generated(FontGeneration),
    GeneratedByOther(FontGeneration),
    Failed,
    GaveUp,
}

// Builds a generation of the shared font cache if none matches this version.
// One instance generates at a time; one that starts meanwhile waits for that
// run instead of building the same, and after `timeout` goes on without it.
// `generate` writes into the folder it is handed and reports success.
pub fn ensure_font_cache(
    root: &Path,
    instance_id: &str,
    generate: impl FnOnce(&Path) -> bool,
    timeout: std::time::Duration,
    poll: std::time::Duration,
) -> FontCache {
    ensure_font_cache_for(root, &expected_marker(), instance_id, generate, timeout, poll)
}

fn ensure_font_cache_for(
    root: &Path,
    expected: &str,
    instance_id: &str,
    generate: impl FnOnce(&Path) -> bool,
    timeout: std::time::Duration,
    poll: std::time::Duration,
) -> FontCache {
    if let Some(generation) = adopt_generation(root, expected) {
        return FontCache::Ready(generation);
    }
    let started = std::time::Instant::now();
    let mut waited = false;
    let lock = loop {
        match take_lock(&root.join(FONTS_LOCK)) {
            Ok(lock) => break lock,
            Err(_) if started.elapsed() >= timeout => return FontCache::GaveUp,
            Err(_) => {
                waited = true;
                std::thread::sleep(poll);
            }
        }
    };
    if let Some(generation) = adopt_generation(root, expected) {
        return if waited {
            FontCache::GeneratedByOther(generation)
        } else {
            FontCache::Ready(generation)
        };
    }
    remove_unpublished_generations(root);
    let dir = new_generation_dir(root, instance_id);
    if create_generation_dir(&dir).is_err() {
        drop(lock);
        return FontCache::Failed;
    }
    let Some(generation) = build_generation(&dir, expected, instance_id, generate) else {
        // Earlier generations stay as they were, and so do their readers.
        let _ = std::fs::remove_dir_all(&dir);
        drop(lock);
        return FontCache::Failed;
    };
    remove_unused_generations(root, Some(generation.dir()));
    drop(lock);
    FontCache::Generated(generation)
}

// The generations in `root` that no process reads, except the one this
// version reads. Skipped while fonts.lock is taken: the start holding it
// cleans up once it has published.
pub fn remove_old_font_generations(root: &Path) -> usize {
    if generation_folders(root).is_empty() {
        return 0;
    }
    let Ok(lock) = take_lock(&root.join(FONTS_LOCK)) else {
        return 0;
    };
    let current = current_font_generation(root);
    let removed = remove_unused_generations(root, current.as_ref().map(FontGeneration::dir));
    drop(lock);
    removed
}

// Removes the cache earlier versions kept in `root`: fontdata/, the marker
// next to it and their staging folders. Those versions read it without a
// lock, so it stays while any other instance is alive in `temp_root`, which
// may be one of them, and while fonts.lock is taken, which they hold while
// building it; the next start removes it. fonts.lock itself stays: another
// start may already have it open.
pub fn remove_legacy_font_cache(root: &Path, temp_root: &Path, own_id: &str) -> bool {
    let has_marker = root.join(FONTS_MARKER).exists();
    if !has_marker && !root.join(LEGACY_FONTDATA_DIR).exists() {
        return false;
    }
    if another_instance_alive(temp_root, own_id) {
        return false;
    }
    let Ok(lock) = take_lock(&root.join(FONTS_LOCK)) else {
        return false;
    };
    let _ = std::fs::remove_file(root.join(FONTS_MARKER));
    let _ = std::fs::remove_dir_all(root.join(LEGACY_FONTDATA_DIR));
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with(LEGACY_STAGING_PREFIX) {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
    drop(lock);
    true
}

// The same check the sweep of dead instances uses: a taken instance.lock.
fn another_instance_alive(root: &Path, own_id: &str) -> bool {
    let Ok(entries) = std::fs::read_dir(root.join(INSTANCES_DIR)) else {
        return false;
    };
    for entry in entries.flatten() {
        if entry.file_name() == own_id {
            continue;
        }
        if is_locked(&entry.path().join(INSTANCE_LOCK)) {
            return true;
        }
    }
    false
}

// ---------------------------------------------------------------------------
// The file each instance has open
// ---------------------------------------------------------------------------

fn canonical_or_given(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

// Under Flatpak, a file outside the sandbox's filesystem permissions arrives
// through the document portal as <portal>/<doc-id>/<name>. The same file
// handed over twice can get two doc-ids, and each doc-id gives it its own
// inode number. xdg-desktop-portal 1.19.0 and later serve the file's host path
// in this extended attribute; 1.19.0 to 1.19.2 end it with a NUL.
#[cfg(target_os = "linux")]
const PORTAL_HOST_PATH: &std::ffi::CStr = c"user.document-portal.host-path";

// Where the document portal is mounted in this sandbox. None outside Flatpak.
#[cfg(target_os = "linux")]
fn document_portal() -> Option<PathBuf> {
    if !in_flatpak() {
        return None;
    }
    // Flatpak mounts the portal at /run/flatpak/doc and links this path to
    // it. Resolved, it is the prefix of the canonical paths of its files.
    let uid = unsafe { libc::getuid() };
    let link = PathBuf::from(format!("/run/user/{uid}/doc"));
    link.canonicalize().ok()
}

#[cfg(not(target_os = "linux"))]
fn document_portal() -> Option<PathBuf> {
    None
}

// The host path the portal serves for one of its files. None when it serves
// none: a portal older than 1.19.0, or an error.
#[cfg(target_os = "linux")]
fn portal_host_path(file: &Path) -> Option<PathBuf> {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let file = std::ffi::CString::new(file.as_os_str().as_bytes()).ok()?;
    let mut value = vec![0u8; libc::PATH_MAX as usize];
    let read = unsafe {
        libc::getxattr(
            file.as_ptr(),
            PORTAL_HOST_PATH.as_ptr(),
            value.as_mut_ptr().cast(),
            value.len(),
        )
    };
    if read <= 0 {
        return None;
    }
    value.truncate(read as usize);
    if value.last() == Some(&0) {
        value.pop();
    }
    if value.is_empty() {
        return None;
    }
    Some(PathBuf::from(std::ffi::OsString::from_vec(value)))
}

#[cfg(not(target_os = "linux"))]
fn portal_host_path(_file: &Path) -> Option<PathBuf> {
    None
}

// What two paths are compared by to tell whether they name one file: the
// canonical path, or for a file inside `portal` the host path the portal
// serves for it, when it serves one. None when the path does not resolve.
fn file_identity(path: &Path, portal: Option<&Path>) -> Option<PathBuf> {
    let canonical = path.canonicalize().ok()?;
    let Some(portal) = portal else {
        return Some(canonical);
    };
    if !canonical.starts_with(portal) {
        return Some(canonical);
    }
    Some(portal_host_path(&canonical).unwrap_or(canonical))
}

// file_identity with the document portal of this process, if it has one.
pub fn document_identity(path: &Path) -> Option<PathBuf> {
    file_identity(path, document_portal().as_deref())
}

pub fn publish_open_document(dir: &Path, document: Option<&Path>) -> std::io::Result<()> {
    let target = dir.join(OPEN_DOCUMENT);
    let Some(document) = document else {
        return match std::fs::remove_file(&target) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    };
    write_document_path(&target, document)
}

// Written whole and renamed into place, so a reader never sees half a path.
fn write_document_path(target: &Path, document: &Path) -> std::io::Result<()> {
    let canonical = canonical_or_given(document);
    let Some(text) = canonical.to_str() else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "the path is not valid Unicode",
        ));
    };
    write_replacing(target, text.as_bytes(), "write")
}

// The identity of the file another instance has written to `file`, taken
// again now. None when there is nothing readable or the file no longer exists.
fn published_document(file: &Path, portal: Option<&Path>) -> Option<PathBuf> {
    let text = std::fs::read_to_string(file).ok()?;
    if text.is_empty() {
        return None;
    }
    file_identity(Path::new(&text), portal)
}

// Whether an instance folder names `wanted` as the file it has open or the
// one it is opening or saving to.
fn names_document(instance: &Path, portal: Option<&Path>, wanted: &Path) -> bool {
    [OPEN_DOCUMENT, CLAIMED_DOCUMENT]
        .iter()
        .any(|name| published_document(&instance.join(name), portal).as_deref() == Some(wanted))
}

// Whether a live instance other than `own_id` has `document` open, or is
// opening or saving to it. Any doubt (an unreadable folder, a file that cannot
// be resolved) answers no: this check must never stop a file from opening
// because of an error.
pub fn open_in_another_instance(root: &Path, own_id: &str, document: &Path) -> bool {
    open_in_another_instance_with_portal(root, own_id, document, document_portal().as_deref())
}

fn open_in_another_instance_with_portal(
    root: &Path,
    own_id: &str,
    document: &Path,
    portal: Option<&Path>,
) -> bool {
    let Some(wanted) = file_identity(document, portal) else {
        return false;
    };
    let Ok(entries) = std::fs::read_dir(root.join(INSTANCES_DIR)) else {
        return false;
    };
    for entry in entries.flatten() {
        if entry.file_name() == own_id {
            continue;
        }
        let instance = entry.path();
        if !is_locked(&instance.join(INSTANCE_LOCK)) {
            continue;
        }
        if names_document(&instance, portal, &wanted) {
            return true;
        }
    }
    false
}

// The file an instance announced in its folder as the one it is opening or
// saving to. Dropping it removes the announcement; open-document is left as
// it was.
#[derive(Debug)]
pub struct DocumentClaim {
    // None when the announcement could not be written.
    file: Option<PathBuf>,
}

impl Drop for DocumentClaim {
    fn drop(&mut self) {
        if let Some(file) = &self.file {
            let _ = std::fs::remove_file(file);
        }
    }
}

// Announces `document` in the folder of instance `own_id`, then checks the
// other instances. None when another live instance has it open or announced:
// the announcement is withdrawn. Otherwise the caller converts, publishes
// open-document if that worked, and drops the claim.
//
// Announcing before checking means that of two instances doing this at once
// at least one sees the other, so they never both go on. documents.lock makes
// the two steps one for each instance: the second sees the first, the first
// does not see the second, and exactly one goes on. Without the lock both may
// give up, never both go on.
pub fn claim_document(root: &Path, own_id: &str, document: &Path) -> Option<DocumentClaim> {
    let lock = wait_for_documents_lock(root);
    let claim = announce_document(&instance_dir(root, own_id), document);
    if open_in_another_instance(root, own_id, document) {
        // Withdrawn before the lock goes, so no one checking later sees it.
        drop(claim);
        drop(lock);
        return None;
    }
    drop(lock);
    Some(claim)
}

// A failed write is an announcement nobody sees: the open or save goes on as
// it did before announcements existed.
fn announce_document(dir: &Path, document: &Path) -> DocumentClaim {
    let file = dir.join(CLAIMED_DOCUMENT);
    if write_document_path(&file, document).is_err() {
        return DocumentClaim { file: None };
    }
    DocumentClaim { file: Some(file) }
}

// None when the lock cannot be had in DOCUMENTS_LOCK_WAIT: an error, or an
// instance that does not let go. The caller goes on without it.
fn wait_for_documents_lock(root: &Path) -> Option<File> {
    let path = root.join(DOCUMENTS_LOCK);
    let started = std::time::Instant::now();
    loop {
        if let Ok(lock) = take_lock(&path) {
            return Some(lock);
        }
        if started.elapsed() >= DOCUMENTS_LOCK_WAIT {
            return None;
        }
        std::thread::sleep(DOCUMENTS_LOCK_POLL);
    }
}

fn write_replacing(path: &Path, bytes: &[u8], tag: &str) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("tmp-{}", tag));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

// ---------------------------------------------------------------------------
// Recovery images
// ---------------------------------------------------------------------------

// Where the images of a crashed document are. The recovery folder records the
// instance it was opened in; folders written before that existed point at
// the root's media/, where every instance used to keep them.
pub fn recovery_media_source(root: &Path, instance: Option<&str>) -> PathBuf {
    match instance.filter(|id| parse_id(id).is_some()) {
        Some(id) => instance_dir(root, id).join("media"),
        None => root.join("media"),
    }
}

// The images of a crashed document in the first of `roots` that has them:
// the instance that had it open may have run under another root than the one
// recovering it (see "Root"). None when no root has them.
pub fn find_recovery_media(roots: &[&Path], instance: Option<&str>) -> Option<PathBuf> {
    roots
        .iter()
        .map(|root| recovery_media_source(root, instance))
        .find(|media| media.is_dir())
}

// Copies, never moves: the source can belong to an instance of an older
// version that is still running.
pub fn copy_media(src: &Path, dest: &Path) -> std::io::Result<usize> {
    let entries = match std::fs::read_dir(src) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };
    std::fs::create_dir_all(dest)?;
    let mut copied = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            std::fs::copy(&path, dest.join(entry.file_name()))?;
            copied += 1;
        }
    }
    Ok(copied)
}

// ---------------------------------------------------------------------------
// Document images
// ---------------------------------------------------------------------------
//
// Every document an instance opens gets the next number, and the editor
// addresses its images as docmedia/<instance>/<number>/media/<name>. sdkjs
// copies an image only when its address is not under the open document's, so
// this is what makes a paste from another document bring that document's
// image instead of whatever this one holds under the same name.

const DOC_SEQ_FILE: &str = "doc.seq";
const PREVIOUS_DOCS_DIR: &str = "previous";

// Earlier documents of an instance whose images stay pasteable.
pub const PREVIOUS_DOCS_KEPT: u64 = 3;

pub fn doc_key(id: &str, seq: u64) -> String {
    format!("{}/{}", id, seq)
}

// What follows the scheme and host of an ascdesktop request: WebKitGTK and
// WKWebView send ascdesktop://<path>, at times with a localhost host, and
// WebView2 http://ascdesktop.localhost/<path>.
pub fn protocol_path(uri: &str) -> &str {
    let path = uri
        .strip_prefix("ascdesktop://")
        .or_else(|| uri.strip_prefix("ascdesktop:///"))
        .or_else(|| uri.strip_prefix("http://ascdesktop.localhost/"))
        .or_else(|| uri.strip_prefix("https://ascdesktop.localhost/"))
        .unwrap_or("");
    path.strip_prefix("localhost/").unwrap_or(path)
}

// The bridge asks for ascdesktop://doc-key. WebKit reads doc-key as the host
// and hands the request over as ascdesktop://doc-key/, empty path made "/".
pub fn is_doc_key_path(path: &str) -> bool {
    path == "doc-key" || path == "doc-key/"
}

// Tells other instances which document the media/ of this one belongs to.
pub fn write_doc_seq(dir: &Path, seq: u64) -> std::io::Result<()> {
    write_replacing(&dir.join(DOC_SEQ_FILE), seq.to_string().as_bytes(), "seq")
}

pub fn read_doc_seq(dir: &Path) -> Option<u64> {
    std::fs::read_to_string(dir.join(DOC_SEQ_FILE))
        .ok()?
        .trim()
        .parse()
        .ok()
}

pub fn previous_media_dir(dir: &Path, seq: u64) -> PathBuf {
    dir.join(PREVIOUS_DOCS_DIR).join(seq.to_string()).join("media")
}

// Ok(false) for a folder that is missing or empty. A folder that cannot be
// listed is not known to be empty, so that is an error, not false.
fn has_entries(dir: &Path) -> std::io::Result<bool> {
    match std::fs::read_dir(dir) {
        Ok(mut entries) => Ok(entries.next().is_some()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

#[derive(Debug, PartialEq)]
pub enum OutgoingImages {
    None,
    Kept,
    // Could not be moved aside, so they were removed as before; a later paste
    // from that document finds nothing.
    Dropped(String),
}

pub fn begin_document(dir: &Path, old_seq: u64, new_seq: u64) -> Result<OutgoingImages, String> {
    begin_document_with(
        dir,
        old_seq,
        new_seq,
        |from, to| std::fs::rename(from, to),
        |path| std::fs::remove_dir_all(path),
    )
}

// The instance is replacing its document: the outgoing one's images leave
// media/ before the next document's arrive. Order matters to an instance
// reading them meanwhile (read_document_image): they reach previous/<old>/ before
// the number moves on, and the new document only writes after it has.
// Err means media/ still holds some of them, and opening another document on
// top would mix two documents' images under the same names.
pub fn begin_document_with(
    dir: &Path,
    old_seq: u64,
    new_seq: u64,
    rename: impl Fn(&Path, &Path) -> std::io::Result<()>,
    remove: impl Fn(&Path) -> std::io::Result<()>,
) -> Result<OutgoingImages, String> {
    let media = dir.join("media");
    let mut outcome = OutgoingImages::None;
    // One that cannot be listed may still hold images: try to move it too.
    if !matches!(has_entries(&media), Ok(false)) {
        let dest = previous_media_dir(dir, old_seq);
        let mut last_error = String::new();
        let mut moved = false;
        match dest.parent().map(std::fs::create_dir_all) {
            Some(Ok(())) => {
                // Windows refuses while a file inside is open; that is brief.
                for attempt in 0..3 {
                    if attempt > 0 {
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                    match rename(&media, &dest) {
                        Ok(()) => {
                            moved = true;
                            break;
                        }
                        Err(e) => last_error = e.to_string(),
                    }
                }
            }
            Some(Err(e)) => last_error = e.to_string(),
            None => last_error = "no parent folder".to_string(),
        }
        outcome = if moved {
            OutgoingImages::Kept
        } else {
            let _ = remove(&media);
            OutgoingImages::Dropped(last_error)
        };
    }
    match has_entries(&media) {
        Ok(false) => {}
        Ok(true) => {
            return Err(format!(
                "the previous document's images could not be cleared from {}",
                media.display()
            ))
        }
        Err(e) => {
            return Err(format!(
                "cannot tell whether {} still holds the previous document's images: {}",
                media.display(),
                e
            ))
        }
    }
    write_doc_seq(dir, new_seq).map_err(|e| format!("cannot record the open document: {}", e))?;
    prune_previous(dir, new_seq, PREVIOUS_DOCS_KEPT);
    Ok(outcome)
}

pub fn prune_previous(dir: &Path, current_seq: u64, keep: u64) -> Vec<u64> {
    let mut removed = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir.join(PREVIOUS_DOCS_DIR)) else {
        return removed;
    };
    for entry in entries.flatten() {
        let Some(seq) = entry.file_name().to_str().and_then(|name| name.parse::<u64>().ok()) else {
            continue;
        };
        if seq.saturating_add(keep) < current_seq && std::fs::remove_dir_all(entry.path()).is_ok() {
            removed.push(seq);
        }
    }
    removed
}

#[derive(Debug, PartialEq, Clone)]
pub struct MediaRef {
    pub instance: String,
    pub seq: u64,
    pub name: String,
}

// One path component that stays inside media/.
fn is_plain_name(name: &str) -> bool {
    let separator = |c: char| c == '/' || c == '\\' || c == '\0' || (cfg!(windows) && c == ':');
    !name.is_empty() && name != "." && name != ".." && !name.contains(separator)
}

// `path` is percent-decoded. sdkjs sometimes appends a full image address to
// the document's, so the last docmedia/ is the one that names the image.
pub fn parse_media_path(path: &str) -> Option<MediaRef> {
    let start = path.rfind("docmedia/")? + "docmedia/".len();
    let rest = path[start..].replace("media/media/", "media/");
    let mut parts = rest.splitn(4, '/');
    let instance = parts.next()?;
    let seq = parts.next()?;
    let media = parts.next()?;
    let name = parts.next()?;
    if media != "media" || parse_id(instance).is_none() || !is_plain_name(name) {
        return None;
    }
    if seq.is_empty() || !seq.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(MediaRef {
        instance: instance.to_string(),
        seq: seq.parse().ok()?,
        name: name.to_string(),
    })
}

pub struct OpenDocument<'a> {
    pub root: &'a Path,
    pub id: &'a str,
    pub dir: &'a Path,
    pub seq: u64,
}

// What docmedia/ serves: only the open document's images. Any other address
// is not found, so the screen never shows an image the file will not keep.
pub fn serve_media_path(doc: &OpenDocument, path: &str) -> Option<PathBuf> {
    let image = parse_media_path(path)?;
    (image.instance == doc.id && image.seq == doc.seq).then(|| doc.dir.join("media").join(image.name))
}

// The bytes behind an image address of any instance and document, or None when
// they are gone. `between_reads` lets tests switch documents mid-read.
pub fn read_document_image(root: &Path, image: &MediaRef, between_reads: impl Fn()) -> Option<Vec<u8>> {
    let dir = instance_dir(root, &image.instance);
    if read_doc_seq(&dir) == Some(image.seq) {
        if let Ok(bytes) = std::fs::read(dir.join("media").join(&image.name)) {
            between_reads();
            // A switch in between may have put the next document's file under
            // this name: only a number that did not move proves these bytes.
            if read_doc_seq(&dir) == Some(image.seq) {
                return Some(bytes);
            }
        }
    }
    std::fs::read(previous_media_dir(&dir, image.seq).join(&image.name)).ok()
}

// Brings the image at `url` into the open document's media/ and returns the
// name to reference it by. None when its source is gone: the caller must leave
// the image missing rather than fall back to a same-named one of its own.
pub fn import_media(
    doc: &OpenDocument,
    url: &str,
    stage: impl FnOnce(&Path, &str, &[u8]) -> Option<String>,
) -> Option<String> {
    let image = parse_media_path(url)?;
    if image.instance == doc.id && image.seq == doc.seq {
        let own = doc.dir.join("media").join(&image.name);
        return own.is_file().then(|| image.name);
    }
    let bytes = read_document_image(doc.root, &image, || {})?;
    let media = doc.dir.join("media");
    std::fs::create_dir_all(&media).ok()?;
    stage(&media, &image.name, &bytes)
}

// ---------------------------------------------------------------------------
// Logs
// ---------------------------------------------------------------------------

static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();

pub fn log_path(root: &Path, id: &str) -> PathBuf {
    root.join(format!("{}{}{}", LOG_PREFIX, id, LOG_SUFFIX))
}

fn log_id(name: &str) -> Option<String> {
    let id = name.strip_prefix(LOG_PREFIX)?.strip_suffix(LOG_SUFFIX)?;
    parse_id(id).map(|_| id.to_string())
}

// Each instance writes its own file: a shared one was emptied by every start
// and then written by every process at once.
pub fn start_log(root: &Path, id: &str, first_line: &str) -> PathBuf {
    let path = log_path(root, id);
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(file, "{}", first_line);
    }
    let _ = LOG_PATH.set(path.clone());
    path
}

pub fn append_log(line: &str) {
    let Some(path) = LOG_PATH.get() else {
        return;
    };
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "{}", line);
    }
}

// Keeps the logs of live instances and the newest `keep` of the dead ones, so
// a crash can still be read after the next start. Any other file in the root
// is left alone.
pub fn prune_logs(root: &Path, keep: usize, is_alive: impl Fn(&str) -> bool) -> Vec<String> {
    let mut dead: Vec<String> = std::fs::read_dir(root)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| log_id(&entry.file_name().to_string_lossy()))
                .filter(|id| !is_alive(id))
                .collect()
        })
        .unwrap_or_default();
    dead.sort_by_key(|id| std::cmp::Reverse(parse_id(id)));
    let mut removed = Vec::new();
    for id in dead.into_iter().skip(keep) {
        if std::fs::remove_file(log_path(root, &id)).is_ok() {
            removed.push(id);
        }
    }
    removed
}

// ---------------------------------------------------------------------------
// Root
// ---------------------------------------------------------------------------

pub struct RootChoice {
    pub path: PathBuf,
    // Why the preferred folder was not used, for the log.
    pub note: Option<String>,
    // Why the folder first in line is where it is, for the log. None when
    // the order is the usual one.
    pub why: Option<&'static str>,
    // The other folders a root of this user can be: where an instance of an
    // earlier version, or of a start that could not use the cache, has its
    // folder. Looked into and swept (is_usable_root), never written by this
    // instance.
    pub others: Vec<PathBuf>,
}

// The folder of the root inside the app's cache folder.
const CACHE_ROOT_DIR: &str = "tmp";

// %TEMP% and %LOCALAPPDATA% are already per user on Windows. Storage Sense
// can delete the user's temporary files that are not in use, and the files
// of an open document are not held open, so the root is in the app's cache
// folder; %TEMP% is where earlier versions had it. A Store package uses its
// own temporary folder instead.
#[cfg(target_os = "windows")]
pub fn temp_root(identifier: &str) -> Result<RootChoice, String> {
    let system_temp = std::env::temp_dir();
    if let Some(temp_state) = crate::packaged::temp_state_dir() {
        return Ok(packaged_temp_root(&temp_state, &system_temp, |dir| {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())
        }));
    }
    let in_temp = system_temp.join("euro-office-lite");
    let in_cache = user_cache_dir().map(|cache| cache.join(identifier).join(CACHE_ROOT_DIR));
    Ok(choose_plain_root(&in_temp, in_cache.as_deref(), ensure_cache_dir))
}

// The root of a Store package: a folder in the package's TempState, which a
// viewer outside the package can open. When that cannot be made, one in %TEMP%
// that the installer version never uses.
#[cfg(any(target_os = "windows", test))]
pub fn packaged_temp_root(
    temp_state: &Path,
    system_temp: &Path,
    ensure: impl Fn(&Path) -> Result<(), String>,
) -> RootChoice {
    let preferred = temp_state.join("euro-office-lite");
    let fallback = system_temp.join("euro-office-lite-store");
    match ensure(&preferred) {
        Ok(()) => plain_root(&preferred, Some(&fallback)),
        Err(reason) => {
            let mut choice = plain_root(&fallback, Some(&preferred));
            choice.note = Some(format!("{}: {}", preferred.display(), reason));
            choice
        }
    }
}

// temp_root on Windows apart from the environment. The cache comes first
// unless an instance of any version is alive in %TEMP%: instances only see
// each other's open files in the root they share. A cache folder that cannot
// be used leaves the root in %TEMP%, as before.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn choose_plain_root(
    in_temp: &Path,
    in_cache: Option<&Path>,
    ensure: impl Fn(&Path) -> Result<(), String>,
) -> RootChoice {
    let Some(in_cache) = in_cache else {
        return plain_root(in_temp, None);
    };
    if has_live_instance(in_temp) {
        let mut choice = plain_root(in_temp, Some(in_cache));
        choice.why = Some(WHY_IN_USE);
        return choice;
    }
    match ensure(in_cache) {
        Ok(()) => plain_root(in_cache, Some(in_temp)),
        Err(reason) => {
            let mut choice = plain_root(in_temp, Some(in_cache));
            choice.note = Some(format!("{}: {}", in_cache.display(), reason));
            choice
        }
    }
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn plain_root(path: &Path, other: Option<&Path>) -> RootChoice {
    RootChoice {
        path: path.to_path_buf(),
        note: None,
        why: None,
        others: other.map(Path::to_path_buf).into_iter().collect(),
    }
}

// On Linux and macOS the root is a private folder in the app's cache folder
// in the user's home, next to the font cache. The system's temp folder is
// where earlier versions had it: systemd-tmpfiles and the daily cleanup of
// macOS delete from there what has not been used for some days, also under a
// running app, and a restart can empty it. That folder, one per user, is
// still next in line when the cache cannot be had, and comes first while an
// instance is alive in it (first_choice). After that, a folder made new for
// this start: first in the cache folder, then in the temp folder. Err when
// none can be had.
#[cfg(unix)]
pub fn temp_root(identifier: &str) -> Result<RootChoice, String> {
    let uid = unsafe { libc::getuid() };
    #[cfg(target_os = "macos")]
    let shared_tmp = PathBuf::from("/tmp");
    #[cfg(not(target_os = "macos"))]
    let shared_tmp = std::env::temp_dir();

    let app_cache = user_cache_dir().map(|cache| cache.join(identifier));
    let counter = std::sync::atomic::AtomicU32::new(0);
    choose_temp_root(&shared_tmp, uid, app_cache.as_deref(), || {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        format!(
            "euro-office-lite-{}-{}-{}-{}",
            uid,
            std::process::id(),
            nanos,
            counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        )
    })
}

// temp_root apart from the environment, so tests can run it on folders of
// their own.
#[cfg(unix)]
fn choose_temp_root(
    shared_tmp: &Path,
    uid: u32,
    app_cache: Option<&Path>,
    fresh_name: impl Fn() -> String,
) -> Result<RootChoice, String> {
    let in_tmp = tmp_root_in(shared_tmp, uid);
    let first = first_choice(|| tmp_root_in_use(&in_tmp, uid));
    let roots = root_candidates(shared_tmp, uid, app_cache, first);
    let mut choice = choose_root(&roots.candidates, &roots.fresh_in, uid, fresh_name)?;
    if roots.candidates.first() == Some(&choice.path) {
        choice.why = roots.why_first;
    }
    choice.others = candidates_not_chosen(&roots.candidates, &choice.path);
    Ok(choice)
}

#[cfg_attr(target_os = "windows", allow(dead_code))]
fn candidates_not_chosen(candidates: &[PathBuf], chosen: &Path) -> Vec<PathBuf> {
    candidates
        .iter()
        .filter(|candidate| candidate.as_path() != chosen)
        .cloned()
        .collect()
}

#[cfg_attr(target_os = "windows", allow(dead_code))]
fn tmp_root_in(shared_tmp: &Path, uid: u32) -> PathBuf {
    shared_tmp.join(format!("euro-office-lite-{}", uid))
}

// Which folder goes first in line.
#[cfg_attr(target_os = "windows", allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq)]
enum FirstChoice {
    // While an instance is alive in the temp folder.
    TempFolderInUse,
    // With none alive there.
    AppCache,
}

// The cache comes first: nothing but the app removes files from it, and it
// is still there after a restart, when recovering a crashed document needs
// that instance's folder. While an instance of any version is alive in the
// temp folder, the new one joins it instead: instances only see each other's
// open files and images in the root they share.
#[cfg_attr(target_os = "windows", allow(dead_code))]
fn first_choice(tmp_root_in_use: impl FnOnce() -> bool) -> FirstChoice {
    if tmp_root_in_use() {
        return FirstChoice::TempFolderInUse;
    }
    FirstChoice::AppCache
}

// What temp_root tries: each of `candidates` in order, then a folder made new
// in one of `fresh_in`. `why_first` explains the first candidate, for the log.
#[cfg_attr(target_os = "windows", allow(dead_code))]
struct RootCandidates {
    candidates: Vec<PathBuf>,
    fresh_in: Vec<PathBuf>,
    why_first: Option<&'static str>,
}

const WHY_IN_USE: &str = "a live instance is there";

// `app_cache` is the app's folder in the user's cache, None when there is no
// cache folder: then the temp folder is the only one. The temp folder stays
// behind the cache, so the app still starts when the cache cannot be used.
#[cfg_attr(target_os = "windows", allow(dead_code))]
fn root_candidates(
    shared_tmp: &Path,
    uid: u32,
    app_cache: Option<&Path>,
    first: FirstChoice,
) -> RootCandidates {
    let in_tmp = tmp_root_in(shared_tmp, uid);
    let Some(app_cache) = app_cache else {
        return RootCandidates {
            candidates: vec![in_tmp],
            fresh_in: vec![shared_tmp.to_path_buf()],
            why_first: None,
        };
    };
    let in_cache = app_cache.join(CACHE_ROOT_DIR);
    let fresh_in = vec![app_cache.to_path_buf(), shared_tmp.to_path_buf()];
    if first == FirstChoice::AppCache {
        return RootCandidates {
            candidates: vec![in_cache, in_tmp],
            fresh_in,
            why_first: None,
        };
    }
    RootCandidates {
        candidates: vec![in_tmp, in_cache],
        fresh_in,
        why_first: Some(WHY_IN_USE),
    }
}

// Only a folder temp_root would take is looked into.
#[cfg(unix)]
fn tmp_root_in_use(root: &Path, uid: u32) -> bool {
    if check_private_dir(root, uid).is_err() {
        return false;
    }
    has_live_instance(root)
}

// Whether a root this instance does not live in may be looked into and
// swept: the checks temp_root makes of it, without creating anything.
#[cfg(unix)]
pub fn is_usable_root(root: &Path) -> bool {
    check_private_dir(root, unsafe { libc::getuid() }).is_ok()
}

#[cfg(target_os = "windows")]
pub fn is_usable_root(root: &Path) -> bool {
    is_plain_dir(root)
}

// Whether an instance of any version holds its lock in `root`: the check
// instance_alive makes. It only looks, so where no one is, nothing is created
// or left behind.
fn has_live_instance(root: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(root.join(INSTANCES_DIR)) else {
        return false;
    };
    entries
        .flatten()
        .any(|entry| is_locked(&entry.path().join(INSTANCE_LOCK)))
}

// Flatpak creates this file at the root of every sandbox it starts. The file
// is checked rather than FLATPAK_ID: only Flatpak puts it there, while a
// variable comes with whatever environment the app was started from.
#[cfg(unix)]
const FLATPAK_INFO: &str = "/.flatpak-info";

#[cfg(unix)]
fn in_flatpak() -> bool {
    is_flatpak_sandbox(Path::new(FLATPAK_INFO))
}

// Apart from the real path, so tests can point it at a folder of their own.
#[cfg_attr(target_os = "windows", allow(dead_code))]
fn is_flatpak_sandbox(info_file: &Path) -> bool {
    info_file.exists()
}

// Where Tauri's app_cache_dir lives, worked out before Tauri is up.
#[cfg(target_os = "macos")]
fn user_cache_dir() -> Option<PathBuf> {
    macos_cache_dir(std::env::var_os("HOME"))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn user_cache_dir() -> Option<PathBuf> {
    linux_cache_dir(std::env::var_os("XDG_CACHE_HOME"), std::env::var_os("HOME"))
}

#[cfg(target_os = "windows")]
fn user_cache_dir() -> Option<PathBuf> {
    windows_cache_dir(std::env::var_os("LOCALAPPDATA"))
}

// The rules per platform, apart from the environment so every platform's can
// be tested anywhere. Inside the Flatpak XDG_CACHE_HOME is the sandbox's own
// cache folder.
#[cfg_attr(any(target_os = "macos", target_os = "windows"), allow(dead_code))]
fn linux_cache_dir(
    xdg_cache_home: Option<std::ffi::OsString>,
    home: Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    let xdg = xdg_cache_home.map(PathBuf::from);
    if let Some(xdg) = xdg.filter(|xdg| xdg.is_absolute()) {
        return Some(xdg);
    }
    let home = home.filter(|home| !home.is_empty())?;
    Some(PathBuf::from(home).join(".cache"))
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn macos_cache_dir(home: Option<std::ffi::OsString>) -> Option<PathBuf> {
    let home = home.filter(|home| !home.is_empty())?;
    Some(PathBuf::from(home).join("Library/Caches"))
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn windows_cache_dir(local_app_data: Option<std::ffi::OsString>) -> Option<PathBuf> {
    let dir = local_app_data.filter(|dir| !dir.is_empty())?;
    Some(PathBuf::from(dir))
}

// ---------------------------------------------------------------------------
// Read copies in the user's cache
// ---------------------------------------------------------------------------

const READ_COPIES_DIR: &str = "read-copies";
// Held by an instance in its folder for read copies while it runs.
const READ_COPIES_LOCK: &str = "instance.lock";

// Where an instance puts the copy x2t reads when the temp root has no room for
// it (converter::choose_copy_dir): one folder per instance, named by its id.
pub fn read_copies_root(identifier: &str) -> Option<PathBuf> {
    Some(user_cache_dir()?.join(identifier).join(READ_COPIES_DIR))
}

// An instance's folder for read copies: <root>/<instance id>, made on first
// use. From then on the instance holds the lock in it, and sweep_read_copies
// leaves the folder alone.
pub struct ReadCopies {
    dir: PathBuf,
    // Only Unix makes the folder (make_private).
    #[cfg_attr(not(unix), allow(dead_code))]
    lock: Mutex<Option<File>>,
}

impl ReadCopies {
    pub fn new(root: &Path, instance_id: &str) -> ReadCopies {
        ReadCopies {
            dir: root.join(instance_id),
            lock: Mutex::new(None),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    // Makes `dir` private to the user (0700): the instance's folder, or a
    // folder directly inside it. The instance's folder is made and locked
    // first, so it never gets the permissions create_dir_all gives a parent
    // and nothing is written in it without the lock.
    #[cfg(unix)]
    pub fn make_private(&self, dir: &Path) -> Result<(), String> {
        let is_instance_dir = dir == self.dir;
        if !is_instance_dir && dir.parent() != Some(self.dir.as_path()) {
            return Err(format!("{} is not a folder of this instance", dir.display()));
        }
        let uid = unsafe { libc::getuid() };
        self.claim(uid)?;
        if is_instance_dir {
            return Ok(());
        }
        ensure_private_dir(dir, uid)
    }

    // ensure_private_dir is Unix only.
    #[cfg(not(unix))]
    pub fn make_private(&self, _dir: &Path) -> Result<(), String> {
        Err("no private folder on this platform".to_string())
    }

    // Err when the lock cannot be taken: the folder is then not used.
    #[cfg(unix)]
    fn claim(&self, uid: u32) -> Result<(), String> {
        let mut held = self.lock.lock().map_err(|e| e.to_string())?;
        ensure_private_dir(&self.dir, uid)?;
        let lock_path = self.dir.join(READ_COPIES_LOCK);
        if held.as_ref().is_some_and(|lock| is_file_at(lock, &lock_path)) {
            return Ok(());
        }
        // No lock yet, or one on a file that left the folder when the folder
        // was removed and made again.
        held.take();
        let lock = take_lock_in_place(&lock_path, true)
            .map_err(|e| format!("{}: {}", lock_path.display(), e))?;
        *held = Some(lock);
        Ok(())
    }
}

// Removes the folders of instances that are gone. The cache is shared by
// instances under any temp root, so an instance is gone only when the lock
// in its folder can be taken. A folder stays when its lock is held, is
// missing or cannot be opened.
pub fn sweep_read_copies(read_copies: &Path) -> Vec<String> {
    sweep_read_copies_with(read_copies, |lock| take_lock_in_place(lock, false))
}

pub fn sweep_read_copies_with(
    read_copies: &Path,
    take_lock: impl Fn(&Path) -> std::io::Result<File>,
) -> Vec<String> {
    let mut removed = Vec::new();
    let Ok(entries) = std::fs::read_dir(read_copies) else {
        return removed;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if parse_id(&name).is_none() {
            continue;
        }
        let dir = entry.path();
        // Held until the folder is gone, so its instance cannot claim it
        // halfway.
        let Ok(_lock) = take_lock(&dir.join(READ_COPIES_LOCK)) else {
            continue;
        };
        if std::fs::remove_dir_all(&dir).is_ok() {
            removed.push(name);
        }
    }
    removed
}

// ---------------------------------------------------------------------------
// Font cache root
// ---------------------------------------------------------------------------

const FONT_ROOT_DIR: &str = "fonts";

// The font cache outlives the temp folder, which some systems empty on every
// boot, so it goes in the user's cache folder.
pub fn font_cache_path(user_cache: &Path, identifier: &str) -> PathBuf {
    user_cache.join(identifier).join(FONT_ROOT_DIR)
}

// Where the font cache goes. AllFonts.js decides which absolute paths the
// abs/ protocol serves, so the folder must be private to this user; when the
// cache folder is missing or fails that check, the cache stays in the temp
// root as before, so the app never runs without one.
pub fn font_root(identifier: &str, temp_root: &Path) -> RootChoice {
    let Some(user_cache) = user_cache_dir() else {
        return font_root_fallback(temp_root, "no user cache folder".to_string());
    };
    let preferred = font_cache_path(&user_cache, identifier);
    choose_font_root(&preferred, temp_root, ensure_cache_dir)
}

pub fn choose_font_root(
    preferred: &Path,
    temp_root: &Path,
    ensure: impl Fn(&Path) -> Result<(), String>,
) -> RootChoice {
    match ensure(preferred) {
        Ok(()) => RootChoice {
            path: preferred.to_path_buf(),
            note: None,
            why: None,
            others: Vec::new(),
        },
        Err(reason) => font_root_fallback(temp_root, format!("{}: {}", preferred.display(), reason)),
    }
}

fn font_root_fallback(temp_root: &Path, reason: String) -> RootChoice {
    RootChoice {
        path: temp_root.to_path_buf(),
        note: Some(reason),
        why: None,
        others: Vec::new(),
    }
}

// A folder of the app in the user's cache: the font cache, or the root.
#[cfg(unix)]
fn ensure_cache_dir(path: &Path) -> Result<(), String> {
    ensure_private_dir(path, unsafe { libc::getuid() })
}

// %LOCALAPPDATA% is already private to the user; what is checked is that the
// folder is a real one and not a link to somewhere else.
#[cfg(target_os = "windows")]
fn ensure_cache_dir(path: &Path) -> Result<(), String> {
    std::fs::create_dir_all(path).map_err(|e| e.to_string())?;
    if !is_plain_dir(path) {
        return Err("not a plain folder".to_string());
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn is_plain_dir(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    !meta.file_type().is_symlink() && meta.is_dir()
}

// Names tried per folder before moving on to the next one.
#[cfg(unix)]
const FRESH_TRIES: usize = 10;

// The first candidate that is, or can be made, a private folder of this user;
// failing that, a folder created new under one of `fresh_in`. Only a folder
// this call created itself can be a new one, so nothing that already existed
// under that name is taken, and every path returned has passed the checks.
#[cfg(unix)]
pub fn choose_root(
    candidates: &[PathBuf],
    fresh_in: &[PathBuf],
    uid: u32,
    fresh_name: impl Fn() -> String,
) -> Result<RootChoice, String> {
    let mut reasons = Vec::new();
    for candidate in candidates {
        match ensure_private_dir(candidate, uid) {
            Ok(()) => {
                return Ok(RootChoice {
                    path: candidate.clone(),
                    note: (!reasons.is_empty()).then(|| reasons.join("; ")),
                    why: None,
                    others: Vec::new(),
                })
            }
            Err(reason) => reasons.push(format!("{}: {}", candidate.display(), reason)),
        }
    }
    for parent in fresh_in {
        if !parent.exists() && std::fs::create_dir_all(parent).is_err() {
            reasons.push(format!("{}: cannot be created", parent.display()));
            continue;
        }
        let mut last_error = String::new();
        for _ in 0..FRESH_TRIES {
            let path = parent.join(fresh_name());
            let made = create_private_dir(&path)
                .map_err(|e| e.to_string())
                .and_then(|()| check_private_dir(&path, uid));
            match made {
                Ok(()) => {
                    reasons.push(format!("using a new folder in {}", parent.display()));
                    return Ok(RootChoice {
                        path,
                        note: Some(reasons.join("; ")),
                        why: None,
                        others: Vec::new(),
                    });
                }
                Err(reason) => last_error = reason,
            }
        }
        reasons.push(format!(
            "{}: no new folder could be made ({})",
            parent.display(),
            last_error
        ));
    }
    Err(reasons.join("; "))
}

#[cfg(unix)]
fn create_private_dir(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().mode(0o700).create(path)
}

// Creates the folder private (0700) if it is missing, then checks what is
// actually there.
#[cfg(unix)]
pub fn ensure_private_dir(path: &Path, uid: u32) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.exists() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    match create_private_dir(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.to_string()),
    }
    check_private_dir(path, uid)
}

// Looks at the folder without following links: a real directory, owned by
// `uid`, with no access for group or others.
#[cfg(unix)]
fn check_private_dir(path: &Path, uid: u32) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !meta.file_type().is_dir() {
        return Err("not a plain folder".to_string());
    }
    if meta.uid() != uid {
        return Err(format!("owned by uid {}", meta.uid()));
    }
    if meta.mode() & 0o077 != 0 {
        return Err(format!("permissions {:o}", meta.mode() & 0o777));
    }
    Ok(())
}

#[cfg(test)]
#[path = "temp_layout_tests.rs"]
mod tests;
