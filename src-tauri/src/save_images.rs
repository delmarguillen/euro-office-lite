// Whether the images a save needs are still in the instance folder.
//
// x2t builds the saved file from Editor.bin and the image files in media/
// next to it. An image whose file is missing is left out of the result, and
// x2t reports nothing: the save would write the document without it. So a
// save is refused when an image this instance showed, and the document still
// uses, is no longer in media/.

use base64::{engine::general_purpose::STANDARD, Engine};
use std::collections::HashSet;
use std::path::Path;

/// Start of the error a save returns when an image of the document is gone
/// from the instance folder.
pub const SAVE_MISSING_IMAGE_ERROR: &str = "save-missing-image";

// The image files docmedia/ has served for the open document: each was in
// media/ at that moment. Images of an earlier document are forgotten.
#[derive(Default)]
pub struct ShownImages {
    seq: u64,
    names: HashSet<String>,
}

impl ShownImages {
    pub fn note(&mut self, seq: u64, name: &str) {
        if self.seq != seq {
            self.seq = seq;
            self.names.clear();
        }
        self.names.insert(name.to_string());
    }

    // The images shown for document `seq`, none when another one is open.
    pub fn of(&self, seq: u64) -> HashSet<String> {
        if self.seq != seq {
            return HashSet::new();
        }
        self.names.clone()
    }
}

// Err when an image in `shown` is gone from `media_dir` and `editor_bin`
// still uses it. Editor.bin is only read when an image is gone. In doubt
// (an Editor.bin that cannot be read or names no image) the save goes on.
pub fn check_present(editor_bin: &Path, media_dir: &Path, shown: &HashSet<String>) -> Result<(), String> {
    let gone = names_gone(media_dir, shown);
    if gone.is_empty() {
        return Ok(());
    }
    let Ok(bin) = std::fs::read(editor_bin) else {
        return Ok(());
    };
    let used = used_images(&bin);
    let mut missing: Vec<&str> = gone.into_iter().filter(|name| used.contains(*name)).collect();
    if missing.is_empty() {
        return Ok(());
    }
    missing.sort_unstable();
    Err(format!(
        "{}: {} is no longer in {}",
        SAVE_MISSING_IMAGE_ERROR,
        missing.join(", "),
        media_dir.display()
    ))
}

fn names_gone<'a>(media_dir: &Path, shown: &'a HashSet<String>) -> Vec<&'a str> {
    shown
        .iter()
        .map(String::as_str)
        .filter(|name| !media_dir.join(name).is_file())
        .collect()
}

// The image files the document in an Editor.bin uses, by their name in media/.
pub fn used_images(editor_bin: &[u8]) -> HashSet<String> {
    let Some(body) = editor_bin_body(editor_bin) else {
        return HashSet::new();
    };
    blip_names(&body).into_iter().map(media_name).collect()
}

// Editor.bin is "<signature>;v<version>;<length>;<body>". The editor writes
// the body in base64; x2t writes it as it is.
fn editor_bin_body(editor_bin: &[u8]) -> Option<Vec<u8>> {
    let mut parts = editor_bin.splitn(4, |byte| *byte == b';');
    let body = parts.nth(3)?;
    Some(STANDARD.decode(body).unwrap_or_else(|_| body.to_vec()))
}

// sdkjs names an image of the document by its file name in media/; older
// binaries carry the folder too.
fn media_name(name: String) -> String {
    match name.strip_prefix("media/") {
        Some(plain) => plain.to_string(),
        None => name,
    }
}

// Record 3 of a blip fill holds the image's name and nothing else, in the
// three editors (sdkjs, common/Shapes/SerializeWriter.js, WriteBlip):
//   03 <record length, u32>  FA  00 <characters, u32> <name, UTF-16LE>  FB
// The record length is fixed by the name's, which is what tells such a record
// from the same bytes found by chance.
const BLIP_RECORD: u8 = 0x03;
const ATTRIBUTES_START: u8 = 0xFA;
const ATTRIBUTES_END: u8 = 0xFB;
const NAME_ATTRIBUTE: u8 = 0x00;
// Type and length of the record, start of attributes, attribute id, characters.
const BLIP_HEADER_LEN: usize = 1 + 4 + 1 + 1 + 4;
// What the record length counts besides the name: start, id, characters, end.
const BLIP_FRAME_LEN: usize = 1 + 1 + 4 + 1;

