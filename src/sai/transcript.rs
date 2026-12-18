//! Transcripts of SAI sessions, which the stage harness replays on both
//! compilers (04 §11.01.01). A transcript is JSON lines: `{"files": {…}}`
//! writes the project's files afresh, each path to its text, and
//! `{"method": …, "params": …}` is a request. `{root}` in a request stands
//! for the project's folder.

#[cfg(test)]
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use serde_json::{json, Value};

use super::{Sai, SaiCallError};

/// The responses to the transcript at `path`, replayed by one session on a
/// fresh folder of its own: `== <method>`, then the response as JSON, with
/// the folder written `{root}`, the keys that hash the compiler or the
/// time (`snapshot`, `compiler_version`) left out, and each continuation's
/// fingerprint, which hashes the folder's path, written `{fingerprint}`.
pub fn replay(path: &Path) -> String {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) => return format!("error {error}\n"),
    };
    let folder = std::env::temp_dir().join(format!(
        "struck-sai-replay-{}-{}",
        std::process::id(),
        fnv(&path.to_string_lossy())
    ));
    let root = folder.to_string_lossy().into_owned();
    let sai = Sai::new(&folder);
    let mut out = String::new();
    for line in text.lines() {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            writeln!(out, "error a line that isn't JSON").unwrap();
            continue;
        };
        if let Some(files) = entry.get("files").and_then(Value::as_object) {
            let _ = std::fs::remove_dir_all(&folder);
            for (file, contents) in files {
                let target = folder.join(file);
                if let Some(parent) = target.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = std::fs::write(target, contents.as_str().unwrap_or_default());
            }
            continue;
        }
        let method = entry["method"].as_str().unwrap_or_default();
        let params = serde_json::to_string(&entry["params"])
            .unwrap_or_default()
            .replace("{root}", &root.replace('\\', "\\\\"));
        let params = serde_json::from_str(&params).unwrap_or(Value::Null);
        let response = match sai.dispatch(method, params) {
            Ok(result) => json!({ "result": result }),
            Err(SaiCallError::MethodNotFound) => json!({ "error": "method not found" }),
            Err(SaiCallError::InvalidParams(why)) => json!({ "error": { "invalid_params": why } }),
            Err(SaiCallError::Operation(error)) => {
                json!({ "error": { "sai_code": error.sai_code, "details": error.details } })
            }
            Err(SaiCallError::Internal(why)) => json!({ "error": { "internal": why } }),
        };
        let response =
            without_fingerprints(&without_keys(response).to_string()).replace(&root, "{root}");
        writeln!(out, "== {method}\n{response}").unwrap();
    }
    let _ = std::fs::remove_dir_all(&folder);
    out
}

/// The FNV-1a hash of `text`, which names a replay's folder.
fn fnv(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// `text` with each continuation's fingerprint written `{fingerprint}`: a
/// continuation is JSON in hexadecimal, so the 32 digits that follow
/// `"fingerprint":"` are 64 there.
fn without_fingerprints(text: &str) -> String {
    const KEY: &str = "2266696e6765727072696e74223a22";
    let mut parts = text.split(KEY);
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        out.push_str(KEY);
        out.push_str("{fingerprint}");
        out.push_str(part.get(64..).unwrap_or_default());
    }
    out
}

/// `value` without the keys `snapshot` and `compiler_version`, at any
/// depth.
fn without_keys(value: Value) -> Value {
    match value {
        Value::Object(fields) => Value::Object(
            fields
                .into_iter()
                .filter(|(key, _)| key != "snapshot" && key != "compiler_version")
                .map(|(key, value)| (key, without_keys(value)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.into_iter().map(without_keys).collect()),
        other => other,
    }
}

/// The project's files under `root` as a transcript's `files` entry: every
/// text file outside a folder whose name starts with `.`.
#[cfg(test)]
pub(crate) fn files_of(root: &Path) -> BTreeMap<String, String> {
    let mut files = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(folder) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let hidden = entry.file_name().to_string_lossy().starts_with('.');
            if hidden {
                continue;
            }
            if path.is_dir() {
                pending.push(path);
            } else if let (Ok(text), Ok(relative)) =
                (std::fs::read_to_string(&path), path.strip_prefix(root))
            {
                files.insert(relative.to_string_lossy().replace('\\', "/"), text);
            }
        }
    }
    files
}

/// When `STRUCK_SAI_RECORD` names a folder, appends the request a test
/// sends to `<folder>/<test name>.jsonl`, after the project's files when
/// they changed since the test's last request.
#[cfg(test)]
pub(crate) fn record(root: &Path, method: &str, params: &Value) {
    use std::cell::RefCell;
    use std::io::Write as _;
    thread_local! {
        static LAST: RefCell<Option<BTreeMap<String, String>>> = const { RefCell::new(None) };
    }
    let Ok(folder) = std::env::var("STRUCK_SAI_RECORD") else {
        return;
    };
    // A thread a test starts has no name: only the test's own requests
    // are recorded.
    let Some(name) = std::thread::current()
        .name()
        .map(|name| name.replace("::", "-"))
    else {
        return;
    };
    let files = files_of(root);
    let mut lines = String::new();
    LAST.with(|last| {
        let mut last = last.borrow_mut();
        if last.as_ref() != Some(&files) {
            lines.push_str(&json!({ "files": files }).to_string());
            lines.push('\n');
            *last = Some(files);
        }
    });
    let request = json!({ "method": method, "params": params })
        .to_string()
        .replace(&root.to_string_lossy().replace('\\', "\\\\"), "{root}");
    lines.push_str(&request);
    lines.push('\n');
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(Path::new(&folder).join(format!("{name}.jsonl")))
    {
        let _ = file.write_all(lines.as_bytes());
    }
}
