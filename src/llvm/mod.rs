//! The LLVM backend: typed IR to textual LLVM IR (04 §11.02). `clang` compiles
//! the text; see [`crate::native`].
//!
//! Every IR local gets a stack slot (`alloca`) and every place access is a
//! load or a store: `clang`'s `mem2reg` turns them into SSA registers.
//! Records, unions and tuples live in memory as bytes, at the offsets
//! [`layout`] gives (the source type's, 02 §07.05); a function takes them
//! by address and copies them, and writes one it returns where its caller
//! says. Aborts call the runtime's report hook, `struck_abort`, which
//! never returns.
//!
//! The emitter generates two routines per type it needs them for: `show`
//! writes a value as the interpreter displays it, through the runtime's
//! writers, and `drop` destroys one (its destructor first, logged with the
//! value, then its fields in reverse declaration order). A generated
//! `struck_entry` calls the entry function, writes its result and returns
//! it as an `i32` status when it is an integer (0 otherwise), which a
//! standalone program (`struck build`) exits with. The comparison harness
//! reads what both write.
//!
//! A construct the emitter doesn't handle is an error naming it.

mod body;
mod data;
mod debug;
mod glue;
mod memory;
mod types;

#[cfg(test)]
mod tests;

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::fmt::Write as _;

use crate::ir::layout::Layout;
use crate::ir::{
    Abi, AggregateKind, Function, IrType, Loc, Module, Rvalue, Signature, StatementKind,
};

use types::{
    bytes_text, c_params, c_result, c_word, int_text, is_text, param_type, quote, return_type,
    shown_name,
};
pub use types::{is_memory, llvm_type};

pub use crate::runtime::{
    ABORT_ASSERT, ABORT_BOUNDARY, ABORT_BOUNDS, ABORT_DIVIDE_BY_ZERO, ABORT_OUT_OF_MEMORY,
    ABORT_OVERFLOW, ABORT_PANIC, ABORT_UNREACHABLE, ENTRY_ASSERT_LEFT, ENTRY_ASSERT_RIGHT,
    ENTRY_DROP, ENTRY_PRINT, ENTRY_RESULT,
};

/// The LLVM text of `module`, with a `struck_entry` that runs `entry` and
/// writes its result. `locate` renders a source location for an abort
/// report (`src/main.sr:3:12`).
pub fn emit(
    module: &Module,
    entry: &str,
    locate: &dyn Fn(Loc) -> String,
) -> Result<String, String> {
    emit_for(module, Some(entry), locate, crate::layout::default_target())
}

/// [`emit`] for `target`, an entry of the target table. The backend emits
/// 64-bit code (lengths and `usize` are `i64`), so a target with another
/// pointer width is an error.
pub fn emit_for(
    module: &Module,
    entry: Option<&str>,
    locate: &dyn Fn(Loc) -> String,
    target: &crate::layout::Target,
) -> Result<String, String> {
    emit_roots(module, entry, &[], locate, target)
}

/// [`emit_for`] of a test program (05 §13.08): its `struck_entry` runs
/// the test whose index the environment variable `STRUCK_TEST` holds,
/// and writes its result.
pub fn emit_tests(
    module: &Module,
    tests: &[String],
    locate: &dyn Fn(Loc) -> String,
    target: &crate::layout::Target,
) -> Result<String, String> {
    emit_roots(module, None, tests, locate, target)
}

