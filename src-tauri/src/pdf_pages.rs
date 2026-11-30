// How many pages a PDF has: the /Count of the root of its page tree. Only the
// cross-reference data, the catalog and that one node are read, so this is no
// PDF parser: a file it cannot follow is an error, not a guess.
use std::collections::{HashMap, HashSet};
use std::io::Read;

// The most a cross-reference or object stream may inflate to.
const INFLATED_MAX_BYTES: u64 = 64 * 1024 * 1024;
// The most cross-reference sections followed back through /Prev.
const SECTIONS_MAX: usize = 4096;
// The most arrays and dictionaries one inside another, the one being read
// included: qpdf and poppler stop at 500 too, so no file they open is refused.
const NESTING_MAX: usize = 500;
// The most objects PDF 1.7 allows a file (Annex C). A file also holds fewer
// objects than bytes: a cross-reference stream of a few kilobytes can list
// millions more, each of which would take its place in memory.
const OBJECTS_MAX: usize = 8_388_607;

pub fn page_count(pdf: &[u8]) -> Result<usize, String> {
    let index = Index::read(pdf)?;
    let root = index.root.ok_or("the PDF names no catalog")?;
    let catalog = index.object(pdf, root)?;
    let pages = catalog.reference("Pages").ok_or("the catalog names no page tree")?;
    let tree = index.object(pdf, pages)?;
    let count = tree.integer("Count").ok_or("the page tree gives no /Count")?;
    let count = usize::try_from(count).map_err(|_| "the page count is negative".to_string())?;
    // Each page is an object of its own: a /Count above the objects of the
    // file is not a number of pages, whatever its size.
    if count > index.places.len() {
        return Err("the page tree counts more pages than the PDF has objects".to_string());
    }
    Ok(count)
}

// Where an object is: at an offset of the file, or inside an object stream.
#[derive(Clone, Copy)]
enum Place {
    At(usize),
    InStream(u32),
}

// The cross-reference data of the file, newest section first, and its catalog.
struct Index {
    places: HashMap<u32, Place>,
    // The most objects this file may place.
    objects_max: usize,
    root: Option<u32>,
}

impl Index {
    fn read(pdf: &[u8]) -> Result<Index, String> {
        let objects_max = pdf.len().min(OBJECTS_MAX);
        let mut index = Index { places: HashMap::new(), objects_max, root: None };
        let mut pending = vec![last_section(pdf)?];
        let mut seen = HashSet::new();
        while let Some(offset) = pending.pop() {
            if !seen.insert(offset) || seen.len() > SECTIONS_MAX {
                return Err("the cross-reference sections loop".to_string());
            }
            let trailer = index.read_section(pdf, offset)?;
            if index.root.is_none() {
                index.root = trailer.reference("Root");
            }
            // The older section goes in first so that the stream of a hybrid
            // file, which belongs to this section, is read before it.
            pending.extend(trailer.offset("Prev"));
            pending.extend(trailer.offset("XRefStm"));
        }
        Ok(index)
    }

    // A section is a table ("xref") or a stream object. Returns its trailer.
    fn read_section(&mut self, pdf: &[u8], offset: usize) -> Result<Dict, String> {
        let start = skip_space(pdf, offset);
        if pdf[start.min(pdf.len())..].starts_with(b"xref") {
            return self.read_table(pdf, start + 4);
        }
        self.read_stream_section(pdf, start)
    }

    // "first count" and then count lines of "offset generation n|f".
    fn read_table(&mut self, pdf: &[u8], mut pos: usize) -> Result<Dict, String> {
        loop {
            pos = skip_space(pdf, pos);
            if pdf[pos..].starts_with(b"trailer") {
                return Dict::at(pdf, skip_space(pdf, pos + 7));
            }
            let (first, after_first) = unsigned(pdf, pos).ok_or("a broken cross-reference table")?;
            let (count, after_count) =
                unsigned(pdf, skip_space(pdf, after_first)).ok_or("a broken cross-reference table")?;
            pos = after_count;
            for number_in_run in 0..count {
                let (offset, after_offset) =
                    unsigned(pdf, skip_space(pdf, pos)).ok_or("a broken cross-reference entry")?;
                let (_, after_generation) = unsigned(pdf, skip_space(pdf, after_offset))
                    .ok_or("a broken cross-reference entry")?;
                let kind = skip_space(pdf, after_generation);
                pos = kind + 1;
                if pdf.get(kind) == Some(&b'n') {
                    self.place((first + number_in_run) as u32, Place::At(offset as usize))?;
                }
            }
        }
    }

