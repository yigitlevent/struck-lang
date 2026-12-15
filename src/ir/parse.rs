//! Reads the IR's text form, as [`super::print_module`] writes it. `//`
//! starts a comment that runs to the end of the line.

use super::*;
use std::collections::HashMap;
use std::fmt;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParseError {
    /// 1-based.
    pub line: usize,
    /// 1-based, in characters.
    pub column: usize,
    pub message: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.line, self.column, self.message)
    }
}

/// Parses a module from its text form. Names are checked only as far as
/// parsing needs (a type or `dyn` name must be declared); [`verify`] checks
/// the rest.
pub fn parse_module(text: &str) -> std::result::Result<Module, ParseError> {
    let mut parser = Parser {
        chars: text.chars().collect(),
        at: 0,
        type_names: HashMap::new(),
        dyn_names: HashMap::new(),
        variant_names: Vec::new(),
    };
    parser.declare_names()?;
    parser.module()
}

struct Parser {
    chars: Vec<char>,
    at: usize,
    type_names: HashMap<String, u32>,
    dyn_names: HashMap<String, u32>,
    /// Each type's variant names, for `variant %T Name(…)`.
    variant_names: Vec<Vec<String>>,
}

type Result<T> = std::result::Result<T, ParseError>;

impl Parser {
    /// Finds every `type %X` and `dyn !X` first, so a type can name one
    /// declared after it.
    fn declare_names(&mut self) -> Result<()> {
        let mut types = 0;
        let mut dyns = 0;
        while !self.at_end() {
            self.skip_space();
            if self.word_ahead("type") {
                self.expect_word("type")?;
                let name = self.sigil_name('%')?;
                if self.type_names.insert(name.clone(), types).is_some() {
                    return Err(self.error(format!("type %{name} is declared twice")));
                }
                types += 1;
            } else if self.word_ahead("dyn") {
                self.expect_word("dyn")?;
                let name = self.sigil_name('!')?;
                if self.dyn_names.insert(name.clone(), dyns).is_some() {
                    return Err(self.error(format!("dyn !{name} is declared twice")));
                }
                dyns += 1;
            }
            self.skip_line();
        }
        self.at = 0;
        Ok(())
    }

    fn module(&mut self) -> Result<Module> {
        let mut module = Module::default();
        loop {
            self.skip_space();
            if self.at_end() {
                return Ok(module);
            }
            if self.eat_word("file") {
                module.files.push(self.string()?);
            } else if self.eat_word("type") {
                let def = self.type_def()?;
                let names = match &def.kind {
                    TypeDefKind::Union(variants) => {
                        variants.iter().map(|v| v.name.clone()).collect()
                    }
                    TypeDefKind::Record(_) => Vec::new(),
                };
                self.variant_names.push(names);
                module.types.push(def);
            } else if self.eat_word("dyn") {
                let name = self.sigil_name('!')?;
                self.expect("=")?;
                self.expect("{")?;
                let methods = self.list("}", |p| {
                    p.expect_word("fn")?;
                    p.signature_rest()
                })?;
                module.dyns.push(DynDef { name, methods });
            } else if self.eat_word("vtable") {
                let index = self.integer()?;
                if index != module.vtables.len() as i128 {
                    return Err(self.error(format!(
                        "expected vtable {}, found vtable {index}",
                        module.vtables.len()
                    )));
                }
                self.expect("=")?;
                let dyn_type = self.dyn_ref()?;
                self.expect_word("for")?;
                let ty = self.ty()?;
                self.expect("{")?;
                let methods = self.list("}", |p| p.sigil_name('@'))?;
                let drop = if self.eat_word("drop") {
                    Some(self.sigil_name('@')?)
                } else {
                    None
                };
                module.vtables.push(Vtable {
                    dyn_type,
                    ty,
                    methods,
                    drop,
                });
            } else if self.eat_word("global") {
                let linkage = self.linkage();
                let mutable = self.eat_word("mut");
                let symbol = self.sigil_name('$')?;
                self.expect(":")?;
                let ty = self.ty()?;
                let init = if self.eat("=") {
                    self.expect_word("const")?;
                    Some(self.constant()?)
                } else {
                    None
                };
                module.globals.push(Global {
                    symbol,
                    ty,
                    mutable,
                    linkage,
                    init,
                });
            } else if self.eat_word("extern") {
                let abi = self.abi();
                let symbol = self.sigil_name('@')?;
                let signature = self.signature_rest()?;
                module.externs.push(Extern {
                    symbol,
                    abi,
                    signature,
                });
            } else if self.eat_word("fn") {
                module.functions.push(self.function()?);
            } else {
                return Err(self.error(
                    "expected `file`, `type`, `dyn`, `vtable`, `global`, `extern` or `fn`",
                ));
            }
        }
    }

