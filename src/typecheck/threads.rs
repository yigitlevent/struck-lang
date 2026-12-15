//! `Send` and `Sync` (03 §10.01): a type has a capability when every part
//! of it has it. The parts of a named type are its fields, with its type
//! arguments in place, and its type arguments; a closure's are its
//! captures. `src/project/known.rs` holds the prelude types whose
//! capabilities their fields don't give.

use crate::ast::Capabilities;
use crate::project::known::{Grant, HELD_BY_REFERENCE, THREAD_FACTS};
use crate::resolver::{CaptureKind, ReferenceTarget, SymbolKind};

use super::*;

/// One of the two thread capabilities.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) enum Capability {
    Send,
    Sync,
}

impl Capability {
    /// The capability a built-in bound names, if it names one.
    pub(crate) fn of_bound(bound: &str) -> Option<Self> {
        match bound {
            "Send" => Some(Self::Send),
            "Sync" => Some(Self::Sync),
            _ => None,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Send => "Send",
            Self::Sync => "Sync",
        }
    }
}

/// A `Send` or `Sync` bound on a type that holds a closure, decided once
/// the closure's captures are final (04 §11.01).
#[derive(Clone, Debug)]
pub(super) struct PendingCapabilityCheck {
    pub(super) ty: Type,
    pub(super) capability: Capability,
    /// What needs it, for the message: "the bound `T: Send` of `spawn`".
    pub(super) needed_by: String,
    pub(super) range: SourceRange,
}

/// A type's or closure's thread capabilities, for the semantic model
/// (03 §10.01): for each it lacks, the chain of parts behind it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ThreadSafety {
    pub send: bool,
    pub sync: bool,
    /// "not `Send`: its field `cache` is …", one per missing capability.
    pub reasons: Vec<String>,
}

/// What `capability` is deciding: each type with the capability asked,
/// so a type that reaches itself counts as having it (03 §10.01).
type Deciding = Vec<(Type, Capability)>;

/// What is known of named types' capabilities, so each is decided once.
/// A type that lacks one lacks it for good. A type found to have one
/// while others were still being decided has it only if they do: it is
/// kept apart until the outermost question is answered, then kept for
/// good if the answer is yes and dropped if no.
#[derive(Debug, Default)]
pub(super) struct CapabilityMemo {
    decided: BTreeMap<(Type, Capability), Result<(), Vec<String>>>,
    provisional: BTreeSet<(Type, Capability)>,
}

impl<'a> TypeChecker<'a> {
    /// Whether `ty` has `capability`; when not, the chain of parts from
    /// `ty` to the one that lacks it, outermost first.
    pub(crate) fn capability(&self, ty: &Type, capability: Capability) -> Result<(), Vec<String>> {
        self.capability_in(ty, capability, &mut Vec::new())
    }

