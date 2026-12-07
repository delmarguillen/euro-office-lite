// The first start of the Store package on a computer that used the installer
// version copies that version's recent files list, window geometry and user
// dictionaries into the package's own data folder. Nothing is moved or
// deleted, an existing file is never replaced, and it runs once. While the
// installer version is still installed, the user is offered, once, the
// Windows settings page that removes it.
#![cfg_attr(not(windows), allow(dead_code))]

use std::path::{Path, PathBuf};

// Written in the package's data folder once the copy has been tried.
pub const MARKER_FILE: &str = "nsis-migration.json";
// Marker field: whether the user was offered to remove the installer version.
const UNINSTALL_OFFERED: &str = "uninstall_offered";

// Dictionaries are a few megabytes per language; anything far beyond that is
// not something the app put there.
const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 512 * 1024 * 1024;
// dictionaries/<language>/<file>, with one level to spare.
const MAX_FOLDER_DEPTH: usize = 3;

// What is copied, by name inside the installer version's data folder.
pub struct Sources<'a> {
    pub files: &'a [&'a str],
    pub folder: &'a str,
}

// Paths relative to the data folder, with / between their parts.
#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    pub copied: Vec<String>,
    pub skipped: Vec<String>,
}

impl Outcome {
    pub fn log_line(&self) -> String {
        format!(
            "installer data copied={} skipped={} [{}]",
            self.copied.len(),
            self.skipped.len(),
            self.skipped.join(", ")
        )
    }
}

// %APPDATA%\<identifier>: where Tauri keeps the app's config and data folders
// on Windows, worked out before Tauri is up.
#[cfg(windows)]
pub fn roaming_dir(identifier: &str) -> Option<PathBuf> {
    let app_data = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(app_data).join(identifier))
}

// Copies `sources` from `installer_dir` into `store_dir`. None when an earlier
// start already did.
pub fn run_once(installer_dir: &Path, store_dir: &Path, sources: &Sources) -> Option<Outcome> {
    let marker = store_dir.join(MARKER_FILE);
    if marker.exists() {
        return None;
    }
    let mut copy = Copy::new(installer_dir, store_dir);
    if installer_dir.is_dir() {
        for name in sources.files {
            copy.file(Path::new(name));
        }
        copy.folder(Path::new(sources.folder));
    }
    let outcome = copy.outcome;
    if let Err(reason) = write_marker(&marker, &outcome) {
        let mut unmarked = outcome;
        unmarked.skipped.push(format!("{MARKER_FILE}: {reason}"));
        return Some(unmarked);
    }
    Some(outcome)
}

fn write_marker(marker: &Path, outcome: &Outcome) -> Result<(), String> {
    if let Some(parent) = marker.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let content = serde_json::json!({
        "copied": outcome.copied,
        "skipped": outcome.skipped,
        UNINSTALL_OFFERED: false,
    });
    std::fs::write(marker, content.to_string()).map_err(|e| e.to_string())
}

fn read_marker(store_dir: &Path) -> Option<serde_json::Value> {
    let text = std::fs::read_to_string(store_dir.join(MARKER_FILE)).ok()?;
    serde_json::from_str(&text).ok()
}

// Whether the offer to remove the installer version is still to be made.
// False without a readable marker: the offer never comes before the copy.
pub fn uninstall_offer_pending(store_dir: &Path) -> bool {
    let Some(marker) = read_marker(store_dir) else {
        return false;
    };
    marker.get(UNINSTALL_OFFERED) == Some(&serde_json::Value::Bool(false))
}

// Records the offer as made, whatever the user answers.
pub fn record_uninstall_offer(store_dir: &Path) -> Result<(), String> {
    let mut marker = read_marker(store_dir).ok_or("no migration marker")?;
    marker[UNINSTALL_OFFERED] = serde_json::Value::Bool(true);
    std::fs::write(store_dir.join(MARKER_FILE), marker.to_string()).map_err(|e| e.to_string())
}

#[cfg(windows)]
#[link(name = "advapi32")]
extern "system" {
    fn RegGetValueW(
        key: isize,
        sub_key: *const u16,
        value: *const u16,
        flags: u32,
        kind: *mut u32,
        data: *mut std::ffi::c_void,
        size: *mut u32,
    ) -> i32;
}

