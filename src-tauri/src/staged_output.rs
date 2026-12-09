// What a file x2t wrote shows about whether x2t wrote all of it. x2t exits 0
// when a write fails, so a file cut short looks like a finished save.

use crate::save_space::no_space_error;
use quick_xml::events::Event;
use quick_xml::Reader;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

const NOT_WHOLE: &str = "x2t did not write the whole document";

const ZIP_START: &[u8] = b"PK\x03\x04";
const PDF_START: &[u8] = b"%PDF";
const RTF_START: &[u8] = b"{\\rtf";

// A PDF reader looks for the end mark in the last 1024 bytes.
const PDF_TAIL: u64 = 1024;
// x2t ends an RTF with the closing brace, a line break and a NUL.
const RTF_TAIL: u64 = 16;

// Enough of an XML part to hold the start tag of its root, namespaces and
// all, and its end tag.
const XML_HEAD: usize = 64 * 1024;
const XML_TAIL: usize = 1024;

// The parts every ODF document x2t writes has.
const ODF_PARTS: [&str; 3] = ["content.xml", "styles.xml", "META-INF/manifest.xml"];

// Err when `staged` starts as a ZIP package, a PDF or an RTF and is not a
// whole one. A CSV or TXT has no end to look for, and neither has a format
// that starts in another way.
pub fn check_whole(staged: &Path) -> Result<(), String> {
    if crate::text_import::TextKind::for_path(staged).is_some() {
        return Ok(());
    }
    let mut file = File::open(staged).map_err(|e| e.to_string())?;
    let start = read_start(&mut file).map_err(|e| e.to_string())?;
    if start.starts_with(ZIP_START) {
        return check_package(staged, file);
    }
    if start.starts_with(PDF_START) {
        return check_tail(file, PDF_TAIL, has_pdf_end, "the PDF has no end mark");
    }
    if start.starts_with(RTF_START) {
        return check_tail(file, RTF_TAIL, has_rtf_end, "the RTF has no closing brace");
    }
    Ok(())
}

fn read_start(file: &mut File) -> std::io::Result<Vec<u8>> {
    let mut start = Vec::new();
    file.take(RTF_START.len() as u64).read_to_end(&mut start)?;
    Ok(start)
}

// A package cut short has no directory at its end; a part cut short does not
// match the checksum the directory holds for it. x2t also packs a whole
// package from parts it could not finish writing, with their checksums right:
// an XML part must end with the end tag of its root, and an ODF document must
// have its parts.
fn check_package(staged: &Path, file: File) -> Result<(), String> {
    let mut package = zip::ZipArchive::new(file).map_err(|e| not_whole(&e.to_string()))?;
    for index in 0..package.len() {
        let mut part = package.by_index(index).map_err(|e| not_whole(&e.to_string()))?;
        let name = part.name().to_string();
        let mut ends = PartEnds::default();
        std::io::copy(&mut part, &mut ends).map_err(|e| not_whole(&e.to_string()))?;
        check_xml_part(staged, &name, &ends)?;
    }
    check_odf_parts(staged, &package)
}

// The start and the end of a part, kept while the checksum pass reads it, so
// a large part is read once.
#[derive(Default)]
struct PartEnds {
    head: Vec<u8>,
    tail: Vec<u8>,
}

impl Write for PartEnds {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let head_room = XML_HEAD.saturating_sub(self.head.len()).min(bytes.len());
        self.head.extend_from_slice(&bytes[..head_room]);
        self.tail.extend_from_slice(bytes);
        let surplus = self.tail.len().saturating_sub(XML_TAIL);
        self.tail.drain(..surplus);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

// An XML part cut short ends before the end tag of its root. A full parse
// would read every part once more to find nothing else a cut leaves.
fn check_xml_part(staged: &Path, name: &str, ends: &PartEnds) -> Result<(), String> {
    if !is_xml_part(name) {
        return Ok(());
    }
    // x2t writes its own parts in UTF-8; a UTF-16 one is the user's, copied
    // as it was.
    if is_utf16(&ends.head) {
        return Ok(());
    }
    let whole = match root_of(&ends.head) {
        Some(Root::Empty) => true,
        Some(Root::Open(root)) => ends_with_end_tag(&ends.tail, &root),
        None => false,
    };
    if whole {
        return Ok(());
    }
    Err(cut_by_x2t(staged, &format!("x2t left {} incomplete", name)))
}

fn is_xml_part(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".xml") || lower.ends_with(".rels")
}

