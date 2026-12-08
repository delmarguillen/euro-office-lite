// Opens a TXT or CSV with a real x2t the way open_file does and saves it back
// the way save_file does, with no edit in between. Ignored by default: it
// needs x2t and its libraries in EO_X2T_BINARIES (the folder the app ships as
// binaries/), as get-x2t-ci.sh unpacks them.
// Run: EO_X2T_BINARIES=/path/binaries cargo test -- --ignored real_x2t
use crate::text_import::{detect_file, finish_saved_text, TextKind, TextOptions};
use crate::x2t_task::{
    convert_env, convert_params_xml, detect_format, is_x2t_binary, params_path, write_file,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

const EDITOR_BIN: i32 = 8192;

fn binaries_dir() -> PathBuf {
    let Ok(binaries) = std::env::var("EO_X2T_BINARIES") else {
        panic!("EO_X2T_BINARIES is not set");
    };
    PathBuf::from(binaries)
}

fn x2t_in(binaries_dir: &Path) -> PathBuf {
    let entries = std::fs::read_dir(binaries_dir).expect("EO_X2T_BINARIES is not a folder");
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_x2t_binary(&name) {
            return entry.path();
        }
    }
    panic!("no x2t in EO_X2T_BINARIES");
}

// One x2t run with the parameters and the environment the app gives it.
fn convert(
    from: &Path,
    to: &Path,
    format_to: i32,
    temp_dir: &Path,
    options: Option<TextOptions>,
) -> Result<(), String> {
    let binaries_dir = binaries_dir();
    let params = params_path(temp_dir, "convert");
    let xml = convert_params_xml(
        &from.to_string_lossy(),
        &to.to_string_lossy(),
        format_to,
        &temp_dir.to_string_lossy(),
        &options.map(|options| options.xml_elements()).unwrap_or_default(),
    );
    write_file(&params, &xml).unwrap();
    let mut command = std::process::Command::new(x2t_in(&binaries_dir));
    command.current_dir(&binaries_dir).arg(&params).envs(convert_env(&binaries_dir));
    let Ok(output) = crate::x2t_task::run_with_time_limit(&mut command, X2T_TIME_LIMIT) else {
        return Err(format!("x2t did not end in {} s", X2T_TIME_LIMIT.as_secs()));
    };
    match output.status.code() {
        Some(0) => Ok(()),
        code => Err(format!("x2t exit code {:?}", code)),
    }
}

// x2t reads any of these texts in under a second.
const X2T_TIME_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

// A folder of its own for each file a test opens.
fn fresh_dir() -> PathBuf {
    let n = NEXT_DIR.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("eo-real-x2t-text-{}-{}", std::process::id(), n));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

// What the file holds after the app opens it and saves it with no edit, or
// the error the open ends with.
fn open_and_save(name: &str, content: &[u8]) -> Result<Vec<u8>, String> {
    let dir = fresh_dir();
    let original = dir.join(name);
    std::fs::write(&original, content).unwrap();
    let kind = TextKind::for_path(&original).expect("a TXT or CSV name");
    let options = detect_file(&original, kind).map_err(|e| format!("detect: {}", e))?;

    let editor_bin = dir.join("Editor.bin");
    let input = crate::converter::prepare_editor_input(&original, &dir, Some(kind), Some(options))?;
    let opened = convert(input.path(), &editor_bin, EDITOR_BIN, &dir, input.options.or(Some(options)));
    drop(input);
    opened?;
    crate::converter::check_text_editor_bin(kind, &editor_bin)?;

    let saved = dir.join("saved").join(name);
    std::fs::create_dir_all(saved.parent().unwrap()).unwrap();
    let save_options = Some(options.for_kind(kind));
    convert(&editor_bin, &saved, detect_format(&saved), &dir, save_options)?;
    finish_saved_text(&saved, kind, options).map_err(|e| format!("finish: {}", e))?;
    let bytes = std::fs::read(&saved).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    Ok(bytes)
}

fn utf16le(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn utf16be(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_be_bytes).collect()
}

fn with_bom(bom: &[u8], body: Vec<u8>) -> Vec<u8> {
    [bom, &body].concat()
}

const LATIN: &str = "Accents áéíóú ñ\r\nSecond line\r\n";
const CJK: &str = "一二三 中文 text\nかな カナ\n";

fn assert_saved_as_opened(label: &str, name: &str, content: &[u8]) {
    let saved = open_and_save(name, content).unwrap_or_else(|error| panic!("{label}: {error}"));
    assert_eq!(saved, content, "{label}");
}

