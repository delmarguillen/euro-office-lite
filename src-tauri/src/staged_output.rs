// What a file x2t wrote shows about whether x2t wrote all of it. x2t exits 0
// when a write fails, so a file cut short looks like a finished save.

use crate::save_space::no_space_error;
use quick_xml::events::Event;
use quick_xml::Reader;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

const NOT_WHOLE: &str = "x2t did not write the whole document";

const ZIP_START: &[u8] = b"PK\x03\x04";
const PDF_START: &[u8] = b"%PDF";
const RTF_START: &[u8] = b"{\\rtf";

// A PDF reader looks for the end mark in the last 1024 bytes.
const PDF_TAIL: u64 = 1024;
// x2t ends an RTF with the closing brace, a line break and a NUL.
const RTF_TAIL: u64 = 16;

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
// an XML part must close its root, and an ODF document must have its parts.
fn check_package(staged: &Path, file: File) -> Result<(), String> {
    let mut package = zip::ZipArchive::new(file).map_err(|e| not_whole(&e.to_string()))?;
    for index in 0..package.len() {
        let part = package.by_index(index).map_err(|e| not_whole(&e.to_string()))?;
        let name = part.name().to_string();
        if read_part(part, &name)? == PartEnd::Cut {
            return Err(cut_by_x2t(staged, &format!("x2t left {} incomplete", name)));
        }
    }
    check_odf_parts(staged, &package)
}

#[derive(PartialEq)]
enum PartEnd {
    Whole,
    Cut,
}

// Reads all of a part, which has the ZIP reader check its checksum, and an XML
// part as XML in the same pass: a large part is read once. A checksum that
// does not match is the error, before what the XML showed.
fn read_part(part: impl Read, name: &str) -> Result<PartEnd, String> {
    let mut part = BufReader::new(part);
    let start = part.fill_buf().map_err(|e| not_whole(&e.to_string()))?;
    if !is_xml_part(name) || is_utf16(start) {
        std::io::copy(&mut part, &mut std::io::sink()).map_err(|e| not_whole(&e.to_string()))?;
        return Ok(PartEnd::Whole);
    }
    let mut reader = Reader::from_reader(part);
    let end = xml_end(&mut reader)?;
    std::io::copy(reader.get_mut(), &mut std::io::sink()).map_err(|e| not_whole(&e.to_string()))?;
    Ok(end)
}

fn is_xml_part(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".xml") || lower.ends_with(".rels")
}

// x2t writes its own parts in UTF-8; a UTF-16 one is the user's, copied as it
// was, and is not read as XML here.
fn is_utf16(start: &[u8]) -> bool {
    start.starts_with(&[0xFF, 0xFE]) || start.starts_with(&[0xFE, 0xFF])
}

// Whole when the part ends with every element it opened closed. Following the
// depth, rather than looking for the end tag in the last bytes, lets blanks,
// comments and processing instructions of any length follow the root, and a
// cut inside one of them is a syntax error.
fn xml_end<R: BufRead>(reader: &mut Reader<R>) -> Result<PartEnd, String> {
    let mut event = Vec::new();
    let mut depth = 0usize;
    let mut saw_element = false;
    loop {
        event.clear();
        match reader.read_event_into(&mut event) {
            Ok(Event::Start(_)) => {
                depth += 1;
                saw_element = true;
            }
            Ok(Event::Empty(_)) => saw_element = true,
            Ok(Event::End(_)) => depth = depth.saturating_sub(1),
            Ok(Event::Eof) if saw_element && depth == 0 => return Ok(PartEnd::Whole),
            Ok(Event::Eof) => return Ok(PartEnd::Cut),
            Ok(_) => {}
            Err(quick_xml::Error::Io(error)) => return Err(not_whole(&error.to_string())),
            Err(_) => return Ok(PartEnd::Cut),
        }
    }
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

        let error = check("cut-document.docx", &package).unwrap_err();

        assert!(error.ends_with(": x2t left word/document.xml incomplete"), "{}", error);
    }

    #[test]
    fn an_end_tag_with_blanks_around_it_passes() {
        let package = package_of(&[("_rels/.rels", b"<Relationships>\n</Relationships \r\n>\r\n".to_vec())]);

        assert_eq!(check("blanks.docx", &package), Ok(()));
    }

    // A part of the user's that x2t keeps, such as a custom XML part.
    fn check_part(name: &str, xml: &[u8]) -> Result<(), String> {
        check(name, &package_of(&[("customXml/item1.xml", xml.to_vec())]))
    }

    fn long_blanks() -> String {
        " \r\n\t".repeat(1024)
    }

    #[test]
    fn a_comment_after_the_root_passes() {
        assert_eq!(check_part("comment.docx", b"<r></r><!--metadata-->"), Ok(()));
        let long_comment = format!("<r></r>\n<!--{}-->\n", "metadata ".repeat(512));
        assert_eq!(check_part("long-comment.docx", long_comment.as_bytes()), Ok(()));
    }

    #[test]
    fn a_processing_instruction_after_the_root_passes() {
        assert_eq!(check_part("instruction.docx", b"<r></r><?metadata?>"), Ok(()));
        let long_instruction = format!("<r></r>\n<?metadata {}?>\n", "value ".repeat(512));
        assert_eq!(check_part("long-instruction.docx", long_instruction.as_bytes()), Ok(()));
    }

    #[test]
    fn more_than_a_kib_of_blanks_after_the_root_passes() {
        let xml = format!("<r></r>{}", long_blanks());

        assert_eq!(check_part("blanks-after.docx", xml.as_bytes()), Ok(()));
    }

    #[test]
    fn a_comment_cut_after_the_root_is_refused() {
        let error = check_part("cut-comment.docx", b"<r></r><!--metada").unwrap_err();

        assert!(error.ends_with(": x2t left customXml/item1.xml incomplete"), "{}", error);
    }

    #[test]
    fn a_processing_instruction_cut_after_the_root_is_refused() {
        let error = check_part("cut-instruction.docx", b"<r></r><?metada").unwrap_err();

        assert!(error.ends_with(": x2t left customXml/item1.xml incomplete"), "{}", error);
    }

    // A cut inside the blanks after the root leaves the document whole; a cut
    // among blanks before the root's end tag does not.
    #[test]
    fn a_root_cut_among_more_than_a_kib_of_blanks_is_refused() {
        let xml = format!("<r><a/>{}</r", long_blanks());

        let error = check_part("cut-among-blanks.docx", xml.as_bytes()).unwrap_err();

        assert!(error.ends_with(": x2t left customXml/item1.xml incomplete"), "{}", error);
    }

    #[test]
    fn a_root_left_open_is_refused() {
        let error = check_part("open-root.docx", b"<r><a></a>").unwrap_err();

        assert!(error.ends_with(": x2t left customXml/item1.xml incomplete"), "{}", error);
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
