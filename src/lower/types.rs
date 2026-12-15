//! Checker types to IR types: each record,
//! union and tuple type the program uses becomes an IR type, a generic one
//! once per list of arguments. Its layout must be the one `src/layout`
//! gives the source type; lowering checks that as it adds the type.

use crate::driver::Method;
use std::collections::HashMap;

use super::{is_unlowered_prelude, mangle, LowerError, Lowerer};
use crate::ir::{self, IntKind, IrType, Repr, TypeDefKind};
use crate::resolver::{SymbolKey, SymbolKind};
use crate::typecheck::{ShapeBody, Type};

impl<'a> Lowerer<'a> {
    /// The IR type of a checker type.
    pub(super) fn ir_type(&mut self, ty: &Type) -> Result<IrType, String> {
        Ok(match ty {
            Type::Unit => IrType::Unit,
            Type::Never => IrType::Never,
            Type::Bool => IrType::Bool,
            Type::Char => IrType::Char,
            Type::Float { bits } => IrType::Float(super::float_kind(*bits)),
            Type::Reference { mutable, target } => {
                let target = match &**target {
                    Type::Str => IrType::Str,
                    target => self.ir_type(target)?,
                };
                IrType::ptr(*mutable, target)
            }
            Type::Tuple(elements) => IrType::Tuple(
                elements
                    .iter()
                    .map(|element| self.ir_type(element))
                    .collect::<Result<_, _>>()?,
            ),
            // A box holding a sized value, in `Global` or an arena.
            Type::Named(key, arguments) if crate::typecheck::is_box(key) => {
                let global = in_global(arguments.get(1));
                let value = arguments.first().ok_or("a box without a type")?;
                // A box of a `dyn` value is its address, then its vtable's.
                let value = Box::new(self.ir_type(value)?);
                if global {
                    IrType::Box(value)
                } else {
                    IrType::ArenaBox(value)
                }
            }
            // A sequence as a value: a box of its state behind a `dyn`
            // whose method gives the next element.
            Type::Named(key, arguments) if crate::typecheck::is_prelude_type(key, "Sequence") => {
                let element = arguments.first().ok_or("a sequence without a type")?;
                IrType::Box(Box::new(IrType::Dyn(self.sequence_dyn(element)?)))
            }
            // A raw pointer is an address no checker tracks (02 §06.06).
            Type::Named(key, arguments)
                if crate::typecheck::is_prelude_type(key, "Pointer")
                    || crate::typecheck::is_prelude_type(key, "PointerMut") =>
            {
                let target = self.ir_type(arguments.first().ok_or("a pointer without a type")?)?;
                IrType::ptr(crate::typecheck::is_prelude_type(key, "PointerMut"), target)
            }
            // The standard library's memory and views.
            Type::Named(key, arguments) if crate::typecheck::is_prelude_type(key, "RawBuffer") => {
                let element =
                    Box::new(self.ir_type(arguments.first().ok_or("a buffer without a type")?)?);
                if in_global(arguments.get(1)) {
                    IrType::Buffer(element)
                } else {
                    IrType::ArenaBuffer(element)
                }
            }
            // A shared block: one slot of `(strong, weak, value)` (02 §06.04).
            Type::Named(key, arguments) if crate::typecheck::is_prelude_type(key, "RawShared") => {
                let value = self.ir_type(arguments.first().ok_or("a block without a type")?)?;
                let usize = IrType::Int(crate::ir::IntKind::Usize);
                IrType::Buffer(Box::new(IrType::Tuple(vec![usize.clone(), usize, value])))
            }
            // A thread's block: one slot of the runtime's header (handle,
            // entry, job) and the result (03 §10.01).
            Type::Named(key, arguments) if crate::typecheck::is_prelude_type(key, "RawThread") => {
                let result =
                    self.ir_type(arguments.first().ok_or("a thread block without a type")?)?;
                let word = IrType::Int(crate::ir::IntKind::Usize);
                let header = IrType::Tuple(vec![word.clone(), word.clone(), word]);
                IrType::Buffer(Box::new(IrType::Tuple(vec![header, result])))
            }
            Type::Named(key, arguments) if crate::typecheck::is_prelude_type(key, "Array") => {
                let (Some(element), Some(Type::Length(length))) =
                    (arguments.first(), arguments.get(1))
                else {
                    return Err("an array without its element type and length".to_owned());
                };
                IrType::Array(Box::new(self.ir_type(element)?), *length)
            }
            Type::Named(key, arguments) if crate::typecheck::is_prelude_type(key, "Slice") => {
                let element = arguments.first().ok_or("a slice without a type")?;
                IrType::Slice(Box::new(self.ir_type(element)?))
            }
            Type::Named(key, arguments) => match self.row_view_type(key, arguments) {
                Some(view) => view?,
                None => IrType::Named(self.named(key, arguments)?),
            },
            // A closure is its environment, made where its lambda is.
            Type::DynamicTrait { .. } | Type::DynamicFunction { .. } => {
                IrType::Dyn(self.dyn_index(ty)?)
            }
            Type::Closure { .. } => match self.closures.get(ty) {
                Some(info) => info.env.clone(),
                None => return Err(
                    "a closure's type before its lambda is made (not in the native backend yet)"
                        .to_owned(),
                ),
            },
            // A function value is a pointer to the function.
            Type::Function(parameters, result) => IrType::Fn(Box::new(ir::Signature {
                params: parameters
                    .iter()
                    .map(|parameter| self.ir_type(parameter))
                    .collect::<Result<_, _>>()?,
                result: self.ir_type(result)?,
            })),
            // The checker replaces every projection whose base is known
            // (01 §05.06); one left here has no impl to take its type from.
            Type::Projection { .. } => {
                return Err(format!(
                    "the associated type `{}` of a type with no impl that binds it",
                    crate::typecheck::display_type(ty)
                ))
            }
            ty => match super::int_kind(ty) {
                Some(kind) => IrType::Int(kind),
                None => {
                    return Err(format!(
                        "values of type `{}` (not in the native backend yet)",
                        crate::typecheck::display_type(ty)
                    ))
                }
            },
        })
    }

