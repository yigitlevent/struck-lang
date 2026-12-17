pub mod ast;
pub mod cli;
pub mod diagnostic;
pub mod disjoint;
pub mod driver;
pub mod effect;
mod effects;
pub mod ffi;
pub mod format;
pub mod integer;
mod interp;
pub mod ir;
pub mod jsonrpc;
pub mod layout;
pub mod lexer;
pub mod llvm;
pub mod lower;
pub mod lsp;
pub mod manifest;
pub mod native;
pub mod opt;
mod ownership;
pub mod parser;
pub mod project;
pub mod resolver;
pub mod runtime;
pub mod safety;
pub mod sai;
pub mod semantic;
pub mod source;
pub mod stage;
pub mod target;
pub mod typecheck;
pub mod verify;

#[cfg(test)]
mod test_support;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
