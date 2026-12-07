use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use tauri::{AppHandle, Manager};

// The folder the user drops language folders into, under the app data
// directory. Same layout as the Euro-Office/dictionaries repo, so a language
// folder can be copied across without renaming anything.
pub const DIR_NAME: &str = "dictionaries";

#[derive(Serialize)]
pub struct UserDictionaries {
    pub valid: Vec<String>,
    pub skipped: Vec<String>,
    // Folders with no spelling pair that still carry hyph_<folder>.dic: the
    // handler serves them for hyphenation only.
    pub hyphenation_only: Vec<String>,
}

// A dictionary folder name as the dictionaries repo spells it: a locale like
// uk_UA or es_ES. This whitelist is the security boundary of the handler
// branch that reads the user's disk, so it is stated as what IS allowed:
// every character a traversal needs (the dot of "..", both separators, the
// colon of "C:") is simply absent from it, and no normalization pass has to be
// trusted to have caught every spelling of the same escape.
pub fn is_folder_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

// <stem>.aff or <stem>.dic, the two files hunspell loads. Nothing else in the
// folder is served: the worker never asks for the licenses or the README, and
// a narrower door is a smaller one to guard.
pub fn is_file_name(name: &str) -> bool {
    let mut parts = name.rsplitn(2, '.');
    let ext = match parts.next() {
        Some(ext) => ext,
        None => return false,
    };
    let stem = match parts.next() {
        Some(stem) => stem,
        None => return false,
    };
    (ext == "aff" || ext == "dic") && is_folder_name(stem)
}

// "dictionaries/uk_UA/uk_UA.aff" -> ("uk_UA", "uk_UA.aff"). Anything that is
// not exactly <folder>/<file> under the prefix, with both halves on the
// whitelist, is refused here and answered with a 404. The caller passes the
// already percent-decoded path, so an escape spelled %2e%2e arrives as ".."
// and is rejected like any other.
pub fn split_request(path: &str) -> Option<(String, String)> {
    let rest = path.strip_prefix("dictionaries/")?;
    let mut parts = rest.split('/');
    let folder = parts.next()?;
    let file = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    if !is_folder_name(folder) || !is_file_name(file) {
        return None;
    }
    Some((folder.to_string(), file.to_string()))
}

// Bundled hyphenation patterns that are served under another language's name.
// de_AT and de_CH ship the same hyphenation patterns as de_DE upstream; only the
// two header comment lines naming the file and the language differ. nn_NO's
// hyph_nn_NO.dic is byte-for-byte nb_NO's hyph_nb_NO.dic.
const HYPHENATION_ALIASES: &[(&str, &str)] =
    &[("de_AT", "de_DE"), ("de_CH", "de_DE"), ("nn_NO", "nb_NO")];

// The folder whose patterns answer <folder>/hyph_<folder>.dic, when that is an
// aliased language. Spellcheck files never match: their names do not start
// with hyph_, and a de_CH.aff cannot be answered with de_DE's word list.
fn hyphenation_alias(folder: &str, file: &str) -> Option<&'static str> {
    if file != format!("hyph_{}.dic", folder) {
        return None;
    }
    HYPHENATION_ALIASES
        .iter()
        .find(|(from, _)| *from == folder)
        .map(|(_, to)| *to)
}

// The path of the bundled asset that answers <folder>/<file>. Only the lookup
// in the bundle goes through the alias: the user's own folder is read under the
// requested name before this is reached. The resolved name goes back through
// split_request, so an alias can never name what the whitelist refuses.
pub fn bundled_asset_path(folder: &str, file: &str) -> Option<String> {
    let (folder, file) = match hyphenation_alias(folder, file) {
        Some(target) => (target.to_string(), format!("hyph_{}.dic", target)),
        None => (folder.to_string(), file.to_string()),
    };
    let request = format!("{}/{}/{}", DIR_NAME, folder, file);
    split_request(&request)?;
    Some(format!("/{}", request))
}