    /// The union a variant key (`Shape.Circle`) belongs to; any other key
    /// as it is.
    pub(super) fn union_of(key: &SymbolKey) -> SymbolKey {
        match (key.kind, key.split_member()) {
            (SymbolKind::Variant, Some((union, _))) => SymbolKey {
                module: key.module.clone(),
                name: union.to_owned(),
                kind: SymbolKind::Type,
            },
            _ => key.clone(),
        }
    }

    /// The IR type index of a named type with its arguments, added the
    /// first time.
    pub(super) fn named(&mut self, key: &SymbolKey, arguments: &[Type]) -> Result<u32, String> {
        self.types_in_progress += 1;
        let named = self.named_type(key, arguments);
        self.types_in_progress -= 1;
        let index = named?;
        if self.types_in_progress == 0 {
            for (pending, name, facts) in std::mem::take(&mut self.pending_layouts) {
                let ours = crate::ir::layout::layout(&self.module, &IrType::Named(pending))?;
                if ours.size != facts.size || ours.align != facts.alignment {
                    return Err(format!(
                        "`{name}`: a layout the backend doesn't make yet ({} bytes aligned to {}, not {} aligned to {}; not in the native backend yet)",
                        facts.size, facts.alignment, ours.size, ours.align
                    ));
                }
            }
        }
        Ok(index)
    }