#[test]
#[ignore]
fn real_x2t_keeps_every_byte_of_the_texts_it_opened_before() {
    let utf8 = "Accents áéíóú ñ\nSecond line\n".as_bytes().to_vec();
    let cases: [(&str, &str, Vec<u8>); 9] = [
        ("UTF-8", "a.txt", utf8.clone()),
        ("UTF-8 with a BOM", "a.txt", with_bom(&[0xEF, 0xBB, 0xBF], utf8)),
        ("UTF-16 LE with a BOM", "a.txt", with_bom(&[0xFF, 0xFE], utf16le(LATIN))),
        ("UTF-16 BE with a BOM", "a.txt", with_bom(&[0xFE, 0xFF], utf16be(LATIN))),
        ("CRLF", "a.txt", b"first line\r\nsecond line\r\n".to_vec()),
        ("windows-1252", "a.txt", b"caf\xE9 ni\xF1o\r\n".to_vec()),
        ("text that reads like HTML", "a.txt", b"<html><body><b>x</b></body></html>\n".to_vec()),
        ("CSV with an emoji", "a.csv", "name,icon\nsmile,\u{1F600}\n".as_bytes().to_vec()),
        ("windows-1252 CSV", "a.csv", b"a;b\ncaf\xE9;ni\xF1o\n".to_vec()),
    ];
    for (label, name, content) in cases {
        assert_saved_as_opened(label, name, &content);
    }
}

#[test]
#[ignore]
fn real_x2t_keeps_every_byte_of_a_utf16_txt_without_a_bom() {
    for (label, text) in [("Latin", LATIN), ("CJK and ASCII", CJK)] {
        assert_saved_as_opened(&format!("{label} LE"), "a.txt", &utf16le(text));
        assert_saved_as_opened(&format!("{label} BE"), "a.txt", &utf16be(text));
    }
}

// Only Linux opens these: the x2t of Windows and of macOS has not been tried
// with the UTF-16 copies (text_import::read_copy_formats).
#[cfg(target_os = "linux")]
#[test]
#[ignore]
fn real_x2t_keeps_every_byte_of_a_txt_outside_the_bmp() {
    let emoji = "x\na \u{1F600} b\ny\n";
    let extension_b = "\u{20000}\u{2A6D6} extension B\r\n\r\n";
    let line = "Línea dentro del BMP con acentos y cirílico Привет.\n";
    let long = format!("{}última línea {}\n", line.repeat(2000), '\u{1F600}');
    let cases: [(&str, Vec<u8>); 8] = [
        ("emoji in UTF-8", emoji.as_bytes().to_vec()),
        ("emoji in UTF-8 with a BOM", with_bom(&[0xEF, 0xBB, 0xBF], emoji.as_bytes().to_vec())),
        ("emoji in UTF-16 LE with a BOM", with_bom(&[0xFF, 0xFE], utf16le(emoji))),
        ("emoji in UTF-16 BE with a BOM", with_bom(&[0xFE, 0xFF], utf16be(emoji))),
        ("emoji in UTF-16 LE without a BOM", utf16le("a \u{1F600} b\r\nnext\r\n")),
        ("CJK extension B", extension_b.as_bytes().to_vec()),
        ("HTML with an emoji", "<html><body>\u{1F600}</body></html>\n".as_bytes().to_vec()),
        ("emoji past the first 64 KiB", long.into_bytes()),
    ];
    for (label, content) in cases {
        assert_saved_as_opened(label, "a.txt", &content);
    }
}

// The copy text_import makes for Linux, read by the x2t of this system: what
// to run on Windows and macOS before they open such a TXT too.
#[test]
#[ignore]
fn real_x2t_reads_a_txt_outside_the_bmp_from_utf16_le_without_a_bom() {
    let text = "x\na \u{1F600} b\n\u{20000} y";
    let dir = fresh_dir();
    let copy = dir.join("copy.txt");
    std::fs::write(&copy, utf16le(text)).unwrap();
    let options = crate::text_import::detect(&utf16le("ab"), true, TextKind::Txt);
    assert_eq!(options.encoding, crate::text_import::ENCODING_UTF16_LE);

    let editor_bin = dir.join("Editor.bin");
    convert(&copy, &editor_bin, EDITOR_BIN, &dir, Some(options)).unwrap();
    let written = dir.join("written.txt");
    convert(&editor_bin, &written, detect_format(&written), &dir, Some(options)).unwrap();

    let utf8 = TextOptions { encoding: crate::text_import::ENCODING_UTF8, crlf: false, trailing_breaks: 0, ..options };
    let (rebuilt, _) = crate::text_import::rebuild_txt(&std::fs::read(&written).unwrap(), utf8);
    assert_eq!(String::from_utf8(rebuilt).unwrap(), text);
    let _ = std::fs::remove_dir_all(&dir);
}

