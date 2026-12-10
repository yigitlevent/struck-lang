//! The target table (04 §12.01): every target-dependent
//! fact layout, the ABI checks and the backend read. Adding a target is a
//! new entry here plus its ABI fixtures. The LLVM backend emits 64-bit code
//! (lengths and `usize` are `i64`), so an entry with another pointer width
//! also needs backend work; every §12.01 target is 64-bit.

/// One target's layout and ABI facts.
#[derive(Debug, Eq, PartialEq)]
pub struct Target {
    /// The LLVM target triple, also the name `layout.inspect` takes.
    pub triple: &'static str,
    /// The size and alignment of a pointer, `usize` and `isize`, in bytes.
    pub pointer_size: u64,
    /// The largest alignment a type may request with `@align(N)`.
    pub max_alignment: u64,
    /// The alignment of `i128` and `u128`.
    pub int128_alignment: u64,
    /// The `extern "…"` ABIs with a C mapping on this target.
    pub c_abis: &'static [&'static str],
}

/// Every supported target; the first is the default.
pub static TARGETS: &[Target] = &[Target {
    // SysV AMD64: 64-bit pointers, little-endian.
    triple: "x86_64-unknown-linux-gnu",
    pointer_size: 8,
    max_alignment: 16,
    int128_alignment: 16,
    c_abis: &["C"],
}];

/// The entry for `triple`, if the table has one.
pub fn target(triple: &str) -> Option<&'static Target> {
    TARGETS.iter().find(|target| target.triple == triple)
}

/// The target a build or check uses when none is named.
pub fn default_target() -> &'static Target {
    &TARGETS[0]
}

/// The triples of the table, for a diagnostic listing them.
pub fn supported_triples() -> Vec<&'static str> {
    TARGETS.iter().map(|target| target.triple).collect()
}