#[cfg(windows)]
const HKEY_CURRENT_USER: isize = 0x8000_0001_u32 as i32 as isize;
// Only a string value is accepted.
#[cfg(windows)]
const RRF_RT_REG_SZ: u32 = 0x2;
#[cfg(windows)]
const ERROR_SUCCESS: i32 = 0;

// Where the NSIS installer records a per-user install of the product.
#[cfg(windows)]
fn uninstall_key(product_name: &str) -> String {
    format!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{product_name}")
}

// The folder the installer version is installed in, as its uninstall entry
// gives it. None when that version is not installed for this user.
#[cfg(windows)]
pub fn installer_location(product_name: &str) -> Option<String> {
    let key = wide(&uninstall_key(product_name));
    let value = wide("InstallLocation");
    let mut size: u32 = 0;
    let probe = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut size,
        )
    };
    if probe != ERROR_SUCCESS || size == 0 {
        return None;
    }
    // `size` is in bytes; one unit more keeps the buffer NUL-terminated.
    let mut buffer = vec![0u16; size as usize / 2 + 1];
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    location_from_wide(&buffer)
}

// Text as the NUL-terminated UTF-16 the Windows API takes.
#[cfg(windows)]
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

// The registry text up to its NUL, without the quotes the installer writes
// around the path. None when nothing is left.
fn location_from_wide(buffer: &[u16]) -> Option<String> {
    let end = buffer.iter().position(|&unit| unit == 0).unwrap_or(buffer.len());
    let text = String::from_utf16_lossy(&buffer[..end]);
    let location = text.trim().trim_matches('"').trim();
    if location.is_empty() {
        return None;
    }
    Some(location.to_string())
}

// The Windows settings page that lists installed apps. Through explorer, as a
// program outside the package; the uninstaller itself is never started from
// here, where it would inherit the package's private view of the registry.
#[cfg(windows)]
pub fn open_installed_apps() -> std::io::Result<()> {
    std::process::Command::new("explorer.exe")
        .arg("ms-settings:appsfeatures")
        .spawn()
        .map(|_| ())
}

struct Copy<'a> {
    from: &'a Path,
    to: &'a Path,
    bytes_left: u64,
    outcome: Outcome,
}

impl<'a> Copy<'a> {
    fn new(from: &'a Path, to: &'a Path) -> Copy<'a> {
        Copy {
            from,
            to,
            bytes_left: MAX_TOTAL_BYTES,
            outcome: Outcome::default(),
        }
    }

    fn skip(&mut self, relative: &Path, reason: &str) {
        self.outcome.skipped.push(format!("{}: {}", slashed(relative), reason));
    }

    // One regular file. A missing source is the normal case and is not
    // reported; a link or a folder under that name is.
    fn file(&mut self, relative: &Path) {
        let source = self.from.join(relative);
        let Ok(metadata) = std::fs::symlink_metadata(&source) else {
            return;
        };
        if !metadata.is_file() {
            return self.skip(relative, "not a regular file");
        }
        let destination = self.to.join(relative);
        if std::fs::symlink_metadata(&destination).is_ok() {
            return self.skip(relative, "already there");
        }
        let size = metadata.len();
        if size > MAX_FILE_BYTES || size > self.bytes_left {
            return self.skip(relative, "too large");
        }
        if let Err(reason) = copy_file(&source, &destination) {
            return self.skip(relative, &reason);
        }
        self.bytes_left -= size;
        self.outcome.copied.push(slashed(relative));
    }

    // A folder and what it holds, links left out. A missing one is the normal
    // case.
    fn folder(&mut self, relative: &Path) {
        let mut pending = vec![(relative.to_path_buf(), 1)];
        while let Some((folder, depth)) = pending.pop() {
            let source = self.from.join(&folder);
            let Ok(metadata) = std::fs::symlink_metadata(&source) else {
                continue;
            };
            if !metadata.is_dir() {
                self.skip(&folder, "not a plain folder");
                continue;
            }
            if depth > MAX_FOLDER_DEPTH {
                self.skip(&folder, "too deep");
                continue;
            }
            for name in entry_names(&source) {
                let entry = folder.join(&name);
                let is_dir = std::fs::symlink_metadata(self.from.join(&entry))
                    .map(|metadata| metadata.is_dir())
                    .unwrap_or(false);
                if is_dir {
                    pending.push((entry, depth + 1));
                } else {
                    self.file(&entry);
                }
            }
        }
    }
}