    fn type_def(&mut self) -> Result<TypeDef> {
        let name = self.sigil_name('%')?;
        self.expect("=")?;
        if self.eat_word("record") {
            let repr = self.repr()?;
            let align = self.align()?;
            let flattened = self.flattened()?;
            self.expect("{")?;
            let fields = self.fields()?;
            let mut flatten = Vec::new();
            for name in flattened {
                match fields.iter().position(|field| field.name == name) {
                    Some(index) => flatten.push(index as u32),
                    None => return Err(self.error(format!("no field `{name}` to flatten"))),
                }
            }
            let collection = self.collection()?;
            let drop = self.type_drop()?;
            Ok(TypeDef {
                name,
                repr,
                align,
                flatten,
                kind: TypeDefKind::Record(fields),
                drop,
                collection,
            })
        } else if self.eat_word("union") {
            let repr = self.repr()?;
            self.expect("{")?;
            let variants = self.list("}", |p| {
                let name = p.variant_name()?;
                let fields = if p.eat("{") { p.fields()? } else { Vec::new() };
                let code = if p.eat("=") { Some(p.integer()?) } else { None };
                Ok(Variant { name, code, fields })
            })?;
            let drop = self.type_drop()?;
            Ok(TypeDef {
                name,
                repr,
                align: None,
                flatten: Vec::new(),
                kind: TypeDefKind::Union(variants),
                drop,
                collection: None,
            })
        } else {
            Err(self.error("expected `record` or `union`"))
        }
    }

    /// A record's ` collection list` or ` collection text`, if any.
    fn collection(&mut self) -> Result<Option<Collection>> {
        if !self.eat_word("collection") {
            return Ok(None);
        }
        let word = self.ident()?;
        match word.as_str() {
            "list" => Ok(Some(Collection::List)),
            "text" => Ok(Some(Collection::Text)),
            "arena" => Ok(Some(Collection::Arena)),
            "table" => Ok(Some(Collection::Table(self.type_ref()?))),
            "handle" => Ok(Some(Collection::Handle)),
            "cell" => Ok(Some(Collection::Cell)),
            _ => Err(self.error(format!("unknown collection `{word}`"))),
        }
    }

    /// A type definition's ` drop @symbol`, if any.
    fn type_drop(&mut self) -> Result<Option<String>> {
        if self.eat_word("drop") {
            Ok(Some(self.sigil_name('@')?))
        } else {
            Ok(None)
        }
    }

    /// The fields after `{`, through `}`.
    fn fields(&mut self) -> Result<Vec<Field>> {
        self.list("}", |p| {
            let name = p.ident()?;
            p.expect(":")?;
            Ok(Field { name, ty: p.ty()? })
        })
    }

    /// `flatten(a, b)` after a record's alignment: the fields a table
    /// splits into one column per subfield.
    fn flattened(&mut self) -> Result<Vec<String>> {
        if !self.eat_word("flatten") {
            return Ok(Vec::new());
        }
        self.expect("(")?;
        self.list(")", |p| p.ident())
    }

    /// `align(N)` after a record's repr.
    fn align(&mut self) -> Result<Option<u64>> {
        if !self.eat_word("align") {
            return Ok(None);
        }
        self.expect("(")?;
        let value = self.integer()?;
        self.expect(")")?;
        match u64::try_from(value) {
            Ok(align) if align.is_power_of_two() => Ok(Some(align)),
            _ => Err(self.error(format!("alignment {value} is not a power of two"))),
        }
    }

    fn repr(&mut self) -> Result<Repr> {
        if !self.eat_word("repr") {
            return Ok(Repr::Default);
        }
        self.expect("(")?;
        let word = self.ident()?;
        self.expect(")")?;
        if word == "c" {
            return Ok(Repr::C);
        }
        int_kind(&word)
            .map(Repr::Int)
            .ok_or_else(|| self.error(format!("unknown repr `{word}`")))
    }

    fn linkage(&mut self) -> Linkage {
        if self.eat_word("export") {
            Linkage::Export
        } else if self.eat_word("import") {
            Linkage::Import
        } else {
            Linkage::Internal
        }
    }

