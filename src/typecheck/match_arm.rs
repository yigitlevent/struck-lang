//! `match` checking: each arm's pattern is typed against the scrutinee and
//! reduced to a [`Space`], the part of the scrutinee's values it covers.
//! Exhaustiveness and overlap are then decided over those spaces, nested
//! patterns included, by the usual usefulness check: an arm overlaps when
//! the arms before it already cover everything it covers, and the match is
//! exhaustive when no value escapes every arm.

use crate::diagnostic::{Diagnostic, Repair, RepairCertainty, TextEdit};
use crate::resolver::{ResolvedModule, SymbolKind};
use std::collections::BTreeSet;

use super::*;

/// The union a scrutinee or field has: its key and variants.
pub(super) struct Union {
    pub(super) key: SymbolKey,
    /// The union's type arguments, for its variants' field types.
    pub(super) arguments: Vec<Type>,
    pub(super) variants: Vec<VariantDeclaration>,
}

/// One case of a type with a finite set of cases.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Case {
    /// The variant at this index of the union.
    Variant(usize),
    /// A literal of a non-union type, such as `true` or `42`.
    Literal(String),
    /// A tuple: its one case, whose fields are its elements.
    Tuple,
}

/// The values a pattern covers.
#[derive(Clone, Debug)]
enum Space {
    /// Every value: a binding, `_`, or a payload binding's fields.
    Any,
    /// The values of one case whose fields are in these spaces, in the
    /// order the case declares its fields.
    Case(Case, Vec<Space>),
}

impl<'a> TypeChecker<'a> {
    pub(crate) fn infer_match(
        &mut self,
        module_index: usize,
        scrutinee: &Expression,
        arms: &[MatchArm],
        expected: Option<Type>,
    ) -> Type {
        let module = &self.project.modules[module_index];
        // With no expected type, the arms whose value is a number literal
        // share one unknown, so they take their width from another arm, in
        // either order.
        let literal_arms = expected.is_none().then(|| self.fresh_variable());
        let scrutinee_type = self.infer_expression(module_index, scrutinee, None);
        // A value typed as one variant matches as its union, so its arms
        // name the union's variants.
        // A reference to a union is matched through it (02 §06.01.06):
        // `Some { value: mut row }` then changes the referent's payload.
        let mut through = None;
        let scrutinee_type = match self.resolve_type(&scrutinee_type) {
            Type::Reference { mutable, target } if self.matches_through(&target) => {
                through = Some(mutable);
                self.output
                    .elaborations
                    .insert(module.key(scrutinee.id), Elaboration::Read);
                self.variant_union(&target)
            }
            Type::Reference { mutable, target } => Type::Reference {
                mutable,
                target: Box::new(self.variant_union(&target)),
            },
            other => self.variant_union(&other),
        };
        // A method's `this` that reads or writes its receiver holds it as a
        // view, though its type is the receiver's own: matching it binds
        // views too (02 §06.01.06).
        if through.is_none() {
            through = self.receiver_view(module_index, scrutinee);
        }
        let union = self.union_of(&scrutinee_type);

        // A `mut` binding writes into the matched value, so a place it
        // names must be writable (06 §15.03).
        let writable = match through {
            Some(mutable) => mutable,
            None => {
                !self.is_local_place(module, scrutinee) || self.is_mutable_place(module, scrutinee)
            }
        };
        if arms.iter().any(|arm| has_ref_mut(&arm.pattern)) && !writable {
            self.error(
                "T0024",
                "a `mut` pattern binding writes into the matched value, which is not writable: match a `mut` place or a `ViewMut<T>`",
                module.source.range(scrutinee.span),
            );
        }

        let mut arm_types = Vec::new();
        let mut rows: Vec<Vec<Space>> = Vec::new();
        let mut named = BTreeSet::new();
        for arm in arms {
            let outer = std::mem::replace(&mut self.state.matched_through, through.is_some());
            let alternatives = self.check_alternatives(
                module_index,
                &arm.pattern,
                &scrutinee_type,
                union.as_ref(),
                &named,
            );
            self.state.matched_through = outer;
            // Each pattern of an arm counts as an arm of its own (06 §15.05
            // "Or-patterns"); a guarded arm counts for nothing, but is still
            // an overlap when earlier arms cover it ("Guards").
            let types = [scrutinee_type.clone()];
            let mut arm_rows = Vec::new();
            for (span, space) in alternatives {
                // An alternative with an error in its pattern counts for
                // nothing, so its error isn't repeated as an overlap.
                let Some(space) = space else {
                    continue;
                };
                let earlier: Vec<Vec<Space>> = rows.iter().chain(&arm_rows).cloned().collect();
                // A let-else whose pattern always matches leaves through
                // no path; it is no overlap (06 §15.10 "Let-else").
                if !arm.from_let_else
                    && !self.useful(&earlier, std::slice::from_ref(&space), &types)
                {
                    let range = match &arm.pattern.kind {
                        PatternKind::Or(_) => span,
                        _ => arm.span,
                    };
                    self.error(
                        "T0026",
                        "match arm overlaps with previous arms",
                        module.source.range(range),
                    );
                }
                if let Space::Case(Case::Variant(index), _) = &space {
                    named.insert(*index);
                }
                arm_rows.push(vec![space]);
            }
            if let Some(guard) = &arm.guard {
                self.infer_expression(module_index, guard, Some(Type::Bool));
            } else {
                rows.extend(arm_rows);
            }
            let hint = match (&literal_arms, &arm.block.tail) {
                (Some(shared), Some(tail)) if super::infer::is_number_literal(tail) => {
                    Some(shared.clone())
                }
                _ => expected
                    .clone()
                    .or_else(|| self.earlier_branch_type(&arm_types)),
            };
            let tail = arm.block.tail.as_ref().filter(|_| hint.is_none());
            let outer = std::mem::replace(
                &mut self.state.unguided_branch,
                tail.map(|tail| module.key(tail.id)),
            );
            arm_types.push(self.check_block_expecting(module_index, &arm.block, hint));
            self.state.unguided_branch = outer;
            if arm.from_let_else && matches!(arm.pattern.kind, PatternKind::Ignore) {
                self.check_let_else_leaves(module_index, &arm.block);
            }
        }

        let missing = self.missing(&rows, std::slice::from_ref(&scrutinee_type), true);
        // Other scrutinee types are reported where a pattern doesn't fit.
        let checked = union.is_some()
            || matches!(
                scrutinee_type,
                Type::Tuple(_)
                    | Type::Bool
                    | Type::Integer { .. }
                    | Type::Isize
                    | Type::Usize
                    | Type::Float { .. }
                    | Type::Char
                    | Type::Str
            );
        if checked && !missing.is_empty() {
            let missing: Vec<String> = missing.into_iter().flatten().collect();
            let message = if missing.iter().any(|case| case == "_") {
                format!(
                    "match on `{}` is not exhaustive: its values can't all be listed, so convert to a union or use `if`",
                    display_type(&scrutinee_type)
                )
            } else {
                format!(
                    "match expression is not exhaustive: missing {}",
                    quoted_list(&missing)
                )
            };
            self.error("T0025", message, module.source.range(scrutinee.span));
        }

        if arm_types.is_empty() {
            return Type::Unit;
        }
        let values: Vec<Option<&Expression>> =
            arms.iter().map(|arm| arm.block.tail.as_deref()).collect();
        let arm_types = self.read_view_branches(module_index, arm_types, &values);
        self.join_branches(
            arm_types,
            module.source.range(scrutinee.span),
            "match expression arms",
        )
    }