// A NUL pattern that fits UTF-16 and single-byte text alike is not opened.
#[test]
#[ignore]
fn real_x2t_is_not_given_a_txt_with_a_doubtful_nul_pattern() {
    let cases: [(&str, Vec<u8>); 4] = [
        ("text and one NUL", b"hello world\0".to_vec()),
        ("words and one NUL", b"abc def ghi\0".to_vec()),
        ("NUL-terminated records", b"abc\0def\0ghi\0jkl\0".to_vec()),
        ("UTF-16 LE that reads as BE", utf16le("一一一\n")),
    ];
    for (label, content) in cases {
        let refused = open_and_save("a.txt", &content).expect_err(label);
        assert!(refused.starts_with(crate::converter::TEXT_NOT_READABLE_ERROR), "{label}: {refused}");
    }
}

// Every file must come back byte for byte. All of them are tried before the
// test fails, so one run names every file that does not.
fn assert_all_saved_as_opened(files: &[(String, Vec<u8>)]) {
    let mut failures = Vec::new();
    for (name, content) in files {
        match open_and_save(name, content) {
            Ok(saved) if &saved == content => {}
            Ok(saved) => failures.push(format!("{name}: saved {saved:02x?}, opened {content:02x?}")),
            Err(error) => failures.push(format!("{name}: {error}")),
        }
    }
    assert!(failures.is_empty(), "{} of {} files:\n{}", failures.len(), files.len(), failures.join("\n"));
}

const UTF8_BOM: &[u8] = &[0xEF, 0xBB, 0xBF];
const UTF16_LE_BOM: &[u8] = &[0xFF, 0xFE];

// `text` under `ext` in UTF-8, UTF-8 with a BOM and UTF-16 LE with a BOM.
fn in_three_encodings(label: &str, ext: &str, text: &str) -> Vec<(String, Vec<u8>)> {
    vec![
        (format!("{label}-utf8.{ext}"), text.as_bytes().to_vec()),
        (format!("{label}-utf8-bom.{ext}"), with_bom(UTF8_BOM, text.as_bytes().to_vec())),
        (format!("{label}-utf16le-bom.{ext}"), with_bom(UTF16_LE_BOM, utf16le(text))),
    ]
}

// The same as a TXT and as a CSV.
fn as_txt_and_csv(label: &str, text: &str) -> Vec<(String, Vec<u8>)> {
    let mut files = in_three_encodings(label, "txt", text);
    files.extend(in_three_encodings(label, "csv", text));
    files
}

fn starting_with(label: &str, first: char) -> Vec<(String, Vec<u8>)> {
    let text = format!("{first}\u{443}\u{434}\u{438},1\n{first}\u{443}\u{431}\u{430}\u{432},2\n");
    as_txt_and_csv(label, &text)
}

#[test]
#[ignore]
fn real_x2t_keeps_every_byte_of_latin_cyrillic_and_cjk_text() {
    let mut files = as_txt_and_csv("latin", "abc,1\nxyz,2\n");
    files.extend(as_txt_and_csv("cyrillic", "\u{443}\u{431}\u{430}\u{432},1\n\u{443}\u{431}\u{459}\u{430}\u{43D}\u{430},2\n"));
    files.extend(as_txt_and_csv("cjk", "\u{4E2D}\u{6587},1\n\u{65E5}\u{672C}\u{8A9E},2\n"));
    // U+4E0D, U+4E0A, U+010D: code units with the bytes of a line break.
    files.extend(as_txt_and_csv("break-bytes", "\u{4E0D}\u{4E0A},1\n\u{10D}aj,2\n"));
    assert_all_saved_as_opened(&files);
}

// U+0409 in UTF-32 LE starts with 09 04, the BOF of an Excel 4 sheet.
#[test]
#[ignore]
fn real_x2t_keeps_every_byte_of_a_text_that_starts_with_cyrillic_lje() {
    assert_all_saved_as_opened(&starting_with("lje", '\u{409}'));
}