    fn abi(&mut self) -> Abi {
        if self.eat_word("c") {
            Abi::C
        } else {
            Abi::Struck
        }
    }

    /// `(types) -> type`.
    fn signature_rest(&mut self) -> Result<Signature> {
        self.expect("(")?;
        let params = self.list(")", |p| p.ty())?;
        self.expect("->")?;
        Ok(Signature {
            params,
            result: self.ty()?,
        })
    }

    fn function(&mut self) -> Result<Function> {
        let linkage = self.linkage();
        let abi = self.abi();
        let symbol = self.sigil_name('@')?;
        self.expect("(")?;
        let mut locals = Vec::new();
        let params = self.list(")", |p| p.local(0))?;
        for (index, (number, local)) in params.into_iter().enumerate() {
            if number != index {
                return Err(self.error(format!("expected parameter _{index}, found _{number}")));
            }
            locals.push(local);
        }
        let params = locals.len() as u32;
        self.expect("->")?;
        let result = self.ty()?;
        let loc = self.at_loc()?;
        let instance = if self.eat_word("instance") {
            let generic = self.string()?;
            self.expect("[")?;
            let arguments = self.list("]", |p| p.ty())?;
            Some(Instance { generic, arguments })
        } else {
            None
        };
        self.expect("{")?;
        while self.eat_word("let") {
            let (number, local) = self.local(0)?;
            if number != locals.len() {
                return Err(
                    self.error(format!("expected local _{}, found _{number}", locals.len()))
                );
            }
            locals.push(local);
        }
        let mut blocks = Vec::new();
        while !self.eat("}") {
            let label = self.ident()?;
            let expected = format!("bb{}", blocks.len());
            if label != expected {
                return Err(self.error(format!("expected `{expected}:`, found `{label}`")));
            }
            self.expect(":")?;
            blocks.push(self.block()?);
        }
        Ok(Function {
            symbol,
            linkage,
            abi,
            params,
            locals,
            result,
            blocks,
            loc,
            instance,
        })
    }

    /// `_N: type ["name"]`.
    fn local(&mut self, _: usize) -> Result<(usize, Local)> {
        let number = self.local_number()?;
        self.expect(":")?;
        let ty = self.ty()?;
        self.skip_space();
        let name = if self.peek() == Some('"') {
            Some(self.string()?)
        } else {
            None
        };
        Ok((number as usize, Local { ty, name }))
    }

    fn block(&mut self) -> Result<Block> {
        let mut statements = Vec::new();
        loop {
            self.skip_space();
            if let Some(kind) = self.terminator()? {
                let loc = self.at_loc()?;
                return Ok(Block {
                    statements,
                    terminator: Terminator { kind, loc },
                    inlined_at: None,
                });
            }
            let kind = if self.eat_word("drop") {
                StatementKind::Drop(self.place()?)
            } else if self.eat_word("free") {
                StatementKind::Free(self.place()?)
            } else if self.eat_word("resize") {
                let buffer = self.place()?;
                self.expect(",")?;
                let (old, new) = self.two_operands()?;
                StatementKind::Resize {
                    buffer,
                    old,
                    new,
                    ok: None,
                }
            } else if self.eat_word("try_resize") {
                let ok = self.place()?;
                self.expect(",")?;
                let buffer = self.place()?;
                self.expect(",")?;
                let (old, new) = self.two_operands()?;
                StatementKind::Resize {
                    buffer,
                    old,
                    new,
                    ok: Some(ok),
                }
            } else if self.word_ahead("table_resize") || self.word_ahead("try_table_resize") {
                let ok = if self.eat_word("try_table_resize") {
                    let ok = self.place()?;
                    self.expect(",")?;
                    Some(ok)
                } else {
                    self.expect_word("table_resize")?;
                    None
                };
                let row = self.type_ref()?;
                let columns = self.place()?;
                self.expect(",")?;
                let count = self.operand()?;
                self.expect(",")?;
                let (old, new) = self.two_operands()?;
                StatementKind::TableResize {
                    row,
                    columns,
                    count,
                    old,
                    new,
                    ok,
                }
            } else if self.eat_word("atomic_store") {
                let place = self.place()?;
                self.expect(",")?;
                StatementKind::AtomicStore(place, self.operand()?)
            } else if self.eat_word("move_slots") {
                let from = self.place()?;
                self.expect(",")?;
                let to = self.place()?;
                self.expect(",")?;
                StatementKind::MoveSlots {
                    from,
                    to,
                    count: self.operand()?,
                }
            } else {
                let place = self.place()?;
                self.expect("=")?;
                StatementKind::Assign(place, self.rvalue()?)
            };
            let loc = self.at_loc()?;
            statements.push(Statement { kind, loc });
        }
    }