    /// The `else` block of `let <pattern> = <value> else <block>;` leaves:
    /// every path through it returns or reaches a call of type `never`
    /// (06 §15.10 "Let-else"), so the pattern's bindings hold after it.
    fn check_let_else_leaves(&mut self, module_index: usize, block: &Block) {
        let module = &self.project.modules[module_index];
        if !self.block_leaves(module_index, block) {
            self.error(
                "T0096",
                "the `else` block of a `let` with a pattern must leave: end it with `return`, a `panic` or another call of type `never`",
                module.source.range(block.span),
            );
        }
    }

    /// Whether a pattern matches a value of type `target` through a
    /// reference to it, its bindings views of the parts: a union or a
    /// tuple (02 §06.01.06).
    fn matches_through(&mut self, target: &Type) -> bool {
        self.union_of(&self.variant_union(target)).is_some()
            || matches!(self.resolve_type(target), Type::Tuple(_))
    }

    /// `value is pattern` (01 §05.03 "`is` expressions"): whether the value
    /// matches. Its bindings are read views of the value's parts.
    pub(crate) fn infer_is(
        &mut self,
        module_index: usize,
        expression: &Expression,
        value: &Expression,
        pattern: &Pattern,
    ) -> Type {
        let module = &self.project.modules[module_index];
        let value_type = self.infer_expression(module_index, value, None);
        let value_type = match self.resolve_type(&value_type) {
            Type::Reference { target, .. } if self.matches_through(&target) => {
                self.output
                    .elaborations
                    .insert(module.key(value.id), Elaboration::Read);
                self.variant_union(&target)
            }
            other => self.variant_union(&other),
        };
        let union = self.union_of(&value_type);
        if has_ref_mut(pattern) {
            self.error(
                "T0024",
                "an `is` test reads: its bindings can't be `mut`; use `match` to change the payload",
                module.source.range(expression.span),
            );
        }
        let outer = std::mem::replace(&mut self.state.matched_through, true);
        self.check_alternatives(
            module_index,
            pattern,
            &value_type,
            union.as_ref(),
            &BTreeSet::new(),
        );
        self.state.matched_through = outer;
        Type::Bool
    }

    /// Checks an arm's or an `is` test's patterns against `ty`: each
    /// pattern's range and the values it covers. The patterns of an
    /// or-pattern must bind the same names, with the same types and
    /// `mut` (T0087).
    fn check_alternatives(
        &mut self,
        module_index: usize,
        pattern: &Pattern,
        ty: &Type,
        union: Option<&Union>,
        named: &BTreeSet<usize>,
    ) -> Vec<(Span, Option<Space>)> {
        let PatternKind::Or(alternatives) = &pattern.kind else {
            let space = self.checked_space(module_index, pattern, ty, union, named);
            return vec![(pattern.span, space)];
        };
        let module = &self.project.modules[module_index];
        let mut checked = Vec::new();
        let mut first: Option<Vec<OrBinding>> = None;
        for alternative in alternatives {
            let space = self.checked_space(module_index, alternative, ty, union, named);
            let mut bindings = Vec::new();
            or_bindings(alternative, &mut bindings);
            let typed: Vec<OrBinding> = bindings
                .into_iter()
                .map(|(name, node, mutable)| {
                    let ty = self
                        .state
                        .local_types
                        .get(&module.key(node))
                        .map(|ty| self.resolve_type(ty));
                    OrBinding { name, mutable, ty }
                })
                .collect();
            match &first {
                None => first = Some(typed),
                Some(first) => {
                    if let Some(message) = differing_binding(first, &typed) {
                        self.error("T0087", message, module.source.range(alternative.span));
                    }
                }
            }
            checked.push((alternative.span, space));
        }
        checked
    }

