//! Checks that a module is well formed: every name it uses exists, every
//! value has the type its use needs, and every local is defined on every
//! path before it is read. Lowering's output and every pass's output must
//! pass.

use super::*;
use std::collections::{HashMap, HashSet};
use std::fmt;

#[derive(Clone, Debug, PartialEq)]
pub struct VerifyError {
    pub kind: VerifyErrorKind,
    /// The function, when the error is in one.
    pub function: Option<String>,
    /// The block, and the statement index in it (`None` for its terminator).
    pub at: Option<(u32, Option<usize>)>,
    pub message: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VerifyErrorKind {
    /// A block, local, symbol, type, `dyn` type or vtable that doesn't exist.
    UnknownName,
    /// Two functions, externs or globals with one symbol, or two types with
    /// one name.
    DuplicateName,
    TypeMismatch,
    /// A projection that doesn't fit the type it applies to.
    BadProjection,
    /// A local read on some path before it is assigned.
    UseBeforeDefinition,
    /// A local read, or dropped, on some path after it was moved or dropped.
    UseAfterMove,
    /// A write through `&T`, into an immutable global, or a `ref mut` of
    /// such a place.
    InvalidWrite,
    /// Anything else structurally wrong: a function with no blocks, an
    /// unsized local, an imported function, a misplaced code.
    Malformed,
}

impl fmt::Display for VerifyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(function) = &self.function {
            write!(f, "@{function}")?;
            match self.at {
                Some((block, Some(statement))) => write!(f, " bb{block}[{statement}]")?,
                Some((block, None)) => write!(f, " bb{block} terminator")?,
                None => {}
            }
            write!(f, ": ")?;
        }
        write!(f, "{}", self.message)
    }
}

/// Verifies a module; every error found, in order, when it is not valid.
pub fn verify(module: &Module) -> Result<(), Vec<VerifyError>> {
    let mut verifier = Verifier {
        module,
        errors: Vec::new(),
        functions: HashMap::new(),
        globals: HashMap::new(),
        function: None,
        at: None,
    };
    verifier.items();
    for function in &module.functions {
        verifier.function(function);
    }
    if verifier.errors.is_empty() {
        Ok(())
    } else {
        Err(verifier.errors)
    }
}

struct Verifier<'a> {
    module: &'a Module,
    errors: Vec<VerifyError>,
    /// Functions and externs, by symbol.
    functions: HashMap<&'a str, Signature>,
    globals: HashMap<&'a str, &'a Global>,
    function: Option<&'a Function>,
    at: Option<(u32, Option<usize>)>,
}

/// What a place projects to so far: a value, or a union viewed as one of
/// its variants (only a field may follow).
enum PlaceType {
    Value(IrType),
    Variant(u32, u32),
}

struct PlaceInfo {
    ty: IrType,
    /// Reached through a `&T`, or rooted in an immutable global.
    read_only: bool,
}

impl<'a> Verifier<'a> {
    fn error(&mut self, kind: VerifyErrorKind, message: impl Into<String>) {
        self.errors.push(VerifyError {
            kind,
            function: self.function.map(|f| f.symbol.clone()),
            at: self.at,
            message: message.into(),
        });
    }

    fn items(&mut self) {
        let module = self.module;
        let mut type_names = HashSet::new();
        for def in &module.types {
            if !type_names.insert(def.name.as_str()) {
                self.error(
                    VerifyErrorKind::DuplicateName,
                    format!("type %{} is declared twice", def.name),
                );
            }
            self.type_def(def);
        }
        let mut dyn_names = HashSet::new();
        for def in &module.dyns {
            if !dyn_names.insert(def.name.as_str()) {
                self.error(
                    VerifyErrorKind::DuplicateName,
                    format!("dyn !{} is declared twice", def.name),
                );
            }
            for signature in &def.methods {
                self.signature_types(signature);
            }
        }
        let mut symbols = HashSet::new();
        let mut claim = |verifier: &mut Self, symbol: &str| {
            if !symbols.insert(symbol.to_string()) {
                verifier.error(
                    VerifyErrorKind::DuplicateName,
                    format!("symbol `{symbol}` is defined twice"),
                );
            }
        };
        for function in &module.functions {
            claim(self, &function.symbol);
            self.functions
                .insert(&function.symbol, function.signature_checked());
        }
        for item in &module.externs {
            claim(self, &item.symbol);
            self.signature_types(&item.signature);
            self.functions.insert(&item.symbol, item.signature.clone());
        }
        for global in &module.globals {
            claim(self, &global.symbol);
            self.globals.insert(&global.symbol, global);
            self.value_type(&global.ty, "a global");
            match (&global.init, global.linkage) {
                (Some(_), Linkage::Import) => self.error(
                    VerifyErrorKind::Malformed,
                    format!("imported global ${} has an initial value", global.symbol),
                ),
                // A mutable global may start zeroed: a function stores its
                // value on first use (a global `let` that isn't constant).
                (None, Linkage::Internal | Linkage::Export) if !global.mutable => self.error(
                    VerifyErrorKind::Malformed,
                    format!("global ${} has no initial value", global.symbol),
                ),
                (Some(init), _) => {
                    if let Some(ty) = self.constant_type(init) {
                        self.expect_type(
                            &global.ty,
                            &ty,
                            &format!("${}'s initial value", global.symbol),
                        );
                    }
                }
                (None, _) => {}
            }
        }
        for (index, vtable) in module.vtables.iter().enumerate() {
            self.vtable(index, vtable);
        }
        for (index, def) in module.types.iter().enumerate() {
            if let Some(symbol) = &def.drop {
                let expected = Signature {
                    params: vec![IrType::ptr(true, IrType::Named(index as u32))],
                    result: IrType::Unit,
                };
                match self.functions.get(symbol.as_str()) {
                    None => self.error(
                        VerifyErrorKind::UnknownName,
                        format!("type %{} names no function @{symbol} as its drop", def.name),
                    ),
                    Some(actual) if *actual != expected => self.error(
                        VerifyErrorKind::TypeMismatch,
                        format!(
                            "drop @{symbol} of %{} must take `&mut` of the type and return unit",
                            def.name
                        ),
                    ),
                    Some(_) => {}
                }
            }
        }
    }

    fn type_def(&mut self, def: &TypeDef) {
        match &def.kind {
            TypeDefKind::Record(fields) => {
                if matches!(def.repr, Repr::Int(_)) {
                    self.error(
                        VerifyErrorKind::Malformed,
                        format!("record %{} has an integer repr", def.name),
                    );
                }
                for field in fields {
                    self.value_type(&field.ty, "a field");
                }
            }
            TypeDefKind::Union(variants) => {
                let mut codes = HashSet::new();
                for variant in variants {
                    for field in &variant.fields {
                        self.value_type(&field.ty, "a field");
                    }
                    match (variant.code, def.repr) {
                        (Some(code), Repr::Int(kind)) => {
                            if !variant.fields.is_empty() {
                                self.error(
                                    VerifyErrorKind::Malformed,
                                    format!("variant {} has both fields and a code", variant.name),
                                );
                            }
                            if !kind.holds(code) {
                                self.error(
                                    VerifyErrorKind::Malformed,
                                    format!(
                                        "code {code} of {} is not a {}",
                                        variant.name,
                                        kind.name()
                                    ),
                                );
                            }
                            if !codes.insert(code) {
                                self.error(
                                    VerifyErrorKind::Malformed,
                                    format!("code {code} is used twice in %{}", def.name),
                                );
                            }
                        }
                        (Some(_), _) => self.error(
                            VerifyErrorKind::Malformed,
                            format!(
                                "variant {} has a code, but %{} has no integer repr",
                                variant.name, def.name
                            ),
                        ),
                        (None, Repr::Int(_)) => self.error(
                            VerifyErrorKind::Malformed,
                            format!("variant {} of %{} has no code", variant.name, def.name),
                        ),
                        (None, _) => {}
                    }
                }
            }
        }
    }