    fn capability_in(
        &self,
        ty: &Type,
        capability: Capability,
        deciding: &mut Deciding,
    ) -> Result<(), Vec<String>> {
        let ty = self.resolve_type(ty);
        let name = capability.name();
        match &ty {
            Type::Unit
            | Type::Never
            | Type::Bool
            | Type::Char
            | Type::Str
            | Type::Integer { .. }
            | Type::Isize
            | Type::Usize
            | Type::Float { .. }
            | Type::Function(..)
            | Type::Length(_)
            | Type::Variable(_)
            | Type::Error => Ok(()),
            Type::Parameter {
                name: parameter,
                bounds,
                ..
            } => {
                if bounds.iter().any(|bound| bound == name) {
                    Ok(())
                } else {
                    Err(vec![format!("`{parameter}` has no `{name}` bound")])
                }
            }
            Type::Projection { .. } => Err(vec![format!(
                "`{}` is not known to be `{name}`",
                display_type(&ty)
            )]),
            Type::DynamicFunction { capabilities, .. }
            | Type::DynamicTrait { capabilities, .. } => {
                if states(*capabilities, capability) {
                    Ok(())
                } else {
                    Err(vec![format!(
                        "`{}` does not state `+ {name}`",
                        display_type(&ty)
                    )])
                }
            }
            // `View<T>` is `Send` and `Sync` when `T` is `Sync`; `ViewMut<T>`
            // has what `T` has.
            Type::Reference { mutable, target } => {
                let needed = if *mutable {
                    capability
                } else {
                    Capability::Sync
                };
                self.capability_in(target, needed, deciding)
            }
            Type::Tuple(elements) => {
                for (index, element) in elements.iter().enumerate() {
                    self.capability_in(element, capability, deciding)
                        .map_err(|reasons| {
                            within(
                                format!("its element {index} is `{}`", display_type(element)),
                                reasons,
                            )
                        })?;
                }
                Ok(())
            }
            Type::Closure { lambda, .. } => {
                let captures = self
                    .output
                    .captures
                    .get(lambda)
                    .cloned()
                    .unwrap_or_default();
                for capture in captures {
                    let Some(captured) = self.state.local_types.get(&capture.declaration).cloned()
                    else {
                        continue;
                    };
                    let part = match capture.kind {
                        CaptureKind::Borrow => Type::Reference {
                            mutable: false,
                            target: Box::new(captured),
                        },
                        CaptureKind::BorrowMutable => Type::Reference {
                            mutable: true,
                            target: Box::new(captured),
                        },
                        CaptureKind::Copy | CaptureKind::Move => captured,
                    };
                    self.capability_in(&part, capability, deciding)
                        .map_err(|reasons| {
                            let part = self.resolve_type(&part);
                            within(
                                format!(
                                    "it captures `{}` as `{}`",
                                    capture.name,
                                    display_type(&part)
                                ),
                                reasons,
                            )
                        })?;
                }
                Ok(())
            }
            Type::Named(key, arguments) => {
                self.named_capability(&ty, key, arguments, capability, deciding)
            }
        }
    }

    fn named_capability(
        &self,
        ty: &Type,
        key: &SymbolKey,
        arguments: &[Type],
        capability: Capability,
        deciding: &mut Deciding,
    ) -> Result<(), Vec<String>> {
        let name = capability.name();
        if key.module == [crate::project::PRELUDE_MODULE] {
            if let Some(fact) = THREAD_FACTS.iter().find(|fact| fact.ty == key.name) {
                let grant = match capability {
                    Capability::Send => fact.send,
                    Capability::Sync => fact.sync,
                };
                return match grant {
                    Grant::Yes => Ok(()),
                    Grant::No => Err(vec![format!(
                        "`{}` is not `{name}`: {}",
                        key.name, fact.why
                    )]),
                    Grant::IfArgs { send, sync } => {
                        let needs = [(send, Capability::Send), (sync, Capability::Sync)];
                        for argument in arguments {
                            for (_, need) in needs.iter().filter(|(needed, _)| *needed) {
                                if let Err(mut why) = self.capability_in(argument, *need, deciding)
                                {
                                    why.insert(
                                        0,
                                        format!(
                                            "`{}` is `{name}` only when `{}` is `{}`",
                                            display_type(ty),
                                            display_type(argument),
                                            need.name()
                                        ),
                                    );
                                    return Err(why);
                                }
                            }
                        }
                        Ok(())
                    }
                };
            }
        }
        if let Some(manual) = self.declarations.manual_capabilities.get(key) {
            if manual.contains(&capability) {
                return Ok(());
            }
        }
        let entry = (ty.clone(), capability);
        let settled = settled(ty);
        if settled {
            let memo = self.capability_memo.borrow();
            if let Some(result) = memo.decided.get(&entry) {
                return result.clone();
            }
            if memo.provisional.contains(&entry) {
                return Ok(());
            }
        }
        if deciding.contains(&entry) {
            return Ok(());
        }
        deciding.push(entry.clone());
        let result = self.parts_capability(ty, key, arguments, capability, deciding);
        deciding.pop();
        let mut memo = self.capability_memo.borrow_mut();
        let outermost = deciding.is_empty();
        match &result {
            Ok(()) if outermost => {
                let provisional = std::mem::take(&mut memo.provisional);
                for found in provisional {
                    memo.decided.insert(found, Ok(()));
                }
                if settled {
                    memo.decided.insert(entry, Ok(()));
                }
            }
            Ok(()) => {
                if settled {
                    memo.provisional.insert(entry);
                }
            }
            Err(_) => {
                if outermost {
                    memo.provisional.clear();
                }
                if settled {
                    memo.decided.insert(entry, result.clone());
                }
            }
        }
        result
    }