    /// The values `pattern` covers, or `None` when it reported an error.
    fn checked_space(
        &mut self,
        module_index: usize,
        pattern: &Pattern,
        ty: &Type,
        union: Option<&Union>,
        named: &BTreeSet<usize>,
    ) -> Option<Space> {
        let reported = self.output.diagnostics.len();
        let space = self.check_pattern(module_index, pattern, ty, union, named);
        (self.output.diagnostics.len() == reported)
            .then_some(space)
            .flatten()
    }

    /// The union named by `ty`, if it is one.
    pub(super) fn union_of(&self, ty: &Type) -> Option<Union> {
        let Type::Named(key, arguments) = ty else {
            return None;
        };
        let (_, declaration) = self.declarations.type_definitions.get(key)?;
        match &declaration.definition {
            TypeDefinition::Union(variants) => Some(Union {
                key: key.clone(),
                arguments: arguments.clone(),
                variants: variants.clone(),
            }),
            _ => None,
        }
    }

    /// Checks `pattern` against a value of type `ty`, binds the names it
    /// declares, and returns the values it covers; `None` when it is
    /// malformed. `named` is the variants earlier arms named, for the repair
    /// of an unknown variant.
    /// Binds the part `node` of type `ty`: a view of it when it is matched
    /// through a reference and isn't `Copy` (02 §06.01.06 "`for` bindings
    /// and patterns"), else the part itself.
    fn bind_part(&mut self, module_index: usize, node: NodeId, ty: &Type) {
        let module = &self.project.modules[module_index];
        let resolved = self.resolve_type(ty);
        let views = self.state.matched_through
            && !matches!(
                resolved,
                Type::Error | Type::Never | Type::Variable(_) | Type::Reference { .. }
            )
            && !super::closures::is_copy_type(&resolved, &self.declarations.copy_types);
        if views {
            self.output
                .elaborations
                .insert(module.key(node), Elaboration::ViewBinding);
            let view = Type::Reference {
                mutable: false,
                target: Box::new(ty.clone()),
            };
            self.bind(module, node, view);
        } else {
            self.bind(module, node, ty.clone());
        }
    }