    fn vtable(&mut self, index: usize, vtable: &Vtable) {
        self.value_type(&vtable.ty, "a vtable's type");
        let Some(def) = self.module.dyns.get(vtable.dyn_type as usize) else {
            self.error(
                VerifyErrorKind::UnknownName,
                format!("vtable {index} names no dyn type"),
            );
            return;
        };
        if def.methods.len() != vtable.methods.len() {
            self.error(
                VerifyErrorKind::TypeMismatch,
                format!(
                    "vtable {index} has {} methods, but !{} has {}",
                    vtable.methods.len(),
                    def.name,
                    def.methods.len()
                ),
            );
        }
        for (symbol, expected) in vtable.methods.iter().zip(&def.methods) {
            let Some(actual) = self.functions.get(symbol.as_str()).cloned() else {
                self.error(
                    VerifyErrorKind::UnknownName,
                    format!("vtable {index} names no function @{symbol}"),
                );
                continue;
            };
            let receiver_fits = matches!(
                actual.params.first(),
                Some(IrType::Ptr { target, .. }) if **target == vtable.ty
            );
            if !receiver_fits
                || actual.params[1..] != expected.params[..]
                || actual.result != expected.result
            {
                self.error(
                    VerifyErrorKind::TypeMismatch,
                    format!("@{symbol} doesn't fit its slot in vtable {index}: it must take a pointer to the vtable's type, then the slot's parameters"),
                );
            }
        }
        if let Some(symbol) = &vtable.drop {
            let expected = Signature {
                params: vec![IrType::ptr(true, vtable.ty.clone())],
                result: IrType::Unit,
            };
            match self.functions.get(symbol.as_str()) {
                None => self.error(VerifyErrorKind::UnknownName, format!("vtable {index} names no function @{symbol}")),
                Some(actual) if *actual != expected => self.error(
                    VerifyErrorKind::TypeMismatch,
                    format!("drop @{symbol} of vtable {index} must take `&mut` of the vtable's type and return unit"),
                ),
                Some(_) => {}
            }
        }
    }

    fn signature_types(&mut self, signature: &Signature) {
        for param in &signature.params {
            self.value_type(param, "a parameter");
        }
        self.result_type(&signature.result);
    }

    fn result_type(&mut self, ty: &IrType) {
        if *ty != IrType::Never {
            self.value_type(ty, "a result");
        }
    }

    /// Checks a type a value can have: every name exists, and `str`,
    /// slices and `dyn` types appear only behind a pointer.
    fn value_type(&mut self, ty: &IrType, what: &str) {
        if !ty.is_sized() || *ty == IrType::Never {
            self.error(
                VerifyErrorKind::Malformed,
                format!("{what} can't have type `{}`", self.type_text(ty)),
            );
        }
        self.type_names(ty);
    }

    fn type_names(&mut self, ty: &IrType) {
        match ty {
            IrType::Named(index) if *index as usize >= self.module.types.len() => {
                self.error(
                    VerifyErrorKind::UnknownName,
                    format!("type %#{index} doesn't exist"),
                );
            }
            IrType::Dyn(index) if *index as usize >= self.module.dyns.len() => {
                self.error(
                    VerifyErrorKind::UnknownName,
                    format!("dyn !#{index} doesn't exist"),
                );
            }
            IrType::Ptr { target, .. } | IrType::Box(target) | IrType::ArenaBox(target) => {
                self.type_names(target)
            }
            IrType::Slice(element) => self.value_type(element, "a slice element"),
            IrType::Array(element, _) => self.value_type(element, "an array element"),
            IrType::Tuple(elements) => {
                for element in elements {
                    self.value_type(element, "a tuple element");
                }
            }
            IrType::Fn(signature) => self.signature_types(signature),
            _ => {}
        }
    }

    fn function(&mut self, function: &'a Function) {
        self.function = Some(function);
        self.at = None;
        if function.linkage == Linkage::Import {
            self.error(
                VerifyErrorKind::Malformed,
                "a function can't be imported; declare an extern",
            );
        }
        if function.params as usize > function.locals.len() {
            self.error(VerifyErrorKind::Malformed, "more parameters than locals");
            self.function = None;
            return;
        }
        for local in &function.locals {
            self.value_type(&local.ty, "a local");
        }
        self.result_type(&function.result);
        if let Some(instance) = &function.instance {
            for argument in &instance.arguments {
                self.type_names(argument);
            }
        }
        if function.blocks.is_empty() {
            self.error(
                VerifyErrorKind::Malformed,
                "a function needs at least one block",
            );
            self.function = None;
            return;
        }
        let errors_before = self.errors.len();
        for (index, block) in function.blocks.iter().enumerate() {
            for (statement_index, statement) in block.statements.iter().enumerate() {
                self.at = Some((index as u32, Some(statement_index)));
                self.statement_types(&statement.kind);
            }
            self.at = Some((index as u32, None));
            self.terminator_types(&block.terminator.kind);
        }
        // Definedness needs every name and block to exist.
        if self.errors.len() == errors_before {
            self.definedness(function);
        }
        self.function = None;
        self.at = None;
    }

    fn local_type(&mut self, index: u32) -> Option<IrType> {
        let function = self.function?;
        match function.locals.get(index as usize) {
            Some(local) => Some(local.ty.clone()),
            None => {
                self.error(
                    VerifyErrorKind::UnknownName,
                    format!("local _{index} doesn't exist"),
                );
                None
            }
        }
    }

