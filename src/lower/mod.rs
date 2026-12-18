//! Lowering: a checked project's syntax tree to the typed IR (04 §11.02).
//!
//! Lowering starts at the entry function and lowers each function it
//! reaches, once. It reads the checker's types and the resolver's
//! references; it decides nothing the checker didn't. Evaluation is left
//! to right: every read of a local is copied into a fresh temporary before
//! the next operand runs, so a later operand can't change an earlier one.
//!
//! A construct lowering doesn't handle is an [`LowerError`] naming it,
//! never a guess.
//!
//! Destruction: lowering keeps a stack of the locals that own a value
//! with a destructor. A statement's temporaries are dropped when it ends,
//! a scope's locals when it closes, and everything on `return`, last
//! first, as the interpreter releases them. [`drops::elaborate`] then
//! removes the drops of what was moved and guards with a flag the drops
//! of what was moved on some paths only.

mod assert;
mod assets;
mod bits;
mod cell;
mod chains;
mod closures;
mod collections;
mod compare;
mod console;
#[cfg(test)]
pub(crate) mod crosscheck;
mod data;
mod derived;
mod drops;
mod dynamic;
mod files;
mod flatten;
mod foreign_nominals;
mod foreign_tables;
mod memory;
pub use memory::PANIC_VALUE;
mod clock;
mod math;
mod net;
mod numbers;
mod operation_values;
mod parallel;
mod pointer;
mod process;
mod reorder;
mod sequences;
mod shared;
mod tables;
#[cfg(test)]
pub(crate) mod test_helpers;
#[cfg(test)]
mod tests;
mod threads;
mod types;

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use crate::ast::{
    BinaryOperator, Binding, BindingMode, Block, Expression, ExpressionKind, ExternFunction,
    Function, Literal, Statement, UnaryOperator,
};
use crate::driver::{CheckedProject, ProgramIndex};
use crate::ir::{
    self, AbortKind, BinOp, CastKind, CmpOp, Constant, FloatKind, IntKind, IrType, Linkage, Loc,
    Operand, Place, Projection, Root, Rvalue, StatementKind, TerminatorKind,
};
use crate::project::Primitive;
use crate::resolver::{ModuleId, NodeKey, ReferenceTarget, SymbolKey, SymbolKind};
use crate::source::{SourceRange, Span};
use crate::typecheck::Type;

/// A lowered program: its module and the symbol of its entry function, if
/// it has one (an object file for C code needs none).
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub module: ir::Module,
    pub entry: Option<String>,
    /// A test program's tests (05 §13.08), by symbol: the one the run asks
    /// for runs in place of an entry.
    pub tests: Vec<String>,
    /// Where each C symbol the program imports is declared (04 §12.05).
    pub imports: BTreeMap<String, SourceRange>,
    /// Each named local at each of its drops, as drop elaboration found
    /// it, for the comparison with the ownership pass (04 §11.02).
    pub local_drops: Vec<LocalDrop>,
}

/// A named local of a lowered function at one of its drops.
#[derive(Clone, Debug, PartialEq)]
pub struct LocalDrop {
    pub name: String,
    /// The nodes that declare it, in order: two bindings of one name are
    /// two locals, and the arms of an or-pattern declare one local.
    pub declarations: Vec<NodeKey>,
    /// The function that declares it: its file and byte range.
    pub function: SourceRange,
    /// Whether the function is an instantiation of generic code: a move
    /// of a `T` there is a copy when `T` is `i32`.
    pub generic: bool,
    /// Whether a call consumed it as a closure called once: generic code
    /// calls an `F` without moving it, and moves one that is (03 §09.02).
    pub called_once: bool,
    pub state: crate::safety::DropState,
}

/// Why a program can't be lowered: a construct no slice lowers yet, or an
/// entry function that can't be run.
#[derive(Clone, Debug, PartialEq)]
pub struct LowerError {
    pub range: Option<SourceRange>,
    pub message: String,
}

impl std::fmt::Display for LowerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.range {
            Some(range) => write!(
                f,
                "{}:{}..{}: {}",
                range.path, range.start_byte, range.end_byte, self.message
            ),
            None => write!(f, "{}", self.message),
        }
    }
}

type Lowered<T> = Result<T, LowerError>;

/// Lowers the code-module function `entry`, which takes no arguments, and
/// every function it reaches. The project must have checked without
/// errors.
pub fn lower(checked: &CheckedProject, entry: &str) -> Lowered<Program> {
    lower_from(checked, Some(entry))
}

/// [`lower`], or without an entry the exported items alone (an object file that C code calls into).
pub fn lower_from(checked: &CheckedProject, entry: Option<&str>) -> Lowered<Program> {
    lower_roots(checked, entry, &[])
}

/// The program of `tests` (05 §13.08), which runs the one it is asked
/// for.
pub fn lower_tests(checked: &CheckedProject, tests: &[SymbolKey]) -> Lowered<Program> {
    lower_roots(checked, None, tests)
}

fn lower_roots(
    checked: &CheckedProject,
    entry: Option<&str>,
    tests: &[SymbolKey],
) -> Lowered<Program> {
    let mut cx = Lowerer::new(checked);
    let tests = tests
        .iter()
        .map(|key| cx.function_symbol(key, &[]))
        .collect::<Lowered<Vec<String>>>()?;
    let entry = match entry {
        Some(entry) => {
            let Some(key) = cx.entry(entry) else {
                return Err(LowerError {
                    range: None,
                    message: format!("no function `{entry}` to run"),
                });
            };
            let (module, function) = cx.index.functions[&key];
            if !function.parameters.is_empty() {
                return Err(LowerError {
                    range: Some(cx.range(module, function.span)),
                    message: format!("the entry function `{entry}` takes parameters"),
                });
            }
            Some(cx.function_symbol(&key, &[])?)
        }
        None => None,
    };
    // What an `extern` block exports is lowered whether or not the entry
    // reaches it: C code may.
    for (key, name) in cx.index.exports.clone() {
        if key.kind == SymbolKind::Function {
            cx.export_function(&key, &name)?;
        } else {
            cx.global_symbol(&key)?;
        }
    }
    let mut handle_row = false;
    loop {
        if let Some(queued) = cx.queue.pop_front() {
            let instance = match &queued.instance {
                Some((generic, arguments)) => {
                    let arguments = arguments
                        .iter()
                        .map(|argument| cx.ir_type(argument))
                        .collect::<Result<_, _>>()
                        .map_err(|message| LowerError {
                            range: None,
                            message,
                        })?;
                    Some(ir::Instance {
                        generic: generic.clone(),
                        arguments,
                    })
                }
                None => None,
            };
            let lowerer = match queued.body {
                Body::Function(function) => FnLowerer::new(&mut cx, queued, function)?,
                Body::Lambda(_) => FnLowerer::lambda(&mut cx, queued)?,
                Body::Derived(_) => FnLowerer::derived(&mut cx, queued)?,
            };
            let mut lowered = lowerer.lower()?;
            lowered.instance = instance;
            cx.module.functions.push(lowered);
        } else if let Some((symbol, module, binding, global, flag)) = cx.global_queue.pop_front() {
            let lowered =
                FnLowerer::initializer(&mut cx, symbol, module, binding, global, flag).lower()?;
            cx.module.functions.push(lowered);
        } else if cx.handle_book.is_some() && !handle_row {
            // C code that reads a `@handles` table finds a handle's row
            // with `struck_handle_row` (04 §12.06).
            handle_row = true;
            let key = SymbolKey {
                module: vec![crate::project::PRELUDE_MODULE.to_owned()],
                name: "handlesRowForC".to_owned(),
                kind: SymbolKind::Function,
            };
            cx.export_function(&key, "struck_handle_row")?;
        } else {
            break;
        }
    }
    Ok(Program {
        module: cx.module,
        entry,
        tests,
        imports: cx.imports,
        local_drops: cx.local_drops,
    })
}

/// The symbol of a Struck item: `_S`, its module path and its name, joined
/// by dots (04 §11.02 Artifacts).
fn mangle(module_path: &[String], name: &str) -> String {
    let mut symbol = String::from("_S");
    for part in module_path {
        symbol.push('.');
        symbol.push_str(part);
    }
    symbol.push('.');
    symbol.push_str(name);
    symbol
}

/// What a generic body's type parameters stand for in one instantiation,
/// by the parameter's declaring node; empty outside generic code.
type Subst = std::rc::Rc<HashMap<NodeKey, Type>>;

/// A function body to lower: its symbol, declaration, the instantiation
/// it lowers, and the generic it instantiates.
struct Queued<'a> {
    symbol: String,
    module: ModuleId,
    body: Body<'a>,
    subst: Subst,
    /// The generic it instantiates, with its type arguments; their IR
    /// types are found when it is lowered, once every closure type it
    /// names has been made.
    instance: Option<(String, Vec<Type>)>,
}

/// What a queued function lowers: a declared function, or a lambda. Few
/// are queued at once, so the lambda's size costs nothing worth a box.
#[allow(clippy::large_enum_variant)]
enum Body<'a> {
    Function(&'a Function),
    Lambda(closures::LambdaBody<'a>),
    /// A derived method (01 §05.04.07).
    Derived(derived::DerivedBody),
}

/// A nested function seen so far, under the instantiation of the bodies
/// around it.
#[derive(Clone)]
struct Nested<'a> {
    module: ModuleId,
    function: &'a Function,
    symbol: String,
    /// The symbol of the function it is declared in.
    parent: String,
    subst: Subst,
    /// Its parent's generic and type arguments, when the parent is an
    /// instantiation: the nested function instantiates
    /// `<parent's generic>.<name>` with them (and its own).
    instance: Option<(String, Vec<Type>)>,
}

/// What lowering knows about the whole project.
struct Lowerer<'a> {
    checked: &'a CheckedProject,
    /// Where each function, global and method is, and each expression's
    /// type.
    index: ProgramIndex<'a>,
    /// Where each C symbol the program imports is declared, for a link
    /// that can't find it.
    imports: BTreeMap<String, SourceRange>,
    local_drops: Vec<LocalDrop>,
    /// The locals, by function symbol, that a call consumed as a closure
    /// called once (03 §09.02).
    called_once: std::collections::HashSet<(String, u32)>,
    /// Each nested function seen so far, by its declaring node, once per
    /// instantiation of the bodies around it.
    nested: HashMap<NodeKey, Vec<Nested<'a>>>,
    /// The symbol of each function queued or lowered.
    queued: HashSet<String>,
    global_symbols: BTreeMap<SymbolKey, GlobalRef>,
    /// Each asset's global and its length, by the asset's name
    /// (02 §08.02.03).
    asset_globals: BTreeMap<String, (String, u64)>,
    /// The generic and type arguments of each queued instantiation, by
    /// symbol.
    instances: HashMap<String, (String, Vec<Type>)>,
    queue: VecDeque<Queued<'a>>,
    /// Each global initializer to lower: its function's symbol, module,
    /// binding, and the global's and its flag's symbols.
    global_queue: VecDeque<(String, ModuleId, &'a Binding, String, String)>,
    module: ir::Module,
    files: HashMap<String, u32>,
    /// The IR type of each checker type added so far.
    type_ids: BTreeMap<Type, u32>,
    /// The IR types whose values are copied, not moved.
    copy_types: HashSet<u32>,
    /// How many named types are being lowered, one inside another.
    types_in_progress: usize,
    /// The layouts to compare with their facts when the outermost type is
    /// lowered: a type lowered inside another may hold it, so its layout
    /// is known only then.
    pending_layouts: Vec<(u32, String, crate::layout::LayoutFacts)>,
    layout_table: crate::layout::TypeTable,
    /// How each queued method takes `this`, by symbol: its signature's
    /// declared receiver, else its body's.
    receivers: HashMap<String, crate::ast::ReceiverMode>,
    /// Each closure type made so far, with its lambda's function.
    closures: BTreeMap<Type, closures::ClosureInfo>,
    /// Each `dyn` type's index, its effects left out.
    dyns: BTreeMap<Type, u32>,
    /// The `dyn` type of each `Sequence<T>` that leaves its function, by
    /// `T`: its one method gives the next element.
    sequence_dyns: BTreeMap<Type, u32>,
    /// Each vtable's index, by `dyn` type and the source type's label.
    vtables: BTreeMap<(u32, String), u32>,
    /// The checker's `dyn` coercions, by expression: source and target.
    coercions: HashMap<NodeKey, (Type, Type)>,
    /// Each row view type (`Row<T>`, `RowMut<T>`) made so far, with its
    /// row record's index.
    row_views: HashMap<u32, u32>,
    /// Each imported function's table and row view parameters, by symbol
    /// (04 §12.06).
    foreign_tables: HashMap<String, Vec<Option<foreign_tables::TableArgument>>>,
    /// Each imported function with a nominal parameter or result, by
    /// symbol: the nominal layers each parameter is unwrapped from and the
    /// result is wrapped in (04 §12.05).
    foreign_nominals: HashMap<String, foreign_nominals::NominalCrossing>,
    /// Each row record of a sub-table of a table of a union, by its
    /// variant: the variant's fields (02 §07.01).
    variant_row_ids: BTreeMap<SymbolKey, u32>,
    /// Each such row record's union and variant index.
    variant_rows: HashMap<u32, (u32, u32)>,
    /// The IR type of the prelude's `HandleBook`, once a `@handles`
    /// table needs it (04 §11.02.18).
    handle_book: Option<u32>,
}

/// A global's symbol, and the function that initializes it on first use
/// when its initializer isn't a constant.
#[derive(Clone, Debug)]
struct GlobalRef {
    symbol: String,
    init: Option<String>,
}

impl<'a> Lowerer<'a> {
    fn new(checked: &'a CheckedProject) -> Self {
        let resolved = &checked.resolved;
        let typed = &checked.analysis.types;
        Lowerer {
            checked,
            index: ProgramIndex::new(checked),
            imports: BTreeMap::new(),
            local_drops: Vec::new(),
            called_once: std::collections::HashSet::new(),
            nested: HashMap::new(),
            queued: HashSet::new(),
            global_symbols: BTreeMap::new(),
            asset_globals: BTreeMap::new(),
            instances: HashMap::new(),
            queue: VecDeque::new(),
            global_queue: VecDeque::new(),
            module: ir::Module::default(),
            files: HashMap::new(),
            type_ids: BTreeMap::new(),
            copy_types: HashSet::new(),
            types_in_progress: 0,
            pending_layouts: Vec::new(),
            layout_table: crate::layout::type_table(resolved, typed),
            receivers: HashMap::new(),
            closures: BTreeMap::new(),
            dyns: BTreeMap::new(),
            sequence_dyns: BTreeMap::new(),
            vtables: BTreeMap::new(),
            row_views: HashMap::new(),
            handle_book: None,
            foreign_tables: HashMap::new(),
            foreign_nominals: HashMap::new(),
            variant_row_ids: BTreeMap::new(),
            variant_rows: HashMap::new(),
            coercions: checked
                .analysis
                .types
                .dynamic_coercions
                .iter()
                .map(|coercion| {
                    (
                        coercion.node,
                        (coercion.source.clone(), coercion.target.clone()),
                    )
                })
                .collect(),
        }
    }