fn emit_roots(
    module: &Module,
    entry: Option<&str>,
    tests: &[String],
    locate: &dyn Fn(Loc) -> String,
    target: &crate::layout::Target,
) -> Result<String, String> {
    if target.pointer_size != 8 {
        return Err(format!(
            "`{}` has {}-byte pointers; the native backend emits 64-bit code only",
            target.triple, target.pointer_size
        ));
    }
    let mut emitter = Emitter {
        module,
        extends_narrow: target.c_extends_narrow,
        locate,
        c_abi: module
            .externs
            .iter()
            .map(|item| item.symbol.as_str())
            .chain(
                module
                    .functions
                    .iter()
                    .filter(|function| function.abi == Abi::C)
                    .map(|function| function.symbol.as_str()),
            )
            .collect(),
        signatures: module
            .functions
            .iter()
            .map(|function| (function.symbol.as_str(), function.signature()))
            .chain(
                module
                    .externs
                    .iter()
                    .map(|item| (item.symbol.as_str(), item.signature.clone())),
            )
            .collect(),
        library: module
            .functions
            .iter()
            .filter(|function| {
                function.loc.is_some_and(|loc| {
                    module.files.get(loc.file as usize).map(String::as_str)
                        == Some(crate::project::PRELUDE_CODE_PATH)
                })
            })
            .map(|function| function.symbol.as_str())
            .collect(),
        intrinsics: BTreeSet::new(),
        constants: Vec::new(),
        tables: HashMap::new(),
        layouts: HashMap::new(),
        glue: HashMap::new(),
        pending: VecDeque::new(),
        debug: Debug::default(),
    };
    emitter
        .debug
        .unit(module.files.first().map_or("program", String::as_str));
    let mut body = String::new();
    // A vtable is its methods' addresses, in its `dyn` type's order, then
    // its drop slot and its type's size and alignment, which a `Box<dyn>`
    // uses to destroy and free its value.
    if !module.vtables.is_empty() {
        body.push_str("define internal void @struck.nodrop(ptr %p) {\n  ret void\n}\n");
    }
    for (index, vtable) in module.vtables.iter().enumerate() {
        let methods: Vec<String> = vtable
            .methods
            .iter()
            .map(|symbol| format!("ptr @{}", quote(symbol)))
            .collect();
        let drop = match &vtable.drop {
            Some(symbol) => format!("@{}", quote(symbol)),
            None => "@struck.nodrop".to_owned(),
        };
        let layout = emitter.layout(&vtable.ty)?;
        let _ = writeln!(
            body,
            "@\"vtable.{index}\" = internal constant {{ [{n} x ptr], ptr, i64, i64 }} {{ [{n} x ptr] [{}], ptr {drop}, i64 {}, i64 {} }}",
            methods.join(", "),
            layout.size,
            layout.align,
            n = methods.len(),
        );
    }
    for global in &module.globals {
        let kind = if global.mutable { "global" } else { "constant" };
        // An asset's bytes (02 §08.02.03), read-only for the whole run.
        if let Some(crate::ir::Constant::Bytes(bytes)) = &global.init {
            let _ = writeln!(
                body,
                "@{} = internal constant [{} x i8] {}, align 1",
                quote(&global.symbol),
                bytes.len(),
                bytes_text(bytes)
            );
            continue;
        }
        if is_memory(&global.ty) {
            let layout = emitter.layout(&global.ty)?;
            let _ = writeln!(
                body,
                "@{} = internal global [{} x i8] zeroinitializer, align {}",
                quote(&global.symbol),
                layout.size,
                layout.align
            );
            continue;
        }
        let ty = llvm_type(&global.ty)?;
        let symbol = quote(&global.symbol);
        if global.linkage == crate::ir::Linkage::Import {
            // Another object defines it (04 §12.05).
            let _ = writeln!(body, "@{symbol} = external global {ty}");
            continue;
        }
        let init = match &global.init {
            Some(constant) => emitter.constant(constant)?,
            None => "zeroinitializer".to_owned(),
        };
        let linkage = match global.linkage {
            crate::ir::Linkage::Export => "",
            _ => "internal ",
        };
        let _ = writeln!(body, "@{symbol} = {linkage}{kind} {ty} {init}");
    }
    for function in &module.functions {
        body.push('\n');
        emitter.function(function, &mut body)?;
    }
    body.push('\n');
    if let Some(entry) = entry {
        emitter.entry(entry, "struck_entry", &mut body)?;
    }
    if !tests.is_empty() {
        emitter.tests(tests, &mut body)?;
    }
    while let Some((kind, ty, symbol)) = emitter.pending.pop_front() {
        body.push('\n');
        match kind {
            Glue::Show => emitter.show_glue(&ty, &symbol, &mut body)?,
            Glue::Drop => emitter.drop_glue(&ty, &symbol, &mut body)?,
        }
    }

    let mut out = String::new();
    out.push_str("; Struck native code\n");
    out.push_str(&format!("target triple = \"{}\"\n\n", target.triple));
    out.push_str("declare void @struck_abort(i32, ptr, ptr, i64, i64, i64) noreturn nounwind\n");
    if emitter.signatures.contains_key(crate::runtime::PANIC_VALUE) {
        out.push_str("@struck_call_site = external thread_local global ptr\n");
    }
    out.push_str("@struck_alloc_site = external thread_local global ptr\n");
    out.push_str("declare void @struck_w_begin(i32)\n");
    out.push_str("declare void @struck_w_end()\n");
    out.push_str("declare void @struck_w_bytes(ptr, i64)\n");
    out.push_str("declare void @struck_w_int(i128, i32)\n");
    out.push_str("declare void @struck_w_f64(double)\n");
    out.push_str("declare void @struck_w_f32(float)\n");
    out.push_str("declare void @struck_w_bool(i32)\n");
    out.push_str("declare void @struck_w_char(i32)\n");
    out.push_str("declare void @struck_w_str(ptr, i64)\n");
    out.push_str("declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)\n");
    out.push_str("declare ptr @struck_alloc(i64, i64, ptr)\n");
    out.push_str("declare void @struck_free(ptr, i64, i64)\n");
    out.push_str("declare ptr @struck_resize(ptr, i64, i64, i64, i64, ptr)\n");
    out.push_str("declare void @llvm.memmove.p0.p0.i64(ptr, ptr, i64, i1)\n");
    out.push_str("declare i8 @struck_reserve(i64, i64)\n");
    out.push_str("declare i8 @struck_try_resize(ptr, i64, i64, i64, i64)\n");
    out.push_str("declare ptr @struck_arena_alloc(ptr, i64, i64, ptr)\n");
    out.push_str("declare i8 @struck_arena_reserve(ptr, i64, i64)\n");
    out.push_str("declare ptr @struck_arena_resize(ptr, ptr, i64, i64, i64, i64, ptr)\n");
    out.push_str("declare i8 @struck_arena_try_resize(ptr, ptr, i64, i64, i64, i64)\n");
    out.push_str("declare void @struck_arena_free(ptr)\n");
    out.push_str("declare void @struck_table_resize(ptr, ptr, i64, i64, i64, ptr, i64, ptr)\n");
    out.push_str("declare i8 @struck_table_try_resize(ptr, ptr, i64, i64, i64, ptr, i64)\n");
    for intrinsic in &emitter.intrinsics {
        let _ = writeln!(out, "{intrinsic}");
    }
    for item in &module.externs {
        let params = item
            .signature
            .params
            .iter()
            .map(|ty| c_params(ty, module, target.c_extends_narrow))
            .collect::<Result<Vec<_>, _>>()?
            .concat()
            .join(", ");
        let _ = writeln!(
            out,
            "declare {} @{}({params})",
            c_result(&item.signature.result, module, target.c_extends_narrow)?,
            quote(&item.symbol)
        );
    }
    out.push('\n');
    for constant in &emitter.constants {
        let _ = writeln!(out, "{constant}");
    }
    out.push_str(&body);
    emitter.debug.write(&mut out);
    Ok(out)
}

