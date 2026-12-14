//! The C runtime compiled once and kept (04 §11.02.03 "Emission and
//! output"): every program links the same object for the same runtime text,
//! `clang` and flags, so the runtime is compiled once per cache, not once
//! per build.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};

use super::NativeError;

/// The FNV-1a hash of a list of byte strings, each prefixed by its length:
/// stable across runs and Rust versions, for cache keys.
pub struct Fnv(pub u64);

impl Default for Fnv {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl Fnv {
    pub fn add(&mut self, bytes: &[u8]) {
        for byte in (bytes.len() as u64).to_le_bytes().iter().chain(bytes) {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
    }
}

/// `clang`'s version line, read once per process: a new `clang` compiles
/// the runtime again.
pub fn clang_version() -> &'static str {
    static VERSION: OnceLock<String> = OnceLock::new();
    VERSION.get_or_init(|| {
        Command::new("clang")
            .arg("--version")
            .output()
            .ok()
            .and_then(|output| {
                String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .next()
                    .map(str::to_owned)
            })
            .unwrap_or_default()
    })
}

/// Where the runtime objects are kept: next to the test binary in tests,
/// else the `runtime` folder of the per-user cache.
fn cache_folder() -> PathBuf {
    if cfg!(test) {
        if let Some(folder) = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf))
        {
            return folder.join("struck-runtime");
        }
    }
    crate::project::packages::user_cache().join("runtime")
}

/// The object of the runtime `text` compiled with `flags`, from the cache
/// when it is there, else compiled into it; and whether this call compiled
/// it. Builds in one process that ask for the same object wait for one
/// compile.
pub fn runtime_object(text: &str, flags: &[String]) -> Result<(PathBuf, bool), NativeError> {
    let mut hash = Fnv::default();
    hash.add(text.as_bytes());
    hash.add(clang_version().as_bytes());
    for flag in flags {
        hash.add(flag.as_bytes());
    }
    let folder = cache_folder();
    let object = folder.join(format!("struck_rt-{:016x}.o", hash.0));
    // One lock per key: builds of other flags compile at the same time.
    static LOCKS: OnceLock<Mutex<BTreeMap<u64, std::sync::Arc<Mutex<()>>>>> = OnceLock::new();
    let lock = LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(hash.0)
        .or_default()
        .clone();
    let _held = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if object.is_file() {
        return Ok((object, false));
    }
    std::fs::create_dir_all(&folder).map_err(|error| {
        NativeError::Tool(format!("couldn't make {}: {error}", folder.display()))
    })?;
    // Compiled under a name of this process, then renamed: another process
    // compiling the same object at once never sees half of it.
    let unique = format!("{}-{:016x}", std::process::id(), hash.0);
    let source = folder.join(format!("struck_rt-{unique}.c"));
    let partial = folder.join(format!("struck_rt-{unique}.o.partial"));
    super::write(&source, text)?;
    let output = Command::new("clang")
        .arg("-c")
        .args(flags)
        .arg("-o")
        .arg(&partial)
        .arg(&source)
        .output();
    let _ = std::fs::remove_file(&source);
    let output = output.map_err(|error| {
        NativeError::Tool(format!(
            "couldn't run `clang` ({error}); install clang and put it on PATH"
        ))
    })?;
    if !output.status.success() {
        let _ = std::fs::remove_file(&partial);
        return Err(NativeError::Tool(format!(
            "compiling the runtime with {flags:?} failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    std::fs::rename(&partial, &object).map_err(|error| {
        NativeError::Tool(format!("couldn't keep {}: {error}", object.display()))
    })?;
    Ok((object, true))
}
