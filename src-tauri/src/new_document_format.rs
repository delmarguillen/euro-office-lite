// The format new documents are created in, set in the start screen's Settings:
// Office Open XML (the default) or OpenDocument. A new document starts from the
// blank of that format in templates/ (scripts/make-odf-templates.sh writes the
// OpenDocument ones from the OOXML ones), so its first Save As offers that
// format. A document from a template of the user's keeps the template's
// content and is offered the same format.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};

// In app_config_dir(), next to default-folders.json.
const STORE_FILE: &str = "new-document-format.json";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NewDocumentFormat {
    #[default]
    Ooxml,
    Odf,
}

impl NewDocumentFormat {
    fn from_name(name: &str) -> Result<Self, String> {
        match name {
            "ooxml" => Ok(NewDocumentFormat::Ooxml),
            "odf" => Ok(NewDocumentFormat::Odf),
            _ => Err(format!("Unknown format for new documents: {name}")),
        }
    }

    // The name the webview sends and gets back.
    fn name(self) -> &'static str {
        match self {
            NewDocumentFormat::Ooxml => "ooxml",
            NewDocumentFormat::Odf => "odf",
        }
    }

    // The extension a new document of `doc_type` has in this format.
    pub fn extension(self, doc_type: &str) -> Result<&'static str, String> {
        let ext = match (doc_type, self) {
            ("word", NewDocumentFormat::Ooxml) => "docx",
            ("word", NewDocumentFormat::Odf) => "odt",
            ("cell", NewDocumentFormat::Ooxml) => "xlsx",
            ("cell", NewDocumentFormat::Odf) => "ods",
            ("slide", NewDocumentFormat::Ooxml) => "pptx",
            ("slide", NewDocumentFormat::Odf) => "odp",
            _ => return Err(format!("Unknown type: {doc_type}")),
        };
        Ok(ext)
    }

    // The blank a new document of `doc_type` starts from, in the resource folder.
    pub fn blank_template(self, doc_type: &str) -> Result<String, String> {
        Ok(format!("templates/blank.{}", self.extension(doc_type)?))
    }
}

// The extensions a new document can be offered in: those of the blanks.
const OFFERED_EXTENSIONS: [&str; 6] = ["docx", "xlsx", "pptx", "odt", "ods", "odp"];

// `ext` as one of OFFERED_EXTENSIONS, or None: what a recovery folder says
// is read as data.
pub fn offered_extension(ext: &str) -> Option<&'static str> {
    OFFERED_EXTENSIONS.into_iter().find(|offered| *offered == ext)
}

// x2t's presentation format ids: 129 (pptx) to 138 (otp).
const PRESENTATION_FORMATS: std::ops::RangeInclusive<i32> = 129..=138;

// The doc type of a template's family: the editor a document from it opens in.
pub fn doc_type_of(path: &Path) -> &'static str {
    let format = crate::x2t_task::detect_format(path);
    if crate::x2t_task::is_spreadsheet_format(format) {
        return "cell";
    }
    if PRESENTATION_FORMATS.contains(&format) {
        return "slide";
    }
    "word"
}

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
struct Stored {
    format: NewDocumentFormat,
}

fn log(line: &str) {
    crate::temp_layout::append_log(&format!("[new-format] {line}"));
}

// A missing store is the default. One that cannot be read or is not valid is
// logged and counts the same, so a new document is never refused for it.
fn load_from(store: &Path) -> NewDocumentFormat {
    let raw = match std::fs::read_to_string(store) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return NewDocumentFormat::default();
        }
        Err(error) => {
            log(&format!("setting not read: {error}"));
            return NewDocumentFormat::default();
        }
    };
    match serde_json::from_str::<Stored>(&raw) {
        Ok(stored) => stored.format,
        Err(error) => {
            log(&format!("setting ignored, not valid: {error}"));
            NewDocumentFormat::default()
        }
    }
}

// Written through a temporary file, so a crash mid-write leaves the store as
// it was.
fn save_to(store: &Path, format: NewDocumentFormat) -> Result<(), String> {
    if let Some(parent) = store.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(&Stored { format }).map_err(|e| e.to_string())?;
    let tmp = store.with_extension("json.tmp");
    std::fs::write(&tmp, json.as_bytes()).map_err(|e| e.to_string())?;
    if let Err(error) = std::fs::rename(&tmp, store) {
        let _ = std::fs::remove_file(&tmp);
        return Err(error.to_string());
    }
    Ok(())
}

fn store_path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    Ok(dir.join(STORE_FILE))
}

pub fn load(app: &AppHandle) -> NewDocumentFormat {
    match store_path(app) {
        Ok(store) => load_from(&store),
        Err(_) => NewDocumentFormat::default(),
    }
}

// What the Settings panel shows: "ooxml" or "odf".
#[tauri::command]
pub async fn new_document_format_state(app: AppHandle) -> &'static str {
    load(&app).name()
}