    fn place(&mut self, place: &Place) -> Option<PlaceInfo> {
        let (root, mut read_only) = match &place.root {
            Root::Local(index) => (self.local_type(*index)?, false),
            Root::Global(symbol) => match self.globals.get(symbol.as_str()) {
                Some(global) => (global.ty.clone(), !global.mutable),
                None => {
                    self.error(
                        VerifyErrorKind::UnknownName,
                        format!("global ${symbol} doesn't exist"),
                    );
                    return None;
                }
            },
        };
        let mut current = PlaceType::Value(root);
        for projection in &place.projections {
            current = match (projection, current) {
                (Projection::Deref, PlaceType::Value(IrType::Ptr { mutable, target })) => {
                    read_only |= !mutable;
                    PlaceType::Value(*target)
                }
                // A box's value is writable when the box is.
                (
                    Projection::Deref,
                    PlaceType::Value(IrType::Box(target) | IrType::ArenaBox(target)),
                ) => PlaceType::Value(*target),
                (Projection::Field(field), PlaceType::Value(IrType::Tuple(elements))) => {
                    match elements.get(*field as usize) {
                        Some(ty) => PlaceType::Value(ty.clone()),
                        None => {
                            return self.bad_projection(format!(
                                "a tuple of {} has no field {field}",
                                elements.len()
                            ))
                        }
                    }
                }
                (Projection::Field(field), PlaceType::Value(IrType::Named(index))) => {
                    // A cell's fields are written through `&` (02 §06.04).
                    if self
                        .module
                        .types
                        .get(index as usize)
                        .and_then(|def| def.collection)
                        == Some(crate::ir::Collection::Cell)
                    {
                        read_only = false;
                    }
                    match self.module.types.get(index as usize).map(|def| &def.kind) {
                        Some(TypeDefKind::Record(fields)) => match fields.get(*field as usize) {
                            Some(found) => PlaceType::Value(found.ty.clone()),
                            None => {
                                return self.bad_projection(format!(
                                    "%{} has no field {field}",
                                    self.module.types[index as usize].name
                                ))
                            }
                        },
                        _ => {
                            return self
                                .bad_projection("a field of a union needs a variant first (`:N`)")
                        }
                    }
                }
                (Projection::Field(field), PlaceType::Variant(index, variant)) => {
                    let found = match &self.module.types[index as usize].kind {
                        TypeDefKind::Union(variants) => {
                            variants[variant as usize].fields.get(*field as usize)
                        }
                        TypeDefKind::Record(_) => None,
                    };
                    match found {
                        Some(found) => PlaceType::Value(found.ty.clone()),
                        None => {
                            return self
                                .bad_projection(format!("variant {variant} has no field {field}"))
                        }
                    }
                }
                (Projection::Variant(variant), PlaceType::Value(IrType::Named(index))) => {
                    match self.module.types.get(index as usize).map(|def| &def.kind) {
                        Some(TypeDefKind::Union(variants))
                            if (*variant as usize) < variants.len() =>
                        {
                            PlaceType::Variant(index, *variant)
                        }
                        _ => {
                            return self.bad_projection(format!("no union variant {variant} here"))
                        }
                    }
                }
                (
                    Projection::Index(local),
                    PlaceType::Value(IrType::Array(element, _) | IrType::Slice(element)),
                ) => {
                    let index_type = self.local_type(*local)?;
                    if index_type != IrType::Int(IntKind::Usize) {
                        self.error(
                            VerifyErrorKind::TypeMismatch,
                            format!(
                                "index _{local} is `{}`, not `usize`",
                                self.type_text(&index_type)
                            ),
                        );
                    }
                    PlaceType::Value(*element)
                }
                // A buffer's slots are memory the standard library manages:
                // its code reads, writes and moves them as it needs.
                (
                    Projection::Index(local),
                    PlaceType::Value(IrType::Buffer(element) | IrType::ArenaBuffer(element)),
                ) => {
                    self.index_local(*local)?;
                    read_only = false;
                    PlaceType::Value(*element)
                }
                // An arena buffer's memory, without its arena.
                (Projection::Field(0), PlaceType::Value(IrType::ArenaBuffer(element))) => {
                    PlaceType::Value(IrType::Buffer(element))
                }
                (Projection::Index(local), PlaceType::Value(IrType::Str)) => {
                    self.index_local(*local)?;
                    PlaceType::Value(IrType::Int(IntKind::U8))
                }
                (projection, _) => {
                    return self.bad_projection(format!("{projection:?} doesn't apply here"));
                }
            };
        }
        match current {
            PlaceType::Value(ty) => Some(PlaceInfo { ty, read_only }),
            PlaceType::Variant(..) => self.bad_projection("a place can't end at a variant"),
        }
    }

    /// An arena operand: a reference to a record marked `collection arena`.
    fn arena_operand(&mut self, arena: &Operand) {
        let Some(ty) = self.operand_type(arena) else {
            return;
        };
        let fits = matches!(&ty, IrType::Ptr { target, .. } if matches!(**target, IrType::Named(index)
            if self.module.types.get(index as usize).is_some_and(|def| def.collection == Some(crate::ir::Collection::Arena))));
        if !fits {
            self.error(
                VerifyErrorKind::TypeMismatch,
                format!("`{}` isn't a reference to an arena", self.type_text(&ty)),
            );
        }
    }

    /// An index local, which must be a `usize`.
    fn index_local(&mut self, local: u32) -> Option<()> {
        let index_type = self.local_type(local)?;
        if index_type != IrType::Int(IntKind::Usize) {
            self.error(
                VerifyErrorKind::TypeMismatch,
                format!(
                    "index _{local} is `{}`, not `usize`",
                    self.type_text(&index_type)
                ),
            );
        }
        Some(())
    }

    /// A place that ends at an element (`[_i]`), and the element's type.
    fn element_place(&mut self, place: &Place, what: &str) -> Option<PlaceInfo> {
        if !matches!(place.projections.last(), Some(Projection::Index(_))) {
            self.error(
                VerifyErrorKind::BadProjection,
                format!("{what} needs an element place (`[_i]`)"),
            );
            return None;
        }
        self.place(place)
    }

    fn bad_projection<T>(&mut self, message: impl Into<String>) -> Option<T> {
        self.error(VerifyErrorKind::BadProjection, message);
        None
    }

    /// The type of a place read as a value.
    fn value_place(&mut self, place: &Place) -> Option<IrType> {
        let info = self.place(place)?;
        if !info.ty.is_sized() {
            self.error(
                VerifyErrorKind::TypeMismatch,
                format!(
                    "`{}` has no size, so it can't be read as a value",
                    self.type_text(&info.ty)
                ),
            );
            return None;
        }
        Some(info.ty)
    }

    fn writable_place(&mut self, place: &Place) -> Option<IrType> {
        let info = self.place(place)?;
        if info.read_only {
            self.error(
                VerifyErrorKind::InvalidWrite,
                "this place is read-only: it is reached through `&T` or is an immutable global",
            );
        }
        Some(info.ty)
    }

    fn operand_type(&mut self, operand: &Operand) -> Option<IrType> {
        match operand {
            Operand::Copy(place) => self.value_place(place),
            Operand::Move(place) => {
                let info = self.place(place)?;
                if info.read_only {
                    self.error(
                        VerifyErrorKind::InvalidWrite,
                        "can't move out of a read-only place",
                    );
                }
                Some(info.ty)
            }
            Operand::Const(constant) => self.constant_type(constant),
        }
    }

    fn constant_type(&mut self, constant: &Constant) -> Option<IrType> {
        Some(match constant {
            Constant::Unit => IrType::Unit,
            Constant::Bool(_) => IrType::Bool,
            Constant::Char(_) => IrType::Char,
            Constant::Int(value, kind) => {
                if !kind.holds(*value) {
                    self.error(
                        VerifyErrorKind::TypeMismatch,
                        format!("{value} is not a {}", kind.name()),
                    );
                }
                IrType::Int(*kind)
            }
            Constant::Float(_, kind) => IrType::Float(*kind),
            Constant::Str(_) => IrType::ptr(false, IrType::Str),
            Constant::Bytes(bytes) => {
                IrType::Array(Box::new(IrType::Int(IntKind::U8)), bytes.len() as u64)
            }
            Constant::Function(symbol) => match self.functions.get(symbol.as_str()) {
                Some(signature) => IrType::Fn(Box::new(signature.clone())),
                None => {
                    self.error(
                        VerifyErrorKind::UnknownName,
                        format!("function @{symbol} doesn't exist"),
                    );
                    return None;
                }
            },
        })
    }

