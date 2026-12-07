// Windows shows the app in the WebView2 runtime. Windows 11 always has it; a
// Windows 10 that lacks it gets a message and the download instead of a
// window that never appears.

#[cfg(windows)]
#[link(name = "user32")]
extern "system" {
    fn MessageBoxW(
        owner: *mut std::ffi::c_void,
        text: *const u16,
        caption: *const u16,
        kind: u32,
    ) -> i32;
}

#[cfg(windows)]
const MB_OKCANCEL: u32 = 0x1;
#[cfg(windows)]
const MB_ICONERROR: u32 = 0x10;
#[cfg(windows)]
const IDOK: i32 = 1;

// Microsoft's Evergreen bootstrapper, the installer the NSIS setup also uses.
const DOWNLOAD_URL: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";
const CAPTION: &str = "Euro-Office Lite";
const MESSAGE: &str = "Euro-Office Lite needs the Microsoft Edge WebView2 Runtime, \
which is not installed on this computer.\n\n\
Press OK to download it from Microsoft, install it and start Euro-Office Lite again.";

// Text as the NUL-terminated UTF-16 the Windows API takes.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

// Asks whether to open the download. True when the user accepts.
#[cfg(windows)]
fn offer_download() -> bool {
    let text = wide(MESSAGE);
    let caption = wide(CAPTION);
    let pressed = unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            caption.as_ptr(),
            MB_OKCANCEL | MB_ICONERROR,
        )
    };
    pressed == IDOK
}

// explorer hands the URL to the default browser without a shell reading it.
#[cfg(windows)]
fn open_download() -> std::io::Result<()> {
    std::process::Command::new("explorer.exe")
        .arg(DOWNLOAD_URL)
        .spawn()
        .map(|_| ())
}

// Tells the user the runtime is missing and offers its download. The caller
// exits afterwards: without the runtime no window can be created.
#[cfg(windows)]
pub fn report_missing(log: &dyn Fn(&str)) {
    if !offer_download() {
        return;
    }
    if let Err(e) = open_download() {
        log(&format!("ERROR: WebView2 download not opened: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_for_windows_ends_in_one_nul() {
        assert_eq!(wide("OK"), vec![0x4F, 0x4B, 0]);
        assert_eq!(wide(""), vec![0]);
    }

    #[test]
    fn the_download_is_microsofts_over_https() {
        assert!(DOWNLOAD_URL.starts_with("https://go.microsoft.com/"));
        assert!(MESSAGE.contains("WebView2"));
        assert!(!CAPTION.is_empty());
    }
}