    /// [`Self::named`] without the layout checks it leaves to the
    /// outermost type.
    fn named_type(&mut self, key: &SymbolKey, arguments: &[Type]) -> Result<u32, String> {
        let key = Self::union_of(key);
        let arguments = &super::tables::variants_as_unions(&key, arguments);
        if let Some(handles) = self.raw_handles_type(&key, arguments) {
            return handles;
        }
        let source = Type::Named(key.clone(), arguments.to_vec());
        if let Some(index) = self.type_ids.get(&source) {
            return Ok(*index);
        }
        if let Some(index) = self.union_table_type(&key, arguments)? {
            return Ok(index);
        }
        let checked = self.checked;
        let types = &checked.analysis.types;
        let Some(shape) = types.declared_shapes.get(&key) else {
            return Err(format!(
                "values of type `{}` (not in the native backend yet)",
                crate::typecheck::display_type(&source)
            ));
        };
        let map: HashMap<_, _> = shape
            .parameters
            .iter()
            .copied()
            .zip(arguments.iter().cloned())
            .collect();
        let mut name = key.module.join(".");
        name.push('.');
        name.push_str(&key.name);
        if !arguments.is_empty() {
            let names: Vec<String> = arguments.iter().map(|ty| self.type_label(ty)).collect();
            name = format!("{name}<{}>", names.join(", "));
        }
        let index = self.module.types.len() as u32;
        self.type_ids.insert(source.clone(), index);
        self.module.types.push(ir::TypeDef {
            name: name.clone(),
            repr: Repr::Default,
            align: None,
            flatten: Vec::new(),
            kind: TypeDefKind::Record(Vec::new()),
            drop: None,
            collection: None,
        });
        let field = |this: &mut Self, field: &crate::typecheck::ShapeField| {
            this.ir_type(&checked.analysis.types.instantiate(&field.ty, &map))
                .map(|ty| ir::Field {
                    name: field.name.clone(),
                    ty,
                })
        };
        // In a table, a `@flatten` field is one column per subfield.
        let flatten: Vec<u32> = match &shape.body {
            ShapeBody::Record(fields) => fields
                .iter()
                .enumerate()
                .filter(|(_, field)| field.flatten)
                .map(|(index, _)| index as u32)
                .collect(),
            ShapeBody::Union(_) => Vec::new(),
        };
        let mut kind = match &shape.body {
            ShapeBody::Record(fields) => TypeDefKind::Record(
                fields
                    .iter()
                    .map(|f| field(self, f))
                    .collect::<Result<_, _>>()?,
            ),
            ShapeBody::Union(variants) => {
                let mut lowered = Vec::new();
                for (variant, fields) in variants {
                    lowered.push(ir::Variant {
                        name: variant.clone(),
                        code: None,
                        fields: fields
                            .iter()
                            .flatten()
                            .map(|f| field(self, f))
                            .collect::<Result<_, _>>()?,
                    });
                }
                TypeDefKind::Union(lowered)
            }
        };
        // An arena and a collection in one have no specified layout (02
        // §06.03): the backend's is theirs.
        // A closure argument is laid out as its environment, which the
        // backend makes where the lambda is (04 §11.02.11).
        let facts = match crate::layout::type_layout(&source, &self.layout_table) {
            Ok(facts) => Some(facts),
            Err(_) if super::is_prelude(&key) || arguments.iter().any(holds_closure) => None,
            Err(error) => return Err(format!("`{name}` has no layout: {error}")),
        };
        let mut repr = match facts.as_ref().map(|facts| &facts.representation) {
            Some(crate::layout::Representation::C) => Repr::C,
            _ => Repr::Default,
        };
        if let (Some(codes), TypeDefKind::Union(variants)) =
            (types.union_codes.get(&key), &mut kind)
        {
            repr = Repr::Int(super::int_kind(&codes.repr).unwrap_or(IntKind::I32));
            for variant in variants {
                variant.code = codes
                    .codes
                    .iter()
                    .find(|(named, _)| *named == variant.name)
                    .map(|(_, code)| *code);
            }
        }
        let drop = match self.index.methods.get(&(key.clone(), "drop".to_owned())) {
            Some(_) => Some(
                self.method_symbol(&key, "drop", arguments)
                    .map_err(|error| error.message)?,
            ),
            None => None,
        };
        // `Vec` and `String` are written in Struck over a buffer; their
        // drop and display are the IR's.
        let collection = if crate::typecheck::is_prelude_type(&key, "Vec") {
            Some(ir::Collection::List)
        } else if crate::typecheck::is_prelude_type(&key, "String") {
            Some(ir::Collection::Text)
        } else if crate::typecheck::is_prelude_type(&key, "Arena") {
            Some(ir::Collection::Arena)
        } else if crate::typecheck::is_prelude_type(&key, "RawCell") {
            Some(ir::Collection::Cell)
        } else {
            self.table_collection(&key, arguments)?
        };
        let copy = crate::typecheck::is_copy_type(&source, &types.copy_types);
        if copy {
            self.copy_types.insert(index);
        }
        self.module.types[index as usize] = ir::TypeDef {
            name: name.clone(),
            repr,
            align: None,
            flatten,
            kind,
            drop,
            collection,
        };
        let ours = crate::ir::layout::layout(&self.module, &IrType::Named(index))?;
        let Some(facts) = facts else {
            return Ok(index);
        };
        // `@align(N)` (04 §11.03 "Layout rules"): the facts carry it as the
        // record's alignment, above its fields'.
        let record = matches!(
            self.module.types[index as usize].kind,
            TypeDefKind::Record(_)
        );
        if record && facts.alignment > ours.align {
            self.module.types[index as usize].align = Some(facts.alignment);
        }
        self.pending_layouts.push((index, name, facts));
        Ok(index)
    }

