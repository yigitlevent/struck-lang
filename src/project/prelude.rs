//! The prelude: the start of the `core` layer, compiled into the binary.
//!
//! Every project loads it as if it were one more `types/*.srd` file, after
//! the project's own modules. Its module is `core` and SAI reports its
//! declarations at the virtual path [`PRELUDE_PATH`], never a file on disk.

use super::{ModuleKind, ModuleSource, Project};
use crate::source::SourceFile;
#[cfg(test)]
use std::path::Path;

/// The path the prelude's declarations are reported at.
pub const PRELUDE_PATH: &str = "<core>/prelude.srd";

/// The path the prelude's method bodies are reported at.
pub const PRELUDE_CODE_PATH: &str = "<core>/prelude.sr";

/// The prelude's module path.
pub const PRELUDE_MODULE: &str = "core";

/// Names the prelude declares or will declare ([06 syntax] rule 7). A project
/// type with one of these names is an error. `Fn` and the bound `T: Copy`
/// are compiler-known.
pub const PRELUDE_NAMES: &[&str] = &[
    "Option",
    "Result",
    "Vec",
    "Box",
    "Allocator",
    "Global",
    "Arena",
    "AllocError",
    "String",
    "Array",
    "Slice",
    "Table",
    "Row",
    "RowMut",
    "Handle",
    "Sequence",
    "Copy",
    "Send",
    "Sync",
    "Clone",
    "From",
    "Show",
    "Ord",
    "Fn",
    "Ordering",
    "ByteOrder",
    "Eq",
    "Add",
    "Sub",
    "Mul",
    "Div",
    "Rem",
    "Neg",
    "Not",
    "AddAssign",
    "SubAssign",
    "MulAssign",
    "DivAssign",
    "RemAssign",
    "BitAnd",
    "BitOr",
    "BitXor",
    "Shl",
    "Shr",
    "BitAndAssign",
    "BitOrAssign",
    "BitXorAssign",
    "ShlAssign",
    "ShrAssign",
    "Rotate",
    "Index",
    "IndexMut",
    "WrappingArithmetic",
    "SaturatingArithmetic",
    "CheckedArithmetic",
    "Float",
    "Integer",
    "Wrapping",
    "Saturating",
    "Reverse",
    "Deque",
    "PriorityQueue",
    "BitSet",
    "Checked",
    "Number",
    "Sum",
    "Pointer",
    "PointerMut",
    "Asset",
    "Reader",
    "Writer",
    "ByteReader",
    "BufferedReader",
    "BufferedWriter",
    "Process",
    "Env",
    "Math",
    "Mem",
    "Vector2D",
    "Vector3D",
    "Vector4D",
    "Duration",
    "Instant",
    "RawClock",
    "Date",
    "Time",
    "DateTime",
    "Crc32",
    "Hash64",
    "Hash",
    "Random",
    "ParseError",
    "UnorderedMap",
    "OrderedMap",
    "UnorderedSet",
    "OrderedSet",
    "MapEntry",
    "Sha256",
    "RawProcess",
    "RawBuffer",
    "RawShared",
    "Rc",
    "Weak",
    "Arc",
    "WeakArc",
    "RawCell",
    "IoError",
    "DecodeError",
    "Base64Alphabet",
    "Base32Alphabet",
    "Hex",
    "Base64",
    "Base32",
    "Cell",
    "RefCell",
    "Ref",
    "RefMut",
    "AtomicBool",
    "AtomicI32",
    "AtomicU32",
    "AtomicI64",
    "AtomicU64",
    "AtomicUsize",
    "AtomicPtr",
    "Thread",
    "JoinHandle",
    "Scope",
    "RawThread",
    "ThreadJob",
    "Mutex",
    "MutexGuard",
    "RwLock",
    "ReadGuard",
    "WriteGuard",
    "IpAddress",
    "SocketAddress",
    "NetError",
    "Json",
    "JsonField",
    "JsonErrorKind",
    "JsonError",
    "Net",
    "RawNet",
    "Console",
    "StandardInput",
    "StandardOutput",
    "RawConsole",
    "FileMode",
    "File",
    "RawFile",
    "Path",
    "EntryKind",
    "DirectoryEntry",
    "Directory",
    "Command",
    "ExitStatus",
    "Output",
    "Pipe",
    "Child",
];

/// How many layers [`PRELUDE_LAYERS`] names.
pub const LAYER_COUNT: usize = 7;