    fn expect_type(&mut self, expected: &IrType, actual: &IrType, what: &str) {
        if expected != actual {
            self.error(
                VerifyErrorKind::TypeMismatch,
                format!(
                    "{what} is `{}`, but `{}` is needed",
                    self.type_text(actual),
                    self.type_text(expected)
                ),
            );
        }
    }

    fn statement_types(&mut self, kind: &StatementKind) {
        match kind {
            StatementKind::Assign(place, rvalue) => {
                let target = self.writable_place(place);
                let value = self.rvalue_type(rvalue);
                if let (Some(target), Some(value)) = (target, value) {
                    self.expect_type(&target, &value, "the assigned value");
                }
            }
            StatementKind::Drop(place) => {
                self.writable_place(place);
            }
            StatementKind::AtomicStore(place, value) => {
                let target = self.atomic_place(place, true, "`atomic_store`");
                let value = self.operand_type(value);
                if let (Some(target), Some(value)) = (target, value) {
                    self.expect_type(&target, &value, "the stored value");
                }
            }
            StatementKind::Free(place) => {
                if let Some(ty) = self.writable_place(place) {
                    if !matches!(ty, IrType::Box(_)) {
                        self.error(
                            VerifyErrorKind::TypeMismatch,
                            format!("`free` needs a box, not `{}`", self.type_text(&ty)),
                        );
                    }
                }
            }
            StatementKind::Resize {
                buffer,
                old,
                new,
                ok,
            } => {
                if let Some(ok) = ok {
                    if let Some(ty) = self.writable_place(ok) {
                        self.expect_type(&IrType::Bool, &ty, "a `try_resize` result");
                    }
                }
                if let Some(ty) = self.writable_place(buffer) {
                    if !matches!(ty, IrType::Buffer(_) | IrType::ArenaBuffer(_)) {
                        self.error(
                            VerifyErrorKind::TypeMismatch,
                            format!("`resize` needs a buffer, not `{}`", self.type_text(&ty)),
                        );
                    }
                }
                self.usize_operand(old, "the old slot count");
                self.usize_operand(new, "the new slot count");
            }
            StatementKind::MoveSlots { from, to, count } => {
                let from = self.element_place(from, "`move_slots`");
                let to = self.element_place(to, "`move_slots`");
                if let (Some(from), Some(to)) = (from, to) {
                    self.expect_type(&from.ty, &to.ty, "the target slots");
                    if to.read_only {
                        self.error(
                            VerifyErrorKind::InvalidWrite,
                            "`move_slots` writes a read-only place",
                        );
                    }
                }
                self.usize_operand(count, "the slot count");
            }
            StatementKind::TableResize {
                row,
                columns,
                count,
                old,
                new,
                ok,
            } => {
                self.row_record(*row);
                if let Some(ok) = ok {
                    if let Some(ty) = self.writable_place(ok) {
                        self.expect_type(&IrType::Bool, &ty, "a `try_table_resize` result");
                    }
                }
                if let Some(ty) = self.writable_place(columns) {
                    self.columns_type(&ty);
                }
                self.usize_operand(count, "the row count");
                self.usize_operand(old, "the old capacity");
                self.usize_operand(new, "the new capacity");
            }
        }
    }

    /// The fields of `row`, which a table's row type is: a record.
    /// The element types of a table's columns (a flattened field's
    /// record gives one per field).
    fn row_record(&mut self, row: u32) -> Option<Vec<IrType>> {
        match self.module.table_columns(row) {
            Some(columns) => Some(columns.into_iter().map(|column| column.ty).collect()),
            None => {
                self.error(
                    VerifyErrorKind::UnknownName,
                    format!(
                        "a table's row type %#{row} isn't a record whose flattened fields are records"
                    ),
                );
                None
            }
        }
    }

    /// A table's memory: a `buffer u8` or an `arena_buffer u8`.
    fn columns_type(&mut self, ty: &IrType) {
        let bytes = IrType::Int(IntKind::U8);
        if !matches!(ty, IrType::Buffer(element) | IrType::ArenaBuffer(element) if **element == bytes)
        {
            self.error(
                VerifyErrorKind::TypeMismatch,
                format!("a table's columns are bytes, not `{}`", self.type_text(ty)),
            );
        }
    }

    /// The type of a place an atomic form reaches: an integer, or a
    /// pointer when `pointer` allows one. A place behind `&T` may be
    /// changed atomically (04 §11.02).
    fn atomic_place(&mut self, place: &Place, pointer: bool, what: &str) -> Option<IrType> {
        let ty = self.value_place(place)?;
        let fits = match &ty {
            IrType::Int(_) => true,
            IrType::Ptr { target, .. } => pointer && target.is_sized(),
            _ => false,
        };
        if !fits {
            self.error(
                VerifyErrorKind::TypeMismatch,
                format!(
                    "{what} needs an integer{} place, not `{}`",
                    if pointer { " or pointer" } else { "" },
                    self.type_text(&ty)
                ),
            );
            return None;
        }
        Some(ty)
    }

    fn usize_operand(&mut self, operand: &Operand, what: &str) {
        if let Some(ty) = self.operand_type(operand) {
            self.expect_type(&IrType::Int(IntKind::Usize), &ty, what);
        }
    }