    fn check_pattern(
        &mut self,
        module_index: usize,
        pattern: &Pattern,
        ty: &Type,
        union: Option<&Union>,
        named: &BTreeSet<usize>,
    ) -> Option<Space> {
        let module = &self.project.modules[module_index];
        match &pattern.kind {
            PatternKind::Move(inner) | PatternKind::Copy(inner) => {
                self.check_pattern(module_index, inner, ty, union, named)
            }
            PatternKind::Binding { name } => {
                if let Some(union) = union {
                    if union
                        .variants
                        .iter()
                        .any(|v| v.is_named() && &v.name == name)
                    {
                        self.binding_reuses_variant(module, pattern.span, name, union, true);
                        return None;
                    }
                }
                self.bind_part(module_index, pattern.id, ty);
                Some(Space::Any)
            }
            PatternKind::Reference { mutable, name } => {
                if let Some(union) = union {
                    if union
                        .variants
                        .iter()
                        .any(|v| v.is_named() && &v.name == name)
                    {
                        self.binding_reuses_variant(module, pattern.span, name, union, true);
                        return None;
                    }
                }
                // `mut name` on a `&mut T` binds it as it is (02 §06.01.06).
                if *mutable
                    && matches!(self.resolve_type(ty), Type::Reference { mutable: true, .. })
                {
                    self.bind(module, pattern.id, ty.clone());
                    self.output
                        .elaborations
                        .insert(module.key(pattern.id), Elaboration::BindAsIs);
                    return Some(Space::Any);
                }
                let borrowed = Type::Reference {
                    mutable: *mutable,
                    target: Box::new(ty.clone()),
                };
                self.bind(module, pattern.id, borrowed);
                Some(Space::Any)
            }
            PatternKind::Ignore => Some(Space::Any),
            PatternKind::Literal(literal) => {
                if let Some(union) = union {
                    let text = literal.source_text();
                    let index = union.variants.iter().position(|variant| {
                        variant.form == VariantForm::Literal && variant.name == text
                    });
                    let Some(index) = index else {
                        self.unknown_variant(module, pattern, &text, union, named);
                        return None;
                    };
                    return Some(Space::Case(Case::Variant(index), Vec::new()));
                }
                let expression = Expression {
                    id: pattern.id,
                    kind: ExpressionKind::Literal(literal.clone()),
                    span: pattern.span,
                };
                // `1` against a `u8` scrutinee is a `u8` (06 §15.09).
                let expected = Some(ty.clone()).filter(|ty| is_numeric(&self.resolve_type(ty)));
                let literal_type = self.infer_expression(module_index, &expression, expected);
                self.unify(
                    ty.clone(),
                    literal_type,
                    module.source.range(pattern.span),
                    "match pattern",
                );
                Some(Space::Case(
                    Case::Literal(literal.source_text()),
                    Vec::new(),
                ))
            }
            PatternKind::Variant { path, payload } => {
                let Some(union) = union else {
                    self.not_a_union(module, pattern, ty);
                    return None;
                };
                let name = path.last()?;
                let qualifier_matches = match path.as_slice() {
                    [_] => true,
                    [qualifier, _] => *qualifier == union.key.name,
                    _ => false,
                };
                let index = union
                    .variants
                    .iter()
                    .position(|variant| variant.is_named() && &variant.name == name)
                    .filter(|_| qualifier_matches);
                let Some(index) = index else {
                    self.unknown_variant(module, pattern, &path.join("."), union, named);
                    return None;
                };
                if let [name] = path.as_slice() {
                    self.refer_to_variant(module, pattern, union, name);
                }
                let fields = self.check_payload(module_index, pattern, union, index, payload)?;
                Some(Space::Case(Case::Variant(index), fields))
            }
            PatternKind::Record(fields) => {
                let wanted: BTreeSet<&str> = fields.iter().map(|f| f.name.as_str()).collect();
                let index = union.and_then(|union| {
                    union.variants.iter().position(|variant| {
                        variant.form == VariantForm::AnonymousRecord
                            && variant.fields.as_ref().is_some_and(|declared| {
                                declared
                                    .iter()
                                    .map(|d| d.name.as_str())
                                    .collect::<BTreeSet<_>>()
                                    == wanted
                            })
                    })
                });
                let (Some(union), Some(index)) = (union, index) else {
                    let names: Vec<String> = fields.iter().map(|f| f.name.clone()).collect();
                    self.error(
                        "T0028",
                        format!(
                            "no anonymous record variant of `{}` has exactly the fields {}",
                            display_type(ty),
                            quoted_list(&names)
                        ),
                        module.source.range(pattern.span),
                    );
                    return None;
                };
                let payload = VariantPayload::Record(fields.clone());
                let fields = self.check_payload(module_index, pattern, union, index, &payload)?;
                Some(Space::Case(Case::Variant(index), fields))
            }
            // Only an arm's or an `is` test's whole pattern is an
            // or-pattern; `check_alternatives` checks it.
            PatternKind::Or(alternatives) => {
                for alternative in alternatives {
                    self.check_pattern(module_index, alternative, ty, union, named);
                }
                None
            }
            PatternKind::Tuple(elements) => {
                if let Type::Tuple(types) = self.resolve_type(ty) {
                    if types.len() == elements.len() {
                        let spaces = elements
                            .iter()
                            .zip(&types)
                            .map(|(element, ty)| {
                                let union = self.union_of(&self.resolve_type(ty));
                                self.check_pattern(
                                    module_index,
                                    element,
                                    ty,
                                    union.as_ref(),
                                    &BTreeSet::new(),
                                )
                                .unwrap_or(Space::Any)
                            })
                            .collect();
                        return Some(Space::Case(Case::Tuple, spaces));
                    }
                }
                self.error(
                    "T0028",
                    format!(
                        "a tuple pattern can't match a value of type `{}`",
                        display_type(ty)
                    ),
                    module.source.range(pattern.span),
                );
                None
            }
        }
    }

    /// A reference from a variant a pattern names alone, `Circle` or
    /// `.Circle`, to the variant, for tools (01 §05.03 "Cheap variants").
    fn refer_to_variant(
        &mut self,
        module: &ResolvedModule,
        pattern: &Pattern,
        union: &Union,
        name: &str,
    ) {
        let dotted = module
            .source
            .slice(pattern.span)
            .is_some_and(|text| text.starts_with('.'));
        let start = pattern.span.start + u32::from(dotted);
        let span = crate::source::Span {
            start,
            end: start + name.len() as u32,
        };
        let variant = union.key.member(name, SymbolKind::Variant);
        let node = module.key(pattern.id);
        self.output.pattern_references.insert(
            node,
            crate::resolver::ResolvedReference {
                name: variant.name.clone(),
                range: module.source.range(span),
                node,
                target: crate::resolver::ReferenceTarget::Global(variant),
            },
        );
    }

