//! The IR's text form. [`super::parse_module`] reads it back.

use super::*;
use std::fmt::Write;

/// Prints a module in the IR's text form.
/// `ty` as the text form writes it, records and unions by name.
pub fn type_text(module: &Module, ty: &IrType) -> String {
    Printer { module }.ty(ty)
}

pub fn print_module(module: &Module) -> String {
    let printer = Printer { module };
    let mut out = String::new();
    for file in &module.files {
        let _ = writeln!(out, "file {}", quote(file));
    }
    for def in &module.types {
        out.push_str("type ");
        out.push_str(&sigil_name('%', &def.name));
        out.push_str(" = ");
        match &def.kind {
            TypeDefKind::Record(fields) => {
                out.push_str("record");
                out.push_str(&repr(def.repr));
                if let Some(align) = def.align {
                    let _ = write!(out, " align({align})");
                }
                if !def.flatten.is_empty() {
                    let names: Vec<&str> = def
                        .flatten
                        .iter()
                        .map(|index| fields[*index as usize].name.as_str())
                        .collect();
                    let _ = write!(out, " flatten({})", names.join(", "));
                }
                out.push(' ');
                out.push_str(&printer.fields(fields));
            }
            TypeDefKind::Union(variants) => {
                out.push_str("union");
                out.push_str(&repr(def.repr));
                out.push_str(" { ");
                let variants: Vec<String> = variants
                    .iter()
                    .map(|variant| {
                        let mut text = variant_name(&variant.name);
                        if !variant.fields.is_empty() {
                            text.push(' ');
                            text.push_str(&printer.fields(&variant.fields));
                        }
                        if let Some(code) = variant.code {
                            let _ = write!(text, " = {code}");
                        }
                        text
                    })
                    .collect();
                out.push_str(&variants.join(", "));
                out.push_str(" }");
            }
        }
        match def.collection {
            Some(Collection::List) => out.push_str(" collection list"),
            Some(Collection::Text) => out.push_str(" collection text"),
            Some(Collection::Arena) => out.push_str(" collection arena"),
            Some(Collection::Table(row)) => {
                let _ = write!(out, " collection table {}", printer.type_name(row));
            }
            Some(Collection::Handle) => out.push_str(" collection handle"),
            Some(Collection::Cell) => out.push_str(" collection cell"),
            None => {}
        }
        if let Some(drop) = &def.drop {
            let _ = write!(out, " drop {}", sigil_name('@', drop));
        }
        out.push('\n');
    }
    for def in &module.dyns {
        let methods: Vec<String> = def
            .methods
            .iter()
            .map(|signature| printer.signature(signature))
            .collect();
        let _ = writeln!(
            out,
            "dyn {} = {{ {} }}",
            sigil_name('!', &def.name),
            methods.join(", ")
        );
    }
    for (index, vtable) in module.vtables.iter().enumerate() {
        let methods: Vec<String> = vtable
            .methods
            .iter()
            .map(|symbol| sigil_name('@', symbol))
            .collect();
        let _ = write!(
            out,
            "vtable {index} = {} for {} {{ {} }}",
            printer.dyn_name(vtable.dyn_type),
            printer.ty(&vtable.ty),
            methods.join(", ")
        );
        if let Some(drop) = &vtable.drop {
            let _ = write!(out, " drop {}", sigil_name('@', drop));
        }
        out.push('\n');
    }
    for global in &module.globals {
        out.push_str("global");
        out.push_str(linkage(global.linkage));
        if global.mutable {
            out.push_str(" mut");
        }
        let _ = write!(
            out,
            " {}: {}",
            sigil_name('$', &global.symbol),
            printer.ty(&global.ty)
        );
        if let Some(init) = &global.init {
            let _ = write!(out, " = {}", printer.constant(init));
        }
        out.push('\n');
    }
    for item in &module.externs {
        let params: Vec<String> = item
            .signature
            .params
            .iter()
            .map(|ty| printer.ty(ty))
            .collect();
        let _ = writeln!(
            out,
            "extern{} {}({}) -> {}",
            abi(item.abi),
            sigil_name('@', &item.symbol),
            params.join(", "),
            printer.ty(&item.signature.result)
        );
    }
    for function in &module.functions {
        printer.function(&mut out, function);
    }
    out
}

