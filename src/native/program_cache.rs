//! The programs tests build, kept by what was built: the same LLVM text,
//! options, link files and runtime object give the same executable, so a
//! test that builds a program another run built takes the kept copy and
//! skips `clang`. `STRUCK_NO_CACHE=1` builds every program.

use std::path::{Path, PathBuf};

use super::runtime_object::{clang_version, Fnv};
use super::{BuildOptions, NativeError};

/// One build's key: its full text, kept beside the program so that a hash
/// collision can never serve another program.
pub(super) struct Key {
    text: String,
    stem: PathBuf,
}

impl Key {
    /// The key of building `ir` with `options` and the runtime object
    /// `runtime`, or `None` when the cache is off or a link file can't be
    /// read.
    pub(super) fn new(ir: &str, options: &BuildOptions, runtime: &Path) -> Option<Self> {
        if std::env::var_os("STRUCK_NO_CACHE").is_some() {
            return None;
        }
        let mut text = format!(
            "{}\n{:?} {} {} {:?} {} {}\n{}\n{:?}\n",
            clang_version(),
            options.optimize,
            options.debug_info,
            options.target.triple,
            options.output,
            options.standalone,
            options.thread_sanitizer,
            runtime.display(),
            options.link.libraries,
        );
        for file in &options.link.files {
            text.push_str(&file.display().to_string());
            text.push('\n');
            text.push_str(&std::fs::read_to_string(file).ok()?);
            text.push('\n');
        }
        text.push_str(ir);
        let mut hash = Fnv::default();
        hash.add(text.as_bytes());
        let stem = folder().join(format!("program-{:016x}", hash.0));
        Some(Self { text, stem })
    }

    /// Copies the kept program to `out`, if there is one for this key. A
    /// `cp` process writes it, as `clang` would: a file this process held
    /// open for writing could reach a child another thread starts at that
    /// moment, and running the program then fails as busy.
    pub(super) fn take(&self, out: &Path) -> bool {
        let same = std::fs::read_to_string(self.stem.with_extension("key"))
            .is_ok_and(|kept| kept == self.text);
        same && std::process::Command::new("cp")
            .arg(self.stem.with_extension("bin"))
            .arg(out)
            .status()
            .is_ok_and(|status| status.success())
    }

    /// Keeps `out`, the program just built for this key. A failure to keep
    /// it only costs the next run a build.
    pub(super) fn keep(&self, out: &Path) -> Result<(), NativeError> {
        let folder = folder();
        std::fs::create_dir_all(&folder).map_err(|error| {
            NativeError::Tool(format!("couldn't make {}: {error}", folder.display()))
        })?;
        // Written under names of this process, then renamed: a process that
        // reads the key at once sees the old pair or the new one.
        let unique = format!("{}-{:?}", std::process::id(), std::thread::current().id());
        let partial = |extension: &str| {
            self.stem
                .with_extension(format!("{extension}.{unique}.partial").replace(['(', ')'], ""))
        };
        let (bin, key) = (partial("bin"), partial("key"));
        if std::fs::copy(out, &bin).is_ok()
            && std::fs::rename(&bin, self.stem.with_extension("bin")).is_ok()
            && std::fs::write(&key, &self.text).is_ok()
        {
            let _ = std::fs::rename(&key, self.stem.with_extension("key"));
        }
        let _ = std::fs::remove_file(&bin);
        let _ = std::fs::remove_file(&key);
        Ok(())
    }
}

/// Next to the test binary, beside the runtime objects.
fn folder() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .unwrap_or_else(std::env::temp_dir)
        .join("struck-programs")
}
