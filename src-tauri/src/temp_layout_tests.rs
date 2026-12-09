use super::*;
use std::sync::atomic::{AtomicU32, Ordering};

static COUNTER: AtomicU32 = AtomicU32::new(0);

fn scratch_root() -> PathBuf {
    let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "eo-temp-layout-test-{}-{}",
        std::process::id(),
        unique
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

// What opening a document does to the instance's folder, with x2t's output
// faked: the previous document's files go, then Editor.bin and the media/ x2t
// writes next to it.
fn simulate_open(dir: &Path, doc: &[u8], image: &[u8]) {
    std::fs::create_dir_all(dir).unwrap();
    for sub in ["media", "insert_tmp", "downloads", "docx_unpacked"] {
        let _ = std::fs::remove_dir_all(dir.join(sub));
    }
    let _ = std::fs::remove_file(dir.join("Editor.bin"));
    std::fs::create_dir_all(dir.join("media")).unwrap();
    std::fs::write(dir.join("media/image1.png"), image).unwrap();
    std::fs::write(dir.join("Editor.bin"), doc).unwrap();
}

// --- one folder per instance ---------------------------------------------------

// Save As writes Editor.bin, waits for the dialog, then converts whatever is
// there. Another instance opening a document meanwhile must not change it.
#[test]
fn save_as_converts_its_own_document_when_another_instance_opens_meanwhile() {
    let root = scratch_root();
    let a = begin_instance(&root, 1_000, 1).unwrap();
    let b = begin_instance(&root, 1_000, 2).unwrap();
    simulate_open(&a.dir, b"doc A", b"image A");

    std::fs::write(a.dir.join("Editor.bin"), b"doc A edited").unwrap();
    simulate_open(&b.dir, b"doc B", b"image B");

    assert_eq!(std::fs::read(a.dir.join("Editor.bin")).unwrap(), b"doc A edited");
    let _ = std::fs::remove_dir_all(&root);
}

// x2t resolves the images of a save from the media/ next to Editor.bin.
#[test]
fn another_instance_opening_keeps_this_instances_images() {
    let root = scratch_root();
    let a = begin_instance(&root, 1_000, 1).unwrap();
    let b = begin_instance(&root, 1_000, 2).unwrap();
    simulate_open(&a.dir, b"doc A", b"image A");
    simulate_open(&b.dir, b"doc B", b"image B");

    assert_eq!(std::fs::read(a.dir.join("media/image1.png")).unwrap(), b"image A");
    let _ = std::fs::remove_dir_all(&root);
}

// x2t names its unpack folder after the extension only, and every open clears
// those folders: an open in one instance would pull the folder out from under
// a conversion running in another.
#[test]
fn another_instance_opening_keeps_this_instances_x2t_scratch() {
    let root = scratch_root();
    let a = begin_instance(&root, 1_000, 1).unwrap();
    let b = begin_instance(&root, 1_000, 2).unwrap();
    simulate_open(&a.dir, b"doc A", b"image A");
    std::fs::create_dir_all(a.dir.join("docx_unpacked")).unwrap();
    simulate_open(&b.dir, b"doc B", b"image B");

    assert!(a.dir.join("docx_unpacked").exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn two_starts_in_the_same_millisecond_get_different_folders() {
    let root = scratch_root();
    let a = begin_instance(&root, 42, 1).unwrap();
    let b = begin_instance(&root, 42, 2).unwrap();

    assert_ne!(a.dir, b.dir);
    let _ = std::fs::remove_dir_all(&root);
}

// A normal exit leaves nothing behind; only a killed process does.
#[test]
fn ending_an_instance_removes_its_folder() {
    let root = scratch_root();
    let a = begin_instance(&root, now(), 1).unwrap();
    std::fs::create_dir_all(a.dir.join("media")).unwrap();
    std::fs::write(a.dir.join("media/image1.png"), b"img").unwrap();

    a.end();

    assert!(!a.dir.exists());
    let _ = std::fs::remove_dir_all(&root);
}

// --- removing what dead instances left ------------------------------------------

fn make_folder(root: &Path, id: &str, with_lock_file: bool) {
    let dir = root.join(INSTANCES_DIR).join(id);
    std::fs::create_dir_all(dir.join("media")).unwrap();
    std::fs::write(dir.join("media/image1.png"), b"img").unwrap();
    if with_lock_file {
        std::fs::write(dir.join(INSTANCE_LOCK), b"").unwrap();
    }
}

#[test]
fn the_sweep_keeps_live_young_referenced_and_foreign_folders() {
    let root = scratch_root();
    let n = now();
    let live = format!("{}-11", n - 5 * 60_000);
    let dead = format!("{}-12", n - 5 * 60_000);
    let young_unlocked = format!("{}-13", n - 5 * 60_000);
    let old_unlocked = format!("{}-14", n - UNLOCKED_GRACE_MS - 1);
    let referenced = format!("{}-15", n - 5 * 60_000);
    make_folder(&root, &live, true);
    make_folder(&root, &dead, true);
    make_folder(&root, &young_unlocked, false);
    make_folder(&root, &old_unlocked, false);
    make_folder(&root, &referenced, true);
    std::fs::create_dir_all(root.join(INSTANCES_DIR).join("not-an-id")).unwrap();
    // What older versions kept in the root itself.
    std::fs::create_dir_all(root.join("media")).unwrap();
    std::fs::write(root.join("Editor.bin"), b"older version's document").unwrap();

    let refs: HashSet<String> = [referenced.clone()].into_iter().collect();
    let live_lock = root.join(INSTANCES_DIR).join(&live).join(INSTANCE_LOCK);
    let mut removed = sweep_dead_instances(&root, n, &refs, |path| path == live_lock);
    removed.sort();

    let mut expected = vec![dead.clone(), old_unlocked.clone()];
    expected.sort();
    assert_eq!(removed, expected);
    for kept in [&live, &young_unlocked, &referenced] {
        assert!(root.join(INSTANCES_DIR).join(kept).exists(), "{} must stay", kept);
    }
    assert!(root.join(INSTANCES_DIR).join("not-an-id").exists());
    assert!(root.join("media").exists());
    assert!(root.join("Editor.bin").exists());
    let _ = std::fs::remove_dir_all(&root);
}

// On Unix the lock file exists a moment before it is locked, so a starting
// instance can look like a dead one. Nothing that young is touched.
#[test]
fn a_folder_younger_than_the_minimum_age_is_never_removed() {
    let root = scratch_root();
    let n = now();
    let starting = format!("{}-41", n - 5_000);
    let dead = format!("{}-42", n - MIN_SWEEP_AGE_MS - 1);
    make_folder(&root, &starting, true);
    make_folder(&root, &dead, true);

    let removed = sweep_dead_instances(&root, n, &HashSet::new(), |_| false);

    assert_eq!(removed, vec![dead]);
    assert!(root.join(INSTANCES_DIR).join(&starting).exists());
    let _ = std::fs::remove_dir_all(&root);
}

// With real OS locks: a held lock protects the folder, a released one (what
// the OS does when a process dies, kill included) does not.
#[test]
fn real_locks_tell_a_live_instance_from_a_dead_one() {
    let root = scratch_root();
    let n = now();
    let alive = begin_instance(&root, n - 2 * 60_000, 21).unwrap();
    let gone = begin_instance(&root, n - 2 * 60_000, 22).unwrap();
    let gone_id = gone.id.clone();
    gone.lock.lock().unwrap().take();

    let removed = sweep_dead_instances(&root, n, &HashSet::new(), |path| is_locked(path));

    assert_eq!(removed, vec![gone_id]);
    assert!(instance_alive(&root, &alive.id));
    assert!(alive.dir.exists());
    alive.end();
    let _ = std::fs::remove_dir_all(&root);
}

// The three lock tests below come from recovery.rs along with the primitives.

#[test]
fn an_orphan_lock_file_does_not_read_as_locked() {
    let root = scratch_root();
    let path = root.join(INSTANCE_LOCK);
    std::fs::write(&path, b"").unwrap();

    assert!(!is_locked(&path));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_held_lock_reads_as_locked_and_frees_when_dropped() {
    let root = scratch_root();
    let path = root.join(INSTANCE_LOCK);

    let held = take_lock(&path).unwrap();
    assert!(is_locked(&path));
    drop(held);
    assert!(!is_locked(&path));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_missing_lock_file_is_not_created_by_the_check() {
    let root = scratch_root();
    let path = root.join(INSTANCE_LOCK);

    assert!(!is_locked(&path));
    assert!(!path.exists());
    let _ = std::fs::remove_dir_all(&root);
}

// --- recovery images -------------------------------------------------------------

// A crashed document's images are in the folder of the instance that had it
// open, and the instance recovering it has to bring them into its own.
#[test]
fn recovery_brings_the_crashed_instances_images_along() {
    let root = scratch_root();
    let crashed = begin_instance(&root, 1_000, 31).unwrap();
    std::fs::create_dir_all(crashed.dir.join("media")).unwrap();
    std::fs::write(crashed.dir.join("media/image1.png"), b"original").unwrap();
    std::fs::write(crashed.dir.join("media/clipboard_1.png"), b"pasted").unwrap();
    let recovering = begin_instance(&root, 2_000, 32).unwrap();

    let src = recovery_media_source(&root, Some(crashed.id.as_str()));
    let copied = copy_media(&src, &recovering.dir.join("media")).unwrap();

    assert_eq!(copied, 2);
    assert_eq!(
        std::fs::read(recovering.dir.join("media/image1.png")).unwrap(),
        b"original"
    );
    assert_eq!(
        std::fs::read(recovering.dir.join("media/clipboard_1.png")).unwrap(),
        b"pasted"
    );
    assert!(
        crashed.dir.join("media/image1.png").exists(),
        "copied, not moved"
    );

    // Recovery folders written before instances existed name none, and their
    // images are where every instance used to keep them. Only ids that
    // begin_instance makes are joined onto the root.
    assert_eq!(recovery_media_source(&root, None), root.join("media"));
    assert_eq!(
        recovery_media_source(&root, Some("../../elsewhere")),
        root.join("media")
    );
    assert_eq!(copy_media(&root.join("gone"), &root.join("other")).unwrap(), 0);
    let _ = std::fs::remove_dir_all(&root);
}

// --- logs ----------------------------------------------------------------------

// One shared log was emptied by every start and then written by every process
// at once.
#[test]
fn each_instance_logs_to_its_own_file() {
    let root = scratch_root();

    assert_ne!(log_path(&root, "1000-1"), log_path(&root, "1000-2"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn starting_a_log_never_empties_another_instances() {
    let root = scratch_root();
    let first = log_path(&root, "1000-1");
    std::fs::write(&first, "[STARTUP] first\n[OPEN] success\n").unwrap();

    let second = start_log(&root, "1000-2", "[STARTUP] second");

    assert!(std::fs::read_to_string(&first).unwrap().contains("[OPEN] success"));
    assert!(std::fs::read_to_string(&second).unwrap().contains("[STARTUP] second"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn logs_of_live_instances_and_the_newest_dead_ones_are_kept() {
    let root = scratch_root();
    for i in 0..15u64 {
        std::fs::write(log_path(&root, &format!("{}-7", 1_000 + i)), b"log").unwrap();
    }
    std::fs::write(root.join("js-debug.log"), b"older version").unwrap();
    std::fs::write(root.join("prepare-dist.log"), b"build").unwrap();
    let live = "1000-7".to_string();

    let removed = prune_logs(&root, LOGS_KEPT, |id| id == live);

    assert_eq!(removed.len(), 4, "15 logs, 1 live, the 10 newest dead ones kept");
    assert!(log_path(&root, &live).exists(), "the oldest is live, so it stays");
    assert!(log_path(&root, "1014-7").exists());
    assert!(!log_path(&root, "1001-7").exists());
    assert!(root.join("js-debug.log").exists());
    assert!(root.join("prepare-dist.log").exists());
    let _ = std::fs::remove_dir_all(&root);
}

// --- shared font cache -----------------------------------------------------------

fn write_fonts(dir: &Path, content: &[u8]) {
    std::fs::write(dir.join("AllFonts.js"), content).unwrap();
    std::fs::write(dir.join("font_selection.bin"), content).unwrap();
}

fn read_both(dir: &Path) -> (Vec<u8>, Vec<u8>) {
    (
        std::fs::read(dir.join("AllFonts.js")).unwrap(),
        std::fs::read(dir.join("font_selection.bin")).unwrap(),
    )
}

fn both(content: &[u8]) -> (Vec<u8>, Vec<u8>) {
    (content.to_vec(), content.to_vec())
}

// A published generation as a start built for `marker` leaves it, written by
// hand so it can sit next to others. Returns its folder.
fn published(root: &Path, name: &str, marker: &[u8], content: &[u8]) -> PathBuf {
    let dir = generations_dir(root).join(name);
    std::fs::create_dir_all(&dir).unwrap();
    write_fonts(&dir, content);
    std::fs::write(dir.join(GENERATION_IN_USE), b"").unwrap();
    std::fs::write(dir.join(FONTS_MARKER), marker).unwrap();
    dir
}

fn fonts_ready_for(root: &Path, expected: &str) -> bool {
    adopt_generation(root, expected).is_some()
}

fn fonts_ready(root: &Path) -> bool {
    current_font_generation(root).is_some()
}

fn build(dir: &Path, content: &[u8]) -> bool {
    write_fonts(dir, content);
    true
}

const WAIT: std::time::Duration = std::time::Duration::from_secs(5);
const POLL: std::time::Duration = std::time::Duration::from_millis(20);

// An instance reading a generation keeps reading that one, whole, while
// another whose fonts changed builds and publishes the next one.
#[test]
fn a_reader_sees_only_its_generation_while_a_new_one_is_installed() {
    let root = scratch_root();
    published(&root, "0-0-1", b"before", b"old");
    let reader = adopt_generation(&root, "before").unwrap();
    let mut seen_meanwhile = None;

    let outcome = ensure_font_cache_for(
        &root,
        "after",
        "2-1",
        |dir: &Path| {
            assert_ne!(dir, reader.dir(), "the generator got a folder in use");
            write_fonts(dir, b"new");
            seen_meanwhile = Some(read_both(reader.dir()));
            true
        },
        WAIT,
        POLL,
    );

    let FontCache::Generated(new) = outcome else {
        panic!("not built: {:?}", outcome);
    };
    assert_eq!(seen_meanwhile, Some(both(b"old")));
    assert_eq!(read_both(reader.dir()), both(b"old"), "after the new one is published");
    assert_eq!(read_both(new.dir()), both(b"new"));
    let again = ensure_font_cache_for(&root, "after", "3-1", |_: &Path| panic!("built twice"), WAIT, POLL);
    assert!(matches!(again, FontCache::Ready(_)), "{:?}", again);
    let _ = std::fs::remove_dir_all(&root);
}

// A folder whose generator died before the marker, or a generation that lost
// one of its files, is never read: a complete generation is built instead.
#[test]
fn a_half_published_generation_is_not_used() {
    let root = scratch_root();
    let unpublished = generations_dir(&root).join("0-0-1");
    std::fs::create_dir_all(&unpublished).unwrap();
    write_fonts(&unpublished, b"no marker yet");
    let incomplete = published(&root, "0-0-2", expected_marker().as_bytes(), b"half");
    std::fs::remove_file(incomplete.join("font_selection.bin")).unwrap();

    assert!(!fonts_ready(&root));
    let outcome = ensure_font_cache(&root, "2-1", |dir: &Path| build(dir, b"new"), WAIT, POLL);

    let FontCache::Generated(new) = outcome else {
        panic!("not built: {:?}", outcome);
    };
    assert_eq!(read_both(new.dir()), both(b"new"));
    assert!(!unpublished.exists());
    assert!(!incomplete.exists());
    let _ = std::fs::remove_dir_all(&root);
}

// A generation as the scan leaves it when it was given the emoji fallback
// font: the font in the generation's own folder, and its path in AllFonts.js.
fn published_with_a_fallback_font(root: &Path) -> (PathBuf, PathBuf) {
    let dir = published(root, "0-0-1", expected_marker().as_bytes(), b"cache");
    let font = dir.join("fallback-fonts").join("EOLiteEmoji.ttf");
    std::fs::create_dir_all(font.parent().unwrap()).unwrap();
    let bytes: &[u8] = include_bytes!("../fallback-fonts/EOLiteEmoji.ttf");
    std::fs::write(&font, bytes).unwrap();
    let path = font.display().to_string().replace('\\', "/");
    let list = format!("window[\"__fonts_files\"] = [\n\"{}\"\n];\n", path);
    std::fs::write(dir.join("AllFonts.js"), list).unwrap();
    (dir, font)
}

// AllFonts.js names the fallback font by its path in the generation, so a
// generation that lost the file is rebuilt like one that lost its lists.
#[test]
fn a_generation_that_lost_a_fallback_font_is_not_used() {
    let root = scratch_root();
    let (incomplete, font) = published_with_a_fallback_font(&root);
    assert!(fonts_ready(&root));

    std::fs::remove_file(&font).unwrap();

    assert!(!fonts_ready(&root));
    let outcome = ensure_font_cache(&root, "2-1", |dir: &Path| build(dir, b"new"), WAIT, POLL);
    let FontCache::Generated(new) = outcome else {
        panic!("not built: {:?}", outcome);
    };
    assert_eq!(read_both(new.dir()), both(b"new"));
    assert!(!incomplete.exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_generation_with_a_cut_fallback_font_is_not_used() {
    let root = scratch_root();
    let (_, font) = published_with_a_fallback_font(&root);

    std::fs::write(&font, b"cut short").unwrap();

    assert!(!fonts_ready(&root));
    let _ = std::fs::remove_dir_all(&root);
}

// A run that fails leaves the earlier generation as it was, still read by the
// instance holding it, and leaves nothing of its own.
#[test]
fn a_failed_generation_keeps_the_good_one() {
    let root = scratch_root();
    let good = published(&root, "0-0-1", b"before", b"old");
    let reader = adopt_generation(&root, "before").unwrap();
    let mut attempt = None;

    let outcome = ensure_font_cache_for(
        &root,
        "after",
        "2-1",
        |dir: &Path| {
            attempt = Some(dir.to_path_buf());
            std::fs::write(dir.join("AllFonts.js"), b"half").unwrap();
            false
        },
        WAIT,
        POLL,
    );

    assert!(matches!(outcome, FontCache::Failed), "{:?}", outcome);
    assert!(!attempt.unwrap().exists(), "the failed run left its folder");
    assert_eq!(reader.dir(), good.as_path());
    assert_eq!(read_both(reader.dir()), both(b"old"));
    assert!(!fonts_ready_for(&root, "after"));
    drop(reader);
    assert!(fonts_ready_for(&root, "before"), "the good generation is still published");
    let _ = std::fs::remove_dir_all(&root);
}

// After a new generation is published, those no process holds go. One an
// instance still reads stays until it lets go; the current one always stays.
#[test]
fn cleanup_keeps_a_generation_in_use_until_it_is_let_go() {
    let root = scratch_root();
    let unused = published(&root, "0-0-1", b"oldest", b"oldest");
    let in_use = published(&root, "0-0-2", b"before", b"old");
    let reader = adopt_generation(&root, "before").unwrap();

    let outcome = ensure_font_cache(&root, "2-1", |dir: &Path| build(dir, b"new"), WAIT, POLL);
    let FontCache::Generated(current) = outcome else {
        panic!("not built: {:?}", outcome);
    };

    assert!(!unused.exists(), "a generation nobody holds is removed");
    assert_eq!(read_both(reader.dir()), both(b"old"));
    assert_eq!(remove_old_font_generations(&root), 0, "still held");
    assert!(in_use.exists());
    drop(reader);
    assert_eq!(remove_old_font_generations(&root), 1);
    assert!(!in_use.exists());
    let current_dir = current.dir().to_path_buf();
    drop(current);
    assert_eq!(remove_old_font_generations(&root), 0, "the current one is kept unheld too");
    assert!(current_dir.exists());
    let _ = std::fs::remove_dir_all(&root);
}

// The generation a start just built is held from before it is published, so
// the cleanup of a start of another version leaves it alone.
#[test]
fn a_new_generation_is_held_by_the_start_that_built_it() {
    let root = scratch_root();
    let outcome = ensure_font_cache(&root, "2-1", |dir: &Path| build(dir, b"new"), WAIT, POLL);
    let FontCache::Generated(new) = outcome else {
        panic!("not built: {:?}", outcome);
    };

    let other_version = take_lock(&root.join(FONTS_LOCK)).unwrap();
    assert_eq!(remove_unused_generations(&root, None), 0);
    drop(other_version);

    assert_eq!(read_both(new.dir()), both(b"new"));
    let _ = std::fs::remove_dir_all(&root);
}

// A start that holds fonts.lock may be about to publish: nothing is removed
// meanwhile, it cleans up itself afterwards.
#[test]
fn old_generations_stay_while_another_start_holds_the_fonts_lock() {
    let root = scratch_root();
    let unused = published(&root, "0-0-1", b"oldest", b"oldest");
    let held = take_lock(&root.join(FONTS_LOCK)).unwrap();

    assert_eq!(remove_old_font_generations(&root), 0);
    assert!(unused.exists());
    drop(held);
    assert_eq!(remove_old_font_generations(&root), 1);
    let _ = std::fs::remove_dir_all(&root);
}

// A generation built for another version or from other fonts is not read: a
// new one is built, and the next start reads that one.
#[test]
fn another_marker_or_fingerprint_builds_a_new_generation() {
    let base = scratch_root();
    let user_fonts = base.join("user-fonts");
    std::fs::create_dir_all(&user_fonts).unwrap();
    let binaries = base.join("binaries");
    let before = marker_text("0.17.43-alpha", &sources_for(&binaries, &[user_fonts.clone()]));
    std::fs::create_dir(user_fonts.join("new-family")).unwrap();
    let after_sources = sources_for(&binaries, &[user_fonts.clone()]);
    let expected = marker_text("0.17.43-alpha", &after_sources);
    let other_version = marker_text("0.17.42-alpha", &after_sources);
    assert_ne!(before, expected);

    for stale in [before, other_version] {
        let root = scratch_root();
        let old = published(&root, "0-0-1", stale.as_bytes(), b"old");

        let outcome = ensure_font_cache_for(&root, &expected, "2-1", |dir: &Path| build(dir, b"new"), WAIT, POLL);

        let FontCache::Generated(new) = outcome else {
            panic!("not built: {:?}", outcome);
        };
        assert_ne!(new.dir(), old.as_path());
        drop(new);
        let again = ensure_font_cache_for(&root, &expected, "3-1", |_: &Path| panic!("built twice"), WAIT, POLL);
        let FontCache::Ready(generation) = again else {
            panic!("not ready: {:?}", again);
        };
        assert_eq!(read_both(generation.dir()), both(b"new"));
        drop(generation);
        let _ = std::fs::remove_dir_all(&root);
    }
    let _ = std::fs::remove_dir_all(&base);
}

// A second start while the first is generating waits for that run instead of
// building the same at the same time.
#[test]
fn a_start_during_generation_waits_and_does_not_generate_again() {
    let root = scratch_root();
    let held = take_lock(&root.join(FONTS_LOCK)).unwrap();
    let other_root = root.clone();
    let other = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(150));
        published(&other_root, "0-0-1", expected_marker().as_bytes(), b"theirs");
        drop(held);
    });

    let outcome = ensure_font_cache(&root, "1-2", |_: &Path| panic!("built twice"), WAIT, POLL);
    other.join().unwrap();

    let FontCache::GeneratedByOther(theirs) = outcome else {
        panic!("not waited for: {:?}", outcome);
    };
    assert_eq!(read_both(theirs.dir()), both(b"theirs"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_generator_that_never_finishes_is_not_waited_on_forever() {
    let root = scratch_root();
    let _held = take_lock(&root.join(FONTS_LOCK)).unwrap();

    let outcome = ensure_font_cache(
        &root,
        "1-2",
        |_: &Path| panic!("built while another instance holds the lock"),
        std::time::Duration::from_millis(200),
        POLL,
    );

    assert!(matches!(outcome, FontCache::GaveUp), "{:?}", outcome);
    let _ = std::fs::remove_dir_all(&root);
}

// The generator writes into, and on failure removes, only a folder it made.
#[test]
fn a_generation_folder_that_already_exists_is_not_taken() {
    let root = scratch_root();
    let existing = published(&root, "0-0-1", b"theirs", b"theirs");

    assert!(create_generation_dir(&existing).is_err());
    assert_eq!(read_both(&existing), both(b"theirs"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_dead_generators_folder_is_cleared() {
    let root = scratch_root();
    let leftover = generations_dir(&root).join("0-0-9");
    std::fs::create_dir_all(&leftover).unwrap();
    std::fs::write(leftover.join("AllFonts.js"), b"half").unwrap();

    ensure_font_cache(&root, "2-1", |dir: &Path| build(dir, b"new"), WAIT, POLL);

    assert!(!leftover.exists());
    let _ = std::fs::remove_dir_all(&root);
}

fn root_with_marker(marker: &[u8]) -> PathBuf {
    let root = scratch_root();
    published(&root, "0-0-1", marker, b"cache");
    root
}

#[test]
fn a_cache_built_by_another_version_is_not_ready() {
    let root = root_with_marker(b"0.17.41-alpha");

    assert!(!fonts_ready_for(&root, "0.17.42-alpha"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_cache_from_before_markers_held_the_version_is_not_ready() {
    let root = root_with_marker(b"generated");

    assert!(!fonts_ready_for(&root, "0.17.42-alpha"));
    let _ = std::fs::remove_dir_all(&root);
}

// A cell of its own: the app-wide one can be set only once per process.
#[test]
fn the_version_set_at_startup_is_the_one_the_marker_records() {
    let cell = OnceLock::new();
    assert_eq!(stored_version(&cell), "unset");

    store_version(&cell, "0.17.42-alpha".to_string());
    store_version(&cell, "0.17.43-alpha".to_string());

    assert_eq!(stored_version(&cell), "0.17.42-alpha");
}

#[test]
fn a_cache_built_by_this_version_is_ready() {
    let root = root_with_marker(b"0.17.42-alpha");

    assert!(fonts_ready_for(&root, "0.17.42-alpha"));
    let _ = std::fs::remove_dir_all(&root);
}

// After an update the old generation is rebuilt once, and the new marker
// makes the new one ready for the next start.
#[test]
fn a_cache_from_an_older_version_is_rebuilt_once() {
    let root = root_with_marker(b"generated");

    let outcome = ensure_font_cache(&root, "1-1", |dir: &Path| build(dir, b"new"), WAIT, POLL);

    let FontCache::Generated(new) = outcome else {
        panic!("not built: {:?}", outcome);
    };
    let marker = std::fs::read(new.dir().join(FONTS_MARKER)).unwrap();
    assert_eq!(marker, expected_marker().as_bytes());
    let again = ensure_font_cache(&root, "1-2", |_: &Path| panic!("built twice"), WAIT, POLL);
    assert!(matches!(again, FontCache::Ready(_)), "{:?}", again);
    let _ = std::fs::remove_dir_all(&root);
}

// What x2t writes for one bundled font when the scan gets the \\?\ form of
// the fonts folder, and when it gets the plain one.
const ALLFONTS_EXTENDED: &[u8] =
    b"window[\"__fonts_files\"] = [\"/?/C:/App/binaries/fonts/LiberationSerif-Regular.ttf\"];";
const ALLFONTS_PLAIN: &[u8] =
    b"window[\"__fonts_files\"] = [\"C:/App/binaries/fonts/LiberationSerif-Regular.ttf\"];";
const SELECTION_EXTENDED: &[u8] =
    b"\x10Liberation Serif\\\\?\\C:\\App\\binaries\\fonts\\LiberationSerif-Regular.ttf";
const SELECTION_PLAIN: &[u8] =
    b"\x10Liberation Serif C:\\App\\binaries\\fonts\\LiberationSerif-Regular.ttf";

fn write_cache(dir: &Path, allfonts: &[u8], selection: &[u8]) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("AllFonts.js"), allfonts).unwrap();
    std::fs::write(dir.join("font_selection.bin"), selection).unwrap();
}

#[test]
fn extended_paths_are_found_in_either_cache_file() {
    let root = scratch_root();
    let live = root.join("generation");

    write_cache(&live, ALLFONTS_EXTENDED, SELECTION_PLAIN);
    assert!(has_extended_paths(&live), "AllFonts.js lists /?/C:/...");
    write_cache(&live, ALLFONTS_PLAIN, SELECTION_EXTENDED);
    assert!(
        has_extended_paths(&live),
        "font_selection.bin lists \\\\?\\C:\\..."
    );
    write_cache(&live, ALLFONTS_PLAIN, SELECTION_PLAIN);
    assert!(
        !has_extended_paths(&live),
        "a cache with plain paths is good"
    );
    let _ = std::fs::remove_dir_all(&root);
}

// A cache an earlier version left with \\?\ paths makes the PDF export swap
// the bundled fonts for another one, so it is rebuilt, and only once.
#[cfg(target_os = "windows")]
#[test]
fn a_windows_cache_with_extended_paths_is_rebuilt_once() {
    let root = scratch_root();
    let old = published(&root, "0-0-1", expected_marker().as_bytes(), b"old");
    write_cache(&old, ALLFONTS_EXTENDED, SELECTION_EXTENDED);

    let outcome = ensure_font_cache(
        &root,
        "1-1",
        |dir: &Path| {
            write_cache(dir, ALLFONTS_PLAIN, SELECTION_PLAIN);
            true
        },
        WAIT,
        POLL,
    );

    let FontCache::Generated(new) = outcome else {
        panic!("not built: {:?}", outcome);
    };
    assert_eq!(
        read_both(new.dir()),
        (ALLFONTS_PLAIN.to_vec(), SELECTION_PLAIN.to_vec())
    );
    let again = ensure_font_cache(&root, "1-2", |_: &Path| panic!("built twice"), WAIT, POLL);
    assert!(matches!(again, FontCache::Ready(_)), "{:?}", again);
    let _ = std::fs::remove_dir_all(&root);
}

// --- images pasted from another document ----------------------------------------

const ORIGIN_IMAGE: &[u8] = b"origin: four coloured quadrants";
const DEST_IMAGE: &[u8] = b"destination: plain purple";

// What open_file does to an instance's folder: the outgoing document's images
// leave media/, then x2t writes the next document's. Returns the new number.
fn open_doc(dir: &Path, seq: u64, images: &[(&str, &[u8])]) -> u64 {
    begin_document(dir, seq, seq + 1).unwrap();
    let media = dir.join("media");
    std::fs::create_dir_all(&media).unwrap();
    for (name, bytes) in images {
        std::fs::write(media.join(name), bytes).unwrap();
    }
    seq + 1
}

fn started(root: &Path, millis: u64, pid: u32) -> Instance {
    let instance = begin_instance(root, millis, pid).unwrap();
    write_doc_seq(&instance.dir, 1).unwrap();
    instance
}

// The address a copy writes into the clipboard (bridge documentUrl + sdkjs).
fn image_url(id: &str, seq: u64, name: &str) -> String {
    format!("ascdesktop://docmedia/{}/media/{}", doc_key(id, seq), name)
}

fn paste(root: &Path, instance: &Instance, seq: u64, url: &str) -> Option<String> {
    let doc = OpenDocument { root, id: &instance.id, dir: &instance.dir, seq };
    import_media(&doc, url, crate::file_ops::stage_bytes_into_media)
}

fn media_file(dir: &Path, name: &str) -> Option<Vec<u8>> {
    std::fs::read(dir.join("media").join(name)).ok()
}

// Same window: copy in one document, open another with its own image1, paste.
#[test]
fn an_image_of_the_previous_document_is_copied_in_beside_this_ones() {
    let root = scratch_root();
    let a = started(&root, 1_000, 1);
    let first = open_doc(&a.dir, 1, &[("image1.png", ORIGIN_IMAGE)]);
    let copied = image_url(&a.id, first, "image1.png");
    let second = open_doc(&a.dir, first, &[("image1.png", DEST_IMAGE)]);

    let name = paste(&root, &a, second, &copied).expect("pasted image");
    assert_eq!(media_file(&a.dir, &name).as_deref(), Some(ORIGIN_IMAGE));
    assert_eq!(media_file(&a.dir, "image1.png").as_deref(), Some(DEST_IMAGE));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn an_image_of_the_previous_document_reaches_a_document_without_images() {
    let root = scratch_root();
    let a = started(&root, 1_000, 1);
    let first = open_doc(&a.dir, 1, &[("image1.png", ORIGIN_IMAGE)]);
    let copied = image_url(&a.id, first, "image1.png");
    let second = open_doc(&a.dir, first, &[]);

    let name = paste(&root, &a, second, &copied).expect("pasted image");
    assert_eq!(media_file(&a.dir, &name).as_deref(), Some(ORIGIN_IMAGE));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn an_image_of_another_open_instance_is_copied_in() {
    let root = scratch_root();
    let a = started(&root, 1_000, 1);
    let b = started(&root, 1_000, 2);
    let a_seq = open_doc(&a.dir, 1, &[("image1.png", ORIGIN_IMAGE)]);
    let b_seq = open_doc(&b.dir, 1, &[("image1.png", DEST_IMAGE)]);

    let name = paste(&root, &b, b_seq, &image_url(&a.id, a_seq, "image1.png")).expect("pasted image");
    assert_eq!(media_file(&b.dir, &name).as_deref(), Some(ORIGIN_IMAGE));
    assert_eq!(media_file(&b.dir, "image1.png").as_deref(), Some(DEST_IMAGE));
    assert_eq!(media_file(&a.dir, "image1.png").as_deref(), Some(ORIGIN_IMAGE));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn an_image_of_an_instance_that_opened_another_document_since_is_still_found() {
    let root = scratch_root();
    let a = started(&root, 1_000, 1);
    let b = started(&root, 1_000, 2);
    let a_first = open_doc(&a.dir, 1, &[("image1.png", ORIGIN_IMAGE)]);
    let copied = image_url(&a.id, a_first, "image1.png");
    open_doc(&a.dir, a_first, &[("image1.png", b"a later document")]);
    let b_seq = open_doc(&b.dir, 1, &[]);

    let name = paste(&root, &b, b_seq, &copied).expect("pasted image");
    assert_eq!(media_file(&b.dir, &name).as_deref(), Some(ORIGIN_IMAGE));
    let _ = std::fs::remove_dir_all(&root);
}

// The source switches documents between reading its media/ and checking the
// number again: the next document's file under the same name must not leak.
#[test]
fn a_document_switch_mid_read_never_hands_out_the_next_documents_image() {
    let root = scratch_root();
    let a = started(&root, 1_000, 1);
    let first = open_doc(&a.dir, 1, &[("image1.png", ORIGIN_IMAGE)]);
    let image = parse_media_path(&image_url(&a.id, first, "image1.png")).expect("address");

    let bytes = read_document_image(&root, &image, || {
        open_doc(&a.dir, first, &[("image1.png", b"the next document")]);
    });
    assert_eq!(bytes.as_deref(), Some(ORIGIN_IMAGE));
    let _ = std::fs::remove_dir_all(&root);
}

// The source instance was closed: absent, never this document's image1.
#[test]
fn an_image_whose_source_is_gone_is_not_resolved_to_one_of_ours() {
    let root = scratch_root();
    let a = started(&root, 1_000, 1);
    let b = started(&root, 1_000, 2);
    let a_seq = open_doc(&a.dir, 1, &[("image1.png", ORIGIN_IMAGE)]);
    let copied = image_url(&a.id, a_seq, "image1.png");
    a.end();
    let b_seq = open_doc(&b.dir, 1, &[("image1.png", DEST_IMAGE)]);

    assert_eq!(paste(&root, &b, b_seq, &copied), None);
    assert_eq!(media_file(&b.dir, "image1.png").as_deref(), Some(DEST_IMAGE));
    let _ = std::fs::remove_dir_all(&root);
}

// Copy and paste inside one document: same name, nothing copied.
#[test]
fn pasting_within_the_open_document_copies_nothing() {
    let root = scratch_root();
    let a = started(&root, 1_000, 1);
    let seq = open_doc(&a.dir, 1, &[("image1.png", ORIGIN_IMAGE)]);

    let name = paste(&root, &a, seq, &image_url(&a.id, seq, "image1.png"));
    assert_eq!(name.as_deref(), Some("image1.png"));
    assert_eq!(std::fs::read_dir(a.dir.join("media")).unwrap().count(), 1);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn only_the_open_documents_images_are_served() {
    let root = scratch_root();
    let a = started(&root, 1_000, 1);
    let b = started(&root, 1_000, 2);
    let a_seq = open_doc(&a.dir, 1, &[("image1.png", ORIGIN_IMAGE)]);
    let b_seq = open_doc(&b.dir, 1, &[("image1.png", DEST_IMAGE)]);
    let b_doc = OpenDocument { root: &root, id: &b.id, dir: &b.dir, seq: b_seq };

    let own = format!("docmedia/{}/media/image1.png", doc_key(&b.id, b_seq));
    assert_eq!(serve_media_path(&b_doc, &own), Some(b.dir.join("media").join("image1.png")));
    let foreign = format!("docmedia/{}/media/image1.png", doc_key(&a.id, a_seq));
    assert_eq!(serve_media_path(&b_doc, &foreign), None);
    let earlier = format!("docmedia/{}/media/image1.png", doc_key(&b.id, b_seq - 1));
    assert_eq!(serve_media_path(&b_doc, &earlier), None);
    // The address every document had before, still in older clipboards.
    assert_eq!(serve_media_path(&b_doc, "docmedia/media/image1.png"), None);
    let _ = std::fs::remove_dir_all(&root);
}

// The request URIs as each webview delivers them to the protocol handler.
#[test]
fn the_doc_key_request_is_recognised_in_every_form_it_arrives() {
    for uri in [
        "ascdesktop://doc-key/",
        "ascdesktop://doc-key",
        "ascdesktop://localhost/doc-key",
        "http://ascdesktop.localhost/doc-key",
    ] {
        assert!(is_doc_key_path(protocol_path(uri)), "{}", uri);
    }
    for uri in ["ascdesktop://doc-keys/", "ascdesktop://docmedia/doc-key", "ascdesktop://doc-key/x"] {
        assert!(!is_doc_key_path(protocol_path(uri)), "{}", uri);
    }
    assert_eq!(
        protocol_path("http://ascdesktop.localhost/docmedia/1000-1/2/media/image1.png"),
        "docmedia/1000-1/2/media/image1.png"
    );
    assert_eq!(protocol_path("ascdesktop://import-media/x"), "import-media/x");
}

#[test]
fn media_addresses_that_leave_the_folder_are_rejected() {
    for path in [
        "docmedia/1000-1/2/media/../Editor.bin",
        "docmedia/1000-1/2/media/..",
        "docmedia/1000-1/2/media/a/b.png",
        "docmedia/1000-1/2/media/a\\b.png",
        "docmedia/../1000-1/2/media/image1.png",
        "docmedia/1000-1/x/media/image1.png",
        "docmedia/1000-1/2/other/image1.png",
        "docmedia/1000-1/2/media/",
        "docmedia/media/image1.png",
    ] {
        assert_eq!(parse_media_path(path), None, "{}", path);
    }
    let image = |seq: u64| MediaRef { instance: "1000-1".into(), seq, name: "image1.png".into() };
    assert_eq!(
        parse_media_path("docmedia/1000-1/2/media/ascdesktop://docmedia/1000-1/3/media/image1.png"),
        Some(image(3))
    );
    assert_eq!(parse_media_path("docmedia/1000-1/2/media/media/image1.png"), Some(image(2)));
}

#[test]
fn only_the_last_three_previous_documents_are_kept() {
    let root = scratch_root();
    let a = started(&root, 1_000, 1);
    let mut seq = 1;
    for i in 0..6u8 {
        seq = open_doc(&a.dir, seq, &[("image1.png", &[i][..])]);
    }
    let mut kept: Vec<u64> = std::fs::read_dir(a.dir.join("previous"))
        .unwrap()
        .flatten()
        .filter_map(|entry| entry.file_name().to_str().and_then(|name| name.parse().ok()))
        .collect();
    kept.sort();
    assert_eq!(kept, vec![seq - 3, seq - 2, seq - 1]);
    let _ = std::fs::remove_dir_all(&root);
}

fn fail_rename(_: &Path, _: &Path) -> std::io::Result<()> {
    Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "file in use"))
}

// When the images cannot be moved aside they are cleared as before: a later
// paste from that document is absent, the next document starts clean.
#[test]
fn images_that_cannot_be_moved_aside_are_cleared_as_before() {
    let root = scratch_root();
    let a = started(&root, 1_000, 1);
    let seq = open_doc(&a.dir, 1, &[("image1.png", ORIGIN_IMAGE)]);

    let outcome = begin_document_with(&a.dir, seq, seq + 1, fail_rename, |path| std::fs::remove_dir_all(path));
    assert!(matches!(outcome, Ok(OutgoingImages::Dropped(_))), "{:?}", outcome);
    assert!(!a.dir.join("media").exists());
    assert_eq!(read_doc_seq(&a.dir), Some(seq + 1));
    let _ = std::fs::remove_dir_all(&root);
}

// If they cannot be cleared either, the open stops: two documents' images must
// never share media/.
#[test]
fn a_partial_clear_stops_the_open_instead_of_mixing_two_documents() {
    let root = scratch_root();
    let a = started(&root, 1_000, 1);
    let seq = open_doc(&a.dir, 1, &[("image1.png", ORIGIN_IMAGE), ("image2.png", ORIGIN_IMAGE)]);

    let outcome = begin_document_with(&a.dir, seq, seq + 1, fail_rename, |path| {
        std::fs::remove_file(path.join("image1.png"))?;
        Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "image2.png in use"))
    });
    assert!(outcome.is_err(), "{:?}", outcome);
    assert_eq!(read_doc_seq(&a.dir), Some(seq), "the open document did not change");
    let _ = std::fs::remove_dir_all(&root);
}

// A media/ that cannot even be listed is not known to be empty: when moving and
// removing it both fail, the open stops as it does for leftovers. Here it
// cannot be listed because it is a file, which read_dir refuses on every OS.
#[test]
fn an_unlistable_media_folder_stops_the_open_instead_of_counting_as_empty() {
    let root = scratch_root();
    let a = started(&root, 1_000, 1);
    std::fs::write(a.dir.join("media"), ORIGIN_IMAGE).unwrap();

    let outcome = begin_document_with(&a.dir, 1, 2, fail_rename, |_| {
        Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "in use"))
    });
    assert!(outcome.is_err(), "{:?}", outcome);
    assert_eq!(read_doc_seq(&a.dir), Some(1), "the open document did not change");
    let _ = std::fs::remove_dir_all(&root);
}

// --- the root on Linux and macOS ---------------------------------------------------
//
// Only compiled on Unix. A folder owned by another user cannot be made here
// without root, so that case is left to the test machines.

#[cfg(unix)]
mod private_root {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn uid() -> u32 {
        unsafe { libc::getuid() }
    }

    fn mode(path: &Path) -> u32 {
        std::fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn a_missing_root_is_created_private() {
        let base = scratch_root();
        let root = base.join("root");

        assert_eq!(ensure_private_dir(&root, uid()), Ok(()));
        assert_eq!(mode(&root), 0o700);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_root_open_to_others_is_not_used() {
        let base = scratch_root();
        let root = base.join("root");
        std::fs::create_dir(&root).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();

        assert!(ensure_private_dir(&root, uid()).is_err());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_link_in_place_of_the_root_is_not_used() {
        let base = scratch_root();
        let real = base.join("real");
        std::fs::create_dir(&real).unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o700)).unwrap();
        let root = base.join("root");
        std::os::unix::fs::symlink(&real, &root).unwrap();

        assert!(ensure_private_dir(&root, uid()).is_err());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_file_in_place_of_the_root_is_not_used() {
        let base = scratch_root();
        let root = base.join("root");
        std::fs::write(&root, b"").unwrap();

        assert!(ensure_private_dir(&root, uid()).is_err());
        let _ = std::fs::remove_dir_all(&base);
    }

    // Same check with a uid that is not ours stands in for a folder another
    // user created.
    #[test]
    fn a_root_owned_by_someone_else_is_not_used() {
        let base = scratch_root();
        let root = base.join("root");

        assert!(ensure_private_dir(&root, uid().wrapping_add(1)).is_err());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn the_next_candidate_is_used_when_the_first_is_not_private() {
        let base = scratch_root();
        let first = base.join("first");
        std::fs::create_dir(&first).unwrap();
        std::fs::set_permissions(&first, std::fs::Permissions::from_mode(0o755)).unwrap();
        let second = base.join("cache").join("app").join("tmp");

        let choice = choose_root(&[first.clone(), second.clone()], &[], uid(), || {
            "fresh".to_string()
        })
        .unwrap();

        assert_eq!(choice.path, second);
        assert_eq!(mode(&second), 0o700);
        assert!(choice.note.is_some(), "the skipped folder is reported");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_fresh_folder_is_made_when_no_candidate_is_private() {
        let base = scratch_root();
        let first = base.join("first");
        std::fs::write(&first, b"").unwrap();
        let cache = base.join("cache");

        let choice = choose_root(&[first], &[cache.clone(), base.clone()], uid(), || {
            "fresh".to_string()
        })
        .unwrap();

        assert_eq!(choice.path, cache.join("fresh"), "the user's cache folder comes first");
        assert_eq!(mode(&choice.path), 0o700);
        assert!(choice.note.unwrap().contains("new folder"));
        let _ = std::fs::remove_dir_all(&base);
    }

    // A name that is already taken is never used as the new folder, whoever
    // made it, and when nothing else is left there is no folder at all
    // rather than an unchecked one.
    #[test]
    fn no_folder_that_existed_before_is_taken_as_a_new_one() {
        let base = scratch_root();
        let first = base.join("first");
        std::fs::write(&first, b"").unwrap();
        let taken = base.join("taken");
        std::fs::create_dir(&taken).unwrap();
        std::fs::set_permissions(&taken, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mine = base.join("mine");
        std::fs::create_dir(&mine).unwrap();
        std::fs::set_permissions(&mine, std::fs::Permissions::from_mode(0o700)).unwrap();

        let result = choose_root(&[first], &[base.clone()], uid(), || "taken".to_string());
        assert!(result.is_err());

        let result = choose_root(&[], &[base.clone()], uid(), || "mine".to_string());
        assert!(result.is_err(), "even a private folder of ours is not new");
        assert_eq!(mode(&taken), 0o755, "left as it was");
        let _ = std::fs::remove_dir_all(&base);
    }

    // Both folders would pass the checks; the cache is taken and the temp
    // folder is not even made.
    #[test]
    fn the_root_is_the_private_folder_in_the_app_cache() {
        let base = scratch_root();
        let shared_tmp = base.join("tmp");
        std::fs::create_dir_all(&shared_tmp).unwrap();
        let app_cache = base.join("cache").join("org.euro-office.lite");

        let choice = choose_temp_root(&shared_tmp, uid(), Some(&app_cache), fresh).unwrap();

        assert_eq!(choice.path, app_cache.join("tmp"));
        assert_eq!(mode(&choice.path), 0o700);
        assert!(choice.note.is_none(), "{:?}", choice.note);
        assert_eq!(choice.why, None);
        assert_eq!(choice.others, vec![tmp_root_in(&shared_tmp, uid())]);
        assert!(!tmp_root_in(&shared_tmp, uid()).exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    fn fresh() -> String {
        "fresh".to_string()
    }

    // An instance of an earlier version still running in the temp folder
    // keeps every new start there, where each sees the other's files.
    #[test]
    fn a_live_instance_in_the_temp_folder_keeps_the_root_there() {
        let base = scratch_root();
        let shared_tmp = base.join("tmp");
        let in_tmp = tmp_root_in(&shared_tmp, uid());
        ensure_private_dir(&in_tmp, uid()).unwrap();
        let earlier = begin_instance(&in_tmp, now() - 60_000, 2).unwrap();
        let app_cache = base.join("cache").join("org.euro-office.lite");

        let choice = choose_temp_root(&shared_tmp, uid(), Some(&app_cache), fresh).unwrap();

        assert_eq!(choice.path, in_tmp);
        assert!(choice.note.is_none(), "{:?}", choice.note);
        assert_eq!(choice.why, Some(WHY_IN_USE));
        assert_eq!(choice.others, vec![app_cache.join("tmp")]);
        assert!(!app_cache.exists());
        earlier.end();
        let _ = std::fs::remove_dir_all(&base);
    }

    // With no one alive in the temp folder the cache is taken, and the temp
    // folder is left exactly as it was.
    #[test]
    fn a_temp_folder_with_no_one_alive_is_left_as_it_was() {
        let base = scratch_root();
        let shared_tmp = base.join("tmp");
        let in_tmp = tmp_root_in(&shared_tmp, uid());
        ensure_private_dir(&in_tmp, uid()).unwrap();
        let crashed = begin_instance(&in_tmp, now() - 60_000, 2).unwrap();
        crashed.lock.lock().unwrap().take();
        let before = tree(&in_tmp);
        let app_cache = base.join("cache").join("org.euro-office.lite");

        let choice = choose_temp_root(&shared_tmp, uid(), Some(&app_cache), fresh).unwrap();

        assert_eq!(choice.path, app_cache.join("tmp"));
        assert_eq!(tree(&in_tmp), before);
        let _ = std::fs::remove_dir_all(&base);
    }

    // A folder temp_root would not take is not looked into, live lock or not.
    #[test]
    fn a_temp_folder_open_to_others_does_not_hold_the_root() {
        let base = scratch_root();
        let shared_tmp = base.join("tmp");
        let in_tmp = tmp_root_in(&shared_tmp, uid());
        std::fs::create_dir_all(&in_tmp).unwrap();
        let other = begin_instance(&in_tmp, now() - 60_000, 2).unwrap();
        std::fs::set_permissions(&in_tmp, std::fs::Permissions::from_mode(0o755)).unwrap();
        let app_cache = base.join("cache").join("org.euro-office.lite");

        let choice = choose_temp_root(&shared_tmp, uid(), Some(&app_cache), fresh).unwrap();

        assert_eq!(choice.path, app_cache.join("tmp"));
        other.end();
        let _ = std::fs::remove_dir_all(&base);
    }

    // A cache folder that fails the checks leaves the app where it was before:
    // in the temp folder.
    #[test]
    fn a_cache_root_open_to_others_falls_back_to_the_temp_folder() {
        let base = scratch_root();
        let shared_tmp = base.join("tmp");
        std::fs::create_dir_all(&shared_tmp).unwrap();
        let app_cache = base.join("cache").join("org.euro-office.lite");
        std::fs::create_dir_all(app_cache.join("tmp")).unwrap();
        std::fs::set_permissions(app_cache.join("tmp"), std::fs::Permissions::from_mode(0o755)).unwrap();

        let choice = choose_temp_root(&shared_tmp, uid(), Some(&app_cache), fresh).unwrap();

        assert_eq!(choice.path, tmp_root_in(&shared_tmp, uid()));
        assert_eq!(choice.why, None, "the note says why");
        assert!(choice.note.unwrap().contains("permissions 755"));
        let _ = std::fs::remove_dir_all(&base);
    }

    // Without a cache folder there is only the temp folder, and no other root.
    #[test]
    fn without_a_cache_folder_the_root_is_in_the_temp_folder() {
        let base = scratch_root();
        let shared_tmp = base.join("tmp");
        std::fs::create_dir_all(&shared_tmp).unwrap();

        let choice = choose_temp_root(&shared_tmp, uid(), None, fresh).unwrap();

        assert_eq!(choice.path, tmp_root_in(&shared_tmp, uid()));
        assert!(choice.others.is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }

    // Another root is looked into only when it is what temp_root would take.
    #[test]
    fn only_a_private_folder_of_the_user_is_a_usable_root() {
        let base = scratch_root();
        let private = base.join("private");
        ensure_private_dir(&private, uid()).unwrap();
        let open = base.join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
        let link = base.join("link");
        std::os::unix::fs::symlink(&private, &link).unwrap();

        assert!(is_usable_root(&private));
        assert!(!is_usable_root(&open));
        assert!(!is_usable_root(&link));
        assert!(!is_usable_root(&base.join("missing")));
        let _ = std::fs::remove_dir_all(&base);
    }

    // The update from a version whose root was the temp folder: the window it
    // left open and the window of this version started on the same file.
    #[test]
    fn a_start_beside_a_live_earlier_version_is_told_the_file_is_open() {
        let base = scratch_root();
        let shared_tmp = base.join("tmp");
        let old_root = tmp_root_in(&shared_tmp, uid());
        ensure_private_dir(&old_root, uid()).unwrap();
        let earlier = begin_instance(&old_root, now() - 60_000, 2).unwrap();
        let document = base.join("report.docx");
        std::fs::write(&document, b"docx").unwrap();
        publish_open_document(&earlier.dir, Some(&document)).unwrap();
        let app_cache = base.join("cache").join("org.euro-office.lite");

        let choice = choose_temp_root(&shared_tmp, uid(), Some(&app_cache), fresh).unwrap();
        let new = begin_instance(&choice.path, now(), 3).unwrap();

        assert!(open_in_another_instance(&choice.path, &new.id, &document));
        assert!(claim_document(&choice.path, &new.id, &document).is_none());
        assert!(!open_in_another_instance(&old_root, &earlier.id, &document));
        publish_open_document(&new.dir, Some(&document)).unwrap();
        assert!(open_in_another_instance(&old_root, &earlier.id, &document), "the earlier one sees the new");
        new.end();
        earlier.end();
        let _ = std::fs::remove_dir_all(&base);
    }

    // After the update, with no window left open: the folders the earlier
    // version left in the temp folder are still swept, from the other root.
    #[test]
    fn the_folders_an_earlier_version_left_in_the_temp_folder_are_swept() {
        let base = scratch_root();
        let shared_tmp = base.join("tmp");
        let old_root = tmp_root_in(&shared_tmp, uid());
        ensure_private_dir(&old_root, uid()).unwrap();
        let closed = begin_instance(&old_root, now() - 120_000, 2).unwrap();
        closed.lock.lock().unwrap().take();
        let crashed = begin_instance(&old_root, now() - 90_000, 3).unwrap();
        crashed.lock.lock().unwrap().take();
        let app_cache = base.join("cache").join("org.euro-office.lite");

        let choice = choose_temp_root(&shared_tmp, uid(), Some(&app_cache), fresh).unwrap();
        let referenced: HashSet<String> = [crashed.id.clone()].into();
        let mut removed = Vec::new();
        for root in choice.others.iter().filter(|root| is_usable_root(root)) {
            removed.extend(sweep_dead_instances(root, now(), &referenced, is_locked));
        }

        assert_eq!(choice.path, app_cache.join("tmp"));
        assert_eq!(removed, vec![closed.id.clone()]);
        assert!(crashed.dir.exists(), "a recovery folder cites it");
        let _ = std::fs::remove_dir_all(&base);
    }
}

// ---------------------------------------------------------------------------
// Root in the cache and in the temp folder
// ---------------------------------------------------------------------------

const APP_ID: &str = "org.euro-office.lite";

// XDG_CACHE_HOME inside the Flatpak: the sandbox's own cache folder, which
// outlives the app.
fn flatpak_user_cache() -> PathBuf {
    PathBuf::from("/home/ana/.var/app/org.eurooffice.Lite/cache")
}

#[test]
fn the_app_cache_comes_before_the_temp_folder() {
    let tmp = Path::new("/tmp");
    let app_cache = flatpak_user_cache().join(APP_ID);

    let roots = root_candidates(tmp, 1000, Some(&app_cache), FirstChoice::AppCache);

    assert_eq!(
        roots.candidates,
        vec![app_cache.join("tmp"), tmp.join("euro-office-lite-1000")]
    );
    assert_eq!(roots.fresh_in, vec![app_cache.clone(), tmp.to_path_buf()]);
    assert_eq!(roots.why_first, None);
}

#[test]
fn a_temp_folder_in_use_comes_before_the_app_cache() {
    let tmp = Path::new("/tmp");
    let app_cache = PathBuf::from("/home/ana/.cache").join(APP_ID);

    let roots = root_candidates(tmp, 1000, Some(&app_cache), FirstChoice::TempFolderInUse);

    assert_eq!(
        roots.candidates,
        vec![tmp.join("euro-office-lite-1000"), app_cache.join("tmp")]
    );
    assert_eq!(roots.fresh_in, vec![app_cache.clone(), tmp.to_path_buf()]);
    assert_eq!(roots.why_first, Some(WHY_IN_USE));
}

#[test]
fn without_a_cache_folder_only_the_temp_folder_is_tried() {
    let tmp = Path::new("/tmp");
    for first in [FirstChoice::TempFolderInUse, FirstChoice::AppCache] {
        let roots = root_candidates(tmp, 1000, None, first);

        assert_eq!(roots.candidates, vec![tmp.join("euro-office-lite-1000")]);
        assert_eq!(roots.fresh_in, vec![tmp.to_path_buf()]);
    }
}

// The same inside and outside a Flatpak.
#[test]
fn the_temp_folder_comes_first_only_while_an_instance_is_alive_in_it() {
    assert_eq!(first_choice(|| true), FirstChoice::TempFolderInUse);
    assert_eq!(first_choice(|| false), FirstChoice::AppCache);
}

// Every file and folder under `root`, by path, to tell whether anything in
// it changed. Empty when `root` does not exist.
fn tree(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path.clone());
            }
            found.push(path);
        }
    }
    found.sort();
    found
}

// Where a start of this version puts its root, given the temp folder earlier
// versions used.
fn flatpak_first_root(shared_tmp: &Path, app_cache: &Path) -> (PathBuf, Option<&'static str>) {
    let in_tmp = tmp_root_in(shared_tmp, 1000);
    let first = first_choice(|| has_live_instance(&in_tmp));
    let roots = root_candidates(shared_tmp, 1000, Some(app_cache), first);
    (roots.candidates[0].clone(), roots.why_first)
}

// An instance of an earlier version is alive in the sandbox's temp folder:
// the new start joins it there, and a file the earlier one is opening cannot
// be opened a second time.
#[test]
fn a_live_instance_in_the_old_flatpak_root_keeps_the_new_start_there() {
    let base = scratch_root();
    let shared_tmp = base.join("tmp");
    let old_root = tmp_root_in(&shared_tmp, 1000);
    let earlier = begin_instance(&old_root, now() - 60_000, 2).unwrap();
    let document = base.join("report.docx");
    std::fs::write(&document, b"docx").unwrap();
    let held = claim_document(&old_root, &earlier.id, &document).unwrap();

    let (root, why) = flatpak_first_root(&shared_tmp, &base.join("cache").join(APP_ID));

    assert_eq!(root, old_root);
    assert_eq!(why, Some(WHY_IN_USE));
    let new = begin_instance(&root, now(), 2).unwrap();
    assert!(claim_document(&root, &new.id, &document).is_none());
    drop(held);
    new.end();
    earlier.end();
    let _ = std::fs::remove_dir_all(&base);
}

// With no one alive there, whether the folder is missing, holds no instances
// or only dead ones, the cache is taken and the folder is not touched.
#[test]
fn with_no_one_alive_in_the_old_flatpak_root_the_cache_is_chosen_and_the_old_root_left_alone() {
    let base = scratch_root();
    let app_cache = base.join("cache").join(APP_ID);
    let missing = base.join("missing");
    let empty = base.join("empty");
    std::fs::create_dir_all(tmp_root_in(&empty, 1000)).unwrap();
    let dead = base.join("dead");
    let crashed = begin_instance(&tmp_root_in(&dead, 1000), now() - 60_000, 2).unwrap();
    crashed.lock.lock().unwrap().take();

    for shared_tmp in [&missing, &empty, &dead] {
        let old_root = tmp_root_in(shared_tmp, 1000);
        let before = tree(shared_tmp);

        let (root, why) = flatpak_first_root(shared_tmp, &app_cache);

        assert_eq!(root, app_cache.join("tmp"), "{}", shared_tmp.display());
        assert_eq!(why, None);
        assert_eq!(tree(shared_tmp), before, "{}", shared_tmp.display());
        assert!(!old_root.join(DOCUMENTS_LOCK).exists());
    }
    assert!(!missing.exists());
    assert!(!tmp_root_in(&empty, 1000).join(INSTANCES_DIR).exists());
    let _ = std::fs::remove_dir_all(&base);
}

// A start of this version that joined the old root keeps the next ones there
// once the earlier version has gone: any live instance counts.
#[test]
fn a_new_version_alive_in_the_old_flatpak_root_keeps_the_next_start_there() {
    let base = scratch_root();
    let shared_tmp = base.join("tmp");
    let old_root = tmp_root_in(&shared_tmp, 1000);
    let earlier = begin_instance(&old_root, now() - 120_000, 2).unwrap();
    let joined = begin_instance(&old_root, now() - 60_000, 2).unwrap();
    earlier.lock.lock().unwrap().take();

    let (root, why) = flatpak_first_root(&shared_tmp, &base.join("cache").join(APP_ID));

    assert_eq!(root, old_root);
    assert_eq!(why, Some(WHY_IN_USE));
    joined.end();
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn the_flatpak_is_told_by_its_info_file() {
    let dir = scratch_root();
    let info = dir.join(".flatpak-info");
    assert!(!is_flatpak_sandbox(&info));

    std::fs::write(&info, b"[Application]\nname=org.eurooffice.Lite\n").unwrap();

    assert!(is_flatpak_sandbox(&info));
    let _ = std::fs::remove_dir_all(&dir);
}

// The root inside the Flatpak, the font cache and the read copies are three
// folders side by side in the app's cache folder, none inside another.
#[test]
fn the_flatpak_root_the_font_cache_and_the_read_copies_are_sibling_folders() {
    let user_cache = flatpak_user_cache();
    let app_cache = user_cache.join(APP_ID);
    let roots = root_candidates(Path::new("/tmp"), 1000, Some(&app_cache), FirstChoice::AppCache);
    let root = roots.candidates[0].clone();
    let fonts = font_cache_path(&user_cache, APP_ID);
    let read_copies = app_cache.join(READ_COPIES_DIR);

    let folders = [&root, &fonts, &read_copies];
    for folder in folders {
        assert_eq!(folder.parent(), Some(app_cache.as_path()), "{}", folder.display());
    }
    for a in folders {
        for b in folders {
            assert!(a == b || !a.starts_with(b), "{} is inside {}", a.display(), b.display());
        }
    }
}

// Each cleanup that runs at startup stays in its own folder: none of them
// removes anything from the other two.
#[test]
fn the_cleanups_at_startup_stay_out_of_the_sibling_folders() {
    let base = scratch_root();
    let user_cache = base.join("cache");
    let app_cache = user_cache.join(APP_ID);
    let root = app_cache.join("tmp");
    let fonts = font_cache_path(&user_cache, APP_ID);
    let read_copies = app_cache.join(READ_COPIES_DIR);
    let old = format!("{}-2", now() - 5 * 60_000);
    // What a dead instance leaves in each, as each cleanup would find it.
    make_folder(&root, &old, true);
    std::fs::write(log_path(&root, &old), b"log").unwrap();
    std::fs::create_dir_all(read_copies.join(&old)).unwrap();
    std::fs::write(read_copies.join(&old).join(READ_COPIES_LOCK), b"").unwrap();
    let generation = published(&fonts, "1-1-0", b"another version", b"fonts");
    // The same names in the folders each cleanup must not enter.
    for other in [&fonts, &read_copies] {
        make_folder(other, &old, true);
        std::fs::write(log_path(other, &old), b"log").unwrap();
    }
    published(&root, "1-1-0", b"another version", b"fonts");
    published(&read_copies, "1-1-0", b"another version", b"fonts");

    sweep_dead_instances(&root, now(), &HashSet::new(), |path| is_locked(path));
    prune_logs(&root, 0, |_| false);
    sweep_read_copies(&read_copies);
    remove_old_font_generations(&fonts);

    assert!(!instance_dir(&root, &old).exists());
    assert!(!log_path(&root, &old).exists());
    // Windows makes no read copies (ReadCopies::make_private), and its sweep
    // cannot remove a folder while it holds the lock file inside.
    #[cfg(unix)]
    assert!(!read_copies.join(&old).exists());
    assert!(!generation.exists());
    for other in [&fonts, &read_copies] {
        assert!(instance_dir(other, &old).exists(), "{}", other.display());
        assert!(log_path(other, &old).exists(), "{}", other.display());
    }
    assert!(generations_dir(&root).join("1-1-0").exists());
    assert!(generations_dir(&read_copies).join("1-1-0").exists());
    let _ = std::fs::remove_dir_all(&base);
}

// In a root that outlives the app, as the Flatpak's now does, the folder a
// crash left goes at the next start unless a recovery folder cites it. In the
// sandbox every instance is pid 2: only the lock tells the live one apart.
#[test]
fn a_crashed_instances_folder_in_a_lasting_root_goes_at_the_next_start() {
    let base = scratch_root();
    let root = base.join("cache").join(APP_ID).join("tmp");
    let n = now();
    let crashed = begin_instance(&root, n - 3 * 60_000, 2).unwrap();
    let cited = begin_instance(&root, n - 4 * 60_000, 2).unwrap();
    let running = begin_instance(&root, n - 2 * 60_000, 2).unwrap();
    crashed.lock.lock().unwrap().take();
    cited.lock.lock().unwrap().take();
    let refs: HashSet<String> = [cited.id.clone()].into_iter().collect();

    let removed = sweep_dead_instances(&root, n, &refs, |path| is_locked(path));

    assert_eq!(removed, vec![crashed.id.clone()]);
    assert!(cited.dir.exists(), "a recovery folder still needs its images");
    assert!(running.dir.exists());
    assert!(instance_alive(&root, &running.id));
    running.end();
    let _ = std::fs::remove_dir_all(&base);
}

// Two sandboxes can start in the same millisecond, both as pid 2. The second
// does not get the first one's folder: it fails and starts again under a new
// id (main.rs, start_instance).
#[test]
fn a_second_start_under_the_same_id_does_not_get_the_first_ones_folder() {
    let root = scratch_root();
    let first = begin_instance(&root, 1_000, 2).unwrap();

    assert!(begin_instance(&root, 1_000, 2).is_err());
    assert!(first.holds_lock());
    assert!(instance_alive(&root, &first.id));
    first.end();
    let _ = std::fs::remove_dir_all(&root);
}

// A recovery folder written by a version whose root was the sandbox's temp
// folder cites an instance that is gone: the text comes back without its
// images, and no error.
#[test]
fn a_recovery_from_the_old_flatpak_root_finds_no_images_and_no_error() {
    let base = scratch_root();
    let root = base.join("cache").join(APP_ID).join("tmp");
    let recovering = begin_instance(&root, now(), 2).unwrap();

    let src = recovery_media_source(&root, Some("1764300000000-2"));
    let copied = copy_media(&src, &recovering.dir.join("media"));

    assert_eq!(copied.unwrap(), 0);
    recovering.end();
    let _ = std::fs::remove_dir_all(&base);
}

// A document that crashed in a window whose root was the temp folder, recovered
// by a window whose root is the cache: its images are in the other root.
#[test]
fn a_recovery_finds_the_images_in_the_root_the_crashed_instance_ran_in() {
    let base = scratch_root();
    let old_root = base.join("tmp").join("euro-office-lite-1000");
    let new_root = base.join("cache").join(APP_ID).join("tmp");
    let crashed = begin_instance(&old_root, now() - 60_000, 2).unwrap();
    std::fs::create_dir_all(crashed.dir.join("media")).unwrap();
    std::fs::write(crashed.dir.join("media/image1.png"), b"original").unwrap();
    crashed.lock.lock().unwrap().take();
    let recovering = begin_instance(&new_root, now(), 3).unwrap();

    let own_only = find_recovery_media(&[&new_root], Some(crashed.id.as_str()));
    let both = find_recovery_media(&[&new_root, &old_root], Some(crashed.id.as_str()));

    assert_eq!(own_only, None);
    assert_eq!(both, Some(crashed.dir.join("media")));
    let copied = copy_media(&both.unwrap(), &recovering.dir.join("media")).unwrap();
    assert_eq!(copied, 1);
    assert_eq!(std::fs::read(recovering.dir.join("media/image1.png")).unwrap(), b"original");
    recovering.end();
    let _ = std::fs::remove_dir_all(&base);
}

// The root of the instance wins when both have a folder under that id.
#[test]
fn a_recovery_takes_the_images_of_its_own_root_first() {
    let base = scratch_root();
    let own = base.join("own");
    let other = base.join("other");
    for root in [&own, &other] {
        std::fs::create_dir_all(instance_dir(root, "1000-2").join("media")).unwrap();
    }

    let found = find_recovery_media(&[&own, &other], Some("1000-2"));

    assert_eq!(found, Some(instance_dir(&own, "1000-2").join("media")));
    let _ = std::fs::remove_dir_all(&base);
}

// ---------------------------------------------------------------------------
// Root on Windows
// ---------------------------------------------------------------------------

fn windows_roots(base: &Path) -> (PathBuf, PathBuf) {
    (base.join("Temp").join("euro-office-lite"), base.join("Local").join(APP_ID).join("tmp"))
}

fn make_dir(path: &Path) -> Result<(), String> {
    std::fs::create_dir_all(path).map_err(|e| e.to_string())
}

#[test]
fn on_windows_the_root_is_in_the_app_cache_and_the_temp_folder_is_the_other() {
    let base = scratch_root();
    let (in_temp, in_cache) = windows_roots(&base);

    let choice = choose_plain_root(&in_temp, Some(&in_cache), make_dir);

    assert_eq!(choice.path, in_cache);
    assert_eq!(choice.others, vec![in_temp.clone()]);
    assert!(choice.note.is_none() && choice.why.is_none());
    assert!(!in_temp.exists());
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn on_windows_a_live_instance_in_the_temp_folder_keeps_the_root_there() {
    let base = scratch_root();
    let (in_temp, in_cache) = windows_roots(&base);
    let earlier = begin_instance(&in_temp, now() - 60_000, 2).unwrap();

    let choice = choose_plain_root(&in_temp, Some(&in_cache), make_dir);

    assert_eq!(choice.path, in_temp);
    assert_eq!(choice.why, Some(WHY_IN_USE));
    assert_eq!(choice.others, vec![in_cache.clone()]);
    assert!(!in_cache.exists());
    earlier.end();
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn on_windows_a_dead_instance_in_the_temp_folder_does_not_keep_the_root_there() {
    let base = scratch_root();
    let (in_temp, in_cache) = windows_roots(&base);
    let crashed = begin_instance(&in_temp, now() - 60_000, 2).unwrap();
    crashed.lock.lock().unwrap().take();

    let choice = choose_plain_root(&in_temp, Some(&in_cache), make_dir);

    assert_eq!(choice.path, in_cache);
    assert!(crashed.dir.exists());
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn on_windows_a_cache_that_cannot_be_used_leaves_the_root_in_the_temp_folder() {
    let base = scratch_root();
    let (in_temp, in_cache) = windows_roots(&base);

    let refused = choose_plain_root(&in_temp, Some(&in_cache), |_| Err("not a plain folder".to_string()));
    let no_cache = choose_plain_root(&in_temp, None, make_dir);

    assert_eq!(refused.path, in_temp);
    assert!(refused.note.unwrap().contains("not a plain folder"));
    assert_eq!(no_cache.path, in_temp);
    assert!(no_cache.others.is_empty() && no_cache.note.is_none());
    let _ = std::fs::remove_dir_all(&base);
}

// ---------------------------------------------------------------------------
// Font cache root
// ---------------------------------------------------------------------------

fn os(value: &str) -> Option<std::ffi::OsString> {
    Some(std::ffi::OsString::from(value))
}

#[test]
fn the_font_cache_goes_in_each_platforms_user_cache_folder() {
    let id = "org.euro-office.lite";
    let linux = linux_cache_dir(None, os("/home/ana")).unwrap();
    let xdg = linux_cache_dir(os("/srv/cache"), os("/home/ana")).unwrap();
    let flatpak = linux_cache_dir(
        os("/home/ana/.var/app/org.euro_office.Lite/cache"),
        os("/home/ana"),
    )
    .unwrap();
    let macos = macos_cache_dir(os("/Users/ana")).unwrap();
    let windows = windows_cache_dir(os(r"C:\Users\ana\AppData\Local")).unwrap();

    assert_eq!(font_cache_path(&linux, id), Path::new("/home/ana/.cache/org.euro-office.lite/fonts"));
    assert_eq!(font_cache_path(&xdg, id), Path::new("/srv/cache/org.euro-office.lite/fonts"));
    assert_eq!(
        font_cache_path(&flatpak, id),
        Path::new("/home/ana/.var/app/org.euro_office.Lite/cache/org.euro-office.lite/fonts")
    );
    assert_eq!(font_cache_path(&macos, id), Path::new("/Users/ana/Library/Caches/org.euro-office.lite/fonts"));
    assert_eq!(windows, PathBuf::from(r"C:\Users\ana\AppData\Local"));
}

#[test]
fn a_relative_or_missing_cache_folder_is_not_used() {
    assert_eq!(linux_cache_dir(os("relative"), os("/home/ana")), Some(PathBuf::from("/home/ana/.cache")));
    assert_eq!(linux_cache_dir(None, os("")), None);
    assert_eq!(macos_cache_dir(None), None);
    assert_eq!(windows_cache_dir(os("")), None);
}

#[cfg(unix)]
#[test]
fn the_font_root_is_a_private_folder_in_the_user_cache() {
    let base = scratch_root();
    let temp = base.join("tmp");
    let preferred = font_cache_path(&base.join("cache"), "org.euro-office.lite");

    let choice = choose_font_root(&preferred, &temp, ensure_cache_dir);

    assert_eq!(choice.path, preferred);
    assert!(choice.note.is_none());
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(&preferred).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
    let _ = std::fs::remove_dir_all(&base);
}

#[cfg(unix)]
#[test]
fn a_font_root_that_is_a_link_falls_back_to_the_temp_root() {
    let base = scratch_root();
    let temp = base.join("tmp");
    let elsewhere = base.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let preferred = font_cache_path(&base.join("cache"), "org.euro-office.lite");
    std::fs::create_dir_all(preferred.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &preferred).unwrap();

    let choice = choose_font_root(&preferred, &temp, ensure_cache_dir);

    assert_eq!(choice.path, temp);
    assert!(choice.note.unwrap().contains("not a plain folder"));
    let _ = std::fs::remove_dir_all(&base);
}

#[cfg(unix)]
#[test]
fn a_font_root_open_to_others_falls_back_to_the_temp_root() {
    use std::os::unix::fs::PermissionsExt;
    let base = scratch_root();
    let temp = base.join("tmp");
    let preferred = font_cache_path(&base.join("cache"), "org.euro-office.lite");
    std::fs::create_dir_all(&preferred).unwrap();
    std::fs::set_permissions(&preferred, std::fs::Permissions::from_mode(0o777)).unwrap();

    let choice = choose_font_root(&preferred, &temp, ensure_cache_dir);

    assert_eq!(choice.path, temp);
    assert!(choice.note.unwrap().contains("permissions 777"));
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_packaged_root_goes_in_the_package_temp_folder() {
    let temp_state = Path::new("pkg").join("TempState");

    let choice = packaged_temp_root(&temp_state, Path::new("tmp"), |_| Ok(()));

    assert_eq!(choice.path, temp_state.join("euro-office-lite"));
    assert!(choice.note.is_none());
    assert_eq!(choice.others, vec![Path::new("tmp").join("euro-office-lite-store")]);
}

// Never %TEMP%\euro-office-lite: that one belongs to the installer version.
#[test]
fn a_packaged_root_without_its_temp_folder_gets_its_own_in_the_system_one() {
    let temp_state = Path::new("pkg").join("TempState");

    let choice = packaged_temp_root(&temp_state, Path::new("tmp"), |_| Err("denied".to_string()));

    assert_eq!(choice.path, Path::new("tmp").join("euro-office-lite-store"));
    let note = choice.note.unwrap();
    assert!(note.ends_with(": denied"), "{}", note);
    assert!(note.contains("TempState"), "{}", note);
    assert_eq!(choice.others, vec![temp_state.join("euro-office-lite")]);
}

// ---------------------------------------------------------------------------
// Font cache marker
// ---------------------------------------------------------------------------

fn sources_for(binaries: &Path, font_dirs: &[PathBuf]) -> String {
    font_sources_text(binaries, font_dirs)
}

#[test]
fn a_marker_with_only_the_version_is_not_ready() {
    let base = scratch_root();
    let sources = sources_for(&base.join("binaries"), &[]);
    let root = root_with_marker(b"0.17.43-alpha");

    assert!(!fonts_ready_for(&root, &marker_text("0.17.43-alpha", &sources)));
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_cache_built_by_another_install_is_not_ready() {
    let base = scratch_root();
    let release = base.join("release/binaries");
    let dev = base.join("dev/binaries");
    std::fs::create_dir_all(&release).unwrap();
    std::fs::create_dir_all(&dev).unwrap();
    let built_by_release = marker_text("0.17.43-alpha", &sources_for(&release, &[]));
    let root = root_with_marker(built_by_release.as_bytes());

    assert!(fonts_ready_for(&root, &built_by_release));
    assert!(!fonts_ready_for(&root, &marker_text("0.17.43-alpha", &sources_for(&dev, &[]))));
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_new_font_in_a_scanned_folder_makes_the_cache_stale() {
    let base = scratch_root();
    let binaries = base.join("binaries");
    let user_fonts = base.join("user-fonts");
    std::fs::create_dir_all(&user_fonts).unwrap();
    std::fs::write(user_fonts.join("a.ttf"), b"a").unwrap();
    let before = marker_text("0.17.43-alpha", &sources_for(&binaries, &[user_fonts.clone()]));
    let root = root_with_marker(before.as_bytes());

    // Folder mtimes have coarse granularity; wait so the new font changes it.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    std::fs::write(user_fonts.join("b.ttf"), b"b").unwrap();
    let after = marker_text("0.17.43-alpha", &sources_for(&binaries, &[user_fonts.clone()]));

    assert!(!fonts_ready_for(&root, &after));
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_font_folder_that_appears_makes_the_cache_stale() {
    let base = scratch_root();
    let binaries = base.join("binaries");
    let user_fonts = base.join("user-fonts");
    let before = marker_text("0.17.43-alpha", &sources_for(&binaries, &[user_fonts.clone()]));
    let root = root_with_marker(before.as_bytes());

    std::fs::create_dir_all(&user_fonts).unwrap();
    let after = marker_text("0.17.43-alpha", &sources_for(&binaries, &[user_fonts.clone()]));

    assert!(!fonts_ready_for(&root, &after));
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&base);
}

#[cfg(unix)]
#[test]
fn the_binaries_folder_is_recorded_by_its_real_path() {
    let base = scratch_root();
    let real = base.join("opt/binaries");
    std::fs::create_dir_all(&real).unwrap();
    let link = base.join("binaries");
    std::os::unix::fs::symlink(&real, &link).unwrap();

    assert_eq!(sources_for(&link, &[]), sources_for(&real, &[]));
    let _ = std::fs::remove_dir_all(&base);
}

// ---------------------------------------------------------------------------
// Font folder fingerprint
// ---------------------------------------------------------------------------

fn fingerprint(dirs: &[PathBuf]) -> String {
    font_sources_text(Path::new("/no-binaries"), dirs)
}

// The fallback fonts are built into the app, so a build with other fonts must
// not read a cache made with these: the sources name each with its length.
#[test]
fn the_sources_name_the_fallback_fonts_built_into_the_app() {
    let sources = fingerprint(&[]);
    let line = sources
        .lines()
        .find(|line| line.starts_with("fallback\t"))
        .unwrap_or_else(|| panic!("no fallback line in {:?}", sources));

    for name in ["EOLiteSigns.ttf", "EOLiteEmoji.ttf"] {
        let bytes = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("fallback-fonts").join(name)).unwrap();
        let entry = format!("{}:{}:", name, bytes.len());
        assert!(line.contains(&entry), "{} not in {:?}", entry, line);
    }
}

// Folder times have a fine resolution, but not every file system has one.
fn tick() {
    std::thread::sleep(std::time::Duration::from_millis(20));
}

#[test]
fn a_new_folder_two_levels_down_changes_the_fingerprint() {
    let root = scratch_root();
    std::fs::create_dir_all(root.join("truetype")).unwrap();
    let before = fingerprint(&[root.clone()]);

    tick();
    std::fs::create_dir(root.join("truetype/new-family")).unwrap();

    assert_ne!(fingerprint(&[root.clone()]), before);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_new_file_in_a_subfolder_changes_the_fingerprint() {
    let root = scratch_root();
    std::fs::create_dir_all(root.join("truetype/dejavu")).unwrap();
    let before = fingerprint(&[root.clone()]);

    tick();
    std::fs::write(root.join("truetype/dejavu/DejaVuSans.ttf"), b"font").unwrap();

    assert_ne!(fingerprint(&[root.clone()]), before);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_fingerprint_stops_four_levels_down_and_says_so() {
    let root = scratch_root();
    let deep = root.join("a/b/c/d/e");
    std::fs::create_dir_all(&deep).unwrap();
    let before = fingerprint(&[root.clone()]);

    tick();
    std::fs::create_dir(deep.join("f")).unwrap();

    let after = fingerprint(&[root.clone()]);
    assert_eq!(after, before);
    assert!(after.contains("\ttruncated"), "{}", after);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_fingerprint_stops_at_the_folder_limit_and_says_so() {
    let root = scratch_root();
    for n in 0..FINGERPRINT_MAX_DIRS + 10 {
        std::fs::create_dir(root.join(format!("{:05}", n))).unwrap();
    }
    let before = fingerprint(&[root.clone()]);

    tick();
    let past_the_limit = root.join(format!("{:05}", FINGERPRINT_MAX_DIRS + 5));
    std::fs::create_dir(past_the_limit.join("inner")).unwrap();

    let after = fingerprint(&[root.clone()]);
    assert_eq!(after, before);
    assert!(after.contains(&format!("\t{}\ttruncated", FINGERPRINT_MAX_DIRS + 1)), "{}", after);
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn a_linked_folder_is_not_followed() {
    let base = scratch_root();
    let root = base.join("fonts");
    let elsewhere = base.join("elsewhere");
    std::fs::create_dir_all(root.join("real")).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, root.join("link")).unwrap();
    let before = fingerprint(&[root.clone()]);

    tick();
    std::fs::create_dir(elsewhere.join("new-family")).unwrap();
    assert_eq!(fingerprint(&[root.clone()]), before);

    std::fs::write(root.join("real/a.ttf"), b"font").unwrap();
    assert_ne!(fingerprint(&[root.clone()]), before);
    let _ = std::fs::remove_dir_all(&base);
}

// ---------------------------------------------------------------------------
// Font cache earlier versions left
// ---------------------------------------------------------------------------

// What versions before generations left: fontdata/ with the marker next to
// it in the root, and a staging folder.
fn root_with_legacy_cache(marker: &[u8]) -> PathBuf {
    let root = scratch_root();
    let fontdata = root.join(LEGACY_FONTDATA_DIR);
    std::fs::create_dir_all(&fontdata).unwrap();
    write_fonts(&fontdata, b"legacy");
    std::fs::write(root.join(FONTS_MARKER), marker).unwrap();
    std::fs::create_dir_all(root.join(format!("{}1-1", LEGACY_STAGING_PREFIX))).unwrap();
    root
}

fn legacy_cache_left(root: &Path) -> bool {
    root.join(FONTS_MARKER).exists() && root.join(LEGACY_FONTDATA_DIR).join("AllFonts.js").exists()
}

// After an update over a version with a single cache, that cache is never
// read, even with a marker that matches: a generation is built, and the old
// cache goes once no other instance may be reading it.
#[test]
fn an_update_over_the_single_cache_builds_a_generation_and_drops_the_old_one() {
    let root = root_with_legacy_cache(expected_marker().as_bytes());
    let own = begin_instance(&root, now(), 2).unwrap();

    assert!(!fonts_ready(&root));
    let outcome = ensure_font_cache(&root, &own.id, |dir: &Path| build(dir, b"new"), WAIT, POLL);
    let FontCache::Generated(generation) = outcome else {
        panic!("not built: {:?}", outcome);
    };
    assert!(remove_legacy_font_cache(&root, &root, &own.id));

    assert!(!root.join(FONTS_MARKER).exists());
    assert!(!root.join(LEGACY_FONTDATA_DIR).exists());
    assert!(!root.join(format!("{}1-1", LEGACY_STAGING_PREFIX)).exists());
    assert_eq!(read_both(generation.dir()), both(b"new"));
    drop(generation);
    assert!(fonts_ready(&root));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_old_cache_in_the_temp_root_is_removed_when_unused() {
    let temp = root_with_legacy_cache(b"0.17.43-alpha");
    let own = begin_instance(&temp, now(), 2).unwrap();

    assert!(remove_legacy_font_cache(&temp, &temp, &own.id));

    assert!(!temp.join(FONTS_MARKER).exists());
    assert!(!temp.join(LEGACY_FONTDATA_DIR).exists());
    assert!(!temp.join(format!("{}1-1", LEGACY_STAGING_PREFIX)).exists());
    let _ = std::fs::remove_dir_all(&temp);
}

#[test]
fn the_old_cache_stays_while_an_earlier_version_holds_its_lock() {
    let temp = root_with_legacy_cache(b"0.17.43-alpha");
    let own = begin_instance(&temp, now(), 2).unwrap();
    let _held = take_lock(&temp.join(FONTS_LOCK)).unwrap();

    assert!(!remove_legacy_font_cache(&temp, &temp, &own.id));

    assert!(legacy_cache_left(&temp));
    let _ = std::fs::remove_dir_all(&temp);
}

#[test]
fn the_old_cache_stays_while_another_instance_is_alive() {
    let temp = root_with_legacy_cache(b"0.17.43-alpha");
    let own = begin_instance(&temp, now(), 2).unwrap();
    let fonts = root_with_legacy_cache(b"0.17.43-alpha");
    let other = begin_instance(&temp, now() - 1, 1).unwrap();

    assert!(!remove_legacy_font_cache(&temp, &temp, &own.id));
    assert!(!remove_legacy_font_cache(&fonts, &temp, &own.id));

    assert!(legacy_cache_left(&temp));
    assert!(legacy_cache_left(&fonts));
    other.end();
    let _ = std::fs::remove_dir_all(&temp);
    let _ = std::fs::remove_dir_all(&fonts);
}

// The Windows font folders x2t_task adds to the fingerprint (windows_font_dirs):
// a font added to either, or the per-user folder created, changes the sources.
fn windows_sources(windir: &Path, local: &Path) -> String {
    font_sources_text(
        Path::new("/no-binaries"),
        &crate::x2t_task::windows_font_dirs(Some(windir), Some(local)),
    )
}

#[test]
fn a_font_added_to_the_system_folder_changes_the_sources() {
    let root = scratch_root();
    let (windir, local) = (root.join("Windows"), root.join("Local"));
    std::fs::create_dir_all(windir.join("Fonts")).unwrap();
    let before = windows_sources(&windir, &local);

    tick();
    std::fs::write(windir.join("Fonts").join("new.ttf"), b"x").unwrap();

    assert_ne!(windows_sources(&windir, &local), before);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_font_added_to_the_user_folder_changes_the_sources() {
    let root = scratch_root();
    let (windir, local) = (root.join("Windows"), root.join("Local"));
    let user_fonts = local.join("Microsoft").join("Windows").join("Fonts");
    std::fs::create_dir_all(&user_fonts).unwrap();
    let before = windows_sources(&windir, &local);

    tick();
    std::fs::write(user_fonts.join("new.ttf"), b"x").unwrap();

    assert_ne!(windows_sources(&windir, &local), before);
    let _ = std::fs::remove_dir_all(&root);
}

// Windows creates the per-user folder with the first per-user font.
#[test]
fn creating_the_missing_user_folder_changes_the_sources() {
    let root = scratch_root();
    let (windir, local) = (root.join("Windows"), root.join("Local"));
    let before = windows_sources(&windir, &local);
    assert!(before.contains("missing"));

    std::fs::create_dir_all(local.join("Microsoft").join("Windows").join("Fonts")).unwrap();

    assert_ne!(windows_sources(&windir, &local), before);
    let _ = std::fs::remove_dir_all(&root);
}


// ---------------------------------------------------------------------------
// The file each instance has open
// ---------------------------------------------------------------------------

fn document_in(root: &Path, name: &str) -> PathBuf {
    let path = root.join(name);
    std::fs::write(&path, b"x").unwrap();
    path
}

#[test]
fn a_live_instance_with_the_same_file_has_it_open() {
    let root = scratch_root();
    let file = document_in(&root, "a.docx");
    let own = begin_instance(&root, 1000, 1).unwrap();
    let other = begin_instance(&root, 1000, 2).unwrap();
    publish_open_document(&other.dir, Some(&file)).unwrap();

    assert!(open_in_another_instance(&root, &own.id, &file));
}

#[test]
fn a_live_instance_with_another_file_does_not() {
    let root = scratch_root();
    let file = document_in(&root, "a.docx");
    let different = document_in(&root, "b.docx");
    let own = begin_instance(&root, 1000, 1).unwrap();
    let other = begin_instance(&root, 1000, 2).unwrap();
    publish_open_document(&other.dir, Some(&different)).unwrap();

    assert!(!open_in_another_instance(&root, &own.id, &file));
}

#[test]
fn a_dead_instance_does_not_count() {
    let root = scratch_root();
    let file = document_in(&root, "a.docx");
    let own = begin_instance(&root, 1000, 1).unwrap();
    let dead = begin_instance(&root, 1000, 2).unwrap();
    publish_open_document(&dead.dir, Some(&file)).unwrap();
    // A crash: the lock goes with the process, the folder stays.
    dead.lock.lock().unwrap().take();

    assert!(!open_in_another_instance(&root, &own.id, &file));
}

#[test]
fn an_instance_folder_without_a_lock_file_does_not_count() {
    let root = scratch_root();
    let file = document_in(&root, "a.docx");
    let own = begin_instance(&root, 1000, 1).unwrap();
    let unlocked = unlocked_instance(&root, 1000, 2);
    publish_open_document(&unlocked.dir, Some(&file)).unwrap();

    assert!(!open_in_another_instance(&root, &own.id, &file));
}

#[test]
fn an_empty_or_garbage_open_document_does_not_count() {
    let root = scratch_root();
    let file = document_in(&root, "a.docx");
    let own = begin_instance(&root, 1000, 1).unwrap();
    let empty = begin_instance(&root, 1000, 2).unwrap();
    let garbage = begin_instance(&root, 1000, 3).unwrap();
    let binary = begin_instance(&root, 1000, 4).unwrap();
    std::fs::write(empty.dir.join(OPEN_DOCUMENT), b"").unwrap();
    std::fs::write(garbage.dir.join(OPEN_DOCUMENT), b"not a path\n\0").unwrap();
    std::fs::write(binary.dir.join(OPEN_DOCUMENT), [0xff, 0xfe, 0x00, 0x41]).unwrap();

    assert!(!open_in_another_instance(&root, &own.id, &file));
}

#[test]
fn the_same_file_by_another_spelling_is_open() {
    let root = scratch_root();
    std::fs::create_dir_all(root.join("sub")).unwrap();
    let file = document_in(&root, "a.docx");
    let roundabout = root.join("sub").join("..").join("a.docx");
    let own = begin_instance(&root, 1000, 1).unwrap();
    let other = begin_instance(&root, 1000, 2).unwrap();
    publish_open_document(&other.dir, Some(&roundabout)).unwrap();

    assert!(open_in_another_instance(&root, &own.id, &file));
}

#[cfg(unix)]
#[test]
fn the_same_file_through_a_link_is_open() {
    let root = scratch_root();
    let file = document_in(&root, "a.docx");
    let link = root.join("link.docx");
    std::os::unix::fs::symlink(&file, &link).unwrap();
    let own = begin_instance(&root, 1000, 1).unwrap();
    let other = begin_instance(&root, 1000, 2).unwrap();
    publish_open_document(&other.dir, Some(&file)).unwrap();

    assert!(open_in_another_instance(&root, &own.id, &link));
}

#[test]
fn the_own_instance_does_not_count() {
    let root = scratch_root();
    let file = document_in(&root, "a.docx");
    let own = begin_instance(&root, 1000, 1).unwrap();
    publish_open_document(&own.dir, Some(&file)).unwrap();

    assert!(!open_in_another_instance(&root, &own.id, &file));
}

#[test]
fn a_file_that_does_not_exist_is_not_open() {
    let root = scratch_root();
    let own = begin_instance(&root, 1000, 1).unwrap();
    let other = begin_instance(&root, 1000, 2).unwrap();
    let gone = root.join("gone.docx");
    publish_open_document(&other.dir, Some(&gone)).unwrap();

    assert!(!open_in_another_instance(&root, &own.id, &gone));
}

#[test]
fn publishing_writes_the_canonical_path_and_none_removes_it() {
    let root = scratch_root();
    std::fs::create_dir_all(root.join("sub")).unwrap();
    let file = document_in(&root, "a.docx");
    let instance = begin_instance(&root, 1000, 1).unwrap();
    let published = instance.dir.join(OPEN_DOCUMENT);

    publish_open_document(&instance.dir, Some(&root.join("sub").join("..").join("a.docx"))).unwrap();
    let text = std::fs::read_to_string(&published).unwrap();
    assert_eq!(PathBuf::from(text), file.canonicalize().unwrap());
    let leftovers: Vec<_> = std::fs::read_dir(&instance.dir)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().contains("tmp"))
        .collect();
    assert!(leftovers.is_empty());

    publish_open_document(&instance.dir, None).unwrap();
    assert!(!published.exists());
    // Nothing to remove is not an error.
    publish_open_document(&instance.dir, None).unwrap();
}

#[test]
fn publishing_replaces_the_previous_file() {
    let root = scratch_root();
    let first = document_in(&root, "a.docx");
    let second = document_in(&root, "b.docx");
    let own = begin_instance(&root, 1000, 1).unwrap();
    let other = begin_instance(&root, 1000, 2).unwrap();

    publish_open_document(&other.dir, Some(&first)).unwrap();
    publish_open_document(&other.dir, Some(&second)).unwrap();

    assert!(!open_in_another_instance(&root, &own.id, &first));
    assert!(open_in_another_instance(&root, &own.id, &second));
}

// A stand-in for the document portal: <portal>/<doc-id>/<name>, with the host
// path in the extended attribute the portal serves it in.
#[cfg(target_os = "linux")]
fn portal_document(portal: &Path, doc_id: &str, host_path: Option<&[u8]>) -> PathBuf {
    let dir = portal.join(doc_id);
    std::fs::create_dir_all(&dir).unwrap();
    let file = document_in(&dir, "a.docx");
    if let Some(value) = host_path {
        set_portal_host_path(&file, value);
    }
    file
}

#[cfg(target_os = "linux")]
fn set_portal_host_path(file: &Path, value: &[u8]) {
    use std::os::unix::ffi::OsStrExt;
    let file = std::ffi::CString::new(file.as_os_str().as_bytes()).unwrap();
    let set = unsafe {
        libc::setxattr(
            file.as_ptr(),
            PORTAL_HOST_PATH.as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
        )
    };
    assert_eq!(set, 0, "setxattr: {}", std::io::Error::last_os_error());
}

#[cfg(target_os = "linux")]
fn scratch_portal(root: &Path) -> PathBuf {
    let portal = root.join("doc");
    std::fs::create_dir_all(&portal).unwrap();
    portal.canonicalize().unwrap()
}

#[cfg(target_os = "linux")]
#[test]
fn two_doc_ids_of_one_host_file_have_one_identity() {
    let root = scratch_root();
    let portal = scratch_portal(&root);
    let first = portal_document(&portal, "1a2b3c4d", Some(b"/srv/data/a.docx"));
    let second = portal_document(&portal, "5e6f7a8b", Some(b"/srv/data/a.docx"));

    let host = Some(PathBuf::from("/srv/data/a.docx"));
    assert_eq!(file_identity(&first, Some(&portal)), host);
    assert_eq!(file_identity(&second, Some(&portal)), host);
}

#[cfg(target_os = "linux")]
#[test]
fn a_host_path_ending_in_nul_is_the_same_path() {
    let root = scratch_root();
    let portal = scratch_portal(&root);
    let file = portal_document(&portal, "1a2b3c4d", Some(b"/srv/data/a.docx\0"));

    assert_eq!(file_identity(&file, Some(&portal)), Some(PathBuf::from("/srv/data/a.docx")));
}

#[cfg(target_os = "linux")]
#[test]
fn two_host_files_have_two_identities() {
    let root = scratch_root();
    let portal = scratch_portal(&root);
    let first = portal_document(&portal, "1a2b3c4d", Some(b"/srv/data/a.docx"));
    let second = portal_document(&portal, "5e6f7a8b", Some(b"/srv/data/b.docx"));

    assert_ne!(file_identity(&first, Some(&portal)), file_identity(&second, Some(&portal)));
}

#[cfg(target_os = "linux")]
#[test]
fn a_portal_file_without_a_host_path_is_its_canonical_path() {
    let root = scratch_root();
    let portal = scratch_portal(&root);
    let file = portal_document(&portal, "1a2b3c4d", None);

    assert_eq!(file_identity(&file, Some(&portal)), Some(file.canonicalize().unwrap()));
}

#[cfg(target_os = "linux")]
#[test]
fn the_host_path_attribute_counts_only_inside_the_portal() {
    let root = scratch_root();
    let portal = scratch_portal(&root);
    let outside = document_in(&root, "b.docx");
    set_portal_host_path(&outside, b"/srv/data/b.docx");
    let inside = portal_document(&portal, "1a2b3c4d", Some(b"/srv/data/a.docx"));

    assert_eq!(file_identity(&outside, Some(&portal)), Some(outside.canonicalize().unwrap()));
    // Outside Flatpak there is no portal.
    assert_eq!(file_identity(&inside, None), Some(inside.canonicalize().unwrap()));
}

#[test]
fn a_file_that_does_not_exist_has_no_identity() {
    let root = scratch_root();
    assert_eq!(file_identity(&root.join("gone.docx"), Some(&root)), None);
}

#[cfg(target_os = "linux")]
#[test]
fn another_doc_id_of_the_same_host_file_is_open() {
    let root = scratch_root();
    let portal = scratch_portal(&root);
    let theirs = portal_document(&portal, "1a2b3c4d", Some(b"/srv/data/a.docx"));
    let mine = portal_document(&portal, "5e6f7a8b", Some(b"/srv/data/a.docx"));
    let own = begin_instance(&root, 1000, 1).unwrap();
    let other = begin_instance(&root, 1000, 2).unwrap();
    publish_open_document(&other.dir, Some(&theirs)).unwrap();

    assert!(open_in_another_instance_with_portal(&root, &own.id, &mine, Some(&portal)));
}

#[cfg(target_os = "linux")]
#[test]
fn another_doc_id_of_another_host_file_is_not_open() {
    let root = scratch_root();
    let portal = scratch_portal(&root);
    let theirs = portal_document(&portal, "1a2b3c4d", Some(b"/srv/data/a.docx"));
    let mine = portal_document(&portal, "5e6f7a8b", Some(b"/srv/data/b.docx"));
    let own = begin_instance(&root, 1000, 1).unwrap();
    let other = begin_instance(&root, 1000, 2).unwrap();
    publish_open_document(&other.dir, Some(&theirs)).unwrap();

    assert!(!open_in_another_instance_with_portal(&root, &own.id, &mine, Some(&portal)));
}

// A portal older than 1.19.0 serves no host path: two doc-ids stay two files,
// one doc-id stays one, as before.
#[cfg(target_os = "linux")]
#[test]
fn without_host_paths_only_the_same_doc_id_is_open() {
    let root = scratch_root();
    let portal = scratch_portal(&root);
    let theirs = portal_document(&portal, "1a2b3c4d", None);
    let mine = portal_document(&portal, "5e6f7a8b", None);
    let own = begin_instance(&root, 1000, 1).unwrap();
    let other = begin_instance(&root, 1000, 2).unwrap();
    publish_open_document(&other.dir, Some(&theirs)).unwrap();

    assert!(!open_in_another_instance_with_portal(&root, &own.id, &mine, Some(&portal)));
    assert!(open_in_another_instance_with_portal(&root, &own.id, &theirs, Some(&portal)));
}

#[cfg(target_os = "linux")]
#[test]
fn files_outside_the_portal_compare_as_before() {
    let root = scratch_root();
    let portal = scratch_portal(&root);
    let file = document_in(&root, "a.docx");
    let different = document_in(&root, "b.docx");
    let link = root.join("link.docx");
    std::os::unix::fs::symlink(&file, &link).unwrap();
    let own = begin_instance(&root, 1000, 1).unwrap();
    let other = begin_instance(&root, 1000, 2).unwrap();
    publish_open_document(&other.dir, Some(&file)).unwrap();

    assert!(open_in_another_instance_with_portal(&root, &own.id, &file, Some(&portal)));
    assert!(open_in_another_instance_with_portal(&root, &own.id, &link, Some(&portal)));
    assert!(!open_in_another_instance_with_portal(&root, &own.id, &different, Some(&portal)));
}

#[test]
fn publishing_into_a_missing_folder_is_an_error_not_a_panic() {
    let root = scratch_root();
    let file = document_in(&root, "a.docx");
    assert!(publish_open_document(&root.join("missing"), Some(&file)).is_err());
}

// ---------------------------------------------------------------------------
// The file each instance is opening or saving to
// ---------------------------------------------------------------------------

fn claimed_text(instance: &Instance) -> Option<String> {
    std::fs::read_to_string(instance.dir.join(CLAIMED_DOCUMENT)).ok()
}

fn open_document_text(instance: &Instance) -> Option<String> {
    std::fs::read_to_string(instance.dir.join(OPEN_DOCUMENT)).ok()
}

fn canonical_text(path: &Path) -> String {
    path.canonicalize().unwrap().to_str().unwrap().to_string()
}

#[test]
fn an_announcement_is_the_canonical_path_and_goes_with_its_claim() {
    let root = scratch_root();
    std::fs::create_dir_all(root.join("sub")).unwrap();
    let file = document_in(&root, "a.docx");
    let own = begin_instance(&root, 1000, 1).unwrap();

    let claim = claim_document(&root, &own.id, &root.join("sub").join("..").join("a.docx")).unwrap();
    assert_eq!(claimed_text(&own), Some(canonical_text(&file)));
    let leftovers: Vec<_> = std::fs::read_dir(&own.dir)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().contains("tmp"))
        .collect();
    assert!(leftovers.is_empty());

    drop(claim);
    assert_eq!(claimed_text(&own), None);
    assert_eq!(open_document_text(&own), None);
}

#[test]
fn a_file_another_instance_announced_cannot_be_claimed() {
    let root = scratch_root();
    let file = document_in(&root, "a.docx");
    let own = begin_instance(&root, 1000, 1).unwrap();
    let other = begin_instance(&root, 1000, 2).unwrap();
    let theirs = claim_document(&root, &other.id, &file).unwrap();

    assert!(open_in_another_instance(&root, &own.id, &file));
    assert!(claim_document(&root, &own.id, &file).is_none());
    assert_eq!(claimed_text(&own), None);
    drop(theirs);
}

#[test]
fn a_withdrawn_claim_leaves_open_document_as_it_was() {
    let root = scratch_root();
    let opened = document_in(&root, "a.docx");
    let failed = document_in(&root, "b.docx");
    let own = begin_instance(&root, 1000, 1).unwrap();
    let other = begin_instance(&root, 1000, 2).unwrap();
    publish_open_document(&own.dir, Some(&opened)).unwrap();

    let claim = claim_document(&root, &own.id, &failed).unwrap();
    // The open or the save failed.
    drop(claim);

    assert_eq!(claimed_text(&own), None);
    assert_eq!(open_document_text(&own), Some(canonical_text(&opened)));
    assert!(claim_document(&root, &other.id, &failed).is_some());
    assert!(claim_document(&root, &other.id, &opened).is_none());
}

#[test]
fn a_dead_instances_announcement_does_not_count() {
    let root = scratch_root();
    let file = document_in(&root, "a.docx");
    let own = begin_instance(&root, 1000, 1).unwrap();
    let dead = begin_instance(&root, 1000, 2).unwrap();
    let claim = claim_document(&root, &dead.id, &file).unwrap();
    // A crash during the conversion: the lock goes with the process, the
    // folder and the announcement stay.
    dead.lock.lock().unwrap().take();
    std::mem::forget(claim);

    assert!(claimed_text(&dead).is_some());
    assert!(claim_document(&root, &own.id, &file).is_some());
}

#[test]
fn of_two_instances_claiming_one_file_at_once_exactly_one_goes_on() {
    let root = scratch_root();
    let file = document_in(&root, "a.docx");
    let first = begin_instance(&root, 1000, 1).unwrap();
    let second = begin_instance(&root, 1000, 2).unwrap();
    for _ in 0..200 {
        let start = std::sync::Barrier::new(2);
        let claims = std::thread::scope(|scope| {
            let a = scope.spawn(|| {
                start.wait();
                claim_document(&root, &first.id, &file)
            });
            let b = scope.spawn(|| {
                start.wait();
                claim_document(&root, &second.id, &file)
            });
            [a.join().unwrap(), b.join().unwrap()]
        });
        assert_eq!(claims.iter().filter(|claim| claim.is_some()).count(), 1);
    }
}

#[test]
fn a_claim_that_cannot_be_announced_still_goes_on() {
    let root = scratch_root();
    let file = document_in(&root, "a.docx");
    let without_folder = "1000-9";

    let claim = claim_document(&root, without_folder, &file).unwrap();

    assert!(claim.file.is_none());
}

#[test]
fn a_documents_lock_nobody_releases_is_not_waited_on_forever() {
    let root = scratch_root();
    let free = document_in(&root, "a.docx");
    let announced = document_in(&root, "b.docx");
    let own = begin_instance(&root, 1000, 1).unwrap();
    let other = begin_instance(&root, 1000, 2).unwrap();
    let theirs = claim_document(&root, &other.id, &announced).unwrap();
    let held = take_lock(&root.join(DOCUMENTS_LOCK)).unwrap();

    assert!(claim_document(&root, &own.id, &free).is_some());
    // Without the lock the announcement is still seen.
    assert!(claim_document(&root, &own.id, &announced).is_none());
    drop((held, theirs));
}

// --- read copies in the user's cache --------------------------------------------

// What an instance leaves in the cache while a conversion reads its copy.
#[cfg(unix)]
fn read_copies_with_a_copy(read_copies: &Path, instance_id: &str) -> (ReadCopies, PathBuf) {
    let copies = ReadCopies::new(read_copies, instance_id);
    copies.make_private(copies.dir()).unwrap();
    let copy = copies.dir().join("eo-read-copy.pptx");
    std::fs::write(&copy, b"copy").unwrap();
    (copies, copy)
}

#[cfg(unix)]
#[test]
fn read_copies_of_instances_that_are_gone_are_removed() {
    let read_copies = scratch_root().join("cache/read-copies");
    let (_live, live_copy) = read_copies_with_a_copy(&read_copies, "1000-1");
    let (gone, gone_copy) = read_copies_with_a_copy(&read_copies, "1000-2");
    drop(gone);
    std::fs::create_dir_all(read_copies.join("not-an-instance")).unwrap();

    let removed = sweep_read_copies(&read_copies);

    assert_eq!(removed, vec!["1000-2".to_string()]);
    assert!(!gone_copy.exists());
    assert!(live_copy.exists());
    assert!(read_copies.join("not-an-instance").exists());
}

#[cfg(unix)]
#[test]
fn read_copies_of_an_instance_alive_under_another_temp_root_are_kept() {
    let read_copies = scratch_root().join("cache/read-copies");
    let (first_root, second_root) = (scratch_root(), scratch_root());
    let first = begin_instance(&first_root, 1000, 1).unwrap();
    let _second = begin_instance(&second_root, 2000, 2).unwrap();
    let (_copies, copy) = read_copies_with_a_copy(&read_copies, &first.id);
    assert!(!instance_dir(&second_root, &first.id).exists());

    let removed = sweep_read_copies(&read_copies);

    assert!(removed.is_empty(), "{:?}", removed);
    assert_eq!(std::fs::read(&copy).unwrap(), b"copy");
}

#[cfg(unix)]
#[test]
fn read_copies_whose_lock_cannot_be_checked_are_kept() {
    let read_copies = scratch_root().join("cache/read-copies");
    let (gone, copy) = read_copies_with_a_copy(&read_copies, "1000-2");
    drop(gone);
    let unreadable = |_: &Path| Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));

    let removed = sweep_read_copies_with(&read_copies, unreadable);

    assert!(removed.is_empty(), "{:?}", removed);
    assert!(copy.exists());
}

#[test]
fn read_copies_without_a_lock_file_are_kept() {
    let read_copies = scratch_root().join("cache/read-copies");
    let copy = read_copies.join("1000-2/eo-read-copy.pptx");
    std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
    std::fs::write(&copy, b"copy").unwrap();

    let removed = sweep_read_copies(&read_copies);

    assert!(removed.is_empty(), "{:?}", removed);
    assert!(copy.exists());
}

#[cfg(unix)]
#[test]
fn a_read_copies_folder_removed_while_the_instance_runs_is_made_and_locked_again() {
    let read_copies = scratch_root().join("cache/read-copies");
    let (copies, _) = read_copies_with_a_copy(&read_copies, "1000-1");
    std::fs::remove_dir_all(&read_copies).unwrap();

    copies.make_private(copies.dir()).unwrap();

    assert!(is_locked(&copies.dir().join(READ_COPIES_LOCK)));
    assert!(sweep_read_copies(&read_copies).is_empty());
    assert!(copies.dir().is_dir());
}

#[cfg(unix)]
#[test]
fn a_lock_file_that_left_its_folder_is_not_a_lock_on_the_folder() {
    let dir = scratch_root();
    let lock_path = dir.join("instance.lock");
    let first = take_lock_in_place(&lock_path, true).unwrap();
    std::fs::remove_file(&lock_path).unwrap();
    std::fs::write(&lock_path, b"").unwrap();

    assert!(!is_file_at(&first, &lock_path));
    drop(first);
    assert!(take_lock_in_place(&lock_path, false).is_ok());
}