    /// Checks a variant pattern's payload against the variant's declaration
    /// and returns the spaces of the variant's fields, in declaration order.
    fn check_payload(
        &mut self,
        module_index: usize,
        pattern: &Pattern,
        union: &Union,
        index: usize,
        payload: &VariantPayload,
    ) -> Option<Vec<Space>> {
        let module = &self.project.modules[module_index];
        let variant = &union.variants[index];
        let declared = self.variant_field_types(union, index);
        match payload {
            VariantPayload::None => Some(vec![Space::Any; declared.len()]),
            VariantPayload::Binding(name, node, span) => {
                if union
                    .variants
                    .iter()
                    .any(|v| v.is_named() && &v.name == name)
                {
                    self.binding_reuses_variant(module, *span, name, union, false);
                    return None;
                }
                if let Some(schema) = self.adopted_schema(variant) {
                    self.bind(module, *node, Type::Named(schema, Vec::new()));
                } else if variant.fields.is_some() {
                    self.bind(
                        module,
                        *node,
                        Type::Named(variant_key(union, variant), union.arguments.clone()),
                    );
                } else {
                    self.payload_mismatch(
                        module,
                        pattern,
                        format!("unit variant `{}` has no payload to bind", variant.name),
                    );
                    return None;
                }
                Some(vec![Space::Any; declared.len()])
            }
            VariantPayload::Record(fields) => {
                if self.variant_fields(variant).is_none() {
                    self.payload_mismatch(
                        module,
                        pattern,
                        format!(
                            "record pattern on unit variant `{0}` is invalid — use `{0}` directly",
                            variant.name
                        ),
                    );
                    return None;
                }
                let mut spaces = vec![Space::Any; declared.len()];
                for field in fields {
                    let Some(position) = declared.iter().position(|(name, _)| *name == field.name)
                    else {
                        let names: Vec<String> =
                            declared.iter().map(|(name, _)| name.clone()).collect();
                        self.error(
                            "T0006",
                            format!(
                                "variant `{}` has no field `{}`; its fields are {}",
                                variant.name,
                                field.name,
                                quoted_list(&names)
                            ),
                            module.source.range(field.span),
                        );
                        continue;
                    };
                    let field_type = declared[position].1.clone();
                    match &field.pattern {
                        None => self.bind_part(module_index, field.id, &field_type),
                        Some(inner) => {
                            let resolved = self.resolve_type(&field_type);
                            let field_union = self.union_of(&resolved);
                            let space = self.check_pattern(
                                module_index,
                                inner,
                                &field_type,
                                field_union.as_ref(),
                                &BTreeSet::new(),
                            );
                            spaces[position] = space.unwrap_or(Space::Any);
                        }
                    }
                }
                Some(spaces)
            }
            // `Some(n)`: the variant's one field, by position (01 §05.03
            // "Cheap variants").
            VariantPayload::Positional(elements) => {
                let expression = Expression {
                    id: pattern.id,
                    kind: ExpressionKind::Placeholder,
                    span: pattern.span,
                };
                let field =
                    self.positional_field(module_index, &expression, union, index, elements.len())?;
                self.output
                    .positional_patterns
                    .insert(module.key(pattern.id), field);
                let field_type = declared[0].1.clone();
                let resolved = self.resolve_type(&field_type);
                let field_union = self.union_of(&resolved);
                let space = self.check_pattern(
                    module_index,
                    &elements[0],
                    &field_type,
                    field_union.as_ref(),
                    &BTreeSet::new(),
                );
                Some(vec![space.unwrap_or(Space::Any)])
            }
        }
    }

    /// The fields a variant's record payload declares, with the index of the
    /// module that declares them. `None` for a unit, numeric-code or literal
    /// variant.
    pub(crate) fn variant_fields(
        &self,
        variant: &VariantDeclaration,
    ) -> Option<(usize, Vec<FieldDeclaration>)> {
        if let Some(fields) = &variant.fields {
            let (module_index, _) =
                self.declarations
                    .type_definitions
                    .values()
                    .find(|(_, declaration)| match &declaration.definition {
                        TypeDefinition::Union(variants) => variants.contains(variant),
                        _ => false,
                    })?;
            return Some((*module_index, fields.clone()));
        }
        let schema = self.adopted_schema(variant)?;
        let (module_index, declaration) = self.declarations.type_definitions.get(&schema)?;
        match &declaration.definition {
            TypeDefinition::Schema(fields) | TypeDefinition::Record(fields) => {
                Some((*module_index, fields.clone()))
            }
            TypeDefinition::Union(_) | TypeDefinition::Nominal(_) | TypeDefinition::Alias(_) => {
                None
            }
        }
    }

    /// Each field of a variant's payload with its type, in declaration order.
    pub(super) fn variant_field_types(
        &mut self,
        union: &Union,
        index: usize,
    ) -> Vec<(String, Type)> {
        let Some((declared_in, fields)) = self.variant_fields(&union.variants[index]) else {
            return Vec::new();
        };
        let map = self.type_substitution(&union.key, &union.arguments);
        fields
            .iter()
            .map(|field| {
                let ty = self.declared_type(declared_in, &field.ty);
                (field.name.clone(), generics::substitute(&ty, &map))
            })
            .collect()
    }

    /// The type a bare variant `| Rectangle` adopts: a schema or record named
    /// like the variant in the union's own module (06 §15.05.01). A type of
    /// another module with that name leaves the variant a unit variant.
    pub(super) fn adopted_schema(&self, variant: &VariantDeclaration) -> Option<SymbolKey> {
        if !variant.is_named() || variant.fields.is_some() || variant.constant.is_some() {
            return None;
        }
        let (union, _) =
            self.declarations
                .type_definitions
                .iter()
                .find(|(_, (_, declaration))| match &declaration.definition {
                    TypeDefinition::Union(variants) => variants.contains(variant),
                    _ => false,
                })?;
        let key = SymbolKey {
            module: union.module.clone(),
            name: variant.name.clone(),
            kind: SymbolKind::Type,
        };
        let (_, declaration) = self.declarations.type_definitions.get(&key)?;
        matches!(
            declaration.definition,
            TypeDefinition::Schema(_) | TypeDefinition::Record(_)
        )
        .then_some(key)
    }

    /// The type a destructuring `let` pattern asks for: a tuple of its
    /// elements' shapes, each name or `_` a fresh variable.
    pub(crate) fn pattern_shape(&mut self, pattern: &Pattern) -> Type {
        match &pattern.kind {
            PatternKind::Tuple(elements) => {
                Type::Tuple(elements.iter().map(|e| self.pattern_shape(e)).collect())
            }
            _ => self.fresh_variable(),
        }
    }

