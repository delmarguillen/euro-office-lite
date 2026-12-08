// Whether the app runs as a Microsoft Store (MSIX) package, and the folders
// Windows gives that package. The same executable ships in the installer,
// where every function here answers "not packaged".

use std::path::{Path, PathBuf};

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentPackageFamilyName(length: *mut u32, family_name: *mut u16) -> i32;
}

#[cfg(windows)]
const ERROR_SUCCESS: i32 = 0;
// What the length query returns for a packaged process; one without a package
// gets APPMODEL_ERROR_NO_PACKAGE (15700).
#[cfg(windows)]
const ERROR_INSUFFICIENT_BUFFER: i32 = 122;

// The family name of the package the process runs in, such as
// "Publisher.EOLite_abcdefghjkmnp". None outside a package.
pub fn package_family_name() -> Option<&'static str> {
    static FAMILY_NAME: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    FAMILY_NAME.get_or_init(query_family_name).as_deref()
}

pub fn is_packaged() -> bool {
    package_family_name().is_some()
}

#[cfg(windows)]
fn query_family_name() -> Option<String> {
    let mut length: u32 = 0;
    let probe = unsafe { GetCurrentPackageFamilyName(&mut length, std::ptr::null_mut()) };
    if probe != ERROR_INSUFFICIENT_BUFFER || length == 0 {
        return None;
    }
    let mut buffer = vec![0u16; length as usize];
    let status = unsafe { GetCurrentPackageFamilyName(&mut length, buffer.as_mut_ptr()) };
    if status != ERROR_SUCCESS {
        return None;
    }
    family_name_from_wide(&buffer)
}

#[cfg(not(windows))]
fn query_family_name() -> Option<String> {
    None
}

// The text before the terminating NUL. None when it is empty.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn family_name_from_wide(buffer: &[u16]) -> Option<String> {
    let end = buffer.iter().position(|&unit| unit == 0).unwrap_or(buffer.len());
    let name = String::from_utf16(&buffer[..end]).ok()?;
    if name.is_empty() {
        return None;
    }
    Some(name)
}

// The identifier the packaged app keeps its data under, so its folders are
// never the installer version's.
pub fn store_identifier(identifier: &str) -> String {
    format!("{identifier}.store")
}

// The package's own temporary folder. A real path: a program outside the
// package, such as the PDF viewer, opens the same file under it.
pub fn temp_state_dir() -> Option<PathBuf> {
    let family_name = package_family_name()?;
    let local_app_data = std::env::var_os("LOCALAPPDATA")?;
    Some(temp_state_path(Path::new(&local_app_data), family_name))
}

fn temp_state_path(local_app_data: &Path, family_name: &str) -> PathBuf {
    local_app_data
        .join("Packages")
        .join(family_name)
        .join("TempState")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    #[test]
    fn the_family_name_ends_at_the_nul() {
        let mut buffer = wide("Publisher.EOLite_abcdefghjkmnp");
        buffer.extend([0, 0x41, 0x42]);

        assert_eq!(
            family_name_from_wide(&buffer).as_deref(),
            Some("Publisher.EOLite_abcdefghjkmnp")
        );
    }

    #[test]
    fn an_empty_or_broken_family_name_is_none() {
        assert_eq!(family_name_from_wide(&[]), None);
        assert_eq!(family_name_from_wide(&[0, 0x41]), None);
        // A lone surrogate is not UTF-16 text.
        assert_eq!(family_name_from_wide(&[0xD800, 0]), None);
    }

    #[test]
    fn the_store_identifier_extends_the_installer_one() {
        assert_eq!(store_identifier("org.euro-office.lite"), "org.euro-office.lite.store");
    }

    #[test]
    fn the_temp_state_folder_is_under_the_package() {
        let path = temp_state_path(Path::new("base"), "Publisher.EOLite_abc");

        assert_eq!(
            path,
            Path::new("base").join("Packages").join("Publisher.EOLite_abc").join("TempState")
        );
    }

    // The tests never run inside a package.
    #[test]
    fn a_plain_process_is_not_packaged() {
        assert!(!is_packaged());
        assert_eq!(temp_state_dir(), None);
    }
}