/// The C attribute of a narrow integer or `bool` (04 §12.05): System V
/// extends it to 32 bits by its signedness, which the side that receives it
/// may rely on; AAPCS64 on Linux extends nothing (`extends` false).
fn c_extension(ty: &IrType, extends: bool) -> &'static str {
    match ty {
        _ if !extends => "",
        IrType::Bool => " zeroext",
        IrType::Int(kind) if kind.bits() < 32 && kind.signed() => " signext",
        IrType::Int(kind) if kind.bits() < 32 => " zeroext",
        _ => "",
    }
}

/// A generated routine.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Glue {
    Show,
    Drop,
}

/// The text of one LLVM function body being written.
#[derive(Default)]
struct Body {
    out: String,
    next: u32,
    /// Stack slots the body asked for, put in the entry block.
    allocas: Vec<String>,
    /// The source location each instruction gets (`, !dbg !12`), in a
    /// function with debug information.
    dbg: Option<String>,
}

impl Body {
    fn line(&mut self, text: impl AsRef<str>) {
        self.out.push_str("  ");
        self.out.push_str(text.as_ref());
        if let Some(dbg) = &self.dbg {
            self.out.push_str(dbg);
        }
        self.out.push('\n');
    }

    fn label(&mut self, name: &str) {
        let _ = writeln!(self.out, "{name}:");
    }