// The names in a folder, sorted so the outcome does not depend on the disk.
fn entry_names(folder: &Path) -> Vec<std::ffi::OsString> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut names: Vec<_> = entries.flatten().map(|entry| entry.file_name()).collect();
    names.sort();
    names
}

// A copy that failed half way leaves nothing behind.
fn copy_file(source: &Path, destination: &Path) -> Result<(), String> {
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    if let Err(e) = std::fs::copy(source, destination) {
        let _ = std::fs::remove_file(destination);
        return Err(e.to_string());
    }
    Ok(())
}

fn slashed(relative: &Path) -> String {
    relative.to_string_lossy().replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCES: Sources = Sources {
        files: &["recent-files.json", ".window-state.json"],
        folder: "dictionaries",
    };

    // <scratch>/installer and <scratch>/store; only the first one exists.
    fn scratch(name: &str) -> (PathBuf, PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "eo-store-migration-{}-{}",
            name,
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let installer = root.join("installer");
        std::fs::create_dir_all(&installer).unwrap();
        (root.clone(), installer, root.join("store"))
    }

    fn put(path: &Path, content: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    fn marker(store: &Path) -> serde_json::Value {
        let text = std::fs::read_to_string(store.join(MARKER_FILE)).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    #[test]
    fn the_settings_and_dictionaries_are_copied_once() {
        let (root, installer, store) = scratch("copies");
        put(&installer.join("recent-files.json"), b"recent");
        put(&installer.join(".window-state.json"), b"window");
        put(&installer.join("dictionaries/es_ES/es_ES.dic"), b"dic");
        put(&installer.join("dictionaries/es_ES/es_ES.aff"), b"aff");
        put(&installer.join("recover/session/doc.bin"), b"other app's session");

        let outcome = run_once(&installer, &store, &SOURCES).unwrap();

        assert_eq!(
            outcome.copied,
            [
                "recent-files.json",
                ".window-state.json",
                "dictionaries/es_ES/es_ES.aff",
                "dictionaries/es_ES/es_ES.dic"
            ]
        );
        assert_eq!(outcome.skipped, Vec::<String>::new());
        assert_eq!(std::fs::read(store.join("recent-files.json")).unwrap(), b"recent");
        assert_eq!(std::fs::read(store.join("dictionaries/es_ES/es_ES.dic")).unwrap(), b"dic");
        assert!(!store.join("recover").exists());
        // The installer version keeps everything.
        assert_eq!(std::fs::read(installer.join("recent-files.json")).unwrap(), b"recent");
        assert_eq!(marker(&store)["copied"].as_array().unwrap().len(), 4);

        // A second start changes nothing, even with new files to copy.
        std::fs::remove_file(store.join("recent-files.json")).unwrap();
        assert_eq!(run_once(&installer, &store, &SOURCES), None);
        assert!(!store.join("recent-files.json").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_computer_without_the_installer_version_only_gets_the_marker() {
        let (root, installer, store) = scratch("no-installer");
        std::fs::remove_dir_all(&installer).unwrap();

        let outcome = run_once(&installer, &store, &SOURCES).unwrap();

        assert_eq!(outcome, Outcome::default());
        assert_eq!(marker(&store)["copied"].as_array().unwrap().len(), 0);
        assert_eq!(run_once(&installer, &store, &SOURCES), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_file_the_package_already_has_is_kept() {
        let (root, installer, store) = scratch("existing");
        put(&installer.join("recent-files.json"), b"installer");
        put(&store.join("recent-files.json"), b"store");

        let outcome = run_once(&installer, &store, &SOURCES).unwrap();

        assert_eq!(outcome.copied, Vec::<String>::new());
        assert_eq!(outcome.skipped, ["recent-files.json: already there"]);
        assert_eq!(std::fs::read(store.join("recent-files.json")).unwrap(), b"store");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_folder_nested_too_deep_is_left_out() {
        let (root, installer, store) = scratch("deep");
        put(&installer.join("dictionaries/a/b/kept.dic"), b"kept");
        put(&installer.join("dictionaries/a/b/c/lost.dic"), b"lost");

        let outcome = run_once(&installer, &store, &SOURCES).unwrap();

        assert_eq!(outcome.copied, ["dictionaries/a/b/kept.dic"]);
        assert_eq!(outcome.skipped, ["dictionaries/a/b/c: too deep"]);
        assert!(!store.join("dictionaries/a/b/c").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_file_over_the_size_limit_is_left_out() {
        let (root, installer, store) = scratch("large");
        let large = std::fs::File::create(installer.join("recent-files.json")).unwrap();
        large.set_len(MAX_FILE_BYTES + 1).unwrap();
        drop(large);
        put(&installer.join(".window-state.json"), b"window");

        let outcome = run_once(&installer, &store, &SOURCES).unwrap();

        assert_eq!(outcome.copied, [".window-state.json"]);
        assert_eq!(outcome.skipped, ["recent-files.json: too large"]);
        assert!(!store.join("recent-files.json").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    // A link could point anywhere on the disk: neither a linked file nor a
    // linked folder is followed.
    #[cfg(unix)]
    #[test]
    fn links_are_not_followed() {
        let (root, installer, store) = scratch("links");
        let outside = root.join("outside");
        put(&outside.join("secret.dic"), b"secret");
        std::os::unix::fs::symlink(outside.join("secret.dic"), installer.join("recent-files.json"))
            .unwrap();
        std::fs::create_dir_all(installer.join("dictionaries")).unwrap();
        std::os::unix::fs::symlink(&outside, installer.join("dictionaries/linked")).unwrap();
        put(&installer.join("dictionaries/es_ES/es_ES.dic"), b"dic");

        let outcome = run_once(&installer, &store, &SOURCES).unwrap();

        assert_eq!(outcome.copied, ["dictionaries/es_ES/es_ES.dic"]);
        assert_eq!(
            outcome.skipped,
            [
                "recent-files.json: not a regular file",
                "dictionaries/linked: not a regular file"
            ]
        );
        assert!(!store.join("dictionaries/linked").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_uninstall_offer_is_pending_until_recorded() {
        let (root, installer, store) = scratch("offer");
        assert!(!uninstall_offer_pending(&store));
        assert!(record_uninstall_offer(&store).is_err());

        run_once(&installer, &store, &SOURCES).unwrap();
        assert!(uninstall_offer_pending(&store));

        record_uninstall_offer(&store).unwrap();
        assert!(!uninstall_offer_pending(&store));
        // The record of what was copied is kept.
        assert!(marker(&store)["copied"].is_array());
        assert_eq!(run_once(&installer, &store, &SOURCES), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_marker_that_cannot_be_read_makes_no_offer() {
        let (root, _installer, store) = scratch("broken-marker");
        put(&store.join(MARKER_FILE), b"not json");

        assert!(!uninstall_offer_pending(&store));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_install_location_loses_its_quotes() {
        let wide = |text: &str| text.encode_utf16().chain([0, 0x41]).collect::<Vec<u16>>();

        assert_eq!(
            location_from_wide(&wide(r#""C:\Users\u\AppData\Local\Euro-Office-Lite""#)).as_deref(),
            Some(r"C:\Users\u\AppData\Local\Euro-Office-Lite")
        );
        assert_eq!(location_from_wide(&wide(r"D:\Apps\EOL")).as_deref(), Some(r"D:\Apps\EOL"));
        assert_eq!(location_from_wide(&wide(r#""""#)), None);
        assert_eq!(location_from_wide(&[]), None);
    }

    #[test]
    fn the_log_line_counts_and_names_what_was_skipped() {
        let outcome = Outcome {
            copied: vec!["recent-files.json".to_string()],
            skipped: vec!["dictionaries/x: too deep".to_string()],
        };

        assert_eq!(
            outcome.log_line(),
            "installer data copied=1 skipped=1 [dictionaries/x: too deep]"
        );
    }
}
