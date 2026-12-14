//! Cheap variants (01 §05.03 "Cheap variants"): `.Name` is a variant of the
//! union the context expects, and `Variant(value)` gives a variant's one
//! field by position. Each is decided where it is seen, from the expected
//! type, and [`super::elaborate::elaborate`] writes the qualified record or
//! name the stages after the checker read.

use crate::ast::{Expression, ExpressionKind, RecordInitializer, Statement, VariantArguments};
use crate::resolver::{ReferenceTarget, SymbolKind};

use super::match_arm::Union;
use super::*;

impl TypeChecker<'_> {
    /// `.None`, `.Some(n)` or `.Overflow { at: at }`: a variant of the
    /// expected union, typed as that union.
    pub(crate) fn infer_dot_variant(
        &mut self,
        module_index: usize,
        expression: &Expression,
        name: &str,
        payload: &VariantArguments,
        expected: Option<&Type>,
    ) -> Type {
        let module = &self.project.modules[module_index];
        let range = module.source.range(expression.span);
        let expected = expected.map(|ty| self.looked_through(ty));
        let union = expected
            .as_ref()
            .and_then(|ty| self.union_of(&self.variant_union(ty)));
        let Some(union) = union else {
            let shown = match expected.as_ref().map(|ty| self.resolve_type(ty)) {
                Some(Type::Variable(_)) | None => String::new(),
                Some(ty) => format!(" (`{}` is expected here)", display_type(&ty)),
            };
            let first = if self.state.unguided_branch == Some(module.key(expression.id)) {
                ", or put a branch whose type is known before this one"
            } else {
                ""
            };
            self.error(
                "T0092",
                format!(
                    "`.{name}` needs a union where it stands{shown}: name it, as in `Union.{name}`{first}"
                ),
                range,
            );
            self.check_variant_arguments(module_index, payload);
            return Type::Error;
        };
        let Some(index) = union
            .variants
            .iter()
            .position(|variant| variant.is_named() && variant.name == name)
        else {
            let names: Vec<String> = union
                .variants
                .iter()
                .filter(|variant| variant.is_named())
                .map(|variant| format!("`.{}`", variant.name))
                .collect();
            self.error(
                "T0094",
                format!(
                    "`{}` has no variant `{name}`; its variants are {}",
                    union.key.name,
                    names.join(", ")
                ),
                range,
            );
            self.check_variant_arguments(module_index, payload);
            return Type::Error;
        };
        let variant = union.key.member(name, SymbolKind::Variant);
        let union_type = Type::Named(union.key.clone(), union.arguments.clone());
        let ty = match payload {
            VariantArguments::None => {
                let fields = self.variant_field_types(&union, index);
                if !fields.is_empty() {
                    let names: Vec<&str> = fields.iter().map(|(name, _)| name.as_str()).collect();
                    self.error(
                        "T0023",
                        format!(
                            "variant `{}.{name}` requires a record payload: `.{name} {{ {} }}`",
                            union.key.name,
                            names.join("; ")
                        ),
                        range,
                    );
                    return Type::Error;
                }
                union_type
            }
            VariantArguments::Record(fields) => self.infer_record_of(
                module_index,
                expression,
                Some(variant.clone()),
                fields,
                Some(union_type),
            ),
            VariantArguments::Positional(arguments) => {
                let Some(field) =
                    self.positional_field(module_index, expression, &union, index, arguments.len())
                else {
                    self.check_variant_arguments(module_index, payload);
                    return Type::Error;
                };
                self.infer_positional_record(
                    module_index,
                    expression,
                    &variant,
                    &field,
                    &arguments[0],
                    Some(union_type),
                )
            }
        };
        let field = match payload {
            VariantArguments::Positional(_) => self.single_field_name(&union, index),
            _ => None,
        };
        self.output
            .written_variants
            .insert(module.key(expression.id), WrittenVariant { variant, field });
        ty
    }

    /// The variant `Path.Name` names, when `callee` is one: the callee of a
    /// variant built by position, `Option.Some(n)`.
    pub(crate) fn variant_callee(
        &self,
        module_index: usize,
        callee: &Expression,
    ) -> Option<SymbolKey> {
        let module = &self.project.modules[module_index];
        let ExpressionKind::Field { value, name } = &callee.kind else {
            return None;
        };
        if !name.chars().next().is_some_and(char::is_uppercase) {
            return None;
        }
        let key = match self.references.get(&module.key(value.id))? {
            ReferenceTarget::Global(key) if key.kind == SymbolKind::Type => key.clone(),
            _ => return None,
        };
        let (_, declaration) = self.declarations.type_definitions.get(&key)?;
        let TypeDefinition::Union(variants) = &declaration.definition else {
            return None;
        };
        variants
            .iter()
            .any(|variant| variant.is_named() && variant.name == *name)
            .then(|| key.member(name, SymbolKind::Variant))
    }

    /// `Option.Some(n)`: the variant's one field, by position, typed as the
    /// union where one is expected, as a record of the variant would be.
    pub(crate) fn infer_positional_variant(
        &mut self,
        module_index: usize,
        call: &Expression,
        variant: SymbolKey,
        arguments: &[Expression],
        expected: Option<&Type>,
    ) -> Type {
        let module = &self.project.modules[module_index];
        let Some(parent) = self.variant_parent_key(&variant) else {
            return Type::Error;
        };
        // Only the variant's field names are read here; the record built
        // below infers the union's type arguments.
        let Some(union) = self.union_of(&Type::Named(parent, Vec::new())) else {
            return Type::Error;
        };
        let Some((_, name)) = variant.split_member() else {
            return Type::Error;
        };
        let name = name.to_owned();
        let Some(index) = union.variants.iter().position(|v| v.name == name) else {
            return Type::Error;
        };
        let Some(field) = self.positional_field(module_index, call, &union, index, arguments.len())
        else {
            for argument in arguments {
                self.infer_expression(module_index, argument, None);
            }
            return Type::Error;
        };
        let ty = self.infer_positional_record(
            module_index,
            call,
            &variant,
            &field,
            &arguments[0],
            expected.map(|ty| self.looked_through(ty)),
        );
        self.output.written_variants.insert(
            module.key(call.id),
            WrittenVariant {
                variant,
                field: Some(field),
            },
        );
        ty
    }

    /// The one field of the variant at `index`, when `count` values are
    /// given by position: T0093 unless the variant has exactly one field
    /// and one value is given.
    pub(super) fn positional_field(
        &mut self,
        module_index: usize,
        expression: &Expression,
        union: &Union,
        index: usize,
        count: usize,
    ) -> Option<String> {
        let module = &self.project.modules[module_index];
        let name = &union.variants[index].name;
        let fields = self.variant_field_types(union, index);
        if fields.len() == 1 && count == 1 {
            return fields.into_iter().next().map(|(field, _)| field);
        }
        let message = match fields.len() {
            0 => format!(
                "variant `{}.{name}` has no fields: write `.{name}`",
                union.key.name
            ),
            1 => format!(
                "variant `{}.{name}` has one field: give one value, as in `.{name}(value)`",
                union.key.name
            ),
            _ => {
                let names: Vec<String> = fields
                    .iter()
                    .map(|(field, _)| format!("{field}: …"))
                    .collect();
                format!(
                    "variant `{}.{name}` has {} fields, so it is built with their names: `.{name} {{ {} }}`",
                    union.key.name,
                    fields.len(),
                    names.join("; ")
                )
            }
        };
        self.error("T0093", message, module.source.range(expression.span));
        None
    }

    /// The type `ty` reads through: a read parameter's `View<T>` or a
    /// reference expects a `T`.
    pub(crate) fn looked_through(&self, ty: &Type) -> Type {
        let mut ty = self.resolve_type(ty);
        loop {
            ty = match ty {
                Type::Reference { target, .. } => self.resolve_type(&target),
                Type::Named(key, mut arguments)
                    if super::read_through(&key).is_some() && !arguments.is_empty() =>
                {
                    self.resolve_type(&arguments.swap_remove(0))
                }
                other => return other,
            };
        }
    }

    /// The name of the variant's field, when it has exactly one.
    fn single_field_name(&mut self, union: &Union, index: usize) -> Option<String> {
        let fields = self.variant_field_types(union, index);
        match fields.as_slice() {
            [(name, _)] => Some(name.clone()),
            _ => None,
        }
    }

    /// The record `Variant { field: value }` a positional payload stands for.
    fn infer_positional_record(
        &mut self,
        module_index: usize,
        expression: &Expression,
        variant: &SymbolKey,
        field: &str,
        value: &Expression,
        expected: Option<Type>,
    ) -> Type {
        let initializers = [RecordInitializer::Field {
            name: field.to_owned(),
            name_span: crate::source::Span { start: 0, end: 0 },
            value: value.clone(),
        }];
        self.infer_record_of(
            module_index,
            expression,
            Some(variant.clone()),
            &initializers,
            expected,
        )
    }

    /// Checks the values of a variant that has no type, for their own errors.
    fn check_variant_arguments(&mut self, module_index: usize, payload: &VariantArguments) {
        let values: Vec<&Expression> = match payload {
            VariantArguments::None => Vec::new(),
            VariantArguments::Positional(arguments) => arguments.iter().collect(),
            VariantArguments::Record(fields) => fields
                .iter()
                .map(|field| match field {
                    RecordInitializer::Field { value, .. } | RecordInitializer::Update(value) => {
                        value
                    }
                })
                .collect(),
        };
        for value in values {
            self.infer_expression(module_index, value, None);
        }
    }

    /// W0008: an `if` whose `else` holds only another `if`, three or more
    /// deep, each testing one value with `is`, is a `match` written
    /// longhand (01 §05.03 "`is` expressions").
    pub(crate) fn lint_is_chain(&mut self, module_index: usize, statement: &Statement) {
        let module = &self.project.modules[module_index];
        if let Statement::If { span, .. } = statement {
            if self
                .state
                .is_chain_members
                .contains(&(module_index, span.start))
            {
                return;
            }
        }
        let tested = |condition: &Expression| -> Option<String> {
            let mut condition = condition;
            while let ExpressionKind::Binary {
                operator: crate::ast::BinaryOperator::And,
                left,
                ..
            } = &condition.kind
            {
                condition = left;
            }
            match &condition.kind {
                ExpressionKind::Is { value, .. } => {
                    module.source.slice(value.span).map(str::to_owned)
                }
                _ => None,
            }
        };
        let mut chain = Vec::new();
        let mut current = statement;
        let mut value: Option<String> = None;
        while let Statement::If {
            condition,
            else_block,
            span,
            ..
        } = current
        {
            let Some(this) = tested(condition) else {
                break;
            };
            if value.as_ref().is_some_and(|value| *value != this) {
                break;
            }
            value = Some(this);
            chain.push(*span);
            match else_block.as_deref() {
                Some(block) if block.tail.is_none() && block.statements.len() == 1 => {
                    current = &block.statements[0];
                }
                _ => break,
            }
        }
        if chain.len() < 3 {
            return;
        }
        for span in &chain {
            self.state
                .is_chain_members
                .insert((module_index, span.start));
        }
        let value = value.unwrap_or_default();
        let mut diagnostic = Diagnostic::error(
            "W0008",
            format!(
                "{} `if`s test `{value}` with `is` one after another: write `match ({value}) {{ … }}`, which also checks that every case is handled",
                chain.len(),
            ),
            module.source.range(chain[0]),
        );
        diagnostic.severity = crate::diagnostic::Severity::Warning;
        self.output.diagnostics.push(diagnostic);
    }
}

impl TypeChecker<'_> {
    /// The type a later `match` arm or `if` branch expects when no type
    /// outside guides it: the first earlier branch's whose type is known,
    /// as its union when it is a variant (01 §05.03 "Cheap variants").
    /// `None` when every earlier branch is an error or never ends. A view
    /// of a `Copy` value guides as the value, which the choice reads, and
    /// a view of any other value doesn't guide (02 §06.01.07).
    pub(crate) fn earlier_branch_type(&self, earlier: &[Type]) -> Option<Type> {
        earlier
            .iter()
            .find_map(|ty| match self.resolve_type(ty) {
                Type::Error | Type::Never | Type::Variable(_) => None,
                view @ Type::Reference { mutable: false, .. } => {
                    Some(self.read_chain(&view).map(|(target, _)| target))
                }
                known => Some(Some(self.variant_union(&known))),
            })
            .flatten()
    }
}