    /// Binds a destructuring `let` pattern's names to their element types.
    pub(crate) fn bind_let_pattern(&mut self, module_index: usize, pattern: &Pattern, ty: &Type) {
        let module = &self.project.modules[module_index];
        match (&pattern.kind, self.resolve_type(ty)) {
            (PatternKind::Tuple(elements), Type::Tuple(types)) if elements.len() == types.len() => {
                for (element, ty) in elements.iter().zip(&types) {
                    self.bind_let_pattern(module_index, element, ty);
                }
            }
            (PatternKind::Binding { .. }, _) => {
                let key = module.key(pattern.id);
                self.state.local_types.insert(key, ty.clone());
                self.state.local_mutability.insert(key, false);
            }
            // `mut name` (02 §06.01.06): a `&mut T` part is bound as it is;
            // an owned part is a writable binding.
            (PatternKind::Reference { mutable: true, .. }, resolved) => {
                let key = module.key(pattern.id);
                self.state.local_types.insert(key, ty.clone());
                let owned = !matches!(resolved, Type::Reference { .. });
                self.state.local_mutability.insert(key, owned);
                self.output.elaborations.insert(key, Elaboration::BindAsIs);
            }
            _ => {}
        }
    }

    fn bind(&mut self, module: &ResolvedModule, node: NodeId, ty: Type) {
        self.state.local_types.insert(module.key(node), ty);
    }

    /// The cases of `ty`, each with its field types, or `None` when its
    /// values can't all be listed.
    fn cases(&mut self, ty: &Type) -> Option<Vec<(Case, Vec<Type>)>> {
        let ty = self.resolve_type(ty);
        if let Type::Tuple(elements) = ty {
            return Some(vec![(Case::Tuple, elements)]);
        }
        if matches!(ty, Type::Bool) {
            return Some(vec![
                (Case::Literal("true".to_owned()), Vec::new()),
                (Case::Literal("false".to_owned()), Vec::new()),
            ]);
        }
        let union = self.union_of(&ty)?;
        Some(
            (0..union.variants.len())
                .map(|index| {
                    let fields = self.variant_field_types(&union, index);
                    (
                        Case::Variant(index),
                        fields.into_iter().map(|(_, ty)| ty).collect(),
                    )
                })
                .collect(),
        )
    }

    /// The field types of `case` of `ty`.
    fn case_fields(&mut self, ty: &Type, case: &Case) -> Vec<Type> {
        match case {
            Case::Literal(_) => Vec::new(),
            Case::Tuple => match self.resolve_type(ty) {
                Type::Tuple(elements) => elements,
                _ => Vec::new(),
            },
            Case::Variant(index) => self
                .cases(ty)
                .and_then(|cases| cases.into_iter().nth(*index))
                .map(|(_, fields)| fields)
                .unwrap_or_default(),
        }
    }

    /// Whether the value vector `values` (of `types`) has a value no row of
    /// `rows` covers.
    fn useful(&mut self, rows: &[Vec<Space>], values: &[Space], types: &[Type]) -> bool {
        let Some((head, rest)) = values.split_first() else {
            return rows.is_empty();
        };
        match head {
            Space::Case(case, fields) => {
                let field_types = self.case_fields(&types[0], case);
                let rows = specialize(rows, case, fields.len());
                let values: Vec<Space> = fields.iter().chain(rest).cloned().collect();
                let types: Vec<Type> = field_types.into_iter().chain(types[1..].to_vec()).collect();
                self.useful(&rows, &values, &types)
            }
            Space::Any => {
                let heads = head_cases(rows);
                match self.cases(&types[0]) {
                    Some(all) if all.iter().all(|(case, _)| heads.contains(case)) => {
                        all.into_iter().any(|(case, field_types)| {
                            let arity = field_types.len();
                            let rows = specialize(rows, &case, arity);
                            let values: Vec<Space> = std::iter::repeat_n(Space::Any, arity)
                                .chain(rest.iter().cloned())
                                .collect();
                            let types: Vec<Type> =
                                field_types.into_iter().chain(types[1..].to_vec()).collect();
                            self.useful(&rows, &values, &types)
                        })
                    }
                    _ => self.useful(&default_rows(rows), rest, &types[1..]),
                }
            }
        }
    }

    /// The value vectors of `types` that no row of `rows` covers, written as
    /// patterns (`_` for any value). `list_cases` splits the first column
    /// into its cases even when no row names one, to list every missing
    /// variant of the scrutinee.
    fn missing(
        &mut self,
        rows: &[Vec<Space>],
        types: &[Type],
        list_cases: bool,
    ) -> Vec<Vec<String>> {
        let Some((first, rest)) = types.split_first() else {
            return if rows.is_empty() {
                vec![Vec::new()]
            } else {
                Vec::new()
            };
        };
        let named_any = !head_cases(rows).is_empty();
        match self.cases(first) {
            Some(all) if named_any || list_cases => {
                let mut missing = Vec::new();
                for (case, field_types) in all {
                    let arity = field_types.len();
                    let specialized = specialize(rows, &case, arity);
                    let types: Vec<Type> = field_types.into_iter().chain(rest.to_vec()).collect();
                    for witness in self.missing(&specialized, &types, false) {
                        let (fields, rest) = witness.split_at(arity);
                        let mut row = vec![self.display_case(first, &case, fields)];
                        row.extend(rest.iter().cloned());
                        missing.push(row);
                    }
                }
                missing
            }
            _ => self
                .missing(&default_rows(rows), rest, false)
                .into_iter()
                .map(|witness| std::iter::once("_".to_owned()).chain(witness).collect())
                .collect(),
        }
    }