// U+0809 in UTF-32 LE starts with 09 08, the BOF of an Excel 97 sheet.
#[test]
#[ignore]
fn real_x2t_keeps_every_byte_of_a_text_that_starts_with_u0809() {
    assert_all_saved_as_opened(&starting_with("u0809", '\u{809}'));
}

// U+0209 in UTF-32 LE starts with 09 02, the BOF of an Excel 3 sheet.
#[test]
#[ignore]
fn real_x2t_keeps_every_byte_of_a_text_that_starts_with_u0209() {
    assert_all_saved_as_opened(&starting_with("u0209", '\u{209}'));
}

// U+A5DB, U+A5DC and U+A5EC in UTF-32 LE start like a Word 97-2003 stream.
#[test]
#[ignore]
fn real_x2t_keeps_every_byte_of_a_text_that_starts_with_a_vai_syllable() {
    let mut files = starting_with("vai-a5db", '\u{A5DB}');
    files.extend(starting_with("vai-a5dc", '\u{A5DC}'));
    files.extend(starting_with("vai-a5ec", '\u{A5EC}'));
    assert_all_saved_as_opened(&files);
}

// U+FFFE in UTF-32 LE starts with FE FF, which x2t's readers take for the BOM
// of UTF-16 BE. A CSV keeps it; in a TXT x2t writes a space for it.
#[test]
#[ignore]
fn real_x2t_keeps_every_byte_of_a_csv_that_starts_with_u_fffe() {
    let text = "\u{FFFE}abc,1\nx,2\n";
    let files = [
        ("fffe-utf8.csv".to_string(), text.as_bytes().to_vec()),
        ("fffe-utf16le-bom.csv".to_string(), with_bom(UTF16_LE_BOM, utf16le(text))),
    ];
    assert_all_saved_as_opened(&files);
}

#[test]
#[ignore]
fn real_x2t_keeps_every_byte_of_a_csv_outside_the_bmp() {
    let emoji = "name,icon\nsmile,\u{1F600}\n\u{20000},2\n";
    // In UTF-16 LE without a BOM these start with "{\rtf1".
    let cjk_then_emoji = "\u{5C7B}\u{7472}\u{3166}\u{1F600},1\nx,2\n";
    let mut files = in_three_encodings("emoji", "csv", emoji);
    files.extend(in_three_encodings("emoji-crlf", "csv", &emoji.replace('\n', "\r\n")));
    files.extend(in_three_encodings("cjk-emoji", "csv", cjk_then_emoji));
    files.extend(in_three_encodings("html-emoji", "csv", "<html>,x\nsmile,\u{1F600}\n"));
    assert_all_saved_as_opened(&files);
}

// The UTF-32 LE copy starts like a sheet, so the copy is UTF-16 LE with a BOM.
#[test]
#[ignore]
fn real_x2t_keeps_every_byte_of_a_csv_that_starts_with_lje_and_holds_an_emoji() {
    let text = "\u{409}\u{443}\u{434}\u{438},\u{1F600}\n\u{20000},2\n";
    let mut files = in_three_encodings("lje-emoji", "csv", text);
    files.extend(in_three_encodings("lje-emoji-crlf", "csv", &text.replace('\n', "\r\n")));
    assert_all_saved_as_opened(&files);
}

#[test]
#[ignore]
fn real_x2t_keeps_every_byte_of_a_text_that_starts_like_xml_html_or_svg() {
    let mut files = as_txt_and_csv("xml", "<?xml version='1.0'?>\n<a>b</a>,1\n");
    files.extend(as_txt_and_csv("xml-root", "<a>b,1\nx,2</a>\n"));
    files.extend(as_txt_and_csv("xml-html", "<?xml version='1.0'?><html><body>b,1\nx,2</body></html>\n"));
    files.extend(as_txt_and_csv("html", "<html><body><b>x</b></body></html>\n"));
    files.extend(as_txt_and_csv("html-open", "<html>,x\nsmile,2\n"));
    files.extend(as_txt_and_csv("svg", "<svg xmlns='http://www.w3.org/2000/svg'><rect/></svg>,1\nx,2\n"));
    files.extend(as_txt_and_csv("svg-root", "<svg>b,1\nx,2</svg>\n"));
    assert_all_saved_as_opened(&files);
}

