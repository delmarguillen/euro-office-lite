// The parts a package keeps its content in. x2t reads each of them up to the
// first thing its XML parser cannot read and reports no error
// (CDocument::read, OOXML/DocxFormat/Document.cpp:469-481 at v10.0.0.169).

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Seek};
use std::path::Path;

use quick_xml::events::Event;
use quick_xml::Reader;

use crate::package_family::{self, PackageKind};
use crate::package_relationships::{self, Relationship};
use crate::x2t_task::ContentSample;

// Whether x2t reads to their end the parts the file keeps its content in. A
// file that holds no package, or a package x2t tells no kind from, has none
// to judge.
pub fn are_whole(path: &Path, content: &ContentSample) -> bool {
    if !content.may_hold_a_package() {
        return true;
    }
    let Ok(file) = std::fs::File::open(path) else {
        return true;
    };
    let Ok(mut archive) = zip::ZipArchive::new(file) else {
        return true;
    };
    archive_parts_are_whole(&mut archive)
}

fn archive_parts_are_whole<R: Read + Seek>(archive: &mut zip::ZipArchive<R>) -> bool {
    match package_family::kind_of_package(archive) {
        Some(PackageKind::Ooxml) => ooxml_parts_are_whole(archive),
        Some(PackageKind::Odf) => odf_content_is_whole(archive),
        None => true,
    }
}

// x2t compares the Type of a relationship from its last "/" on
// (operator ==, OOXML/DocxFormat/FileType.h:98-111).
const MAIN_PART_KIND: &str = "/officeDocument";
// x2t opens a workbook without one of its sheets, and a presentation without
// one of its slides, with nothing in their place.
const KINDS_THAT_HAVE_TO_BE_THERE: [&str; 2] = ["/worksheet", "/slide"];
// The other parts of the main part that hold what the user wrote, judged
// only when the package has them.
const KINDS_READ_WHEN_THERE: [&str; 6] =
    ["/sharedStrings", "/header", "/footer", "/footnotes", "/endnotes", "/comments"];

fn ooxml_parts_are_whole<R: Read + Seek>(archive: &mut zip::ZipArchive<R>) -> bool {
    let entries = Entries::of(archive);
    let root = relationships_in(archive, &entries, package_relationships::ROOT_RELS);
    let main_targets = targets_of(&root, &[MAIN_PART_KIND]);
    // x2t opens a package that names several main parts from one of them.
    if main_targets.len() > 1 {
        return true;
    }
    let Some(main) = main_targets.first().and_then(|target| entries.part("", target)) else {
        return false;
    };
    if !part_is_whole(archive, main) {
        return false;
    }
    let Some(main_name) = archive.name_for_index(main).map(with_forward_slashes) else {
        return false;
    };
    let folder = folder_of(&main_name);
    let related = relationships_in(archive, &entries, &rels_name_of(&main_name));
    let needed = targets_of(&related, &KINDS_THAT_HAVE_TO_BE_THERE);
    let optional = targets_of(&related, &KINDS_READ_WHEN_THERE);
    needed.iter().all(|target| entries.part(folder, target).is_some_and(|part| part_is_whole(archive, part)))
        && optional.iter().all(|target| entries.part(folder, target).map_or(true, |part| part_is_whole(archive, part)))
}

const ODF_CONTENT: &str = "content.xml";
const ODF_MANIFEST: &str = "META-INF/manifest.xml";
const ODF_ENCRYPTION: &[u8] = b"encryption-data";

// x2t reads the content of an ODF package from content.xml, and stops with
// an error at a package with a password, whose parts are not XML
// (odf_document::Impl, OdfFile/Reader/Format/odf_document_impl.cpp:201-232).
fn odf_content_is_whole<R: Read + Seek>(archive: &mut zip::ZipArchive<R>) -> bool {
    let manifest = package_family::read_part(archive, ODF_MANIFEST).unwrap_or_default();
    if package_family::contains(&manifest, ODF_ENCRYPTION) {
        return true;
    }
    let Some(content) = Entries::of(archive).part("", ODF_CONTENT) else {
        return false;
    };
    part_is_whole(archive, content)
}