    // Rows of three big-endian fields: the type, then an offset (type 1) or
    // the object stream that holds the object (type 2).
    fn read_stream_section(&mut self, pdf: &[u8], start: usize) -> Result<Dict, String> {
        let dict = Dict::at(pdf, after_object_header(pdf, start)?)?;
        let rows = stream_data(pdf, &dict)?;
        let widths = dict.integers("W");
        let [kind_width, second_width, third_width] = widths[..] else {
            return Err("a cross-reference stream without /W".to_string());
        };
        if widths.iter().any(|width| !(0..=8).contains(width)) || second_width == 0 {
            return Err("a cross-reference stream with rows this does not read".to_string());
        }
        let row_width = (kind_width + second_width + third_width) as usize;
        let mut runs = dict.integers("Index");
        if runs.is_empty() {
            runs = vec![0, dict.integer("Size").unwrap_or(0)];
        }
        let mut rows = rows.chunks_exact(row_width);
        for run in runs.chunks_exact(2) {
            for number_in_run in 0..run[1] {
                let Some(row) = rows.next() else {
                    return Ok(dict);
                };
                let (kind, rest) = row.split_at(kind_width as usize);
                let (second, _) = rest.split_at(second_width as usize);
                let kind = if kind.is_empty() { 1 } else { big_endian(kind) };
                let place = match kind {
                    1 => Place::At(big_endian(second) as usize),
                    2 => Place::InStream(big_endian(second) as u32),
                    _ => continue,
                };
                self.place((run[0] + number_in_run) as u32, place)?;
            }
        }
        Ok(dict)
    }

    // Sections are read newest first: the first place found for an object is
    // the one in force.
    fn place(&mut self, number: u32, place: Place) -> Result<(), String> {
        self.places.entry(number).or_insert(place);
        if self.places.len() > self.objects_max {
            return Err("the cross-reference data lists more objects than a PDF can hold".to_string());
        }
        Ok(())
    }

    fn object(&self, pdf: &[u8], number: u32) -> Result<Dict, String> {
        match self.places.get(&number) {
            Some(Place::At(offset)) => Dict::at(pdf, after_object_header(pdf, *offset)?),
            Some(Place::InStream(stream)) => self.object_in_stream(pdf, *stream, number),
            None => Err(format!("object {} is not in the cross-reference data", number)),
        }
    }

    // An object stream starts with /N pairs "number offset"; the objects
    // follow from /First on.
    fn object_in_stream(&self, pdf: &[u8], stream: u32, number: u32) -> Result<Dict, String> {
        let Some(Place::At(offset)) = self.places.get(&stream) else {
            return Err(format!("object stream {} is not in the file", stream));
        };
        let dict = Dict::at(pdf, after_object_header(pdf, *offset)?)?;
        let data = stream_data(pdf, &dict)?;
        let first = dict.integer("First").unwrap_or(0) as usize;
        let mut pos = 0;
        for _ in 0..dict.integer("N").unwrap_or(0) {
            let (listed, after_listed) =
                unsigned(&data, skip_space(&data, pos)).ok_or("a broken object stream")?;
            let (offset, after_offset) =
                unsigned(&data, skip_space(&data, after_listed)).ok_or("a broken object stream")?;
            pos = after_offset;
            if listed as u32 == number {
                return Dict::at(&data, skip_space(&data, first + offset as usize));
            }
        }
        Err(format!("object {} is not in object stream {}", number, stream))
    }
}

// The offset after the last "startxref" of the file.
fn last_section(pdf: &[u8]) -> Result<usize, String> {
    let keyword = b"startxref";
    let found = pdf
        .windows(keyword.len())
        .rposition(|window| window == keyword)
        .ok_or("the PDF has no startxref")?;
    let (offset, _) = unsigned(pdf, skip_space(pdf, found + keyword.len()))
        .ok_or("startxref gives no offset")?;
    Ok(offset as usize)
}

