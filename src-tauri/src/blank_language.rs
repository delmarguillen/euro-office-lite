//! Set the proofing language in a private copy of a bundled blank before x2t
//! opens it. The recovery base then has the same language, with no undo step.
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

pub struct Blank(PathBuf);

impl Blank {
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Blank {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub fn prepare(source: &Path, dir: &Path, ext: &str, tag: &str) -> io::Result<Option<Blank>> {
    if !matches!(ext, "docx" | "pptx" | "odt" | "odp") {
        return Ok(None);
    }
    let Some((lang, region)) = language_parts(tag) else {
        return Ok(None);
    };

    // x2t drops the ODP default and cannot reconstruct script-specific
    // language IDs from ODT. Use the OOXML original for those blanks only.
    // The caller keeps the requested OpenDocument format for Save As.
    let ext = match ext {
        "odp" => "pptx",
        "odt" if tag.matches('-').count() == 2 => "docx",
        _ => ext,
    };
    let source = source.with_extension(ext);
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let path = dir.join(format!("blank-{id}.{ext}"));
    let output = File::create_new(&path)?;
    let blank = Blank(path);
    let mut input = ZipArchive::new(File::open(source)?)?;
    let mut archive = ZipWriter::new(output);
    for index in 0..input.len() {
        let mut entry = input.by_index(index)?;
        let name = entry.name().to_owned();
        let change = matches!(
            (ext, name.as_str()),
            ("docx", "word/styles.xml")
                | ("pptx", "ppt/presentation.xml" | "ppt/slides/slide1.xml")
                | ("odt", "styles.xml")
        );
        if !change {
            archive.raw_copy_file(entry)?;
            continue;
        }
        let mut xml = String::new();
        entry.by_ref().take(1024 * 1024).read_to_string(&mut xml)?;
        if xml.len() as u64 != entry.size() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected blank template size",
            ));
        }
        let localized = match name.as_str() {
            "word/styles.xml" => xml.replacen("</w:rPr>", &format!("<w:lang w:val=\"{tag}\"/></w:rPr>"), 1),
            "ppt/presentation.xml" => xml.replace("</p:presentation>", &format!(
                "<p:defaultTextStyle><a:defPPr><a:defRPr lang=\"{tag}\"/></a:defPPr></p:defaultTextStyle></p:presentation>"
            )),
            "ppt/slides/slide1.xml" => xml.replace("lang=\"en-US\"", &format!("lang=\"{tag}\"")),
            _ => xml.replace("<style:text-properties", &format!(
                "<style:text-properties fo:language=\"{lang}\" fo:country=\"{region}\""
            )),
        };
        archive.start_file(
            name,
            SimpleFileOptions::default().compression_method(entry.compression()),
        )?;
        archive.write_all(localized.as_bytes())?;
    }
    archive.finish()?;
    Ok(Some(blank))
}