    fn terminator(&mut self) -> Result<Option<TerminatorKind>> {
        let kind = if self.eat_word("goto") {
            TerminatorKind::Goto(self.block_ref()?)
        } else if self.eat_word("branch") {
            let condition = self.operand()?;
            self.expect(",")?;
            let then = self.block_ref()?;
            self.expect(",")?;
            let otherwise = self.block_ref()?;
            TerminatorKind::Branch {
                condition,
                then,
                otherwise,
            }
        } else if self.eat_word("switch") {
            let value = self.operand()?;
            self.expect("[")?;
            let cases = self.list("]", |p| {
                let value = p.integer()?;
                p.expect("=>")?;
                Ok((value, p.block_ref()?))
            })?;
            self.expect_word("else")?;
            TerminatorKind::Switch {
                value,
                cases,
                default: self.block_ref()?,
            }
        } else if self.eat_word("call") {
            let callee = if self.eat_word("dyn") {
                Callee::Dynamic(self.u32()?)
            } else if self.eat_word("indirect") {
                Callee::Indirect(self.operand()?)
            } else {
                Callee::Direct(self.sigil_name('@')?)
            };
            self.expect("(")?;
            let args = self.list(")", |p| p.operand())?;
            let destination = if self.eat("->") {
                Some(self.place()?)
            } else {
                None
            };
            let next = if self.eat_word("then") {
                Some(self.block_ref()?)
            } else {
                None
            };
            TerminatorKind::Call {
                callee,
                args,
                destination,
                next,
            }
        } else if self.eat_word("return") {
            TerminatorKind::Return(self.operand()?)
        } else if self.eat_word("abort") {
            let word = self.ident()?;
            TerminatorKind::Abort(match word.as_str() {
                "overflow" => AbortKind::Overflow,
                "divide_by_zero" => AbortKind::DivideByZero,
                "unreachable" => AbortKind::Unreachable,
                "assert" => AbortKind::Assert(None),
                "assert_sides" => {
                    let left = self.operand()?;
                    self.expect(",")?;
                    AbortKind::Assert(Some((left, self.operand()?)))
                }
                "panic" => AbortKind::Panic(self.operand()?),
                "boundary" => AbortKind::Boundary(self.operand()?),
                "bounds" => {
                    let index = self.operand()?;
                    self.expect(",")?;
                    AbortKind::Bounds {
                        index,
                        length: self.operand()?,
                    }
                }
                _ => return Err(self.error(format!("unknown abort `{word}`"))),
            })
        } else {
            return Ok(None);
        };
        Ok(Some(kind))
    }