    fn rvalue_type(&mut self, rvalue: &Rvalue) -> Option<IrType> {
        match rvalue {
            Rvalue::Use(operand) => self.operand_type(operand),
            Rvalue::AtomicLoad(place) => self.atomic_place(place, true, "`atomic_load`"),
            Rvalue::AtomicRmw(op, place, value) => {
                let ty = self.atomic_place(place, *op == AtomicOp::Xchg, "`atomic_rmw`");
                let value = self.operand_type(value);
                let ty = ty?;
                self.expect_type(&ty, &value?, "the operand");
                Some(ty)
            }
            Rvalue::CompareExchange {
                place,
                expected,
                new,
            } => {
                let ty = self.atomic_place(place, true, "`cmpxchg`");
                let (expected, new) = (self.operand_type(expected), self.operand_type(new));
                let ty = ty?;
                self.expect_type(&ty, &expected?, "the expected value");
                self.expect_type(&ty, &new?, "the new value");
                Some(IrType::Tuple(vec![ty, IrType::Bool]))
            }
            Rvalue::Binary(op, left, right) => {
                let (left, right) = (self.operand_type(left)?, self.operand_type(right)?);
                self.expect_type(&left, &right, "the right operand");
                let fits = match op {
                    BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem => {
                        matches!(left, IrType::Int(_) | IrType::Float(_))
                    }
                    BinOp::And | BinOp::Or | BinOp::Xor => {
                        matches!(left, IrType::Int(_) | IrType::Bool)
                    }
                    BinOp::Shl | BinOp::Shr => matches!(left, IrType::Int(_)),
                };
                if !fits {
                    self.error(
                        VerifyErrorKind::TypeMismatch,
                        format!("`{op:?}` doesn't apply to `{}`", self.type_text(&left)),
                    );
                }
                Some(left)
            }
            Rvalue::Checked(op, left, right) => {
                let (left, right) = (self.operand_type(left)?, self.operand_type(right)?);
                self.expect_type(&left, &right, "the right operand");
                if !matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul)
                    || !matches!(left, IrType::Int(_))
                {
                    self.error(
                        VerifyErrorKind::TypeMismatch,
                        "a checked operation is an integer add, sub or mul",
                    );
                }
                Some(IrType::Tuple(vec![left, IrType::Bool]))
            }
            Rvalue::Unary(op, operand) => {
                let ty = self.operand_type(operand)?;
                let fits = match op {
                    UnOp::Neg => {
                        matches!(ty, IrType::Float(_))
                            || matches!(ty, IrType::Int(kind) if kind.signed())
                    }
                    UnOp::Not => matches!(ty, IrType::Int(_) | IrType::Bool),
                    UnOp::Floor | UnOp::Ceil | UnOp::Round | UnOp::Trunc => {
                        matches!(ty, IrType::Float(_))
                    }
                };
                if !fits {
                    self.error(
                        VerifyErrorKind::TypeMismatch,
                        format!("`{op:?}` doesn't apply to `{}`", self.type_text(&ty)),
                    );
                }
                Some(ty)
            }
            Rvalue::Compare(op, left, right) => {
                let (left, right) = (self.operand_type(left)?, self.operand_type(right)?);
                self.expect_type(&left, &right, "the right operand");
                let fits = match &left {
                    IrType::Int(_) | IrType::Float(_) | IrType::Bool | IrType::Char => true,
                    IrType::Ptr { target, .. } if **target == IrType::Str => {
                        matches!(op, CmpOp::Eq | CmpOp::Ne)
                    }
                    IrType::Ptr { target, .. } => target.is_sized(),
                    _ => false,
                };
                if !fits {
                    self.error(
                        VerifyErrorKind::TypeMismatch,
                        format!(
                            "`{}` values can't be compared directly",
                            self.type_text(&left)
                        ),
                    );
                }
                Some(IrType::Bool)
            }
            Rvalue::Cast(kind, operand, target) => {
                let source = self.operand_type(operand)?;
                self.type_names(target);
                let fits = match (kind, &source, target) {
                    (
                        CastKind::IntToInt,
                        IrType::Int(_) | IrType::Bool | IrType::Char,
                        IrType::Int(_),
                    ) => true,
                    (CastKind::IntToInt, IrType::Int(IntKind::U32), IrType::Char) => true,
                    (CastKind::IntToFloat, IrType::Int(_), IrType::Float(_)) => true,
                    (CastKind::FloatToInt, IrType::Float(_), IrType::Int(_)) => true,
                    (CastKind::FloatToFloat, IrType::Float(_), IrType::Float(_)) => true,
                    (CastKind::Bits, IrType::Float(float), IrType::Int(int)) => {
                        int.bits() == float.bits()
                    }
                    (
                        CastKind::ArrayToSlice,
                        IrType::Ptr {
                            mutable: from,
                            target: array,
                        },
                        IrType::Ptr {
                            mutable: to,
                            target: slice,
                        },
                    ) => match (&**array, &**slice) {
                        (IrType::Array(a, _), IrType::Slice(b)) => a == b && (*from || !*to),
                        _ => false,
                    },
                    (CastKind::Address, from, to) => {
                        let address = |ty: &IrType| match ty {
                            IrType::Ptr { target, .. } => target.is_sized(),
                            IrType::Buffer(_) => true,
                            _ => false,
                        };
                        address(from) && address(to)
                    }
                    _ => false,
                };
                if !fits {
                    self.error(
                        VerifyErrorKind::TypeMismatch,
                        format!(
                            "{kind:?} can't turn `{}` into `{}`",
                            self.type_text(&source),
                            self.type_text(target)
                        ),
                    );
                }
                Some(target.clone())
            }
            Rvalue::Ref { mutable, place } => {
                let ty = if *mutable {
                    self.writable_place(place)?
                } else {
                    self.place(place)?.ty
                };
                Some(IrType::ptr(*mutable, ty))
            }
            Rvalue::Aggregate(kind, operands) => {
                let mut types = Vec::new();
                for operand in operands {
                    types.push(self.operand_type(operand)?);
                }
                self.aggregate_type(kind, &types)
            }
            Rvalue::Discriminant(place) => {
                let ty = self.place(place)?.ty;
                let is_union = matches!(
                    &ty,
                    IrType::Named(index) if matches!(self.module.types[*index as usize].kind, TypeDefKind::Union(_))
                );
                if !is_union {
                    self.error(
                        VerifyErrorKind::TypeMismatch,
                        format!(
                            "`{}` is not a union, so it has no discriminant",
                            self.type_text(&ty)
                        ),
                    );
                }
                Some(IrType::Int(IntKind::U32))
            }
            Rvalue::MakeDyn { pointer, vtable } => {
                let ty = self.operand_type(pointer)?;
                let Some(found) = self.module.vtables.get(*vtable as usize) else {
                    self.error(
                        VerifyErrorKind::UnknownName,
                        format!("vtable {vtable} doesn't exist"),
                    );
                    return None;
                };
                match ty {
                    IrType::Ptr { mutable, target } if *target == found.ty => {
                        Some(IrType::ptr(mutable, IrType::Dyn(found.dyn_type)))
                    }
                    // A box of the type becomes a box of the `dyn` value.
                    IrType::Box(target) if *target == found.ty => {
                        Some(IrType::Box(Box::new(IrType::Dyn(found.dyn_type))))
                    }
                    IrType::ArenaBox(target) if *target == found.ty => {
                        Some(IrType::ArenaBox(Box::new(IrType::Dyn(found.dyn_type))))
                    }
                    other => {
                        self.error(
                            VerifyErrorKind::TypeMismatch,
                            format!(
                                "vtable {vtable} needs a pointer to `{}`, not `{}`",
                                self.type_text(&found.ty),
                                self.type_text(&other)
                            ),
                        );
                        None
                    }
                }
            }
            Rvalue::Repeat(operand, count) => {
                let element = self.operand_type(operand)?;
                Some(IrType::Array(Box::new(element), *count))
            }
            Rvalue::Length(operand) => {
                let ty = self.operand_type(operand)?;
                let fits = matches!(&ty, IrType::Ptr { target, .. } if matches!(**target, IrType::Slice(_) | IrType::Str));
                if !fits {
                    self.error(
                        VerifyErrorKind::TypeMismatch,
                        format!(
                            "`{}` has no length: it isn't a pointer to a slice or `str`",
                            self.type_text(&ty)
                        ),
                    );
                }
                Some(IrType::Int(IntKind::Usize))
            }
            Rvalue::Column {
                row,
                column,
                columns,
                capacity,
            } => {
                if let Some(ty) = self.operand_type(columns) {
                    self.columns_type(&ty);
                }
                self.usize_operand(capacity, "a table's capacity");
                let fields = self.row_record(*row)?;
                match fields.get(*column as usize) {
                    Some(field) => Some(IrType::Buffer(Box::new(field.clone()))),
                    None => {
                        self.error(
                            VerifyErrorKind::BadProjection,
                            format!("the row type has no column {column}"),
                        );
                        None
                    }
                }
            }
            Rvalue::EmptyBuffer(element, None) => Some(IrType::Buffer(Box::new(element.clone()))),
            Rvalue::EmptyBuffer(element, Some(arena)) => {
                self.arena_operand(arena);
                Some(IrType::ArenaBuffer(Box::new(element.clone())))
            }
            Rvalue::Reserve(ty, arena) => {
                self.value_type(ty, "a reserved value");
                if let Some(arena) = arena {
                    self.arena_operand(arena);
                }
                Some(IrType::Bool)
            }
            Rvalue::MakeSlice {
                kind,
                start,
                length,
            } => {
                self.usize_operand(length, "the slice's length");
                let info = self.element_place(start, "a slice")?;
                Some(match kind {
                    SliceKind::Shared => IrType::ptr(false, IrType::Slice(Box::new(info.ty))),
                    SliceKind::Mutable => {
                        if info.read_only {
                            self.error(
                                VerifyErrorKind::InvalidWrite,
                                "a `&mut` slice of a read-only place",
                            );
                        }
                        IrType::ptr(true, IrType::Slice(Box::new(info.ty)))
                    }
                    SliceKind::Text => {
                        self.expect_type(&IrType::Int(IntKind::U8), &info.ty, "a text's bytes");
                        IrType::ptr(false, IrType::Str)
                    }
                })
            }
        }
    }

    fn aggregate_type(&mut self, kind: &AggregateKind, types: &[IrType]) -> Option<IrType> {
        let expect_fields = |verifier: &mut Self, fields: &[Field], what: &str| {
            if fields.len() != types.len() {
                verifier.error(
                    VerifyErrorKind::TypeMismatch,
                    format!(
                        "{what} has {} fields, but {} values are given",
                        fields.len(),
                        types.len()
                    ),
                );
                return;
            }
            for (field, ty) in fields.iter().zip(types) {
                verifier.expect_type(&field.ty, ty, &format!("field `{}`", field.name));
            }
        };
        match kind {
            AggregateKind::Record(index) => match self.module.types.get(*index as usize) {
                Some(TypeDef {
                    name,
                    kind: TypeDefKind::Record(fields),
                    ..
                }) => {
                    expect_fields(self, fields, &format!("%{name}"));
                    Some(IrType::Named(*index))
                }
                _ => {
                    self.error(
                        VerifyErrorKind::UnknownName,
                        format!("record %#{index} doesn't exist"),
                    );
                    None
                }
            },
            AggregateKind::Variant(index, variant) => {
                let found = match self.module.types.get(*index as usize).map(|def| &def.kind) {
                    Some(TypeDefKind::Union(variants)) => variants.get(*variant as usize),
                    _ => None,
                };
                match found {
                    Some(found) => {
                        expect_fields(self, &found.fields, &format!("variant {}", found.name));
                        Some(IrType::Named(*index))
                    }
                    None => {
                        self.error(
                            VerifyErrorKind::UnknownName,
                            format!("union variant %#{index}:{variant} doesn't exist"),
                        );
                        None
                    }
                }
            }
            AggregateKind::Tuple => Some(IrType::Tuple(types.to_vec())),
            AggregateKind::Box => match types {
                [ty] => {
                    self.value_type(ty, "a boxed value");
                    Some(IrType::Box(Box::new(ty.clone())))
                }
                // `box(value, arena)`: a box in the arena `&Arena`.
                [ty, arena] => {
                    self.value_type(ty, "a boxed value");
                    if !matches!(arena, IrType::Ptr { .. }) {
                        self.error(
                            VerifyErrorKind::TypeMismatch,
                            format!(
                                "a box's arena is `{}`, not a reference",
                                self.type_text(arena)
                            ),
                        );
                    }
                    Some(IrType::ArenaBox(Box::new(ty.clone())))
                }
                _ => {
                    self.error(
                        VerifyErrorKind::TypeMismatch,
                        format!("a box holds one value, not {}", types.len()),
                    );
                    None
                }
            },
            AggregateKind::Array(element) => {
                self.value_type(element, "an array element");
                for ty in types {
                    self.expect_type(element, ty, "an array element");
                }
                Some(IrType::Array(Box::new(element.clone()), types.len() as u64))
            }
        }
    }

    fn block_exists(&mut self, block: u32) {
        let count = self.function.map_or(0, |f| f.blocks.len());
        if block as usize >= count {
            self.error(
                VerifyErrorKind::UnknownName,
                format!("block bb{block} doesn't exist"),
            );
        }
    }

    fn terminator_types(&mut self, kind: &TerminatorKind) {
        match kind {
            TerminatorKind::Goto(target) => self.block_exists(*target),
            TerminatorKind::Branch {
                condition,
                then,
                otherwise,
            } => {
                if let Some(ty) = self.operand_type(condition) {
                    self.expect_type(&IrType::Bool, &ty, "the branch condition");
                }
                self.block_exists(*then);
                self.block_exists(*otherwise);
            }
            TerminatorKind::Switch {
                value,
                cases,
                default,
            } => {
                if let Some(ty) = self.operand_type(value) {
                    let kind = match ty {
                        IrType::Int(kind) => Some(kind),
                        IrType::Bool | IrType::Char => None,
                        _ => {
                            self.error(
                                VerifyErrorKind::TypeMismatch,
                                format!(
                                    "a switch needs an integer, `bool` or `char`, not `{}`",
                                    self.type_text(&ty)
                                ),
                            );
                            None
                        }
                    };
                    let mut seen = HashSet::new();
                    for (case, _) in cases {
                        if kind.is_some_and(|kind| !kind.holds(*case)) {
                            self.error(
                                VerifyErrorKind::TypeMismatch,
                                format!("case {case} is not a value of the switch's type"),
                            );
                        }
                        if !seen.insert(*case) {
                            self.error(
                                VerifyErrorKind::Malformed,
                                format!("case {case} appears twice"),
                            );
                        }
                    }
                }
                for (_, target) in cases {
                    self.block_exists(*target);
                }
                self.block_exists(*default);
            }
            TerminatorKind::Call {
                callee,
                args,
                destination,
                next,
            } => self.call_types(callee, args, destination.as_ref(), *next),
            TerminatorKind::Return(operand) => {
                if let (Some(ty), Some(function)) = (self.operand_type(operand), self.function) {
                    self.expect_type(&function.result, &ty, "the returned value");
                }
            }
            TerminatorKind::Abort(kind) => match kind {
                AbortKind::Panic(message) => {
                    if let Some(ty) = self.operand_type(message) {
                        self.expect_type(
                            &IrType::ptr(false, IrType::Str),
                            &ty,
                            "the panic message",
                        );
                    }
                }
                AbortKind::Boundary(offset) => {
                    if let Some(ty) = self.operand_type(offset) {
                        self.expect_type(
                            &IrType::Int(IntKind::Usize),
                            &ty,
                            "a boundary report offset",
                        );
                    }
                }
                AbortKind::Bounds { index, length } => {
                    for operand in [index, length] {
                        if let Some(ty) = self.operand_type(operand) {
                            self.expect_type(
                                &IrType::Int(IntKind::Usize),
                                &ty,
                                "a bounds report value",
                            );
                        }
                    }
                }
                AbortKind::Overflow
                | AbortKind::DivideByZero
                | AbortKind::Unreachable
                | AbortKind::Assert(_) => {}
            },
        }
    }

    fn call_types(
        &mut self,
        callee: &Callee,
        args: &[Operand],
        destination: Option<&Place>,
        next: Option<u32>,
    ) {
        let mut arg_types = Vec::new();
        for arg in args {
            arg_types.push(self.operand_type(arg));
        }
        let signature = match callee {
            Callee::Direct(symbol) => match self.functions.get(symbol.as_str()) {
                Some(signature) => Some(signature.clone()),
                None => {
                    self.error(
                        VerifyErrorKind::UnknownName,
                        format!("function @{symbol} doesn't exist"),
                    );
                    None
                }
            },
            Callee::Indirect(operand) => match self.operand_type(operand) {
                Some(IrType::Fn(signature)) => Some(*signature),
                Some(other) => {
                    self.error(
                        VerifyErrorKind::TypeMismatch,
                        format!(
                            "an indirect call needs a function pointer, not `{}`",
                            self.type_text(&other)
                        ),
                    );
                    None
                }
                None => None,
            },
            Callee::Dynamic(slot) => match arg_types.first() {
                Some(Some(IrType::Ptr { target, .. })) if matches!(**target, IrType::Dyn(_)) => {
                    let IrType::Dyn(index) = **target else {
                        unreachable!()
                    };
                    match self.module.dyns[index as usize].methods.get(*slot as usize) {
                        Some(method) => {
                            let mut params = vec![arg_types[0].clone().unwrap_or(IrType::Unit)];
                            params.extend(method.params.iter().cloned());
                            Some(Signature {
                                params,
                                result: method.result.clone(),
                            })
                        }
                        None => {
                            self.error(
                                VerifyErrorKind::UnknownName,
                                format!("dyn slot {slot} doesn't exist"),
                            );
                            None
                        }
                    }
                }
                Some(None) => None,
                _ => {
                    self.error(
                        VerifyErrorKind::TypeMismatch,
                        "a dynamic call's first argument must point to a `dyn` type",
                    );
                    None
                }
            },
        };
        let destination_type = destination.and_then(|place| self.writable_place(place));
        if let Some(next) = next {
            self.block_exists(next);
        }
        let Some(signature) = signature else { return };
        if signature.params.len() != args.len() {
            self.error(
                VerifyErrorKind::TypeMismatch,
                format!(
                    "the call passes {} arguments, but the callee takes {}",
                    args.len(),
                    signature.params.len()
                ),
            );
        } else {
            let c_function = match callee {
                Callee::Direct(symbol) => self
                    .module
                    .externs
                    .iter()
                    .any(|item| item.symbol == *symbol && item.abi == super::Abi::C),
                _ => false,
            };
            for (index, (param, arg)) in signature.params.iter().zip(&arg_types).enumerate() {
                if let Some(arg) = arg {
                    if c_function && is_void_pointer(param) && is_pointer(arg) {
                        continue;
                    }
                    self.expect_type(param, arg, &format!("argument {index}"));
                }
            }
        }
        match (next, destination, destination_type) {
            (None, _, _) if signature.result != IrType::Never => self.error(
                VerifyErrorKind::Malformed,
                "a call with no `then` block must be to a function that never returns",
            ),
            (None, Some(_), _) => self.error(
                VerifyErrorKind::Malformed,
                "a call that never returns has no destination",
            ),
            (Some(_), None, _) if !matches!(signature.result, IrType::Unit | IrType::Never) => self
                .error(
                    VerifyErrorKind::Malformed,
                    "the call's result needs a destination",
                ),
            (Some(_), Some(_), Some(ty)) => {
                self.expect_type(&ty, &signature.result, "the call's result")
            }
            _ => {}
        }
    }

    /// Checks that every local is assigned on every path before it is read,
    /// and not read or dropped after a whole-local move or drop.
    fn definedness(&mut self, function: &Function) {
        let count = function.locals.len();
        let mut entry = State {
            defined: vec![false; count],
            moved: vec![false; count],
            maybe: vec![false; count],
        };
        for index in 0..function.params as usize {
            entry.defined[index] = true;
            entry.maybe[index] = true;
        }
        let mut states: Vec<Option<State>> = vec![None; function.blocks.len()];
        states[0] = Some(entry);
        let mut work = vec![0usize];
        // Find each block's entry state first; report on a final pass.
        while let Some(index) = work.pop() {
            let mut state = states[index].clone().expect("queued blocks have a state");
            let block = &function.blocks[index];
            let mut sink = Vec::new();
            for statement in &block.statements {
                state.statement(&statement.kind, &mut sink);
            }
            state.terminator(&block.terminator.kind, &mut sink);
            for successor in successors(&block.terminator.kind) {
                let slot = &mut states[successor as usize];
                let changed = match slot {
                    None => {
                        *slot = Some(state.clone());
                        true
                    }
                    Some(existing) => existing.meet(&state),
                };
                if changed {
                    work.push(successor as usize);
                }
            }
        }
        for (index, block) in function.blocks.iter().enumerate() {
            let Some(mut state) = states[index].clone() else {
                continue;
            };
            for (statement_index, statement) in block.statements.iter().enumerate() {
                let mut problems = Vec::new();
                state.statement(&statement.kind, &mut problems);
                self.at = Some((index as u32, Some(statement_index)));
                self.report(problems);
            }
            let mut problems = Vec::new();
            state.terminator(&block.terminator.kind, &mut problems);
            self.at = Some((index as u32, None));
            self.report(problems);
        }
    }

    fn report(&mut self, problems: Vec<(VerifyErrorKind, u32)>) {
        for (kind, local) in problems {
            let message = match kind {
                VerifyErrorKind::UseAfterMove => {
                    format!("_{local} is used after it was moved or dropped on some path")
                }
                _ => format!("_{local} is used before it is defined on some path"),
            };
            self.error(kind, message);
        }
    }

    fn type_text(&self, ty: &IrType) -> String {
        let mut module = Module {
            types: self.module.types.clone(),
            dyns: self.module.dyns.clone(),
            ..Module::default()
        };
        module.globals.push(Global {
            symbol: "t".into(),
            ty: ty.clone(),
            mutable: false,
            linkage: Linkage::Import,
            init: None,
        });
        let printed = print_module(&module);
        let line = printed.lines().last().unwrap_or_default();
        line.trim_start_matches("global import $t: ").to_string()
    }
}