    /// A fresh name for a value or a block.
    fn fresh(&mut self, prefix: &str) -> String {
        let name = format!("{prefix}{}", self.next);
        self.next += 1;
        name
    }

    /// A fresh SSA name holding `instruction`.
    fn value(&mut self, instruction: String) -> String {
        let name = self.fresh("%v");
        self.line(format!("{name} = {instruction}"));
        name
    }

    /// The address `offset` bytes past `address`.
    fn offset(&mut self, address: &str, offset: u64) -> String {
        if offset == 0 {
            address.to_owned()
        } else {
            self.value(format!(
                "getelementptr inbounds i8, ptr {address}, i64 {offset}"
            ))
        }
    }

    /// A new stack slot for a value with `layout`.
    fn alloca(&mut self, layout: &Layout) -> String {
        let name = self.fresh("%s");
        self.allocas.push(format!(
            "{name} = alloca [{} x i8], align {}",
            layout.size,
            layout.align.max(1)
        ));
        name
    }
}

/// DWARF debug information as LLVM metadata (04 §11.02): line
/// tables, function names and types. The nodes are numbered in order and
/// written once each; a file's directory is `.`, the project root, so
/// the bytes don't depend on where the project is.
#[derive(Default)]
struct Debug {
    nodes: Vec<String>,
    numbers: HashMap<String, usize>,
    /// The compile unit's node.
    unit: usize,
    /// Each IR type's node, or `None` for `unit` (no value).
    types: HashMap<IrType, Option<usize>>,
}

impl Debug {
    /// The number of the node `text`, added if new.
    fn node(&mut self, text: String) -> usize {
        if let Some(&number) = self.numbers.get(&text) {
            return number;
        }
        let number = self.nodes.len();
        self.nodes.push(text.clone());
        self.numbers.insert(text, number);
        number
    }

    fn file(&mut self, path: &str) -> usize {
        self.node(format!(
            "!DIFile(filename: \"{}\", directory: \".\")",
            escape_metadata(path)
        ))
    }

    fn unit(&mut self, path: &str) {
        let file = self.file(path);
        self.unit = self.node(format!(
            "distinct !DICompileUnit(language: DW_LANG_C11, file: !{file}, producer: \"struck\", isOptimized: false, runtimeVersion: 0, emissionKind: FullDebug)"
        ));
    }

    fn write(&self, out: &mut String) {
        let count = self.nodes.len();
        let _ = writeln!(out, "\n!llvm.dbg.cu = !{{!{}}}", self.unit);
        let _ = writeln!(out, "!llvm.module.flags = !{{!{count}, !{}}}", count + 1);
        for (number, node) in self.nodes.iter().enumerate() {
            let _ = writeln!(out, "!{number} = {node}");
        }
        let _ = writeln!(out, "!{count} = !{{i32 7, !\"Dwarf Version\", i32 5}}");
        let _ = writeln!(
            out,
            "!{} = !{{i32 2, !\"Debug Info Version\", i32 3}}",
            count + 1
        );
    }
}

/// `text` as a metadata string's contents.
fn escape_metadata(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte == b'"' || byte == b'\\' || !(0x20..0x7f).contains(&byte) {
            let _ = write!(out, "\\{byte:02X}");
        } else {
            out.push(byte as char);
        }
    }
    out
}

struct Emitter<'m> {
    module: &'m Module,
    /// Whether the target's C ABI extends narrow integers (04 §12.05).
    extends_narrow: bool,
    locate: &'m dyn Fn(Loc) -> String,
    signatures: HashMap<&'m str, Signature>,
    /// The functions called with the C ABI: the externs and the C-ABI
    /// functions the module defines (04 §12.05).
    c_abi: HashSet<&'m str>,
    /// The functions written in the prelude. An allocation in one that
    /// fails names the call in the program that ran it (04 §11.02).
    library: HashSet<&'m str>,
    intrinsics: BTreeSet<String>,
    /// Private constants: string bytes and abort locations.
    constants: Vec<String>,
    /// Each table row type's column sizes and alignments, a constant the
    /// runtime reads: its name and column count.
    tables: HashMap<u32, (String, usize)>,
    layouts: HashMap<IrType, Layout>,
    /// Each generated routine's symbol.
    glue: HashMap<(Glue, IrType), String>,
    pending: VecDeque<(Glue, IrType, String)>,
    debug: Debug,
}