#[tauri::command]
pub async fn set_new_document_format(app: AppHandle, format: String) -> Result<&'static str, String> {
    let format = NewDocumentFormat::from_name(&format)?;
    save_to(&store_path(&app)?, format)?;
    Ok(format.name())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store(test: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("eo-new-format-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(STORE_FILE)
    }

    #[test]
    fn only_the_formats_of_the_blanks_are_offered() {
        for ext in ["docx", "xlsx", "pptx", "odt", "ods", "odp"] {
            assert_eq!(offered_extension(ext), Some(ext));
        }
        for ext in ["pdf", "dotx", "ODT", "", "../odt"] {
            assert_eq!(offered_extension(ext), None, "{ext:?}");
        }
    }

    #[test]
    fn office_open_xml_is_the_default() {
        assert_eq!(NewDocumentFormat::default(), NewDocumentFormat::Ooxml);
        assert_eq!(load_from(&temp_store("missing")), NewDocumentFormat::Ooxml);
    }

    #[test]
    fn each_type_starts_from_the_blank_of_its_format() {
        let blanks = [
            ("word", "templates/blank.docx", "templates/blank.odt"),
            ("cell", "templates/blank.xlsx", "templates/blank.ods"),
            ("slide", "templates/blank.pptx", "templates/blank.odp"),
        ];
        for (doc_type, ooxml, odf) in blanks {
            assert_eq!(NewDocumentFormat::Ooxml.blank_template(doc_type).as_deref(), Ok(ooxml));
            assert_eq!(NewDocumentFormat::Odf.blank_template(doc_type).as_deref(), Ok(odf));
        }
        assert!(NewDocumentFormat::Odf.blank_template("pdf").is_err());
        assert!(NewDocumentFormat::Ooxml.blank_template("../x").is_err());
    }

    // The blanks ship with the app: every one the setting can name is there.
    #[test]
    fn every_blank_is_in_the_templates_folder() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        for format in [NewDocumentFormat::Ooxml, NewDocumentFormat::Odf] {
            for doc_type in ["word", "cell", "slide"] {
                let blank = root.join(format.blank_template(doc_type).unwrap());
                assert!(blank.is_file(), "{}", blank.display());
            }
        }
    }

    // ODF requires its mimetype entry first in the package, stored.
    #[test]
    fn the_odf_blanks_are_odf_packages() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("templates");
        let types = [
            ("blank.odt", "application/vnd.oasis.opendocument.text"),
            ("blank.ods", "application/vnd.oasis.opendocument.spreadsheet"),
            ("blank.odp", "application/vnd.oasis.opendocument.presentation"),
        ];
        for (name, mimetype) in types {
            let file = std::fs::File::open(root.join(name)).unwrap();
            let mut archive = zip::ZipArchive::new(file).unwrap();
            let first = archive.by_index(0).unwrap();
            assert_eq!(first.name(), "mimetype", "{name}");
            assert_eq!(first.compression(), zip::CompressionMethod::Stored, "{name}");
            drop(first);
            let mut text = String::new();
            std::io::Read::read_to_string(&mut archive.by_name("mimetype").unwrap(), &mut text).unwrap();
            assert_eq!(text, mimetype, "{name}");
        }
    }

    #[test]
    fn a_saved_choice_is_read_back() {
        let store = temp_store("saved");
        for format in [NewDocumentFormat::Odf, NewDocumentFormat::Ooxml] {
            save_to(&store, format).unwrap();
            assert_eq!(load_from(&store), format);
        }
        assert!(!store.with_extension("json.tmp").exists());
    }

    #[test]
    fn the_file_holds_the_words_the_page_sends() {
        let store = temp_store("words");
        save_to(&store, NewDocumentFormat::Odf).unwrap();
        let raw = std::fs::read_to_string(&store).unwrap();
        assert!(raw.contains("\"format\": \"odf\""), "{raw}");
        assert_eq!(NewDocumentFormat::from_name("odf"), Ok(NewDocumentFormat::Odf));
        assert_eq!(NewDocumentFormat::from_name("ooxml"), Ok(NewDocumentFormat::Ooxml));
        assert!(NewDocumentFormat::from_name("ODF").is_err());
        assert!(NewDocumentFormat::from_name("").is_err());
    }

    #[test]
    fn a_corrupt_or_unknown_setting_is_the_default() {
        let store = temp_store("corrupt");
        for raw in ["", "{", "{\"format\": \"pdf\"}", "{\"other\": 1}"] {
            std::fs::write(&store, raw).unwrap();
            assert_eq!(load_from(&store), NewDocumentFormat::Ooxml, "{raw:?}");
        }
    }

    #[test]
    fn a_folder_where_the_file_should_be_is_the_default() {
        let store = temp_store("folder");
        std::fs::create_dir_all(&store).unwrap();
        assert_eq!(load_from(&store), NewDocumentFormat::Ooxml);
    }

    #[test]
    fn a_template_opens_in_the_editor_of_its_family() {
        for (name, doc_type) in [
            ("/t/a.dotx", "word"), ("/t/a.ott", "word"), ("/t/a.DOTM", "word"),
            ("/t/a.xltx", "cell"), ("/t/a.ots", "cell"), ("/t/a.xltm", "cell"),
            ("/t/a.potx", "slide"), ("/t/a.otp", "slide"), ("/t/a.potm", "slide"),
        ] {
            assert_eq!(doc_type_of(Path::new(name)), doc_type, "{name}");
        }
    }
}