/// The standard library's layers (02 §08.02), in the order their files join
/// into the prelude's text.
pub const PRELUDE_LAYERS: [&str; LAYER_COUNT] = [
    "core",
    "alloc",
    "collections",
    "io",
    "concurrent",
    "net",
    "json",
];

/// The prelude's declarations: the layer files of `stl/types/core/`, joined
/// in the order of [`PRELUDE_LAYERS`].
const PRELUDE_SOURCE: &str = concat!(
    include_str!("../../compiler/assets/stl/types/core/core.srd"),
    include_str!("../../compiler/assets/stl/types/core/alloc.srd"),
    include_str!("../../compiler/assets/stl/types/core/collections.srd"),
    include_str!("../../compiler/assets/stl/types/core/io.srd"),
    include_str!("../../compiler/assets/stl/types/core/concurrent.srd"),
    include_str!("../../compiler/assets/stl/types/core/net.srd"),
    include_str!("../../compiler/assets/stl/types/core/json.srd"),
);

/// The prelude's method bodies: the layer files of `stl/src/core/`, joined
/// in the same order.
const PRELUDE_CODE: &str = concat!(
    include_str!("../../compiler/assets/stl/src/core/core.sr"),
    include_str!("../../compiler/assets/stl/src/core/alloc.sr"),
    include_str!("../../compiler/assets/stl/src/core/collections.sr"),
    include_str!("../../compiler/assets/stl/src/core/io.sr"),
    include_str!("../../compiler/assets/stl/src/core/concurrent.sr"),
    include_str!("../../compiler/assets/stl/src/core/net.sr"),
    include_str!("../../compiler/assets/stl/src/core/json.sr"),
);

/// Each layer's declarations, in the order of [`PRELUDE_LAYERS`].
pub(super) const SCHEMA_LAYERS: [&str; LAYER_COUNT] = [
    include_str!("../../compiler/assets/stl/types/core/core.srd"),
    include_str!("../../compiler/assets/stl/types/core/alloc.srd"),
    include_str!("../../compiler/assets/stl/types/core/collections.srd"),
    include_str!("../../compiler/assets/stl/types/core/io.srd"),
    include_str!("../../compiler/assets/stl/types/core/concurrent.srd"),
    include_str!("../../compiler/assets/stl/types/core/net.srd"),
    include_str!("../../compiler/assets/stl/types/core/json.srd"),
];

/// Each layer's method bodies, in the order of [`PRELUDE_LAYERS`].
const CODE_LAYERS: [&str; LAYER_COUNT] = [
    include_str!("../../compiler/assets/stl/src/core/core.sr"),
    include_str!("../../compiler/assets/stl/src/core/alloc.sr"),
    include_str!("../../compiler/assets/stl/src/core/collections.sr"),
    include_str!("../../compiler/assets/stl/src/core/io.sr"),
    include_str!("../../compiler/assets/stl/src/core/concurrent.sr"),
    include_str!("../../compiler/assets/stl/src/core/net.sr"),
    include_str!("../../compiler/assets/stl/src/core/json.sr"),
];

/// The layers each layer's text names, so that loading it loads them too
/// (02 §08.02 "Layer needs").
pub const LAYER_NEEDS: [(&str, &[&str]); LAYER_COUNT] = [
    ("core", &["alloc", "collections"]),
    ("alloc", &["core"]),
    ("collections", &["core", "alloc"]),
    ("io", &["core", "alloc", "collections"]),
    ("concurrent", &["core", "alloc", "collections"]),
    ("net", &["core", "alloc", "collections", "io"]),
    ("json", &["core", "alloc", "collections"]),
];

/// Which of [`PRELUDE_LAYERS`] a project that lists `listed` loads: `core`,
/// the listed layers, and every layer a loaded layer needs.
pub fn loaded_layers(listed: &[&str]) -> [bool; LAYER_COUNT] {
    let mut loaded = PRELUDE_LAYERS.map(|layer| layer == "core" || listed.contains(&layer));
    let mut changed = true;
    while changed {
        changed = false;
        for (index, (_, needs)) in LAYER_NEEDS.iter().enumerate() {
            if !loaded[index] {
                continue;
            }
            for need in *needs {
                if let Some(at) = PRELUDE_LAYERS.iter().position(|layer| layer == need) {
                    changed |= !loaded[at];
                    loaded[at] = true;
                }
            }
        }
    }
    loaded
}