struct Printer<'a> {
    module: &'a Module,
}

impl Printer<'_> {
    fn function(&self, out: &mut String, function: &Function) {
        let params: Vec<String> = function.locals
            [..(function.params as usize).min(function.locals.len())]
            .iter()
            .enumerate()
            .map(|(index, local)| self.local(index, local))
            .collect();
        let _ = write!(
            out,
            "fn{}{} {}({}) -> {}",
            linkage(function.linkage),
            abi(function.abi),
            sigil_name('@', &function.symbol),
            params.join(", "),
            self.ty(&function.result)
        );
        out.push_str(&at(function.loc));
        if let Some(instance) = &function.instance {
            let arguments: Vec<String> = instance.arguments.iter().map(|ty| self.ty(ty)).collect();
            let _ = write!(
                out,
                " instance {} [{}]",
                quote(&instance.generic),
                arguments.join(", ")
            );
        }
        out.push_str(" {\n");
        for (index, local) in function
            .locals
            .iter()
            .enumerate()
            .skip(function.params as usize)
        {
            let _ = writeln!(out, "  let {}", self.local(index, local));
        }
        for (index, block) in function.blocks.iter().enumerate() {
            let _ = writeln!(out, "bb{index}:");
            for statement in &block.statements {
                let text = match &statement.kind {
                    StatementKind::Assign(place, rvalue) => {
                        format!("{} = {}", self.place(place), self.rvalue(rvalue))
                    }
                    StatementKind::Drop(place) => format!("drop {}", self.place(place)),
                    StatementKind::Free(place) => format!("free {}", self.place(place)),
                    StatementKind::AtomicStore(place, value) => format!(
                        "atomic_store {}, {}",
                        self.place(place),
                        self.operand(value)
                    ),
                    StatementKind::Resize {
                        buffer,
                        old,
                        new,
                        ok: None,
                    } => format!(
                        "resize {}, {}, {}",
                        self.place(buffer),
                        self.operand(old),
                        self.operand(new)
                    ),
                    StatementKind::Resize {
                        buffer,
                        old,
                        new,
                        ok: Some(ok),
                    } => format!(
                        "try_resize {}, {}, {}, {}",
                        self.place(ok),
                        self.place(buffer),
                        self.operand(old),
                        self.operand(new)
                    ),
                    StatementKind::MoveSlots { from, to, count } => format!(
                        "move_slots {}, {}, {}",
                        self.place(from),
                        self.place(to),
                        self.operand(count)
                    ),
                    StatementKind::TableResize {
                        row,
                        columns,
                        count,
                        old,
                        new,
                        ok,
                    } => {
                        let (word, ok) = match ok {
                            Some(ok) => ("try_table_resize", format!("{}, ", self.place(ok))),
                            None => ("table_resize", String::new()),
                        };
                        format!(
                            "{word} {ok}{} {}, {}, {}, {}",
                            self.type_name(*row),
                            self.place(columns),
                            self.operand(count),
                            self.operand(old),
                            self.operand(new)
                        )
                    }
                };
                let _ = writeln!(out, "  {text}{}", at(statement.loc));
            }
            let _ = writeln!(
                out,
                "  {}{}",
                self.terminator(&block.terminator.kind),
                at(block.terminator.loc)
            );
        }
        out.push_str("}\n");
    }

    fn local(&self, index: usize, local: &Local) -> String {
        let mut text = format!("_{index}: {}", self.ty(&local.ty));
        if let Some(name) = &local.name {
            text.push(' ');
            text.push_str(&quote(name));
        }
        text
    }

    fn fields(&self, fields: &[Field]) -> String {
        let fields: Vec<String> = fields
            .iter()
            .map(|field| format!("{}: {}", field.name, self.ty(&field.ty)))
            .collect();
        format!("{{ {} }}", fields.join(", "))
    }

    fn signature(&self, signature: &Signature) -> String {
        let params: Vec<String> = signature.params.iter().map(|ty| self.ty(ty)).collect();
        format!(
            "fn({}) -> {}",
            params.join(", "),
            self.ty(&signature.result)
        )
    }

    fn type_name(&self, index: u32) -> String {
        match self.module.types.get(index as usize) {
            Some(def) => sigil_name('%', &def.name),
            None => format!("%#{index}"),
        }
    }

    fn dyn_name(&self, index: u32) -> String {
        match self.module.dyns.get(index as usize) {
            Some(def) => sigil_name('!', &def.name),
            None => format!("!#{index}"),
        }
    }

    fn ty(&self, ty: &IrType) -> String {
        match ty {
            IrType::Unit => "unit".into(),
            IrType::Never => "never".into(),
            IrType::Bool => "bool".into(),
            IrType::Char => "char".into(),
            IrType::Int(kind) => kind.name().into(),
            IrType::Float(kind) => kind.name().into(),
            IrType::Ptr { mutable, target } => {
                format!("&{}{}", if *mutable { "mut " } else { "" }, self.ty(target))
            }
            IrType::Array(element, length) => format!("[{}; {length}]", self.ty(element)),
            IrType::Slice(element) => format!("[{}]", self.ty(element)),
            IrType::Str => "str".into(),
            IrType::Tuple(elements) => {
                let elements: Vec<String> = elements.iter().map(|ty| self.ty(ty)).collect();
                if elements.len() == 1 {
                    format!("({},)", elements[0])
                } else {
                    format!("({})", elements.join(", "))
                }
            }
            IrType::Fn(signature) => self.signature(signature),
            IrType::Named(index) => self.type_name(*index),
            IrType::Box(target) => format!("box {}", self.ty(target)),
            IrType::Buffer(element) => format!("buffer {}", self.ty(element)),
            IrType::ArenaBox(target) => format!("arena_box {}", self.ty(target)),
            IrType::ArenaBuffer(element) => format!("arena_buffer {}", self.ty(element)),
            IrType::Dyn(index) => format!("dyn {}", self.dyn_name(*index)),
        }
    }

    fn place(&self, place: &Place) -> String {
        let mut text = match &place.root {
            Root::Local(index) => format!("_{index}"),
            Root::Global(symbol) => sigil_name('$', symbol),
        };
        for projection in &place.projections {
            match projection {
                Projection::Field(index) => {
                    let _ = write!(text, ".{index}");
                }
                Projection::Variant(index) => {
                    let _ = write!(text, ":{index}");
                }
                Projection::Deref => text.push_str(".*"),
                Projection::Index(local) => {
                    let _ = write!(text, "[_{local}]");
                }
            }
        }
        text
    }

    fn operand(&self, operand: &Operand) -> String {
        match operand {
            Operand::Copy(place) => format!("copy {}", self.place(place)),
            Operand::Move(place) => format!("move {}", self.place(place)),
            Operand::Const(constant) => self.constant(constant),
        }
    }

    fn operands(&self, operands: &[Operand]) -> String {
        let operands: Vec<String> = operands.iter().map(|op| self.operand(op)).collect();
        operands.join(", ")
    }

    fn constant(&self, constant: &Constant) -> String {
        match constant {
            Constant::Unit => "const unit".into(),
            Constant::Bool(value) => format!("const {value}"),
            Constant::Char(value) => format!("const char {}", *value as u32),
            Constant::Int(value, kind) => {
                format!("const {} {}", kind.name(), kind.width().text(*value))
            }
            Constant::Float(value, kind) => format!("const {} {value:?}", kind.name()),
            Constant::Str(value) => format!("const str {}", quote(value)),
            Constant::Bytes(bytes) => {
                let digits: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
                format!("const bytes \"{digits}\"")
            }
            Constant::Function(symbol) => format!("const fn {}", sigil_name('@', symbol)),
        }
    }

    fn rvalue(&self, rvalue: &Rvalue) -> String {
        match rvalue {
            Rvalue::Use(operand) => self.operand(operand),
            Rvalue::Binary(op, left, right) => format!(
                "{} {}, {}",
                bin_op(*op),
                self.operand(left),
                self.operand(right)
            ),
            Rvalue::Checked(op, left, right) => format!(
                "checked {} {}, {}",
                bin_op(*op),
                self.operand(left),
                self.operand(right)
            ),
            Rvalue::Unary(op, operand) => {
                let name = match op {
                    UnOp::Neg => "neg",
                    UnOp::Not => "not",
                    UnOp::Floor => "floor",
                    UnOp::Ceil => "ceil",
                    UnOp::Round => "round",
                    UnOp::Trunc => "trunc",
                };
                format!("{name} {}", self.operand(operand))
            }
            Rvalue::Compare(op, left, right) => {
                let name = CMP_OPS
                    .iter()
                    .find(|(o, _)| o == op)
                    .map_or("?", |(_, n)| n);
                format!("{name} {}, {}", self.operand(left), self.operand(right))
            }
            Rvalue::Cast(kind, operand, ty) => {
                let name = CASTS
                    .iter()
                    .find(|(k, _)| k == kind)
                    .map_or("?", |(_, n)| n);
                format!("cast {name} {} as {}", self.operand(operand), self.ty(ty))
            }
            Rvalue::Ref { mutable, place } => format!(
                "ref {}{}",
                if *mutable { "mut " } else { "" },
                self.place(place)
            ),
            Rvalue::Aggregate(kind, operands) => match kind {
                AggregateKind::Record(index) => {
                    format!(
                        "record {}({})",
                        self.type_name(*index),
                        self.operands(operands)
                    )
                }
                AggregateKind::Tuple => format!("tuple({})", self.operands(operands)),
                AggregateKind::Variant(index, variant) => {
                    let name = match self.module.types.get(*index as usize).map(|def| &def.kind) {
                        Some(TypeDefKind::Union(variants)) => variants
                            .get(*variant as usize)
                            .map_or(format!("#{variant}"), |v| variant_name(&v.name)),
                        _ => format!("#{variant}"),
                    };
                    format!(
                        "variant {} {name}({})",
                        self.type_name(*index),
                        self.operands(operands)
                    )
                }
                AggregateKind::Array(element) => {
                    format!("array {} [{}]", self.ty(element), self.operands(operands))
                }
                AggregateKind::Box => format!("box({})", self.operands(operands)),
            },
            Rvalue::Discriminant(place) => format!("discriminant {}", self.place(place)),
            Rvalue::AtomicLoad(place) => format!("atomic_load {}", self.place(place)),
            Rvalue::AtomicRmw(op, place, value) => {
                let name = ATOMIC_OPS
                    .iter()
                    .find(|(o, _)| o == op)
                    .map_or("?", |(_, n)| n);
                format!(
                    "atomic_rmw {name} {}, {}",
                    self.place(place),
                    self.operand(value)
                )
            }
            Rvalue::CompareExchange {
                place,
                expected,
                new,
            } => format!(
                "cmpxchg {}, {}, {}",
                self.place(place),
                self.operand(expected),
                self.operand(new)
            ),
            Rvalue::MakeDyn { pointer, vtable } => {
                format!("make_dyn {}, vtable {vtable}", self.operand(pointer))
            }
            Rvalue::Length(operand) => format!("length {}", self.operand(operand)),
            Rvalue::Repeat(operand, count) => format!("repeat {}, {count}", self.operand(operand)),
            Rvalue::Column {
                row,
                column,
                columns,
                capacity,
            } => format!(
                "column {} {column}, {}, {}",
                self.type_name(*row),
                self.operand(columns),
                self.operand(capacity)
            ),
            Rvalue::EmptyBuffer(element, None) => format!("empty {}", self.ty(element)),
            Rvalue::EmptyBuffer(element, Some(arena)) => {
                format!("empty {} in {}", self.ty(element), self.operand(arena))
            }
            Rvalue::Reserve(ty, None) => format!("reserve {}", self.ty(ty)),
            Rvalue::Reserve(ty, Some(arena)) => {
                format!("reserve {} in {}", self.ty(ty), self.operand(arena))
            }
            Rvalue::MakeSlice {
                kind,
                start,
                length,
            } => format!(
                "{} {}, {}",
                match kind {
                    SliceKind::Shared => "slice",
                    SliceKind::Mutable => "slice mut",
                    SliceKind::Text => "str",
                },
                self.place(start),
                self.operand(length)
            ),
        }
    }

    fn terminator(&self, kind: &TerminatorKind) -> String {
        match kind {
            TerminatorKind::Goto(target) => format!("goto bb{target}"),
            TerminatorKind::Branch {
                condition,
                then,
                otherwise,
            } => format!(
                "branch {}, bb{then}, bb{otherwise}",
                self.operand(condition)
            ),
            TerminatorKind::Switch {
                value,
                cases,
                default,
            } => {
                let cases: Vec<String> = cases
                    .iter()
                    .map(|(value, target)| format!("{value} => bb{target}"))
                    .collect();
                format!(
                    "switch {} [{}] else bb{default}",
                    self.operand(value),
                    cases.join(", ")
                )
            }
            TerminatorKind::Call {
                callee,
                args,
                destination,
                next,
            } => {
                let mut text = match callee {
                    Callee::Direct(symbol) => format!("call {}", sigil_name('@', symbol)),
                    Callee::Indirect(operand) => format!("call indirect {}", self.operand(operand)),
                    Callee::Dynamic(slot) => format!("call dyn {slot}"),
                };
                let _ = write!(text, "({})", self.operands(args));
                if let Some(place) = destination {
                    let _ = write!(text, " -> {}", self.place(place));
                }
                if let Some(next) = next {
                    let _ = write!(text, " then bb{next}");
                }
                text
            }
            TerminatorKind::Return(operand) => format!("return {}", self.operand(operand)),
            TerminatorKind::Abort(kind) => match kind {
                AbortKind::Overflow => "abort overflow".into(),
                AbortKind::DivideByZero => "abort divide_by_zero".into(),
                AbortKind::Unreachable => "abort unreachable".into(),
                AbortKind::Assert(None) => "abort assert".into(),
                AbortKind::Assert(Some((left, right))) => format!(
                    "abort assert_sides {}, {}",
                    self.operand(left),
                    self.operand(right)
                ),
                AbortKind::Panic(message) => format!("abort panic {}", self.operand(message)),
                AbortKind::Boundary(offset) => format!("abort boundary {}", self.operand(offset)),
                AbortKind::Bounds { index, length } => format!(
                    "abort bounds {}, {}",
                    self.operand(index),
                    self.operand(length)
                ),
            },
        }
    }
}