    /// `case` of `ty` written as a pattern, with the fields that aren't `_`.
    fn display_case(&mut self, ty: &Type, case: &Case, fields: &[String]) -> String {
        let index = match case {
            Case::Literal(text) => return text.clone(),
            Case::Tuple => return format!("({})", fields.join(", ")),
            Case::Variant(index) => index,
        };
        let Some(union) = self.union_of(&self.resolve_type(ty)) else {
            return "_".to_owned();
        };
        let names = self.variant_field_types(&union, *index);
        let shown: Vec<String> = names
            .iter()
            .zip(fields)
            .filter(|(_, field)| *field != "_")
            .map(|((name, _), field)| format!("{name}: {field}"))
            .collect();
        let variant = &union.variants[*index];
        if shown.is_empty() {
            return variant.name.clone();
        }
        match variant.form {
            VariantForm::AnonymousRecord => format!("{{ {} }}", shown.join(", ")),
            _ => format!("{} {{ {} }}", variant.name, shown.join(", ")),
        }
    }

    /// Reports a binding named like one of `union`'s variants. Inside a
    /// field the name can only have meant the variant, so the repair
    /// qualifies it.
    fn binding_reuses_variant(
        &mut self,
        module: &ResolvedModule,
        span: Span,
        name: &str,
        union: &Union,
        repair: bool,
    ) {
        let mut diagnostic = Diagnostic::error(
            "T0033",
            format!(
                "binding `{name}` reuses the name of variant `{}.{name}`; to match the variant, write `{}.{name}`",
                union.key.name, union.key.name
            ),
            module.source.range(span),
        );
        if repair {
            diagnostic.repairs.push(Repair {
                label: format!("match the variant `{}.{name}`", union.key.name),
                certainty: RepairCertainty::Suggested,
                edits: vec![TextEdit {
                    range: module.source.range(span),
                    replacement: format!("{}.{name}", union.key.name),
                }],
            });
        }
        self.output.diagnostics.push(diagnostic);
    }

    /// Reports a name that isn't one of the union's variants. The repairs
    /// offer each variant no earlier arm named.
    fn unknown_variant(
        &mut self,
        module: &ResolvedModule,
        pattern: &Pattern,
        name: &str,
        union: &Union,
        named: &BTreeSet<usize>,
    ) {
        let unhandled: Vec<&str> = union
            .variants
            .iter()
            .enumerate()
            .filter(|(index, _)| !named.contains(index))
            .map(|(_, variant)| variant.name.as_str())
            .collect();
        let mut diagnostic = Diagnostic::error(
            "T0031",
            format!(
                "`{name}` is not a variant of `{}`; every variant must be named, and an arm can't be a catch-all binding",
                union.key.name
            ),
            module.source.range(pattern.span),
        );
        diagnostic.repairs = unhandled
            .iter()
            .map(|variant| Repair {
                label: format!("match `{variant}`"),
                certainty: RepairCertainty::Suggested,
                edits: vec![TextEdit {
                    range: module.source.range(pattern.span),
                    replacement: (*variant).to_owned(),
                }],
            })
            .collect();
        self.output.diagnostics.push(diagnostic);
    }

    fn not_a_union(&mut self, module: &ResolvedModule, pattern: &Pattern, ty: &Type) {
        if matches!(ty, Type::Error | Type::Variable(_)) {
            return;
        }
        self.payload_mismatch(
            module,
            pattern,
            format!(
                "a variant pattern needs a union scrutinee, found `{}`",
                display_type(ty)
            ),
        );
    }

    fn payload_mismatch(&mut self, module: &ResolvedModule, pattern: &Pattern, message: String) {
        self.error("T0028", message, module.source.range(pattern.span));
    }
}

/// The key of a named record variant's payload type, `Shape.Circle`.
fn variant_key(union: &Union, variant: &VariantDeclaration) -> SymbolKey {
    union.key.member(&variant.name, SymbolKind::Variant)
}

/// The cases the rows' first column names.
fn head_cases(rows: &[Vec<Space>]) -> BTreeSet<Case> {
    rows.iter()
        .filter_map(|row| match row.first() {
            Some(Space::Case(case, _)) => Some(case.clone()),
            _ => None,
        })
        .collect()
}

/// The rows that cover `case` in their first column, with that column
/// replaced by the case's `arity` fields.
fn specialize(rows: &[Vec<Space>], case: &Case, arity: usize) -> Vec<Vec<Space>> {
    rows.iter()
        .filter_map(|row| {
            let (head, rest) = row.split_first()?;
            let fields = match head {
                Space::Any => vec![Space::Any; arity],
                Space::Case(other, fields) if other == case => fields.clone(),
                Space::Case(..) => return None,
            };
            Some(fields.into_iter().chain(rest.iter().cloned()).collect())
        })
        .collect()
}

/// The rows whose first column covers every value, without that column.
fn default_rows(rows: &[Vec<Space>]) -> Vec<Vec<Space>> {
    rows.iter()
        .filter(|row| matches!(row.first(), Some(Space::Any)))
        .map(|row| row[1..].to_vec())
        .collect()
}

