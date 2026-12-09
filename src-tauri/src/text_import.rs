// Import options for CSV and TXT files, detected from the first bytes of the file.
//
// x2t refuses to read CSV or TXT without an encoding and, for CSV, a delimiter,
// and it does not work them out itself: it does not detect the delimiter, and for
// CSV a BOM is not enough for the encoding. A wrong value does not fail either, it
// gives a wrong document (everything in one column, or garbled accents). So they
// are detected here instead of asking: the common cases (UTF-8 or UTF-16 with a
// BOM, UTF-8, windows-1252; comma, semicolon or tab) open with no dialog.
//
// The same options also undo what x2t changes when it writes the file back: it
// writes every TXT as UTF-8 with a BOM and CRLF, whatever it is asked for, and
// it rewrites line endings and the final line break of a CSV.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

// How much of the file the detection looks at.
pub const HEAD_LEN: usize = 64 * 1024;
// How much of the end of the file is read to count its trailing line breaks.
const TAIL_LEN: u64 = 4096;

// Indices into sdkjs's c_oAscEncodings, which is what x2t expects.
pub const ENCODING_WINDOWS_1252: u32 = 44;
pub const ENCODING_UTF8: u32 = 46;
pub const ENCODING_UTF16_LE: u32 = 48;
pub const ENCODING_UTF16_BE: u32 = 49;
pub const ENCODING_UTF32_LE: u32 = 50;
pub const ENCODING_UTF32_BE: u32 = 51;

// x2t's delimiter ids (1 tab, 2 semicolon, 3 colon, 4 comma, 5 space).
pub const DELIMITER_TAB: u32 = 1;
pub const DELIMITER_SEMICOLON: u32 = 2;
pub const DELIMITER_COMMA: u32 = 4;

const UTF8_BOM: &[u8] = &[0xEF, 0xBB, 0xBF];
const UTF16_LE_BOM: &[u8] = &[0xFF, 0xFE];
const UTF16_BE_BOM: &[u8] = &[0xFE, 0xFF];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextKind {
    Csv,
    Txt,
}

impl TextKind {
    pub fn for_path(path: &Path) -> Option<TextKind> {
        let ext = path.extension()?.to_str()?.to_lowercase();
        match ext.as_str() {
            "csv" => Some(TextKind::Csv),
            "txt" => Some(TextKind::Txt),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextOptions {
    pub encoding: u32,
    // Only CSV has one.
    pub delimiter: Option<u32>,
    // Whether the file started with the BOM of its encoding. x2t always
    // writes one with UTF-8, so saving back has to drop it when the original
    // had none; a UTF-16 TXT is written back with one only if it had one.
    pub bom: bool,
    // Line ending style of the original, from its first line break.
    pub crlf: bool,
    // How many line breaks the original ended with.
    pub trailing_breaks: u32,
}

impl TextOptions {
    // The same options seen from a file of another kind: a TXT has no delimiter.
    pub fn for_kind(self, kind: TextKind) -> TextOptions {
        match kind {
            TextKind::Csv => self,
            TextKind::Txt => TextOptions {
                delimiter: None,
                ..self
            },
        }
    }

    // The elements x2t reads them from, on both the reading and the writing side.
    pub fn xml_elements(&self) -> String {
        let mut xml = format!("<m_nCsvTxtEncoding>{}</m_nCsvTxtEncoding>\n", self.encoding);
        if let Some(delimiter) = self.delimiter {
            xml.push_str(&format!(
                "<m_nCsvDelimiter>{}</m_nCsvDelimiter>\n",
                delimiter
            ));
        }
        xml
    }
}

// Reads up to HEAD_LEN bytes and says whether that is the whole file.
pub fn read_head(path: &Path) -> std::io::Result<(Vec<u8>, bool)> {
    let file = std::fs::File::open(path)?;
    let mut head = Vec::with_capacity(HEAD_LEN + 1);
    file.take(HEAD_LEN as u64 + 1).read_to_end(&mut head)?;
    let complete = head.len() <= HEAD_LEN;
    head.truncate(HEAD_LEN);
    Ok((head, complete))
}

// The last bytes of the file, from an even offset so UTF-16 stays aligned.
fn read_tail(path: &Path, len: u64) -> std::io::Result<Vec<u8>> {
    let mut file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    let mut start = size.saturating_sub(len);
    start += start % 2;
    file.seek(SeekFrom::Start(start))?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail)?;
    Ok(tail)
}

// Whether the whole file is valid UTF-8, a block at a time so a large file is
// not held in memory. The extra bytes leave room for a character cut by a block.
fn is_utf8_file(path: &Path) -> std::io::Result<bool> {
    let mut file = std::fs::File::open(path)?;
    let mut block = vec![0u8; HEAD_LEN + 4];
    let mut held = 0;
    loop {
        let read = file.read(&mut block[held..])?;
        if read == 0 {
            return Ok(held == 0);
        }
        let filled = held + read;
        match std::str::from_utf8(&block[..filled]) {
            Ok(_) => held = 0,
            Err(e) if e.error_len().is_none() => {
                let valid = e.valid_up_to();
                block.copy_within(valid..filled, 0);
                held = filled - valid;
            }
            Err(_) => return Ok(false),
        }
    }
}

// Detection on the whole file: the head decides everything but two things that
// need the rest of a file longer than it. A file without a BOM that is not
// UTF-8 past the head is windows-1252, so saving it writes the same characters,
// and the trailing line breaks are at its end.
pub fn detect_file(path: &Path, kind: TextKind) -> std::io::Result<TextOptions> {
    let (head, complete) = read_head(path)?;
    let mut options = detect(&head, complete, kind);
    if !complete {
        let utf8_without_bom = options.encoding == ENCODING_UTF8 && !options.bom;
        if utf8_without_bom && !is_utf8_file(path)? {
            options.encoding = ENCODING_WINDOWS_1252;
        }
        let tail = read_tail(path, TAIL_LEN)?;
        options.trailing_breaks = count_trailing_breaks(&code_units(options.encoding, &tail));
    }
    Ok(options)
}

// `complete` is false when `head` stops before the end of the file, so a
// multibyte character cut at the end of the block is not taken for invalid
// UTF-8. trailing_breaks is only right when `complete` (see detect_file).
pub fn detect(head: &[u8], complete: bool, kind: TextKind) -> TextOptions {
    let (encoding, bom, body) = detect_encoding(head, complete, kind);
    let units = code_units(encoding, body);
    let delimiter = match kind {
        TextKind::Csv => Some(detect_delimiter(&units)),
        TextKind::Txt => None,
    };
    TextOptions {
        encoding,
        delimiter,
        bom,
        crlf: first_break_is_crlf(&units),
        trailing_breaks: count_trailing_breaks(&units),
    }
}

// Returns the encoding, whether the file starts with its BOM, and the bytes
// after that BOM.
fn detect_encoding(head: &[u8], complete: bool, kind: TextKind) -> (u32, bool, &[u8]) {
    if let Some(body) = head.strip_prefix(UTF8_BOM) {
        return (ENCODING_UTF8, true, body);
    }
    if let Some(body) = head.strip_prefix(UTF16_LE_BOM) {
        return (ENCODING_UTF16_LE, true, body);
    }
    if let Some(body) = head.strip_prefix(UTF16_BE_BOM) {
        return (ENCODING_UTF16_BE, true, body);
    }
    // Before UTF-8: UTF-16 text in ASCII is valid UTF-8 too.
    if kind == TextKind::Txt {
        if let Some(encoding) = utf16_without_bom(head, complete) {
            return (encoding, false, head);
        }
    }
    let utf8 = match std::str::from_utf8(head) {
        Ok(_) => true,
        // error_len() is None only for a sequence cut short by the end of the
        // input, which is fine when the input is only the start of the file.
        Err(e) => !complete && e.error_len().is_none(),
    };
    let encoding = if utf8 {
        ENCODING_UTF8
    } else {
        ENCODING_WINDOWS_1252
    };
    (encoding, false, head)
}

// UTF-16 without a BOM. Read as UTF-8 or windows-1252 it has a NUL in every
// ASCII character. Those NULs are high bytes, so they sit at one parity: odd
// offsets in LE, even in BE. The other parity only has the NUL low bytes of
// characters such as U+4E00 or U+0100.
// None when the NULs fit single-byte text as well: such a TXT is then refused
// for its NUL (refuse_nul) instead of opened as text it may not hold.
fn utf16_without_bom(head: &[u8], complete: bool) -> Option<u32> {
    if complete && head.len() % 2 != 0 {
        return None;
    }
    let nuls_at_even = head.iter().step_by(2).filter(|&&byte| byte == 0).count();
    let nuls_at_odd = head.iter().skip(1).step_by(2).filter(|&&byte| byte == 0).count();
    let (encoding, high_nuls) = if nuls_at_odd > 2 * nuls_at_even {
        (ENCODING_UTF16_LE, nuls_at_odd)
    } else if nuls_at_even > 2 * nuls_at_odd {
        (ENCODING_UTF16_BE, nuls_at_even)
    } else {
        return None;
    };
    let units = code_units(encoding, head);
    // ASCII text with a stray NUL is valid UTF-16 too, so one NUL is not
    // enough. Latin text has a NUL high byte in nearly every character, and
    // Cyrillic or Greek still in each space, digit and punctuation mark.
    if high_nuls * 8 < units.len() {
        return None;
    }
    if has_whitespace_of_the_other_byte_order(&units) {
        return None;
    }
    // Single-byte text with a NUL after some characters fits UTF-16 as well.
    // The ASCII words of UTF-16 text put those NULs in consecutive characters;
    // NUL-terminated strings and records do not.
    if reads_as_bytes_with_nuls(head) && !high_nuls_come_in_runs(&units) {
        return None;
    }
    is_utf16_text(&units, complete).then_some(encoding)
}

// A line break or a space of the other byte order: U+0A00 is not assigned,
// and U+0D00 and U+2000 are rare. The NULs of text made of characters such as
// U+4E00 sit at the parity of the other order.
fn has_whitespace_of_the_other_byte_order(units: &[u16]) -> bool {
    units.iter().any(|unit| matches!(unit, 0x0A00 | 0x0D00 | 0x2000))
}

// Whether most characters with a NUL high byte have another one next to them.
fn high_nuls_come_in_runs(units: &[u16]) -> bool {
    let has_high_nul = |i: usize| units.get(i).is_some_and(|&unit| unit < 0x100);
    let with_high_nul = (0..units.len()).filter(|&i| has_high_nul(i));
    let in_a_run = |&i: &usize| (i > 0 && has_high_nul(i - 1)) || has_high_nul(i + 1);
    let (in_runs, alone): (Vec<usize>, Vec<usize>) = with_high_nul.partition(in_a_run);
    in_runs.len() > alone.len()
}

// No control byte but NUL, tab and line breaks, as in single-byte text with
// NULs. UTF-16 in Cyrillic, Greek or Hebrew has a control byte (04, 03, 05)
// in every letter.
fn reads_as_bytes_with_nuls(head: &[u8]) -> bool {
    head.iter()
        .all(|&byte| byte >= 0x20 || matches!(byte, 0 | b'\t' | b'\n' | b'\r'))
}

// Valid UTF-16 with no control character but tab and line breaks: binary data
// read as UTF-16 gives U+0000 and other controls. When the head is not the
// whole file it may end in the first half of a surrogate pair.
fn is_utf16_text(units: &[u16], complete: bool) -> bool {
    let units = match units.split_last() {
        Some((&last, rest)) if !complete && (0xD800..=0xDBFF).contains(&last) => rest,
        _ => units,
    };
    char::decode_utf16(units.iter().copied()).all(|decoded| match decoded {
        Ok(c) => !c.is_control() || matches!(c, '\t' | '\n' | '\r'),
        Err(_) => false,
    })
}

// In UTF-8 and windows-1252 every byte below 0x80 is that ASCII character, so
// only UTF-16 needs decoding into code units to find separators and breaks.
fn code_units(encoding: u32, bytes: &[u8]) -> Vec<u16> {
    match encoding {
        ENCODING_UTF16_LE => bytes
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect(),
        ENCODING_UTF16_BE => bytes
            .chunks_exact(2)
            .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
            .collect(),
        _ => bytes.iter().map(|&byte| byte as u16).collect(),
    }
}

// The most frequent of comma, semicolon and tab in the first record, outside
// double quotes. A tie, or none of them (a single column), means comma.
fn detect_delimiter(units: &[u16]) -> u32 {
    let (mut comma, mut semicolon, mut tab) = (0u32, 0u32, 0u32);
    let mut in_quotes = false;
    for &unit in units {
        match unit {
            0x22 => in_quotes = !in_quotes,
            // A line break inside quotes is part of the field, not the record end.
            0x0A | 0x0D if !in_quotes => break,
            0x2C if !in_quotes => comma += 1,
            0x3B if !in_quotes => semicolon += 1,
            0x09 if !in_quotes => tab += 1,
            _ => {}
        }
    }

    if semicolon > comma && semicolon > tab {
        DELIMITER_SEMICOLON
    } else if tab > comma && tab > semicolon {
        DELIMITER_TAB
    } else {
        DELIMITER_COMMA
    }
}

fn first_break_is_crlf(units: &[u16]) -> bool {
    match units.iter().position(|&u| u == 0x0A || u == 0x0D) {
        Some(i) => units[i] == 0x0D && units.get(i + 1) == Some(&0x0A),
        None => false,
    }
}

// CRLF, LF and a lone CR each count as one break.
fn count_trailing_breaks(units: &[u16]) -> u32 {
    let mut count = 0;
    let mut end = units.len();
    while end > 0 {
        match units[end - 1] {
            0x0A => {
                end -= 1;
                if end > 0 && units[end - 1] == 0x0D {
                    end -= 1;
                }
            }
            0x0D => end -= 1,
            _ => break,
        }
        count += 1;
    }
    count
}

// x2t writes TXT as UTF-8 with a BOM and CRLF whatever it is asked for, adds
// or drops a line break at the end depending on its version, and the original
// may have been windows-1252 or UTF-16. So what it wrote is decoded and
// written again the way the original was. Returns the new bytes and how many
// characters windows-1252 could not represent (written as '?').
pub fn rebuild_txt(written: &[u8], options: TextOptions) -> (Vec<u8>, usize) {
    let text = decode_written(written);
    let body = text.trim_end_matches(['\r', '\n']).replace("\r\n", "\n");
    let newline = if options.crlf { "\r\n" } else { "\n" };
    let mut text = if options.crlf {
        body.replace('\n', "\r\n")
    } else {
        body
    };
    for _ in 0..options.trailing_breaks {
        text.push_str(newline);
    }
    encode(&text, options)
}

// Decodes by what x2t actually wrote, not by what it was asked for.
fn decode_written(written: &[u8]) -> String {
    if let Some(rest) = written.strip_prefix(UTF8_BOM) {
        String::from_utf8_lossy(rest).into_owned()
    } else if let Some(rest) = written.strip_prefix(UTF16_LE_BOM) {
        String::from_utf16_lossy(&code_units(ENCODING_UTF16_LE, rest))
    } else if let Some(rest) = written.strip_prefix(UTF16_BE_BOM) {
        String::from_utf16_lossy(&code_units(ENCODING_UTF16_BE, rest))
    } else {
        match std::str::from_utf8(written) {
            Ok(text) => text.to_string(),
            Err(_) => written.iter().map(|&b| windows_1252_char(b)).collect(),
        }
    }
}

fn encode(text: &str, options: TextOptions) -> (Vec<u8>, usize) {
    match options.encoding {
        ENCODING_WINDOWS_1252 => {
            let mut unmappable = 0;
            let bytes = text
                .chars()
                .map(|c| {
                    windows_1252_byte(c).unwrap_or_else(|| {
                        unmappable += 1;
                        b'?'
                    })
                })
                .collect();
            (bytes, unmappable)
        }
        ENCODING_UTF16_LE | ENCODING_UTF16_BE => {
            let le = options.encoding == ENCODING_UTF16_LE;
            let bom = if le { UTF16_LE_BOM } else { UTF16_BE_BOM };
            let mut bytes = if options.bom { bom.to_vec() } else { Vec::new() };
            for unit in text.encode_utf16() {
                bytes.extend_from_slice(&if le {
                    unit.to_le_bytes()
                } else {
                    unit.to_be_bytes()
                });
            }
            (bytes, 0)
        }
        _ => {
            let mut bytes = if options.bom {
                UTF8_BOM.to_vec()
            } else {
                Vec::new()
            };
            bytes.extend_from_slice(text.as_bytes());
            (bytes, 0)
        }
    }
}

// windows-1252 0x80-0x9F; the five holes keep the C1 control they decode to,
// so they survive a round trip. Everything else is Latin-1.
const WINDOWS_1252_HIGH: [u16; 32] = [
    0x20AC, 0x0081, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039,
    0x0152, 0x008D, 0x017D, 0x008F, 0x0090, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014,
    0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x009D, 0x017E, 0x0178,
];

fn windows_1252_char(byte: u8) -> char {
    match byte {
        0x80..=0x9F => char::from_u32(WINDOWS_1252_HIGH[(byte - 0x80) as usize] as u32).unwrap(),
        _ => byte as char,
    }
}

fn windows_1252_byte(c: char) -> Option<u8> {
    let code = c as u32;
    if code < 0x80 || (0xA0..=0xFF).contains(&code) {
        return Some(code as u8);
    }
    WINDOWS_1252_HIGH
        .iter()
        .position(|&u| u as u32 == code)
        .map(|i| 0x80 + i as u8)
}

// x2t writes a CSV in the encoding it is asked for, but with LF line endings,
// always a final line break, and a UTF-8 BOM. Only those are put back the way
// the original had them; no row is added or removed and nothing is re-encoded.
pub fn rebuild_csv(written: &[u8], options: TextOptions) -> Vec<u8> {
    let (bom, body, unit_encoding) = if written.starts_with(UTF8_BOM) {
        (UTF8_BOM, &written[3..], ENCODING_UTF8)
    } else if written.starts_with(UTF16_LE_BOM) {
        (UTF16_LE_BOM, &written[2..], ENCODING_UTF16_LE)
    } else if written.starts_with(UTF16_BE_BOM) {
        (UTF16_BE_BOM, &written[2..], ENCODING_UTF16_BE)
    } else {
        (&[][..], written, ENCODING_UTF8)
    };

    let mut units: Vec<u16> = Vec::with_capacity(body.len() + 16);
    let source = code_units(unit_encoding, body);
    // Only record separators change. A break inside quotes is cell content
    // (Excel writes those as LF even in a CRLF file) and stays as written.
    let mut in_quotes = false;
    for (i, &unit) in source.iter().enumerate() {
        if unit == 0x22 {
            in_quotes = !in_quotes;
        }
        if !in_quotes {
            if unit == 0x0D && source.get(i + 1) == Some(&0x0A) {
                continue;
            }
            if unit == 0x0A && options.crlf {
                units.push(0x0D);
            }
        }
        units.push(unit);
    }
    // After an unterminated quote the end is cell content, so it stays as is.
    let ends_with_break = units.last() == Some(&0x0A);
    if !in_quotes && options.trailing_breaks == 0 && ends_with_break {
        units.pop();
        if options.crlf {
            units.pop();
        }
    } else if !in_quotes && options.trailing_breaks > 0 && !ends_with_break && !units.is_empty() {
        if options.crlf {
            units.push(0x0D);
        }
        units.push(0x0A);
    }

    let drop_bom = bom == UTF8_BOM && options.encoding == ENCODING_UTF8 && !options.bom;
    let mut out = if drop_bom { Vec::new() } else { bom.to_vec() };
    for unit in units {
        match unit_encoding {
            ENCODING_UTF16_LE => out.extend_from_slice(&unit.to_le_bytes()),
            ENCODING_UTF16_BE => out.extend_from_slice(&unit.to_be_bytes()),
            _ => out.push(unit as u8),
        }
    }
    out
}

// Puts a CSV or TXT that x2t just wrote back into the shape of the original.
// Returns how many characters windows-1252 could not represent.
pub fn finish_saved_text(
    path: &Path,
    kind: TextKind,
    options: TextOptions,
) -> std::io::Result<usize> {
    let mut unmappable = 0;
    rewrite_atomically(path, |written| {
        let rebuilt = match kind {
            TextKind::Txt => {
                let (bytes, count) = rebuild_txt(written, options);
                unmappable = count;
                bytes
            }
            TextKind::Csv => rebuild_csv(written, options),
        };
        (rebuilt != written).then_some(rebuilt)
    })?;
    Ok(unmappable)
}

// Rewrites `path` with what `rebuild` returns, if anything. Through a temp file
// and a rename, so a crash mid-rewrite cannot leave the user's file truncated.
// The rename goes over the resolved target, so a symlink stays a symlink.
fn rewrite_atomically(
    path: &Path,
    rebuild: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
) -> std::io::Result<()> {
    let path = &std::fs::canonicalize(path)?;
    let written = std::fs::read(path)?;
    let Some(rebuilt) = rebuild(&written) else {
        return Ok(());
    };
    let tmp = temp_path_for(path);
    let result = write_synced(&tmp, &rebuilt, path).and_then(|_| std::fs::rename(&tmp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

// Next to `path`, so the rename stays on the same filesystem.
fn temp_path_for(path: &Path) -> std::path::PathBuf {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!(".{}.{}.eo-tmp", name, std::process::id()))
}

fn write_synced(tmp: &Path, bytes: &[u8], original: &Path) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = std::fs::File::create(tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    // The rename replaces the file, so it takes the original's permissions.
    std::fs::set_permissions(tmp, std::fs::metadata(original)?.permissions())
}

// x2t's UTF-8 CSV reader adds an empty row after a final line break (it pads
// the decoded text and takes the padding for one more row), so it gets a copy
// without that break. Returns how many bytes to cut from the end, 0 for none.
pub fn final_break_to_cut(kind: TextKind, options: TextOptions, tail: &[u8]) -> u64 {
    if kind != TextKind::Csv || options.encoding != ENCODING_UTF8 {
        return 0;
    }
    if tail.ends_with(b"\r\n") {
        2
    } else if tail.ends_with(b"\n") || tail.ends_with(b"\r") {
        1
    } else {
        0
    }
}

// The text of a UTF-16 file, refusing what is not valid UTF-16: replacing it
// would open, and then save, something other than what the file holds.
fn decode_utf16_strict(bytes: &[u8], encoding: u32) -> std::io::Result<String> {
    let invalid = |detail: String| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("not valid UTF-16 text: {}", detail),
        )
    };
    if bytes.len() % 2 != 0 {
        return Err(invalid(format!("odd length of {} bytes", bytes.len())));
    }
    let mut text = String::with_capacity(bytes.len());
    let mut unit = 0;
    for decoded in char::decode_utf16(code_units(encoding, bytes)) {
        match decoded {
            Ok(c) => {
                text.push(c);
                unit += c.len_utf16();
            }
            Err(e) => {
                return Err(invalid(format!(
                    "unpaired surrogate {:04X} at code unit {}",
                    e.unpaired_surrogate(),
                    unit
                )))
            }
        }
    }
    Ok(text)
}

// The text of a TXT or CSV in its detected encoding, without its BOM. What
// cannot be decoded is refused, so as not to save something else over the file.
fn decode_text(bytes: &[u8], encoding: u32) -> std::io::Result<String> {
    match encoding {
        ENCODING_UTF16_LE | ENCODING_UTF16_BE => {
            let bom = if encoding == ENCODING_UTF16_LE { UTF16_LE_BOM } else { UTF16_BE_BOM };
            decode_utf16_strict(bytes.strip_prefix(bom).unwrap_or(bytes), encoding)
        }
        ENCODING_WINDOWS_1252 => Ok(bytes.iter().map(|&b| windows_1252_char(b)).collect()),
        _ => decode_utf8_strict(bytes.strip_prefix(UTF8_BOM).unwrap_or(bytes)),
    }
}

fn decode_utf8_strict(bytes: &[u8]) -> std::io::Result<String> {
    std::str::from_utf8(bytes).map(str::to_string).map_err(|e| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("not valid UTF-8 text: invalid sequence at byte {}", e.valid_up_to()),
        )
    })
}