fn is_utf16(head: &[u8]) -> bool {
    head.starts_with(&[0xFF, 0xFE]) || head.starts_with(&[0xFE, 0xFF])
}

enum Root {
    // The root has no content: its start tag ends the document.
    Empty,
    // The name of a root with content.
    Open(Vec<u8>),
}

// None when the head holds no whole start tag of a root.
fn root_of(head: &[u8]) -> Option<Root> {
    let mut reader = Reader::from_reader(head);
    loop {
        match reader.read_event() {
            Ok(Event::Start(element)) => return Some(Root::Open(element.name().as_ref().to_vec())),
            Ok(Event::Empty(_)) => return Some(Root::Empty),
            Ok(Event::Eof) | Err(_) => return None,
            Ok(_) => {}
        }
    }
}

// `</root>`, with any blanks the XML grammar allows before `>` and after it.
fn ends_with_end_tag(tail: &[u8], root: &[u8]) -> bool {
    let Some(before_close) = tail.trim_ascii_end().strip_suffix(b">") else {
        return false;
    };
    let end_tag: Vec<u8> = [b"</".as_slice(), root].concat();
    before_close.trim_ascii_end().ends_with(&end_tag)
}

fn check_odf_parts(staged: &Path, package: &zip::ZipArchive<File>) -> Result<(), String> {
    if !crate::odf_links::has_open_document_extension(staged) {
        return Ok(());
    }
    let missing = ODF_PARTS.iter().find(|part| package.index_for_name(part).is_none());
    let Some(missing) = missing else {
        return Ok(());
    };
    Err(cut_by_x2t(staged, &format!("x2t left out {}", missing)))
}

// x2t leaves a part short or out only when a write fails, which on a save is
// a disk without room: the user is told so as for any save that had none.
fn cut_by_x2t(staged: &Path, reason: &str) -> String {
    no_space_error(staged, reason)
}

fn check_tail(
    mut file: File,
    tail_len: u64,
    is_whole: fn(&[u8]) -> bool,
    reason: &str,
) -> Result<(), String> {
    let tail = read_tail(&mut file, tail_len).map_err(|e| e.to_string())?;
    if is_whole(&tail) {
        return Ok(());
    }
    Err(not_whole(reason))
}

fn read_tail(file: &mut File, tail_len: u64) -> std::io::Result<Vec<u8>> {
    let len = file.metadata()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(tail_len)))?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail)?;
    Ok(tail)
}

fn has_pdf_end(tail: &[u8]) -> bool {
    tail.windows(5).any(|window| window == b"%%EOF")
}

fn has_rtf_end(tail: &[u8]) -> bool {
    let text_end = tail.iter().rposition(|byte| !byte.is_ascii_whitespace() && *byte != 0);
    text_end.is_some_and(|at| tail[at] == b'}')
}