impl Function {
    /// The signature, or a placeholder when the parameter count is wrong
    /// (reported when the function is checked).
    fn signature_checked(&self) -> Signature {
        if self.params as usize <= self.locals.len() {
            self.signature()
        } else {
            Signature {
                params: Vec::new(),
                result: self.result.clone(),
            }
        }
    }
}

fn successors(kind: &TerminatorKind) -> Vec<u32> {
    match kind {
        TerminatorKind::Goto(target) => vec![*target],
        TerminatorKind::Branch {
            then, otherwise, ..
        } => vec![*then, *otherwise],
        TerminatorKind::Switch { cases, default, .. } => {
            let mut targets: Vec<u32> = cases.iter().map(|(_, target)| *target).collect();
            targets.push(*default);
            targets
        }
        TerminatorKind::Call { next, .. } => next.iter().copied().collect(),
        TerminatorKind::Return(_) | TerminatorKind::Abort(_) => Vec::new(),
    }
}

/// Which locals are defined on every path here, which on some path, and
/// which may have been moved or dropped on some path.
#[derive(Clone)]
struct State {
    defined: Vec<bool>,
    moved: Vec<bool>,
    /// Defined on some path: what a drop needs, since lowering guards a
    /// drop of a value moved on some paths with a drop flag.
    maybe: Vec<bool>,
}