fn blip_names(body: &[u8]) -> Vec<String> {
    let mut names = Vec::new();
    for start in 0..body.len() {
        if body[start] != BLIP_RECORD {
            continue;
        }
        if let Some(name) = blip_name_at(&body[start..]) {
            names.push(name);
        }
    }
    names
}

fn blip_name_at(record: &[u8]) -> Option<String> {
    let header = record.get(..BLIP_HEADER_LEN)?;
    if header[5] != ATTRIBUTES_START || header[6] != NAME_ATTRIBUTE {
        return None;
    }
    let record_len = u32_at(header, 1)?;
    let name_len = u32_at(header, 7)?.checked_mul(2)?;
    if name_len == 0 || record_len != name_len.checked_add(BLIP_FRAME_LEN)? {
        return None;
    }
    let name_end = BLIP_HEADER_LEN.checked_add(name_len)?;
    let name = record.get(BLIP_HEADER_LEN..name_end)?;
    if record.get(name_end) != Some(&ATTRIBUTES_END) {
        return None;
    }
    let units: Vec<u16> = name
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    String::from_utf16(&units).ok()
}

fn u32_at(bytes: &[u8], at: usize) -> Option<usize> {
    let field: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
    usize::try_from(u32::from_le_bytes(field)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    // An instance folder with media/ in it, under the test's own temp folder.
    fn instance_folder() -> std::path::PathBuf {
        let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("eo-save-images-{}-{}", std::process::id(), unique));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("media")).unwrap();
        dir
    }

    // The record sdkjs writes for the image of a blip fill.
    fn blip_record(name: &str) -> Vec<u8> {
        let units: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let characters = (units.len() / 2) as u32;
        let mut record = vec![BLIP_RECORD];
        record.extend((units.len() as u32 + BLIP_FRAME_LEN as u32).to_le_bytes());
        record.extend([ATTRIBUTES_START, NAME_ATTRIBUTE]);
        record.extend(characters.to_le_bytes());
        record.extend(units);
        record.push(ATTRIBUTES_END);
        record
    }

    // A document body with those images among other bytes.
    fn body_with(names: &[&str]) -> Vec<u8> {
        let mut body = vec![0x0E, 0x00, 0x80, 0x02, 0x00, 0x00];
        for name in names {
            body.extend(blip_record(name));
            body.extend([0x03, 0x07, 0x00, 0x00, 0x00, 0x00, 0x02]);
        }
        body
    }

    // As the editor hands it over: the body in base64.
    fn editor_bin(signature: &str, names: &[&str]) -> Vec<u8> {
        let body = body_with(names);
        format!("{};v5;{};{}", signature, body.len(), STANDARD.encode(&body)).into_bytes()
    }

    fn shown(names: &[&str]) -> HashSet<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    fn write_document(dir: &Path, used: &[&str], on_disk: &[&str]) {
        std::fs::write(dir.join("Editor.bin"), editor_bin("DOCY", used)).unwrap();
        for name in on_disk {
            std::fs::write(dir.join("media").join(name), b"image").unwrap();
        }
    }

    fn check(dir: &Path, shown_names: &[&str]) -> Result<(), String> {
        check_present(&dir.join("Editor.bin"), &dir.join("media"), &shown(shown_names))
    }

    #[test]
    fn the_images_of_a_document_are_read_from_the_editors_binary() {
        for signature in ["DOCY", "XLSY", "PPTY"] {
            let bin = editor_bin(signature, &["image1.png", "clipboard_1.png"]);
            assert_eq!(used_images(&bin), shown(&["image1.png", "clipboard_1.png"]), "{}", signature);
        }
    }

    #[test]
    fn the_images_are_read_from_a_binary_x2t_wrote_too() {
        let mut bin = b"DOCY;v10;0;".to_vec();
        bin.extend(body_with(&["image1.png"]));

        assert_eq!(used_images(&bin), shown(&["image1.png"]));
    }

    #[test]
    fn a_name_with_its_folder_is_the_same_image() {
        assert_eq!(used_images(&editor_bin("PPTY", &["media/image1.png"])), shown(&["image1.png"]));
    }

    // The same characters as a title or a description are not a blip record.
    #[test]
    fn the_name_outside_a_blip_record_is_not_a_use() {
        let mut body = vec![0x01, 0x0A, 0x00, 0x00, 0x00];
        body.extend("image1.png".encode_utf16().flat_map(u16::to_le_bytes));
        let mut wrong_length = blip_record("image1.png");
        wrong_length[1] += 1;
        body.extend(wrong_length);
        let mut cut = blip_record("image2.png");
        cut.truncate(cut.len() - 3);
        body.extend(cut);
        let bin = format!("DOCY;v5;{};{}", body.len(), STANDARD.encode(&body)).into_bytes();

        assert!(used_images(&bin).is_empty());
        assert!(used_images(b"not an Editor.bin").is_empty());
        assert!(used_images(b"").is_empty());
    }

    #[test]
    fn a_save_with_every_image_in_place_goes_on() {
        let dir = instance_folder();
        write_document(&dir, &["image1.png", "image2.png"], &["image1.png", "image2.png"]);

        assert_eq!(check(&dir, &["image1.png", "image2.png"]), Ok(()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_save_is_refused_when_an_image_the_document_uses_is_gone() {
        let dir = instance_folder();
        write_document(&dir, &["image2.png", "image1.png"], &["image2.png"]);

        let error = check(&dir, &["image1.png", "image2.png"]).unwrap_err();

        assert!(error.starts_with(SAVE_MISSING_IMAGE_ERROR), "{}", error);
        assert!(error.contains("image1.png") && !error.contains("image2.png"), "{}", error);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_save_is_refused_when_the_whole_media_folder_is_gone() {
        let dir = instance_folder();
        write_document(&dir, &["image1.png", "image2.png"], &[]);
        std::fs::remove_dir_all(dir.join("media")).unwrap();

        let error = check(&dir, &["image2.png", "image1.png"]).unwrap_err();

        assert!(error.starts_with("save-missing-image: image1.png, image2.png "), "{}", error);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // The user deleted the picture: its file being gone loses nothing.
    #[test]
    fn an_image_the_document_no_longer_uses_does_not_stop_the_save() {
        let dir = instance_folder();
        write_document(&dir, &["image2.png"], &["image2.png"]);

        assert_eq!(check(&dir, &["image1.png", "image2.png"]), Ok(()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // A document opened with a picture whose file it never had: nothing was
    // lost here, and refusing would leave it impossible to save.
    #[test]
    fn an_image_that_was_never_shown_does_not_stop_the_save() {
        let dir = instance_folder();
        write_document(&dir, &["image1.png", "never-there.png"], &["image1.png"]);

        assert_eq!(check(&dir, &["image1.png"]), Ok(()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn without_an_editor_bin_to_read_the_save_goes_on() {
        let dir = instance_folder();

        assert_eq!(check(&dir, &["image1.png"]), Ok(()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_images_shown_are_those_of_the_open_document_only() {
        let mut images = ShownImages::default();
        images.note(1, "image1.png");
        images.note(1, "image2.png");

        assert_eq!(images.of(1), shown(&["image1.png", "image2.png"]));
        assert!(images.of(2).is_empty());

        images.note(2, "image1.png");

        assert_eq!(images.of(2), shown(&["image1.png"]));
        assert!(images.of(1).is_empty());
    }

    // The three binaries a save of the document with one picture wrote in the
    // app (word, cell, slide), cut down to the bytes around the record.
    #[test]
    fn the_record_is_the_one_the_three_editors_write() {
        let around = [
            0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x1B, 0x00, 0x00, 0x00, 0xFA, 0x00, 0x0A, 0x00, 0x00,
            0x00, b'i', 0, b'm', 0, b'a', 0, b'g', 0, b'e', 0, b'1', 0, b'.', 0, b'p', 0, b'n', 0, b'g',
            0, 0xFB, 0x03, 0x00, 0x00,
        ];

        assert_eq!(blip_names(&around), vec!["image1.png".to_string()]);
    }
}