fn not_whole(reason: &str) -> String {
    format!("{}: {}", NOT_WHOLE, reason)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::Write;
    use std::path::PathBuf;

    fn test_file(name: &str, bytes: &[u8]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("eo-staged-output-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    // A package with two parts, the second one long enough to cut.
    pub fn package_bytes() -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        writer.start_file("[Content_Types].xml", options).unwrap();
        writer.write_all(b"<Types/>").unwrap();
        writer.start_file("word/document.xml", options).unwrap();
        for paragraph in 0..2000 {
            writeln!(writer, "<w:p><w:r><w:t>paragraph {}</w:t></w:r></w:p>", paragraph).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn package_of(parts: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        for (name, content) in parts {
            writer.start_file(*name, options).unwrap();
            writer.write_all(content).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    // The parts of a text document as x2t writes them, content.xml long
    // enough to cut.
    fn odt_parts() -> Vec<(&'static str, Vec<u8>)> {
        let mut content = String::from(concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
            "<office:document-content xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" ",
            "xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" office:version=\"1.2\">",
            "<office:body><office:text>",
        ));
        for paragraph in 0..2000 {
            content.push_str(&format!("<text:p>paragraph {}</text:p>", paragraph));
        }
        content.push_str("</office:text></office:body></office:document-content>");
        vec![
            ("mimetype", b"application/vnd.oasis.opendocument.text".to_vec()),
            ("META-INF/manifest.xml", b"<manifest:manifest xmlns:manifest=\"m\"><manifest:file-entry/></manifest:manifest>".to_vec()),
            ("styles.xml", b"<office:document-styles xmlns:office=\"o\"></office:document-styles>".to_vec()),
            ("content.xml", content.into_bytes()),
        ]
    }

    // The ODT with one part replaced, packed with the checksums right.
    fn odt_with(name: &'static str, content: Option<Vec<u8>>) -> Vec<u8> {
        let mut parts = odt_parts();
        parts.retain(|(part, _)| *part != name);
        if let Some(content) = content {
            parts.push((name, content));
        }
        package_of(&parts)
    }

    fn content_xml() -> Vec<u8> {
        odt_parts().into_iter().find(|(part, _)| *part == "content.xml").unwrap().1
    }

    pub const PDF: &[u8] = b"%PDF-1.7\n1 0 obj\n<<>>\nendobj\nstartxref\n9\n%%EOF\n";
    pub const RTF: &[u8] = b"{\\rtf1\\ansi{\\fonttbl{\\f0 Arial;}}\\pard text\\par\n}\n\0";

    fn check(name: &str, bytes: &[u8]) -> Result<(), String> {
        let path = test_file(name, bytes);
        let result = check_whole(&path);
        let _ = std::fs::remove_file(&path);
        result
    }

    #[test]
    fn a_whole_package_passes() {
        assert_eq!(check("whole.docx", &package_bytes()), Ok(()));
    }

    // What x2t leaves of a DOCX on a full disk: the first blocks.
    #[test]
    fn a_package_cut_short_is_not_whole() {
        let package = package_bytes();

        let error = check("cut.docx", &package[..package.len() / 2]).unwrap_err();

        assert!(error.starts_with(NOT_WHOLE), "{}", error);
    }

    #[test]
    fn a_package_with_a_part_that_does_not_match_its_checksum_is_not_whole() {
        let mut package = package_bytes();
        let inside_document_xml = package.len() / 2;
        package[inside_document_xml] ^= 0xFF;

        let error = check("damaged.odt", &package).unwrap_err();

        assert!(error.starts_with(NOT_WHOLE), "{}", error);
    }

    #[test]
    fn a_whole_odt_passes() {
        assert_eq!(check("whole.odt", &package_of(&odt_parts())), Ok(()));
    }

    // What x2t packs on a full disk: a content.xml it could not finish, with
    // its checksum right.
    #[test]
    fn an_odt_with_its_content_cut_short_is_refused_for_lack_of_room() {
        let content = content_xml();
        let cut = content[..content.len() / 2].to_vec();

        let error = check("cut-content.odt", &odt_with("content.xml", Some(cut))).unwrap_err();

        assert!(error.starts_with("save-no-space: "), "{}", error);
        assert!(error.ends_with(": x2t left content.xml incomplete"), "{}", error);
    }

    #[test]
    fn an_odt_with_its_content_cut_inside_the_root_start_tag_is_refused() {
        let cut = content_xml()[..60].to_vec();

        let error = check("cut-root.odt", &odt_with("content.xml", Some(cut))).unwrap_err();

        assert!(error.ends_with(": x2t left content.xml incomplete"), "{}", error);
    }

    #[test]
    fn an_odt_with_an_empty_content_is_refused() {
        let error = check("empty-content.odt", &odt_with("content.xml", Some(Vec::new()))).unwrap_err();

        assert!(error.ends_with(": x2t left content.xml incomplete"), "{}", error);
    }

    #[test]
    fn an_odt_without_its_styles_is_refused_for_lack_of_room() {
        let error = check("no-styles.odt", &odt_with("styles.xml", None)).unwrap_err();

        assert!(error.starts_with("save-no-space: "), "{}", error);
        assert!(error.ends_with(": x2t left out styles.xml"), "{}", error);
    }

    // The parts are required of ODF only: an EPUB has a mimetype and no
    // content.xml.
    #[test]
    fn another_package_without_the_odf_parts_passes() {
        let package = package_of(&[("mimetype", b"application/epub+zip".to_vec())]);

        assert_eq!(check("book.epub", &package), Ok(()));
    }

    #[test]
    fn a_docx_with_its_document_cut_short_is_refused() {
        let document = b"<w:document xmlns:w=\"w\"><w:body><w:p/><w:p/></w:body></w:document>";
        let package = package_of(&[
            ("[Content_Types].xml", b"<Types/>".to_vec()),
            ("word/document.xml", document[..40].to_vec()),
        ]);

        let error = check("cut.docx", &package).unwrap_err();

        assert!(error.ends_with(": x2t left word/document.xml incomplete"), "{}", error);
    }

    #[test]
    fn an_end_tag_with_blanks_around_it_passes() {
        let package = package_of(&[("_rels/.rels", b"<Relationships>\n</Relationships \r\n>\r\n".to_vec())]);

        assert_eq!(check("blanks.docx", &package), Ok(()));
    }

    #[test]
    fn a_utf16_part_is_not_read() {
        let package = package_of(&[("customXml/item1.xml", vec![0xFF, 0xFE, b'<', 0])]);

        assert_eq!(check("utf16.docx", &package), Ok(()));
    }

    #[test]
    fn a_part_that_is_not_xml_is_not_read() {
        let package = package_of(&[("media/image1.png", b"<not xml".to_vec())]);

        assert_eq!(check("image.docx", &package), Ok(()));
    }

    #[test]
    fn a_whole_pdf_passes() {
        assert_eq!(check("whole.pdf", PDF), Ok(()));
    }

    #[test]
    fn a_pdf_without_its_end_mark_is_not_whole() {
        let error = check("cut.pdf", &PDF[..PDF.len() - 6]).unwrap_err();

        assert_eq!(error, "x2t did not write the whole document: the PDF has no end mark");
    }

    #[test]
    fn a_whole_rtf_passes() {
        assert_eq!(check("whole.rtf", RTF), Ok(()));
    }

    #[test]
    fn an_rtf_without_its_closing_brace_is_not_whole() {
        let error = check("cut.rtf", &RTF[..RTF.len() - 3]).unwrap_err();

        assert_eq!(error, "x2t did not write the whole document: the RTF has no closing brace");
    }

    // A text may start with any bytes, those of a package too.
    #[test]
    fn a_text_file_is_never_checked() {
        let package = package_bytes();

        assert_eq!(check("notes.txt", &package[..package.len() / 2]), Ok(()));
        assert_eq!(check("table.csv", b"%PDF is a format"), Ok(()));
        assert_eq!(check("empty.txt", b""), Ok(()));
    }

    // The legacy binary formats start in another way.
    #[test]
    fn a_format_with_another_start_passes() {
        assert_eq!(check("sheet.xls", b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1 workbook"), Ok(()));
    }
}