impl<'m> Emitter<'m> {
    fn function(&mut self, function: &'m Function, out: &mut String) -> Result<(), String> {
        let scope = self.subprogram(function)?;
        let at = |emitter: &mut Emitter, loc: Option<Loc>| match loc.or(function.loc) {
            Some(loc) => emitter.debug_location(scope, loc),
            None => {
                let node = emitter
                    .debug
                    .node(format!("!DILocation(line: 0, scope: !{scope})"));
                format!(", !dbg !{node}")
            }
        };
        let entry_at = at(self, function.loc);
        let mut f = FnEmitter {
            emitter: self,
            function,
            body: Body::default(),
            site: None,
            inlined_at: None,
        };
        if f.emitter.library.contains(function.symbol.as_str()) {
            f.site = Some("%site".to_owned());
        }
        let c = function.abi == Abi::C;
        let mut params = Vec::new();
        if is_memory(&function.result) && !c {
            params.push("ptr %ret".to_owned());
        }
        for index in 0..function.params {
            let ty = &function.locals[index as usize].ty;
            if c && is_text(ty) {
                params.push(format!("ptr %a{index}.p, i64 %a{index}.n"));
            } else if c && is_memory(ty) {
                // One word: a raw pointer's address or a handle (04 §12.06).
                params.push(format!("{} %a{index}", c_word(ty, f.emitter.module)));
            } else if c {
                let extension = c_extension(ty, f.emitter.extends_narrow);
                params.push(format!("{}{extension} %a{index}", llvm_type(ty)?));
            } else {
                params.push(format!("{} %a{index}", param_type(ty)?));
            }
        }
        let attributes = if function.result == IrType::Never {
            " noreturn"
        } else {
            ""
        };
        let mut start = String::new();
        for (index, local) in function.locals.iter().enumerate() {
            if is_memory(&local.ty) {
                let layout = f.emitter.layout(&local.ty)?;
                let _ = writeln!(
                    start,
                    "  %l{index} = alloca [{} x i8], align {}",
                    layout.size, layout.align
                );
            } else {
                let _ = writeln!(start, "  %l{index} = alloca {}", llvm_type(&local.ty)?);
            }
        }
        // Each named local and parameter, for the debugger.
        for (index, local) in function.locals.iter().enumerate() {
            let Some(name) = &local.name else { continue };
            if matches!(local.ty, IrType::Never) {
                continue;
            }
            let ty = match f.emitter.debug_type(&local.ty)? {
                Some(node) => format!(", type: !{node}"),
                None => continue,
            };
            let arg = if (index as u32) < function.params {
                format!(", arg: {}", index + 1)
            } else {
                String::new()
            };
            let (file, line) = match function.loc {
                Some(loc) => {
                    let (file, line, _) = f.emitter.source_place(loc);
                    (file, line)
                }
                None => {
                    let path = f
                        .emitter
                        .module
                        .files
                        .first()
                        .map_or("program", String::as_str);
                    (f.emitter.debug.file(path), 0)
                }
            };
            let variable = f.emitter.debug.node(format!(
                "!DILocalVariable(name: \"{}\"{arg}, scope: !{scope}, file: !{file}, line: {line}{ty})",
                escape_metadata(name)
            ));
            let _ = writeln!(
                start,
                "  #dbg_declare(ptr %l{index}, !{variable}, !DIExpression(), !{})",
                entry_at.trim_start_matches(", !dbg !")
            );
        }
        for index in 0..function.params {
            let ty = function.locals[index as usize].ty.clone();
            if c && is_text(&ty) {
                // C gave `&str` as its address and length.
                let _ = writeln!(
                    start,
                    "  %a{index}.t = insertvalue {{ ptr, i64 }} poison, ptr %a{index}.p, 0\n  %a{index} = insertvalue {{ ptr, i64 }} %a{index}.t, i64 %a{index}.n, 1"
                );
            }
            if c && is_memory(&ty) {
                let word = c_word(&ty, f.emitter.module);
                let _ = writeln!(start, "  store {word} %a{index}, ptr %l{index}");
            } else if is_memory(&ty) {
                let size = f.emitter.layout(&ty)?.size;
                if size > 0 {
                    let _ = writeln!(
                        start,
                        "  call void @llvm.memcpy.p0.p0.i64(ptr %l{index}, ptr %a{index}, i64 {size}, i1 false)"
                    );
                }
            } else {
                let _ = writeln!(
                    start,
                    "  store {} %a{index}, ptr %l{index}",
                    llvm_type(&ty)?
                );
            }
        }
        for (index, block) in function.blocks.iter().enumerate() {
            f.inlined_at = block.inlined_at;
            f.body.label(&format!("bb{index}"));
            for statement in &block.statements {
                f.body.dbg = Some(at(f.emitter, statement.loc));
                match &statement.kind {
                    StatementKind::Assign(
                        place,
                        Rvalue::Aggregate(AggregateKind::Box, operands),
                    ) => f.box_new(place, operands, statement.loc)?,
                    StatementKind::Assign(place, rvalue) => f.assign(place, rvalue)?,
                    StatementKind::Free(place) => {
                        let (address, ty) = f.address(place)?;
                        let IrType::Box(target) = ty else {
                            return Err(format!("`free` of a `{ty:?}`"));
                        };
                        let pointer = f.value(format!("load ptr, ptr {address}"));
                        f.free(&pointer, &target)?;
                    }
                    StatementKind::Resize {
                        buffer,
                        old,
                        new,
                        ok,
                    } => f.resize(buffer, old, new, ok.as_ref(), statement.loc)?,
                    StatementKind::TableResize {
                        row,
                        columns,
                        count,
                        old,
                        new,
                        ok,
                    } => f.table_resize(
                        *row,
                        columns,
                        [count, old, new],
                        ok.as_ref(),
                        statement.loc,
                    )?,
                    StatementKind::MoveSlots { from, to, count } => {
                        let (source, ty) = f.address(from)?;
                        let (target, _) = f.address(to)?;
                        let (count, _) = f.operand(count)?;
                        let size = f.emitter.layout(&ty)?.size;
                        let bytes = f.value(format!("mul i64 {count}, {size}"));
                        f.line(format!(
                            "call void @llvm.memmove.p0.p0.i64(ptr {target}, ptr {source}, i64 {bytes}, i1 false)"
                        ));
                    }
                    StatementKind::AtomicStore(place, value) => {
                        let (address, ty) = f.address(place)?;
                        let (value, _) = f.operand(value)?;
                        let align = f.emitter.layout(&ty)?.align;
                        f.line(format!(
                            "store atomic {} {value}, ptr {address} seq_cst, align {align}",
                            llvm_type(&ty)?
                        ));
                    }
                    StatementKind::Drop(place) => {
                        let (address, ty) = f.address(place)?;
                        if f.emitter.needs_drop(&ty) {
                            // A destructor a drop in the program runs names
                            // its own place (03 §09.05).
                            if f.site.is_none() {
                                f.line("store ptr null, ptr @struck_alloc_site".to_owned());
                            }
                            let symbol = f.emitter.glue_symbol(Glue::Drop, &ty);
                            f.line(format!("call void @{}(ptr {address})", quote(&symbol)));
                        }
                    }
                }
            }
            f.body.dbg = Some(at(f.emitter, block.terminator.loc));
            f.terminator(&block.terminator.kind, block.terminator.loc)?;
        }
        let linkage = match function.linkage {
            crate::ir::Linkage::Export => "",
            _ => "internal ",
        };
        let _ = writeln!(
            out,
            "define {linkage}{} @{}({}){attributes} !dbg !{scope} {{",
            if c {
                c_result(&function.result, f.emitter.module, f.emitter.extends_narrow)?
            } else {
                return_type(&function.result)?
            },
            quote(&function.symbol),
            params.join(", ")
        );
        let _ = writeln!(out, "start:");
        out.push_str(&start);
        for alloca in &f.body.allocas {
            let _ = writeln!(out, "  {alloca}");
        }
        if f.site.is_some() {
            let _ = writeln!(out, "  %site = load ptr, ptr @struck_alloc_site");
        }
        let _ = writeln!(out, "  br label %bb0");
        out.push_str(&f.body.out);
        out.push_str("}\n");
        Ok(())
    }