// Past "12 0 obj", at the object itself.
fn after_object_header(pdf: &[u8], offset: usize) -> Result<usize, String> {
    let broken = || format!("no object at offset {}", offset);
    let (_, after_number) = unsigned(pdf, skip_space(pdf, offset)).ok_or_else(broken)?;
    let (_, after_generation) = unsigned(pdf, skip_space(pdf, after_number)).ok_or_else(broken)?;
    let keyword = skip_space(pdf, after_generation);
    if !pdf[keyword.min(pdf.len())..].starts_with(b"obj") {
        return Err(broken());
    }
    Ok(skip_space(pdf, keyword + 3))
}

// The bytes of the stream that follows `dict`, inflated and with its PNG
// predictor undone. /FlateDecode is the only filter these streams use.
fn stream_data(pdf: &[u8], dict: &Dict) -> Result<Vec<u8>, String> {
    let keyword = skip_space(pdf, dict.end);
    if !pdf[keyword.min(pdf.len())..].starts_with(b"stream") {
        return Err("a stream object without a stream".to_string());
    }
    let mut start = keyword + 6;
    if pdf.get(start) == Some(&b'\r') {
        start += 1;
    }
    if pdf.get(start) == Some(&b'\n') {
        start += 1;
    }
    let length = match dict.integer("Length") {
        Some(length) => length as usize,
        None => distance_to(&pdf[start.min(pdf.len())..], b"endstream")?,
    };
    let raw = pdf
        .get(start..start.saturating_add(length))
        .ok_or("a stream runs past the end of the file")?;
    let data = match dict.name("Filter").as_deref() {
        None => raw.to_vec(),
        Some("FlateDecode") => inflate(raw)?,
        Some(other) => return Err(format!("a stream filter this does not read: {}", other)),
    };
    let columns = dict.nested_integer("DecodeParms", "Columns").unwrap_or(1) as usize;
    match dict.nested_integer("DecodeParms", "Predictor").unwrap_or(1) {
        1 => Ok(data),
        10..=15 => Ok(without_png_predictor(&data, columns)),
        other => Err(format!("a stream predictor this does not read: {}", other)),
    }
}

fn distance_to(bytes: &[u8], keyword: &[u8]) -> Result<usize, String> {
    bytes
        .windows(keyword.len())
        .position(|window| window == keyword)
        .ok_or_else(|| "a stream without an end".to_string())
}

fn inflate(raw: &[u8]) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    flate2::read::ZlibDecoder::new(raw)
        .take(INFLATED_MAX_BYTES)
        .read_to_end(&mut data)
        .map_err(|e| format!("a stream that does not inflate: {}", e))?;
    Ok(data)
}

// Each row is one byte naming its filter and then `columns` bytes, each
// stored as the difference to a neighbour: left, up, their mean or Paeth.
fn without_png_predictor(data: &[u8], columns: usize) -> Vec<u8> {
    let mut plain: Vec<u8> = Vec::with_capacity(data.len());
    for row in data.chunks_exact(columns + 1) {
        let row_start = plain.len();
        for (column, &byte) in row[1..].iter().enumerate() {
            let left = if column > 0 { plain[row_start + column - 1] } else { 0 };
            let up = if row_start >= columns { plain[row_start + column - columns] } else { 0 };
            let up_left = if column > 0 && row_start >= columns {
                plain[row_start + column - columns - 1]
            } else {
                0
            };
            let predicted = match row[0] {
                1 => left,
                2 => up,
                3 => ((left as u16 + up as u16) / 2) as u8,
                4 => paeth(left, up, up_left),
                _ => 0,
            };
            plain.push(byte.wrapping_add(predicted));
        }
    }
    plain
}

// The neighbour closest to left + up - up_left.
fn paeth(left: u8, up: u8, up_left: u8) -> u8 {
    let estimate = left as i32 + up as i32 - up_left as i32;
    let distance = |neighbour: u8| (estimate - neighbour as i32).abs();
    if distance(left) <= distance(up) && distance(left) <= distance(up_left) {
        return left;
    }
    if distance(up) <= distance(up_left) {
        return up;
    }
    up_left
}

fn big_endian(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0, |value, &byte| (value << 8) | byte as u64)
}

// A dictionary as its keys and the bytes of each value, copied out of the
// file. `end` is the offset after its ">>".
struct Dict {
    entries: Vec<(Vec<u8>, Vec<u8>)>,
    end: usize,
}