/// The prelude's two texts with only the `loaded` layers. A layer left out
/// is blank: each of its bytes but a line break becomes a space, so every
/// position after it stays (02 §08.02).
pub fn layered_prelude(loaded: [bool; LAYER_COUNT]) -> (String, String) {
    let join = |layers: &[&str; LAYER_COUNT]| {
        let mut text = String::new();
        for (layer, on) in layers.iter().zip(loaded) {
            if on {
                text.push_str(layer);
            } else {
                text.extend(
                    layer
                        .bytes()
                        .map(|byte| if byte == b'\n' { '\n' } else { ' ' }),
                );
            }
        }
        text
    };
    (join(&SCHEMA_LAYERS), join(&CODE_LAYERS))
}

/// The layers `project`'s manifest loads; every layer without a manifest
/// or with one that doesn't parse.
fn project_layers(project: &Project) -> [bool; LAYER_COUNT] {
    let Some(stl) = project
        .manifest
        .as_ref()
        .and_then(|file| super::manifest::parse_manifest(file.text()).ok())
        .map(|manifest| manifest.stl)
    else {
        return [true; LAYER_COUNT];
    };
    let names: Vec<&str> = stl.iter().map(|layer| layer.name()).collect();
    loaded_layers(&names)
}

/// The text of a prelude file by its virtual path, for editors.
pub fn prelude_text(path: &str) -> Option<&'static str> {
    match path {
        PRELUDE_PATH => Some(PRELUDE_SOURCE),
        PRELUDE_CODE_PATH => Some(PRELUDE_CODE),
        _ => None,
    }
}

/// Text to check as the prelude in place of the binary's: an editor's,
/// while the prelude itself is edited (05 §14.01). A file not given is the
/// binary's.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PreludeOverride {
    pub schema: Option<String>,
    pub code: Option<String>,
}

/// The prelude for `project`: its schema module, then the code module
/// holding the bodies of its inherent methods (`Option.map`).
pub fn prelude_modules(project: &Project) -> Vec<ModuleSource> {
    let binary = || {
        let layers = project_layers(project);
        // An editor that edits the prelude checks all of it (05 §14.01).
        if layers == [true; LAYER_COUNT] || project.prelude != PreludeOverride::default() {
            (PRELUDE_SOURCE.to_owned(), Some(PRELUDE_CODE.to_owned()))
        } else {
            let (schema, code) = layered_prelude(layers);
            (schema, Some(code))
        }
    };
    #[cfg(test)]
    let (schema, code) = match test_prelude(&project.root) {
        // A test prelude declares its own signatures, so it has no bodies.
        Some(text) => (text, None),
        None => binary(),
    };
    #[cfg(not(test))]
    let (schema, code) = binary();
    let schema = project.prelude.schema.clone().unwrap_or(schema);
    let code = project.prelude.code.clone().or(code);
    let module = |path: &str, text: String, kind| ModuleSource {
        source_path: path.to_owned(),
        module_path: vec![PRELUDE_MODULE.to_owned()],
        // A text too large to load is left out, as the binary's never is.
        source: SourceFile::new(path, text)
            .or_else(|_| SourceFile::new(path, String::new()))
            .expect("an empty file loads"),
        kind,
    };
    let mut modules = vec![module(PRELUDE_PATH, schema, ModuleKind::Schema)];
    if let Some(code) = code {
        modules.push(module(PRELUDE_CODE_PATH, code, ModuleKind::Code));
    }
    modules
}

/// Makes the project at `root` load `text` as its prelude, so tests can
/// check prelude handling before the prelude declares anything.
///
/// Keyed by project root rather than thread, because analysis runs on its
/// own thread (`driver::on_large_stack`) and tests run in parallel.
#[cfg(test)]
pub(crate) fn set_test_prelude(root: &Path, text: &str) {
    test_preludes()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(canonical(root), text.to_owned());
}

#[cfg(test)]
fn test_prelude(root: &Path) -> Option<String> {
    test_preludes()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&canonical(root))
        .cloned()
}

#[cfg(test)]
fn test_preludes(
) -> &'static std::sync::Mutex<std::collections::BTreeMap<std::path::PathBuf, String>> {
    static PRELUDES: std::sync::OnceLock<
        std::sync::Mutex<std::collections::BTreeMap<std::path::PathBuf, String>>,
    > = std::sync::OnceLock::new();
    PRELUDES.get_or_init(Default::default)
}

#[cfg(test)]
fn canonical(root: &Path) -> std::path::PathBuf {
    root.canonicalize().unwrap_or_else(|_| root.to_path_buf())
}