    /// Every field (or every variant's fields) of `ty`, then its type
    /// arguments, an allocator's held by reference.
    fn parts_capability(
        &self,
        ty: &Type,
        key: &SymbolKey,
        arguments: &[Type],
        capability: Capability,
        deciding: &mut Deciding,
    ) -> Result<(), Vec<String>> {
        let mut parts: Vec<(String, Type)> = Vec::new();
        let union = (key.kind == SymbolKind::Type)
            .then(|| self.declarations.type_definitions.get(key))
            .flatten()
            .and_then(|(_, declaration)| match &declaration.definition {
                TypeDefinition::Union(variants) => Some(variants.clone()),
                _ => None,
            });
        if let Some(variants) = union {
            let map = self.type_substitution(key, arguments);
            for variant in &variants {
                let Some((declared_in, fields)) = self.variant_fields(variant) else {
                    continue;
                };
                for field in &fields {
                    let Some(field_type) = self.converted_field(declared_in, field) else {
                        continue;
                    };
                    let field_type = generics::substitute(&field_type, &map);
                    parts.push((
                        format!(
                            "its variant `{}` has the field `{}` of type `{}`",
                            variant.name,
                            field.name,
                            display_type(&self.resolve_type(&field_type))
                        ),
                        field_type,
                    ));
                }
            }
        } else if let Some(fields) = self.fields_for_type(ty) {
            let declared_in = self.type_generics(key).map(|(index, _)| index);
            let map = self.type_substitution(key, arguments);
            for field in &fields {
                let Some(field_type) =
                    declared_in.and_then(|index| self.converted_field(index, field))
                else {
                    continue;
                };
                let field_type = generics::substitute(&field_type, &map);
                parts.push((
                    format!(
                        "its field `{}` is `{}`",
                        field.name,
                        display_type(&self.resolve_type(&field_type))
                    ),
                    field_type,
                ));
            }
        }
        if let Some((_, parameters)) = self.type_generics(key) {
            for (parameter, argument) in parameters.iter().zip(arguments) {
                let held_by_reference = parameter
                    .bounds
                    .iter()
                    .any(|bound| bound.path.last().map(String::as_str) == Some(HELD_BY_REFERENCE));
                let part = if held_by_reference {
                    Type::Reference {
                        mutable: false,
                        target: Box::new(argument.clone()),
                    }
                } else {
                    argument.clone()
                };
                let text = format!("it holds `{}`", display_type(&self.resolve_type(&part)));
                parts.push((text, part));
            }
        }
        for (text, part) in parts {
            self.capability_in(&part, capability, deciding)
                .map_err(|reasons| within(text, reasons))?;
        }
        Ok(())
    }

    /// A field's type as its declaration converted it; every field is
    /// converted before a body is checked.
    fn converted_field(&self, module_index: usize, field: &FieldDeclaration) -> Option<Type> {
        let key = self.project.modules[module_index].key(field.ty.id);
        self.declarations.declared_types.get(&key).cloned()
    }