// The entries of a package by name. x2t extracts a package into a folder,
// where on Windows and macOS a name finds the file that differs from it only
// in case, and on Windows "\" separates folders as "/" does.
struct Entries {
    by_folded_name: HashMap<String, usize>,
}

impl Entries {
    fn of<R: Read + Seek>(archive: &zip::ZipArchive<R>) -> Entries {
        let mut by_folded_name = HashMap::new();
        for index in 0..archive.len() {
            let Some(name) = archive.name_for_index(index) else {
                continue;
            };
            by_folded_name.entry(folded(name)).or_insert(index);
        }
        Entries { by_folded_name }
    }

    fn named(&self, name: &str) -> Option<usize> {
        self.by_folded_name.get(&folded(name)).copied()
    }

    // The entry x2t reads for an internal target: it looks from the folder
    // of the part that names it, and a presentation from the package root
    // too (FileContainer::CorrectPathRels, OOXML/PPTXFormat/FileContainer.cpp).
    fn part(&self, folder: &str, target: &str) -> Option<usize> {
        [folder, ""]
            .iter()
            .filter_map(|base| package_relationships::resolved_target(base, target))
            .find_map(|name| self.named(&name))
    }
}

fn folded(name: &str) -> String {
    with_forward_slashes(name).to_lowercase()
}

fn with_forward_slashes(name: &str) -> String {
    name.replace('\\', "/")
}

// "word" for word/document.xml, the package root for a part outside any
// folder.
fn folder_of(part_name: &str) -> &str {
    part_name.rsplit_once('/').map_or("", |(folder, _)| folder)
}

// word/_rels/document.xml.rels for word/document.xml.
fn rels_name_of(part_name: &str) -> String {
    let (folder, file) = part_name.rsplit_once('/').unwrap_or(("", part_name));
    format!("{folder}/_rels/{file}.rels").trim_start_matches('/').to_string()
}

// The relationships of a .rels part, none when the package does not have it
// or it cannot be read.
fn relationships_in<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    entries: &Entries,
    rels_name: &str,
) -> Vec<Relationship> {
    let Some(index) = entries.named(rels_name) else {
        return Vec::new();
    };
    let limit = package_relationships::LIMITS.rels_bytes;
    let Some(xml) = package_relationships::read_rels(archive, index, limit) else {
        return Vec::new();
    };
    package_relationships::read_relationships(&xml).unwrap_or_default()
}

// The targets of the relationships to a part of the package whose Type ends
// like one of `kinds`.
fn targets_of<'a>(relationships: &'a [Relationship], kinds: &[&str]) -> Vec<&'a str> {
    relationships
        .iter()
        .filter(|relationship| !relationship.x2t_external)
        .filter(|relationship| relationship.kinds.iter().any(|kind| ends_like_one_of(kind, kinds)))
        .flat_map(|relationship| relationship.targets.iter().map(String::as_str))
        .collect()
}

fn ends_like_one_of(kind: &str, kinds: &[&str]) -> bool {
    let Some(last_slash) = kind.rfind('/') else {
        return false;
    };
    kinds.contains(&&kind[last_slash..])
}

// Only a part named .xml is XML: a binary workbook keeps its parts in .bin.
fn part_is_whole<R: Read + Seek>(archive: &mut zip::ZipArchive<R>, index: usize) -> bool {
    let Ok(part) = archive.by_index(index) else {
        return false;
    };
    if !part.name().to_lowercase().ends_with(".xml") {
        return true;
    }
    xml_is_whole(BufReader::new(part))
}

// Whether libxml2, the parser of x2t, reads this XML to the end of its root
// element; what follows the root, the checksum of the entry included, is not
// read. UTF-16, or a declared encoding other than UTF-8, is left to x2t.
fn xml_is_whole<R: BufRead>(mut source: R) -> bool {
    let Ok(start) = source.fill_buf() else {
        return false;
    };
    if starts_like_utf16(start) {
        return true;
    }
    let mut reader = Reader::from_reader(source);
    reader.config_mut().check_comments = true;
    let mut buffer = Vec::new();
    let mut depth = 0usize;
    loop {
        buffer.clear();
        let Ok(event) = reader.read_event_into(&mut buffer) else {
            return false;
        };
        if !libxml2_reads(&event) {
            return false;
        }
        match event {
            Event::Eof => return false,
            Event::Decl(declaration) if !package_relationships::declares_utf8(&declaration) => return true,
            Event::Empty(_) if depth == 0 => return true,
            Event::Start(_) => depth += 1,
            Event::End(_) if depth == 1 => return true,
            Event::End(_) => depth = depth.saturating_sub(1),
            Event::Text(text) if depth == 0 && !is_blank(&text) => return false,
            _ => {}
        }
    }
}