    /// `struck_entry`: runs the entry, writes its result and returns its
    /// exit status.
    fn entry(&mut self, entry: &str, name: &str, out: &mut String) -> Result<(), String> {
        let signature = self
            .signatures
            .get(entry)
            .cloned()
            .ok_or_else(|| format!("no entry function `{entry}`"))?;
        if !signature.params.is_empty() {
            return Err(format!("the entry function `{entry}` takes parameters"));
        }
        let mut body = Body::default();
        let result = signature.result.clone();
        let mut status = "0".to_owned();
        if result == IrType::Never {
            body.line(format!("call void @{}()", quote(entry)));
            body.line("unreachable");
        } else {
            let layout = self.layout(&result)?;
            let slot = body.alloca(&layout);
            if is_memory(&result) {
                body.line(format!("call void @{}(ptr {slot})", quote(entry)));
            } else {
                let value = body.value(format!("call {} @{}()", llvm_type(&result)?, quote(entry)));
                if layout.size > 0 {
                    body.line(format!("store {} {value}, ptr {slot}", llvm_type(&result)?));
                }
                if let IrType::Int(kind) = &result {
                    let bits = layout.size * 8;
                    status = match bits.cmp(&32) {
                        std::cmp::Ordering::Equal => value,
                        std::cmp::Ordering::Greater => {
                            body.value(format!("trunc i{bits} {value} to i32"))
                        }
                        std::cmp::Ordering::Less => {
                            let extend = if kind.signed() { "sext" } else { "zext" };
                            body.value(format!("{extend} i{bits} {value} to i32"))
                        }
                    };
                }
            }
            let show = self.glue_symbol(Glue::Show, &result);
            body.line(format!("call void @struck_w_begin(i32 {ENTRY_RESULT})"));
            body.line(format!("call void @{}(ptr {slot})", quote(&show)));
            body.line("call void @struck_w_end()");
            body.line(format!("ret i32 {status}"));
        }
        let _ = writeln!(out, "define i32 @{name}() {{\nstart:");
        for alloca in &body.allocas {
            let _ = writeln!(out, "  {alloca}");
        }
        out.push_str(&body.out);
        out.push_str("}\n");
        Ok(())
    }
}