fn bin_op(op: BinOp) -> &'static str {
    BIN_OPS
        .iter()
        .find(|(o, _)| *o == op)
        .map_or("?", |(_, n)| n)
}

fn repr(repr: Repr) -> String {
    match repr {
        Repr::Default => String::new(),
        Repr::C => " repr(c)".into(),
        Repr::Int(kind) => format!(" repr({})", kind.name()),
    }
}

fn linkage(linkage: Linkage) -> &'static str {
    match linkage {
        Linkage::Internal => "",
        Linkage::Export => " export",
        Linkage::Import => " import",
    }
}

fn abi(abi: Abi) -> &'static str {
    match abi {
        Abi::Struck => "",
        Abi::C => " c",
    }
}

fn at(loc: Option<Loc>) -> String {
    match loc {
        Some(loc) => format!(" at {}:{}..{}", loc.file, loc.start, loc.end),
        None => String::new(),
    }
}

/// A name after its sigil: bare when it is only letters, digits, `_` and
/// `.`, quoted otherwise.
pub(super) fn sigil_name(sigil: char, name: &str) -> String {
    if is_bare_name(name) {
        format!("{sigil}{name}")
    } else {
        format!("{sigil}{}", quote(name))
    }
}

pub(super) fn is_bare_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
}

/// A string literal with `\\`, `\"`, `\n`, `\r`, `\t` and `\u{…}` escapes.
/// A variant's name as a word, or quoted when it is a literal variant's
/// text (`"star"`, `-1`, `'x'`; 06 §15.05).
fn variant_name(name: &str) -> String {
    if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        name.to_owned()
    } else {
        quote(name)
    }
}

pub(super) fn quote(text: &str) -> String {
    let mut out = String::from('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{{{:x}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