    fn rvalue(&mut self) -> Result<Rvalue> {
        self.skip_space();
        if self.word_ahead("copy") || self.word_ahead("move") || self.word_ahead("const") {
            return Ok(Rvalue::Use(self.operand()?));
        }
        let word = self.ident()?;
        if let Some((op, _)) = BIN_OPS.iter().find(|(_, name)| *name == word) {
            let (left, right) = self.two_operands()?;
            return Ok(Rvalue::Binary(*op, left, right));
        }
        if let Some((op, _)) = CMP_OPS.iter().find(|(_, name)| *name == word) {
            let (left, right) = self.two_operands()?;
            return Ok(Rvalue::Compare(*op, left, right));
        }
        Ok(match word.as_str() {
            "checked" => {
                let name = self.ident()?;
                let op = BIN_OPS
                    .iter()
                    .find(|(_, n)| *n == name)
                    .map(|(op, _)| *op)
                    .ok_or_else(|| self.error(format!("unknown operation `{name}`")))?;
                let (left, right) = self.two_operands()?;
                Rvalue::Checked(op, left, right)
            }
            "neg" => Rvalue::Unary(UnOp::Neg, self.operand()?),
            "not" => Rvalue::Unary(UnOp::Not, self.operand()?),
            "floor" => Rvalue::Unary(UnOp::Floor, self.operand()?),
            "ceil" => Rvalue::Unary(UnOp::Ceil, self.operand()?),
            "round" => Rvalue::Unary(UnOp::Round, self.operand()?),
            "trunc" => Rvalue::Unary(UnOp::Trunc, self.operand()?),
            "cast" => {
                let name = self.ident()?;
                let kind = CASTS
                    .iter()
                    .find(|(_, n)| *n == name)
                    .map(|(kind, _)| *kind)
                    .ok_or_else(|| self.error(format!("unknown cast `{name}`")))?;
                let operand = self.operand()?;
                self.expect_word("as")?;
                Rvalue::Cast(kind, operand, self.ty()?)
            }
            "ref" => {
                let mutable = self.eat_word("mut");
                Rvalue::Ref {
                    mutable,
                    place: self.place()?,
                }
            }
            "record" => {
                let index = self.type_ref()?;
                self.expect("(")?;
                Rvalue::Aggregate(
                    AggregateKind::Record(index),
                    self.list(")", |p| p.operand())?,
                )
            }
            "tuple" => {
                self.expect("(")?;
                Rvalue::Aggregate(AggregateKind::Tuple, self.list(")", |p| p.operand())?)
            }
            "box" => {
                self.expect("(")?;
                Rvalue::Aggregate(AggregateKind::Box, self.list(")", |p| p.operand())?)
            }
            "variant" => {
                let index = self.type_ref()?;
                let name = self.variant_name()?;
                let variant = self
                    .variant_names
                    .get(index as usize)
                    .and_then(|names| names.iter().position(|n| *n == name))
                    .ok_or_else(|| {
                        self.error(format!("no variant `{name}` declared before here"))
                    })?;
                self.expect("(")?;
                Rvalue::Aggregate(
                    AggregateKind::Variant(index, variant as u32),
                    self.list(")", |p| p.operand())?,
                )
            }
            "array" => {
                let element = self.ty()?;
                self.expect("[")?;
                Rvalue::Aggregate(
                    AggregateKind::Array(element),
                    self.list("]", |p| p.operand())?,
                )
            }
            "discriminant" => Rvalue::Discriminant(self.place()?),
            "atomic_load" => Rvalue::AtomicLoad(self.place()?),
            "atomic_rmw" => {
                let name = self.ident()?;
                let op = ATOMIC_OPS
                    .iter()
                    .find(|(_, n)| *n == name)
                    .map(|(op, _)| *op)
                    .ok_or_else(|| self.error(format!("unknown atomic operation `{name}`")))?;
                let place = self.place()?;
                self.expect(",")?;
                Rvalue::AtomicRmw(op, place, self.operand()?)
            }
            "cmpxchg" => {
                let place = self.place()?;
                self.expect(",")?;
                let (expected, new) = self.two_operands()?;
                Rvalue::CompareExchange {
                    place,
                    expected,
                    new,
                }
            }
            "make_dyn" => {
                let pointer = self.operand()?;
                self.expect(",")?;
                self.expect_word("vtable")?;
                Rvalue::MakeDyn {
                    pointer,
                    vtable: self.u32()?,
                }
            }
            "length" => Rvalue::Length(self.operand()?),
            "repeat" => {
                let operand = self.operand()?;
                self.expect(",")?;
                self.skip_space();
                Rvalue::Repeat(operand, self.digits_u64()?)
            }
            "column" => {
                let row = self.type_ref()?;
                let column = self.u32()?;
                self.expect(",")?;
                let columns = self.operand()?;
                self.expect(",")?;
                Rvalue::Column {
                    row,
                    column,
                    columns,
                    capacity: self.operand()?,
                }
            }
            "empty" | "reserve" => {
                let ty = self.ty()?;
                let arena = if self.eat_word("in") {
                    Some(self.operand()?)
                } else {
                    None
                };
                if word == "empty" {
                    Rvalue::EmptyBuffer(ty, arena)
                } else {
                    Rvalue::Reserve(ty, arena)
                }
            }
            "slice" | "str" => {
                let kind = if word == "str" {
                    SliceKind::Text
                } else if self.eat_word("mut") {
                    SliceKind::Mutable
                } else {
                    SliceKind::Shared
                };
                let start = self.place()?;
                self.expect(",")?;
                Rvalue::MakeSlice {
                    kind,
                    start,
                    length: self.operand()?,
                }
            }
            _ => return Err(self.error(format!("unknown operation `{word}`"))),
        })
    }

    fn two_operands(&mut self) -> Result<(Operand, Operand)> {
        let left = self.operand()?;
        self.expect(",")?;
        Ok((left, self.operand()?))
    }