    /// Whether `ty` meets the built-in bound `bound` (`Copy`, `Send`,
    /// `Sync`).
    pub(crate) fn satisfies_builtin_bound(&self, ty: &Type, bound: &str) -> bool {
        match Capability::of_bound(bound) {
            Some(capability) => self.capability(ty, capability).is_ok(),
            None => generics::satisfies_bound(ty, bound, &self.declarations.copy_types),
        }
    }

    /// The message of a failed `Send` or `Sync` bound (T0079).
    pub(crate) fn thread_safety_message(
        &self,
        ty: &Type,
        capability: Capability,
        needed_by: &str,
        reasons: &[String],
    ) -> String {
        let mut message = format!(
            "`{}` is not `{}`, which {needed_by} needs",
            display_type(&self.resolve_type(ty)),
            capability.name()
        );
        if !reasons.is_empty() {
            message.push_str(": ");
            message.push_str(&reasons.join("; "));
        }
        message
    }

    /// A value of `source` coerced to a `dyn` type that states
    /// `capabilities` must have them; decided once captures are final.
    pub(crate) fn check_dyn_capabilities(
        &mut self,
        source: &Type,
        capabilities: Capabilities,
        range: &SourceRange,
    ) {
        for capability in [Capability::Send, Capability::Sync] {
            if states(capabilities, capability) {
                self.deferred
                    .pending_capability_checks
                    .push(PendingCapabilityCheck {
                        ty: source.clone(),
                        capability,
                        needed_by: format!("a `dyn` type that states `+ {}`", capability.name()),
                        range: range.clone(),
                    });
            }
        }
    }

    /// `unsafe when Send` (03 §10.01): records the capability for
    /// `T`'s key, in place of what its parts give. T0080 for `impl Send`
    /// without `unsafe`, and for `unsafe` on any other section.
    pub(super) fn check_capability_impl(
        &mut self,
        module_index: usize,
        implementation: &ImplDeclaration,
        trait_ref: &TypeExpression,
        trait_key: &SymbolKey,
    ) {
        let module = &self.project.modules[module_index];
        let capability = (trait_key.module == [crate::project::PRELUDE_MODULE])
            .then(|| Capability::of_bound(&trait_key.name))
            .flatten();
        match (capability, implementation.is_unsafe) {
            (Some(capability), false) => {
                let name = capability.name();
                self.error(
                    "T0080",
                    format!(
                        "`{name}` is inferred from a type's fields, so an impl of it can't be checked; write `unsafe when {name}` in `{}`'s block if every use across threads is sound",
                        implementation.target.written()
                    ),
                    module.source.range(trait_ref.span),
                );
            }
            (None, true) => {
                self.error(
                    "T0080",
                    format!(
                        "`unsafe when` is only for `Send` and `Sync`; `{}` is checked, so write `when {}` without `unsafe`",
                        trait_ref.written(),
                        trait_ref.written()
                    ),
                    module.source.range(implementation.span),
                );
            }
            (Some(capability), true) => {
                if let Some(ReferenceTarget::Global(target)) =
                    self.references.get(&module.key(implementation.target.id))
                {
                    let target = target.clone();
                    self.declarations
                        .manual_capabilities
                        .entry(target)
                        .or_default()
                        .insert(capability);
                }
            }
            (None, false) => {}
        }
    }

    /// Both capabilities of `ty`, with the reasons it lacks either.
    fn thread_safety(&self, ty: &Type) -> ThreadSafety {
        let mut safety = ThreadSafety::default();
        for capability in [Capability::Send, Capability::Sync] {
            let has = match self.capability(ty, capability) {
                Ok(()) => true,
                Err(reasons) => {
                    safety.reasons.push(format!(
                        "not `{}`: {}",
                        capability.name(),
                        reasons.join("; ")
                    ));
                    false
                }
            };
            match capability {
                Capability::Send => safety.send = has,
                Capability::Sync => safety.sync = has,
            }
        }
        safety
    }