impl Dict {
    fn at(bytes: &[u8], pos: usize) -> Result<Dict, String> {
        if !bytes[pos.min(bytes.len())..].starts_with(b"<<") {
            return Err("a dictionary was expected".to_string());
        }
        let mut entries = Vec::new();
        let mut pos = skip_space(bytes, pos + 2);
        while pos < bytes.len() {
            if bytes[pos..].starts_with(b">>") {
                return Ok(Dict { entries, end: pos + 2 });
            }
            if bytes[pos] != b'/' {
                return Err("a dictionary key was expected".to_string());
            }
            let key_end = token_end(bytes, pos + 1);
            let value_start = skip_space(bytes, key_end);
            let value_end = value_end(bytes, value_start)?;
            entries.push((bytes[pos + 1..key_end].to_vec(), bytes[value_start..value_end].to_vec()));
            pos = skip_space(bytes, value_end);
        }
        Err("a dictionary without an end".to_string())
    }

    fn value(&self, key: &str) -> Option<&[u8]> {
        let entry = self.entries.iter().find(|(name, _)| name == key.as_bytes())?;
        Some(&entry.1)
    }

    // A value that is a plain number, not a reference to one.
    fn integer(&self, key: &str) -> Option<i64> {
        let value = self.value(key)?;
        let (integer, end) = unsigned(value, 0)?;
        (end == value.len()).then_some(integer)
    }

    // /Prev and /XRefStm, which are offsets of the file.
    fn offset(&self, key: &str) -> Option<usize> {
        usize::try_from(self.integer(key)?).ok()
    }

    // "12 0 R": the number of the object referred to.
    fn reference(&self, key: &str) -> Option<u32> {
        let value = self.value(key)?;
        let (object, after_object) = unsigned(value, 0)?;
        let (_, after_generation) = unsigned(value, skip_space(value, after_object))?;
        let mark = skip_space(value, after_generation);
        (value.get(mark) == Some(&b'R')).then_some(object as u32)
    }

    // "[1 2 2]": the numbers of an array.
    fn integers(&self, key: &str) -> Vec<i64> {
        let Some(value) = self.value(key) else {
            return Vec::new();
        };
        let mut integers = Vec::new();
        let mut pos = 1;
        while let Some((integer, end)) = unsigned(value, skip_space(value, pos)) {
            integers.push(integer);
            pos = end;
        }
        integers
    }

    // "/FlateDecode" or "[/FlateDecode]": the one name, without its slash.
    fn name(&self, key: &str) -> Option<String> {
        let value = self.value(key)?;
        let start = value.iter().position(|&byte| byte == b'/')? + 1;
        let end = token_end(value, start);
        Some(String::from_utf8_lossy(&value[start..end]).into_owned())
    }

    // A number of the dictionary under `key`, or of the first one when the
    // value is an array of them.
    fn nested_integer(&self, key: &str, nested_key: &str) -> Option<i64> {
        let value = self.value(key)?;
        let start = value.windows(2).position(|pair| pair == b"<<")?;
        Dict::at(value, start).ok()?.integer(nested_key)
    }
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n' | 0x0c | 0)
}