/// `` `a`, `b` and `c` ``.
fn quoted_list(items: &[String]) -> String {
    let quoted: Vec<String> = items.iter().map(|item| format!("`{item}`")).collect();
    match quoted.as_slice() {
        [] => "none".to_owned(),
        [only] => only.clone(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

/// Whether `pattern` has a `ref mut` binding anywhere in it.
fn has_ref_mut(pattern: &Pattern) -> bool {
    match &pattern.kind {
        PatternKind::Reference { mutable, .. } => *mutable,
        PatternKind::Variant { payload, .. } => match payload {
            VariantPayload::Record(fields) => fields_have_ref_mut(fields),
            VariantPayload::Positional(elements) => elements.iter().any(has_ref_mut),
            _ => false,
        },
        PatternKind::Record(fields) => fields_have_ref_mut(fields),
        PatternKind::Tuple(elements) | PatternKind::Or(elements) => {
            elements.iter().any(has_ref_mut)
        }
        PatternKind::Move(inner) | PatternKind::Copy(inner) => has_ref_mut(inner),
        PatternKind::Binding { .. } | PatternKind::Literal(_) | PatternKind::Ignore => false,
    }
}

fn fields_have_ref_mut(fields: &[FieldPattern]) -> bool {
    fields
        .iter()
        .any(|field| field.pattern.as_ref().is_some_and(has_ref_mut))
}

/// A name one pattern of an or-pattern binds.
struct OrBinding {
    name: String,
    mutable: bool,
    ty: Option<Type>,
}

/// The names `pattern` binds, with their nodes and whether they are `mut`.
fn or_bindings(pattern: &Pattern, out: &mut Vec<(String, NodeId, bool)>) {
    let fields = |fields: &[FieldPattern], out: &mut Vec<(String, NodeId, bool)>| {
        for field in fields {
            match &field.pattern {
                Some(pattern) => or_bindings(pattern, out),
                None => out.push((field.name.clone(), field.id, false)),
            }
        }
    };
    match &pattern.kind {
        PatternKind::Binding { name } => out.push((name.clone(), pattern.id, false)),
        PatternKind::Reference { name, mutable } => out.push((name.clone(), pattern.id, *mutable)),
        PatternKind::Variant { payload, .. } => match payload {
            VariantPayload::None => {}
            VariantPayload::Binding(name, node, _) => out.push((name.clone(), *node, false)),
            VariantPayload::Record(record) => fields(record, out),
            VariantPayload::Positional(elements) => {
                for element in elements {
                    or_bindings(element, out);
                }
            }
        },
        PatternKind::Record(record) => fields(record, out),
        PatternKind::Tuple(elements) | PatternKind::Or(elements) => {
            for element in elements {
                or_bindings(element, out);
            }
        }
        PatternKind::Move(inner) | PatternKind::Copy(inner) => or_bindings(inner, out),
        PatternKind::Literal(_) | PatternKind::Ignore => {}
    }
}

/// How the names one pattern of an or-pattern binds differ from the
/// first pattern's, if they do (06 §15.05 "Or-patterns").
fn differing_binding(first: &[OrBinding], other: &[OrBinding]) -> Option<String> {
    for binding in first {
        let Some(found) = other
            .iter()
            .find(|candidate| candidate.name == binding.name)
        else {
            return Some(format!(
                "this pattern doesn't bind `{}`, which the first pattern of the arm binds: each pattern binds the same names",
                binding.name
            ));
        };
        if found.mutable != binding.mutable {
            return Some(format!(
                "`{}` is `mut` in one pattern of the arm and not in another: write `mut` in all of them or in none",
                binding.name
            ));
        }
        fn known(ty: &Option<Type>) -> Option<&Type> {
            ty.as_ref()
                .filter(|ty| !matches!(ty, Type::Error | Type::Variable(_)))
        }
        if let (Some(left), Some(right)) = (known(&binding.ty), known(&found.ty)) {
            if left != right {
                return Some(format!(
                    "`{}` is `{}` in the first pattern of the arm and `{}` here: each pattern binds it with one type",
                    binding.name,
                    display_type(left),
                    display_type(right)
                ));
            }
        }
    }
    other
        .iter()
        .find(|binding| !first.iter().any(|candidate| candidate.name == binding.name))
        .map(|binding| {
            format!(
                "this pattern binds `{}`, which the first pattern of the arm doesn't: each pattern binds the same names",
                binding.name
            )
        })
}

impl TypeChecker<'_> {
    /// `Some(mutable)` when `scrutinee` names a method's `this` that reads
    /// (`false`) or writes (`true`) its receiver; `None` otherwise.
    fn receiver_view(&self, module_index: usize, scrutinee: &Expression) -> Option<bool> {
        let module = &self.project.modules[module_index];
        if !matches!(scrutinee.kind, ExpressionKind::Name(_)) {
            return None;
        }
        let Some(crate::resolver::ReferenceTarget::Local { node, .. }) =
            self.references.get(&module.key(scrutinee.id))
        else {
            return None;
        };
        if !self.state.mode_views.contains(node) {
            return None;
        }
        let ty = self.resolve_type(self.state.local_types.get(node)?);
        // A `Copy` value is matched by copy, as before.
        if matches!(ty, Type::Reference { .. })
            || super::closures::is_copy_type(&ty, &self.declarations.copy_types)
        {
            return None;
        }
        match self.output.parameter_modes.get(node)? {
            crate::ast::ParameterMode::Read => Some(false),
            crate::ast::ParameterMode::Mut => Some(true),
            crate::ast::ParameterMode::Move => None,
        }
    }
}
