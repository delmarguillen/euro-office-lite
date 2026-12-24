// Bound the cells x2t will materialize, before it expands an ODS row run.
// A sheet's dimensions and ZIP size say little about this cost. A million
// numeric cells cost about 550 MiB in the converter alone. Leave room for the
// editor and allow for more expensive cells. This is an admission threshold,
// not a guarantee about peak allocation or the memory free at any instant.
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use std::io::BufRead;

const MIB: u64 = 1024 * 1024;

fn cell_limit(bytes: u64) -> u64 {
    // Keep a 512 x 1024 sheet usable even on a 1 GiB board that reserves
    // some RAM for the GPU. Above that, reserve 512 MiB and allow 1 KiB/cell.
    (bytes.saturating_sub(512 * MIB) / 1024).max(512 * 1024)
}

#[cfg(unix)]
fn physical_bytes() -> Option<u64> {
    // SAFETY: sysconf takes scalar selectors and returns -1 on error.
    let pages = unsafe { libc::sysconf(libc::_SC_PHYS_PAGES) };
    let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    u64::try_from(pages).ok()?.checked_mul(u64::try_from(size).ok()?)
}

#[cfg(windows)]
fn physical_bytes() -> Option<u64> {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: the output struct is writable and its length is initialized.
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    Some(status.ullTotalPhys)
}

// Check both standard Linux memory controller layouts, including parent
// slices. In a hybrid hierarchy either controller may supply the limit.
#[cfg(target_os = "linux")]
fn group_limit(groups: &str, read: impl Fn(&std::path::Path) -> Option<u64>) -> Option<u64> {
    use std::path::{Component, Path};

    let mut lowest = None;
    for line in groups.lines() {
        let mut fields = line.splitn(3, ':');
        let (Some(id), Some(controllers), Some(group)) = (fields.next(), fields.next(), fields.next()) else {
            continue;
        };
        let (root, name) = if id == "0" && controllers.is_empty() {
            ("/sys/fs/cgroup", "memory.max")
        } else if controllers.split(',').any(|c| c == "memory") {
            ("/sys/fs/cgroup/memory", "memory.limit_in_bytes")
        } else {
            continue;
        };
        let Some(relative) = group.strip_prefix('/') else { continue };
        let path = Path::new(relative);
        if path.components().any(|c| !matches!(c, Component::Normal(_))) {
            continue;
        }
        for parent in path.ancestors() {
            if let Some(bytes) = read(&Path::new(root).join(parent).join(name)) {
                lowest = Some(bytes.min(lowest.unwrap_or(bytes)));
            }
        }
    }
    lowest
}

#[cfg(target_os = "linux")]
fn group_bytes() -> Option<u64> {
    let groups = std::fs::read_to_string("/proc/self/cgroup").ok()?;
    group_limit(&groups, |path| {
        let value = std::fs::read_to_string(path).ok()?;
        value.trim().parse().ok()
    })
}

pub(crate) fn limit() -> u64 {
    let bytes = physical_bytes().unwrap_or(1024 * MIB);
    #[cfg(target_os = "linux")]
    let bytes = group_bytes().map_or(bytes, |group| bytes.min(group));
    cell_limit(bytes)
}

// The converter recognizes the value attributes even without a display
// paragraph. A style alone, including the default style of an empty tail,
// does not make the cell occupied. Count formulas and zero values too.
fn repetition(element: &BytesStart<'_>, key: &[u8]) -> (u64, bool) {
    let mut repeat = 1;
    let mut occupied = false;
    for attr in element.attributes().flatten() {
        match attr.key.local_name().as_ref() {
            name if name == key => {
                let number = attr.unescape_value().ok().and_then(|s| s.trim().parse::<u64>().ok());
                repeat = repeat.max(number.unwrap_or(u64::MAX));
            }
            b"value" | b"string-value" | b"boolean-value" | b"date-value" | b"time-value" | b"formula" => {
                occupied = true;
            }
            _ => {}
        }
    }
    (repeat, occupied)
}