// x2t 10.0.0.169 on Linux reads no text at all from a UTF-32 TXT that holds a
// character outside the BMP (an emoji, CJK extension B), and reads each of its
// UTF-16 surrogates as U+FFFD when they come as two 32-bit units. Saving what it
// read would replace the file, so such a TXT is not opened where x2t has no
// other way to read it (see read_copy_formats).
#[derive(Debug)]
pub struct TxtOutsideTheBmp;

impl std::fmt::Display for TxtOutsideTheBmp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a TXT with a character outside the BMP")
    }
}

impl std::error::Error for TxtOutsideTheBmp {}

pub fn is_txt_outside_the_bmp(error: &std::io::Error) -> bool {
    error.get_ref().is_some_and(|inner| inner.is::<TxtOutsideTheBmp>())
}

fn has_characters_outside_the_bmp(text: &str) -> bool {
    text.chars().any(|c| c > '\u{FFFF}')
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Platform {
    Windows,
    Macos,
    Linux,
}

impl Platform {
    fn current() -> Platform {
        if cfg!(target_os = "windows") {
            Platform::Windows
        } else if cfg!(target_os = "macos") {
            Platform::Macos
        } else {
            Platform::Linux
        }
    }
}

// No copy of the text is read by x2t as text: it would open as another format,
// with other content or none, and saving would replace the file with that.
#[derive(Debug)]
pub struct ReadAsAnotherFormat {
    pub format: &'static str,
}

impl std::fmt::Display for ReadAsAnotherFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "a text x2t would read as {}", self.format)
    }
}

impl std::error::Error for ReadAsAnotherFormat {}

// What x2t reads the text of the copy from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CopyFormat {
    Utf32Le,
    Utf32Be,
    Utf16LeWithBom,
    Utf16LeWithoutBom,
    Utf16BeWithoutBom,
}

impl CopyFormat {
    // The encoding x2t is told to read the copy with.
    fn encoding(self) -> u32 {
        match self {
            CopyFormat::Utf32Le => ENCODING_UTF32_LE,
            CopyFormat::Utf32Be => ENCODING_UTF32_BE,
            CopyFormat::Utf16LeWithBom | CopyFormat::Utf16LeWithoutBom => ENCODING_UTF16_LE,
            CopyFormat::Utf16BeWithoutBom => ENCODING_UTF16_BE,
        }
    }

    fn bom(self) -> &'static [u8] {
        match self {
            CopyFormat::Utf16LeWithBom => UTF16_LE_BOM,
            _ => &[],
        }
    }
}

// The formats a copy is tried in, the one x2t is known to read first: the next
// one is for a text whose copy in the one before starts like another format.
// UTF-32 without a BOM, but for text with a character outside the BMP, which
// x2t 10.0.0.169 does not read from it on every system:
// - A CSV reads whole from UTF-32 LE on Linux and macOS. On Windows it reads as
//   an empty sheet, and whole from UTF-16 LE with a BOM without its final line
//   break. On Linux it reads with other characters from UTF-32 BE. On Windows
//   a CSV whose copy with a BOM starts with "<" is read from UTF-16 LE without
//   one, which the CSV reader takes the same way and libxml2 does not decode.
// - A TXT reads whole from UTF-16 LE and BE without a BOM on Linux, and loses
//   all but its first character with one. The x2t of Windows and of macOS has
//   not been tried with them, so there the TXT is not opened: no format.
fn read_copy_formats(kind: TextKind, text: &str, platform: Platform) -> &'static [CopyFormat] {
    if !has_characters_outside_the_bmp(text) {
        return &[CopyFormat::Utf32Le, CopyFormat::Utf32Be];
    }
    match (kind, platform) {
        (TextKind::Csv, Platform::Windows) => &[CopyFormat::Utf16LeWithBom, CopyFormat::Utf16LeWithoutBom],
        (TextKind::Csv, _) => &[CopyFormat::Utf32Le, CopyFormat::Utf16LeWithBom],
        (TextKind::Txt, Platform::Linux) => &[CopyFormat::Utf16LeWithoutBom, CopyFormat::Utf16BeWithoutBom],
        (TextKind::Txt, _) => &[],
    }
}