    fn operand(&mut self) -> Result<Operand> {
        if self.eat_word("copy") {
            Ok(Operand::Copy(self.place()?))
        } else if self.eat_word("move") {
            Ok(Operand::Move(self.place()?))
        } else if self.eat_word("const") {
            Ok(Operand::Const(self.constant()?))
        } else {
            Err(self.error("expected `copy`, `move` or `const`"))
        }
    }

    /// A constant after `const`.
    fn constant(&mut self) -> Result<Constant> {
        let word = self.ident()?;
        if let Some(kind) = int_kind(&word) {
            if kind.width().held_as_bits() {
                // Written unsigned, held as its bits (04 §11.02.06).
                let text = self.word_of_digits();
                return text
                    .parse::<u128>()
                    .map(|value| Constant::Int(value as i128, kind))
                    .map_err(|_| self.error(format!("expected a u128, found `{text}`")));
            }
            return Ok(Constant::Int(self.integer()?, kind));
        }
        Ok(match word.as_str() {
            "unit" => Constant::Unit,
            "true" => Constant::Bool(true),
            "false" => Constant::Bool(false),
            "char" => {
                let code = self.integer()?;
                let c = u32::try_from(code)
                    .ok()
                    .and_then(char::from_u32)
                    .ok_or_else(|| self.error(format!("{code} is not a Unicode scalar")))?;
                Constant::Char(c)
            }
            "f16" | "f32" | "f64" => {
                let kind = match word.as_str() {
                    "f16" => FloatKind::F16,
                    "f32" => FloatKind::F32,
                    _ => FloatKind::F64,
                };
                self.skip_space();
                let start = self.at;
                while self
                    .peek()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'))
                {
                    self.at += 1;
                }
                let text: String = self.chars[start..self.at].iter().collect();
                let value = text
                    .parse::<f64>()
                    .map_err(|_| self.error(format!("`{text}` is not a float")))?;
                Constant::Float(value, kind)
            }
            "str" => Constant::Str(self.string()?),
            "bytes" => {
                let digits = self.string()?;
                let pairs: Option<Vec<u8>> = digits
                    .as_bytes()
                    .chunks(2)
                    .map(|pair| {
                        std::str::from_utf8(pair)
                            .ok()
                            .filter(|pair| pair.len() == 2)
                            .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                    })
                    .collect();
                Constant::Bytes(
                    pairs.ok_or_else(|| self.error(format!("`{digits}` is not hex bytes")))?,
                )
            }
            "fn" => Constant::Function(self.sigil_name('@')?),
            _ => return Err(self.error(format!("unknown constant `{word}`"))),
        })
    }

    fn place(&mut self) -> Result<Place> {
        self.skip_space();
        let root = if self.peek() == Some('$') {
            Root::Global(self.sigil_name('$')?)
        } else {
            Root::Local(self.local_number()?)
        };
        let mut projections = Vec::new();
        loop {
            match self.peek() {
                Some('.') if self.peek_at(1) == Some('*') => {
                    self.at += 2;
                    projections.push(Projection::Deref);
                }
                Some('.') => {
                    self.at += 1;
                    projections.push(Projection::Field(self.digits()?));
                }
                Some(':') if self.peek_at(1).is_some_and(|c| c.is_ascii_digit()) => {
                    self.at += 1;
                    projections.push(Projection::Variant(self.digits()?));
                }
                Some('[') => {
                    self.at += 1;
                    let local = self.local_number()?;
                    self.expect("]")?;
                    projections.push(Projection::Index(local));
                }
                _ => return Ok(Place { root, projections }),
            }
        }
    }