#[test]
#[ignore]
fn real_x2t_keeps_every_byte_of_a_text_that_starts_like_rtf_a_zip_a_pdf_or_an_editor_document() {
    let mut files = as_txt_and_csv("rtf", "{\\rtf1 hello},1\nx,2\n");
    files.extend(as_txt_and_csv("zip", "PK and more,1\nx,2\n"));
    files.extend(as_txt_and_csv("pdf", "%PDF-1.4 text,1\nx,2\n"));
    files.extend(as_txt_and_csv("docy", "DOCY;v10;0;,1\nXLSY;v10;0;,2\n"));
    assert_all_saved_as_opened(&files);
}

// The texts of the txt-* and csv-* cases of tests/harness that open.
#[test]
#[ignore]
fn real_x2t_keeps_every_byte_of_the_texts_of_the_harness() {
    let bmp = "Acentos \u{E1}\u{E9}\u{ED}\u{F3}\u{FA} \u{F1}\nCir\u{ED}lico \u{41F}\u{440}\u{438}\u{432}\u{435}\u{442}\nChino \u{4E2D} y U+FFFD \u{FFFD}\n";
    let no_bom = "Accents \u{E1}\u{E9}\u{ED}\u{F3}\u{FA} \u{F1}\r\nCyrillic \u{41F}\u{440}\u{438}\u{432}\u{435}\u{442} \u{43C}\u{438}\u{440}\r\n";
    let files = [
        ("bmp.txt".to_string(), bmp.as_bytes().to_vec()),
        ("crlf.txt".to_string(), b"first line\r\nsecond line\r\n".to_vec()),
        ("html.txt".to_string(), b"<html><body><b>x</b></body></html>\n".to_vec()),
        ("utf16le-nobom.txt".to_string(), utf16le(no_bom)),
        ("utf16be-nobom.txt".to_string(), utf16be(no_bom)),
        ("bmp.csv".to_string(), "name,icon\nsmile,\u{263A}\n\u{4E2D},2\n".as_bytes().to_vec()),
    ];
    assert_all_saved_as_opened(&files);
}

// A TXT or CSV that is only a BOM or only line breaks is a document with no text.
#[test]
#[ignore]
fn real_x2t_keeps_every_byte_of_a_txt_or_csv_with_no_text() {
    let files = [
        ("only-bom.txt".to_string(), UTF8_BOM.to_vec()),
        ("only-utf16-bom.txt".to_string(), UTF16_LE_BOM.to_vec()),
        ("only-bom.csv".to_string(), UTF8_BOM.to_vec()),
        ("one-break.txt".to_string(), b"\n".to_vec()),
        ("two-breaks.txt".to_string(), b"\r\n\r\n".to_vec()),
    ];
    assert_all_saved_as_opened(&files);
}

// The UTF-16 LE copy of these starts like a sheet (09 04), a Word document
// (DB A5), RTF ("{\rtf1") and a UTF-8 BOM, so the copy is UTF-16 BE.
#[cfg(target_os = "linux")]
#[test]
#[ignore]
fn real_x2t_keeps_every_byte_of_a_txt_outside_the_bmp_that_starts_like_another_format() {
    let mut files = in_three_encodings("lje-emoji", "txt", "\u{409}\u{443}\u{434}\u{438} \u{1F600}\n\u{409}\u{443}\u{431}\u{430}\u{432}\n");
    files.extend(in_three_encodings("vai-emoji", "txt", "\u{A5DB}abc \u{1F600}\nx\n"));
    files.extend(in_three_encodings("cjk-emoji", "txt", "\u{5C7B}\u{7472}\u{3166}\u{1F600} text\nline\n"));
    files.extend(in_three_encodings("bom-like", "txt", "\u{BBEF}\u{BF} \u{1F600}\nx\n"));
    assert_all_saved_as_opened(&files);
}

// The UTF-16 copy of a TXT that starts with "<?" is XML for libxml2: with any
// first element but html and svg, x2t still reads it as the text it is.
#[cfg(target_os = "linux")]
#[test]
#[ignore]
fn real_x2t_keeps_every_byte_of_a_txt_outside_the_bmp_that_is_xml() {
    let mut files = in_three_encodings("xml", "txt", "<?xml version='1.0'?><a>\u{1F600} text</a>\n");
    files.extend(in_three_encodings("php", "txt", "<?php echo '\u{1F600}'; ?>\n"));
    files.extend(in_three_encodings("upper", "txt", "<?xml version='1.0'?><HTML><BODY>\u{1F600}</BODY></HTML>\n"));
    assert_all_saved_as_opened(&files);
}