type Problems = Vec<(VerifyErrorKind, u32)>;

impl State {
    /// Merges another path in; whether anything changed.
    fn meet(&mut self, other: &State) -> bool {
        let mut changed = false;
        for index in 0..self.defined.len() {
            let defined = self.defined[index] && other.defined[index];
            let moved = self.moved[index] || other.moved[index];
            let maybe = self.maybe[index] || other.maybe[index];
            changed |= defined != self.defined[index]
                || moved != self.moved[index]
                || maybe != self.maybe[index];
            self.defined[index] = defined;
            self.moved[index] = moved;
            self.maybe[index] = maybe;
        }
        changed
    }

    fn need(&self, local: u32, problems: &mut Problems) {
        let index = local as usize;
        if !self.defined[index] {
            let kind = if self.moved[index] {
                VerifyErrorKind::UseAfterMove
            } else {
                VerifyErrorKind::UseBeforeDefinition
            };
            problems.push((kind, local));
        }
    }

    /// Reads the place's root and every index local in it.
    fn read_place(&self, place: &Place, problems: &mut Problems) {
        if let Root::Local(local) = place.root {
            self.need(local, problems);
        }
        for projection in &place.projections {
            if let Projection::Index(local) = projection {
                self.need(*local, problems);
            }
        }
    }