fn without_final_break(text: &str) -> &str {
    if let Some(rest) = text.strip_suffix("\r\n") {
        return rest;
    }
    if let Some(rest) = text.strip_suffix('\n') {
        return rest;
    }
    text.strip_suffix('\r').unwrap_or(text)
}

fn write_utf16_text(copy: &Path, text: &str, format: CopyFormat) -> std::io::Result<()> {
    use std::io::Write;
    let mut out = std::io::BufWriter::new(std::fs::File::create(copy)?);
    out.write_all(format.bom())?;
    for unit in text.encode_utf16() {
        let bytes = match format {
            CopyFormat::Utf16BeWithoutBom => unit.to_be_bytes(),
            _ => unit.to_le_bytes(),
        };
        out.write_all(&bytes)?;
    }
    out.flush()
}

fn write_utf32_text(copy: &Path, text: &str, format: CopyFormat) -> std::io::Result<()> {
    use std::io::Write;
    let mut out = std::io::BufWriter::new(std::fs::File::create(copy)?);
    for c in text.chars() {
        let bytes = match format {
            CopyFormat::Utf32Be => (c as u32).to_be_bytes(),
            _ => (c as u32).to_le_bytes(),
        };
        out.write_all(&bytes)?;
    }
    out.flush()
}

// The text of the copy: a UTF-16 copy of a CSV goes without its final line
// break. `cut` is what final_break_to_cut has already cut from a UTF-8 original.
fn copy_text(text: &str, kind: TextKind, format: CopyFormat, cut: usize) -> &str {
    let utf16 = matches!(format, CopyFormat::Utf16LeWithBom | CopyFormat::Utf16LeWithoutBom);
    if kind != TextKind::Csv || !utf16 || cut != 0 {
        return text;
    }
    without_final_break(text)
}

fn write_text_copy(copy: &Path, text: &str, kind: TextKind, format: CopyFormat, cut: usize) -> std::io::Result<()> {
    let text = copy_text(text, kind, format, cut);
    match format {
        CopyFormat::Utf32Le | CopyFormat::Utf32Be => write_utf32_text(copy, text, format),
        _ => write_utf16_text(copy, text, format),
    }
}

// What x2t would read the copy as instead of text, from the bytes it reads to
// pick a format; None when it reads it as text.
fn copy_signature(copy: &Path, format: CopyFormat) -> std::io::Result<Option<&'static str>> {
    let content = crate::x2t_task::ContentSample::read(copy)?;
    Ok(crate::x2t_task::text_copy_signature(&content, format.bom()))
}

// Writes the copy in the first of `formats` x2t reads as text and returns that
// format. When it reads none as text, no copy is left behind.
fn write_copy_read_as_text(
    copy: &Path,
    text: &str,
    kind: TextKind,
    formats: &[CopyFormat],
    cut: usize,
) -> std::io::Result<CopyFormat> {
    let mut read_as = "another format";
    for &format in formats {
        remove_if_failed(copy, write_text_copy(copy, text, kind, format, cut))?;
        let Some(found) = remove_if_failed(copy, copy_signature(copy, format))? else {
            return Ok(format);
        };
        read_as = found;
    }
    let _ = std::fs::remove_file(copy);
    let refused = ReadAsAnotherFormat { format: read_as };
    Err(std::io::Error::new(std::io::ErrorKind::InvalidData, refused))
}

// A copy that could not be written in full must not stay behind.
fn remove_if_failed<T>(path: &Path, result: std::io::Result<T>) -> std::io::Result<T> {
    if result.is_err() {
        let _ = std::fs::remove_file(path);
    }
    result
}

fn read_copy_path(temp_dir: &Path, kind: TextKind) -> std::path::PathBuf {
    let name = match kind {
        TextKind::Txt => "eo-read-copy.txt",
        TextKind::Csv => "eo-read-copy.csv",
    };
    temp_dir.join(name)
}

// x2t drops the rest of a TXT line from its first NUL character when it
// reads the copy, and saving writes back only what is left, so a TXT with one
// is refused instead of opened. That covers a UTF-16 TXT the detection could
// not tell apart from others.
fn refuse_nul(bytes: &[u8], encoding: u32) -> std::io::Result<()> {
    let Some(unit) = code_units(encoding, bytes).iter().position(|&unit| unit == 0) else {
        return Ok(());
    };
    Err(std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        format!("NUL character at code unit {}", unit),
    ))
}

// A copy of the original for x2t to read, and the options to read it with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadCopy {
    pub path: std::path::PathBuf,
    pub options: TextOptions,
}

// x2t picks how to read a file from its bytes, before its extension. A copy in
// UTF-32 without a BOM matches few of the formats it looks for, and the copy is
// written in the first format of read_copy_formats that matches none, so a TXT
// or CSV is read as the text it is or not opened. Only reading uses the copy:
// saving keeps the encoding and delimiter of the original, from the options
// kept for the save.
// Takes the folder instead of the app state so the corpus can open files the
// same way. None for anything that is not a TXT or CSV.
pub fn prepare_read_copy(
    source: &Path,
    temp_dir: &Path,
    kind: Option<TextKind>,
    options: Option<TextOptions>,
) -> std::io::Result<Option<ReadCopy>> {
    prepare_read_copy_on(source, temp_dir, kind, options, Platform::current())
}

fn prepare_read_copy_on(
    source: &Path,
    temp_dir: &Path,
    kind: Option<TextKind>,
    options: Option<TextOptions>,
    platform: Platform,
) -> std::io::Result<Option<ReadCopy>> {
    let (Some(kind), Some(options)) = (kind, options) else {
        return Ok(None);
    };
    let bytes = std::fs::read(source)?;
    let cut = final_break_to_cut(kind, options, &bytes) as usize;
    let decoded = decode_text(&bytes[..bytes.len() - cut], options.encoding)?;
    if kind == TextKind::Txt {
        refuse_nul(&bytes, options.encoding)?;
    }
    // A leading U+FEFF would make the copy start like a UTF-16 BOM (FF FE).
    let text = decoded.trim_start_matches('\u{FEFF}');
    let formats = read_copy_formats(kind, text, platform);
    if formats.is_empty() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, TxtOutsideTheBmp));
    }
    let copy = read_copy_path(temp_dir, kind);

    // x2t refuses an empty TXT (exit 88) but opens a lone UTF-8 BOM as an empty
    // document, and a file with nothing but a BOM is such a document.
    if text.is_empty() && !bytes.is_empty() {
        remove_if_failed(&copy, std::fs::write(&copy, UTF8_BOM))?;
        let options = TextOptions { encoding: ENCODING_UTF8, ..options };
        return Ok(Some(ReadCopy { path: copy, options }));
    }

    let format = write_copy_read_as_text(&copy, text, kind, formats, cut)?;
    let options = TextOptions { encoding: format.encoding(), ..options };
    Ok(Some(ReadCopy { path: copy, options }))
}

const RTF_START: &[u8] = b"{\\rtf";

// Where the RTF begins in a file that starts with an optional UTF-8 BOM and
// blank space, then "{\rtf". None for anything else.
fn rtf_start(head: &[u8]) -> Option<usize> {
    let bom = if head.starts_with(UTF8_BOM) { UTF8_BOM.len() } else { 0 };
    let blanks = head[bom..]
        .iter()
        .take_while(|byte| byte.is_ascii_whitespace())
        .count();
    let start = bom + blanks;
    head[start..].starts_with(RTF_START).then_some(start)
}

// The two extensions the content check accepts RTF under.
fn may_hold_rtf(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("rtf") || ext.eq_ignore_ascii_case("doc"))
}

// How many of the first bytes the copy leaves out. x2t reads a file as RTF only
// when "{\rtf" are its first bytes. After a UTF-8 BOM or blank space it takes
// the file for something else: an .rtf opens as RTF code and saving it loses
// the content.
fn skipped_before_rtf(source: &Path, head: &[u8]) -> usize {
    if !may_hold_rtf(source) {
        return 0;
    }
    rtf_start(head).unwrap_or(0)
}

// Same name as the original's, so the copy keeps its extension.
fn document_copy_path(temp_dir: &Path, source: &Path) -> std::path::PathBuf {
    match source.extension().and_then(|ext| ext.to_str()) {
        Some(ext) => temp_dir.join(format!("eo-read-copy.{}", ext.to_lowercase())),
        None => temp_dir.join("eo-read-copy"),
    }
}

fn write_copy(head: &[u8], rest: &mut std::fs::File, copy: &Path) -> std::io::Result<()> {
    use std::io::Write;
    let mut output = std::fs::File::create(copy)?;
    output.write_all(head)?;
    std::io::copy(rest, &mut output)?;
    Ok(())
}