fn is_delimiter(byte: u8) -> bool {
    matches!(byte, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

// Past white space and comments.
fn skip_space(bytes: &[u8], mut pos: usize) -> usize {
    while pos < bytes.len() {
        if bytes[pos] == b'%' {
            while pos < bytes.len() && bytes[pos] != b'\n' && bytes[pos] != b'\r' {
                pos += 1;
            }
        } else if is_space(bytes[pos]) {
            pos += 1;
        } else {
            break;
        }
    }
    pos.min(bytes.len())
}

// The end of a name, a number or a keyword that starts at or before `pos`.
fn token_end(bytes: &[u8], mut pos: usize) -> usize {
    while pos < bytes.len() && !is_space(bytes[pos]) && !is_delimiter(bytes[pos]) {
        pos += 1;
    }
    pos
}

// An unsigned integer at `pos` and the offset after it.
fn unsigned(bytes: &[u8], pos: usize) -> Option<(i64, usize)> {
    let digits = bytes.get(pos..)?.iter().take_while(|byte| byte.is_ascii_digit()).count();
    if digits == 0 || digits > 18 {
        return None;
    }
    let text = std::str::from_utf8(&bytes[pos..pos + digits]).ok()?;
    Some((text.parse().ok()?, pos + digits))
}

// The offset after the value that starts at `pos`. An array or a dictionary
// is walked to its end in a loop, not by recursion: however deep a file nests
// them, the stack does not grow.
fn value_end(bytes: &[u8], mut pos: usize) -> Result<usize, String> {
    // The mark that closes each array and dictionary still open.
    let mut open: Vec<&[u8]> = Vec::new();
    loop {
        let rest = bytes.get(pos..).unwrap_or_default();
        let end = if let Some(close) = closing_mark_of(rest) {
            open.push(close);
            pos + close.len()
        } else if open.last().is_some_and(|close| rest.starts_with(close)) {
            pos + open.pop().map_or(0, <[u8]>::len)
        } else if rest.is_empty() && !open.is_empty() {
            return Err("an array or a dictionary without an end".to_string());
        } else {
            plain_value_end(bytes, pos)?
        };
        // The dictionary this value is in counts as one level.
        if open.len() >= NESTING_MAX {
            return Err("arrays and dictionaries nested too deep".to_string());
        }
        if open.is_empty() {
            return Ok(end);
        }
        pos = skip_space(bytes, end);
    }
}

// "<<" opens a dictionary, which ">>" closes, and "[" an array, which "]"
// closes. None for any other value.
fn closing_mark_of(rest: &[u8]) -> Option<&'static [u8]> {
    if rest.starts_with(b"<<") {
        return Some(b">>");
    }
    if rest.starts_with(b"[") {
        return Some(b"]");
    }
    None
}

// The offset after a value that holds no other value. A reference, "12 0 R",
// is one value.
fn plain_value_end(bytes: &[u8], pos: usize) -> Result<usize, String> {
    let rest = bytes.get(pos..).unwrap_or_default();
    match rest.first() {
        None => Err("a value was expected".to_string()),
        Some(b'(') => string_end(bytes, pos),
        Some(b'<') => Ok(pos + distance_to(rest, b">")? + 1),
        Some(b'/') => Ok(token_end(bytes, pos + 1)),
        Some(_) => Ok(reference_end(bytes, pos).unwrap_or_else(|| token_end(bytes, pos + 1))),
    }
}

fn reference_end(bytes: &[u8], pos: usize) -> Option<usize> {
    let (_, after_object) = unsigned(bytes, pos)?;
    let (_, after_generation) = unsigned(bytes, skip_space(bytes, after_object))?;
    let mark = skip_space(bytes, after_generation);
    (bytes.get(mark) == Some(&b'R')).then_some(mark + 1)
}

// A string in parentheses: they nest, and a backslash escapes the next byte.
fn string_end(bytes: &[u8], pos: usize) -> Result<usize, String> {
    let mut depth = 0;
    let mut pos = pos;
    while pos < bytes.len() {
        match bytes[pos] {
            b'\\' => pos += 1,
            b'(' => depth += 1,
            b')' => depth -= 1,
            _ => {}
        }
        pos += 1;
        if depth == 0 {
            return Ok(pos);
        }
    }
    Err("a string without an end".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Five pages each, written by hand and rewritten by qpdf; then the same
    // files after x2t removed three pages, and a document x2t printed
    // (tests/fixtures/README.md).
    const TABLE: &[u8] = include_bytes!("../../tests/fixtures/pdf-five-pages-table.pdf");
    const OBJECT_STREAMS: &[u8] =
        include_bytes!("../../tests/fixtures/pdf-five-pages-object-streams.pdf");
    const LINEARIZED: &[u8] = include_bytes!("../../tests/fixtures/pdf-five-pages-linearized.pdf");
    const TABLE_UPDATED: &[u8] = include_bytes!("../../tests/fixtures/pdf-two-of-five-pages.pdf");
    const OBJECT_STREAMS_UPDATED: &[u8] =
        include_bytes!("../../tests/fixtures/pdf-two-of-five-pages-object-streams.pdf");
    const FROM_X2T: &[u8] = include_bytes!("../../tests/fixtures/pdf-three-pages-x2t.pdf");

    #[test]
    fn counts_the_pages_of_a_pdf_with_a_cross_reference_table() {
        assert_eq!(page_count(TABLE), Ok(5));
    }

    #[test]
    fn counts_the_pages_when_the_page_tree_is_in_an_object_stream() {
        assert_eq!(page_count(OBJECT_STREAMS), Ok(5));
    }

    #[test]
    fn counts_the_pages_of_a_linearized_pdf() {
        assert_eq!(page_count(LINEARIZED), Ok(5));
    }

    #[test]
    fn the_newest_page_tree_wins_after_an_update() {
        assert_eq!(page_count(TABLE_UPDATED), Ok(2));
        assert_eq!(page_count(OBJECT_STREAMS_UPDATED), Ok(2));
    }

    // A table that lists the page tree as free and points, with /XRefStm, at
    // a cross-reference stream that places it in an object stream.
    fn hybrid_pdf() -> Vec<u8> {
        let page_tree = "2 0 <</Type /Pages /Count 2 /Kids []>>";
        let objects = [
            "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_string(),
            format!(
                "3 0 obj\n<< /Type /ObjStm /N 1 /First 4 /Length {} >>\nstream\n{}\nendstream\nendobj\n",
                page_tree.len(),
                page_tree
            ),
            // One row for object 2: type 2, in object stream 3, at index 0.
            "4 0 obj\n<< /Type /XRef /Size 5 /W [1 2 1] /Index [2 1] /Length 4 >>\nstream\n\x02\x00\x03\x00\nendstream\nendobj\n"
                .to_string(),
        ];
        let mut pdf = "%PDF-1.5\n".to_string();
        let mut offsets = Vec::new();
        for object in &objects {
            offsets.push(pdf.len());
            pdf.push_str(object);
        }
        let table = pdf.len();
        pdf.push_str("xref\n0 5\n0000000000 65535 f \n");
        pdf.push_str(&format!("{:010} 00000 n \n", offsets[0]));
        pdf.push_str("0000000000 00000 f \n");
        pdf.push_str(&format!("{:010} 00000 n \n", offsets[1]));
        pdf.push_str(&format!("{:010} 00000 n \n", offsets[2]));
        pdf.push_str(&format!(
            "trailer\n<< /Size 5 /Root 1 0 R /XRefStm {} >>\nstartxref\n{}\n%%EOF\n",
            offsets[2], table
        ));
        pdf.into_bytes()
    }

    #[test]
    fn counts_the_pages_of_a_hybrid_pdf() {
        assert_eq!(page_count(&hybrid_pdf()), Ok(2));
    }

    #[test]
    fn counts_the_pages_of_the_pdf_x2t_writes() {
        assert_eq!(page_count(FROM_X2T), Ok(3));
    }

    #[test]
    fn a_file_that_is_not_a_pdf_is_an_error() {
        assert!(page_count(b"not a PDF").is_err());
        assert!(page_count(b"").is_err());
    }

    #[test]
    fn a_truncated_pdf_is_an_error() {
        assert!(page_count(&TABLE[..TABLE.len() / 2]).is_err());
    }

    #[test]
    fn a_startxref_that_points_nowhere_is_an_error() {
        assert!(page_count(b"%PDF-1.4\nstartxref\n999999\n%%EOF").is_err());
        assert!(page_count(b"%PDF-1.4\nstartxref\n0\n%%EOF").is_err());
    }

    #[test]
    fn sections_that_point_at_each_other_end_in_an_error() {
        let pdf = b"%PDF-1.4\nxref\n0 0\ntrailer\n<< /Prev 9 >>\nstartxref\n9\n%%EOF";
        assert!(page_count(pdf).is_err());
    }

    #[test]
    fn a_value_ends_where_the_next_key_starts() {
        let bytes = b"<< /A (a (x) \\) b) /B [1 [2] <</C 3>>] /D 4 0 R /E <AB> /F /G/H 5>>";
        let dict = Dict::at(bytes, 0).unwrap();
        assert_eq!(dict.value("A"), Some(&b"(a (x) \\) b)"[..]));
        assert_eq!(dict.value("B"), Some(&b"[1 [2] <</C 3>>]"[..]));
        assert_eq!(dict.reference("D"), Some(4));
        assert_eq!(dict.value("E"), Some(&b"<AB>"[..]));
        assert_eq!(dict.name("F"), Some("G".to_string()));
        assert_eq!(dict.integer("H"), Some(5));
    }

    #[test]
    fn a_value_that_does_not_end_is_an_error() {
        assert!(Dict::at(b"<< /A [1 [2] ", 0).is_err());
        assert!(Dict::at(b"<< /A << /B 1 ", 0).is_err());
        assert!(Dict::at(b"<< /A [ << /B 1 ] ", 0).is_err());
    }

    // A file of two objects: a catalog with `nested` in it and a page tree
    // with that /Count.
    fn two_object_pdf(nested: &str, count: &str) -> Vec<u8> {
        let catalog = format!("1 0 obj\n<< /Pages 2 0 R /Nested {} >>\nendobj\n", nested);
        let page_tree = format!("2 0 obj\n<< /Count {} /Kids [] >>\nendobj\n", count);
        let table = catalog.len() + page_tree.len();
        format!(
            "{}{}xref\n0 3\n0000000000 65535 f \n{:010} 00000 n \n{:010} 00000 n \ntrailer\n<< /Root 1 0 R >>\nstartxref\n{}\n",
            catalog,
            page_tree,
            0,
            catalog.len(),
            table
        )
        .into_bytes()
    }

    #[test]
    fn a_page_count_above_the_objects_of_the_file_is_an_error() {
        assert_eq!(page_count(&two_object_pdf("0", "2")), Ok(2));
        assert!(page_count(&two_object_pdf("0", "3")).is_err());
        assert!(page_count(&two_object_pdf("0", "999999999999")).is_err());
        assert!(page_count(&two_object_pdf("0", "999999999999999999")).is_err());
    }

    // A cross-reference stream of one byte per row that lists `rows` objects,
    // all at offset 0. A million rows deflate to about a kilobyte.
    fn pdf_listing_objects(rows: usize) -> Vec<u8> {
        use std::io::Write;
        let mut deflated = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        deflated.write_all(&vec![0; rows]).unwrap();
        let deflated = deflated.finish().unwrap();
        let mut pdf = format!(
            "%PDF-1.5\n1 0 obj\n<< /Type /XRef /Size {} /W [0 1 0] /Root 2 0 R /Filter /FlateDecode /Length {} >>\nstream\n",
            rows,
            deflated.len()
        )
        .into_bytes();
        pdf.extend_from_slice(&deflated);
        pdf.extend_from_slice(b"\nendstream\nendobj\nstartxref\n9\n");
        pdf
    }

    #[test]
    fn cross_reference_data_that_lists_more_objects_than_the_file_has_bytes_is_an_error() {
        let pdf = pdf_listing_objects(1_000_000);
        assert!(pdf.len() < 4096, "{} bytes", pdf.len());
        let index = Index::read(&pdf);
        assert_eq!(
            index.err().as_deref(),
            Some("the cross-reference data lists more objects than a PDF can hold")
        );
    }

    #[test]
    fn cross_reference_data_within_the_bytes_of_the_file_is_read() {
        let pdf = pdf_listing_objects(100);
        let index = Index::read(&pdf).unwrap();
        assert_eq!(index.places.len(), 100);
        assert_eq!(index.root, Some(2));
    }

    // `depth` arrays or dictionaries, one inside another, in the catalog:
    // with the catalog itself, `depth` + 1 levels.
    fn pdf_with_nested(open: &str, close: &str, depth: usize) -> Vec<u8> {
        let nested = format!("{}0{}", open.repeat(depth), close.repeat(depth));
        two_object_pdf(&nested, "1")
    }

    #[test]
    fn values_nested_up_to_the_limit_are_read() {
        assert_eq!(page_count(&pdf_with_nested("[", "]", NESTING_MAX - 1)), Ok(1));
        assert_eq!(page_count(&pdf_with_nested("<</A ", ">>", NESTING_MAX - 1)), Ok(1));
    }

    #[test]
    fn values_nested_one_level_past_the_limit_are_an_error() {
        assert!(page_count(&pdf_with_nested("[", "]", NESTING_MAX)).is_err());
        assert!(page_count(&pdf_with_nested("<</A ", ">>", NESTING_MAX)).is_err());
    }

    // Read by recursion, this depth overflows the stack and ends the process.
    #[test]
    fn values_nested_far_past_the_limit_are_an_error() {
        assert!(page_count(&pdf_with_nested("[", "]", 1_000_000)).is_err());
        assert!(page_count(&pdf_with_nested("<</A ", ">>", 1_000_000)).is_err());
    }

    #[test]
    fn a_reference_is_not_read_as_a_number() {
        let dict = Dict::at(b"<< /Count 7 0 R >>", 0).unwrap();
        assert_eq!(dict.integer("Count"), None);
    }

    #[test]
    fn the_up_predictor_adds_the_row_above() {
        let rows = [2, 1, 2, 3, 2, 1, 1, 1];
        assert_eq!(without_png_predictor(&rows, 3), vec![1, 2, 3, 2, 3, 4]);
    }
}