// A folder counts only when it carries the pair hunspell needs. Half a
// dictionary is worse than none: the worker's loader waits for both files
// before it reports a language ready, so an incomplete folder would leave its
// queue stalled, and a language that loaded nothing answers every word wrong
// rather than not at all. Both failure modes are avoided by never offering
// such a folder to the bridge in the first place.
pub fn classify(folders: &[(String, Vec<String>)]) -> (Vec<String>, Vec<String>) {
    let mut valid = Vec::new();
    let mut skipped = Vec::new();
    for (name, files) in folders {
        if !is_folder_name(name) {
            skipped.push(name.clone());
            continue;
        }
        let aff = format!("{}.aff", name);
        let dic = format!("{}.dic", name);
        if files.iter().any(|f| f == &aff) && files.iter().any(|f| f == &dic) {
            valid.push(name.clone());
        } else {
            skipped.push(name.clone());
        }
    }
    valid.sort();
    skipped.sort();
    (valid, skipped)
}

fn is_hyphenation_only(folders: &[(String, Vec<String>)], name: &str) -> bool {
    let patterns = format!("hyph_{}.dic", name);
    is_folder_name(name)
        && folders
            .iter()
            .any(|(folder, files)| folder == name && files.contains(&patterns))
}

// Tauri's asset resolver does not answer "no such asset": when a path is
// missing it falls back to <path>.html, then to <path>/index.html, and finally
// to index.html itself, which is how a single page app keeps its routes
// working. A dictionary request has no business taking that road, and letting
// it would be the worst kind of wrong: the worker would receive 200 with the
// start screen's markup in it, hand that to hunspell as a dictionary and start
// underlining correct words instead of simply checking nothing. The bridge
// already never asks for a language it has not seen, so this is the second
// lock on the same door.
//
// The test is on the bytes and not on the mime type, which was the first
// attempt and was wrong in the worst direction: MimeType::parse_from_uri falls
// back to text/html for EVERY extension it does not know, and it knows neither
// .aff nor .dic, so a perfectly good bundled dictionary is announced as HTML
// exactly like the fallback page. Judging by mime therefore rejected en_US and
// es_ES too, the worker sat waiting on a 404 that never resolves, and spell
// check died for the languages that ship with the app. The content tells the
// two apart with no ambiguity: the fallback is an HTML document, an .aff opens
// with a comment or a directive and a .dic with its word count.
pub fn is_dictionary_asset(bytes: &[u8]) -> bool {
    asset_problem(bytes).is_none()
}

fn asset_problem(bytes: &[u8]) -> Option<&'static str> {
    let start = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace() && !matches!(b, 0xEF | 0xBB | 0xBF))
        .unwrap_or(bytes.len());
    let head: Vec<u8> = bytes[start..]
        .iter()
        .take(9)
        .map(|b| b.to_ascii_lowercase())
        .collect();
    if head.is_empty() {
        return Some("empty file");
    }
    if head.starts_with(b"<!doctype") || head.starts_with(b"<html") {
        return Some("an HTML page, not a dictionary");
    }
    None
}

// libhyphen reads the first line of a pattern file as the name of its
// encoding (UTF-8, ISO8859-1, microsoft-cp1251...). When that line is not one,
// loading returns no dictionary, and sdkjs then hyphenates with a null result
// and can loop forever. So a file that cannot open with an encoding name is
// never served as hyphenation patterns.
pub fn is_hyphenation_dictionary(bytes: &[u8]) -> bool {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let first_line = bytes.split(|b| *b == b'\n').next().unwrap_or(&[]);
    let first_line = first_line.strip_suffix(b"\r").unwrap_or(first_line);
    if first_line.is_empty() || first_line.len() > 32 {
        return false;
    }
    // Every encoding name has a letter; the word count opening a .dic does not.
    let has_letter = first_line.iter().any(|b| b.is_ascii_alphabetic());
    has_letter
        && first_line
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
}

fn is_hyphenation_file(file: &str) -> bool {
    file.starts_with("hyph_")
}