    /// Each declared type's capabilities, its type parameters standing
    /// for themselves with the bounds they declare.
    pub(super) fn thread_safety_of_types(&self) -> BTreeMap<SymbolKey, ThreadSafety> {
        let keys: Vec<SymbolKey> = self
            .declarations
            .type_definitions
            .keys()
            .filter(|key| key.kind == SymbolKind::Type)
            .cloned()
            .collect();
        keys.into_iter()
            .map(|key| {
                let arguments = self
                    .type_generics(&key)
                    .map(|(module_index, parameters)| {
                        let module = &self.project.modules[module_index];
                        parameters
                            .iter()
                            .map(|parameter| {
                                let node = module.key(parameter.id);
                                let mut bounds: Vec<String> = self
                                    .project
                                    .type_parameters
                                    .get(&node)
                                    .map(|info| info.bounds.clone())
                                    .unwrap_or_default();
                                bounds.sort();
                                Type::Parameter {
                                    node,
                                    name: parameter.name.clone(),
                                    bounds,
                                }
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let safety = self.thread_safety(&Type::Named(key.clone(), arguments));
                (key, safety)
            })
            .collect()
    }

    /// Each lambda's capabilities, from its final captures.
    pub(super) fn thread_safety_of_closures(&self) -> BTreeMap<NodeKey, ThreadSafety> {
        self.output
            .captures
            .keys()
            .map(|lambda| {
                let closure = Type::Closure {
                    lambda: *lambda,
                    parameters: Vec::new(),
                    result: Box::new(Type::Unit),
                    generics: Vec::new(),
                };
                (*lambda, self.thread_safety(&closure))
            })
            .collect()
    }

    /// Answers each `Send` or `Sync` bound on a type holding a closure,
    /// once captures are final (04 §11.01).
    pub(crate) fn check_capabilities(&mut self) {
        for check in std::mem::take(&mut self.deferred.pending_capability_checks) {
            let ty = self.resolve_type(&check.ty);
            if let Err(reasons) = self.capability(&ty, check.capability) {
                let message = self.thread_safety_message(
                    &check.ty,
                    check.capability,
                    &check.needed_by,
                    &reasons,
                );
                self.error("T0079", message, check.range);
            }
        }
    }
}

/// Whether a `dyn` type's written set states `capability`.
pub(crate) fn states(capabilities: Capabilities, capability: Capability) -> bool {
    match capability {
        Capability::Send => capabilities.send,
        Capability::Sync => capabilities.sync,
    }
}

/// `reasons` behind the step `step`.
fn within(step: String, mut reasons: Vec<String>) -> Vec<String> {
    reasons.insert(0, step);
    reasons
}

/// Whether `ty` holds a closure type, whose captures are final only after
/// `finish_captures` (04 §11.01).
pub(super) fn holds_closure(ty: &Type) -> bool {
    match ty {
        Type::Closure { .. } => true,
        Type::Named(_, arguments) | Type::Tuple(arguments) => arguments.iter().any(holds_closure),
        Type::Reference { target, .. } => holds_closure(target),
        _ => false,
    }
}

/// The parameters of a function or closure type.
pub(super) fn callable_parameters(ty: &Type) -> &[Type] {
    match ty {
        Type::Function(parameters, _) | Type::Closure { parameters, .. } => parameters,
        _ => &[],
    }
}

/// Whether `ty` stays as it is: no inference variable, which a later
/// step may bind, and no closure, whose captures may still grow.
fn settled(ty: &Type) -> bool {
    match ty {
        Type::Variable(_) | Type::Closure { .. } => false,
        Type::Function(parameters, result)
        | Type::DynamicFunction {
            parameters, result, ..
        } => parameters.iter().all(settled) && settled(result),
        Type::Reference { target, .. } => settled(target),
        Type::DynamicTrait { .. } => ty.dynamic_trait_types().into_iter().all(settled),
        Type::Named(_, arguments) | Type::Tuple(arguments) => arguments.iter().all(settled),
        _ => true,
    }
}
