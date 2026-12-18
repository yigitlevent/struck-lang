//! Helpers shared by the integration tests: the library's own test helpers,
//! included by path so both use one copy.

#[allow(dead_code)]
#[path = "../../../src/test_support/mod.rs"]
mod test_support;

#[allow(unused_imports)]
pub use test_support::{copy_tree, deep_sources, for_each_fixture, TempProject};

/// The `struck` binary the command-line tests run: `STRUCK_CLI_BINARY`
/// when set, so the same tests can pin the compiler written in Struck.
#[allow(dead_code)]
pub fn struck_binary() -> std::path::PathBuf {
    std::env::var_os("STRUCK_CLI_BINARY")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| env!("CARGO_BIN_EXE_struck").into())
}
