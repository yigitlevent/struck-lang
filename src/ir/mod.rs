//! The typed intermediate representation (04 §11.02).
//!
//! A module is a list of functions over typed locals. A function body is a
//! list of basic blocks; each block holds statements and ends in one
//! terminator. Values live in places (`_3.0.*`), not in SSA registers:
//! `clang` builds SSA from them. Lowering produces it, every pass
//! keeps it valid ([`verify`]), and the LLVM backend reads it.
//!
//! The IR is backend-neutral and keeps what later stages need: source
//! locations ([`Loc`]), the source type behind each aggregate
//! ([`TypeDef::name`]) and ABI attributes ([`Abi`], [`Linkage`]). It has a
//! text form: [`print_module`] and [`parse_module`] round-trip.

pub mod layout;
mod parse;
mod print;
mod verify;

#[cfg(test)]
mod tests;

pub use parse::{parse_module, ParseError};
pub use print::{print_module, type_text};
pub use verify::{verify, VerifyError, VerifyErrorKind};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Module {
    /// Source files, by index: a [`Loc`] names one.
    pub files: Vec<String>,
    /// Records and unions, referred to by index ([`IrType::Named`]).
    pub types: Vec<TypeDef>,
    /// `dyn` types, referred to by index ([`IrType::Dyn`]).
    pub dyns: Vec<DynDef>,
    pub vtables: Vec<Vtable>,
    pub globals: Vec<Global>,
    /// Foreign functions this module calls.
    pub externs: Vec<Extern>,
    pub functions: Vec<Function>,
}

/// A source range: a file index and byte offsets.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Loc {
    pub file: u32,
    pub start: u32,
    pub end: u32,
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum IntKind {
    I8,
    I16,
    I32,
    I64,
    I128,
    Isize,
    U8,
    U16,
    U32,
    U64,
    U128,
    Usize,
}

impl IntKind {
    pub const ALL: [IntKind; 12] = [
        IntKind::I8,
        IntKind::I16,
        IntKind::I32,
        IntKind::I64,
        IntKind::I128,
        IntKind::Isize,
        IntKind::U8,
        IntKind::U16,
        IntKind::U32,
        IntKind::U64,
        IntKind::U128,
        IntKind::Usize,
    ];

    pub fn name(self) -> &'static str {
        match self {
            IntKind::I8 => "i8",
            IntKind::I16 => "i16",
            IntKind::I32 => "i32",
            IntKind::I64 => "i64",
            IntKind::I128 => "i128",
            IntKind::Isize => "isize",
            IntKind::U8 => "u8",
            IntKind::U16 => "u16",
            IntKind::U32 => "u32",
            IntKind::U64 => "u64",
            IntKind::U128 => "u128",
            IntKind::Usize => "usize",
        }
    }

    pub fn signed(self) -> bool {
        matches!(
            self,
            IntKind::I8
                | IntKind::I16
                | IntKind::I32
                | IntKind::I64
                | IntKind::I128
                | IntKind::Isize
        )
    }

    /// The width in bits; `isize` and `usize` are 64 bits on every target
    /// this IR is lowered for so far (04 §11.02).
    pub fn bits(self) -> u32 {
        match self {
            IntKind::I8 | IntKind::U8 => 8,
            IntKind::I16 | IntKind::U16 => 16,
            IntKind::I32 | IntKind::U32 => 32,
            IntKind::I64 | IntKind::U64 | IntKind::Isize | IntKind::Usize => 64,
            IntKind::I128 | IntKind::U128 => 128,
        }
    }

    /// The type's sign and width, for the shared integer rules.
    pub fn width(self) -> crate::integer::Width {
        crate::integer::Width {
            signed: self.signed(),
            bits: self.bits() as u16,
        }
    }

    /// Whether `value` is a value of this type. A `u128` is held as its
    /// bits, so every `i128` is one (04 §11.02.06).
    pub fn holds(self, value: i128) -> bool {
        self.width().held_as_bits() || self.width().fits(value)
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum FloatKind {
    /// A float for storage only (06 §15.09.06).
    F16,
    F32,
    F64,
}

impl FloatKind {
    pub fn name(self) -> &'static str {
        match self {
            FloatKind::F16 => "f16",
            FloatKind::F32 => "f32",
            FloatKind::F64 => "f64",
        }
    }

    pub fn bits(self) -> u32 {
        match self {
            FloatKind::F16 => 16,
            FloatKind::F32 => 32,
            FloatKind::F64 => 64,
        }
    }
}

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum IrType {
    Unit,
    /// The result of a call that never returns.
    Never,
    Bool,
    Char,
    Int(IntKind),
    Float(FloatKind),
    /// `&T` or `&mut T`. A pointer to `str`, `[T]` or a `dyn` type carries a
    /// length or a vtable next to the address.
    Ptr {
        mutable: bool,
        target: Box<IrType>,
    },
    /// `[T; N]`.
    Array(Box<IrType>, u64),
    /// `[T]`: unsized, only behind a pointer.
    Slice(Box<IrType>),
    /// UTF-8 text: unsized, only behind a pointer.
    Str,
    Tuple(Vec<IrType>),
    /// A function pointer.
    Fn(Box<Signature>),
    /// A record or union of [`Module::types`].
    Named(u32),
    /// `Box<T>`: the address of one heap value it owns. Dropping it drops
    /// the value, then frees the memory; `.*` is the value.
    Box(Box<IrType>),
    /// `Box<T, Arena>`: the address of one value in an arena. Dropping it
    /// drops the value and frees nothing: the arena frees its memory.
    ArenaBox(Box<IrType>),
    /// A `dyn` type of [`Module::dyns`]: unsized, only behind a pointer.
    Dyn(u32),
    /// `RawBuffer<T>`: the address of `T` slots the standard library
    /// manages. It owns nothing and is copied freely; `[_i]` is slot `i`,
    /// with no bounds check.
    Buffer(Box<IrType>),
    /// `RawBuffer<T, Arena>`: a buffer's address, then its arena's. Its
    /// memory comes from the arena, which frees it.
    ArenaBuffer(Box<IrType>),
}