// Whether these bytes may answer a request for <file>. The name is the one
// requested, not the one read: an aliased hyph_de_CH.dic is judged as
// hyphenation patterns even though its bytes come from de_DE.
pub fn is_servable(file: &str, bytes: &[u8]) -> bool {
    rejection_reason(file, bytes).is_none()
}

fn rejection_reason(file: &str, bytes: &[u8]) -> Option<&'static str> {
    if let Some(problem) = asset_problem(bytes) {
        return Some(problem);
    }
    if is_hyphenation_file(file) && !is_hyphenation_dictionary(bytes) {
        return Some("no encoding name on the first line");
    }
    None
}

// Once per file and session: the worker asks for the same file again for
// every document, and a line each time would bury the others.
fn is_first_report(folder: &str, file: &str) -> bool {
    static REPORTED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let reported = REPORTED.get_or_init(Mutex::default);
    match reported.lock() {
        Ok(mut seen) => seen.insert(format!("{}/{}", folder, file)),
        Err(_) => false,
    }
}

// A broken file in the user's folder is treated as absent, so the request
// falls through to the bundled dictionary (or a 404) instead of hiding it.
// The log is the only place the user can learn why theirs was not used.
fn accept_user_bytes(folder: &str, file: &str, bytes: Vec<u8>) -> Option<Vec<u8>> {
    let Some(reason) = rejection_reason(file, &bytes) else {
        return Some(bytes);
    };
    if is_first_report(folder, file) {
        crate::temp_layout::append_log(&format!(
            "[DICT] user file not used: {}/{}: {}",
            folder, file, reason
        ));
    }
    None
}

pub fn user_dir(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_data_dir().ok().map(|dir| dir.join(DIR_NAME))
}

pub fn read_user_file(app: &AppHandle, folder: &str, file: &str) -> Option<Vec<u8>> {
    let bytes = std::fs::read(user_dir(app)?.join(folder).join(file)).ok()?;
    accept_user_bytes(folder, file, bytes)
}

// A missing directory is the normal case, not an error: almost nobody has one.
fn scan(dir: &Path) -> Vec<(String, Vec<String>)> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return Vec::new(),
    };
    let mut folders = Vec::new();
    for entry in entries.flatten() {
        if !entry.path().is_dir() {
            continue;
        }
        let name = match entry.file_name().into_string() {
            Ok(name) => name,
            Err(_) => continue,
        };
        // An empty file counts as absent. A zero byte .aff or .dic is not a
        // dictionary the worker can refuse: it loads, hunspell recognises
        // nothing, and every word in the document comes back wrong. Reporting
        // the folder as skipped is the only answer that cannot underline
        // correct text.
        let mut files = Vec::new();
        if let Ok(inner) = std::fs::read_dir(entry.path()) {
            for file in inner.flatten() {
                let has_bytes = file.metadata().map(|meta| meta.len() > 0).unwrap_or(false);
                if !has_bytes {
                    continue;
                }
                if let Ok(file_name) = file.file_name().into_string() {
                    files.push(file_name);
                }
            }
        }
        folders.push((name, files));
    }
    folders
}