const UTF16_BOMS: [&[u8]; 2] = [&[0xFF, 0xFE], &[0xFE, 0xFF]];

// UTF-16 has a byte order mark, or a zero byte in its first character.
fn starts_like_utf16(start: &[u8]) -> bool {
    UTF16_BOMS.iter().any(|bom| start.starts_with(bom)) || start.iter().take(2).any(|byte| *byte == 0)
}

// libxml2 stops at a byte sequence that is not UTF-8 and at a control
// character other than tab, line feed and carriage return.
fn libxml2_reads(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).is_ok() && !bytes.iter().any(|byte| is_refused_control(*byte))
}

fn is_refused_control(byte: u8) -> bool {
    byte < 0x20 && !matches!(byte, b'\t' | b'\n' | b'\r')
}

fn is_blank(text: &[u8]) -> bool {
    text.iter().all(u8::is_ascii_whitespace)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    const DECLARATION: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>";
    const RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    const DOCX_MAIN: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
    const XLSX_MAIN: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml";
    const XLSB_MAIN: &str = "application/vnd.ms-excel.sheet.binary.macroEnabled.main";
    const PPTX_MAIN: &str =
        "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml";
    const ODT_MIMETYPE: &str = "application/vnd.oasis.opendocument.text";

    fn xml(body: &str) -> Vec<u8> {
        format!("{DECLARATION}{body}").into_bytes()
    }

    fn document(paragraphs: usize) -> Vec<u8> {
        let body: String = (0..paragraphs).map(|i| format!("<w:p><w:r><w:t>Paragraph {i}</w:t></w:r></w:p>")).collect();
        xml(&format!("<w:document xmlns:w=\"w\"><w:body>{body}<w:sectPr/></w:body></w:document>"))
    }

    fn content_types(main_type: &str) -> Vec<u8> {
        xml(&format!("<Types><Override PartName=\"/main\" ContentType=\"{main_type}\"/></Types>"))
    }

    // rels(&[("officeDocument", "word/document.xml")]): a .rels part.
    fn rels(relationships: &[(&str, &str)]) -> Vec<u8> {
        let lines: String = relationships
            .iter()
            .enumerate()
            .map(|(i, (kind, target))| format!("<Relationship Id=\"rId{i}\" Type=\"{RELATIONSHIPS}/{kind}\" Target=\"{target}\"/>"))
            .collect();
        xml(&format!("<Relationships>{lines}</Relationships>"))
    }

    type Parts = Vec<(&'static str, Vec<u8>)>;

    fn docx(main_part: Vec<u8>) -> Parts {
        vec![
            ("[Content_Types].xml", content_types(DOCX_MAIN)),
            ("_rels/.rels", rels(&[("officeDocument", "word/document.xml")])),
            ("word/document.xml", main_part),
        ]
    }

    fn docx_with(kind: &'static str, name: &'static str, part: Vec<u8>) -> Parts {
        let target = name.strip_prefix("word/").unwrap();
        let mut parts = docx(document(1));
        parts.push(("word/_rels/document.xml.rels", rels(&[(kind, target)])));
        parts.push((name, part));
        parts
    }

    fn xlsx(sheet: Vec<u8>, strings: Vec<u8>) -> Parts {
        vec![
            ("[Content_Types].xml", content_types(XLSX_MAIN)),
            ("_rels/.rels", rels(&[("officeDocument", "xl/workbook.xml")])),
            ("xl/workbook.xml", xml("<workbook><sheets><sheet name=\"S\" sheetId=\"1\"/></sheets></workbook>")),
            ("xl/_rels/workbook.xml.rels", rels(&[("worksheet", "worksheets/sheet1.xml"), ("sharedStrings", "sharedStrings.xml")])),
            ("xl/worksheets/sheet1.xml", sheet),
            ("xl/sharedStrings.xml", strings),
        ]
    }

    fn pptx(slide: Vec<u8>) -> Parts {
        vec![
            ("[Content_Types].xml", content_types(PPTX_MAIN)),
            ("_rels/.rels", rels(&[("officeDocument", "ppt/presentation.xml")])),
            ("ppt/presentation.xml", xml("<p:presentation xmlns:p=\"p\"/>")),
            ("ppt/_rels/presentation.xml.rels", rels(&[("slide", "slides/slide1.xml")])),
            ("ppt/slides/slide1.xml", slide),
        ]
    }

    fn odt(content: Vec<u8>, manifest: &str) -> Parts {
        vec![
            ("mimetype", ODT_MIMETYPE.as_bytes().to_vec()),
            ("META-INF/manifest.xml", xml(manifest)),
            ("content.xml", content),
        ]
    }

    fn whole_sheet() -> Vec<u8> {
        xml("<worksheet><sheetData><row r=\"1\"><c r=\"A1\"><v>1</v></c></row></sheetData></worksheet>")
    }

    fn whole_strings() -> Vec<u8> {
        xml("<sst><si><t>text</t></si></sst>")
    }

    fn whole_slide() -> Vec<u8> {
        xml("<p:sld xmlns:p=\"p\"><p:cSld/></p:sld>")
    }

    fn whole_content() -> Vec<u8> {
        xml("<office:document-content xmlns:office=\"o\"><office:body/></office:document-content>")
    }

    // The first half of a part: it ends inside an element.
    fn cut(part: Vec<u8>) -> Vec<u8> {
        part[..part.len() / 2].to_vec()
    }

    fn without(parts: Parts, name: &str) -> Parts {
        parts.into_iter().filter(|(part, _)| *part != name).collect()
    }

    fn package(parts: &Parts) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in parts {
            writer.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn whole(parts: Parts) -> bool {
        package_is_whole(package(&parts))
    }

    fn package_is_whole(bytes: Vec<u8>) -> bool {
        archive_parts_are_whole(&mut zip::ZipArchive::new(Cursor::new(bytes)).unwrap())
    }

    fn xml_whole(text: &[u8]) -> bool {
        xml_is_whole(text)
    }

    #[test]
    fn a_document_with_its_main_part_whole_is_accepted() {
        assert!(whole(docx(document(3))));
        assert!(whole(xlsx(whole_sheet(), whole_strings())));
        assert!(whole(pptx(whole_slide())));
        assert!(whole(odt(whole_content(), "<manifest:manifest xmlns:manifest=\"m\"/>")));
    }

    // The harness cases docx-document-cut, docx-document-text and
    // docx-document-missing.
    #[test]
    fn a_document_whose_main_part_cannot_be_read_to_its_end_is_refused() {
        assert!(!whole(docx(cut(document(3)))), "cut");
        assert!(!whole(docx(b"Paragraph 0: plain text\n".to_vec())), "plain text");
        assert!(!whole(docx(Vec::new())), "empty");
        assert!(!whole(without(docx(document(3)), "word/document.xml")), "missing");
    }

    // The harness case docx-empty.
    #[test]
    fn a_document_with_no_text_is_accepted() {
        assert!(whole(docx(document(0))));
        assert!(whole(docx(xml("<w:document xmlns:w=\"w\"><w:body/></w:document>"))));
        assert!(whole(docx(xml("<w:document xmlns:w=\"w\"/>"))));
    }

    #[test]
    fn a_package_that_names_no_main_part_is_refused() {
        assert!(!whole(without(docx(document(3)), "_rels/.rels")), "no _rels/.rels");
        let mut other_kind = docx(document(3));
        other_kind[1].1 = rels(&[("extended-properties", "word/document.xml")]);
        assert!(!whole(other_kind), "no officeDocument relationship");
        let mut cut_rels = docx(document(3));
        cut_rels[1].1 = cut(rels(&[("officeDocument", "word/document.xml")]));
        assert!(!whole(cut_rels), "_rels/.rels cut");
    }

    #[test]
    fn the_main_part_is_found_as_x2t_finds_it() {
        for target in ["/word/document.xml", "word\\document.xml", "./word/document.xml", "Word/Document.xml"] {
            let mut parts = docx(document(3));
            parts[1].1 = rels(&[("officeDocument", target)]);
            assert!(whole(parts), "{target}");
        }
        let strict = "<Relationships><Relationship Id=\"rId1\" Target=\"word/document.xml\" \
            Type=\"http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument\"/></Relationships>";
        let mut parts = docx(document(3));
        parts[1].1 = xml(strict);
        assert!(whole(parts), "strict");
    }

    #[test]
    fn entries_named_with_backslashes_are_found() {
        let sheet_rels = rels(&[("worksheet", "worksheets/sheet1.xml")]);
        let workbook = |sheet: Vec<u8>| -> Parts {
            vec![
                ("[Content_Types].xml", content_types(XLSX_MAIN)),
                ("_rels\\.rels", rels(&[("officeDocument", "xl/workbook.xml")])),
                ("xl\\workbook.xml", xml("<workbook/>")),
                ("xl\\_rels\\workbook.xml.rels", sheet_rels.clone()),
                ("xl\\worksheets\\sheet1.xml", sheet),
            ]
        };
        let names = zip::ZipArchive::new(Cursor::new(package(&workbook(whole_sheet())))).unwrap();
        assert!(names.file_names().any(|name| name == "xl\\worksheets\\sheet1.xml"));
        assert!(whole(workbook(whole_sheet())));
        assert!(!whole(workbook(cut(whole_sheet()))));
    }

    #[test]
    fn a_package_that_names_several_main_parts_is_left_to_x2t() {
        let mut parts = docx(document(3));
        parts[1].1 = rels(&[("officeDocument", "word/none.xml"), ("officeDocument", "word/document.xml")]);
        assert!(whole(parts));
    }

    #[test]
    fn a_workbook_needs_each_sheet_whole() {
        assert!(!whole(xlsx(cut(whole_sheet()), whole_strings())), "cut");
        assert!(!whole(xlsx(b"not a sheet".to_vec(), whole_strings())), "plain text");
        assert!(!whole(without(xlsx(whole_sheet(), whole_strings()), "xl/worksheets/sheet1.xml")), "missing");
    }

    #[test]
    fn a_presentation_needs_each_slide_whole() {
        assert!(!whole(pptx(cut(whole_slide()))), "cut");
        assert!(!whole(without(pptx(whole_slide()), "ppt/slides/slide1.xml")), "missing");
    }

    #[test]
    fn a_slide_is_also_found_from_the_package_root() {
        let mut parts = pptx(whole_slide());
        parts[3].1 = rels(&[("slide", "ppt/slides/slide1.xml")]);
        assert!(whole(parts));
    }

    #[test]
    fn the_other_parts_with_text_are_judged_only_when_they_are_there() {
        assert!(!whole(xlsx(whole_sheet(), cut(whole_strings()))), "sharedStrings cut");
        assert!(whole(without(xlsx(whole_sheet(), whole_strings()), "xl/sharedStrings.xml")), "sharedStrings missing");
        let parts = [
            ("header", "word/header1.xml", "<w:hdr xmlns:w=\"w\"><w:p/></w:hdr>"),
            ("footer", "word/footer1.xml", "<w:ftr xmlns:w=\"w\"><w:p/></w:ftr>"),
            ("footnotes", "word/footnotes.xml", "<w:footnotes xmlns:w=\"w\"><w:footnote/></w:footnotes>"),
            ("endnotes", "word/endnotes.xml", "<w:endnotes xmlns:w=\"w\"><w:endnote/></w:endnotes>"),
            ("comments", "word/comments.xml", "<w:comments xmlns:w=\"w\"><w:comment/></w:comments>"),
        ];
        for (kind, name, body) in parts {
            assert!(whole(docx_with(kind, name, xml(body))), "{kind} whole");
            assert!(!whole(docx_with(kind, name, cut(xml(body)))), "{kind} cut");
            assert!(whole(without(docx_with(kind, name, xml(body)), name)), "{kind} missing");
        }
    }

    #[test]
    fn a_part_of_another_kind_is_not_judged() {
        assert!(whole(docx_with("styles", "word/styles.xml", b"not styles".to_vec())));
    }

    #[test]
    fn a_binary_workbook_only_needs_its_parts_to_be_there() {
        let parts: Parts = vec![
            ("[Content_Types].xml", content_types(XLSB_MAIN)),
            ("_rels/.rels", rels(&[("officeDocument", "xl/workbook.bin")])),
            ("xl/workbook.bin", vec![0x83, 0x01, 0x00]),
            ("xl/_rels/workbook.bin.rels", rels(&[("worksheet", "worksheets/sheet1.bin")])),
            ("xl/worksheets/sheet1.bin", vec![0x81, 0x01, 0x00]),
        ];
        assert!(whole(parts.clone()));
        assert!(!whole(without(parts, "xl/worksheets/sheet1.bin")));
    }

    #[test]
    fn an_odf_package_needs_its_content_whole() {
        let manifest = "<manifest:manifest xmlns:manifest=\"m\"/>";
        assert!(!whole(odt(cut(whole_content()), manifest)), "cut");
        assert!(!whole(odt(b"not content".to_vec(), manifest)), "plain text");
        assert!(!whole(without(odt(whole_content(), manifest), "content.xml")), "missing");
    }

    #[test]
    fn an_odf_package_with_a_password_is_left_to_x2t() {
        let manifest = "<manifest:manifest xmlns:manifest=\"m\"><manifest:file-entry manifest:full-path=\"content.xml\">\
            <manifest:encryption-data/></manifest:file-entry></manifest:manifest>";
        assert!(whole(odt(vec![0x9C, 0x00, 0x01, 0xFF], manifest)));
    }

    #[test]
    fn a_package_x2t_tells_no_kind_from_is_not_judged() {
        assert!(whole(vec![("word/document.xml", cut(document(3)))]), "no content types");
        let epub: Parts = vec![("mimetype", b"application/epub+zip".to_vec())];
        assert!(whole(epub), "an EPUB");
    }

    // Each line is a word/document.xml x2t 10.0.0.169 reads every paragraph of.
    #[test]
    fn xml_x2t_reads_to_the_end_is_whole() {
        let root = "<w:document xmlns:w=\"w\"><w:body><w:p/></w:body></w:document>";
        let accepted: [(&str, Vec<u8>); 15] = [
            ("as written", xml(root)),
            ("no declaration", root.as_bytes().to_vec()),
            ("a blank line first", format!("\n{DECLARATION}{root}").into_bytes()),
            ("a UTF-8 byte order mark", [b"\xEF\xBB\xBF".as_slice(), &xml(root)].concat()),
            ("text after the root", xml(&format!("{root}text after"))),
            ("a second root", xml(&format!("{root}<w:document/>"))),
            ("bytes that are not UTF-8 after the root", [xml(root).as_slice(), b"\xFF\x00"].concat()),
            ("a prefix that is not declared", xml("<w:document><zz:q/></w:document>")),
            ("an end tag with a space", xml("<w:document><w:p></w:p ></w:document >")),
            ("a CDATA section", xml("<w:document><![CDATA[a < b]]></w:document>")),
            ("a processing instruction", xml("<w:document><?pi x?></w:document>")),
            ("a document type", xml(&format!("<!DOCTYPE doc [<!ENTITY e \"x\">]>{root}"))),
            ("DEL in text", xml("<w:document>a\x7Fb</w:document>")),
            ("another encoding declared", b"<?xml version=\"1.0\" encoding=\"windows-1252\"?><w:document>caf\xE9</w:document>".to_vec()),
            ("non-ASCII text", xml("<w:document>café 日本語 😀</w:document>")),
        ];
        for (what, text) in accepted {
            assert!(xml_whole(&text), "{what}");
        }
    }

    #[test]
    fn xml_in_utf16_is_left_to_x2t() {
        let text = "<?xml version=\"1.0\" encoding=\"UTF-16\"?><w:document/>";
        let little_endian: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let big_endian: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
        assert!(xml_whole(&[b"\xFF\xFE".as_slice(), &little_endian].concat()), "little endian with a mark");
        assert!(xml_whole(&[b"\xFE\xFF".as_slice(), &big_endian].concat()), "big endian with a mark");
        assert!(xml_whole(&little_endian), "little endian without a mark");
        assert!(xml_whole(&big_endian), "big endian without a mark");
    }

    // Each line is a word/document.xml x2t 10.0.0.169 loses paragraphs of.
    #[test]
    fn xml_x2t_stops_inside_is_not_whole() {
        let refused: [(&str, Vec<u8>); 14] = [
            ("nothing", Vec::new()),
            ("only a declaration", xml("")),
            ("plain text", b"plain text".to_vec()),
            ("text before the declaration", format!("text{DECLARATION}<w:document/>").into_bytes()),
            ("a root that is not closed", xml("<w:document><w:body>")),
            ("an element cut inside its tag", xml("<w:document><w:bo")),
            ("an end tag of another element", xml("<w:document><w:p><w:r></w:p></w:r></w:document>")),
            ("a byte that is not UTF-8", xml("<w:document>a\u{0}b</w:document>").iter().map(|b| if *b == 0 { 0xFF } else { *b }).collect()),
            ("Latin-1 text under no declared encoding", b"<w:document>caf\xE9</w:document>".to_vec()),
            ("a zero byte", xml("<w:document>a\u{0}b</w:document>")),
            ("a control character in text", xml("<w:document>a\u{1}b</w:document>")),
            ("a control character in an attribute", xml("<w:document><w:p w:a=\"\u{1}\"/></w:document>")),
            ("a form feed", xml("<w:document>a\u{C}b</w:document>")),
            ("a comment with two hyphens inside", xml("<w:document><!-- a -- b --></w:document>")),
        ];
        for (what, text) in refused {
            assert!(!xml_whole(&text), "{what}");
        }
    }

    #[test]
    fn an_ampersand_that_starts_no_reference_is_not_whole() {
        assert!(!xml_whole(&xml("<w:document>A & B</w:document>")));
        assert!(xml_whole(&xml("<w:document>A &amp; B &#233;</w:document>")));
    }

    // Stored, so the bytes of the part are in the file as they are.
    fn stored_docx(main_part: &[u8]) -> Vec<u8> {
        let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in docx(main_part.to_vec()) {
            writer.start_file(name, stored).unwrap();
            writer.write_all(&bytes).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn position_of(bytes: &[u8], word: &[u8]) -> usize {
        bytes.windows(word.len()).position(|window| window == word).unwrap()
    }

    // x2t reads every paragraph of a part whose checksum is wrong and whose
    // bytes are whole.
    #[test]
    fn a_part_with_a_wrong_checksum_and_whole_bytes_is_accepted() {
        let main_part = document(3);
        let mut bytes = stored_docx(&main_part);
        let checksum = crc32_of(&main_part).to_le_bytes();
        let mut found = 0;
        while let Some(at) = bytes.windows(4).position(|window| window == checksum) {
            bytes[at] ^= 0xFF;
            found += 1;
        }
        assert_eq!(found, 2, "the local header and the central directory");
        assert!(package_is_whole(bytes));
    }

    #[test]
    fn a_part_with_bytes_overwritten_is_refused() {
        let mut bytes = stored_docx(&document(3));
        let at = position_of(&bytes, b"Paragraph 1");
        bytes[at..at + 8].fill(0);
        assert!(!package_is_whole(bytes));
    }

    fn crc32_of(bytes: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for byte in bytes {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
            }
        }
        !crc
    }

    fn documents_in(folder: &str) -> Vec<std::path::PathBuf> {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(folder);
        std::fs::read_dir(&folder).unwrap().map(|entry| entry.unwrap().path()).filter(|path| path.is_file()).collect()
    }

    // The corpus LibreOffice exported, the fixtures other programs wrote and
    // the blank documents a new one starts from.
    #[test]
    fn the_documents_of_the_repository_are_whole() {
        let documents = [documents_in("../tests/corpus"), documents_in("../tests/fixtures"), documents_in("templates")].concat();
        assert!(documents.len() >= 30, "{}", documents.len());
        for document in documents {
            let content = ContentSample::read(&document).unwrap();
            assert!(are_whole(&document, &content), "{}", document.display());
        }
    }
}