impl IrType {
    pub fn ptr(mutable: bool, target: IrType) -> IrType {
        IrType::Ptr {
            mutable,
            target: Box::new(target),
        }
    }

    /// Whether a value of this type can be held in a local.
    pub fn is_sized(&self) -> bool {
        !matches!(self, IrType::Slice(_) | IrType::Str | IrType::Dyn(_))
    }
}

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Signature {
    pub params: Vec<IrType>,
    pub result: IrType,
}

/// A record or union, after monomorphization: `name` is the source type it
/// came from, with its arguments (`main.Pair<i32, f64>`).
#[derive(Clone, Debug, PartialEq)]
pub struct TypeDef {
    pub name: String,
    pub repr: Repr,
    /// `@align(N)` on a record: its alignment, above its fields'; the
    /// trailing padding grows to it, the field offsets don't move.
    pub align: Option<u64>,
    /// A record's fields marked `@flatten`, in order: in a table each
    /// gets one column per field of its record type (02 §07.01).
    pub flatten: Vec<u32>,
    pub kind: TypeDefKind,
    /// The type's destructor, which takes `&mut` of the type and returns
    /// unit. `drop` of a value runs it first, then drops the fields in
    /// reverse declaration order (02 §06.05).
    pub drop: Option<String>,
    /// A standard collection (`Vec`, `String`): a record whose fields are
    /// a buffer, the count of slots in use and the capacity. Dropping one
    /// drops its elements, last first, and frees the buffer; it is shown
    /// as a list or as text, and its destruction is not logged.
    pub collection: Option<Collection>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Collection {
    /// Shown as `[a, b]`.
    List,
    /// UTF-8 bytes, shown as a quoted string.
    Text,
    /// The prelude's `Arena`: dropping it frees its memory
    /// (`struck_arena_free`); it is shown as `Arena`.
    Arena,
    /// A `Table<T>` (02 §07.01): one allocation holding a column per field
    /// of the row record (the type index), each `capacity` slots long.
    Table(u32),
    /// A `Handle<T>`: its generation is never 0, so a union uses its
    /// eight bytes as a niche. It needs no drop.
    Handle,
    /// The prelude's `RawCell<T>` (02 §06.04): a record whose fields stay
    /// writable when it is reached through `&T`. It is otherwise an
    /// ordinary record: its fields are dropped and shown as any record's.
    Cell,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Repr {
    /// The compiler chooses (02 §07.05).
    Default,
    /// `@repr(C)`.
    C,
    /// `@repr(u8)` and the other integer types: a union with numeric codes.
    Int(IntKind),
}

#[derive(Clone, Debug, PartialEq)]
pub enum TypeDefKind {
    Record(Vec<Field>),
    Union(Vec<Variant>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: String,
    pub ty: IrType,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Variant {
    pub name: String,
    /// The numeric code, on a union with codes only.
    pub code: Option<i128>,
    pub fields: Vec<Field>,
}

/// A `dyn` type: the signatures of its methods, without the receiver.
#[derive(Clone, Debug, PartialEq)]
pub struct DynDef {
    pub name: String,
    pub methods: Vec<Signature>,
}

/// The methods of one type for one `dyn` type, in the `dyn` type's order.
/// Each method's first parameter is a pointer to `ty`.
#[derive(Clone, Debug, PartialEq)]
pub struct Vtable {
    pub dyn_type: u32,
    pub ty: IrType,
    pub methods: Vec<String>,
    /// Destroys a `ty` through `&mut ty`; `None` when it has nothing to do.
    pub drop: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Linkage {
    /// Hidden; mangled `_S…` (04 §11.02).
    Internal,
    /// Visible to other objects under its C or `@link_name` name.
    Export,
    /// Defined in another object; globals only (functions use [`Extern`]).
    Import,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Abi {
    Struck,
    C,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Global {
    pub symbol: String,
    pub ty: IrType,
    pub mutable: bool,
    pub linkage: Linkage,
    /// The initial value. An imported global has none; a mutable one
    /// without one starts zeroed, for a function to store its value on
    /// first use.
    pub init: Option<Constant>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Extern {
    pub symbol: String,
    pub abi: Abi,
    pub signature: Signature,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Function {
    pub symbol: String,
    pub linkage: Linkage,
    pub abi: Abi,
    /// The first `params` locals are the parameters.
    pub params: u32,
    pub locals: Vec<Local>,
    pub result: IrType,
    pub blocks: Vec<Block>,
    pub loc: Option<Loc>,
    /// The generic function this one instantiates.
    pub instance: Option<Instance>,
}

impl Function {
    pub fn signature(&self) -> Signature {
        Signature {
            params: self.locals[..self.params as usize]
                .iter()
                .map(|local| local.ty.clone())
                .collect(),
            result: self.result.clone(),
        }
    }

    /// The code-size cost reported for an instantiation: its statements
    /// and terminators.
    pub fn size(&self) -> usize {
        self.blocks
            .iter()
            .map(|block| block.statements.len() + 1)
            .sum()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Instance {
    /// The generic declaration, by its source path (`main.wrap`).
    pub generic: String,
    pub arguments: Vec<IrType>,
}

/// One generic instantiation and what it costs in code.
#[derive(Clone, Debug, PartialEq)]
pub struct InstantiationCost {
    pub symbol: String,
    pub generic: String,
    pub arguments: Vec<IrType>,
    pub size: usize,
}

/// One column of a table: a field of its row record, or a field of a
/// flattened field's record (02 §07.01).
#[derive(Clone, Debug, PartialEq)]
pub struct TableColumn {
    /// The row record's field.
    pub field: u32,
    /// The field of `field`'s record, when `field` is flattened.
    pub sub: Option<u32>,
    /// `position.x` for a subfield.
    pub name: String,
    pub ty: IrType,
}

impl Module {
    /// The columns of a table of `row`, in order: each field of the row
    /// record, a flattened one as one column per field of its record.
    /// `None` when `row` isn't a record, or a flattened field isn't one.
    pub fn table_columns(&self, row: u32) -> Option<Vec<TableColumn>> {
        let def = self.types.get(row as usize)?;
        let TypeDefKind::Record(fields) = &def.kind else {
            return None;
        };
        let mut columns = Vec::new();
        for (index, field) in fields.iter().enumerate() {
            if !def.flatten.contains(&(index as u32)) {
                columns.push(TableColumn {
                    field: index as u32,
                    sub: None,
                    name: field.name.clone(),
                    ty: field.ty.clone(),
                });
                continue;
            }
            let IrType::Named(inner) = &field.ty else {
                return None;
            };
            let TypeDefKind::Record(subfields) = &self.types.get(*inner as usize)?.kind else {
                return None;
            };
            for (sub, subfield) in subfields.iter().enumerate() {
                columns.push(TableColumn {
                    field: index as u32,
                    sub: Some(sub as u32),
                    name: format!("{}.{}", field.name, subfield.name),
                    ty: subfield.ty.clone(),
                });
            }
        }
        Some(columns)
    }

    /// Whether dropping a value of `ty` runs anything: a destructor of its
    /// own or of a value it holds.
    pub fn needs_drop(&self, ty: &IrType) -> bool {
        match ty {
            IrType::Tuple(elements) => elements.iter().any(|element| self.needs_drop(element)),
            IrType::Box(_) | IrType::ArenaBox(_) => true,
            IrType::Named(index) => self.types.get(*index as usize).is_some_and(|def| {
                def.drop.is_some()
                    || def
                        .collection
                        .is_some_and(|c| !matches!(c, Collection::Handle | Collection::Cell))
                    || match &def.kind {
                        TypeDefKind::Record(fields) => {
                            fields.iter().any(|field| self.needs_drop(&field.ty))
                        }
                        TypeDefKind::Union(variants) => variants.iter().any(|variant| {
                            variant
                                .fields
                                .iter()
                                .any(|field| self.needs_drop(&field.ty))
                        }),
                    }
            }),
            _ => false,
        }
    }

    /// Every generic instantiation, with its code size, in function order.
    pub fn instantiations(&self) -> Vec<InstantiationCost> {
        self.functions
            .iter()
            .filter_map(|function| {
                let instance = function.instance.as_ref()?;
                Some(InstantiationCost {
                    symbol: function.symbol.clone(),
                    generic: instance.generic.clone(),
                    arguments: instance.arguments.clone(),
                    size: function.size(),
                })
            })
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Local {
    pub ty: IrType,
    /// The source name, for debug information.
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub statements: Vec<Statement>,
    pub terminator: Terminator,
    /// A block that inlining copied from a callee: the call site, in the
    /// function the source wrote it in, that the copy replaces (04 §11.04).
    /// The text form doesn't print it.
    pub inlined_at: Option<Loc>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Statement {
    pub kind: StatementKind,
    pub loc: Option<Loc>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StatementKind {
    Assign(Place, Rvalue),
    /// Runs the destructors of the value in the place, which is then
    /// uninitialized.
    Drop(Place),
    /// Frees the memory of the box in the place, whose value was moved
    /// out, without dropping anything; the place is then uninitialized.
    Free(Place),
    /// Resizes the buffer in the place from `old` slots to `new`, keeping
    /// the first of them, and stores its new address there. From 0 it
    /// allocates, to 0 it frees; out of memory aborts. With `ok` (a
    /// `bool` place), running out of memory leaves the buffer unchanged
    /// and stores `false` there instead (a `try` form).
    Resize {
        buffer: Place,
        old: Operand,
        new: Operand,
        ok: Option<Place>,
    },
    /// Moves `count` slots starting at `from` to start at `to` (both slot
    /// places, `b[_i]`); the ranges may overlap.
    MoveSlots {
        from: Place,
        to: Place,
        count: Operand,
    },
    /// Stores the operand into the integer or pointer place atomically,
    /// sequentially consistent (04 §11.02).
    AtomicStore(Place, Operand),
    /// A table's columns (a `buffer u8` or `arena_buffer u8` place) from
    /// `old` rows of capacity to `new`, keeping the first `count` rows of
    /// each column of the row record `row`; `ok` as for `Resize`.
    TableResize {
        row: u32,
        columns: Place,
        count: Operand,
        old: Operand,
        new: Operand,
        ok: Option<Place>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Terminator {
    pub kind: TerminatorKind,
    pub loc: Option<Loc>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TerminatorKind {
    Goto(u32),
    Branch {
        condition: Operand,
        then: u32,
        otherwise: u32,
    },
    /// Jumps to the block of the case equal to `value`, else `default`.
    Switch {
        value: Operand,
        cases: Vec<(i128, u32)>,
        default: u32,
    },
    /// `destination` takes the result; `next` is `None` for a call that
    /// never returns.
    Call {
        callee: Callee,
        args: Vec<Operand>,
        destination: Option<Place>,
        next: Option<u32>,
    },
    Return(Operand),
    /// Stops the program through the abort report hook (03 §09.05); there is
    /// no unwinding.
    Abort(AbortKind),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Callee {
    /// A function or extern of the module, by symbol.
    Direct(String),
    /// A function pointer.
    Indirect(Operand),
    /// Method `slot` of the `dyn` type the first argument points to.
    Dynamic(u32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum AbortKind {
    Overflow,
    DivideByZero,
    /// An index or range end past the length.
    Bounds {
        index: Operand,
        length: Operand,
    },
    /// `panic(message)`, the message a `&str`.
    Panic(Operand),
    /// A text range end at byte `offset`, which is inside a character:
    /// a panic "byte {offset} is not on a character boundary".
    Boundary(Operand),
    /// A path the frontend proved is never taken.
    Unreachable,
    /// A false `assert` (05 §13.08), with a comparison's two sides, which
    /// the report shows as the interpreter renders them.
    Assert(Option<(Operand, Operand)>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub root: Root,
    pub projections: Vec<Projection>,
}

impl Place {
    pub fn local(index: u32) -> Place {
        Place {
            root: Root::Local(index),
            projections: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Root {
    Local(u32),
    /// A global, by symbol.
    Global(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Projection {
    /// A record's or tuple's field, or the current variant's field.
    Field(u32),
    /// Views a union as one of its variants, by index.
    Variant(u32),
    Deref,
    /// An element of an array or slice, by a `usize` local; the bounds
    /// check is a separate branch.
    Index(u32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Operand {
    Copy(Place),
    /// Reads the value and leaves the place uninitialized.
    Move(Place),
    Const(Constant),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Constant {
    Unit,
    Bool(bool),
    Char(char),
    Int(i128, IntKind),
    Float(f64, FloatKind),
    /// A string literal, as a `&str`.
    Str(String),
    /// Bytes, as a `[u8; N]`: the initial value of an asset's global
    /// (02 §08.02.03). Written as hex digits in the text form.
    Bytes(Vec<u8>),
    /// A function or extern, as a function pointer.
    Function(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Rvalue {
    Use(Operand),
    /// Integer arithmetic wraps; float arithmetic is IEEE.
    Binary(BinOp, Operand, Operand),
    /// Integer `add`, `sub` or `mul` giving `(result, overflowed)`.
    Checked(BinOp, Operand, Operand),
    Unary(UnOp, Operand),
    /// Numbers, `bool`, `char` and sized pointers (by address); `eq` and
    /// `ne` also compare two `&str` by their bytes.
    Compare(CmpOp, Operand, Operand),
    Cast(CastKind, Operand, IrType),
    Ref {
        mutable: bool,
        place: Place,
    },
    Aggregate(AggregateKind, Vec<Operand>),
    /// An array of `count` copies of the `Copy` operand (04 §11.02.15).
    Repeat(Operand, u64),
    /// The index of the variant a union holds, as a `u32`.
    Discriminant(Place),
    /// A pointer to the vtable's type as a pointer to its `dyn` type.
    MakeDyn {
        pointer: Operand,
        vtable: u32,
    },
    /// The length of a `&[T]` (elements) or `&str` (bytes), as a `usize`.
    Length(Operand),
    /// A buffer of no slots: it allocates nothing. With an arena (a
    /// `&Arena`), the buffer is one in that arena.
    EmptyBuffer(IrType, Option<Operand>),
    /// Whether a value of the type can be allocated now (in the arena
    /// `&Arena`, if given): `true` sets the memory aside for the `box`
    /// that follows, which then can't fail (a `try` form).
    Reserve(IrType, Option<Operand>),
    /// A `&[T]`, `&mut [T]` or `&str` of `length` elements starting at the
    /// element place `start` (an index projection, which may be one past
    /// the end).
    MakeSlice {
        kind: SliceKind,
        start: Place,
        length: Operand,
    },
    /// The integer or pointer place's value, read atomically; every atomic
    /// form is sequentially consistent (04 §11.02).
    AtomicLoad(Place),
    /// Changes the integer place atomically by the operand and gives its
    /// old value: integer arithmetic wraps; `xchg` also takes a pointer.
    AtomicRmw(AtomicOp, Place, Operand),
    /// Stores `new` in the integer or pointer place if it holds
    /// `expected`, atomically; gives `(old, stored)`.
    CompareExchange {
        place: Place,
        expected: Operand,
        new: Operand,
    },
    /// Column `column` of a table of the row record `row`: a `buffer` of
    /// the field's type into `columns` (a `buffer u8` or `arena_buffer
    /// u8`) whose table holds `capacity` rows.
    Column {
        row: u32,
        column: u32,
        columns: Operand,
        capacity: Operand,
    },
}

/// The read-modify-write operation of [`Rvalue::AtomicRmw`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AtomicOp {
    Add,
    Sub,
    And,
    Or,
    Xchg,
}

pub(crate) const ATOMIC_OPS: [(AtomicOp, &str); 5] = [
    (AtomicOp::Add, "add"),
    (AtomicOp::Sub, "sub"),
    (AtomicOp::And, "and"),
    (AtomicOp::Or, "or"),
    (AtomicOp::Xchg, "xchg"),
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SliceKind {
    Shared,
    Mutable,
    Text,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    And,
    Or,
    Xor,
    Shl,
    Shr,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UnOp {
    Neg,
    Not,
    /// A float rounded to a whole float, as LLVM's `floor`, `ceil`,
    /// `round` (half away from zero) and `trunc` do (06 §15.09 "Float to
    /// integer").
    Floor,
    Ceil,
    Round,
    Trunc,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CmpOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CastKind {
    /// Between integer types (wrapping or extending), from `bool` or
    /// `char` to an integer, or from a `u32` that is a Unicode scalar value
    /// to `char`.
    IntToInt,
    IntToFloat,
    /// Toward zero, saturating at the bounds, NaN as 0 (06 §15.09).
    FloatToInt,
    FloatToFloat,
    /// A float's bits as the integer of its width, unchanged: how `cmp`
    /// orders floats (04 §11.02.13).
    Bits,
    /// `&[T; N]` to `&[T]`.
    ArrayToSlice,
    /// The same address as another pointer to a sized type, or a buffer:
    /// a raw pointer's `cast` and `offset` (02 §06.06).
    Address,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AggregateKind {
    Record(u32),
    Tuple,
    /// A union value of one variant: type, variant index.
    Variant(u32, u32),
    /// An array of the element type.
    Array(IrType),
    /// A new box holding the one operand; out of memory aborts.
    Box,
}

pub(crate) const BIN_OPS: [(BinOp, &str); 10] = [
    (BinOp::Add, "add"),
    (BinOp::Sub, "sub"),
    (BinOp::Mul, "mul"),
    (BinOp::Div, "div"),
    (BinOp::Rem, "rem"),
    (BinOp::And, "and"),
    (BinOp::Or, "or"),
    (BinOp::Xor, "xor"),
    (BinOp::Shl, "shl"),
    (BinOp::Shr, "shr"),
];

pub(crate) const CMP_OPS: [(CmpOp, &str); 6] = [
    (CmpOp::Eq, "eq"),
    (CmpOp::Ne, "ne"),
    (CmpOp::Lt, "lt"),
    (CmpOp::Le, "le"),
    (CmpOp::Gt, "gt"),
    (CmpOp::Ge, "ge"),
];

pub(crate) const CASTS: [(CastKind, &str); 7] = [
    (CastKind::IntToInt, "int_to_int"),
    (CastKind::IntToFloat, "int_to_float"),
    (CastKind::FloatToInt, "float_to_int"),
    (CastKind::FloatToFloat, "float_to_float"),
    (CastKind::Bits, "bits"),
    (CastKind::ArrayToSlice, "array_to_slice"),
    (CastKind::Address, "address"),
];

/// The name a value of a named type shows: the source type's own name,
/// without its module or arguments (`core.Option<i32>` shows `Option`).
pub fn shown_name(name: &str) -> &str {
    let base = name.split('<').next().unwrap_or(name);
    base.rsplit('.').next().unwrap_or(base)
}