// One running balance for every sheet and row group in the workbook.
// No per-cell allocations proportional to the expanded row or column count.
// The usual ODF checks still own malformed input and encrypted parts.
pub(crate) fn too_many_cells(input: impl BufRead, mut remaining: u64) -> Result<bool, quick_xml::Error> {
    let mut reader = Reader::from_reader(input);
    reader.config_mut().expand_empty_elements = true;
    let mut buffer = Vec::new();
    let mut rows = Vec::<u64>::new();
    let mut pending: Option<u64> = None;
    loop {
        buffer.clear();
        let mut charge = 0;
        match reader.read_event_into(&mut buffer) {
            Ok(Event::Start(e)) => {
                // A child (e.g. text:p with nested spans) makes an otherwise
                // blank cell occupied. Charge the cell only on its first child.
                charge = pending.take().unwrap_or(0);
                match e.local_name().as_ref() {
                    b"table-row" => {
                        let (copies, _) = repetition(&e, b"number-rows-repeated");
                        rows.push(copies);
                    }
                    b"table-cell" | b"covered-table-cell" => {
                        let (columns, occupied) = repetition(&e, b"number-columns-repeated");
                        let cells = columns.saturating_mul(rows.last().copied().unwrap_or(1));
                        if occupied {
                            charge = charge.saturating_add(cells);
                        } else {
                            pending = Some(cells);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::End(e)) => match e.local_name().as_ref() {
                b"table-row" => { rows.pop(); }
                b"table-cell" | b"covered-table-cell" => pending = None,
                _ => {}
            },
            Ok(Event::Text(t)) if !t.iter().all(u8::is_ascii_whitespace) => {
                charge = pending.take().unwrap_or(0);
            }
            Ok(Event::CData(t)) if !t.iter().all(u8::is_ascii_whitespace) => {
                charge = pending.take().unwrap_or(0);
            }
            Ok(Event::GeneralRef(r)) if pending.is_some() => {
                if !r.resolve_char_ref()?.is_some_and(|c| c.is_ascii_whitespace()) {
                    charge = pending.take().unwrap_or(0);
                }
            }
            Ok(Event::Eof) => return Ok(false),
            Err(error) => return Err(error),
            _ => {}
        }
        let Some(left) = remaining.checked_sub(charge) else {
            return Ok(true);
        };
        remaining = left;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn over(xml: &str, budget: u64) -> bool {
        too_many_cells(xml.as_bytes(), budget).unwrap()
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_limits_include_legacy_unified_and_parent_controllers() {
        let read = |p: &std::path::Path| match p.to_str()? {
            "/sys/fs/cgroup/memory/user/memory.limit_in_bytes" => Some(905 * MIB),
            "/sys/fs/cgroup/memory/user/app/memory.limit_in_bytes" => Some(4096 * MIB),
            "/sys/fs/cgroup/slice/memory.max" => Some(2048 * MIB),
            _ => None,
        };
        let legacy = "6:cpu,memory:/user/app";
        let unified = "0::/slice/session";
        assert_eq!(group_limit(legacy, read), Some(905 * MIB));
        assert_eq!(group_limit(unified, read), Some(2048 * MIB));
        assert_eq!(group_limit(&format!("{unified}\n{legacy}"), read), Some(905 * MIB));
        assert_eq!(group_limit("5:cpu:/user/app\n0::/../slice", read), None);
    }

    #[test]
    fn an_interrupted_scan_does_not_admit_a_partial_workbook() {
        use std::io::{self, BufReader, Read};
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::other("read failed"))
            }
        }
        let tail = dense(1001);
        let input = b"<sheet>".as_slice().chain(Broken).chain(tail.as_bytes());
        let result = too_many_cells(BufReader::new(input), 524_288);
        assert!(matches!(result, Err(quick_xml::Error::Io(_))));
    }

    #[test]
    fn equivalent_whitespace_in_empty_tails_costs_nothing() {
        for space in [" ", "&#x20;", "&#9;", "<![CDATA[]]>", "<![CDATA[ \n]]>"] {
            let xml = format!(r#"<table-cell style-name="s" number-columns-repeated="1024">{space}</table-cell>"#);
            assert!(!over(&xml, 0), "{space}");
        }
        assert!(over("<table-cell>&#x37;</table-cell>", 0));
        assert!(over("<table-cell><![CDATA[7]]></table-cell>", 0));
    }

    #[test]
    fn different_memory_sizes_keep_a_floor_without_a_single_global_ceiling() {
        assert_eq!(cell_limit(0), 524_288);
        assert_eq!(cell_limit(905 * MIB), 524_288);
        assert_eq!(cell_limit(1024 * MIB), 524_288);
        assert!(!over(&dense(512), cell_limit(905 * MIB)));
        assert!(over(&dense(1001), cell_limit(905 * MIB)));
        assert!(!over(&dense(1001), cell_limit(2048 * MIB)));
    }

    fn dense(n: u32) -> String {
        format!(r#"<t:table-row t:number-rows-repeated="{n}"><t:table-cell t:number-columns-repeated="1024" o:value="7"><text:p>7</text:p></t:table-cell></t:table-row>"#)
    }

    #[test]
    fn repeated_and_explicit_rows_spend_the_same_workbook_budget() {
        let xml = format!("<s><table>{}</table><table><group>{}</group></table></s>", dense(2), dense(1).repeat(2));
        assert!(!over(&xml, 4096));
        assert!(over(&xml, 4095));
        let rows = format!("<s>{}</s>", dense(1).repeat(513));
        assert!(over(&rows, 524_288));
    }

    #[test]
    fn gaps_and_full_width_styled_blanks_are_free_even_next_to_real_data() {
        let xml = r#"<sheet>
          <table-row number-rows-repeated="1040000">
            <table-cell number-columns-repeated="16384" style-name="blank"/>
          </table-row>
          <table-row number-rows-repeated="1001">
            <table-cell number-columns-repeated="1024"/>
            <table-cell><p><span>right</span></p><p>more</p></table-cell>
          </table-row>
        </sheet>"#;
        assert!(!over(xml, 1001));
        assert!(over(xml, 1000));
    }

    #[test]
    fn typed_cells_formulas_and_covered_cells_need_no_display_text() {
        for key in ["value", "string-value", "boolean-value", "date-value", "time-value", "formula"] {
            let xml = format!(r#"<table-row number-rows-repeated="&#50;"><covered-table-cell number-columns-repeated=" 3 " a:{key}="0"/></table-row>"#);
            assert!(!over(&xml, 6), "{key}");
            assert!(over(&xml, 5), "{key}");
        }
    }

    #[test]
    fn no_repeat_or_product_can_wrap_around() {
        for n in ["4294967296", "18446744073709551616", "-1"] {
            let xml = format!(r#"<table-row number-rows-repeated="{n}"><table-cell number-columns-repeated="4294967296"><p/></table-cell></table-row>"#);
            assert!(over(&xml, 1_000_000));
        }
    }
}