    fn ty(&mut self) -> Result<IrType> {
        self.skip_space();
        match self.peek() {
            Some('&') => {
                self.at += 1;
                let mutable = self.eat_word("mut");
                Ok(IrType::ptr(mutable, self.ty()?))
            }
            Some('[') => {
                self.at += 1;
                let element = self.ty()?;
                if self.eat(";") {
                    self.skip_space();
                    let length = self.digits_u64()?;
                    self.expect("]")?;
                    Ok(IrType::Array(Box::new(element), length))
                } else {
                    self.expect("]")?;
                    Ok(IrType::Slice(Box::new(element)))
                }
            }
            Some('(') => {
                self.at += 1;
                let mut elements = Vec::new();
                let mut trailing_comma = false;
                loop {
                    if self.eat(")") {
                        break;
                    }
                    elements.push(self.ty()?);
                    trailing_comma = self.eat(",");
                    if !trailing_comma {
                        self.expect(")")?;
                        break;
                    }
                }
                if elements.len() == 1 && !trailing_comma {
                    return Err(self.error("a one-element tuple type is written `(T,)`"));
                }
                Ok(IrType::Tuple(elements))
            }
            Some('%') => Ok(IrType::Named(self.type_ref()?)),
            _ => {
                let word = self.ident()?;
                if let Some(kind) = int_kind(&word) {
                    return Ok(IrType::Int(kind));
                }
                Ok(match word.as_str() {
                    "unit" => IrType::Unit,
                    "never" => IrType::Never,
                    "bool" => IrType::Bool,
                    "char" => IrType::Char,
                    "str" => IrType::Str,
                    "f16" => IrType::Float(FloatKind::F16),
                    "f32" => IrType::Float(FloatKind::F32),
                    "f64" => IrType::Float(FloatKind::F64),
                    "fn" => IrType::Fn(Box::new(self.signature_rest()?)),
                    "dyn" => IrType::Dyn(self.dyn_ref()?),
                    "box" => IrType::Box(Box::new(self.ty()?)),
                    "buffer" => IrType::Buffer(Box::new(self.ty()?)),
                    "arena_box" => IrType::ArenaBox(Box::new(self.ty()?)),
                    "arena_buffer" => IrType::ArenaBuffer(Box::new(self.ty()?)),
                    _ => return Err(self.error(format!("unknown type `{word}`"))),
                })
            }
        }
    }

    fn type_ref(&mut self) -> Result<u32> {
        let name = self.sigil_name('%')?;
        self.type_names
            .get(&name)
            .copied()
            .ok_or_else(|| self.error(format!("type %{name} is not declared")))
    }

    fn dyn_ref(&mut self) -> Result<u32> {
        let name = self.sigil_name('!')?;
        self.dyn_names
            .get(&name)
            .copied()
            .ok_or_else(|| self.error(format!("dyn !{name} is not declared")))
    }

    fn at_loc(&mut self) -> Result<Option<Loc>> {
        if !self.eat_word("at") {
            return Ok(None);
        }
        self.skip_space();
        let file = self.digits()?;
        self.expect_raw(':')?;
        let start = self.digits()?;
        self.expect_raw('.')?;
        self.expect_raw('.')?;
        let end = self.digits()?;
        Ok(Some(Loc { file, start, end }))
    }

    fn block_ref(&mut self) -> Result<u32> {
        let word = self.ident()?;
        word.strip_prefix("bb")
            .and_then(|n| n.parse().ok())
            .ok_or_else(|| self.error(format!("expected a block `bbN`, found `{word}`")))
    }

    fn local_number(&mut self) -> Result<u32> {
        self.skip_space();
        self.expect_raw('_')?;
        self.digits()
    }

    /// Items separated by commas, through `close`.
    fn list<T>(
        &mut self,
        close: &str,
        mut item: impl FnMut(&mut Self) -> Result<T>,
    ) -> Result<Vec<T>> {
        let mut items = Vec::new();
        if self.eat(close) {
            return Ok(items);
        }
        loop {
            items.push(item(self)?);
            if self.eat(close) {
                return Ok(items);
            }
            self.expect(",")?;
        }
    }

    /// `name` or `"quoted name"` after `sigil`.
    fn sigil_name(&mut self, sigil: char) -> Result<String> {
        self.skip_space();
        self.expect_raw(sigil)?;
        if self.peek() == Some('"') {
            return self.string();
        }
        let start = self.at;
        while self
            .peek()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
        {
            self.at += 1;
        }
        if start == self.at {
            return Err(self.error(format!("expected a name after `{sigil}`")));
        }
        Ok(self.chars[start..self.at].iter().collect())
    }