    /// Whether reading a value of `ty` copies it rather than moving it: a
    /// scalar, a reference, or a type with `impl Copy`.
    pub(super) fn is_copy(&self, ty: &IrType) -> bool {
        match ty {
            IrType::Named(index) => self.copy_types.contains(index),
            IrType::Tuple(elements) => elements.iter().all(|element| self.is_copy(element)),
            IrType::Box(_) | IrType::ArenaBox(_) => false,
            IrType::Array(element, _) => self.is_copy(element),
            _ => true,
        }
    }

    /// The symbol of a method body with its type arguments, queued for
    /// lowering the first time. `arguments` are its impl's, then its own,
    /// in order.
    pub(super) fn method_symbol(
        &mut self,
        ty: &SymbolKey,
        name: &str,
        arguments: &[Type],
    ) -> Result<String, LowerError> {
        self.impl_method_symbol(ty, name, arguments, None)
    }

    /// [`Self::method_symbol`] of the impl whose trait arguments are
    /// `wanted`, where `ty` has several impls of one generic trait with
    /// the method.
    pub(super) fn impl_method_symbol(
        &mut self,
        ty: &SymbolKey,
        name: &str,
        arguments: &[Type],
        wanted: Option<&[Type]>,
    ) -> Result<String, LowerError> {
        let unsupported = |message: String| LowerError {
            range: None,
            message,
        };
        let Some(Method {
            module,
            body: function,
            impl_parameters,
            target,
            ..
        }) = self.overload(ty, name, arguments, wanted).or_else(|| {
            self.index
                .methods
                .get(&(ty.clone(), name.to_owned()))
                .copied()
        })
        else {
            return Err(unsupported(format!("no method `{}.{name}`", ty.name)));
        };
        if is_unlowered_prelude(ty)
            || super::is_prelude(ty) && crate::project::is_placeholder_body(function)
        {
            return Err(unsupported(format!(
                "the standard function `{}.{name}` (not in the native backend yet)",
                ty.name
            )));
        }
        // The impl's parameters are its own module's, which an inherited
        // body is not in.
        let declaring = &self.checked.resolved.modules[target.module.0 as usize];
        let (impl_arguments, own) = self.impl_arguments(
            target,
            impl_parameters.len(),
            function.type_parameters.len(),
            arguments,
        );
        let mut outer: HashMap<_, _> = impl_parameters
            .iter()
            .map(|parameter| declaring.key(parameter.id))
            .zip(impl_arguments)
            .collect();
        // An inherited body sees `Self`, the trait's arguments and the
        // impl's associated types as the impl gives them.
        if let Some(inherited) = self
            .checked
            .analysis
            .types
            .inherited
            .get(&(target, name.to_owned()))
        {
            let base: Vec<_> = inherited
                .iter()
                .map(|(node, ty)| (*node, self.checked.analysis.types.instantiate(ty, &outer)))
                .collect();
            outer.extend(base);
        }
        let own = own.as_slice();
        let generic = format!("{}.{}.{name}", ty.module.join("."), ty.name);
        let mut base = mangle(&ty.module, &format!("{}.{name}", ty.name));
        // Several impls of one generic trait give the type the method: the
        // symbol names the trait's arguments, `Meters.grow[bool]`.
        let types = &self.checked.analysis.types;
        if self
            .index
            .overloads
            .contains_key(&(ty.clone(), name.to_owned()))
        {
            if let Some(trait_arguments) = types.impl_trait_arguments.get(&target) {
                let labels: Vec<String> = trait_arguments
                    .iter()
                    .map(|argument| {
                        self.type_label(&self.checked.analysis.types.instantiate(argument, &outer))
                    })
                    .collect();
                base = format!("{base}[{}]", labels.join(", "));
            }
        }
        let symbol = self.instance_symbol(&base, arguments);
        if !self.queued.contains(&symbol) {
            let entry = (ty.clone(), name.to_owned());
            let receiver = self
                .index
                .signatures
                .get(&entry)
                .and_then(|signature| signature.declared_receiver())
                .or_else(|| function.declared_receiver());
            if let Some(receiver) = receiver {
                self.receivers.insert(symbol.clone(), receiver);
            }
        }
        // The impl's arguments name the instance with the method's own.
        self.queue_function(base, generic, module, function, outer, own, arguments)
    }