// The bridge logs both lists, so a folder that was ignored says so in
// js-debug.log instead of failing silently.
#[tauri::command]
pub async fn list_user_dictionaries(app: AppHandle) -> UserDictionaries {
    let dir = match user_dir(&app) {
        Some(dir) => dir,
        None => {
            return UserDictionaries {
                valid: Vec::new(),
                skipped: Vec::new(),
                hyphenation_only: Vec::new(),
            }
        }
    };
    let folders = scan(&dir);
    let (valid, skipped) = classify(&folders);
    let (hyphenation_only, skipped) = skipped
        .into_iter()
        .partition(|name| is_hyphenation_only(&folders, name));
    UserDictionaries {
        valid,
        skipped,
        hyphenation_only,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str, files: &[&str]) -> (String, Vec<String>) {
        (
            name.to_string(),
            files.iter().map(|f| f.to_string()).collect(),
        )
    }

    #[test]
    fn accepts_the_locale_names_the_repo_uses() {
        assert!(is_folder_name("uk_UA"));
        assert!(is_folder_name("es_ES"));
        assert!(is_folder_name("ca_ES_valencia"));
        assert!(is_folder_name("az_Latn_AZ"));
        assert!(is_folder_name("en-GB"));
    }

    #[test]
    fn rejects_traversal_in_the_folder_name() {
        assert!(!is_folder_name(".."));
        assert!(!is_folder_name("."));
        assert!(!is_folder_name("../etc"));
        assert!(!is_folder_name("..\\windows"));
        assert!(!is_folder_name("/etc"));
        assert!(!is_folder_name("C:"));
        assert!(!is_folder_name("uk_UA/.."));
        assert!(!is_folder_name(""));
        assert!(!is_folder_name("a".repeat(65).as_str()));
    }

    #[test]
    fn accepts_only_the_two_hunspell_files() {
        assert!(is_file_name("uk_UA.aff"));
        assert!(is_file_name("uk_UA.dic"));
        assert!(is_file_name("hyph_uk_UA.dic"));
        assert!(!is_file_name("license.txt"));
        assert!(!is_file_name("uk_UA"));
        assert!(!is_file_name(".aff"));
        assert!(!is_file_name("uk_UA.aff.exe"));
        assert!(!is_file_name("../uk_UA.aff"));
        assert!(!is_file_name("..\\uk_UA.dic"));
    }

    #[test]
    fn splits_a_well_formed_request() {
        assert_eq!(
            split_request("dictionaries/uk_UA/uk_UA.aff"),
            Some(("uk_UA".to_string(), "uk_UA.aff".to_string()))
        );
    }

    // The URL sdkjs builds for a hyphenation dictionary: <base><name>/hyph_<name>.dic.
    #[test]
    fn splits_a_hyphenation_request() {
        assert_eq!(
            split_request("dictionaries/de_CH/hyph_de_CH.dic"),
            Some(("de_CH".to_string(), "hyph_de_CH.dic".to_string()))
        );
    }

    #[test]
    fn refuses_traversal_around_a_hyphenation_file() {
        assert_eq!(split_request("dictionaries/../hyph_de_CH.dic"), None);
        assert_eq!(split_request("dictionaries/de_CH/../hyph_de_CH.dic"), None);
        assert_eq!(
            split_request("dictionaries/de_CH/../../hyph_de_CH.dic"),
            None
        );
        assert_eq!(split_request("dictionaries/de_CH/..hyph_de_CH.dic"), None);
        assert_eq!(split_request("dictionaries/de_CH/hyph_de_CH.dic/.."), None);
    }

    #[test]
    fn refuses_everything_that_is_not_folder_slash_file() {
        assert_eq!(split_request("dictionaries/uk_UA"), None);
        assert_eq!(split_request("dictionaries/uk_UA/nested/uk_UA.aff"), None);
        assert_eq!(split_request("dictionaries//uk_UA.aff"), None);
        assert_eq!(split_request("dictionaries/"), None);
        assert_eq!(split_request("docmedia/image1.png"), None);
        assert_eq!(split_request("dictionariesX/uk_UA/uk_UA.aff"), None);
    }

    // The percent-decoded spellings arrive here already decoded, so these are
    // the exact strings the handler sees for an attempted escape.
    #[test]
    fn refuses_traversal_through_the_request_path() {
        assert_eq!(split_request("dictionaries/../../etc/passwd"), None);
        assert_eq!(split_request("dictionaries/../recent-files.json"), None);
        // Two components and a real extension, so only the name whitelist
        // stands between this one and the parent directory.
        assert_eq!(split_request("dictionaries/../uk_UA.aff"), None);
        assert_eq!(split_request("dictionaries/uk_UA/../uk_UA.dic"), None);
        assert_eq!(
            split_request("dictionaries/uk_UA/../../../etc/passwd"),
            None
        );
        assert_eq!(split_request("dictionaries/..\\..\\secret.aff"), None);
        assert_eq!(split_request("dictionaries//etc/passwd"), None);
        assert_eq!(split_request("dictionaries/C:/Windows/win.ini"), None);
        assert_eq!(split_request("dictionaries/uk_UA/%2e%2e/x.aff"), None);
    }

    #[test]
    fn a_folder_is_valid_only_with_both_files() {
        let (valid, skipped) = classify(&[
            folder("uk_UA", &["uk_UA.aff", "uk_UA.dic", "license.txt"]),
            folder("de_DE", &["de_DE.aff"]),
            folder("fr_FR", &["fr_FR.dic"]),
            folder("empty", &[]),
        ]);
        assert_eq!(valid, vec!["uk_UA"]);
        assert_eq!(skipped, vec!["de_DE", "empty", "fr_FR"]);
    }

    #[test]
    fn a_folder_with_only_hyphenation_patterns_is_not_a_skipped_one() {
        let folders = [
            folder("xx_YY", &["hyph_xx_YY.dic"]),
            folder("de_DE", &["de_DE.aff"]),
            folder("fr_FR", &["hyph_de_DE.dic"]),
            folder("../evil", &["hyph_../evil.dic"]),
        ];
        assert!(is_hyphenation_only(&folders, "xx_YY"));
        assert!(!is_hyphenation_only(&folders, "de_DE"));
        assert!(!is_hyphenation_only(&folders, "fr_FR"));
        assert!(!is_hyphenation_only(&folders, "../evil"));
    }

    #[test]
    fn a_folder_whose_files_carry_another_name_is_skipped() {
        let (valid, skipped) = classify(&[folder("ukrainian", &["uk_UA.aff", "uk_UA.dic"])]);
        assert!(valid.is_empty());
        assert_eq!(skipped, vec!["ukrainian"]);
    }

    #[test]
    fn an_unusable_folder_name_is_reported_not_served() {
        let (valid, skipped) = classify(&[folder("../evil", &["../evil.aff", "../evil.dic"])]);
        assert!(valid.is_empty());
        assert_eq!(skipped, vec!["../evil"]);
    }

    // The exact bytes the start screen answered with on Ubuntu when a missing
    // language was requested through the old, mime based test.
    #[test]
    fn the_single_page_fallback_is_not_a_dictionary() {
        assert!(!is_dictionary_asset(b"<!DOCTYPE html><html lang=\"es\">"));
        assert!(!is_dictionary_asset(b"<html><body>x</body></html>"));
        assert!(!is_dictionary_asset(b"<!doctype html>"));
        assert!(!is_dictionary_asset(b"\n  <!DOCTYPE html>"));
        assert!(!is_dictionary_asset(b"\xef\xbb\xbf<!DOCTYPE html>"));
        assert!(!is_dictionary_asset(b""));
    }

    // Real openings: en_US.aff starts with a comment, uk_UA.aff with a
    // directive, and every .dic with the number of words it holds.
    #[test]
    fn a_real_dictionary_is_kept() {
        assert!(is_dictionary_asset(b"# 2024-01-29 (Marco A.G.Pinto)"));
        assert!(is_dictionary_asset(b"SET UTF-8\nTRY esiaonrtlc"));
        assert!(is_dictionary_asset(b"336673\n+cs=word/j"));
        assert!(is_dictionary_asset(b"49435\nabandon"));
    }

    #[test]
    fn an_aliased_hyphenation_request_is_served_from_its_target() {
        assert_eq!(
            bundled_asset_path("de_CH", "hyph_de_CH.dic"),
            Some("/dictionaries/de_DE/hyph_de_DE.dic".to_string())
        );
        assert_eq!(
            bundled_asset_path("de_AT", "hyph_de_AT.dic"),
            Some("/dictionaries/de_DE/hyph_de_DE.dic".to_string())
        );
        assert_eq!(
            bundled_asset_path("nn_NO", "hyph_nn_NO.dic"),
            Some("/dictionaries/nb_NO/hyph_nb_NO.dic".to_string())
        );
    }

    #[test]
    fn a_language_without_alias_keeps_its_own_path() {
        assert_eq!(
            bundled_asset_path("de_DE", "hyph_de_DE.dic"),
            Some("/dictionaries/de_DE/hyph_de_DE.dic".to_string())
        );
        assert_eq!(
            bundled_asset_path("lt_LT", "hyph_lt_LT.dic"),
            Some("/dictionaries/lt_LT/hyph_lt_LT.dic".to_string())
        );
    }

    #[test]
    fn a_spellcheck_file_is_never_aliased() {
        assert_eq!(
            bundled_asset_path("de_CH", "de_CH.aff"),
            Some("/dictionaries/de_CH/de_CH.aff".to_string())
        );
        assert_eq!(
            bundled_asset_path("de_CH", "de_CH.dic"),
            Some("/dictionaries/de_CH/de_CH.dic".to_string())
        );
        assert_eq!(
            bundled_asset_path("nn_NO", "nn_NO.dic"),
            Some("/dictionaries/nn_NO/nn_NO.dic".to_string())
        );
    }

    // Only <lang>/hyph_<lang>.dic is aliased: another language's file under an
    // aliased folder is looked up where it was asked for.
    #[test]
    fn a_mismatched_hyphenation_name_is_not_aliased() {
        assert_eq!(
            bundled_asset_path("de_CH", "hyph_de_AT.dic"),
            Some("/dictionaries/de_CH/hyph_de_AT.dic".to_string())
        );
    }

    #[test]
    fn a_traversal_is_refused_before_and_after_the_alias() {
        assert_eq!(bundled_asset_path("..", "hyph_...dic"), None);
        assert_eq!(bundled_asset_path("..", "hyph_de_CH.dic"), None);
        assert_eq!(bundled_asset_path("de_CH", "../hyph_de_CH.dic"), None);
        assert_eq!(split_request("dictionaries/de_CH/../hyph_de_CH.dic"), None);
    }

    // Every alias must point at a folder that ships, and must not shadow one:
    // a bundled de_CH folder would never be read.
    #[test]
    fn every_alias_target_ships_and_no_alias_source_does() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/dictionaries");
        let listed = std::fs::read_to_string(root.join("hyphenation.json")).unwrap();
        for (from, to) in HYPHENATION_ALIASES {
            assert!(split_request(&format!("dictionaries/{}/hyph_{}.dic", from, from)).is_some());
            assert!(split_request(&format!("dictionaries/{}/hyph_{}.dic", to, to)).is_some());
            let target = root.join(to).join(format!("hyph_{}.dic", to));
            assert!(target.is_file(), "{}", to);
            assert!(listed.contains(&format!("\"{}\"", to)), "{}", to);
            assert!(!root.join(from).exists(), "{}", from);
            assert!(!listed.contains(&format!("\"{}\"", from)), "{}", from);
        }
    }

    #[test]
    fn every_bundled_hyphenation_dictionary_names_its_encoding() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/dictionaries");
        let mut found = 0;
        for entry in std::fs::read_dir(&root).unwrap().flatten() {
            let name = entry.file_name().into_string().unwrap();
            let path = entry.path().join(format!("hyph_{}.dic", name));
            if !path.is_file() {
                continue;
            }
            let bytes = std::fs::read(&path).unwrap();
            assert!(is_hyphenation_dictionary(&bytes), "{}", name);
            found += 1;
        }
        assert_eq!(found, 31);
    }

    #[test]
    fn a_file_without_an_encoding_line_is_not_hyphenation_patterns() {
        assert!(!is_hyphenation_dictionary(b""));
        assert!(!is_hyphenation_dictionary(
            b"<!DOCTYPE html><html lang=\"es\">"
        ));
        assert!(!is_hyphenation_dictionary(b"49435\nabandon"));
        assert!(!is_hyphenation_dictionary(b"1234-5_6\n"));
        assert!(!is_hyphenation_dictionary(b"\x00\x01\x02UTF-8\n"));
        assert!(!is_hyphenation_dictionary(b"\xff\xfeU\x00T\x00F\x00"));
        assert!(!is_hyphenation_dictionary(
            b"Hello world, this is not a dictionary"
        ));
    }

    #[test]
    fn a_rejected_user_file_says_why() {
        assert_eq!(rejection_reason("de_CH.dic", b""), Some("empty file"));
        assert_eq!(rejection_reason("de_CH.aff", b" \n"), Some("empty file"));
        assert_eq!(
            rejection_reason("de_CH.dic", b"<!DOCTYPE html>"),
            Some("an HTML page, not a dictionary")
        );
        assert_eq!(
            rejection_reason("hyph_de_CH.dic", b"49435\nabandon"),
            Some("no encoding name on the first line")
        );
        assert_eq!(rejection_reason("hyph_de_CH.dic", b"UTF-8\n.ab1"), None);
        assert_eq!(rejection_reason("de_CH.dic", b"49435\nabandon"), None);
    }

    #[test]
    fn a_rejected_file_is_reported_once_per_session() {
        assert!(is_first_report("report_once", "a.dic"));
        assert!(!is_first_report("report_once", "a.dic"));
        assert!(is_first_report("report_once", "b.dic"));
        assert!(is_first_report("report_other", "a.dic"));
    }

    #[test]
    fn an_encoding_line_opens_hyphenation_patterns() {
        assert!(is_hyphenation_dictionary(b"UTF-8\n.a1b"));
        assert!(is_hyphenation_dictionary(b"ISO8859-1\r\nLEFTHYPHENMIN 2"));
        assert!(is_hyphenation_dictionary(b"\xef\xbb\xbfmicrosoft-cp1251\n"));
        assert!(is_hyphenation_dictionary(b"KOI8-R\n"));
    }

    #[test]
    fn a_broken_user_hyphenation_file_counts_as_absent() {
        assert_eq!(
            accept_user_bytes("de_CH", "hyph_de_CH.dic", Vec::new()),
            None
        );
        assert_eq!(
            accept_user_bytes("de_CH", "hyph_de_CH.dic", b"<!DOCTYPE html>".to_vec()),
            None
        );
        assert_eq!(
            accept_user_bytes(
                "de_CH",
                "hyph_de_CH.dic",
                b"Hello world, this is not a dictionary".to_vec()
            ),
            None
        );
    }

    #[test]
    fn a_valid_user_file_is_served() {
        let patterns = b"UTF-8\nLEFTHYPHENMIN 2\n.ab1".to_vec();
        assert_eq!(
            accept_user_bytes("de_CH", "hyph_de_CH.dic", patterns.clone()),
            Some(patterns)
        );
        let aff = b"SET UTF-8\nTRY esiaonrtlc".to_vec();
        assert_eq!(
            accept_user_bytes("de_CH", "de_CH.aff", aff.clone()),
            Some(aff)
        );
        let dic = b"49435\nabandon".to_vec();
        assert_eq!(
            accept_user_bytes("de_CH", "de_CH.dic", dic.clone()),
            Some(dic)
        );
    }

    #[test]
    fn a_user_spellcheck_file_with_html_counts_as_absent() {
        assert_eq!(
            accept_user_bytes("de_CH", "de_CH.dic", b"<!DOCTYPE html>".to_vec()),
            None
        );
    }

    // The bundle is judged by the requested name: de_DE's patterns answer
    // hyph_de_CH.dic, and an .aff never passes as patterns.
    #[test]
    fn the_requested_name_decides_the_rule() {
        assert!(is_servable("hyph_de_CH.dic", b"UTF-8\n.ab1"));
        assert!(!is_servable("hyph_de_CH.dic", b"SET UTF-8\nTRY esiaonrtlc"));
        assert!(is_servable("de_CH.aff", b"SET UTF-8\nTRY esiaonrtlc"));
    }

    #[test]
    fn no_folders_means_two_empty_lists() {
        let (valid, skipped) = classify(&[]);
        assert!(valid.is_empty());
        assert!(skipped.is_empty());
    }
}
