//! Helpers shared by the integration tests: the library's own test helpers,
//! included by path so both use one copy.

#[allow(dead_code)]
#[path = "../../src/test_support.rs"]
mod test_support;

pub use test_support::{deep_sources, TempProject};