    /// The code-module function named `name`, as the interpreter finds it.
    fn entry(&self, name: &str) -> Option<SymbolKey> {
        self.index
            .functions
            .keys()
            .find(|key| key.name == name && !is_prelude(key))
            .cloned()
    }

    fn range(&self, module: ModuleId, span: Span) -> SourceRange {
        self.checked.resolved.modules[module.0 as usize]
            .source
            .range(span)
    }

    fn loc(&mut self, module: ModuleId, span: Span) -> Loc {
        let path = self.range(module, span).path;
        let file = match self.files.get(&path) {
            Some(file) => *file,
            None => {
                let file = self.module.files.len() as u32;
                self.module.files.push(path.clone());
                self.files.insert(path, file);
                file
            }
        };
        Loc {
            file,
            start: span.start,
            end: span.end,
        }
    }

    /// The symbol of a module-level function with its type arguments,
    /// queued for lowering the first time it is asked for.
    fn function_symbol(&mut self, key: &SymbolKey, arguments: &[Type]) -> Lowered<String> {
        if let Some((module, function)) = self.index.foreign.get(key).copied() {
            let range = self.range(module, function.span);
            let symbol = self.foreign_function(key, function)?;
            self.imports.insert(symbol.clone(), range);
            return Ok(symbol);
        }
        let Some((module, function)) = self.index.functions.get(key).copied() else {
            return Err(LowerError {
                range: None,
                message: format!("function `{}` has no body to lower", key.name),
            });
        };
        let generic = format!("{}.{}", key.module.join("."), key.name);
        let base = mangle(&key.module, &key.name);
        self.queue_function(
            base,
            generic,
            module,
            function,
            HashMap::new(),
            arguments,
            arguments,
        )
    }

    /// Queues `function` once per instantiation: `arguments` stand for
    /// its own type parameters, `outer` says what the parameters of the
    /// bodies around it (an impl's) stand for, and `named` are the
    /// arguments its symbol and instance name.
    #[allow(clippy::too_many_arguments)]
    fn queue_function(
        &mut self,
        base: String,
        generic: String,
        module: ModuleId,
        function: &'a Function,
        mut outer: HashMap<NodeKey, Type>,
        arguments: &[Type],
        named: &[Type],
    ) -> Lowered<String> {
        let symbol = self.instance_symbol(&base, named);
        if self.queued.contains(&symbol) {
            return Ok(symbol);
        }
        let declaring = &self.checked.resolved.modules[module.0 as usize];
        let parameters: Vec<NodeKey> = function
            .type_parameters
            .iter()
            .map(|parameter| declaring.key(parameter.id))
            .collect();
        if parameters.len() != arguments.len() {
            return Err(LowerError {
                range: Some(self.range(module, function.span)),
                message: format!(
                    "`{}` takes {} type arguments, but lowering has {}",
                    function.name,
                    parameters.len(),
                    arguments.len()
                ),
            });
        }
        outer.extend(parameters.into_iter().zip(arguments.iter().cloned()));
        let instance = (!named.is_empty()).then(|| (generic, named.to_vec()));
        if let Some(instance) = &instance {
            self.instances.insert(symbol.clone(), instance.clone());
        }
        self.queued.insert(symbol.clone());
        self.queue.push_back(Queued {
            symbol: symbol.clone(),
            module,
            body: Body::Function(function),
            subst: std::rc::Rc::new(outer),
            instance,
        });
        Ok(symbol)
    }

    /// The symbol of a nested function with its own type arguments, as
    /// declared under `current`, the instantiation of the body that calls
    /// it, or of a body around that one; queued the first time.
    fn nested_symbol(
        &mut self,
        node: NodeKey,
        current: &Subst,
        arguments: &[Type],
    ) -> Lowered<Option<String>> {
        let found = self.nested.get(&node).and_then(|declared| {
            declared
                .iter()
                .filter(|nested| {
                    nested
                        .subst
                        .iter()
                        .all(|(parameter, ty)| current.get(parameter) == Some(ty))
                })
                .max_by_key(|nested| nested.subst.len())
                .cloned()
        });
        let Some(nested) = found else {
            return Ok(None);
        };
        let outer = (*nested.subst).clone();
        let symbol = self.queue_function(
            nested.symbol.clone(),
            nested.symbol,
            nested.module,
            nested.function,
            outer,
            arguments,
            arguments,
        )?;
        // Declared in an instantiation, it instantiates its parent's
        // generic's nested function with the parent's arguments.
        if let Some((generic, mut parent)) = nested.instance {
            parent.extend(arguments.iter().cloned());
            let instance = (generic, parent);
            if let Some(queued) = self.queue.iter_mut().find(|queued| queued.symbol == symbol) {
                queued.instance = Some(instance.clone());
            }
            self.instances.insert(symbol.clone(), instance);
        }
        Ok(Some(symbol))
    }

    /// Records a nested function under its enclosing function's symbol,
    /// once per instantiation of that function; a second one with the
    /// same name gets a numbered suffix.
    fn declare_nested(
        &mut self,
        module: ModuleId,
        function: &'a Function,
        parent: &str,
        subst: &Subst,
    ) {
        let node = self.checked.resolved.modules[module.0 as usize].key(function.id);
        let base = format!("{parent}.{}", function.name);
        if let Some(declared) = self.nested.get(&node) {
            if declared.iter().any(|nested| nested.parent == parent) {
                return;
            }
        }
        let mut symbol = base.clone();
        let mut counter = 1;
        while self
            .nested
            .values()
            .flatten()
            .any(|nested| nested.symbol == symbol)
        {
            symbol = format!("{base}.{counter}");
            counter += 1;
        }
        let instance = self.instances.get(parent).map(|(generic, arguments)| {
            (format!("{generic}.{}", function.name), arguments.clone())
        });
        self.nested.entry(node).or_default().push(Nested {
            module,
            function,
            symbol,
            parent: parent.to_owned(),
            subst: subst.clone(),
            instance,
        });
    }

    /// The IR record types of the nominal layers of `ty`, outermost
    /// first, and the type it crosses the C ABI as (04 §12.05).
    fn nominal_crossing(&mut self, ty: &Type) -> Result<(Vec<u32>, Type), String> {
        let (layers, base) =
            crate::typecheck::nominal_layers(ty, &self.checked.analysis.types.copy_types);
        let mut records = Vec::new();
        for layer in &layers {
            let IrType::Named(record) = self.ir_type(layer)? else {
                return Err("a nominal type that isn't a record".to_owned());
            };
            records.push(record);
        }
        Ok((records, base))
    }

    /// An imported C function (04 §12.05): an extern under its C name,
    /// declared the first time it is called or named.
    fn foreign_function(&mut self, key: &SymbolKey, function: &ExternFunction) -> Lowered<String> {
        let symbol = function
            .link_name
            .clone()
            .unwrap_or_else(|| function.name.clone());
        let error = |message: String| LowerError {
            range: None,
            message,
        };
        let Some(Type::Function(params, result)) =
            self.checked.analysis.types.symbol_types.get(key).cloned()
        else {
            return Err(error(format!(
                "foreign function `{}` has no type",
                key.name
            )));
        };
        let mut ir_params = Vec::new();
        let mut tables = Vec::new();
        let mut unwrapped = Vec::new();
        for ty in &params {
            let (layers, base) = self.nominal_crossing(ty).map_err(error)?;
            let (ty, table) = self.foreign_parameter(&base).map_err(error)?;
            ir_params.push(ty);
            tables.push(table);
            unwrapped.push(layers);
        }
        if tables.iter().any(Option::is_some) {
            self.foreign_tables.insert(symbol.clone(), tables);
        }
        let (wrapped, result) = self.nominal_crossing(&result).map_err(error)?;
        let result = self.ir_type(&result).map_err(error)?;
        if !wrapped.is_empty() || unwrapped.iter().any(|layers| !layers.is_empty()) {
            self.foreign_nominals.insert(
                symbol.clone(),
                foreign_nominals::NominalCrossing {
                    parameters: unwrapped,
                    result: wrapped,
                    base: result.clone(),
                },
            );
        }
        self.runtime_extern(&symbol, ir_params, result);
        Ok(symbol)
    }

    /// The C-ABI function that exports the Struck function `key` under
    /// `name` (04 §12.05): it calls the function with its parameters and
    /// gives its result.
    fn export_function(&mut self, key: &SymbolKey, name: &str) -> Lowered<()> {
        let internal = self.function_symbol(key, &[])?;
        let error = |message: String| LowerError {
            range: None,
            message,
        };
        let Some(Type::Function(params, result)) =
            self.checked.analysis.types.symbol_types.get(key).cloned()
        else {
            return Err(error(format!(
                "exported function `{}` has no type",
                key.name
            )));
        };
        let mut locals = Vec::new();
        let mut unwrapped = Vec::new();
        for param in &params {
            let (layers, base) = self.nominal_crossing(param).map_err(error)?;
            locals.push(ir::Local {
                ty: self.ir_type(&base).map_err(error)?,
                name: None,
            });
            unwrapped.push(layers);
        }
        let (wrapped, base_result) = self.nominal_crossing(&result).map_err(error)?;
        let inner_result = self.ir_type(&result).map_err(error)?;
        let result = self.ir_type(&base_result).map_err(error)?;
        let count = locals.len() as u32;
        locals.push(ir::Local {
            ty: inner_result,
            name: None,
        });
        // A nominal parameter arrives as its base and is wrapped, layer by
        // layer, before the call; a nominal result leaves as its base
        // (04 §12.05).
        let mut statements = Vec::new();
        let mut args = Vec::new();
        for (index, layers) in unwrapped.iter().enumerate() {
            let mut value = Operand::Copy(Place::local(index as u32));
            for layer in layers.iter().rev() {
                let local = locals.len() as u32;
                locals.push(ir::Local {
                    ty: IrType::Named(*layer),
                    name: None,
                });
                statements.push(ir::Statement {
                    kind: StatementKind::Assign(
                        Place::local(local),
                        Rvalue::Aggregate(ir::AggregateKind::Record(*layer), vec![value]),
                    ),
                    loc: None,
                });
                value = Operand::Move(Place::local(local));
            }
            args.push(value);
        }
        let mut returned = Place::local(count);
        for _ in &wrapped {
            returned.projections.push(ir::Projection::Field(0));
        }
        let terminator = |kind| ir::Terminator { kind, loc: None };
        self.module.functions.push(ir::Function {
            symbol: name.to_owned(),
            linkage: Linkage::Export,
            abi: ir::Abi::C,
            params: count,
            locals,
            result,
            blocks: vec![
                ir::Block {
                    statements,
                    terminator: terminator(ir::TerminatorKind::Call {
                        callee: ir::Callee::Direct(internal),
                        args,
                        destination: Some(Place::local(count)),
                        next: Some(1),
                    }),
                    inlined_at: None,
                },
                ir::Block {
                    statements: Vec::new(),
                    terminator: terminator(ir::TerminatorKind::Return(Operand::Move(returned))),
                    inlined_at: None,
                },
            ],
            loc: None,
            instance: None,
        });
        Ok(())
    }

    /// A global `let`, added to the module the first time it is asked
    /// for. A constant initializer is the global's initial value; any
    /// other runs on first use, as the interpreter runs it, in a function
    /// that a flag global makes run once. A global is never destroyed.
    fn global_symbol(&mut self, key: &SymbolKey) -> Lowered<GlobalRef> {
        if let Some(global) = self.global_symbols.get(key) {
            return Ok(global.clone());
        }
        if let Some((module, data)) = self.index.foreign_data.get(key).copied() {
            // Imported C data: another object defines it (04 §12.05).
            let symbol = data.link_name.clone().unwrap_or_else(|| data.name.clone());
            let range = self.range(module, data.span);
            self.imports.insert(symbol.clone(), range);
            let ty = match self.checked.analysis.types.symbol_types.get(key) {
                Some(ty) => self.ir_type(ty).map_err(|message| LowerError {
                    range: None,
                    message,
                })?,
                None => {
                    return Err(LowerError {
                        range: None,
                        message: format!("foreign value `{}` has no type", key.name),
                    })
                }
            };
            let global = GlobalRef {
                symbol: symbol.clone(),
                init: None,
            };
            self.global_symbols.insert(key.clone(), global.clone());
            self.module.globals.push(ir::Global {
                symbol,
                ty,
                mutable: data.mutable,
                linkage: Linkage::Import,
                init: None,
            });
            return Ok(global);
        }
        let Some((module, binding)) = self.index.globals.get(key).copied() else {
            return Err(LowerError {
                range: None,
                message: format!("no global `{}`", key.name),
            });
        };
        let range = self.range(module, binding.span);
        let ty = match self.checked.analysis.types.symbol_types.get(key) {
            Some(ty) => self.ir_type(ty).map_err(|message| LowerError {
                range: Some(range.clone()),
                message,
            })?,
            None => {
                return Err(LowerError {
                    range: Some(range),
                    message: format!("global `{}` has no type", key.name),
                })
            }
        };
        let exported = self.index.exports.get(key).cloned();
        let symbol = exported
            .clone()
            .unwrap_or_else(|| mangle(&key.module, &key.name));
        let folded = self.fold(module, &binding.value, 0)?;
        if exported.is_some() && folded.is_none() {
            // C may read it before any Struck code runs.
            return Err(LowerError {
                range: Some(range),
                message: format!(
                    "the exported value `{}` needs a constant initializer",
                    key.name
                ),
            });
        }
        let Some(init) = folded else {
            let function = format!("{symbol}.init");
            let flag = format!("{symbol}.ready");
            let global = GlobalRef {
                symbol: symbol.clone(),
                init: Some(function.clone()),
            };
            self.global_symbols.insert(key.clone(), global.clone());
            self.module.globals.push(ir::Global {
                symbol: symbol.clone(),
                ty,
                mutable: true,
                linkage: Linkage::Internal,
                init: None,
            });
            self.module.globals.push(ir::Global {
                symbol: flag.clone(),
                ty: IrType::Bool,
                mutable: true,
                linkage: Linkage::Internal,
                init: Some(Constant::Bool(false)),
            });
            self.global_queue
                .push_back((function, module, binding, symbol, flag));
            return Ok(global);
        };
        let global = GlobalRef {
            symbol: symbol.clone(),
            init: None,
        };
        self.global_symbols.insert(key.clone(), global.clone());
        self.module.globals.push(ir::Global {
            symbol,
            ty,
            mutable: binding.mutable,
            linkage: match exported {
                Some(_) => Linkage::Export,
                None => Linkage::Internal,
            },
            init: Some(init),
        });
        Ok(global)
    }

