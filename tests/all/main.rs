//! Every integration test, in one binary: each file of `tests/` would
//! otherwise be a binary of its own that links the whole library.

mod cli;
mod comments;
mod common;
mod conformance;
mod docs;
mod jsonrpc_stdio;
mod layering;
