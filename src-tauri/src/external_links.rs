// Hyperlinks in a document reach the WebView as window.open(url) from the
// editor (web-apps DocumentHolderExt onHyperlinkClick). Without a handler the
// WebView drops the request on every platform, so the link does nothing.
// Here the request never becomes a window: http, https and mailto go to the
// system's default program and everything else is dropped.

const EXTERNAL_SCHEMES: [&str; 3] = ["http", "https", "mailto"];

// Exact, lowercase scheme as the WebView hands the URL over, so a value with a
// leading space or an unexpected spelling is refused rather than repaired.
pub fn is_external_link(url: &str) -> bool {
    let Some((scheme, _)) = url.split_once(':') else {
        return false;
    };
    if !EXTERNAL_SCHEMES.contains(&scheme) {
        return false;
    }
    url::Url::parse(url).is_ok()
}

// Windows keeps the shell plugin: its launcher leaves nothing to collect.
#[cfg(windows)]
#[allow(deprecated)]
fn open_in_system(url: &str) {
    // From Rust the shell plugin opens without a scope and the WebView gets no
    // shell permission (see capability_tests in main.rs).
    if let Err(e) = tauri_plugin_shell::open::open(None, url, None) {
        crate::log_startup(&format!("ERROR: open link: {e}"));
    }
}

// The plugin's launcher forks twice and drops the child it spawned, which is
// left as a zombie until the app ends. Here the launcher is the child, and a
// thread waits for it.
#[cfg(target_os = "macos")]
const LAUNCHERS: &[(&str, &[&str])] = &[("/usr/bin/open", &[])];

#[cfg(not(any(windows, target_os = "macos")))]
const LAUNCHERS: &[(&str, &[&str])] = &[
    ("xdg-open", &[]),
    ("gio", &["open"]),
    ("gnome-open", &[]),
    ("kde-open", &[]),
];

#[cfg(not(windows))]
fn spawn_reaped(program: &str, args: &[&str], url: &str) -> std::io::Result<u32> {
    use std::process::{Command, Stdio};
    let mut child = Command::new(program)
        .args(args)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let pid = child.id();
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(pid)
}

#[cfg(not(windows))]
fn open_in_system(url: &str) {
    let mut last_error = None;
    for (program, args) in LAUNCHERS {
        match spawn_reaped(program, args, url) {
            Ok(_) => return,
            Err(e) => last_error = Some(e),
        }
    }
    if let Some(e) = last_error {
        crate::log_startup(&format!("ERROR: open link: {e}"));
    }
}

pub fn handle_new_window<R: tauri::Runtime>(
    url: tauri::Url,
    _features: tauri::webview::NewWindowFeatures,
) -> tauri::webview::NewWindowResponse<R> {
    if is_external_link(url.as_str()) {
        open_in_system(url.as_str());
    }
    tauri::webview::NewWindowResponse::Deny
}

#[cfg(test)]
mod tests {
    use super::is_external_link;

    #[test]
    fn opens_web_and_mail_links() {
        assert!(is_external_link("https://example.com/"));
        assert!(is_external_link("http://example.com/a?b=c"));
        assert!(is_external_link("mailto:someone@example.com"));
        assert!(is_external_link("mailto:someone@example.com?subject=Hi%20there"));
    }

    #[test]
    fn refuses_other_schemes() {
        assert!(!is_external_link("file:///etc/passwd"));
        assert!(!is_external_link("javascript:alert(1)"));
        assert!(!is_external_link("ftp://example.com/"));
        assert!(!is_external_link("smb://server/share"));
        assert!(!is_external_link("tauri://localhost/index.html"));
    }

    #[test]
    fn refuses_empty_and_malformed() {
        assert!(!is_external_link(""));
        assert!(!is_external_link("mailto"));
        assert!(!is_external_link("https://"));
    }

    #[test]
    fn refuses_uppercase_and_spaces() {
        assert!(!is_external_link("HTTPS://example.com/"));
        assert!(!is_external_link("MailTo:someone@example.com"));
        assert!(!is_external_link(" https://example.com/"));
        assert!(!is_external_link("mailto :someone@example.com"));
    }

    #[cfg(unix)]
    #[test]
    fn launcher_is_collected_after_it_ends() {
        let pid = super::spawn_reaped("true", &[], "https://example.com/").unwrap();
        // kill(pid, 0) still succeeds on a zombie and fails once it is gone.
        let gone = (0..100).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(50));
            unsafe { libc::kill(pid as i32, 0) == -1 }
        });
        assert!(gone, "launcher {pid} was not collected");
    }
}