    /// A global initializer's value, when it is a literal, a negated or
    /// unary-plus constant, or another constant global.
    fn fold(
        &self,
        module: ModuleId,
        expression: &Expression,
        depth: u32,
    ) -> Lowered<Option<Constant>> {
        let key = self.checked.resolved.modules[module.0 as usize].key(expression.id);
        Ok(match &expression.kind {
            ExpressionKind::Literal(literal) => Some(self.literal(
                literal,
                self.index.types.get(&key).copied(),
                module,
                expression.span,
            )?),
            ExpressionKind::Unary {
                operator: UnaryOperator::Positive,
                operand,
            } => self.fold(module, operand, depth)?,
            ExpressionKind::Unary {
                operator: UnaryOperator::Negative,
                operand,
            } => match self.fold(module, operand, depth)? {
                Some(Constant::Int(value, kind)) => value
                    .checked_neg()
                    .filter(|value| kind.holds(*value))
                    .map(|value| Constant::Int(value, kind)),
                Some(Constant::Float(value, kind)) => Some(Constant::Float(-value, kind)),
                _ => None,
            },
            ExpressionKind::Name(_) if depth < 32 => match self.index.references.get(&key) {
                Some(ReferenceTarget::Global(symbol)) if symbol.kind == SymbolKind::Value => {
                    match self.index.globals.get(symbol) {
                        Some((module, binding)) if !binding.mutable => {
                            self.fold(*module, &binding.value, depth + 1)?
                        }
                        _ => None,
                    }
                }
                _ => None,
            },
            _ => None,
        })
    }

    /// A literal's constant, typed as the checker typed it.
    fn literal(
        &self,
        literal: &Literal,
        ty: Option<&Type>,
        module: ModuleId,
        span: Span,
    ) -> Lowered<Constant> {
        let bad = |what: &str| LowerError {
            range: Some(self.range(module, span)),
            message: format!("{what} literal that doesn't parse"),
        };
        Ok(match literal {
            Literal::Integer(text) => {
                let value = crate::integer::literal_value(text).ok_or_else(|| bad("an integer"))?;
                // A `u128` from 2^127 is held as its bits (04 §11.02.06).
                match ty {
                    Some(Type::Float { bits }) => {
                        Constant::Float(round(value as f64, *bits), float_kind(*bits))
                    }
                    Some(ty) => Constant::Int(value as i128, int_kind(ty).unwrap_or(IntKind::I32)),
                    None => Constant::Int(value as i128, IntKind::I32),
                }
            }
            Literal::Float(text) => {
                let bits = match ty {
                    Some(Type::Float { bits }) => *bits,
                    _ => 64,
                };
                let digits: String = text.chars().filter(|c| *c != '_').collect();
                let digits = digits.trim_end_matches("f32").trim_end_matches("f64");
                let value: f64 = digits.parse().map_err(|_| bad("a float"))?;
                Constant::Float(round(value, bits), float_kind(bits))
            }
            Literal::String(text) => Constant::Str(text.clone()),
            // The lexer decoded the literal's one character (06 §15.16).
            Literal::Character(text) => {
                Constant::Char(text.chars().next().ok_or_else(|| bad("a character"))?)
            }
            Literal::Boolean(value) => Constant::Bool(*value),
            Literal::Unit => Constant::Unit,
        })
    }
}

fn is_prelude(key: &SymbolKey) -> bool {
    key.module.first().map(String::as_str) == Some(crate::project::PRELUDE_MODULE)
}

/// The prelude types whose methods are lowered like the project's own:
/// their bodies are plain Struck. The others' bodies stand for the runtime
/// or call methods of numbers.
/// Their bodies are lowered, except the ones that only call themselves:
/// those operations are compiler-known and wait for a later slice.
const LOWERED_PRELUDE_TYPES: [&str; 88] = [
    "Sequence",
    "Json",
    "File",
    "RawFile",
    "Path",
    "Directory",
    "Command",
    "ExitStatus",
    "Pipe",
    "Child",
    "Console",
    "StandardInput",
    "StandardOutput",
    "RawConsole",
    "HandleBook",
    "Math",
    "IpAddress",
    "SocketAddress",
    "Net",
    "RawNet",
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
    "Random",
    "Sha256",
    "Process",
    "Env",
    "RawProcess",
    "Box",
    "Wrapping",
    "Checked",
    "ByteReader",
    "BufferedReader",
    "BufferedWriter",
    "Saturating",
    "Reverse",
    "Arena",
    "Table",
    "Handle",
    "Option",
    "Result",
    "Vec",
    "Deque",
    "PriorityQueue",
    "BitSet",
    "String",
    "Slice",
    "RawBuffer",
    "Array",
    "Rc",
    "Weak",
    "Arc",
    "WeakArc",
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
    "RawThread",
    "Scope",
    "Mutex",
    "MutexGuard",
    "RwLock",
    "ReadGuard",
    "WriteGuard",
    "Hex",
    "Base64",
    "Base32",
    "UnorderedMap",
    "UnorderedSet",
    "OrderedMap",
    "OrderedSet",
];

/// A prelude type whose methods are not lowered yet.
/// Whether a call of `ty.name` is expanded where it is written instead of
/// calling a function, so the operation has no function to name as a value.
fn expands_in_place(ty: &SymbolKey, name: &str) -> bool {
    if crate::typecheck::conversions::is_number_conversion(name)
        && crate::typecheck::is_number_type_name(&ty.name)
    {
        return true;
    }
    if !is_prelude(ty) {
        return false;
    }
    let is = |type_name| ty.name == type_name;
    is_unlowered_prelude(ty)
        || (is("Box") && matches!(name, "new" | "newIn" | "tryNew" | "tryNewIn"))
        || crate::project::primitive(&ty.name, name).is_some()
        || (is("Table") && matches!(name, "row" | "rowMut"))
        || (is("String") && matches!(name, "fromUtf8" | "fromUtf8Lossy" | "len" | "byteAt"))
        || (is("Row") && name == "toOwned")
        || (is("Array") && matches!(name, "filled" | "len"))
        || (is("Vec") && name == "from")
        || (is("Slice") && matches!(name, "len" | "splitAt" | "splitAtMut" | "swap"))
        || !matches!(
            crate::project::index_check(&ty.name, name),
            crate::project::IndexCheck::None
        )
}

fn is_unlowered_prelude(key: &SymbolKey) -> bool {
    is_prelude(key) && !LOWERED_PRELUDE_TYPES.contains(&key.name.as_str())
}

/// `value` as a float of `bits` bits holds it, as the interpreter rounds.
fn round(value: f64, bits: u8) -> f64 {
    if bits == 32 {
        value as f32 as f64
    } else {
        value
    }
}

fn float_kind(bits: u8) -> FloatKind {
    match bits {
        16 => FloatKind::F16,
        32 => FloatKind::F32,
        _ => FloatKind::F64,
    }
}

fn int_kind(ty: &Type) -> Option<IntKind> {
    Some(match ty {
        Type::Integer { signed, bits } => match (signed, bits) {
            (true, 8) => IntKind::I8,
            (true, 16) => IntKind::I16,
            (true, 32) => IntKind::I32,
            (true, 64) => IntKind::I64,
            (true, 128) => IntKind::I128,
            (false, 8) => IntKind::U8,
            (false, 16) => IntKind::U16,
            (false, 32) => IntKind::U32,
            (false, 64) => IntKind::U64,
            (false, 128) => IntKind::U128,
            _ => return None,
        },
        Type::Isize => IntKind::Isize,
        Type::Usize => IntKind::Usize,
        _ => return None,
    })
}

/// A block being built: its statements, and its terminator once it ends.
struct Building {
    statements: Vec<ir::Statement>,
    terminator: Option<ir::Terminator>,
}

/// Lowers one function body, or one global's initializer.
struct FnLowerer<'l, 'a> {
    cx: &'l mut Lowerer<'a>,
    module: ModuleId,
    function: Option<&'a Function>,
    /// A global initializer's binding, and the global's and its flag's
    /// symbols.
    initializer: Option<(&'a Binding, String, String)>,
    symbol: String,
    params: u32,
    locals: Vec<ir::Local>,
    blocks: Vec<Building>,
    current: u32,
    vars: HashMap<NodeKey, u32>,
    result: IrType,
    /// The locals that own a value with a destructor, in the order they
    /// took it: `true` for a binding or a parameter, which lives until its
    /// scope closes, `false` for a temporary, which lives until its
    /// statement ends.
    stack: Vec<(u32, bool)>,
    /// What the type parameters of the generic bodies being lowered stand
    /// for.
    subst: Subst,
    /// A lambda's body, and where each variable it captures lives: in its
    /// environment, or behind a reference there.
    lambda: Option<closures::LambdaBody<'a>>,
    captured: HashMap<NodeKey, Place>,
    /// The sides of the comparison an `assert` is lowering, evaluated
    /// before it (05 §13.08): their places stand in for them.
    evaluated: HashMap<NodeKey, (Place, IrType)>,
    /// A pipeline's value, waiting for its stage's call (by node): it
    /// goes first, or into the stage's `$`. The type is the pipeline's,
    /// which the checker types instead of the stage's call; then the
    /// value's own type.
    piped: Option<(NodeKey, Operand, IrType, IrType)>,
    /// In the function of an operation named as a value (04 §11.02.11
    /// "Function values"): the node that named it, the function's own
    /// parameters with the result's IR type, and the result's checked
    /// type. The call lowerings take them in place of a call's.
    preset: Option<(NodeKey, PipedArguments, Type)>,
    /// Each sequence binding's chain, waiting for its consumer.
    plans: HashMap<NodeKey, chains::Plan>,
    /// The sequence bindings whose chains own elements, each with the
    /// scope stack's length where it was made: one still unconsumed when
    /// its scope closes destroys them all (02 §07.06.04).
    sequences: Vec<(usize, NodeKey)>,
    /// The chain loops over owned elements the code is inside, innermost
    /// last, each with the scope stack's length where it opened: a
    /// `return` destroys what each hasn't reached after the locals above
    /// that mark.
    chains: Vec<(usize, chains::Plan)>,
    /// While a pattern binds for a guard or one pattern of an or-pattern:
    /// each binding's node, its local and the place a value binding copied
    /// (06 §15.05 "Guards").
    bind_log: Option<Vec<(NodeKey, u32, Option<Place>)>>,
    /// The derived method being lowered, if this is one.
    derived: Option<derived::DerivedBody>,
    /// While the place an assignment writes is lowered: an index on its
    /// path into a user type calls `indexMut`, not `index` (01 §05.04).
    writing: bool,
}

/// `None` when the code diverged: the current block ended in a return,
/// an abort or a call that never returns, and nothing after it runs.
type Value = Option<Operand>;

/// A call's arguments with their types, and its result type.
type PipedArguments = (Vec<(Operand, IrType)>, IrType);

impl<'l, 'a> FnLowerer<'l, 'a> {
    fn new(cx: &'l mut Lowerer<'a>, queued: Queued<'a>, function: &'a Function) -> Lowered<Self> {
        let Queued {
            symbol,
            module,
            subst,
            ..
        } = queued;
        let mut this = FnLowerer {
            cx,
            module,
            function: Some(function),
            initializer: None,
            symbol,
            params: function.parameters.len() as u32,
            locals: Vec::new(),
            blocks: Vec::new(),
            current: 0,
            vars: HashMap::new(),
            result: IrType::Unit,
            stack: Vec::new(),
            subst,
            lambda: None,
            captured: HashMap::new(),
            evaluated: HashMap::new(),
            piped: None,
            preset: None,
            plans: HashMap::new(),
            sequences: Vec::new(),
            chains: Vec::new(),
            bind_log: None,
            derived: None,
            writing: false,
        };
        let key = this.key(function.id);
        let typed = &this.cx.checked.analysis.types;
        // A method's signature leaves out a declared receiver, whose type
        // is its parameter's.
        let signature = match typed.method_types.get(&key) {
            Some(Type::Function(parameters, result)) => {
                let mut parameters = parameters.clone();
                if function.declared_receiver().is_some() {
                    let receiver = function
                        .parameters
                        .first()
                        .and_then(|this_| typed.local_types.get(&this.key(this_.id)));
                    let receiver = receiver.map(|receiver| {
                        this.cx
                            .checked
                            .analysis
                            .types
                            .instantiate(receiver, &this.subst)
                    });
                    let Some(mut receiver) = receiver else {
                        return Err(this.error(function.span, "a receiver with no checked type"));
                    };
                    // A bare `this` takes `this` as the signature declares.
                    while let Type::Reference { target, .. } = receiver {
                        receiver = *target;
                    }
                    let receiver = match this.cx.receivers.get(&this.symbol) {
                        Some(crate::ast::ReceiverMode::Consume) => receiver,
                        Some(crate::ast::ReceiverMode::Mutable) => Type::Reference {
                            mutable: true,
                            target: Box::new(receiver),
                        },
                        _ => Type::Reference {
                            mutable: false,
                            target: Box::new(receiver),
                        },
                    };
                    parameters.insert(0, receiver);
                }
                Some(Type::Function(parameters, result.clone()))
            }
            _ => this
                .cx
                .index
                .types
                .get(&key)
                .copied()
                .cloned()
                .or_else(|| this.global_signature()),
        };
        let signature =
            signature.map(|ty| this.cx.checked.analysis.types.instantiate(&ty, &this.subst));
        let Some(Type::Function(parameters, result)) = signature else {
            return Err(this.error(
                function.span,
                format!("function `{}` has no checked signature", function.name),
            ));
        };
        for (parameter, ty) in function.parameters.iter().zip(&parameters) {
            let ty = this.ir_type(ty, parameter.span)?;
            let local = this.local(ty, Some(parameter.name.clone()));
            this.own(local, true);
            this.vars.insert(this.key(parameter.id), local);
        }
        this.result = this.ir_type(&result, function.span)?;
        Ok(this)
    }

    /// The function that runs a global's initializer on first use.
    fn initializer(
        cx: &'l mut Lowerer<'a>,
        symbol: String,
        module: ModuleId,
        binding: &'a Binding,
        global: String,
        flag: String,
    ) -> Self {
        let mut this = Self::initializer_like(cx, symbol, module);
        this.initializer = Some((binding, global, flag));
        this
    }

    /// A lowerer of a body that is not a function's or a lambda's: it has
    /// no parameters until its maker adds them.
    fn initializer_like(cx: &'l mut Lowerer<'a>, symbol: String, module: ModuleId) -> Self {
        FnLowerer {
            cx,
            module,
            function: None,
            initializer: None,
            symbol,
            params: 0,
            locals: Vec::new(),
            blocks: Vec::new(),
            current: 0,
            vars: HashMap::new(),
            result: IrType::Unit,
            stack: Vec::new(),
            subst: Subst::default(),
            lambda: None,
            captured: HashMap::new(),
            evaluated: HashMap::new(),
            piped: None,
            preset: None,
            plans: HashMap::new(),
            sequences: Vec::new(),
            chains: Vec::new(),
            bind_log: None,
            derived: None,
            writing: false,
        }
    }

