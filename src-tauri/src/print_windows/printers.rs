//! Native queue discovery. A worker only returns names. It never owns a print request.
use std::mem::size_of;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{GetLastError, ERROR_FILE_NOT_FOUND, ERROR_INSUFFICIENT_BUFFER};
use windows::Win32::Graphics::Printing::{
    EnumPrintersW, GetDefaultPrinterW, PRINTER_ENUM_CONNECTIONS, PRINTER_ENUM_LOCAL,
    PRINTER_INFO_4W,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Queues {
    pub names: Vec<String>,
    pub default: Option<String>,
}

type Reply = Result<Queues, String>;

pub(super) struct Pending {
    deadline: Instant,
    panel: bool,
    result: Mutex<Option<Reply>>,
    ready: Condvar,
}

pub(super) type InFlight = Mutex<Option<Arc<Pending>>>;

pub fn discover(panel: bool) -> Reply {
    static IN_FLIGHT: InFlight = Mutex::new(None);
    query(&IN_FLIGHT, panel, Duration::from_secs(3), move || {
        let names = enumerate()?;
        let default = if panel && !names.is_empty() {
            default_printer()?
        } else {
            None
        };
        Ok(Queues { names, default })
    })
}

const TIMEOUT: &str = "Printer lookup timed out";

impl Pending {
    fn wait(&self, deadline: Instant) -> Result<(), String> {
        let until = deadline.min(self.deadline);
        let reply = self.result.lock().unwrap();
        let remaining = until.saturating_duration_since(Instant::now());
        let (reply, _) = self
            .ready
            .wait_timeout_while(reply, remaining, |result| result.is_none())
            .unwrap();
        if reply.is_none() || Instant::now() >= until {
            return Err(TIMEOUT.into());
        }
        Ok(())
    }
}

// A blocked spooler owns the slot until it actually returns. Only panels
// share results. Waiting for the slot and reading use one caller budget.
pub(super) fn query(
    running: &'static InFlight,
    panel: bool,
    limit: Duration,
    read: impl FnOnce() -> Reply + Send + 'static,
) -> Reply {
    let deadline = Instant::now() + limit;
    let pending = loop {
        let mut slot = running.lock().unwrap();
        if Instant::now() >= deadline {
            return Err(TIMEOUT.into());
        }
        if let Some(active) = slot.as_ref() {
            if panel && active.panel {
                break Arc::clone(active);
            }
            if Instant::now() >= active.deadline {
                return Err("Printer lookup already in progress".into());
            }
            let active = Arc::clone(active);
            drop(slot);
            // Even a failed enumeration frees the slot for a fresh lookup.
            active.wait(deadline)?;
            continue;
        }
        let pending = Arc::new(Pending {
            deadline,
            panel,
            result: Mutex::new(None),
            ready: Condvar::new(),
        });
        let worker = Arc::clone(&pending);
        std::thread::Builder::new()
            .name("printer-list".into())
            .spawn(move || {
                let reply = if Instant::now() < worker.deadline {
                    read()
                } else {
                    Err(TIMEOUT.into())
                };
                *running.lock().unwrap() = None;
                *worker.result.lock().unwrap() = Some(reply);
                worker.ready.notify_all();
            })
            .map_err(|e| e.to_string())?;
        *slot = Some(Arc::clone(&pending));
        break pending;
    };
    pending.wait(deadline)?;
    let reply = pending.result.lock().unwrap();
    if Instant::now() >= deadline.min(pending.deadline) {
        return Err(TIMEOUT.into());
    }
    reply.clone().ok_or_else(|| TIMEOUT.to_string())?
}

fn enumerate() -> Result<Vec<String>, String> {
    const FLAGS: u32 = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
    // Start with room for a typical list. A changed queue count can require a retry.
    let mut length = 4096usize;
    for _ in 0..3 {
        let mut storage = vec![0usize; length.div_ceil(size_of::<usize>())];
        // The Win32 byte buffer starts with a pointer-aligned PRINTER_INFO_4W array.
        let buffer = unsafe { std::slice::from_raw_parts_mut(storage.as_mut_ptr().cast(), length) };
        let mut needed = 0;
        let mut count = 0;
        let result = unsafe {
            EnumPrintersW(
                FLAGS,
                PCWSTR::null(),
                4,
                Some(buffer),
                &mut needed,
                &mut count,
            )
        };
        match result {
            Ok(()) => return queue_names(buffer, count as usize),
            Err(e) if e.code() == ERROR_INSUFFICIENT_BUFFER.to_hresult() => {
                if needed as usize <= length || needed > 16 * 1024 * 1024 {
                    return Err("Invalid printer list size".into());
                }
                length = needed as usize;
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("Printer list changed during lookup".into())
}

pub(super) fn queue_names(buffer: &[u8], count: usize) -> Result<Vec<String>, String> {
    let size = size_of::<PRINTER_INFO_4W>();
    if count > buffer.len() / size {
        return Err("Invalid printer count".into());
    }
    let mut names = Vec::with_capacity(count);
    for record in buffer.chunks_exact(size).take(count) {
        // Read one complete header. Treat its pointer as an offset into the same
        // buffer so an invalid address or missing terminator cannot escape it.
        let entry = unsafe { record.as_ptr().cast::<PRINTER_INFO_4W>().read_unaligned() };
        let address = entry.pPrinterName.0 as usize;
        let offset = address
            .checked_sub(buffer.as_ptr() as usize)
            .ok_or("Invalid printer address")?;
        if offset < count * size || offset >= buffer.len() || offset % 2 != 0 {
            return Err("Invalid printer address".into());
        }
        let mut units = Vec::new();
        for pair in buffer[offset..].chunks_exact(2) {
            let unit = u16::from_ne_bytes([pair[0], pair[1]]);
            units.push(unit);
            if unit == 0 {
                break;
            }
        }
        names.push(decode_name(&units)?);
    }
    Ok(names)
}

fn decode_name(units: &[u16]) -> Result<String, String> {
    match units.iter().position(|&unit| unit == 0) {
        None | Some(0) => Err("Missing printer name".into()),
        Some(end) => String::from_utf16(&units[..end]).map_err(|e| e.to_string()),
    }
}

fn default_printer() -> Result<Option<String>, String> {
    let mut length = 256;
    for _ in 0..3 {
        let mut buffer = vec![0u16; length as usize];
        if unsafe { GetDefaultPrinterW(Some(PWSTR(buffer.as_mut_ptr())), &mut length) }.as_bool() {
            return decode_name(&buffer).map(Some);
        }
        let error = unsafe { GetLastError() };
        if error == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        if error != ERROR_INSUFFICIENT_BUFFER || length as usize <= buffer.len() || length > 32768 {
            return Err(format!(
                "Could not get default printer (Windows {})",
                error.0
            ));
        }
    }
    Err("Default printer changed during lookup".into())
}
