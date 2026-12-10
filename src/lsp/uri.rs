//! `file:` URIs, which LSP names documents by, to paths and back.

use std::path::{Path, PathBuf};

/// The path of a `file:` URI, percent-decoded; `None` for another scheme
/// (an unsaved `untitled:` buffer) or a URI with a host.
pub fn file_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    if !rest.starts_with('/') {
        return None;
    }
    let bytes = rest.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).ok()?;
            decoded.push(u8::from_str_radix(hex, 16).ok()?);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    let text = String::from_utf8(decoded).ok()?;
    // `file:///C:/x` on Windows: the drive letter follows the slash.
    #[cfg(windows)]
    let text = text.strip_prefix('/').unwrap_or(&text).to_owned();
    Some(PathBuf::from(text))
}

/// The `file:` URI of `path`, escaping every byte but unreserved characters
/// and `/`, as VS Code does.
pub fn file_uri(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let mut uri = String::from("file://");
    if !text.starts_with('/') {
        uri.push('/');
    }
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            uri.push(char::from(byte));
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri
}