    /// A shared `this` of a scalar (`impl Shape for i32`) is the scalar
    /// itself, as the checker types it: the method is called with `&i32`
    /// (a vtable passes a pointer), and the body reads a copy of it.
    fn scalar_receiver(&mut self, function: &'a Function) {
        if !matches!(
            function.declared_receiver(),
            Some(crate::ast::ReceiverMode::Shared)
        ) {
            return;
        }
        let Some(parameter) = function.parameters.first() else {
            return;
        };
        let key = self.key(parameter.id);
        let Some(&local) = self.vars.get(&key) else {
            return;
        };
        let IrType::Ptr {
            mutable: false,
            target,
        } = self.locals[local as usize].ty.clone()
        else {
            return;
        };
        if !matches!(
            *target,
            IrType::Bool | IrType::Char | IrType::Int(_) | IrType::Float(_)
        ) {
            return;
        }
        let copy = self.local(*target, Some(parameter.name.clone()));
        let mut pointee = Place::local(local);
        pointee.projections.push(Projection::Deref);
        let loc = self.loc(function.span);
        self.assign(Place::local(copy), Rvalue::Use(Operand::Copy(pointee)), loc);
        self.vars.insert(key, copy);
    }

    fn global_signature(&self) -> Option<Type> {
        let module = &self.cx.checked.resolved.modules[self.module.0 as usize];
        self.cx
            .checked
            .analysis
            .types
            .symbol_types
            .get(&SymbolKey {
                module: module.module_path.clone(),
                name: self.function?.name.clone(),
                kind: SymbolKind::Function,
            })
            .cloned()
    }

    fn lower(mut self) -> Lowered<ir::Function> {
        // A lambda called once has its entry block already.
        if self.blocks.is_empty() {
            self.new_block();
        }
        if let Some(body) = self.derived.clone() {
            self.lower_derived(&body)?;
            return self.finish(body.span);
        }
        let span = match (self.function, self.initializer.clone()) {
            (None, None) if self.lambda.is_some() => {
                let lambda = self.lambda.clone().expect("checked above");
                if let Some(value) = self.block(lambda.body)? {
                    let loc = self.loc(lambda.body.span);
                    self.ret(value, loc);
                }
                lambda.expression.span
            }
            (Some(function), _) => {
                let body = function
                    .body
                    .as_ref()
                    .expect("only functions with bodies are queued");
                self.scalar_receiver(function);
                if let Some(value) = self.block(body)? {
                    let loc = self.loc(body.span);
                    self.ret(value, loc);
                }
                function.span
            }
            (None, Some((binding, global, flag))) => {
                // Runs once: the flag is set when the value is stored.
                let loc = self.loc(binding.span);
                let global_place = |symbol: &str| Place {
                    root: Root::Global(symbol.to_owned()),
                    projections: Vec::new(),
                };
                let compute = self.new_block();
                let done = self.new_block();
                self.terminate(
                    TerminatorKind::Branch {
                        condition: Operand::Copy(global_place(&flag)),
                        then: done,
                        otherwise: compute,
                    },
                    loc,
                );
                self.switch_to(done);
                self.terminate(TerminatorKind::Return(Operand::Const(Constant::Unit)), loc);
                self.switch_to(compute);
                if let Some(value) = self.expression(&binding.value)? {
                    let value = self.detach(value, loc);
                    self.end_statement(0, loc);
                    self.assign(global_place(&global), Rvalue::Use(value), loc);
                    self.assign(
                        global_place(&flag),
                        Rvalue::Use(Operand::Const(Constant::Bool(true))),
                        loc,
                    );
                    self.terminate(TerminatorKind::Return(Operand::Const(Constant::Unit)), loc);
                }
                binding.span
            }
            (None, None) => unreachable!("a lowerer has a function or an initializer"),
        };
        self.finish(span)
    }

    /// The function the blocks built so far make, its drops elaborated.
    fn finish(mut self, span: Span) -> Lowered<ir::Function> {
        let loc = self.loc(span);
        let blocks = self
            .blocks
            .into_iter()
            .map(|block| ir::Block {
                statements: block.statements,
                terminator: block.terminator.unwrap_or(ir::Terminator {
                    kind: TerminatorKind::Abort(AbortKind::Unreachable),
                    loc: None,
                }),
                inlined_at: None,
            })
            .collect();
        let mut function = ir::Function {
            symbol: self.symbol,
            linkage: Linkage::Internal,
            abi: ir::Abi::Struck,
            params: self.params,
            locals: self.locals,
            result: self.result,
            blocks,
            loc: Some(loc),
            instance: None,
        };
        let names: Vec<Option<String>> = function
            .locals
            .iter()
            .map(|local| local.name.clone())
            .collect();
        let found =
            drops::elaborate(&self.cx.module, &mut function).map_err(|message| LowerError {
                range: Some(self.cx.range(self.module, span)),
                message,
            })?;
        let mut declarations: HashMap<u32, Vec<NodeKey>> = HashMap::new();
        for (key, local) in &self.vars {
            declarations.entry(*local).or_default().push(*key);
        }
        for declared in declarations.values_mut() {
            declared.sort();
        }
        for (local, state) in found {
            if let Some(name) = &names[local as usize] {
                self.cx.local_drops.push(LocalDrop {
                    name: name.clone(),
                    declarations: declarations.get(&local).cloned().unwrap_or_default(),
                    function: self.cx.range(self.module, span),
                    generic: !self.subst.is_empty(),
                    called_once: self
                        .cx
                        .called_once
                        .contains(&(function.symbol.clone(), local)),
                    state,
                });
            }
        }
        Ok(function)
    }

    // ----- destruction -------------------------------------------------

    /// Records that `local` owns a value with a destructor, if its type has
    /// one.
    fn own(&mut self, local: u32, binding: bool) {
        if self.cx.module.needs_drop(&self.locals[local as usize].ty) {
            self.stack.push((local, binding));
        }
    }

    /// Whether the current block can still run statements.
    fn live(&self) -> bool {
        self.blocks[self.current as usize].terminator.is_none()
    }

    fn drop_local(&mut self, local: u32, loc: Loc) {
        if self.live() {
            self.blocks[self.current as usize]
                .statements
                .push(ir::Statement {
                    kind: StatementKind::Drop(Place::local(local)),
                    loc: Some(loc),
                });
        }
    }

    /// Ends a statement: its temporaries since `mark` are dropped, last
    /// first; its bindings stay.
    fn end_statement(&mut self, mark: usize, loc: Loc) {
        let made = self.stack.split_off(mark);
        for (local, binding) in made.iter().rev() {
            if !binding {
                self.drop_local(*local, loc);
            }
        }
        self.stack
            .extend(made.into_iter().filter(|(_, binding)| *binding));
    }

    /// Closes a scope: everything it owns since `mark` is dropped, last
    /// first.
    fn close_scope(&mut self, mark: usize, loc: Loc) {
        let split = self.sequences.partition_point(|(at, _)| *at < mark);
        let mut sequences = self.sequences.split_off(split);
        let locals = self.stack.split_off(mark);
        for index in (mark..mark + locals.len()).rev() {
            while sequences.last().is_some_and(|(at, _)| *at > index) {
                let (_, key) = sequences.pop().expect("checked above");
                if let Some(plan) = self.plans.remove(&key) {
                    self.close_unconsumed(plan, loc);
                }
            }
            self.drop_local(locals[index - mark].0, loc);
        }
        while let Some((_, key)) = sequences.pop() {
            if let Some(plan) = self.plans.remove(&key) {
                self.close_unconsumed(plan, loc);
            }
        }
    }

    /// Moves a value that must outlive the drops about to run into a local
    /// that nothing drops; [`Self::attach`] gives it an owner again.
    fn detach(&mut self, value: Operand, loc: Loc) -> Operand {
        let Operand::Move(place) = &value else {
            return value;
        };
        let ty = self.place_type(place);
        if !self.cx.module.needs_drop(&ty) {
            return value;
        }
        let local = self.local(ty, None);
        self.assign(Place::local(local), Rvalue::Use(value), loc);
        Operand::Move(Place::local(local))
    }

    /// A detached value, owned again as a temporary of the current
    /// statement.
    fn attach(&mut self, value: Operand) -> Operand {
        if let Operand::Move(Place {
            root: Root::Local(local),
            projections,
        }) = &value
        {
            if projections.is_empty() {
                self.own(*local, false);
            }
        }
        value
    }

    /// `return value`: everything owned is dropped, last first.
    fn ret(&mut self, value: Operand, loc: Loc) {
        let value = self.detach(value, loc);
        let mut chains = self.chains.clone();
        let mut sequences = self.sequences.clone();
        let close_sequences =
            |this: &mut Self, sequences: &mut Vec<(usize, NodeKey)>, above: Option<usize>| {
                while sequences
                    .last()
                    .is_some_and(|(at, _)| above.is_none_or(|index| *at > index))
                {
                    let (_, key) = sequences.pop().expect("checked above");
                    if let Some(plan) = this.plans.get(&key).cloned() {
                        this.close_unconsumed(plan, loc);
                    }
                }
            };
        for index in (0..self.stack.len()).rev() {
            close_sequences(self, &mut sequences, Some(index));
            while chains.last().is_some_and(|(mark, _)| *mark > index) {
                let (_, plan) = chains.pop().expect("checked above");
                self.close(plan, loc);
            }
            let local = self.stack[index].0;
            self.drop_local(local, loc);
        }
        close_sequences(self, &mut sequences, None);
        while let Some((_, plan)) = chains.pop() {
            self.close(plan, loc);
        }
        self.terminate(TerminatorKind::Return(value), loc);
    }

    /// The type of a place.
    fn place_type(&self, place: &Place) -> IrType {
        let mut ty = match &place.root {
            Root::Local(local) => self.locals[*local as usize].ty.clone(),
            Root::Global(symbol) => self
                .cx
                .module
                .globals
                .iter()
                .find(|global| global.symbol == *symbol)
                .map(|global| global.ty.clone())
                .unwrap_or(IrType::Unit),
        };
        let mut variant = None;
        for projection in &place.projections {
            match projection {
                Projection::Variant(index) => variant = Some(*index),
                Projection::Field(index) => {
                    ty = self
                        .cx
                        .field_at(&ty, variant.take(), *index)
                        .unwrap_or(IrType::Unit);
                }
                Projection::Deref => {
                    ty = match ty {
                        IrType::Ptr { target, .. }
                        | IrType::Box(target)
                        | IrType::ArenaBox(target) => *target,
                        other => other,
                    }
                }
                Projection::Index(_) => {
                    ty = match ty {
                        IrType::Array(element, _)
                        | IrType::Slice(element)
                        | IrType::Buffer(element)
                        | IrType::ArenaBuffer(element) => *element,
                        IrType::Str => IrType::Int(IntKind::U8),
                        other => other,
                    }
                }
            }
        }
        ty
    }

    // ----- building ----------------------------------------------------

    fn key(&self, node: crate::ast::NodeId) -> NodeKey {
        self.cx.checked.resolved.modules[self.module.0 as usize].key(node)
    }

    fn loc(&mut self, span: Span) -> Loc {
        self.cx.loc(self.module, span)
    }

    fn error(&self, span: Span, message: impl Into<String>) -> LowerError {
        LowerError {
            range: Some(self.cx.range(self.module, span)),
            message: message.into(),
        }
    }

    fn unsupported(&self, span: Span, what: &str) -> LowerError {
        self.error(span, format!("{what} (not in the native backend yet)"))
    }

    /// An error from finding a symbol, placed at `span` when it has no
    /// place of its own.
    fn at(&self, span: Span, error: LowerError) -> LowerError {
        match error.range {
            Some(_) => error,
            None if error.message.contains("native backend yet") => self.error(span, error.message),
            None => self.unsupported(span, &error.message),
        }
    }

    fn ir_type(&mut self, ty: &Type, span: Span) -> Lowered<IrType> {
        let ty = self.cx.checked.analysis.types.instantiate(ty, &self.subst);
        let lowered = self.cx.ir_type(&ty);
        lowered.map_err(|message| self.error(span, message))
    }

    /// `Square.area` named as a value (03 §09.01): the function of the
    /// method's instance, made once per type argument list, or for an
    /// operation the compiler expands, the function holding its expansion
    /// (04 §11.02.11 "Function values").
    fn method_value(
        &mut self,
        expression: &'a Expression,
        qualifier: &'a Expression,
        name: &str,
    ) -> Lowered<Value> {
        let (ty, mut type_arguments) = match self.parameter_type(qualifier) {
            Some(Type::Named(key, arguments)) => (Lowerer::union_of(&key), arguments),
            Some(other) => match crate::typecheck::method_owner(&other) {
                Some(key) => (key, Vec::new()),
                None => return Err(self.error(expression.span, "a method of a type with none")),
            },
            None => match self.named_type(qualifier) {
                Some(key) => (key, Vec::new()),
                None => return Err(self.error(expression.span, "a method of no type")),
            },
        };
        let repr = crate::typecheck::codes::REPR_FUNCTIONS.contains(&name)
            && !self
                .cx
                .index
                .methods
                .contains_key(&(ty.clone(), name.to_owned()));
        type_arguments.extend(self.type_arguments(self.key(expression.id)));
        if !repr && expands_in_place(&ty, name) {
            if let Some(symbol) = self.operation_value(expression, &ty, name, &type_arguments)? {
                return Ok(Some(Operand::Const(Constant::Function(symbol))));
            }
        }
        if repr || expands_in_place(&ty, name) {
            return Err(self.unsupported(
                expression.span,
                &format!(
                    "the compiler-known operation `{}.{name}` as a value",
                    ty.name
                ),
            ));
        }
        let wanted = self.picked_trait_arguments(expression);
        let symbol = self
            .cx
            .impl_method_symbol(&ty, name, &type_arguments, wanted.as_deref())
            .map_err(|error| self.at(expression.span, error))?;
        Ok(Some(Operand::Const(Constant::Function(symbol))))
    }

    /// The trait arguments of the impl the checker picked for `callee`,
    /// where the type has several impls of one generic trait with the
    /// method (01 §05.04.04 "Choosing the impl").
    pub(super) fn picked_trait_arguments(&self, callee: &Expression) -> Option<Vec<Type>> {
        let types = &self.cx.checked.analysis.types;
        types
            .method_calls
            .get(&self.key(callee.id))
            .filter(|call| !call.trait_arguments.is_empty())
            .map(|call| {
                call.trait_arguments
                    .iter()
                    .map(|argument| types.instantiate(argument, &self.subst))
                    .collect()
            })
    }

    /// The type a type parameter's name stands for (`M` in `M.unit()`), in
    /// the instantiation being lowered.
    fn parameter_type(&self, expression: &Expression) -> Option<Type> {
        let expression = match &expression.kind {
            ExpressionKind::Turbofish { value, .. } => value,
            _ => expression,
        };
        if !matches!(expression.kind, ExpressionKind::Name(_)) {
            return None;
        }
        match self.cx.index.references.get(&self.key(expression.id)) {
            Some(ReferenceTarget::Local { node, .. }) => self.subst.get(node).cloned(),
            _ => None,
        }
    }