impl Emitter<'_> {
    /// A test program's `struck_entry` (05 §13.08): a wrapper per test,
    /// as [`Emitter::entry`] makes, and a switch on the index the runtime
    /// reads from `STRUCK_TEST`. An index of no test returns at once,
    /// with no result.
    fn tests(&mut self, tests: &[String], out: &mut String) -> Result<(), String> {
        for (index, test) in tests.iter().enumerate() {
            self.entry(test, &quote(&format!("struck.test.{index}")), out)?;
            out.push('\n');
        }
        out.push_str("declare i64 @struck_test_index()\n\n");
        out.push_str("define i32 @struck_entry() {\nstart:\n");
        out.push_str(
            "  %index = call i64 @struck_test_index()\n  switch i64 %index, label %none [",
        );
        for index in 0..tests.len() {
            let _ = write!(out, "\n    i64 {index}, label %test{index}");
        }
        out.push_str("\n  ]\nnone:\n  ret i32 0\n");
        for index in 0..tests.len() {
            let _ = writeln!(
                out,
                "test{index}:\n  %status{index} = call i32 @\"struck.test.{index}\"()\n  ret i32 %status{index}"
            );
        }
        out.push_str("}\n");
        Ok(())
    }
}

struct FnEmitter<'e, 'm> {
    emitter: &'e mut Emitter<'m>,
    function: &'m Function,
    body: Body,
    /// In a prelude function, the value holding the place of the call in
    /// the program that ran it, read from `struck_alloc_site` on entry.
    site: Option<String>,
    /// The call in this function that the block being emitted was inlined
    /// from, if it was (04 §11.04).
    inlined_at: Option<Loc>,
}