// Accept only the tags the interface emits, including sr-Latn-RS.
fn language_parts(tag: &str) -> Option<(&str, &str)> {
    let (lang, rest) = tag.split_once('-')?;
    let region = match rest.split_once('-') {
        Some((script, region))
            if script.len() == 4 && script.bytes().all(|b| b.is_ascii_alphabetic()) =>
        {
            region
        }
        Some(_) => return None,
        None => rest,
    };
    if lang.len() != 2
        || !lang.bytes().all(|b| b.is_ascii_lowercase())
        || region.len() != 2
        || !region.bytes().all(|b| b.is_ascii_uppercase())
    {
        return None;
    }
    Some((lang, region))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(ext: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("templates/blank.{ext}"))
    }

    #[test]
    fn only_bundled_text_and_slide_formats_get_copies() {
        assert_eq!(language_parts("sr-Latn-RS"), Some(("sr", "RS")));
        for bad in ["", "es", "xx-123", "en-US\"/>", "en-<&!!-US", "es--MX"] {
            assert!(language_parts(bad).is_none());
        }
        for ext in ["xlsx", "ods"] {
            assert!(prepare(&source(ext), Path::new("."), ext, "es-MX")
                .unwrap()
                .is_none());
        }
    }

    // Check the actual defaults and placeholder runs, not just a language
    // string somewhere in the archive. Parsing events alone skips attributes.
    fn check_xml(name: &str, xml: &str, tag: &str) {
        use quick_xml::events::Event;
        let (language, country) = language_parts(tag).unwrap();
        let mut reader = quick_xml::Reader::from_str(xml);
        reader.config_mut().expand_empty_elements = true;
        let mut path = Vec::new();
        let mut defaults = 0;
        let mut runs = 0;
        let mut families = Vec::new();
        let mut family = None;
        loop {
            match reader.read_event().unwrap() {
                Event::Start(element) => {
                    let key = element.name().into_inner();
                    path.push(std::str::from_utf8(key).unwrap().to_owned());
                    let mut attrs = std::collections::HashMap::new();
                    for attr in element.attributes() {
                        let attr = attr.unwrap();
                        let key = std::str::from_utf8(attr.key.into_inner()).unwrap();
                        attrs.insert(key, String::from_utf8(attr.value.into_owned()).unwrap());
                    }
                    let value = |key: &str| attrs.get(key).map(String::as_str);
                    match path.join("/").as_str() {
                        "w:styles/w:docDefaults/w:rPrDefault/w:rPr/w:lang" => {
                            assert_eq!(value("w:val"), Some(tag));
                            defaults += 1;
                        }
                        "p:presentation/p:defaultTextStyle" => defaults += 1,
                        "p:presentation/p:modifyVerifier" | "p:presentation/p:extLst" => {
                            assert_eq!(defaults, 1);
                        }
                        "p:presentation/p:defaultTextStyle/a:defPPr/a:defRPr"
                        | "p:sld/p:cSld/p:spTree/p:sp/p:txBody/a:p/a:r/a:rPr" => {
                            assert_eq!(value("lang"), Some(tag));
                            runs += 1;
                        }
                        "office:document-styles/office:styles/style:default-style" => {
                            family = attrs.remove("style:family");
                        }
                        "office:document-styles/office:styles/style:default-style/style:text-properties" => {
                            assert_eq!(value("fo:language"), Some(language));
                            assert_eq!(value("fo:country"), Some(country));
                            families.push(family.take().unwrap());
                        }
                        _ => {}
                    }
                }
                Event::End(_) => {
                    path.pop().unwrap();
                }
                Event::Eof => break,
                _ => {}
            }
        }
        assert!(path.is_empty());
        match name {
            "word/styles.xml" => assert_eq!(defaults, 1),
            "ppt/presentation.xml" => assert_eq!((defaults, runs), (1, 1)),
            "ppt/slides/slide1.xml" => assert_eq!(runs, 2),
            "styles.xml" => {
                families.sort();
                assert_eq!(families, ["paragraph", "text"]);
            }
            _ => {}
        }
    }

    #[test]
    fn script_variants_need_the_full_tag_before_odt_conversion() {
        let tmp = std::env::temp_dir().join(format!("blank-script-{}", std::process::id()));
        std::fs::create_dir(&tmp).unwrap();
        for tag in ["sr-Latn-RS", "sr-Cyrl-RS", "az-Latn-AZ"] {
            let blank = prepare(&source("odt"), &tmp, "odt", tag).unwrap().unwrap();
            assert_eq!(blank.path().extension().unwrap(), "docx");
            let mut zip = ZipArchive::new(File::open(blank.path()).unwrap()).unwrap();
            let mut xml = String::new();
            zip.by_name("word/styles.xml")
                .unwrap()
                .read_to_string(&mut xml)
                .unwrap();
            check_xml("word/styles.xml", &xml, tag);
        }
        std::fs::remove_dir(tmp).unwrap();
    }

    #[test]
    fn blanks_contain_the_selected_language_before_conversion() {
        let tmp = std::env::temp_dir().join(format!("blank-test-{}", std::process::id()));
        std::fs::create_dir(&tmp).unwrap();
        for ext in ["docx", "pptx", "odt", "odp"] {
            let path = source(ext);
            let original = std::fs::read(&path).unwrap();
            let blank = prepare(&path, &tmp, ext, "es-MX").unwrap().unwrap();
            let copy = blank.path().to_owned();
            let mut zip = ZipArchive::new(File::open(&copy).unwrap()).unwrap();
            if ext == "odp" {
                assert_eq!(copy.extension().unwrap(), "pptx");
            }
            if ext == "odt" {
                let first = zip.by_index(0).unwrap();
                assert_eq!(first.name(), "mimetype");
                assert_eq!(first.compression(), zip::CompressionMethod::Stored);
            }
            let required = match ext {
                "docx" => &["word/styles.xml"][..],
                "odt" => &["styles.xml"][..],
                _ => &["ppt/presentation.xml", "ppt/slides/slide1.xml"][..],
            };
            for name in required {
                assert!(zip.index_for_name(name).is_some(), "missing {name}");
            }
            for i in 0..zip.len() {
                let mut file = zip.by_index(i).unwrap();
                if !file.name().ends_with(".xml") {
                    continue;
                }
                let mut xml = String::new();
                file.read_to_string(&mut xml).unwrap();
                assert!(!xml.contains("lang=\"en-US\""));
                assert!(!xml.contains("fo:language=\"en\""));
                check_xml(file.name(), &xml, "es-MX");
            }
            drop(zip);
            drop(blank);
            assert!(!copy.exists());
            assert_eq!(std::fs::read(path).unwrap(), original);
        }
        std::fs::remove_dir(tmp).unwrap();
    }
}