    fn ident(&mut self) -> Result<String> {
        self.skip_space();
        let start = self.at;
        while self
            .peek()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            self.at += 1;
        }
        if start == self.at {
            return Err(self.error("expected a word"));
        }
        Ok(self.chars[start..self.at].iter().collect())
    }

    /// A variant's name: a word, or a quoted literal variant's text.
    fn variant_name(&mut self) -> Result<String> {
        self.skip_space();
        if self.peek() == Some('"') {
            self.string()
        } else {
            self.ident()
        }
    }

    fn string(&mut self) -> Result<String> {
        self.skip_space();
        self.expect_raw('"')?;
        let mut out = String::new();
        loop {
            let c = self
                .peek()
                .ok_or_else(|| self.error("unterminated string"))?;
            self.at += 1;
            match c {
                '"' => return Ok(out),
                '\\' => {
                    let escape = self
                        .peek()
                        .ok_or_else(|| self.error("unterminated string"))?;
                    self.at += 1;
                    out.push(match escape {
                        '"' => '"',
                        '\\' => '\\',
                        'n' => '\n',
                        'r' => '\r',
                        't' => '\t',
                        'u' => {
                            self.expect_raw('{')?;
                            let start = self.at;
                            while self.peek().is_some_and(|c| c.is_ascii_hexdigit()) {
                                self.at += 1;
                            }
                            let hex: String = self.chars[start..self.at].iter().collect();
                            self.expect_raw('}')?;
                            u32::from_str_radix(&hex, 16)
                                .ok()
                                .and_then(char::from_u32)
                                .ok_or_else(|| self.error(format!("bad escape `\\u{{{hex}}}`")))?
                        }
                        other => return Err(self.error(format!("bad escape `\\{other}`"))),
                    });
                }
                c => out.push(c),
            }
        }
    }

    /// A signed decimal integer.
    fn integer(&mut self) -> Result<i128> {
        self.skip_space();
        let negative = self.peek() == Some('-');
        if negative {
            self.at += 1;
        }
        let text = self.word_of_digits();
        let text = if negative { format!("-{text}") } else { text };
        text.parse()
            .map_err(|_| self.error(format!("expected an integer, found `{text}`")))
    }

    /// The digits at the cursor, after spaces.
    fn word_of_digits(&mut self) -> String {
        self.skip_space();
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.at += 1;
        }
        self.chars[start..self.at].iter().collect()
    }

    fn u32(&mut self) -> Result<u32> {
        self.skip_space();
        self.digits()
    }

    fn digits(&mut self) -> Result<u32> {
        let value = self.digits_u64()?;
        u32::try_from(value).map_err(|_| self.error("number too large"))
    }

    fn digits_u64(&mut self) -> Result<u64> {
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.at += 1;
        }
        let text: String = self.chars[start..self.at].iter().collect();
        text.parse().map_err(|_| self.error("expected a number"))
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.chars.get(self.at + offset).copied()
    }

    fn at_end(&mut self) -> bool {
        self.skip_space();
        self.at >= self.chars.len()
    }

    fn skip_space(&mut self) {
        loop {
            match self.peek() {
                Some(c) if c.is_whitespace() => self.at += 1,
                Some('/') if self.peek_at(1) == Some('/') => self.skip_line(),
                _ => return,
            }
        }
    }

    fn skip_line(&mut self) {
        while let Some(c) = self.peek() {
            self.at += 1;
            if c == '\n' {
                return;
            }
        }
    }

    fn word_ahead(&self, word: &str) -> bool {
        let end = self.at + word.chars().count();
        end <= self.chars.len()
            && self.chars[self.at..end].iter().copied().eq(word.chars())
            && !self
                .chars
                .get(end)
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
    }

    fn eat_word(&mut self, word: &str) -> bool {
        self.skip_space();
        if self.word_ahead(word) {
            self.at += word.chars().count();
            true
        } else {
            false
        }
    }

    fn expect_word(&mut self, word: &str) -> Result<()> {
        if self.eat_word(word) {
            Ok(())
        } else {
            Err(self.error(format!("expected `{word}`")))
        }
    }

    fn eat(&mut self, symbol: &str) -> bool {
        self.skip_space();
        let end = self.at + symbol.chars().count();
        if end <= self.chars.len() && self.chars[self.at..end].iter().copied().eq(symbol.chars()) {
            self.at = end;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, symbol: &str) -> Result<()> {
        if self.eat(symbol) {
            Ok(())
        } else {
            Err(self.error(format!("expected `{symbol}`")))
        }
    }

    /// `c` at exactly this position, with no space before it.
    fn expect_raw(&mut self, c: char) -> Result<()> {
        if self.peek() == Some(c) {
            self.at += 1;
            Ok(())
        } else {
            Err(self.error(format!("expected `{c}`")))
        }
    }

    fn error(&self, message: impl Into<String>) -> ParseError {
        let before = &self.chars[..self.at.min(self.chars.len())];
        let line = before.iter().filter(|c| **c == '\n').count() + 1;
        let column = before.iter().rev().take_while(|c| **c != '\n').count() + 1;
        ParseError {
            line,
            column,
            message: message.into(),
        }
    }
}

fn int_kind(word: &str) -> Option<IntKind> {
    IntKind::ALL.into_iter().find(|kind| kind.name() == word)
}
