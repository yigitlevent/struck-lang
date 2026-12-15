//! A project's tests as one native program (05 §13.08): it runs the test
//! whose index `STRUCK_TEST` holds, so each test runs in a child process
//! of its own and a panic or a crash ends only that test.

use std::path::{Path, PathBuf};
use std::process::Command;

use super::{compile, locator, prepare_tests, BuildOptions, Link, NativeError, NativeRun, Scratch};
use crate::driver::CheckedProject;
use crate::resolver::SymbolKey;

/// A built test program, in a scratch folder removed when it is dropped.
pub struct TestProgram {
    _folder: Scratch,
    exe: PathBuf,
}

impl TestProgram {
    /// Builds `tests`, functions of `checked`'s test modules, into one
    /// program at `-O1`, linking `link`'s files and libraries.
    pub fn build(
        checked: &CheckedProject,
        tests: &[SymbolKey],
        link: &Link,
    ) -> Result<Self, NativeError> {
        let program = prepare_tests(checked, tests)?;
        let locate = locator(checked, &program.module.files);
        let ir = crate::llvm::emit_tests(
            &program.module,
            &program.tests,
            &locate,
            crate::layout::default_target(),
        )
        .map_err(NativeError::Emit)?;
        let folder = Scratch::new()?;
        let exe = folder.path().join("tests");
        let options = BuildOptions {
            optimize: "-O1".to_owned(),
            link: link.clone(),
            ..BuildOptions::default()
        };
        compile(&ir, &program.imports, &options, &exe)?;
        Ok(TestProgram {
            _folder: folder,
            exe,
        })
    }

    /// Runs test `index`, the order [`TestProgram::build`] was given, in
    /// the folder `root` with the caller's environment; with the signal
    /// that stopped it, if one did.
    pub fn run(&self, index: usize, root: &Path) -> Result<(NativeRun, Option<i32>), NativeError> {
        let output = Command::new(&self.exe)
            .current_dir(root)
            .env("STRUCK_TEST", index.to_string())
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|error| {
                NativeError::Tool(format!("couldn't run {}: {error}", self.exe.display()))
            })?;
        #[cfg(unix)]
        let signal = std::os::unix::process::ExitStatusExt::signal(&output.status);
        #[cfg(not(unix))]
        let signal = None;
        let run = NativeRun {
            status: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            changed_files: Vec::new(),
        };
        Ok((run, signal))
    }
}