    fn end(&mut self, place: &Place) {
        if let (Root::Local(local), true) = (&place.root, place.projections.is_empty()) {
            self.defined[*local as usize] = false;
            self.moved[*local as usize] = true;
            self.maybe[*local as usize] = false;
        }
    }

    fn write(&mut self, place: &Place, problems: &mut Problems) {
        match (&place.root, place.projections.is_empty()) {
            (Root::Local(local), true) => {
                self.defined[*local as usize] = true;
                self.moved[*local as usize] = false;
                self.maybe[*local as usize] = true;
            }
            _ => self.read_place(place, problems),
        }
    }

    fn operand(&mut self, operand: &Operand, problems: &mut Problems) {
        match operand {
            Operand::Copy(place) => self.read_place(place, problems),
            Operand::Move(place) => {
                self.read_place(place, problems);
                self.end(place);
            }
            Operand::Const(_) => {}
        }
    }

    fn statement(&mut self, kind: &StatementKind, problems: &mut Problems) {
        match kind {
            StatementKind::Assign(place, rvalue) => {
                match rvalue {
                    Rvalue::AtomicLoad(atomic) => self.read_place(atomic, problems),
                    Rvalue::AtomicRmw(_, atomic, value) => {
                        self.read_place(atomic, problems);
                        self.operand(value, problems);
                    }
                    Rvalue::CompareExchange {
                        place: atomic,
                        expected,
                        new,
                    } => {
                        self.read_place(atomic, problems);
                        self.operand(expected, problems);
                        self.operand(new, problems);
                    }
                    Rvalue::Use(operand)
                    | Rvalue::Unary(_, operand)
                    | Rvalue::Cast(_, operand, _)
                    | Rvalue::Length(operand)
                    | Rvalue::Repeat(operand, _)
                    | Rvalue::MakeDyn {
                        pointer: operand, ..
                    } => self.operand(operand, problems),
                    Rvalue::Binary(_, left, right)
                    | Rvalue::Checked(_, left, right)
                    | Rvalue::Compare(_, left, right) => {
                        self.operand(left, problems);
                        self.operand(right, problems);
                    }
                    Rvalue::Aggregate(_, operands) => {
                        for operand in operands {
                            self.operand(operand, problems);
                        }
                    }
                    Rvalue::Ref { place, .. } => self.read_place(place, problems),
                    Rvalue::EmptyBuffer(_, arena) | Rvalue::Reserve(_, arena) => {
                        if let Some(arena) = arena {
                            self.operand(arena, problems);
                        }
                    }
                    Rvalue::MakeSlice { start, length, .. } => {
                        self.read_place(start, problems);
                        self.operand(length, problems);
                    }
                    Rvalue::Column {
                        columns, capacity, ..
                    } => {
                        self.operand(columns, problems);
                        self.operand(capacity, problems);
                    }
                    // Like a drop, an open drop's discriminant read needs its
                    // value on some path only: the drop flag guards it.
                    Rvalue::Discriminant(place) => match place.root {
                        Root::Local(local) if self.maybe[local as usize] => {
                            for projection in &place.projections {
                                if let Projection::Index(index) = projection {
                                    self.need(*index, problems);
                                }
                            }
                        }
                        _ => self.read_place(place, problems),
                    },
                }
                self.write(place, problems);
            }
            // A drop needs its value on some path only: the drop flag that
            // guards it is set on exactly those. A free is a drop that
            // leaves the moved-out value alone.
            StatementKind::Drop(place) | StatementKind::Free(place) => {
                if let Root::Local(local) = place.root {
                    if !self.maybe[local as usize] {
                        self.need(local, problems);
                    }
                }
                for projection in &place.projections {
                    if let Projection::Index(local) = projection {
                        self.need(*local, problems);
                    }
                }
                self.end(place);
            }
            StatementKind::Resize {
                buffer,
                old,
                new,
                ok,
            } => {
                self.read_place(buffer, problems);
                self.operand(old, problems);
                self.operand(new, problems);
                if let Some(ok) = ok {
                    self.write(ok, problems);
                }
            }
            StatementKind::AtomicStore(place, value) => {
                self.read_place(place, problems);
                self.operand(value, problems);
            }
            StatementKind::MoveSlots { from, to, count } => {
                self.read_place(from, problems);
                self.read_place(to, problems);
                self.operand(count, problems);
            }
            StatementKind::TableResize {
                columns,
                count,
                old,
                new,
                ok,
                ..
            } => {
                self.read_place(columns, problems);
                self.operand(count, problems);
                self.operand(old, problems);
                self.operand(new, problems);
                if let Some(ok) = ok {
                    self.write(ok, problems);
                }
            }
        }
    }

    fn terminator(&mut self, kind: &TerminatorKind, problems: &mut Problems) {
        match kind {
            TerminatorKind::Goto(_) => {}
            TerminatorKind::Branch { condition, .. } => self.operand(condition, problems),
            TerminatorKind::Switch { value, .. } => self.operand(value, problems),
            TerminatorKind::Call {
                callee,
                args,
                destination,
                ..
            } => {
                if let Callee::Indirect(operand) = callee {
                    self.operand(operand, problems);
                }
                for arg in args {
                    self.operand(arg, problems);
                }
                if let Some(place) = destination {
                    self.write(place, problems);
                }
            }
            TerminatorKind::Return(operand) => self.operand(operand, problems),
            TerminatorKind::Abort(kind) => match kind {
                AbortKind::Panic(message) | AbortKind::Boundary(message) => {
                    self.operand(message, problems)
                }
                AbortKind::Bounds { index, length } => {
                    self.operand(index, problems);
                    self.operand(length, problems);
                }
                AbortKind::Assert(Some((left, right))) => {
                    self.operand(left, problems);
                    self.operand(right, problems);
                }
                AbortKind::Overflow
                | AbortKind::DivideByZero
                | AbortKind::Unreachable
                | AbortKind::Assert(None) => {}
            },
        }
    }
}

/// A C function's `*mut unit` parameter is C's `void *` (04 §11.02): it
/// takes any pointer.
fn is_void_pointer(ty: &IrType) -> bool {
    matches!(ty, IrType::Ptr { target, .. } if **target == IrType::Unit)
}

/// Whether a value of `ty` is one address.
fn is_pointer(ty: &IrType) -> bool {
    matches!(
        ty,
        IrType::Ptr { .. } | IrType::Box(_) | IrType::ArenaBox(_) | IrType::Fn(_)
    )
}