    /// Of the impls of `ty` that have a method `name`, where more than one
    /// does, the one whose target pattern the receiver type (`ty` with
    /// the leading `arguments`) matches and whose trait arguments are
    /// `wanted`.
    fn overload(
        &self,
        ty: &SymbolKey,
        name: &str,
        arguments: &[Type],
        wanted: Option<&[Type]>,
    ) -> Option<Method<'a>> {
        let candidates = self.index.overloads.get(&(ty.clone(), name.to_owned()))?;
        let types = &self.checked.analysis.types;
        candidates.iter().copied().find(|Method { target, .. }| {
            let receiver = match types.impl_patterns.get(target) {
                Some((Type::Named(_, pattern_arguments), _)) => {
                    let count = pattern_arguments.len().min(arguments.len());
                    Some(Type::Named(ty.clone(), arguments[..count].to_vec()))
                }
                _ => None,
            };
            crate::typecheck::generic_impls::impl_fits(types, *target, receiver.as_ref(), wanted)
        })
    }

    /// The impl's type arguments and the method's own, from `arguments`:
    /// the receiver type's arguments (or, for a blanket impl, the receiver
    /// type), then the method's own. A generic impl's target is a pattern
    /// (`Tagged<T, i32>`, `T`) the receiver binds; any other impl's
    /// parameters are its type's, in order.
    fn impl_arguments(
        &self,
        target: crate::resolver::NodeKey,
        impl_count: usize,
        own_count: usize,
        arguments: &[Type],
    ) -> (Vec<Type>, Vec<Type>) {
        // The receiver type's arguments come first, the method's own last:
        // `impl Text for String` has none of its own, but `String` is
        // `String<Global>`, so a call gives one argument before the method's.
        let by_count = || {
            let own = arguments.len().saturating_sub(own_count);
            let split = impl_count.min(own);
            (arguments[..split].to_vec(), arguments[own..].to_vec())
        };
        let Some((pattern, parameters)) = self.checked.analysis.types.impl_patterns.get(&target)
        else {
            return by_count();
        };
        let split = match pattern {
            Type::Named(_, pattern_arguments) => pattern_arguments.len(),
            _ => 1,
        }
        .min(arguments.len());
        let receiver = match pattern {
            Type::Named(key, _) => Type::Named(key.clone(), arguments[..split].to_vec()),
            _ => arguments.first().cloned().unwrap_or(Type::Error),
        };
        let mut bindings = HashMap::new();
        crate::typecheck::generic_impls::match_pattern(
            pattern,
            &receiver,
            parameters,
            &mut bindings,
        );
        // A call that gives the impl's own arguments (`Vec.new::<i32>()`,
        // its allocator left to its default) doesn't match the pattern.
        let impl_arguments: Option<Vec<Type>> = parameters
            .iter()
            .map(|parameter| bindings.get(parameter).cloned())
            .collect();
        match impl_arguments {
            Some(impl_arguments) => (impl_arguments, arguments[split..].to_vec()),
            None => by_count(),
        }
    }

    /// A field's index and type in a record, or in a union's variant.
    pub(super) fn field(
        &self,
        ty: &IrType,
        variant: Option<u32>,
        name: &str,
    ) -> Option<(u32, IrType)> {
        let fields = match (ty, variant) {
            (IrType::Named(index), variant) => {
                match (&self.module.types[*index as usize].kind, variant) {
                    (TypeDefKind::Record(fields), None) => fields,
                    (TypeDefKind::Union(variants), Some(variant)) => {
                        &variants[variant as usize].fields
                    }
                    _ => return None,
                }
            }
            (IrType::Tuple(elements), None) => {
                let index: usize = name.parse().ok()?;
                return Some((index as u32, elements.get(index)?.clone()));
            }
            _ => return None,
        };
        fields
            .iter()
            .position(|field| field.name == name)
            .map(|index| (index as u32, fields[index].ty.clone()))
    }

    /// The type of field `index` of a record or tuple, or of a union's
    /// variant.
    pub(super) fn field_at(&self, ty: &IrType, variant: Option<u32>, index: u32) -> Option<IrType> {
        let index = index as usize;
        match (ty, variant) {
            (IrType::Named(named), variant) => {
                match (&self.module.types[*named as usize].kind, variant) {
                    (TypeDefKind::Record(fields), None) => fields.get(index).map(|f| f.ty.clone()),
                    (TypeDefKind::Union(variants), Some(variant)) => variants
                        .get(variant as usize)?
                        .fields
                        .get(index)
                        .map(|f| f.ty.clone()),
                    _ => None,
                }
            }
            (IrType::Tuple(elements), None) => elements.get(index).cloned(),
            _ => None,
        }
    }

    /// A union variant's index by name.
    pub(super) fn variant(&self, ty: &IrType, name: &str) -> Option<u32> {
        let IrType::Named(index) = ty else {
            return None;
        };
        match &self.module.types[*index as usize].kind {
            TypeDefKind::Union(variants) => variants
                .iter()
                .position(|variant| variant.name == name)
                .map(|index| index as u32),
            TypeDefKind::Record(_) => None,
        }
    }

    /// The names of a record's fields, or of a variant's, in declaration
    /// order.
    pub(super) fn field_names(&self, ty: &IrType, variant: Option<u32>) -> Vec<String> {
        match (ty, variant) {
            (IrType::Named(index), variant) => {
                match (&self.module.types[*index as usize].kind, variant) {
                    (TypeDefKind::Record(fields), None) => {
                        fields.iter().map(|f| f.name.clone()).collect()
                    }
                    (TypeDefKind::Union(variants), Some(variant)) => variants[variant as usize]
                        .fields
                        .iter()
                        .map(|f| f.name.clone())
                        .collect(),
                    _ => Vec::new(),
                }
            }
            (IrType::Tuple(elements), None) => (0..elements.len()).map(|i| i.to_string()).collect(),
            _ => Vec::new(),
        }
    }
}

/// Whether `allocator`, a type's allocator argument, is `Global`, the
/// default when there is none.
fn in_global(allocator: Option<&Type>) -> bool {
    match allocator {
        None => true,
        Some(Type::Named(allocator, _)) => crate::typecheck::is_prelude_type(allocator, "Global"),
        Some(_) => false,
    }
}

/// Whether `ty` is or holds a closure.
fn holds_closure(ty: &Type) -> bool {
    match ty {
        Type::Closure { .. } => true,
        Type::Named(_, arguments) | Type::Tuple(arguments) => arguments.iter().any(holds_closure),
        _ => false,
    }
}