    /// The checker's type of a node, in the instantiation being lowered.
    fn checked_type(&self, node: NodeKey) -> Option<Type> {
        let ty = self.cx.index.types.get(&node)?;
        Some(self.cx.checked.analysis.types.instantiate(ty, &self.subst))
    }

    /// The type arguments a generic use at `node` (`id` in `id(x)`) gives
    /// its parameters, in order, in the instantiation being lowered.
    fn type_arguments(&self, node: NodeKey) -> Vec<Type> {
        self.cx
            .checked
            .analysis
            .types
            .type_arguments
            .get(&node)
            .map(|arguments| {
                arguments
                    .iter()
                    .map(|(_, ty)| self.cx.checked.analysis.types.instantiate(ty, &self.subst))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The variant a literal builds when the checker typed it as a union
    /// with that literal variant (`let word: Keyword = "ship";`): the
    /// variant's name is the literal's text, its sign included
    /// (06 §15.05).
    fn literal_variant(&mut self, expression: &Expression) -> Lowered<Option<String>> {
        let text = match &expression.kind {
            ExpressionKind::Literal(literal) => literal.source_text(),
            ExpressionKind::Unary {
                operator: UnaryOperator::Negative,
                operand,
            } => match &operand.kind {
                ExpressionKind::Literal(Literal::Integer(raw) | Literal::Float(raw)) => {
                    format!("-{raw}")
                }
                _ => return Ok(None),
            },
            _ => return Ok(None),
        };
        let Some(Type::Named(..)) = self.checked_type(self.key(expression.id)) else {
            return Ok(None);
        };
        let ty = self.type_of(expression)?;
        Ok(self.cx.variant(&ty, &text).map(|_| text))
    }

    /// The checker's type of an expression.
    fn type_of(&mut self, expression: &Expression) -> Lowered<IrType> {
        match self.checked_type(self.key(expression.id)) {
            Some(ty) => self.ir_type(&ty, expression.span),
            None => Err(self.error(expression.span, "an expression with no checked type")),
        }
    }

    fn local(&mut self, ty: IrType, name: Option<String>) -> u32 {
        self.locals.push(ir::Local { ty, name });
        self.locals.len() as u32 - 1
    }

    fn new_block(&mut self) -> u32 {
        self.blocks.push(Building {
            statements: Vec::new(),
            terminator: None,
        });
        self.blocks.len() as u32 - 1
    }

    fn switch_to(&mut self, block: u32) {
        self.current = block;
    }

    fn assign(&mut self, place: Place, rvalue: Rvalue, loc: Loc) {
        self.statement_kind(StatementKind::Assign(place, rvalue), loc);
    }

    fn statement_kind(&mut self, kind: StatementKind, loc: Loc) {
        self.blocks[self.current as usize]
            .statements
            .push(ir::Statement {
                kind,
                loc: Some(loc),
            });
    }

    fn terminate(&mut self, kind: TerminatorKind, loc: Loc) {
        self.blocks[self.current as usize].terminator = Some(ir::Terminator {
            kind,
            loc: Some(loc),
        });
    }

    fn goto(&mut self, target: u32, loc: Loc) {
        self.terminate(TerminatorKind::Goto(target), loc);
    }

    /// A fresh temporary holding `rvalue`: read by copy when its type is
    /// copied, and otherwise moved out of, and owned until the statement
    /// ends.
    fn temp(&mut self, ty: IrType, rvalue: Rvalue, loc: Loc) -> Operand {
        let local = self.local(ty, None);
        self.assign(Place::local(local), rvalue, loc);
        self.hold(local)
    }

    /// The operand that reads a fresh local: a copy, or a move of a
    /// temporary that is owned until the statement ends.
    fn hold(&mut self, local: u32) -> Operand {
        if self.cx.is_copy(&self.locals[local as usize].ty) {
            Operand::Copy(Place::local(local))
        } else {
            self.own(local, false);
            Operand::Move(Place::local(local))
        }
    }

    /// The value at `place`, of type `ty`, copied or moved into a
    /// temporary.
    fn read(&mut self, place: Place, ty: IrType, loc: Loc) -> Operand {
        if self.cx.is_copy(&ty) {
            return self.temp(ty, Rvalue::Use(Operand::Copy(place)), loc);
        }
        // Moving `*b` out of a box moves the box, then frees its memory
        // (02 §07.06): the box goes to a local no drop sees. A box in an
        // arena leaves its memory to the arena.
        if let Some((Projection::Deref, boxed)) = place.projections.split_last() {
            let boxed = Place {
                root: place.root.clone(),
                projections: boxed.to_vec(),
            };
            let box_ty = self.place_type(&boxed);
            if matches!(box_ty, IrType::Box(_) | IrType::ArenaBox(_)) {
                let global = matches!(box_ty, IrType::Box(_));
                let holder = self.local(box_ty, None);
                self.assign(Place::local(holder), Rvalue::Use(Operand::Move(boxed)), loc);
                let mut inner = Place::local(holder);
                inner.projections.push(Projection::Deref);
                let value = self.temp(ty, Rvalue::Use(Operand::Move(inner)), loc);
                if global {
                    self.blocks[self.current as usize]
                        .statements
                        .push(ir::Statement {
                            kind: StatementKind::Free(Place::local(holder)),
                            loc: Some(loc),
                        });
                }
                return value;
            }
        }
        self.temp(ty, Rvalue::Use(Operand::Move(place)), loc)
    }

    /// Ends the current block with an abort when `condition` holds, and
    /// carries on in a new block when it doesn't.
    fn abort_if(&mut self, condition: Operand, abort: AbortKind, loc: Loc) {
        let fail = self.new_block();
        let next = self.new_block();
        self.terminate(
            TerminatorKind::Branch {
                condition,
                then: fail,
                otherwise: next,
            },
            loc,
        );
        self.switch_to(fail);
        self.terminate(TerminatorKind::Abort(abort), loc);
        self.switch_to(next);
    }

    // ----- statements --------------------------------------------------

    /// Lowers a block in its own scope; its value is the tail's, or unit.
    /// Each statement's temporaries are dropped when it ends, the tail's
    /// after it, then the block's locals, last first.
    fn block(&mut self, block: &'a Block) -> Lowered<Value> {
        let scope = self.stack.len();
        let loc = self.loc(block.span);
        for statement in &block.statements {
            let mark = self.stack.len();
            let live = self.statement(statement)?;
            self.end_statement(mark, loc);
            if !live {
                self.stack.truncate(scope);
                return Ok(None);
            }
        }
        let mark = self.stack.len();
        let value = match &block.tail {
            Some(tail) => self.expression(tail)?,
            None => Some(Operand::Const(Constant::Unit)),
        };
        let Some(value) = value else {
            self.stack.truncate(scope);
            return Ok(None);
        };
        let value = self.detach(value, loc);
        self.end_statement(mark, loc);
        self.close_scope(scope, loc);
        Ok(Some(self.attach(value)))
    }

    /// Lowers a statement; `false` when it diverged.
    fn statement(&mut self, statement: &'a Statement) -> Lowered<bool> {
        match statement {
            Statement::Binding(binding) => self.binding(binding),
            Statement::Function(function) => {
                let parent = self.symbol.clone();
                let subst = self.subst.clone();
                self.cx
                    .declare_nested(self.module, function, &parent, &subst);
                Ok(true)
            }
            Statement::Return { value, span } => {
                let value = match value {
                    Some(value) => match self.expression(value)? {
                        Some(value) => value,
                        None => return Ok(false),
                    },
                    None => Operand::Const(Constant::Unit),
                };
                let loc = self.loc(*span);
                self.ret(value, loc);
                Ok(false)
            }
            // The value, then the place; the old value is dropped before
            // the new one is stored.
            Statement::Assignment {
                target,
                value,
                span,
            } => {
                let Some(value) = self.expression(value)? else {
                    return Ok(false);
                };
                let value = match self.flattened_assign(target, value.clone(), *span)? {
                    true => return Ok(true),
                    false => value,
                };
                let mut place = self.target(target)?;
                let loc = self.loc(*span);
                // A whole `mut this` is the value its reference points at.
                if let IrType::Ptr {
                    mutable: true,
                    target: pointee,
                } = self.place_type(&place)
                {
                    if *pointee == self.type_of(target)? {
                        place.projections.push(Projection::Deref);
                    }
                }
                if self.cx.module.needs_drop(&self.place_type(&place)) {
                    self.push_drop(place.clone(), loc);
                }
                self.assign(place, Rvalue::Use(value), loc);
                Ok(true)
            }
            Statement::CompoundAssignment {
                op,
                target,
                value,
                span,
            } => self.compound(*op, target, value, *span),
            Statement::Expression { expression, .. } => Ok(self.expression(expression)?.is_some()),
            Statement::Unsafe { block, .. } => Ok(self.block(block)?.is_some()),
            Statement::If {
                condition,
                then_block,
                else_block,
                span,
            } => {
                let loc = self.loc(*span);
                let Some((then, otherwise)) = self.branch_blocks(condition, loc)? else {
                    return Ok(false);
                };
                let mut join = None;
                self.switch_to(then);
                if self.block(then_block)?.is_some() {
                    self.join(&mut join, loc);
                }
                self.switch_to(otherwise);
                let reaches = match else_block {
                    Some(block) => self.block(block)?.is_some(),
                    None => true,
                };
                if reaches {
                    self.join(&mut join, loc);
                }
                Ok(self.continue_at(join))
            }
            Statement::While {
                condition,
                body,
                span,
            } => {
                let loc = self.loc(*span);
                let header = self.new_block();
                self.goto(header, loc);
                self.switch_to(header);
                self.loop_rest(condition, body, None, loc)
            }
            // The loop's binding lives until the loop ends.
            Statement::ForC(each) => {
                let scope = self.stack.len();
                let loc = self.loc(each.span);
                if !self.binding(&each.binding)? {
                    self.stack.truncate(scope);
                    return Ok(false);
                }
                let header = self.new_block();
                self.goto(header, loc);
                self.switch_to(header);
                let reaches = self.loop_rest(&each.condition, &each.body, Some(each), loc)?;
                if reaches {
                    self.close_scope(scope, loc);
                } else {
                    self.stack.truncate(scope);
                }
                Ok(reaches)
            }
            Statement::ForEach {
                binding_id,
                binding,
                iterable,
                body,
                parallel: true,
                span,
                ..
            } => self.parallel_for(*binding_id, binding, iterable, body, *span),
            Statement::ForEach {
                binding_id,
                binding,
                iterable,
                body,
                span,
                ..
            } => self.for_range(*binding_id, binding, iterable, body, *span),
            Statement::Destructure {
                pattern,
                value,
                span,
            } => self.destructure(pattern, value, *span),
        }
    }

    /// Ends the current block with a jump to `join`, made on first use.
    fn join(&mut self, join: &mut Option<u32>, loc: Loc) {
        let target = match join {
            Some(target) => *target,
            None => {
                let target = self.new_block();
                *join = Some(target);
                target
            }
        };
        self.goto(target, loc);
    }

    /// Continues in `join`; `false` when no path reached it.
    fn continue_at(&mut self, join: Option<u32>) -> bool {
        match join {
            Some(join) => {
                self.switch_to(join);
                true
            }
            None => false,
        }
    }

    /// A loop from its header block on: the condition, the body, a C-style
    /// loop's update, and the jump back.
    fn loop_rest(
        &mut self,
        condition: &'a Expression,
        body: &'a Block,
        each: Option<&'a crate::ast::ForCStatement>,
        loc: Loc,
    ) -> Lowered<bool> {
        let header = self.current;
        let mark = self.stack.len();
        let Some(condition) = self.expression(condition)? else {
            self.stack.truncate(mark);
            return Ok(false);
        };
        self.end_statement(mark, loc);
        let inside = self.new_block();
        let exit = self.new_block();
        self.terminate(
            TerminatorKind::Branch {
                condition,
                then: inside,
                otherwise: exit,
            },
            loc,
        );
        self.switch_to(inside);
        if self.block(body)?.is_some() {
            let mark = self.stack.len();
            let updated = match each {
                Some(each) => match each.update_operator {
                    Some(op) => {
                        self.compound(op, &each.update_target, &each.update_value, each.span)?
                    }
                    None => match self.expression(&each.update_value)? {
                        Some(value) => {
                            let place = self.target(&each.update_target)?;
                            if self.cx.module.needs_drop(&self.place_type(&place)) {
                                self.push_drop(place.clone(), loc);
                            }
                            self.assign(place, Rvalue::Use(value), loc);
                            true
                        }
                        None => false,
                    },
                },
                None => true,
            };
            if updated {
                self.end_statement(mark, loc);
                self.goto(header, loc);
            } else {
                self.stack.truncate(mark);
            }
        }
        self.switch_to(exit);
        Ok(true)
    }

    /// `for (let i in a..b)`: `a` then `b` once, each a `usize`, and the
    /// body for every index from `a` up to `b`.
    fn for_range(
        &mut self,
        binding_id: crate::ast::NodeId,
        name: &str,
        iterable: &'a Expression,
        body: &'a Block,
        span: Span,
    ) -> Lowered<bool> {
        let ExpressionKind::Range { start, end } = &iterable.kind else {
            return self.for_each(binding_id, name, iterable, body, span);
        };
        let Some(low) = self.expression(start)? else {
            return Ok(false);
        };
        let Some(high) = self.expression(end)? else {
            return Ok(false);
        };
        let loc = self.loc(span);
        let usize = IrType::Int(IntKind::Usize);
        let index = self.local(usize.clone(), None);
        self.assign(Place::local(index), Rvalue::Use(low), loc);
        let header = self.new_block();
        self.goto(header, loc);
        self.switch_to(header);
        let more = self.temp(
            IrType::Bool,
            Rvalue::Compare(CmpOp::Lt, Operand::Copy(Place::local(index)), high),
            loc,
        );
        let inside = self.new_block();
        let exit = self.new_block();
        self.terminate(
            TerminatorKind::Branch {
                condition: more,
                then: inside,
                otherwise: exit,
            },
            loc,
        );
        self.switch_to(inside);
        let variable = self.local(usize, Some(name.to_owned()));
        let key = self.key(binding_id);
        self.vars.insert(key, variable);
        self.assign(
            Place::local(variable),
            Rvalue::Use(Operand::Copy(Place::local(index))),
            loc,
        );
        if self.block(body)?.is_some() {
            // The index is below `b`, so adding one never overflows.
            self.assign(
                Place::local(index),
                Rvalue::Binary(
                    BinOp::Add,
                    Operand::Copy(Place::local(index)),
                    Operand::Const(Constant::Int(1, IntKind::Usize)),
                ),
                loc,
            );
            self.goto(header, loc);
        }
        self.switch_to(exit);
        Ok(true)
    }

    /// `let name = value;`, or a borrowing `let`, whose temporary lives
    /// until the scope ends.
    fn binding(&mut self, binding: &'a Binding) -> Lowered<bool> {
        let loc = self.loc(binding.span);
        if binding.mode == BindingMode::Value {
            if let Some(done) = self.sequence_binding(binding.id, &binding.value)? {
                return Ok(done);
            }
        }
        let value = match binding.mode {
            BindingMode::Value => self.expression(&binding.value)?,
            mode => self.borrow(
                &binding.value,
                mode == BindingMode::MutableBorrow,
                true,
                loc,
            )?,
        };
        let Some(value) = value else {
            return Ok(false);
        };
        let key = self.key(binding.id);
        let ty = match self.checked_type(key) {
            Some(ty) => self.ir_type(&ty, binding.span)?,
            None => self.type_of(&binding.value)?,
        };
        let local = self.local(ty, Some(binding.name.clone()));
        self.vars.insert(key, local);
        self.assign(Place::local(local), Rvalue::Use(value), loc);
        self.own(local, true);
        Ok(true)
    }

    /// `target op= value`: the value first, then the target's current
    /// value, as the interpreter evaluates it; an abort points at `value`.
    fn compound(
        &mut self,
        op: BinaryOperator,
        target: &'a Expression,
        value: &'a Expression,
        span: Span,
    ) -> Lowered<bool> {
        let Some(right) = self.expression(value)? else {
            return Ok(false);
        };
        let place = self.target(target)?;
        let ty = self.type_of(target)?;
        let loc = self.loc(span);
        // A user type's `addAssign(this: &mut Self, other)` and the like.
        let (inner, inner_ty) = self.deref_all(place.clone(), ty.clone());
        if matches!(inner_ty, IrType::Named(_)) {
            let Some(name) = op.trait_method(true) else {
                return Err(self.unsupported(span, "a compound assignment operator"));
            };
            let this = self.temp(
                IrType::ptr(true, inner_ty),
                Rvalue::Ref {
                    mutable: true,
                    place: inner,
                },
                loc,
            );
            let done =
                self.operator_method((target, target), name, vec![this, right], IrType::Unit, loc)?;
            return Ok(done.is_some());
        }
        let left = self.temp(ty.clone(), Rvalue::Use(Operand::Copy(place.clone())), loc);
        let at = self.loc(value.span);
        let result = self.arithmetic(op, ty, left, right, at);
        self.assign(place, Rvalue::Use(result), loc);
        Ok(true)
    }

    /// The place an assignment writes.
    fn target(&mut self, target: &'a Expression) -> Lowered<Place> {
        let outer = std::mem::replace(&mut self.writing, true);
        let place = self.place(target);
        self.writing = outer;
        match place? {
            Some((place, _)) => Ok(place),
            None => Err(self.unsupported(target.span, "an assignment to a temporary")),
        }
    }

    // ----- expressions -------------------------------------------------

    fn expression(&mut self, expression: &'a Expression) -> Lowered<Value> {
        let value = self.uncoerced(expression)?;
        self.coerce(expression, value)
    }

    /// `expression`'s value as its own type, before a `dyn` coercion.
    fn uncoerced(&mut self, expression: &'a Expression) -> Lowered<Value> {
        let loc = self.loc(expression.span);
        if let Some((place, ty)) = self.evaluated.get(&self.key(expression.id)).cloned() {
            return Ok(Some(self.read(place, ty, loc)));
        }
        if let Some(value) = self.chain_value(expression)? {
            return Ok(value);
        }
        if let Some(text) = self.literal_variant(expression)? {
            return Ok(Some(self.unit_variant(expression, &text, loc)?));
        }
        match &expression.kind {
            ExpressionKind::Literal(literal) => {
                let ty = self.checked_type(self.key(expression.id));
                let constant =
                    self.cx
                        .literal(literal, ty.as_ref(), self.module, expression.span)?;
                Ok(Some(Operand::Const(constant)))
            }
            ExpressionKind::Name(_) => self.name(expression, loc),
            ExpressionKind::Unary { operator, operand } => {
                self.unary(*operator, operand, expression, loc)
            }
            ExpressionKind::Binary {
                operator,
                left,
                right,
            } => self.binary(*operator, left, right, expression, loc),
            ExpressionKind::If {
                condition,
                then_block,
                else_block,
            } => self.choice(expression, condition, then_block, else_block, loc),
            ExpressionKind::Call { callee, arguments } => {
                self.call(expression, callee, arguments, loc)
            }
            ExpressionKind::Field { value, name } => self.field(expression, value, name, loc),
            ExpressionKind::Index { value, index } => self.index_value(expression, value, index),
            ExpressionKind::Range { .. } => self.range_value(expression),
            ExpressionKind::Tuple(elements) => self.tuple(expression, elements, loc),
            ExpressionKind::ArrayLiteral(elements) => self.array_literal(expression, elements, loc),
            ExpressionKind::Record { fields, .. } => self.record(expression, fields, loc),
            ExpressionKind::Lambda {
                parameters, body, ..
            } => self.closure(expression, parameters, body, loc),
            ExpressionKind::Match { scrutinee, arms } => {
                self.match_expression(expression, scrutinee, arms, loc)
            }
            ExpressionKind::Placeholder => {
                Err(self.unsupported(expression.span, "a partial application"))
            }
            ExpressionKind::Is { .. } => self.condition_value(expression, loc),
            ExpressionKind::Variant { .. } => Err(self.error(
                expression.span,
                "a cheap variant the checker didn't write out",
            )),
            // `id::<i32>` as a value: the name, with the turbofish's
            // arguments, which the checker keys by the name.
            ExpressionKind::Turbofish { value, .. } => match &value.kind {
                ExpressionKind::Name(_) => self.name(value, loc),
                ExpressionKind::Field {
                    value: qualifier,
                    name,
                } => self.field(value, qualifier, name, loc),
                _ => Err(self.unsupported(expression.span, "a turbofish on this expression")),
            },
        }
    }

    /// A name read by value: a local or a global, copied or moved into a
    /// temporary, or a union's unit variant.
    fn name(&mut self, expression: &'a Expression, loc: Loc) -> Lowered<Value> {
        // A bound sequence passed on or returned: its value.
        if let Some(key) = self.sequence_local(expression) {
            let plan = self
                .plans
                .remove(&key)
                .expect("a sequence local has a plan");
            let Some(ty) = self.checked_type(self.key(expression.id)) else {
                return Err(self.error(expression.span, "a sequence with no checked type"));
            };
            let _ = loc;
            return self.box_sequence(plan, &ty, expression.span).map(Some);
        }
        match self.cx.index.references.get(&self.key(expression.id)) {
            Some(ReferenceTarget::GlobalVariant(_, variant)) => {
                return self.unit_variant(expression, variant, loc).map(Some)
            }
            Some(ReferenceTarget::Global(symbol)) if symbol.kind == SymbolKind::Variant => {
                let variant = symbol.name.rsplit('.').next().unwrap_or_default();
                return self.unit_variant(expression, variant, loc).map(Some);
            }
            Some(ReferenceTarget::Local { node, .. })
                if !self.vars.contains_key(node) && !self.captured.contains_key(node) =>
            {
                let type_arguments = self.type_arguments(self.key(expression.id));
                let subst = self.subst.clone();
                return match self
                    .cx
                    .nested_symbol(*node, &subst, &type_arguments)
                    .map_err(|error| self.at(expression.span, error))?
                {
                    Some(symbol) => Ok(Some(Operand::Const(Constant::Function(symbol)))),
                    None => Err(self.unsupported(expression.span, "a function used as a value")),
                };
            }
            Some(ReferenceTarget::Global(symbol)) if symbol.kind == SymbolKind::Function => {
                if is_prelude(symbol) && symbol.name == "print" {
                    let IrType::Fn(signature) = self.type_of(expression)? else {
                        return Err(self.error(expression.span, "a standard function's type"));
                    };
                    let symbol = self.cx.print_value(*signature);
                    return Ok(Some(Operand::Const(Constant::Function(symbol))));
                }
                if is_prelude(symbol) && symbol.name == "panic" {
                    let IrType::Fn(signature) = self.type_of(expression)? else {
                        return Err(self.error(expression.span, "a standard function's type"));
                    };
                    let symbol = self.cx.panic_value(*signature);
                    return Ok(Some(Operand::Const(Constant::Function(symbol))));
                }
                if is_prelude(symbol) {
                    return Err(self.unsupported(
                        expression.span,
                        &format!("the standard function `{}` as a value", symbol.name),
                    ));
                }
                let type_arguments = self.type_arguments(self.key(expression.id));
                let symbol = self
                    .cx
                    .function_symbol(symbol, &type_arguments)
                    .map_err(|error| self.at(expression.span, error))?;
                return Ok(Some(Operand::Const(Constant::Function(symbol))));
            }
            Some(ReferenceTarget::Global(symbol)) if symbol.kind != SymbolKind::Value => {
                return Err(self.unsupported(expression.span, "a function used as a value"))
            }
            _ => {}
        }
        let Some((mut place, mut ty)) = self.place(expression)? else {
            return Err(self.error(expression.span, "a name with no place"));
        };
        // A borrowed `this` read as a value is the value it points at
        // (01 §05.04.02 "Operands").
        if let IrType::Ptr { target, .. } = &ty {
            if **target == self.type_of(expression)? {
                ty = (**target).clone();
                place.projections.push(Projection::Deref);
            }
        }
        Ok(Some(self.read(place, ty, loc)))
    }

    fn unary(
        &mut self,
        operator: UnaryOperator,
        operand: &'a Expression,
        expression: &'a Expression,
        loc: Loc,
    ) -> Lowered<Value> {
        if matches!(operator, UnaryOperator::Not | UnaryOperator::Negative)
            && matches!(self.type_of(operand)?, IrType::Named(_))
        {
            let Some(value) = self.operator_operand(operand)? else {
                return Ok(None);
            };
            let name = match operator {
                UnaryOperator::Not => "not",
                _ => "neg",
            };
            let ty = self.type_of(expression)?;
            return self.operator_method((expression, operand), name, vec![value], ty, loc);
        }
        match operator {
            UnaryOperator::Positive => self.expression(operand),
            UnaryOperator::Not => {
                let Some(value) = self.expression(operand)? else {
                    return Ok(None);
                };
                // A `bool`'s negation, or an integer's bits flipped.
                let ty = self.type_of(expression)?;
                Ok(Some(self.temp(
                    ty,
                    Rvalue::Unary(ir::UnOp::Not, value),
                    loc,
                )))
            }
            UnaryOperator::Negative => {
                let ty = self.type_of(expression)?;
                // `-2147483648`: the literal with its sign, which fits
                // where the literal alone doesn't.
                if let (ExpressionKind::Literal(literal), IrType::Int(kind)) = (&operand.kind, &ty)
                {
                    let checked = self.checked_type(self.key(operand.id));
                    if let Constant::Int(value, _) =
                        self.cx
                            .literal(literal, checked.as_ref(), self.module, operand.span)?
                    {
                        return Ok(Some(Operand::Const(Constant::Int(-value, *kind))));
                    }
                }
                let Some(value) = self.expression(operand)? else {
                    return Ok(None);
                };
                match ty {
                    IrType::Int(kind) => {
                        // `-x` is `0 - x`, which overflows exactly when `-x`
                        // doesn't fit.
                        let zero = Operand::Const(Constant::Int(0, kind));
                        Ok(Some(self.checked(BinOp::Sub, ty, zero, value, loc)))
                    }
                    _ => Ok(Some(self.temp(
                        ty,
                        Rvalue::Unary(ir::UnOp::Neg, value),
                        loc,
                    ))),
                }
            }
            UnaryOperator::BorrowShared | UnaryOperator::BorrowMutable => self.borrow(
                operand,
                operator == UnaryOperator::BorrowMutable,
                false,
                loc,
            ),
            UnaryOperator::Dereference => self.dereference(expression, operand, loc),
            UnaryOperator::Try => self.try_expression(expression, operand, loc),
            // Replaced after type checking (02 §06.01.06).
            UnaryOperator::Mut | UnaryOperator::Move => {
                Err(self.unsupported(expression.span, "an argument mark"))
            }
        }
    }

    fn binary(
        &mut self,
        operator: BinaryOperator,
        left: &'a Expression,
        right: &'a Expression,
        expression: &'a Expression,
        loc: Loc,
    ) -> Lowered<Value> {
        match operator {
            BinaryOperator::Pipeline => self.pipeline(left, right, expression, loc),
            BinaryOperator::And | BinaryOperator::Or if expression.tests_pattern() => {
                self.condition_value(expression, loc)
            }
            BinaryOperator::And | BinaryOperator::Or => {
                let result = self.local(IrType::Bool, None);
                let Some(first) = self.expression(left)? else {
                    return Ok(None);
                };
                self.assign(Place::local(result), Rvalue::Use(first.clone()), loc);
                let rest = self.new_block();
                let join = self.new_block();
                let (then, otherwise) = if operator == BinaryOperator::And {
                    (rest, join)
                } else {
                    (join, rest)
                };
                self.terminate(
                    TerminatorKind::Branch {
                        condition: first,
                        then,
                        otherwise,
                    },
                    loc,
                );
                self.switch_to(rest);
                if let Some(second) = self.expression(right)? {
                    self.assign(Place::local(result), Rvalue::Use(second), loc);
                    self.goto(join, loc);
                }
                self.switch_to(join);
                Ok(Some(Operand::Copy(Place::local(result))))
            }
            BinaryOperator::Equal
            | BinaryOperator::NotEqual
            | BinaryOperator::Less
            | BinaryOperator::LessEqual
            | BinaryOperator::Greater
            | BinaryOperator::GreaterEqual => {
                if let Some(string_left) = self.string_against_str(left, right) {
                    return self.compare_string_with_str(operator, left, right, string_left, loc);
                }
                let ty = self.type_of(left)?;
                // Raw pointers compare their addresses (02 §06.06).
                let addresses = self
                    .checked_type(self.key(left.id))
                    .is_some_and(|checked| crate::typecheck::raw_pointer(&checked).is_some());
                let (_, looked) = self.deref_all(Place::local(0), ty.clone());
                // A box compares the value it holds (02 §06.02).
                if !addresses
                    && (matches!(looked, IrType::Named(_) | IrType::Tuple(_))
                        || matches!(ty, IrType::Box(_) | IrType::ArenaBox(_)))
                {
                    return self.compare_values(operator, left, right, expression, loc);
                }
                // A generic value read by reference compares the scalar it
                // points at (01 §05.04 "Operators").
                let scalar = |ty: &IrType| {
                    matches!(
                        ty,
                        IrType::Int(_) | IrType::Float(_) | IrType::Bool | IrType::Char
                    )
                };
                let right_ty = self.type_of(right)?;
                let (_, right_looked) = self.deref_all(Place::local(0), right_ty.clone());
                if !addresses
                    && scalar(&looked)
                    && scalar(&right_looked)
                    && (looked != ty || right_looked != right_ty)
                {
                    return self.compare_scalars_behind_references(operator, left, right, loc);
                }
                let text = ty == IrType::ptr(false, IrType::Str)
                    && matches!(operator, BinaryOperator::Equal | BinaryOperator::NotEqual);
                if !text
                    && !addresses
                    && !matches!(
                        ty,
                        IrType::Int(_) | IrType::Float(_) | IrType::Bool | IrType::Char
                    )
                {
                    return Err(self.unsupported(
                        expression.span,
                        "a comparison of values that aren't numbers, `bool`, `char` or text",
                    ));
                }
                let Some(a) = self.expression(left)? else {
                    return Ok(None);
                };
                let Some(b) = self.expression(right)? else {
                    return Ok(None);
                };
                let op = match operator {
                    BinaryOperator::Equal => CmpOp::Eq,
                    BinaryOperator::NotEqual => CmpOp::Ne,
                    BinaryOperator::Less => CmpOp::Lt,
                    BinaryOperator::LessEqual => CmpOp::Le,
                    BinaryOperator::Greater => CmpOp::Gt,
                    _ => CmpOp::Ge,
                };
                Ok(Some(self.temp(
                    IrType::Bool,
                    Rvalue::Compare(op, a, b),
                    loc,
                )))
            }
            _ => {
                let ty = self.type_of(expression)?;
                if matches!(self.type_of(left)?, IrType::Named(_)) {
                    let Some(a) = self.operator_operand(left)? else {
                        return Ok(None);
                    };
                    let Some(b) = self.operator_operand(right)? else {
                        return Ok(None);
                    };
                    let Some(name) = operator.trait_method(false) else {
                        return Err(self.unsupported(expression.span, "an operator on a record"));
                    };
                    return self.operator_method((expression, left), name, vec![a, b], ty, loc);
                }
                if !matches!(ty, IrType::Int(_) | IrType::Float(_)) {
                    return Err(self.unsupported(
                        expression.span,
                        "an operator on values that aren't numbers",
                    ));
                }
                let Some(a) = self.expression(left)? else {
                    return Ok(None);
                };
                let Some(b) = self.expression(right)? else {
                    return Ok(None);
                };
                Ok(Some(self.arithmetic(operator, ty, a, b, loc)))
            }
        }
    }

    /// `a op b` on numbers of type `ty`: integers abort on overflow and on
    /// division by zero, which is checked first; floats don't abort.
    fn arithmetic(
        &mut self,
        operator: BinaryOperator,
        ty: IrType,
        a: Operand,
        b: Operand,
        loc: Loc,
    ) -> Operand {
        if let (Some(op), IrType::Int(kind)) = (bits::bit_op(operator), &ty) {
            return self.bit_operation(op, *kind, a, b, loc);
        }
        let op = match operator {
            BinaryOperator::Add => BinOp::Add,
            BinaryOperator::Subtract => BinOp::Sub,
            BinaryOperator::Multiply => BinOp::Mul,
            BinaryOperator::Divide => BinOp::Div,
            _ => BinOp::Rem,
        };
        let IrType::Int(kind) = ty else {
            return self.temp(ty, Rvalue::Binary(op, a, b), loc);
        };
        match op {
            BinOp::Add | BinOp::Sub | BinOp::Mul => self.checked(op, ty, a, b, loc),
            _ => {
                let zero = self.temp(
                    IrType::Bool,
                    Rvalue::Compare(CmpOp::Eq, b.clone(), Operand::Const(Constant::Int(0, kind))),
                    loc,
                );
                self.abort_if(zero, AbortKind::DivideByZero, loc);
                if kind.signed() {
                    // `MIN / -1` and `MIN % -1` overflow.
                    let min = if kind.bits() == 128 {
                        i128::MIN
                    } else {
                        -(1i128 << (kind.bits() - 1))
                    };
                    let is_min = self.temp(
                        IrType::Bool,
                        Rvalue::Compare(
                            CmpOp::Eq,
                            a.clone(),
                            Operand::Const(Constant::Int(min, kind)),
                        ),
                        loc,
                    );
                    let is_minus_one = self.temp(
                        IrType::Bool,
                        Rvalue::Compare(
                            CmpOp::Eq,
                            b.clone(),
                            Operand::Const(Constant::Int(-1, kind)),
                        ),
                        loc,
                    );
                    let both = self.temp(
                        IrType::Bool,
                        Rvalue::Binary(BinOp::And, is_min, is_minus_one),
                        loc,
                    );
                    self.abort_if(both, AbortKind::Overflow, loc);
                }
                self.temp(ty, Rvalue::Binary(op, a, b), loc)
            }
        }
    }

    /// A checked integer operation: aborts with `overflow` when the flag is
    /// set, and otherwise is the wrapped result.
    fn checked(&mut self, op: BinOp, ty: IrType, a: Operand, b: Operand, loc: Loc) -> Operand {
        let pair = self.local(IrType::Tuple(vec![ty, IrType::Bool]), None);
        self.assign(Place::local(pair), Rvalue::Checked(op, a, b), loc);
        let field = |index| Place {
            root: Root::Local(pair),
            projections: vec![Projection::Field(index)],
        };
        self.abort_if(Operand::Copy(field(1)), AbortKind::Overflow, loc);
        Operand::Copy(field(0))
    }

    /// `if (c) { a } else { b }`: one arm runs.
    fn choice(
        &mut self,
        expression: &'a Expression,
        condition: &'a Expression,
        then_arm: &'a Block,
        else_arm: &'a Block,
        loc: Loc,
    ) -> Lowered<Value> {
        let ty = self.type_of(expression)?;
        let Some((then, otherwise)) = self.branch_blocks(condition, loc)? else {
            return Ok(None);
        };
        let result = match ty {
            IrType::Unit | IrType::Never => None,
            ty => Some(self.local(ty, None)),
        };
        let mut join = None;
        for (block, arm) in [(then, then_arm), (otherwise, else_arm)] {
            self.switch_to(block);
            let value = self.block(arm)?;
            if let Some(value) = value {
                if let Some(result) = result {
                    self.assign(Place::local(result), Rvalue::Use(value), loc);
                }
                self.join(&mut join, loc);
            }
        }
        if !self.continue_at(join) {
            return Ok(None);
        }
        Ok(Some(match result {
            Some(result) => self.hold(result),
            None => Operand::Const(Constant::Unit),
        }))
    }

    fn call(
        &mut self,
        call: &'a Expression,
        callee: &'a Expression,
        arguments: &'a [Expression],
        loc: Loc,
    ) -> Lowered<Value> {
        // `id::<i32>(x)` and `b.with::<i64>(x)` call what the turbofish
        // gives arguments to.
        let named = match &callee.kind {
            ExpressionKind::Turbofish { value, .. } => &**value,
            _ => callee,
        };
        if let ExpressionKind::Field { value: base, name } = &named.kind {
            // The checker keys a call's facts by the callee, or by the
            // field under a turbofish.
            let method_calls = &self.cx.checked.analysis.types.method_calls;
            let callee = if method_calls.contains_key(&self.key(callee.id)) {
                callee
            } else {
                named
            };
            if let ([argument], Some(name)) = (arguments, self.number_conversion(named)) {
                return self.conversion(call, name, argument, loc);
            }
            // `M.unit()` in a body generic over `M`: the type `M` stands
            // for in this instantiation, a named type or a builtin one with
            // its own impl (`impl Arith for i64`).
            let parameter = self.parameter_type(base).and_then(|ty| match ty {
                Type::Named(key, arguments) => Some((Lowerer::union_of(&key), arguments)),
                other => crate::typecheck::method_owner(&other).map(|key| (key, Vec::new())),
            });
            if let Some((ty, receiver_arguments)) = parameter {
                let mut type_arguments = receiver_arguments;
                type_arguments.extend(self.type_arguments(self.key(callee.id)));
                let symbol = self
                    .cx
                    .method_symbol(&ty, name, &type_arguments)
                    .map_err(|error| self.at(call.span, error))?;
                return self.call_with(call, symbol, Vec::new(), arguments, loc);
            }
            if let Some(ty) = self.named_type(base) {
                if crate::typecheck::codes::REPR_FUNCTIONS.contains(&name.as_str())
                    && !self
                        .cx
                        .index
                        .methods
                        .contains_key(&(ty.clone(), name.clone()))
                {
                    return self.repr_call(call, &ty, name, arguments, loc);
                }
                if crate::typecheck::texts::TEXT_FUNCTIONS.contains(&name.as_str())
                    && !self
                        .cx
                        .index
                        .methods
                        .contains_key(&(ty.clone(), name.clone()))
                {
                    return self.text_call(call, &ty, name, arguments, loc);
                }
                if crate::typecheck::is_box(&ty)
                    && matches!(name.as_str(), "new" | "newIn" | "tryNew" | "tryNewIn")
                {
                    return self.box_new(call, name, arguments, loc);
                }
                let primitive = crate::project::primitive(&ty.name, name);
                if let Some(primitive) = primitive.filter(|_| is_prelude(&ty)) {
                    return match primitive {
                        Primitive::Buffer(op) => self.raw_buffer(call, op, arguments, loc),
                        Primitive::Table(op) => self.raw_table(call, op, arguments, loc),
                        Primitive::Handles(op) => self.raw_handles(call, op, arguments, loc),
                        Primitive::Shared(op) => self.raw_shared(call, op, arguments, loc),
                        Primitive::Cell(op) => self.raw_cell(call, op, arguments, loc),
                        Primitive::Thread(op) => self.raw_thread(call, op, arguments, loc),
                        Primitive::Pointer(op) => self.raw_pointer(call, op, arguments, loc),
                        Primitive::Process(op) => self.raw_process(op, arguments, loc),
                        Primitive::Net(op) => self.raw_net(op, arguments, loc),
                        Primitive::Console(op) => self.raw_console(op, arguments, loc),
                        Primitive::File(op) => self.raw_file(op, arguments, loc),
                        Primitive::Clock(op) => self.raw_clock(op, arguments, loc),
                        Primitive::Math(op) => self.math(call, op, arguments, loc),
                        Primitive::Mem(crate::project::MemOp::Replace) => {
                            self.mem_replace(call, arguments, loc)
                        }
                    };
                }
                if crate::typecheck::is_prelude_type(&ty, "Table")
                    && matches!(name.as_str(), "row" | "rowMut")
                {
                    return self.table_row(call, name, arguments, loc);
                }
                if crate::typecheck::is_prelude_type(&ty, "Table")
                    && crate::project::acts_on_whole_union_table(name)
                {
                    let type_arguments = self.type_arguments(self.key(callee.id));
                    if let Some(value) =
                        self.union_table_call(call, &ty, name, &type_arguments, arguments, loc)?
                    {
                        return Ok(value);
                    }
                }
                let type_arguments = self.type_arguments(self.key(callee.id));
                if let Some(value) =
                    self.reorder_call(call, &ty, name, arguments, &type_arguments, loc)?
                {
                    return Ok(value);
                }
                if is_prelude(&ty) && crate::project::reads_asset(&ty.name, name) {
                    return self.asset_bytes(call, arguments, loc);
                }
                if is_unlowered_prelude(&ty) {
                    return Err(self.unsupported(
                        call.span,
                        &format!("the standard function `{}.{name}`", ty.name),
                    ));
                }
                if let Some(value) = self.known_collection_call(call, &ty, name, arguments)? {
                    return Ok(value);
                }
                let type_arguments = self.type_arguments(self.key(callee.id));
                let wanted = self.picked_trait_arguments(callee);
                let symbol = self
                    .cx
                    .impl_method_symbol(&ty, name, &type_arguments, wanted.as_deref())
                    .map_err(|error| self.at(call.span, error))?;
                if let Some(value) =
                    self.checked_vector_call(call, &ty, name, &symbol, arguments)?
                {
                    return Ok(value);
                }
                return self.call_with(call, symbol, Vec::new(), arguments, loc);
            }
            if self
                .cx
                .checked
                .analysis
                .types
                .method_calls
                .contains_key(&self.key(callee.id))
            {
                return self.method_call(call, base, callee, name, arguments, loc);
            }
            // Otherwise the field holds a function value: `(job.run)()`.
        }
        let mut type_arguments = self.type_arguments(self.key(named.id));
        if type_arguments.is_empty() {
            type_arguments = self.type_arguments(self.key(callee.id));
        }
        let symbol = match (
            &named.kind,
            self.cx.index.references.get(&self.key(named.id)),
        ) {
            (ExpressionKind::Name(_), Some(ReferenceTarget::Global(symbol)))
                if symbol.kind == SymbolKind::Function =>
            {
                if is_prelude(symbol) {
                    if symbol.name == "panic" {
                        return self.panic(arguments, loc);
                    }
                    if symbol.name == "print" {
                        return self.print(arguments, loc);
                    }
                    if symbol.name == "assert" {
                        return self.assert(call, arguments, loc);
                    }
                }
                self.cx
                    .function_symbol(symbol, &type_arguments)
                    .map_err(|error| self.at(call.span, error))?
            }
            (ExpressionKind::Name(_), Some(ReferenceTarget::Local { node, .. }))
                if !self.vars.contains_key(node) && !self.captured.contains_key(node) =>
            {
                let subst = self.subst.clone();
                match self
                    .cx
                    .nested_symbol(*node, &subst, &type_arguments)
                    .map_err(|error| self.at(call.span, error))?
                {
                    Some(symbol) => symbol,
                    None => return Err(self.unsupported(call.span, "a call of a function value")),
                }
            }
            // A closure calls its lambda; anything else is a function
            // value, called through its pointer.
            _ => {
                let mut ty = self.checked_type(self.key(callee.id));
                loop {
                    match ty {
                        Some(Type::Reference { target, .. }) => ty = Some(*target),
                        // A `Box<dyn Fn ...>` is called through its value.
                        Some(Type::Named(key, arguments))
                            if crate::typecheck::is_box(&key)
                                && matches!(
                                    arguments.first(),
                                    Some(Type::DynamicFunction { .. })
                                ) =>
                        {
                            ty = arguments.into_iter().next();
                        }
                        _ => break,
                    }
                }
                if let Some(closure @ Type::Closure { .. }) = ty {
                    return self.closure_call(call, callee, &closure, arguments, loc);
                }
                if let Some(Type::DynamicFunction { .. }) = ty {
                    return self.dynamic_function_call(call, callee, arguments, loc);
                }
                let Some(value) = self.expression(callee)? else {
                    return Ok(None);
                };
                let value = match value {
                    // A function value read through its reference (a read
                    // parameter `f: F`, 02 §06.01.06 "Modes") is loaded.
                    Operand::Move(mut place) | Operand::Copy(mut place) => {
                        while let IrType::Ptr { target, .. } = self.place_type(&place) {
                            if !matches!(*target, IrType::Ptr { .. } | IrType::Fn(_)) {
                                break;
                            }
                            place.projections.push(Projection::Deref);
                        }
                        Operand::Copy(place)
                    }
                    value => value,
                };
                return self.call_callee(
                    call,
                    ir::Callee::Indirect(value),
                    Vec::new(),
                    arguments,
                    loc,
                );
            }
        };
        self.call_with(call, symbol, Vec::new(), arguments, loc)
    }

    /// The checked type of the call `call`, or in an operation value's
    /// function, the type its operation gives.
    pub(super) fn call_type(&self, call: &Expression) -> Option<Type> {
        let key = self.key(call.id);
        match &self.preset {
            Some((node, _, result)) if *node == key => Some(result.clone()),
            _ => self.checked_type(key),
        }
    }

    /// Calls `symbol` with `args` and then the arguments, evaluated left
    /// to right; the result is owned until the statement ends.
    fn call_with(
        &mut self,
        call: &'a Expression,
        symbol: String,
        args: Vec<Operand>,
        arguments: &'a [Expression],
        loc: Loc,
    ) -> Lowered<Value> {
        self.call_callee(call, ir::Callee::Direct(symbol), args, arguments, loc)
    }

    /// The arguments of a call the compiler lowers itself, evaluated left
    /// to right with their types: a value piped into it goes first, or
    /// into its `$`. Then the call's type, which for a pipeline stage is
    /// the pipeline's. `None` when the code diverged.
    pub(super) fn call_values(
        &mut self,
        call: &'a Expression,
        arguments: &'a [Expression],
    ) -> Lowered<Option<PipedArguments>> {
        let key = self.key(call.id);
        if let Some((node, preset, _)) = &self.preset {
            if *node == key {
                return Ok(Some(preset.clone()));
            }
        }
        let (mut piped, result) = match self.piped.take() {
            Some((stage, value, result, ty)) if stage == key => (Some((value, ty)), Some(result)),
            other => {
                self.piped = other;
                (None, None)
            }
        };
        let fills = arguments
            .iter()
            .any(|argument| matches!(argument.kind, ExpressionKind::Placeholder));
        let mut values = Vec::new();
        if !fills {
            values.extend(piped.take());
        }
        for argument in arguments {
            if let ExpressionKind::Placeholder = argument.kind {
                match piped.take() {
                    Some(value) => values.push(value),
                    None => return Err(self.unsupported(argument.span, "a partial application")),
                }
                continue;
            }
            let Some(value) = self.expression(argument)? else {
                return Ok(None);
            };
            values.push((value, self.type_of(argument)?));
        }
        let result = match result {
            Some(result) => result,
            None => self.type_of(call)?,
        };
        Ok(Some((values, result)))
    }

    /// Calls `callee` with `args` and then the arguments, evaluated left
    /// to right; the result is owned until the statement ends.
    fn call_callee(
        &mut self,
        call: &'a Expression,
        callee: ir::Callee,
        mut args: Vec<Operand>,
        arguments: &'a [Expression],
        loc: Loc,
    ) -> Lowered<Value> {
        let key = self.key(call.id);
        let (mut piped, piped_type) = match self.piped.take() {
            Some((stage, value, ty, _)) if stage == key => (Some(value), Some(ty)),
            other => {
                self.piped = other;
                (None, None)
            }
        };
        let fills = arguments
            .iter()
            .any(|argument| matches!(argument.kind, ExpressionKind::Placeholder));
        if fills && piped.is_none() {
            return self.partial(call, callee, args, arguments, loc);
        }
        if !fills {
            args.extend(piped.take());
        }
        for argument in arguments {
            if let ExpressionKind::Placeholder = argument.kind {
                match piped.take() {
                    Some(value) => args.push(value),
                    None => return Err(self.unsupported(argument.span, "a partial application")),
                }
                continue;
            }
            let Some(value) = self.expression(argument)? else {
                return Ok(None);
            };
            args.push(value);
        }
        let mut ty = match piped_type {
            Some(ty) => ty,
            None => self.type_of(call)?,
        };
        // A function value that never returns (such as `panic`) diverges
        // whatever type the call was checked at.
        if let ir::Callee::Indirect(Operand::Copy(place) | Operand::Move(place)) = &callee {
            if let IrType::Fn(signature) = self.place_type(place) {
                if signature.result == IrType::Never {
                    ty = IrType::Never;
                }
            }
        }
        Ok(self.finish_call(callee, args, ty, loc))
    }

    /// Calls `callee` with `args`, its result of type `ty` owned until the
    /// statement ends.
    pub(super) fn finish_call(
        &mut self,
        callee: ir::Callee,
        args: Vec<Operand>,
        ty: IrType,
        loc: Loc,
    ) -> Value {
        let (args, lent) = self.loaded_copy_reads(&callee, args, loc);
        let args = self.columns_arguments(&callee, args, loc);
        let (args, wrapped) = self.nominal_arguments(&callee, args);
        if let Some((records, base)) = wrapped {
            return self.finish_nominal_call(callee, args, &records, base, loc);
        }
        match ty {
            IrType::Never => {
                self.terminate(
                    TerminatorKind::Call {
                        callee,
                        args,
                        destination: None,
                        next: None,
                    },
                    loc,
                );
                None
            }
            ty => {
                let destination = match ty {
                    IrType::Unit => None,
                    ty => Some(self.local(ty, None)),
                };
                let next = self.new_block();
                self.terminate(
                    TerminatorKind::Call {
                        callee,
                        args,
                        destination: destination.map(Place::local),
                        next: Some(next),
                    },
                    loc,
                );
                self.switch_to(next);
                for place in lent {
                    self.statement_kind(StatementKind::Drop(place), loc);
                }
                Some(match destination {
                    Some(local) => self.hold(local),
                    None => Operand::Const(Constant::Unit),
                })
            }
        }
    }

    /// The arguments of an indirect call matched to its signature: a
    /// pointer to the value a parameter takes is read through, and a value
    /// where a parameter views it is lent (03 §09.01 rule 2). The places of
    /// moved values that were lent come second, to drop after the call.
    pub(super) fn loaded_copy_reads(
        &mut self,
        callee: &ir::Callee,
        args: Vec<Operand>,
        loc: Loc,
    ) -> (Vec<Operand>, Vec<Place>) {
        let ir::Callee::Indirect(Operand::Copy(pointer) | Operand::Move(pointer)) = callee else {
            return (args, Vec::new());
        };
        let IrType::Fn(signature) = self.place_type(pointer) else {
            return (args, Vec::new());
        };
        let mut lent = Vec::new();
        let mut loaded = Vec::with_capacity(args.len());
        for (index, arg) in args.into_iter().enumerate() {
            // A scalar constant where a parameter views one is lent from a
            // temporary.
            let arg = match (&arg, signature.params.get(index)) {
                (Operand::Const(constant), Some(IrType::Ptr { target, .. }))
                    if constant_scalar_type(constant).as_ref() == Some(&**target) =>
                {
                    self.temp((**target).clone(), Rvalue::Use(arg), loc)
                }
                _ => arg,
            };
            let (Operand::Copy(place) | Operand::Move(place)) = &arg else {
                loaded.push(arg);
                continue;
            };
            let have = self.place_type(place);
            let arg = match signature.params.get(index) {
                Some(IrType::Ptr { target, .. }) if have == **target => {
                    if matches!(arg, Operand::Move(_)) {
                        lent.push(place.clone());
                    }
                    self.temp(
                        IrType::ptr(false, (**target).clone()),
                        Rvalue::Ref {
                            mutable: false,
                            place: place.clone(),
                        },
                        loc,
                    )
                }
                Some(wanted)
                    if !matches!(wanted, IrType::Ptr { .. })
                        && matches!(&have, IrType::Ptr { target, .. } if **target == *wanted) =>
                {
                    let mut place = place.clone();
                    place.projections.push(Projection::Deref);
                    Operand::Copy(place)
                }
                _ => arg,
            };
            loaded.push(arg);
        }
        (loaded, lent)
    }

    /// `panic(message)`: an abort that reports the message, at the call.
    /// `value |> stage`: a call stage gets the value first, or in its `$`;
    /// any other stage is a function, closure or `dyn Fn` called with it.
    fn pipeline(
        &mut self,
        left: &'a Expression,
        right: &'a Expression,
        expression: &'a Expression,
        loc: Loc,
    ) -> Lowered<Value> {
        let Some(value) = self.expression(left)? else {
            return Ok(None);
        };
        let ty = self.type_of(expression)?;
        let ExpressionKind::Call { callee, arguments } = &right.kind else {
            return self.call_stage(right, value, ty, loc);
        };
        let value_type = self.type_of(left)?;
        if let ([], Some(name)) = (arguments.as_slice(), self.number_conversion(callee)) {
            let Some(result) = self.checked_type(self.key(expression.id)) else {
                return Err(self.error(right.span, "a conversion with no checked type"));
            };
            return self.convert(right.span, name, (value, value_type), &result, loc);
        }
        let key = self.key(right.id);
        self.piped = Some((key, value, ty, value_type));
        let result = self.call(right, callee, arguments, loc)?;
        if matches!(&self.piped, Some((stage, ..)) if *stage == key) {
            self.piped = None;
            return Err(self.unsupported(right.span, "a pipeline into this call"));
        }
        Ok(result)
    }

    /// `value |> f` where `f` isn't a call: a named function, or a value
    /// that can be called.
    fn call_stage(
        &mut self,
        stage: &'a Expression,
        value: Operand,
        ty: IrType,
        loc: Loc,
    ) -> Lowered<Value> {
        // `x |> add` with `add` a closure: its lambda, given its
        // environment.
        let mut closure = self.checked_type(self.key(stage.id));
        while let Some(Type::Reference { target, .. }) = closure {
            closure = Some(*target);
        }
        let mut args = vec![value];
        let callee = match closure {
            Some(closure @ Type::Closure { .. }) => {
                let Some((symbol, env)) = self.closure_env(stage, stage, &closure, loc)? else {
                    return Ok(None);
                };
                args.insert(0, env);
                ir::Callee::Direct(symbol)
            }
            _ => match self.expression(stage)? {
                Some(Operand::Const(Constant::Function(symbol))) => ir::Callee::Direct(symbol),
                Some(Operand::Move(place)) | Some(Operand::Copy(place))
                    if matches!(self.place_type(&place), IrType::Fn(_)) =>
                {
                    ir::Callee::Indirect(Operand::Copy(place))
                }
                Some(_) => return Err(self.unsupported(stage.span, "a pipeline into this value")),
                None => return Ok(None),
            },
        };
        let destination = match ty {
            IrType::Unit | IrType::Never => None,
            ty => Some(self.local(ty, None)),
        };
        let next = self.new_block();
        self.terminate(
            TerminatorKind::Call {
                callee,
                args,
                destination: destination.map(Place::local),
                next: Some(next),
            },
            loc,
        );
        self.switch_to(next);
        Ok(Some(match destination {
            Some(local) => self.hold(local),
            None => Operand::Const(Constant::Unit),
        }))
    }

    fn panic(&mut self, arguments: &'a [Expression], loc: Loc) -> Lowered<Value> {
        let message = match arguments.first() {
            Some(argument) => match self.expression(argument)? {
                Some(message) => message,
                None => return Ok(None),
            },
            None => Operand::Const(Constant::Str(String::new())),
        };
        self.terminate(TerminatorKind::Abort(AbortKind::Panic(message)), loc);
        Ok(None)
    }

    /// `T.from(x)` and the other conversions between number types (06
    /// §15.09).
    /// The conversion `name` when `callee` is `T.name` for a number type
    /// `T`, written or, in a body generic over `T: Integer`, a number type
    /// in this instantiation (01 §05.04.09).
    fn number_conversion(&self, callee: &'a Expression) -> Option<&'a str> {
        let named = match &callee.kind {
            ExpressionKind::Turbofish { value, .. } => &**value,
            _ => callee,
        };
        let ExpressionKind::Field { value: base, name } = &named.kind else {
            return None;
        };
        if !crate::typecheck::conversions::is_number_conversion(name) {
            return None;
        }
        let local_base = matches!(
            self.cx.index.references.get(&self.key(base.id)),
            Some(ReferenceTarget::Local { .. })
        );
        let written = !local_base
            && matches!(&base.kind, ExpressionKind::Name(ty) if crate::typecheck::is_number_type_name(ty));
        let generic = self
            .parameter_type(base)
            .is_some_and(|ty| crate::typecheck::is_numeric(&ty));
        (written || generic).then_some(name.as_str())
    }

    fn conversion(
        &mut self,
        call: &'a Expression,
        name: &str,
        argument: &'a Expression,
        loc: Loc,
    ) -> Lowered<Value> {
        let Some(result) = self.checked_type(self.key(call.id)) else {
            return Err(self.error(call.span, "a conversion with no checked type"));
        };
        let source = self.type_of(argument)?;
        let Some(value) = self.expression(argument)? else {
            return Ok(None);
        };
        self.convert(call.span, name, (value, source), &result, loc)
    }

    /// `value`, of type `source`, converted by the number conversion
    /// `name` to `result` (06 §15.09).
    pub(super) fn convert(
        &mut self,
        span: crate::source::Span,
        name: &str,
        (value, source): (Operand, IrType),
        result: &Type,
        loc: Loc,
    ) -> Lowered<Value> {
        if name == "tryFrom" {
            return self.try_from(span, (value, source), result, loc);
        }
        if crate::typecheck::conversions::rounding(name).is_some() {
            return self.rounding(span, name, (value, source), result, loc);
        }
        let target = self.ir_type(result, span)?;
        let cast = |this: &mut Self, kind, value, ty: &IrType| {
            this.temp(ty.clone(), Rvalue::Cast(kind, value, ty.clone()), loc)
        };
        Ok(Some(match (&source, &target) {
            (IrType::Int(_), IrType::Int(_)) if source == target => value,
            (IrType::Int(_) | IrType::Char, IrType::Int(_)) => {
                cast(self, CastKind::IntToInt, value, &target)
            }
            // The interpreter converts through `f64`, then rounds to `f32`.
            (IrType::Int(_), IrType::Float(FloatKind::F32)) => {
                let wide = cast(
                    self,
                    CastKind::IntToFloat,
                    value,
                    &IrType::Float(FloatKind::F64),
                );
                cast(self, CastKind::FloatToFloat, wide, &target)
            }
            (IrType::Int(_), IrType::Float(_)) => cast(self, CastKind::IntToFloat, value, &target),
            (IrType::Float(_), IrType::Float(_)) if source == target => value,
            (IrType::Float(_), IrType::Float(_)) => {
                cast(self, CastKind::FloatToFloat, value, &target)
            }
            (IrType::Float(_), IrType::Int(_)) => cast(self, CastKind::FloatToInt, value, &target),
            _ => return Err(self.unsupported(span, "a conversion of a value that isn't a number")),
        }))
    }
}

/// The type of a scalar constant: a number, a `bool` or a `char`.
fn constant_scalar_type(constant: &Constant) -> Option<IrType> {
    match constant {
        Constant::Bool(_) => Some(IrType::Bool),
        Constant::Char(_) => Some(IrType::Char),
        Constant::Int(_, kind) => Some(IrType::Int(*kind)),
        Constant::Float(_, kind) => Some(IrType::Float(*kind)),
        _ => None,
    }
}