// With html or svg as its first element x2t converts it as HTML or SVG from
// either UTF-16 copy, so the app does not give it one.
#[cfg(target_os = "linux")]
#[test]
#[ignore]
fn real_x2t_is_not_given_a_txt_outside_the_bmp_that_is_xml_with_an_html_or_svg_root() {
    let line = "line \u{1F600} of text\n";
    let cases: [(&str, String); 5] = [
        ("XHTML", format!("<?xml version='1.0'?><html><body>{line}</body></html>\n")),
        ("XHTML over 64 KiB", format!("<?xml version='1.0'?><html><body>{}</body></html>\n", line.repeat(5000))),
        ("XHTML after a comment and a DOCTYPE", format!("<?xml version='1.0'?><!-- c --><!DOCTYPE html><html><body>{line}</body></html>\n")),
        ("XHTML after a processing instruction", format!("<?php echo 1; ?>\n<html><body>{line}</body></html>\n")),
        ("SVG", format!("<?xml version='1.0'?><svg><title>{line}</title></svg>\n")),
    ];
    for (label, text) in cases {
        let refused = open_and_save("a.txt", text.as_bytes()).expect_err(label);
        assert!(refused.starts_with(crate::converter::TEXT_NOT_READABLE_ERROR), "{label}: {refused}");
    }
}

// Whether the type check accepts the Editor.bin x2t writes from the UTF-32 LE
// copy of a text that starts with `first`: the copy the app no longer makes.
fn utf32_le_copy_passes_the_type_check(name: &str, first: char) -> bool {
    let dir = fresh_dir();
    let kind = TextKind::for_path(Path::new(name)).unwrap();
    let text = format!("{first}\u{443}\u{434}\u{438},1\nb,2");
    let copy = dir.join(name);
    let utf32le: Vec<u8> = text.chars().flat_map(|c| (c as u32).to_le_bytes()).collect();
    std::fs::write(&copy, utf32le).unwrap();
    let detected = crate::text_import::detect(text.as_bytes(), true, kind);
    let options = TextOptions { encoding: crate::text_import::ENCODING_UTF32_LE, ..detected };
    let editor_bin = dir.join("Editor.bin");
    convert(&copy, &editor_bin, EDITOR_BIN, &dir, Some(options)).expect(name);
    let passes = crate::converter::check_text_editor_bin(kind, &editor_bin).is_ok();
    let _ = std::fs::remove_dir_all(&dir);
    passes
}

// Whether the type check accepts the Editor.bin x2t writes from a UTF-16 LE
// copy of a CSV, with a BOM or without one.
fn utf16_le_copy_passes_the_type_check(text: &str, bom: &[u8]) -> bool {
    let dir = fresh_dir();
    let copy = dir.join("sheet.csv");
    std::fs::write(&copy, with_bom(bom, utf16le(text))).unwrap();
    let detected = crate::text_import::detect(text.as_bytes(), true, TextKind::Csv);
    let options = TextOptions { encoding: crate::text_import::ENCODING_UTF16_LE, ..detected };
    let editor_bin = dir.join("Editor.bin");
    convert(&copy, &editor_bin, EDITOR_BIN, &dir, Some(options)).expect("x2t");
    let passes = crate::converter::check_text_editor_bin(TextKind::Csv, &editor_bin).is_ok();
    let _ = std::fs::remove_dir_all(&dir);
    passes
}

// libxml2 decodes the copy with a BOM and x2t reads it as HTML; the copy
// without one, which Windows falls back to, is read as the sheet it is.
#[test]
#[ignore]
fn real_x2t_reads_a_csv_that_starts_with_markup_as_a_sheet_only_from_utf16_without_a_bom() {
    let text = "<html>,x\nsmile,\u{1F600}";
    assert!(!utf16_le_copy_passes_the_type_check(text, UTF16_LE_BOM));
    assert!(utf16_le_copy_passes_the_type_check(text, &[]));
}

// x2t exits with 0 for all four. It reads the copy that starts with U+0409 as
// an Excel sheet and the one that starts with U+A5DB as a Word document, so the
// type check only refuses the TXT of the first and the CSV of the second.
#[test]
#[ignore]
fn real_x2t_writes_another_editor_bin_from_a_copy_that_starts_like_a_sheet_or_a_document() {
    assert!(!utf32_le_copy_passes_the_type_check("sheet.txt", '\u{409}'));
    assert!(utf32_le_copy_passes_the_type_check("sheet.csv", '\u{409}'));
    assert!(utf32_le_copy_passes_the_type_check("document.txt", '\u{A5DB}'));
    assert!(!utf32_le_copy_passes_the_type_check("document.csv", '\u{A5DB}'));
}