// The copy in `temp_dir` that x2t reads any document but a TXT or CSV from,
// written from one read of `source`: it holds exactly the bytes the checks
// before x2t see. An .rtf or a .doc that holds RTF after a BOM or blank space
// is copied from its "{\rtf".
pub fn document_read_copy(source: &Path, temp_dir: &Path) -> std::io::Result<std::path::PathBuf> {
    let mut input = std::fs::File::open(source)?;
    let mut head = Vec::new();
    (&mut input).take(HEAD_LEN as u64).read_to_end(&mut head)?;
    let skipped = skipped_before_rtf(source, &head);
    let copy = document_copy_path(temp_dir, source);
    remove_if_failed(&copy, write_copy(&head[skipped..], &mut input, &copy))?;
    Ok(copy)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn csv(bytes: &[u8]) -> TextOptions {
        detect(bytes, true, TextKind::Csv)
    }

    fn utf16le_with_bom(text: &str) -> Vec<u8> {
        let mut bytes = vec![0xFF, 0xFE];
        for unit in text.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes
    }

    fn utf16be_with_bom(text: &str) -> Vec<u8> {
        let mut bytes = vec![0xFE, 0xFF];
        for unit in text.encode_utf16() {
            bytes.extend_from_slice(&unit.to_be_bytes());
        }
        bytes
    }

    fn options(encoding: u32, bom: bool, crlf: bool, trailing_breaks: u32) -> TextOptions {
        TextOptions {
            encoding,
            delimiter: Some(DELIMITER_SEMICOLON),
            bom,
            crlf,
            trailing_breaks,
        }
    }

    fn utf8(bom: bool) -> TextOptions {
        options(ENCODING_UTF8, bom, false, 1)
    }

    fn txt(written: &str, options: TextOptions) -> Vec<u8> {
        let mut bytes = UTF8_BOM.to_vec();
        bytes.extend_from_slice(written.as_bytes());
        rebuild_txt(&bytes, options).0
    }

    // ---- detection ----

    #[test]
    fn comma_separated() {
        assert_eq!(csv(b"a,b,c\n1,2,3\n").delimiter, Some(DELIMITER_COMMA));
    }

    #[test]
    fn semicolon_separated() {
        // The usual export of a spreadsheet in locales with a decimal comma.
        assert_eq!(
            csv(b"name;price;qty\nfoo;1,50;3\n").delimiter,
            Some(DELIMITER_SEMICOLON)
        );
    }

    #[test]
    fn tab_separated() {
        assert_eq!(csv(b"a\tb\tc\n1\t2\t3\n").delimiter, Some(DELIMITER_TAB));
    }

    #[test]
    fn separators_inside_quotes_do_not_count() {
        // Four commas inside quotes, two semicolons outside.
        assert_eq!(
            csv(b"\"Smith, John, Jr.\";\"a,b,c\";x\n").delimiter,
            Some(DELIMITER_SEMICOLON)
        );
    }

    #[test]
    fn a_quoted_line_break_does_not_end_the_first_record() {
        assert_eq!(
            csv(b"\"multi\nline\";b;c\n1,2,3,4,5,6\n").delimiter,
            Some(DELIMITER_SEMICOLON)
        );
    }

    #[test]
    fn only_the_first_record_is_counted() {
        assert_eq!(
            csv(b"a;b;c\r\n1,5;2,5;3,5\r\n").delimiter,
            Some(DELIMITER_SEMICOLON)
        );
    }

    #[test]
    fn a_tie_falls_back_to_comma() {
        assert_eq!(csv(b"a;b,c\n").delimiter, Some(DELIMITER_COMMA));
    }

    #[test]
    fn a_single_column_is_comma() {
        assert_eq!(csv(b"name\nfoo\nbar\n").delimiter, Some(DELIMITER_COMMA));
    }

    #[test]
    fn an_empty_file_is_utf8_and_comma() {
        assert_eq!(
            csv(b""),
            TextOptions {
                encoding: ENCODING_UTF8,
                delimiter: Some(DELIMITER_COMMA),
                bom: false,
                crlf: false,
                trailing_breaks: 0
            }
        );
    }

    #[test]
    fn utf8_without_bom() {
        assert_eq!(csv("año;café\n".as_bytes()).encoding, ENCODING_UTF8);
    }

    #[test]
    fn utf8_with_bom() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice("año;café\n".as_bytes());
        assert_eq!(
            csv(&bytes),
            TextOptions {
                encoding: ENCODING_UTF8,
                delimiter: Some(DELIMITER_SEMICOLON),
                bom: true,
                crlf: false,
                trailing_breaks: 1
            }
        );
    }

    #[test]
    fn utf16le_with_bom_is_decoded_for_the_delimiter() {
        assert_eq!(
            csv(&utf16le_with_bom("año\tcafé\tx\r\n1\t2\t3\r\n\r\n")),
            TextOptions {
                encoding: ENCODING_UTF16_LE,
                delimiter: Some(DELIMITER_TAB),
                bom: true,
                crlf: true,
                trailing_breaks: 2
            }
        );
    }

    #[test]
    fn utf16be_with_bom_is_detected() {
        assert_eq!(
            csv(&utf16be_with_bom("a;b;c\n")),
            TextOptions {
                encoding: ENCODING_UTF16_BE,
                delimiter: Some(DELIMITER_SEMICOLON),
                bom: true,
                crlf: false,
                trailing_breaks: 1
            }
        );
    }

    #[test]
    fn windows_1252_with_accents() {
        // "año;café" in windows-1252: ñ = 0xF1, é = 0xE9.
        let bytes = b"a\xF1o;caf\xE9\n";
        assert_eq!(
            csv(bytes),
            TextOptions {
                encoding: ENCODING_WINDOWS_1252,
                delimiter: Some(DELIMITER_SEMICOLON),
                bom: false,
                crlf: false,
                trailing_breaks: 1
            }
        );
    }

    #[test]
    fn a_multibyte_character_cut_by_the_block_end_is_still_utf8() {
        // "é" is C3 A9; the block ends right after C3.
        let bytes = b"a,b\ncaf\xC3";
        assert_eq!(detect(bytes, false, TextKind::Csv).encoding, ENCODING_UTF8);
    }

    #[test]
    fn a_truncated_sequence_at_the_real_end_of_the_file_is_not_utf8() {
        // A windows-1252 file that ends in "é" (E9, a UTF-8 lead byte).
        let bytes = b"a,b\ncaf\xE9";
        assert_eq!(
            detect(bytes, true, TextKind::Csv).encoding,
            ENCODING_WINDOWS_1252
        );
    }

    #[test]
    fn txt_has_no_delimiter() {
        assert_eq!(
            detect(b"a;b;c\n", true, TextKind::Txt),
            TextOptions {
                encoding: ENCODING_UTF8,
                delimiter: None,
                bom: false,
                crlf: false,
                trailing_breaks: 1
            }
        );
    }

    #[test]
    fn line_ending_style_and_trailing_breaks() {
        let t = |bytes: &[u8]| {
            let o = detect(bytes, true, TextKind::Txt);
            (o.crlf, o.trailing_breaks)
        };
        assert_eq!(t(b"a\nb"), (false, 0));
        assert_eq!(t(b"a\r\nb\r\n"), (true, 1));
        assert_eq!(t(b"a\n\n"), (false, 2));
        assert_eq!(t(b"a\r\n\r\n\r\n"), (true, 3));
        assert_eq!(t(b"a"), (false, 0));
        assert_eq!(t(b"\n"), (false, 1));
    }

    #[test]
    fn kind_comes_from_the_extension_in_any_case() {
        assert_eq!(
            TextKind::for_path(Path::new("x/a.CSV")),
            Some(TextKind::Csv)
        );
        assert_eq!(TextKind::for_path(Path::new("a.txt")), Some(TextKind::Txt));
        assert_eq!(TextKind::for_path(Path::new("a.xlsx")), None);
        assert_eq!(TextKind::for_path(Path::new("csv")), None);
    }

    #[test]
    fn csv_options_seen_from_a_txt_drop_the_delimiter() {
        let options = options(ENCODING_WINDOWS_1252, false, true, 2);
        assert_eq!(options.for_kind(TextKind::Csv), options);
        assert_eq!(options.for_kind(TextKind::Txt).delimiter, None);
        assert_eq!(
            options.for_kind(TextKind::Txt),
            TextOptions {
                delimiter: None,
                ..options
            }
        );
    }

    #[test]
    fn xml_elements_carry_only_numbers() {
        let csv = utf8(false);
        assert_eq!(
            csv.xml_elements(),
            "<m_nCsvTxtEncoding>46</m_nCsvTxtEncoding>\n<m_nCsvDelimiter>2</m_nCsvDelimiter>\n"
        );
        let txt = options(ENCODING_WINDOWS_1252, false, false, 0).for_kind(TextKind::Txt);
        assert_eq!(
            txt.xml_elements(),
            "<m_nCsvTxtEncoding>44</m_nCsvTxtEncoding>\n"
        );
    }

    #[test]
    fn read_head_reports_whether_it_saw_the_whole_file() {
        let dir = std::env::temp_dir().join(format!("eo-text-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let small = dir.join("small.csv");
        let large = dir.join("large.csv");
        std::fs::write(&small, b"a;b\n").unwrap();
        std::fs::write(&large, vec![b'x'; HEAD_LEN + 10]).unwrap();

        let (head, complete) = read_head(&small).unwrap();
        assert_eq!((head.as_slice(), complete), (&b"a;b\n"[..], true));
        let (head, complete) = read_head(&large).unwrap();
        assert_eq!((head.len(), complete), (HEAD_LEN, false));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn detect_file_counts_trailing_breaks_past_the_head() {
        let dir = std::env::temp_dir().join(format!("eo-text-tail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("big.txt");
        let mut bytes = b"line\r\n".repeat(HEAD_LEN / 6 + 100);
        bytes.extend_from_slice(b"last\r\n\r\n");
        std::fs::write(&path, &bytes).unwrap();

        let options = detect_file(&path, TextKind::Txt).unwrap();
        assert_eq!((options.crlf, options.trailing_breaks), (true, 2));

        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- TXT after x2t ----

    #[test]
    fn txt_gets_its_line_endings_and_final_breaks_back() {
        // Linux x2t adds a break at the end, Windows x2t drops one; both write CRLF.
        let lf = |n| options(ENCODING_UTF8, false, false, n);
        assert_eq!(txt("a\r\nb\r\n\r\n", lf(1)), b"a\nb\n");
        assert_eq!(txt("a\r\nb", lf(1)), b"a\nb\n");
        assert_eq!(txt("a\r\nb\r\n", lf(0)), b"a\nb");
        assert_eq!(txt("a\r\n\r\n", lf(2)), b"a\n\n");
        let crlf = |n| options(ENCODING_UTF8, false, true, n);
        assert_eq!(txt("a\r\nb\r\n\r\n", crlf(1)), b"a\r\nb\r\n");
        assert_eq!(txt("a\r\nb", crlf(0)), b"a\r\nb");
    }

    #[test]
    fn txt_keeps_or_drops_the_utf8_bom_like_the_original() {
        assert_eq!(
            txt("a\r\n", options(ENCODING_UTF8, true, false, 1)),
            b"\xEF\xBB\xBFa\n"
        );
        assert_eq!(
            txt("a\r\n", options(ENCODING_UTF8, false, false, 1)),
            b"a\n"
        );
    }

    #[test]
    fn txt_goes_back_to_windows_1252() {
        let (bytes, unmappable) = rebuild_txt(
            "\u{FEFF}año café € ‰\r\n".as_bytes(),
            options(ENCODING_WINDOWS_1252, false, false, 1),
        );
        assert_eq!(bytes, b"a\xF1o caf\xE9 \x80 \x89\n");
        assert_eq!(unmappable, 0);
    }

    #[test]
    fn characters_windows_1252_lacks_become_question_marks() {
        let (bytes, unmappable) = rebuild_txt(
            "\u{FEFF}a ж 😀\r\n".as_bytes(),
            options(ENCODING_WINDOWS_1252, false, false, 1),
        );
        assert_eq!(bytes, b"a ? ?\n");
        assert_eq!(unmappable, 2);
    }

    #[test]
    fn windows_1252_round_trips_every_byte() {
        let all: Vec<u8> = (0u8..=255).collect();
        let text: String = all.iter().map(|&b| windows_1252_char(b)).collect();
        let back: Vec<u8> = text
            .chars()
            .map(|c| windows_1252_byte(c).unwrap())
            .collect();
        assert_eq!(back, all);
    }

    #[test]
    fn txt_goes_back_to_utf16() {
        let le = rebuild_txt(
            "\u{FEFF}añ\r\n".as_bytes(),
            options(ENCODING_UTF16_LE, true, false, 1),
        )
        .0;
        assert_eq!(le, utf16le_with_bom("añ\n"));
        let be = rebuild_txt(
            "\u{FEFF}añ\r\n".as_bytes(),
            options(ENCODING_UTF16_BE, true, true, 1),
        )
        .0;
        assert_eq!(be, utf16be_with_bom("añ\r\n"));
    }

    #[test]
    fn txt_decodes_whatever_x2t_wrote() {
        let o = options(ENCODING_UTF8, false, false, 1);
        assert_eq!(
            rebuild_txt(&utf16le_with_bom("é\r\n"), o).0,
            "é\n".as_bytes()
        );
        assert_eq!(rebuild_txt(b"caf\xE9\r\n", o).0, "café\n".as_bytes());
        assert_eq!(rebuild_txt("café\r\n".as_bytes(), o).0, "café\n".as_bytes());
    }

    // ---- CSV after x2t ----

    #[test]
    fn csv_gets_crlf_back() {
        let o = options(ENCODING_UTF8, false, true, 1);
        assert_eq!(rebuild_csv(b"\xEF\xBB\xBFa;b\nc;d\n", o), b"a;b\r\nc;d\r\n");
    }

    #[test]
    fn a_line_break_inside_a_quoted_cell_is_left_as_written() {
        let crlf = options(ENCODING_UTF8, false, true, 1);
        assert_eq!(
            rebuild_csv(b"\"line 1\nline 2\";x\nc;d\n", crlf),
            b"\"line 1\nline 2\";x\r\nc;d\r\n"
        );
        let lf = options(ENCODING_UTF8, false, false, 1);
        assert_eq!(
            rebuild_csv(b"\"line 1\r\nline 2\";x\r\nc;d\r\n", lf),
            b"\"line 1\r\nline 2\";x\nc;d\n"
        );
    }

    #[test]
    fn escaped_quotes_do_not_break_the_quote_tracking() {
        let crlf = options(ENCODING_UTF8, false, true, 1);
        assert_eq!(
            rebuild_csv(b"\"a \"\"q\"\"\nb\";x\nc;d\n", crlf),
            b"\"a \"\"q\"\"\nb\";x\r\nc;d\r\n"
        );
        // The final break is a record separator only outside quotes.
        let none = options(ENCODING_UTF8, false, false, 0);
        assert_eq!(rebuild_csv(b"a;\"b\n", none), b"a;\"b\n");
    }

    #[test]
    fn csv_final_break_follows_the_original() {
        let none = options(ENCODING_UTF8, false, false, 0);
        assert_eq!(rebuild_csv(b"a;b\nc;d\n", none), b"a;b\nc;d");
        let crlf_none = options(ENCODING_UTF8, false, true, 0);
        assert_eq!(rebuild_csv(b"a;b\nc;d\n", crlf_none), b"a;b\r\nc;d");
        let one = options(ENCODING_UTF8, false, false, 1);
        assert_eq!(rebuild_csv(b"a;b\nc;d", one), b"a;b\nc;d\n");
        // Two breaks in the original still mean one: rows are never added.
        let two = options(ENCODING_UTF8, false, false, 2);
        assert_eq!(rebuild_csv(b"a;b\n", two), b"a;b\n");
    }

    #[test]
    fn csv_rows_and_blank_lines_are_kept() {
        let o = options(ENCODING_UTF8, false, false, 1);
        assert_eq!(rebuild_csv(b"a;b\n;\n\nc;d\n", o), b"a;b\n;\n\nc;d\n");
    }

    #[test]
    fn csv_is_never_re_encoded() {
        let o = options(ENCODING_WINDOWS_1252, false, true, 1);
        assert_eq!(rebuild_csv(b"caf\xE9;1\n", o), b"caf\xE9;1\r\n");
        let le = options(ENCODING_UTF16_LE, false, true, 1);
        assert_eq!(
            rebuild_csv(&utf16le_with_bom("é;1\n"), le),
            utf16le_with_bom("é;1\r\n")
        );
    }

    #[test]
    fn the_bom_x2t_adds_goes_when_the_original_had_none() {
        assert_eq!(rebuild_csv(b"\xEF\xBB\xBFa;b\n", utf8(false)), b"a;b\n");
    }

    #[test]
    fn the_bom_stays_when_the_original_had_one() {
        assert_eq!(
            rebuild_csv(b"\xEF\xBB\xBFa;b\n", utf8(true)),
            b"\xEF\xBB\xBFa;b\n"
        );
    }

    #[test]
    fn nothing_changes_when_x2t_wrote_the_original_shape() {
        assert_eq!(rebuild_csv(b"a;b\n", utf8(false)), b"a;b\n");
        assert_eq!(rebuild_csv(b"", utf8(false)), b"");
    }

    // ---- the rewrite ----

    #[test]
    fn finish_saved_text_rewrites_the_file_in_place() {
        let dir = std::env::temp_dir().join(format!("eo-text-bom-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let with_bom = dir.join("with.csv");
        let empty = dir.join("empty.csv");
        let text = dir.join("text.txt");
        std::fs::write(&with_bom, b"\xEF\xBB\xBFa;b\n").unwrap();
        std::fs::write(&empty, b"").unwrap();
        std::fs::write(&text, "\u{FEFF}é ж\r\n\r\n".as_bytes()).unwrap();

        finish_saved_text(&with_bom, TextKind::Csv, utf8(false)).unwrap();
        finish_saved_text(&empty, TextKind::Csv, utf8(false)).unwrap();
        let o = options(ENCODING_WINDOWS_1252, false, false, 1);
        assert_eq!(finish_saved_text(&text, TextKind::Txt, o).unwrap(), 1);
        assert_eq!(std::fs::read(&with_bom).unwrap(), b"a;b\n");
        assert_eq!(std::fs::read(&empty).unwrap(), b"");
        assert_eq!(std::fs::read(&text).unwrap(), b"\xE9 ?\n");

        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        left.sort();
        assert_eq!(
            left,
            ["empty.csv", "text.txt", "with.csv"],
            "no temp file left behind"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_file_is_rewritten_through_the_link() {
        let dir = std::env::temp_dir().join(format!("eo-text-bom-link-{}", std::process::id()));
        let target_dir = dir.join("real");
        std::fs::create_dir_all(&target_dir).unwrap();
        let target = target_dir.join("data.csv");
        let link = dir.join("link.csv");
        std::fs::write(&target, b"\xEF\xBB\xBFa;b\n").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();

        finish_saved_text(&link, TextKind::Csv, utf8(false)).unwrap();

        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(std::fs::read(&target).unwrap(), b"a;b\n");
        let left: Vec<String> = std::fs::read_dir(&target_dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(left, ["data.csv"], "no temp file left next to the target");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_rewrite_leaves_the_saved_file_intact() {
        // A directory squatting on the temp name makes File::create fail.
        let dir = std::env::temp_dir().join(format!("eo-text-bom-fail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let saved = dir.join("saved.csv");
        std::fs::write(&saved, b"\xEF\xBB\xBFa;b\n").unwrap();
        let squatter = temp_path_for(&std::fs::canonicalize(&saved).unwrap());
        std::fs::create_dir_all(&squatter).unwrap();

        assert!(finish_saved_text(&saved, TextKind::Csv, utf8(false)).is_err());
        assert_eq!(std::fs::read(&saved).unwrap(), b"\xEF\xBB\xBFa;b\n");

        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- the read copy for x2t's UTF-8 CSV reader ----

    #[test]
    fn a_utf8_csv_loses_its_final_break_for_x2t() {
        let o = utf8(false);
        assert_eq!(final_break_to_cut(TextKind::Csv, o, b"d\n"), 1);
        assert_eq!(final_break_to_cut(TextKind::Csv, o, b"d\r\n"), 2);
        assert_eq!(final_break_to_cut(TextKind::Csv, o, b"d\r"), 1);
    }

    #[test]
    fn no_copy_without_a_final_break_or_for_other_encodings_or_txt() {
        assert_eq!(final_break_to_cut(TextKind::Csv, utf8(false), b"cd"), 0);
        assert_eq!(final_break_to_cut(TextKind::Csv, utf8(false), b""), 0);
        let w1252 = options(ENCODING_WINDOWS_1252, false, false, 1);
        assert_eq!(final_break_to_cut(TextKind::Csv, w1252, b"d\n"), 0);
        let le = options(ENCODING_UTF16_LE, false, false, 1);
        assert_eq!(final_break_to_cut(TextKind::Csv, le, b"\n\x00"), 0);
        assert_eq!(final_break_to_cut(TextKind::Txt, utf8(false), b"d\n"), 0);
    }

    fn utf32le(text: &str) -> Vec<u8> {
        text.chars().flat_map(|c| (c as u32).to_le_bytes()).collect()
    }

    // A folder of its own per call: tests run in parallel and several pass the
    // same file name, so a folder named after it alone was emptied under them.
    fn read_copy_dirs(name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("eo-read-copy-{}-{}-{}", name, std::process::id(), n));
        let _ = std::fs::remove_dir_all(&dir);
        let temp = dir.join("temp");
        std::fs::create_dir_all(&temp).unwrap();
        (dir, temp)
    }

    fn try_prepared(source: &Path, temp: &Path) -> std::io::Result<Option<ReadCopy>> {
        try_prepared_on(source, temp, Platform::current())
    }

    fn try_prepared_on(source: &Path, temp: &Path, platform: Platform) -> std::io::Result<Option<ReadCopy>> {
        let kind = TextKind::for_path(source);
        let options = kind.map(|kind| detect_file(source, kind).unwrap());
        prepare_read_copy_on(source, temp, kind, options, platform)
    }

    fn prepared(source: &Path, temp: &Path) -> Option<ReadCopy> {
        try_prepared(source, temp).unwrap()
    }

    // The bytes of the copy x2t reads for a file named `name` holding `bytes`.
    fn copy_bytes(name: &str, bytes: &[u8]) -> Vec<u8> {
        copy_on(name, bytes, Platform::current()).1
    }

    // The encoding x2t is told to read the copy with, and the bytes of the copy,
    // as prepared on `platform`.
    fn copy_on(name: &str, bytes: &[u8], platform: Platform) -> (u32, Vec<u8>) {
        let (dir, temp) = read_copy_dirs(name);
        let source = dir.join(name);
        std::fs::write(&source, bytes).unwrap();
        let copy = try_prepared_on(&source, &temp, platform).unwrap().expect(name);
        assert_eq!(std::fs::read(&source).unwrap(), bytes, "the original is left alone");
        let content = std::fs::read(&copy.path).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        (copy.options.encoding, content)
    }

    #[test]
    fn every_txt_and_csv_is_read_from_a_copy_in_the_temp_dir() {
        let (dir, temp) = read_copy_dirs("always");
        let cases: [(&str, &[u8], &str); 4] = [
            ("nofinal.csv", b"a,b\nc,d", "eo-read-copy.csv"),
            ("latin.csv", b"a\xF1o;caf\xE9\n", "eo-read-copy.csv"),
            ("notes.txt", b"a\nb\n", "eo-read-copy.txt"),
            ("plain.txt", b"just text", "eo-read-copy.txt"),
        ];
        for (name, bytes, copy_name) in cases {
            let source = dir.join(name);
            std::fs::write(&source, bytes).unwrap();
            let copy = prepared(&source, &temp).expect(name);
            assert_eq!(copy.path, temp.join(copy_name), "{}", name);
            assert_eq!(copy.options.encoding, ENCODING_UTF32_LE, "{}", name);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn other_files_have_no_copy() {
        let (dir, temp) = read_copy_dirs("others");
        let source = dir.join("book.docx");
        std::fs::write(&source, b"PK").unwrap();
        assert_eq!(prepared(&source, &temp), None);
        assert_eq!(std::fs::read_dir(&temp).unwrap().count(), 0, "nothing written");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_copy_starts_like_no_document_format_whatever_the_text_is() {
        let html = "<!DOCTYPE html><html><body>code</body></html>\n";
        let content = copy_bytes("page.txt", html.as_bytes());
        assert_eq!(content, utf32le(html));
        assert_eq!(&content[..4], b"<\0\0\0");
        let csv = "<html><body>x</body></html>,b\n1,2";
        assert_eq!(copy_bytes("page.csv", csv.as_bytes()), utf32le(csv));
    }

    #[test]
    fn a_utf8_csv_loses_its_final_break_in_the_copy() {
        assert_eq!(copy_bytes("lf.csv", b"a,b\nc,d\n"), utf32le("a,b\nc,d"));
        assert_eq!(copy_bytes("crlf.csv", b"a;b\r\nc;d\r\n"), utf32le("a;b\r\nc;d"));
        assert_eq!(copy_bytes("bom.csv", b"\xEF\xBB\xBFa;b\n"), utf32le("a;b"));
    }

    #[test]
    fn a_csv_in_another_encoding_keeps_its_final_break() {
        assert_eq!(copy_bytes("latin.csv", b"caf\xE9;1\n"), utf32le("caf\u{E9};1\n"));
        assert_eq!(copy_bytes("wide.csv", &utf16le_with_bom("a\tb\r\n1\t2\r\n")), utf32le("a\tb\r\n1\t2\r\n"));
    }

    #[test]
    fn a_txt_keeps_its_line_endings_and_characters() {
        let text = "a\r\n\u{436} \u{4E2D} \u{FFFD}\rb\n\n";
        assert_eq!(copy_bytes("wide.txt", &utf16be_with_bom(text)), utf32le(text));
        assert_eq!(copy_bytes("utf8.txt", text.as_bytes()), utf32le(text));
    }

    #[test]
    fn a_txt_within_the_bmp_is_read_whole_from_utf32() {
        let text = "caf\u{E9} \u{4E2D}\u{FFFD}\n";
        let expected: [u8; 28] = [
            0x63, 0, 0, 0, 0x61, 0, 0, 0, 0x66, 0, 0, 0, 0xE9, 0, 0, 0, 0x20, 0, 0, 0,
            0x2D, 0x4E, 0, 0, 0xFD, 0xFF, 0, 0,
        ];
        let expected = [&expected[..], &[0x0A, 0, 0, 0]].concat();
        assert_eq!(copy_bytes("bmp.txt", text.as_bytes()), expected);
        assert_eq!(copy_bytes("bmp16.txt", &utf16le_with_bom(text)), expected);
    }

    // The error prepare_read_copy gives for a TXT on `platform`, and how many
    // files it left in the temp dir.
    // The format a refused text would be read as, None for any other error.
    fn format_read_instead_of_text(error: &std::io::Error) -> Option<&'static str> {
        let refused = error.get_ref()?.downcast_ref::<ReadAsAnotherFormat>()?;
        Some(refused.format)
    }

    fn refused_txt_on(name: &str, bytes: &[u8], platform: Platform) -> (std::io::Error, usize) {
        let (dir, temp) = read_copy_dirs(name);
        let source = dir.join(name);
        std::fs::write(&source, bytes).unwrap();
        let error = try_prepared_on(&source, &temp, platform).expect_err(name);
        let left = std::fs::read_dir(&temp).unwrap().count();
        let _ = std::fs::remove_dir_all(&dir);
        (error, left)
    }

    const OUTSIDE_THE_BMP: [&str; 5] = [
        "x\na \u{1F600} b\ny\n",
        "\u{1F600} first\nline\n",
        "x\r\na \u{1F600} b\r\n",
        "\u{20000}\n",
        "\u{20000} \u{1D11E} \u{1F600} \u{1F389} \u{10348}\r\nnext\r\n",
    ];

    fn in_every_encoding(text: &str) -> [(&'static str, Vec<u8>); 3] {
        [
            ("utf8.txt", text.as_bytes().to_vec()),
            ("le.txt", utf16le_with_bom(text)),
            ("be.txt", utf16be_with_bom(text)),
        ]
    }

    #[test]
    fn on_linux_a_txt_outside_the_bmp_is_read_from_utf16_le_without_a_bom() {
        for text in OUTSIDE_THE_BMP {
            let expected: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
            for (name, bytes) in in_every_encoding(text) {
                let copy = copy_on(name, &bytes, Platform::Linux);
                assert_eq!(copy, (ENCODING_UTF16_LE, expected.clone()), "{} {:?}", name, text);
            }
        }
    }

    #[test]
    fn on_linux_a_txt_with_an_emoji_past_the_detected_head_is_read_whole() {
        let line = "The quick brown fox jumps over the lazy dog.\n";
        let text = format!("{}end \u{1F600}\n", line.repeat(HEAD_LEN / line.len() + 1));
        let (encoding, copy) = copy_on("long.txt", text.as_bytes(), Platform::Linux);
        assert_eq!(encoding, ENCODING_UTF16_LE);
        assert_eq!(String::from_utf16(&code_units(ENCODING_UTF16_LE, &copy)).unwrap(), text);
    }

    #[test]
    fn the_utf16_copy_of_a_txt_passes_the_content_check_whatever_the_text_is() {
        let html = "<html><body>\u{1F600}</body></html>\n";
        let (_, copy) = copy_on("page.txt", html.as_bytes(), Platform::Linux);
        assert_eq!(&copy[..4], b"<\0h\0");
        let sample = crate::x2t_task::ContentSample { head: copy.clone(), tail: copy };
        assert!(crate::x2t_task::content_matches_extension(Path::new("eo-read-copy.txt"), &sample));
    }

    // x2t reads a copy that starts like a BOM with that BOM, not as it is told.
    // U+BBEF and a character whose low byte is BF start like one in UTF-16 LE.
    #[test]
    fn on_linux_a_txt_whose_utf16_le_copy_would_start_like_a_bom_is_read_from_utf16_be() {
        for text in ["\u{BBEF}\u{BF}a \u{1F600}\n", "\u{BBEF}\u{4EBF} \u{1F600}\n"] {
            let copy = copy_on("bom-like.txt", text.as_bytes(), Platform::Linux);
            assert_eq!(copy, (ENCODING_UTF16_BE, utf16be(text)), "{:?}", text);
        }
        let opens = "\u{BBEF}a \u{1F600}\n";
        assert_eq!(copy_on("not-bom-like.txt", opens.as_bytes(), Platform::Linux).0, ENCODING_UTF16_LE);
    }

    // U+FFFE is FE FF in UTF-16 LE and FF FE in UTF-16 BE.
    #[test]
    fn on_linux_a_txt_outside_the_bmp_that_starts_with_u_fffe_is_refused() {
        let text = "\u{FFFE}a \u{1F600}\n";
        let (error, left) = refused_txt_on("bom-like.txt", text.as_bytes(), Platform::Linux);
        assert_eq!(format_read_instead_of_text(&error), Some("UTF-16 LE"));
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert!(!is_txt_outside_the_bmp(&error));
        assert_eq!(left, 0, "no copy for x2t");
    }

    // The first characters whose UTF-32 LE bytes x2t reads as another format or
    // as the BOM of another encoding.
    const SIGNATURE_STARTS: [char; 7] =
        ['\u{409}', '\u{809}', '\u{209}', '\u{A5DB}', '\u{A5DC}', '\u{A5EC}', '\u{FFFE}'];

    fn utf32be(text: &str) -> Vec<u8> {
        text.chars().flat_map(|c| (c as u32).to_be_bytes()).collect()
    }

    #[test]
    fn a_text_whose_utf32_le_copy_starts_like_another_format_is_read_from_utf32_be() {
        for first in SIGNATURE_STARTS {
            let text = format!("{first}\u{443}\u{434}\u{438},1\nb,2");
            for platform in [Platform::Windows, Platform::Macos, Platform::Linux] {
                for name in ["first.txt", "first.csv"] {
                    let copy = copy_on(name, text.as_bytes(), platform);
                    assert_eq!(copy, (ENCODING_UTF32_BE, utf32be(&text)), "{:?} {}", first, name);
                    let copy = copy_on(name, &utf16le_with_bom(&text), platform);
                    assert_eq!(copy, (ENCODING_UTF32_BE, utf32be(&text)), "{:?} {}", first, name);
                }
            }
        }
    }

    #[test]
    fn the_same_characters_past_the_start_keep_the_utf32_le_copy() {
        for second in SIGNATURE_STARTS {
            let text = format!("a{second},1\nb,2");
            for name in ["second.txt", "second.csv"] {
                let copy = copy_on(name, text.as_bytes(), Platform::Linux);
                assert_eq!(copy, (ENCODING_UTF32_LE, utf32le(&text)), "{:?} {}", second, name);
            }
        }
    }

    #[test]
    fn a_csv_outside_the_bmp_that_starts_like_a_sheet_is_read_from_utf16_with_a_bom() {
        let text = "\u{409}\u{443},\u{1F600}\n\u{20000},2\n";
        let expected = utf16le_with_bom("\u{409}\u{443},\u{1F600}\n\u{20000},2");
        for platform in [Platform::Windows, Platform::Macos, Platform::Linux] {
            let copy = copy_on("lje-emoji.csv", text.as_bytes(), platform);
            assert_eq!(copy, (ENCODING_UTF16_LE, expected.clone()), "{:?}", platform);
            let copy = copy_on("lje-emoji-wide.csv", &utf16le_with_bom(text), platform);
            assert_eq!(copy, (ENCODING_UTF16_LE, expected.clone()), "{:?}", platform);
        }
    }

    // U+40009 in UTF-32 LE is 09 00 04 00, the BOF of an Excel 4 sheet.
    #[test]
    fn a_csv_that_starts_with_u_40009_is_read_from_utf16_with_a_bom() {
        let text = "\u{40009}a,1\nb,2";
        let copy = copy_on("plane4.csv", text.as_bytes(), Platform::Linux);
        assert_eq!(copy, (ENCODING_UTF16_LE, utf16le_with_bom(text)));
    }

    // In UTF-16 LE these start like an Excel sheet, a Word document and RTF.
    #[test]
    fn on_linux_a_txt_outside_the_bmp_whose_utf16_le_copy_starts_like_a_format_is_read_from_utf16_be() {
        let texts = [
            "\u{409}\u{443}\u{434}\u{438} \u{1F600}\n",
            "\u{A5DB}a \u{1F600}\n",
            "\u{5C7B}\u{7472}\u{3166}\u{1F600} text\n",
        ];
        for text in texts {
            for (name, bytes) in in_every_encoding(text) {
                let copy = copy_on(name, &bytes, Platform::Linux);
                assert_eq!(copy, (ENCODING_UTF16_BE, utf16be(text)), "{} {:?}", name, text);
            }
        }
    }

    // libxml2 reads both UTF-16 copies of such a text, and x2t opens it as HTML.
    #[test]
    fn on_linux_a_txt_outside_the_bmp_that_is_xml_with_an_html_or_svg_root_is_refused() {
        let cases = [
            ("<?xml version='1.0'?><html><body>\u{1F600}</body></html>\n", "HTML"),
            ("<?xml version='1.0'?>\n<svg><title>\u{1F600}</title></svg>\n", "SVG"),
        ];
        for (text, format) in cases {
            let (error, left) = refused_txt_on("page.txt", text.as_bytes(), Platform::Linux);
            assert_eq!(format_read_instead_of_text(&error), Some(format), "{:?}", text);
            assert_eq!(left, 0, "no copy for x2t: {:?}", text);
        }
        let other_root = "<?xml version='1.0'?><a>\u{1F600}</a>\n";
        assert_eq!(copy_on("data.txt", other_root.as_bytes(), Platform::Linux).0, ENCODING_UTF16_LE);
    }

    const WORD_2003_NAMESPACE: &str = "xmlns:w=\"http://schemas.microsoft.com/office/word/2003/wordml\"";

    #[test]
    fn a_csv_no_copy_is_read_as_text_from_is_refused_and_leaves_no_copy() {
        let (dir, temp) = read_copy_dirs("no-copy");
        let source = dir.join("lje-word.csv");
        let text = format!("\u{409}\u{443},\u{1F600}\n{WORD_2003_NAMESPACE},2\n");
        std::fs::write(&source, &text).unwrap();
        // The error names what the last copy tried reads as: on Windows the one
        // without a BOM, whose 09 04 starts like an Excel sheet.
        let cases = [
            (Platform::Windows, "Excel 97-2003 without a container"),
            (Platform::Macos, "an Office document in a single XML"),
            (Platform::Linux, "an Office document in a single XML"),
        ];
        for (platform, expected) in cases {
            let error = try_prepared_on(&source, &temp, platform).expect_err("refused");
            let format = format_read_instead_of_text(&error);
            assert_eq!(format, Some(expected), "{:?}", platform);
            assert_eq!(std::fs::read_dir(&temp).unwrap().count(), 0, "no copy for x2t");
        }
        assert_eq!(std::fs::read(&source).unwrap(), text.as_bytes(), "the original is left alone");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_same_text_inside_the_bmp_is_read_from_utf32_be() {
        let text = format!("\u{409}\u{443},1\n{WORD_2003_NAMESPACE},2");
        for name in ["lje-word.txt", "lje-word.csv"] {
            let copy = copy_on(name, text.as_bytes(), Platform::Linux);
            assert_eq!(copy, (ENCODING_UTF32_BE, utf32be(&text)), "{}", name);
        }
    }

    #[test]
    fn other_errors_name_no_format() {
        let outside = std::io::Error::new(std::io::ErrorKind::InvalidData, TxtOutsideTheBmp);
        assert_eq!(format_read_instead_of_text(&outside), None);
        let plain = std::io::Error::new(std::io::ErrorKind::NotFound, "missing");
        assert_eq!(format_read_instead_of_text(&plain), None);
    }

    // The x2t of Windows and of macOS has not been tried with the UTF-16 copy.
    #[test]
    fn on_windows_and_macos_a_txt_outside_the_bmp_is_not_opened() {
        for platform in [Platform::Windows, Platform::Macos] {
            for text in OUTSIDE_THE_BMP {
                for (name, bytes) in in_every_encoding(text) {
                    let (error, left) = refused_txt_on(name, &bytes, platform);
                    assert!(is_txt_outside_the_bmp(&error), "{:?} {} {:?}: {}", platform, name, text, error);
                    assert_eq!(left, 0, "no copy for x2t: {:?} {} {:?}", platform, name, text);
                }
            }
        }
    }

    #[test]
    fn on_windows_and_macos_a_txt_with_an_emoji_past_the_detected_head_is_not_opened() {
        let line = "The quick brown fox jumps over the lazy dog.\n";
        let text = format!("{}end \u{1F600}\n", line.repeat(HEAD_LEN / line.len() + 1));
        for platform in [Platform::Windows, Platform::Macos] {
            let (error, left) = refused_txt_on("long.txt", text.as_bytes(), platform);
            assert!(is_txt_outside_the_bmp(&error), "{:?}: {}", platform, error);
            assert_eq!(left, 0);
        }
    }

    #[test]
    fn a_txt_within_the_bmp_is_read_from_utf32_on_every_system() {
        let text = "caf\u{E9} \u{4E2D}\u{FFFD}\n";
        for platform in [Platform::Windows, Platform::Macos, Platform::Linux] {
            assert_eq!(copy_on("bmp.txt", text.as_bytes(), platform), (ENCODING_UTF32_LE, utf32le(text)));
        }
    }

    #[test]
    fn a_csv_with_characters_outside_the_bmp_is_read_whole_from_utf32() {
        let expected: [u8; 24] = [
            0x61, 0, 0, 0, 0x2C, 0, 0, 0, 0x00, 0xF6, 0x01, 0x00, 0x0A, 0, 0, 0,
            0x00, 0x00, 0x02, 0x00, 0x2C, 0, 0, 0,
        ];
        let expected = [&expected[..], &[0x31, 0, 0, 0]].concat();
        let bytes = "a,\u{1F600}\n\u{20000},1\n".as_bytes();
        assert_eq!(copy_on("linux-emoji.csv", bytes, Platform::Linux), (ENCODING_UTF32_LE, expected));
    }

    // The bytes of the UTF-16 copy of "a,\u{1F600}\n\u{20000},1".
    const EMOJI_CSV_UTF16_COPY: [u8; 20] = [
        0xFF, 0xFE, 0x61, 0x00, 0x2C, 0x00, 0x3D, 0xD8, 0x00, 0xDE, 0x0A, 0x00,
        0x40, 0xD8, 0x00, 0xDC, 0x2C, 0x00, 0x31, 0x00,
    ];

    #[test]
    fn on_windows_a_csv_with_characters_outside_the_bmp_is_read_from_utf16_with_a_bom() {
        let bytes = "a,\u{1F600}\n\u{20000},1\n".as_bytes();
        let copy = copy_on("win-emoji.csv", bytes, Platform::Windows);
        assert_eq!(copy, (ENCODING_UTF16_LE, EMOJI_CSV_UTF16_COPY.to_vec()));
    }

    #[test]
    fn on_windows_the_utf16_copy_loses_one_final_break_whatever_the_encoding() {
        let windows = Platform::Windows;
        let crlf = "a,\u{1F600}\r\n\u{20000},1\r\n";
        let expected = utf16le_with_bom("a,\u{1F600}\r\n\u{20000},1");
        assert_eq!(copy_on("win-crlf.csv", crlf.as_bytes(), windows).1, expected);
        assert_eq!(copy_on("win-le.csv", &utf16le_with_bom(crlf), windows).1, expected);
        assert_eq!(copy_on("win-be.csv", &utf16be_with_bom(crlf), windows).1, expected);
        let blank_row = "a,\u{1F600}\n\n";
        let expected = utf16le_with_bom("a,\u{1F600}\n");
        assert_eq!(copy_on("win-blank.csv", blank_row.as_bytes(), windows).1, expected);
        assert_eq!(copy_on("win-blank16.csv", &utf16le_with_bom(blank_row), windows).1, expected);
        let no_break = "\u{1F600},1";
        assert_eq!(copy_on("win-nobreak.csv", no_break.as_bytes(), windows).1, utf16le_with_bom(no_break));
    }

    #[test]
    fn the_utf16_copy_rebuilds_the_original_from_what_x2t_writes() {
        let original = "name,icon\nsmile,\u{1F600}\n\u{20000},2\n";
        let copy = copy_on("win-measured.csv", original.as_bytes(), Platform::Windows);
        assert_eq!(copy, (ENCODING_UTF16_LE, utf16le_with_bom("name,icon\nsmile,\u{1F600}\n\u{20000},2")));
        let options = csv(original.as_bytes());
        let written = format!("\u{FEFF}{}", original);
        assert_eq!(rebuild_csv(written.as_bytes(), options), original.as_bytes());
    }

    // x2t reads the copy with a BOM as HTML on Windows, and the one without a
    // BOM as the CSV it is.
    #[test]
    fn on_windows_a_csv_outside_the_bmp_that_starts_with_markup_is_read_from_utf16_without_a_bom() {
        let text = "<html>,x\nsmile,\u{1F600}\n";
        let expected = utf16le("<html>,x\nsmile,\u{1F600}");
        let originals = [
            ("html-utf8.csv", text.as_bytes().to_vec()),
            ("html-utf8-bom.csv", [UTF8_BOM, text.as_bytes()].concat()),
            ("html-utf16.csv", utf16le_with_bom(text)),
        ];
        for (name, bytes) in originals {
            let copy = copy_on(name, &bytes, Platform::Windows);
            assert_eq!(copy, (ENCODING_UTF16_LE, expected.clone()), "{name}");
            assert_eq!(copy_on(name, &bytes, Platform::Linux).0, ENCODING_UTF32_LE, "{name}");
        }
    }

    #[test]
    fn on_windows_a_csv_within_the_bmp_is_still_read_from_utf32() {
        let text = "caf\u{E9},\u{4E2D}\u{FFFD}\n1,2";
        let copy = copy_on("win-bmp.csv", text.as_bytes(), Platform::Windows);
        assert_eq!(copy, (ENCODING_UTF32_LE, utf32le(text)));
    }

    #[test]
    fn on_windows_a_txt_with_an_emoji_is_still_not_opened() {
        let (dir, temp) = read_copy_dirs("windows-txt");
        let source = dir.join("win-emoji.txt");
        std::fs::write(&source, "a \u{1F600} b\n").unwrap();
        let error = try_prepared_on(&source, &temp, Platform::Windows).expect_err("refused");
        assert!(is_txt_outside_the_bmp(&error));
        assert_eq!(std::fs::read_dir(&temp).unwrap().count(), 0, "no copy for x2t");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_utf16_copy_passes_the_content_check_as_a_csv() {
        let text = "<html><body>\u{1F600}</body></html>,b\n1,2\n";
        let (_, copy) = copy_on("win-page.csv", text.as_bytes(), Platform::Windows);
        let sample = crate::x2t_task::ContentSample::of(&copy);
        assert!(crate::x2t_task::content_matches_extension(Path::new("/t/eo-read-copy.csv"), &sample));
        let sample = crate::x2t_task::ContentSample::of(&EMOJI_CSV_UTF16_COPY);
        assert!(crate::x2t_task::content_matches_extension(Path::new("/t/eo-read-copy.csv"), &sample));
    }

    #[test]
    fn a_utf16_txt_is_read_from_the_copy() {
        let text = "Hello\n\u{DC}ber alles\n";
        assert_eq!(copy_bytes("le.txt", &utf16le_with_bom(text)), utf32le(text));
        assert_eq!(copy_bytes("be.txt", &utf16be_with_bom(text)), utf32le(text));
    }

    // A file longer than the head, with `tail` after `filler` bytes of 'a'.
    fn long_file(filler: usize, tail: &[u8]) -> Vec<u8> {
        let mut bytes = vec![b'a'; filler];
        bytes.extend_from_slice(tail);
        bytes
    }

    fn detected_encoding(name: &str, bytes: &[u8]) -> u32 {
        let (dir, _) = read_copy_dirs(name);
        let source = dir.join(name);
        std::fs::write(&source, bytes).unwrap();
        let encoding = detect_file(&source, TextKind::for_path(&source).unwrap()).unwrap().encoding;
        let _ = std::fs::remove_dir_all(&dir);
        encoding
    }

    #[test]
    fn a_windows_1252_file_longer_than_the_head_is_detected_by_its_whole_content() {
        let bytes = long_file(HEAD_LEN + 10, b"caf\xE9\n");
        assert_eq!(detected_encoding("late.txt", &bytes), ENCODING_WINDOWS_1252);
        assert_eq!(detected_encoding("late.csv", &bytes), ENCODING_WINDOWS_1252);
    }

    #[test]
    fn a_windows_1252_file_longer_than_the_head_opens_and_saves_the_same_bytes() {
        let (dir, temp) = read_copy_dirs("late-1252");
        let original = long_file(HEAD_LEN + 10, b"caf\xE9 \x80 end\n");
        let source = dir.join("late.txt");
        std::fs::write(&source, &original).unwrap();
        let options = detect_file(&source, TextKind::Txt).unwrap();

        let copy = prepared(&source, &temp).unwrap();

        let text = format!("{}caf\u{E9} \u{20AC} end\n", "a".repeat(HEAD_LEN + 10));
        assert_eq!(std::fs::read(&copy.path).unwrap(), utf32le(&text));
        let written = format!("\u{FEFF}{}", text.replace('\n', "\r\n"));
        assert_eq!(rebuild_txt(written.as_bytes(), options), (original, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn valid_utf8_longer_than_the_head_stays_utf8() {
        let bytes = long_file(HEAD_LEN * 3, "caf\u{E9}\n".as_bytes());
        assert_eq!(detected_encoding("long.txt", &bytes), ENCODING_UTF8);
    }

    #[test]
    fn a_multibyte_character_cut_by_the_head_or_a_block_is_still_utf8() {
        let two = "\u{E9}".as_bytes();
        let three = "\u{20AC}".as_bytes();
        let four = "\u{1F600}".as_bytes();
        // Characters straddling the end of the head and the end of the validation block.
        for boundary in [HEAD_LEN, HEAD_LEN + 4] {
            for character in [two, three, four] {
                for before in 1..character.len() {
                    let bytes = long_file(boundary - before, character);
                    let mut with_more = bytes.clone();
                    with_more.extend_from_slice(&vec![b'b'; HEAD_LEN]);
                    assert_eq!(
                        detected_encoding("cut.txt", &with_more),
                        ENCODING_UTF8,
                        "{} bytes of a {}-byte character before {}",
                        before,
                        character.len(),
                        boundary
                    );
                }
            }
        }
    }

    #[test]
    fn a_file_ending_inside_a_character_past_the_head_is_windows_1252() {
        let bytes = long_file(HEAD_LEN + 10, b"\xC3");
        assert_eq!(detected_encoding("ends-cut.txt", &bytes), ENCODING_WINDOWS_1252);
    }

    #[test]
    fn a_file_with_a_bom_that_is_not_what_it_declares_is_refused() {
        let (dir, temp) = read_copy_dirs("bad-bom");
        let cases: [(&str, Vec<u8>, &str); 4] = [
            ("utf8.txt", b"\xEF\xBB\xBFcaf\xE9".to_vec(), "not valid UTF-8 text: invalid sequence at byte 3"),
            ("utf8.csv", b"\xEF\xBB\xBFa,caf\xE9".to_vec(), "not valid UTF-8 text: invalid sequence at byte 5"),
            ("utf16.csv", [UTF16_LE_BOM, &[0x78, 0x00, 0x00, 0xD8, 0x61, 0x00][..]].concat(), "not valid UTF-16 text: unpaired surrogate D800 at code unit 1"),
            ("odd.csv", [UTF16_LE_BOM, b"abc"].concat(), "not valid UTF-16 text: odd length of 3 bytes"),
        ];
        for (name, bytes, message) in cases {
            let source = dir.join(name);
            std::fs::write(&source, &bytes).unwrap();
            let error = try_prepared(&source, &temp).unwrap_err();
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidData, "{}", name);
            assert_eq!(error.to_string(), message, "{}", name);
        }
        assert_eq!(std::fs::read_dir(&temp).unwrap().count(), 0, "no copy left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_unassigned_windows_1252_bytes_come_back_identical() {
        let (dir, temp) = read_copy_dirs("holes");
        let original = b"a\x81b\x8Dc\x8Fd\x90e\x9Df\n";
        let source = dir.join("holes.txt");
        std::fs::write(&source, original).unwrap();
        let options = detect_file(&source, TextKind::Txt).unwrap();

        let copy = prepared(&source, &temp).unwrap();

        assert_eq!(options.encoding, ENCODING_WINDOWS_1252);
        let text = "a\u{81}b\u{8D}c\u{8F}d\u{90}e\u{9D}f\n";
        assert_eq!(std::fs::read(&copy.path).unwrap(), utf32le(text));
        let written = format!("\u{FEFF}{}", text.replace('\n', "\r\n"));
        assert_eq!(rebuild_txt(written.as_bytes(), options), (original.to_vec(), 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_windows_1252_txt_is_read_as_utf32_and_saved_back_to_its_bytes() {
        let (dir, temp) = read_copy_dirs("w1252");
        let original = b"L\xEDnea uno\r\nCaf\xE9 \x80 \x89\r\n";
        let source = dir.join("latin.txt");
        std::fs::write(&source, original).unwrap();
        let options = detect_file(&source, TextKind::Txt).unwrap();

        let copy = prepared(&source, &temp).unwrap();

        assert_eq!(options.encoding, ENCODING_WINDOWS_1252, "the save keeps the original's");
        assert_eq!(copy.options, TextOptions { encoding: ENCODING_UTF32_LE, ..options });
        assert_eq!(options.xml_elements(), "<m_nCsvTxtEncoding>44</m_nCsvTxtEncoding>\n");
        // What x2t writes for a TXT: UTF-8 with a BOM and CRLF.
        let written = "\u{FEFF}L\u{ED}nea uno\r\nCaf\u{E9} \u{20AC} \u{2030}\r\n";
        assert_eq!(rebuild_txt(written.as_bytes(), options), (original.to_vec(), 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_semicolon_csv_keeps_its_delimiter_and_is_saved_back_to_its_bytes() {
        let (dir, temp) = read_copy_dirs("semicolon");
        let original = b"name;price\r\nfoo;1,50\r\n";
        let source = dir.join("data.csv");
        std::fs::write(&source, original).unwrap();
        let options = detect_file(&source, TextKind::Csv).unwrap();

        let copy = prepared(&source, &temp).unwrap();

        assert_eq!(copy.options.delimiter, Some(DELIMITER_SEMICOLON), "the copy is read with it");
        assert_eq!(copy.options.encoding, ENCODING_UTF32_LE);
        assert_eq!(
            options.xml_elements(),
            "<m_nCsvTxtEncoding>46</m_nCsvTxtEncoding>\n<m_nCsvDelimiter>2</m_nCsvDelimiter>\n",
            "the save goes with the original's"
        );
        // What x2t writes for a CSV: a BOM and LF line endings.
        assert_eq!(rebuild_csv(b"\xEF\xBB\xBFname;price\nfoo;1,50\n", options), original);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_with_only_a_bom_is_read_as_an_empty_document() {
        let (dir, temp) = read_copy_dirs("lone-bom");
        let cases: [(&str, &[u8]); 2] = [("utf16.txt", UTF16_LE_BOM), ("utf8.txt", UTF8_BOM)];
        for (name, bytes) in cases {
            let source = dir.join(name);
            std::fs::write(&source, bytes).unwrap();
            let copy = prepared(&source, &temp).unwrap();
            assert_eq!(std::fs::read(&copy.path).unwrap(), UTF8_BOM, "{}", name);
            assert_eq!(copy.options.encoding, ENCODING_UTF8, "{}", name);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_empty_file_stays_empty_in_the_copy() {
        assert_eq!(copy_bytes("empty.txt", b""), Vec::<u8>::new());
    }

    #[test]
    fn a_leading_u_feff_stays_out_of_the_copy() {
        let doubled = utf16le_with_bom("\u{FEFF}Hi\nthere\n");
        assert_eq!(copy_bytes("feff.txt", &doubled), utf32le("Hi\nthere\n"));
        let only = utf16le_with_bom("\u{FEFF}");
        assert_eq!(copy_bytes("only-feff.txt", &only), UTF8_BOM);
    }

    #[test]
    fn invalid_utf16_fails_the_open_instead_of_being_replaced() {
        let (dir, temp) = read_copy_dirs("utf16-invalid");
        let mut odd = utf16le_with_bom("ab");
        odd.push(b'c');
        // A high surrogate followed by "a" instead of its low half.
        let mut lone = utf16le_with_bom("x");
        lone.extend_from_slice(&[0x00, 0xD8, 0x61, 0x00]);
        let cases: [(&str, Vec<u8>, &str); 2] = [
            ("odd.txt", odd, "odd length of 5 bytes"),
            ("lone.txt", lone, "unpaired surrogate D800 at code unit 1"),
        ];
        for (name, bytes, detail) in cases {
            let source = dir.join(name);
            std::fs::write(&source, &bytes).unwrap();
            let error = try_prepared(&source, &temp).unwrap_err();
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidData, "{}", name);
            assert_eq!(error.to_string(), format!("not valid UTF-16 text: {}", detail));
        }
        assert_eq!(std::fs::read_dir(&temp).unwrap().count(), 0, "no copy left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_copy_that_cannot_be_written_is_a_normal_error_and_leaves_nothing() {
        let (dir, temp) = read_copy_dirs("no-room");
        let source = dir.join("notes.txt");
        std::fs::write(&source, b"a\nb\n").unwrap();
        let missing = temp.join("gone");

        assert!(try_prepared(&source, &missing).is_err());
        assert!(!missing.exists());

        let partial = temp.join("partial.txt");
        std::fs::write(&partial, b"half").unwrap();
        let failed: std::io::Result<()> = Err(std::io::Error::new(std::io::ErrorKind::StorageFull, "full"));
        assert!(remove_if_failed(&partial, failed).is_err());
        assert!(!partial.exists(), "a partial copy is removed");
        std::fs::write(&partial, b"whole").unwrap();
        assert!(remove_if_failed(&partial, Ok(())).is_ok());
        assert!(partial.exists(), "a finished copy stays");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- the read copy of every other document ----

    const RTF_DOCUMENT: &[u8] = b"{\\rtf1\\ansi Some text\\par}";

    fn with_prefix(prefix: &[u8]) -> Vec<u8> {
        let mut bytes = prefix.to_vec();
        bytes.extend_from_slice(RTF_DOCUMENT);
        bytes
    }

    // The bytes of the copy of a file named `name` holding `bytes`, and the
    // copy's name.
    fn document_copy_of(case: &str, name: &str, bytes: &[u8]) -> (Vec<u8>, String) {
        let (dir, temp) = read_copy_dirs(case);
        let source = dir.join(name);
        std::fs::write(&source, bytes).unwrap();
        let copy = document_read_copy(&source, &temp).unwrap();
        assert_eq!(copy.parent(), Some(temp.as_path()), "the copy is in the temp folder");
        assert_eq!(std::fs::read(&source).unwrap(), bytes, "the original is left alone");
        assert_eq!(std::fs::read_dir(&temp).unwrap().count(), 1, "one file written");
        let content = std::fs::read(&copy).unwrap();
        let copy_name = copy.file_name().unwrap().to_string_lossy().into_owned();
        let _ = std::fs::remove_dir_all(&dir);
        (content, copy_name)
    }

    #[test]
    fn an_rtf_with_a_bom_is_read_from_a_copy_without_it() {
        let (content, name) = document_copy_of("rtf-bom", "a.rtf", &with_prefix(UTF8_BOM));
        assert_eq!(content, RTF_DOCUMENT);
        assert_eq!(name, "eo-read-copy.rtf");
    }

    #[test]
    fn blank_space_after_the_bom_stays_out_of_the_copy() {
        let bytes = with_prefix(b"\xEF\xBB\xBF\r\n \t");
        let (content, _) = document_copy_of("rtf-bom-space", "a.rtf", &bytes);
        assert_eq!(content, RTF_DOCUMENT);
    }

    #[test]
    fn an_rtf_with_a_bom_is_copied_whatever_the_case_of_its_extension() {
        let (content, name) = document_copy_of("rtf-upper", "A.RTF", &with_prefix(UTF8_BOM));
        assert_eq!(content, RTF_DOCUMENT);
        assert_eq!(name, "eo-read-copy.rtf");
    }

    #[test]
    fn blank_space_without_a_bom_stays_out_of_the_copy() {
        let (content, _) = document_copy_of("rtf-space", "a.rtf", &with_prefix(b"\r\n \t"));
        assert_eq!(content, RTF_DOCUMENT);
    }

    #[test]
    fn a_doc_holding_rtf_is_copied_from_its_first_brace() {
        for prefix in [UTF8_BOM, b"  \r\n", b"\xEF\xBB\xBF\n"] {
            let (content, name) = document_copy_of("doc-rtf", "a.DOC", &with_prefix(prefix));
            assert_eq!(content, RTF_DOCUMENT, "{:?}", prefix);
            assert_eq!(name, "eo-read-copy.doc");
        }
    }

    #[test]
    fn an_rtf_that_starts_with_its_first_brace_is_copied_as_it_is() {
        let (content, _) = document_copy_of("rtf-plain", "a.rtf", RTF_DOCUMENT);
        assert_eq!(content, RTF_DOCUMENT);
    }

    #[test]
    fn a_bom_before_something_that_is_not_rtf_is_copied_as_it_is() {
        let bytes = b"\xEF\xBB\xBFJust text\n";
        let (content, _) = document_copy_of("rtf-text", "a.rtf", bytes);
        assert_eq!(content, bytes);
    }

    #[test]
    fn other_documents_are_copied_as_they_are_under_their_own_extension() {
        let bytes = with_prefix(UTF8_BOM);
        let cases = [
            ("a.odt", "eo-read-copy.odt"),
            ("B.DOCX", "eo-read-copy.docx"),
            ("a.txt", "eo-read-copy.txt"),
            ("rtf", "eo-read-copy"),
        ];
        for (name, copy_name) in cases {
            let (content, written) = document_copy_of("other", name, &bytes);
            assert_eq!(content, bytes, "{}", name);
            assert_eq!(written, copy_name, "{}", name);
        }
    }

    #[test]
    fn a_document_longer_than_the_first_read_is_copied_whole() {
        let mut bytes = UTF8_BOM.to_vec();
        bytes.extend_from_slice(RTF_DOCUMENT);
        bytes.extend(std::iter::repeat(b'x').take(HEAD_LEN * 2 + 3));
        let (content, _) = document_copy_of("rtf-long", "a.rtf", &bytes);
        assert_eq!(content, &bytes[UTF8_BOM.len()..]);
    }

    // ---- UTF-16 TXT without a BOM ----

    fn utf16le(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(|unit| unit.to_le_bytes()).collect()
    }

    fn utf16be(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(|unit| unit.to_be_bytes()).collect()
    }

    fn utf16le_units(units: &[u16]) -> Vec<u8> {
        units.iter().flat_map(|unit| unit.to_le_bytes()).collect()
    }

    fn txt_encoding(bytes: &[u8]) -> u32 {
        detect(bytes, true, TextKind::Txt).encoding
    }

    const NO_BOM_TEXTS: [&str; 5] = [
        "Hello\r\nWorld\r\n",
        "Línea uno\nÜber alles €\n",
        // NULs only in the spaces and punctuation, 12 of 58 characters.
        "Съешь же ещё этих мягких французских булок, да выпей чаю.\n",
        "a 😀 b",
        "\n\n",
    ];

    #[test]
    fn utf16_without_bom_is_detected_in_both_byte_orders() {
        for text in NO_BOM_TEXTS {
            let le = detect(&utf16le(text), true, TextKind::Txt);
            assert_eq!((le.encoding, le.bom), (ENCODING_UTF16_LE, false), "{:?}", text);
            let be = detect(&utf16be(text), true, TextKind::Txt);
            assert_eq!((be.encoding, be.bom), (ENCODING_UTF16_BE, false), "{:?}", text);
        }
    }

    #[test]
    fn utf16_without_bom_gets_its_line_endings_and_final_breaks() {
        assert_eq!(
            detect(&utf16le("año\r\nb\r\n\r\n"), true, TextKind::Txt),
            TextOptions {
                encoding: ENCODING_UTF16_LE,
                delimiter: None,
                bom: false,
                crlf: true,
                trailing_breaks: 2
            }
        );
    }

    #[test]
    fn a_surrogate_pair_cut_by_the_end_of_the_head_is_still_utf16() {
        let mut bytes = utf16le("ab😀");
        bytes.truncate(bytes.len() - 2);
        assert_eq!(detect(&bytes, false, TextKind::Txt).encoding, ENCODING_UTF16_LE);
        assert_ne!(detect(&bytes, true, TextKind::Txt).encoding, ENCODING_UTF16_LE);
    }

    #[test]
    fn detect_file_reads_the_final_breaks_of_a_long_utf16_without_bom() {
        let dir = std::env::temp_dir().join(format!("eo-text-tail16-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("big.txt");
        let mut text = "line\r\n".repeat(HEAD_LEN / 12 + 100);
        text.push_str("last\r\n\r\n");
        std::fs::write(&path, utf16be(&text)).unwrap();

        let options = detect_file(&path, TextKind::Txt).unwrap();
        assert_eq!(
            (options.encoding, options.bom, options.crlf, options.trailing_breaks),
            (ENCODING_UTF16_BE, false, true, 2)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn text_that_is_not_utf16_is_not_taken_for_it() {
        let stray_nul = "Primera línea\nSegunda\0 línea con un NUL perdido\nTercera\n".as_bytes();
        assert_eq!(stray_nul.len() % 2, 0, "even, so only the NUL count rules it out");
        let png = b"\x89PNG\r\n\x1A\n\0\0\0\rIHDR\0\0\0\x10\0\0\0\x10\x08\x06\0\0\0\x1F\xF3";
        let mut odd_length = utf16le("Hello");
        odd_length.push(b'!');
        // A high surrogate followed by "a", and a low one with no high before it.
        let lone_high = utf16le_units(&[0x78, 0x79, 0x7A, 0xD841, 0x61, 0x62, 0x63]);
        let lone_low = utf16le_units(&[0x78, 0x79, 0x7A, 0xDC41, 0x61, 0x62, 0x63]);
        // 16-bit numbers below 256: NULs at one parity, but no text.
        let numbers = utf16le_units(&[1, 2, 3, 0x41, 5, 6, 7, 8]);
        let cases: [(&str, &[u8], u32); 11] = [
            ("UTF-8", "año café\n".as_bytes(), ENCODING_UTF8),
            ("even-length ASCII", b"abcd", ENCODING_UTF8),
            ("UTF-8 with a stray NUL", stray_nul, ENCODING_UTF8),
            ("UTF-8 with a run of NULs", b"log line\n\0\0\0\0\0\0next\n", ENCODING_UTF8),
            ("windows-1252", b"Caf\xE9 a\xF1o\r\n", ENCODING_WINDOWS_1252),
            ("binary with scattered NULs", png, ENCODING_WINDOWS_1252),
            ("binary numbers", &numbers, ENCODING_UTF8),
            ("empty", b"", ENCODING_UTF8),
            ("odd length", &odd_length, ENCODING_UTF8),
            ("lone high surrogate", &lone_high, ENCODING_WINDOWS_1252),
            ("lone low surrogate", &lone_low, ENCODING_WINDOWS_1252),
        ];
        for (case, bytes, encoding) in cases {
            assert_eq!(txt_encoding(bytes), encoding, "{}", case);
        }
    }

    // NUL patterns that fit UTF-16 and single-byte text alike.
    #[test]
    fn a_doubtful_nul_pattern_is_not_taken_for_utf16() {
        let cjk_lines_le = utf16le("一一一\n");
        let cjk_spaces_be = utf16be("\u{3000}\u{3000}\u{3000} \u{3000}");
        let short_cjk = utf16le("中文字幕\n");
        let cases: [(&str, &[u8]); 10] = [
            ("text and one NUL", b"hello world\0"),
            ("words and one NUL", b"abc def ghi\0"),
            ("NUL-terminated records of 3", b"abc\0def\0ghi\0jkl\0"),
            ("NUL-terminated records of 7", b"abcdefg\0hijklmn\0opqrstu\0vwxyz12\0"),
            ("NUL-terminated records of 15", b"abcdefghijklmno\0pqrstuvwxyz12345\0"),
            ("NUL-terminated records of 3 and 1", b"abc\0d\0efg\0hij\0"),
            ("windows-1252 records", b"a\xF1o\0ni\xF1o\0"),
            ("UTF-16 LE that reads as BE with U+0A00", &cjk_lines_le),
            ("UTF-16 BE that reads as LE with U+2000", &cjk_spaces_be),
            ("UTF-16 with one NUL in five characters", &short_cjk),
        ];
        for (case, bytes) in cases {
            let encoding = txt_encoding(bytes);
            assert!(!matches!(encoding, ENCODING_UTF16_LE | ENCODING_UTF16_BE), "{}: {}", case, encoding);
        }
    }

    #[test]
    fn a_txt_with_a_doubtful_nul_pattern_is_refused_for_its_nul() {
        let (dir, temp) = read_copy_dirs("doubtful-nul");
        let cases: [(&str, Vec<u8>, usize); 4] = [
            ("text-with-nul.txt", b"hello world\0".to_vec(), 11),
            ("words.txt", b"abc def ghi\0".to_vec(), 11),
            ("records.txt", b"abc\0def\0ghi\0jkl\0".to_vec(), 3),
            ("cjk-lines.txt", utf16le("一一一\n"), 0),
        ];
        for (name, bytes, unit) in cases {
            let source = dir.join(name);
            std::fs::write(&source, &bytes).unwrap();
            let error = try_prepared(&source, &temp).unwrap_err();
            assert_eq!(error.to_string(), format!("NUL character at code unit {}", unit), "{}", name);
        }
        assert_eq!(std::fs::read_dir(&temp).unwrap().count(), 0, "no copy left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // UTF-16 the stricter rules still take: a NUL in most characters, or
    // control bytes no single-byte text has.
    #[test]
    fn utf16_without_bom_with_other_scripts_is_still_detected() {
        let texts = [
            "一二三 中文 text\nかな カナ\n",
            "中文 text\n",
            "Ελληνικά και Кириллица\n",
            "שלום עולם\n",
            "日本語、テスト。\r\n",
        ];
        for text in texts {
            assert_eq!(txt_encoding(&utf16le(text)), ENCODING_UTF16_LE, "{:?}", text);
            assert_eq!(txt_encoding(&utf16be(text)), ENCODING_UTF16_BE, "{:?}", text);
        }
    }

    #[test]
    fn a_csv_without_bom_is_never_taken_for_utf16() {
        assert_eq!(csv(&utf16le("a;b\n")).encoding, ENCODING_UTF8);
    }

    // The texts prepare_read_copy opens: a TXT outside the BMP is refused.
    fn no_bom_texts_in_the_bmp() -> impl Iterator<Item = &'static str> {
        NO_BOM_TEXTS.into_iter().filter(|text| !has_characters_outside_the_bmp(text))
    }

    #[test]
    fn a_utf16_txt_without_bom_outside_the_bmp_is_read_from_utf16_le_on_linux_only() {
        for text in NO_BOM_TEXTS.into_iter().filter(|text| has_characters_outside_the_bmp(text)) {
            for (name, bytes) in [("emoji-le.txt", utf16le(text)), ("emoji-be.txt", utf16be(text))] {
                let copy = copy_on(name, &bytes, Platform::Linux);
                assert_eq!(copy, (ENCODING_UTF16_LE, utf16le(text)), "{} {:?}", name, text);
                let (error, left) = refused_txt_on(name, &bytes, Platform::Windows);
                assert!(is_txt_outside_the_bmp(&error), "{} {:?}: {}", name, text, error);
                assert_eq!(left, 0, "no copy for x2t: {} {:?}", name, text);
            }
        }
    }

    #[test]
    fn a_utf16_txt_without_bom_is_read_from_a_utf32_copy() {
        for text in no_bom_texts_in_the_bmp() {
            assert_eq!(copy_bytes("no-bom-le.txt", &utf16le(text)), utf32le(text), "{:?}", text);
            assert_eq!(copy_bytes("no-bom-be.txt", &utf16be(text)), utf32le(text), "{:?}", text);
        }
    }

    #[test]
    fn utf16_without_bom_round_trips_without_a_bom() {
        let (dir, temp) = read_copy_dirs("utf16-no-bom");
        for text in no_bom_texts_in_the_bmp() {
            for original in [utf16le(text), utf16be(text)] {
                let source = dir.join("no-bom.txt");
                std::fs::write(&source, &original).unwrap();
                let options = detect_file(&source, TextKind::Txt).unwrap();
                let copy = prepared(&source, &temp).unwrap();
                assert_eq!(copy.options, TextOptions { encoding: ENCODING_UTF32_LE, ..options });
                assert_eq!(std::fs::read(&copy.path).unwrap(), utf32le(text), "x2t reads the text");
                // x2t 9.4 writes CRLF without the final break, 8.2 adds one.
                let body = text.trim_end_matches(['\r', '\n']).replace("\r\n", "\n");
                let body = body.replace('\n', "\r\n");
                for written in [format!("\u{FEFF}{}", body), format!("\u{FEFF}{}\r\n\r\n", body)] {
                    let saved = rebuild_txt(written.as_bytes(), options).0;
                    assert_eq!(saved, original, "{:?}", text);
                }
                assert_eq!(std::fs::read(&source).unwrap(), original, "the original is left alone");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- NUL characters ----

    #[test]
    fn a_txt_with_a_nul_is_refused_instead_of_cut_by_x2t() {
        let (dir, temp) = read_copy_dirs("nul");
        let mut odd_length = utf16le("Hello");
        odd_length.push(b'!');
        let cases: [(&str, Vec<u8>, usize); 8] = [
            ("utf8.txt", b"one\ntwo\0 three\n".to_vec(), 7),
            // The NUL is refused before the character outside the BMP.
            ("emoji.txt", "line one\0 with \u{1F600}\n".as_bytes().to_vec(), 8),
            ("latin.txt", b"Caf\xE9 con le\xF1a\0 y m\xE1s\r\n".to_vec(), 13),
            ("bom.txt", utf16le_with_bom("a\0b"), 2),
            // UTF-16 the detection does not take: one NUL in 18 characters,
            // an odd length, a lone surrogate, a U+0000.
            ("sparse.txt", utf16le("中文文本很长的行没有空格的文字内容\n"), 35),
            ("odd.txt", odd_length, 1),
            ("lone.txt", utf16le_units(&[0x78, 0x79, 0x7A, 0xD841, 0x61, 0x62, 0x63]), 1),
            ("u0000.txt", utf16le("Hello\0World\n"), 1),
        ];
        for (name, bytes, unit) in cases {
            let source = dir.join(name);
            std::fs::write(&source, &bytes).unwrap();
            let error = try_prepared(&source, &temp).unwrap_err();
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidData, "{}", name);
            assert_eq!(error.to_string(), format!("NUL character at code unit {}", unit), "{}", name);
            assert_eq!(std::fs::read(&source).unwrap(), bytes, "the original is left alone");
        }
        assert_eq!(std::fs::read_dir(&temp).unwrap().count(), 0, "no copy left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
