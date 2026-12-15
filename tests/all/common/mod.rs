//! Helpers shared by the integration tests: the library's own test helpers,
//! included by path so both use one copy.

#[allow(dead_code)]
#[path = "../../../src/test_support/mod.rs"]
mod test_support;

#[allow(unused_imports)]
pub use test_support::{copy_tree, deep_sources, for_each_fixture, TempProject};
