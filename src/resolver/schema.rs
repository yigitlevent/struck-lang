//! Checks that span a schema (`types/<p>.srd`) and its mirrored code module
//! (`src/<p>.sr`): type names are unique across the `types/` tree, and every
//! method signature declared in a schema has exactly one body in the mirror.

use super::*;
use crate::diagnostic::{Repair, RepairCertainty, TextEdit};
use crate::effect::EffectSet;
use crate::project::{ModuleKind, PRELUDE_NAMES, PRELUDE_PATH};

/// Reports a type declared in two different schema files (R0001). A duplicate
/// inside one file is reported when its symbol is inserted, and one of a
/// prelude name is R0017's.
pub(super) fn check_unique_type_names(
    modules: &[ResolvedModule],
    scope: &super::packages::PackageScope,
    diagnostics: &mut Vec<Diagnostic>,
) {
    use super::packages::Owner;
    // Names are unique within a package; the toolchain's clash with every
    // package's (06 §15.12 rule 1).
    let mut by_owner: BTreeMap<Option<&str>, BTreeMap<&str, SourceRange>> = BTreeMap::new();
    let mut toolchain: BTreeMap<&str, SourceRange> = BTreeMap::new();
    for module in modules {
        if module.kind != ModuleKind::Schema {
            continue;
        }
        let owner = scope.owner(&module.module_path);
        for declaration in &module.ast.declarations {
            let Some((name, span)) = declared_type_name(&declaration.kind) else {
                continue;
            };
            // A project type with a prelude name is R0017, at the
            // project's declaration (02 §08.02.02).
            if module.source_path == PRELUDE_PATH && PRELUDE_NAMES.contains(&name) {
                continue;
            }
            let first = match owner {
                Owner::Toolchain => toolchain
                    .get(name)
                    .or_else(|| by_owner.values().find_map(|names| names.get(name))),
                Owner::Project => by_owner
                    .get(&None)
                    .and_then(|names| names.get(name))
                    .or_else(|| toolchain.get(name)),
                Owner::Package(package) => by_owner
                    .get(&Some(package))
                    .and_then(|names| names.get(name))
                    .or_else(|| toolchain.get(name)),
            };
            match first {
                Some(first) if first.path != module.source_path => {
                    let mut diagnostic = Diagnostic::error(
                        "R0001",
                        format!("duplicate declaration of `{name}`"),
                        module.source.range(declaration.span),
                    );
                    diagnostic.related.push(RelatedLocation {
                        message: "first declaration is here".to_owned(),
                        range: first.clone(),
                    });
                    diagnostics.push(diagnostic);
                }
                Some(_) => {}
                None => {
                    let range = module.source.range(span);
                    match owner {
                        Owner::Toolchain => toolchain.insert(name, range),
                        Owner::Project => by_owner.entry(None).or_default().insert(name, range),
                        Owner::Package(package) => by_owner
                            .entry(Some(package))
                            .or_default()
                            .insert(name, range),
                    };
                }
            }
        }
    }
}

/// Reports a project type that takes a name the prelude declares or
/// reserves (R0017), at the project's declaration.
pub(super) fn check_prelude_names(modules: &[ResolvedModule], diagnostics: &mut Vec<Diagnostic>) {
    for module in modules {
        if module.kind != ModuleKind::Schema || module.source_path == PRELUDE_PATH {
            continue;
        }
        for declaration in &module.ast.declarations {
            let Some((name, span)) = declared_type_name(&declaration.kind) else {
                continue;
            };
            if PRELUDE_NAMES.contains(&name) {
                diagnostics.push(Diagnostic::error(
                    "R0017",
                    format!("`{name}` is a prelude type name; choose another name"),
                    module.source.range(span),
                ));
            }
        }
    }
}

/// Reports each reference to a type only the standard library may name
/// outside the prelude (R0023): its own way to reach memory and threads
/// (04 §11.02.16).
pub(super) fn check_raw_buffer_names(
    modules: &[ResolvedModule],
    references: &[super::ResolvedReference],
    diagnostics: &mut Vec<Diagnostic>,
) {
    for reference in references {
        let super::ReferenceTarget::Global(key) = &reference.target else {
            continue;
        };
        let raw = crate::project::PRIVATE_TYPES.iter().any(|name| {
            key.name == *name
                || key
                    .name
                    .strip_prefix(name)
                    .is_some_and(|rest| rest.starts_with('.'))
        });
        if !raw || key.module != [crate::project::PRELUDE_MODULE] {
            continue;
        }
        let Some(module) = modules.get(reference.node.module.0 as usize) else {
            continue;
        };
        if module.module_path == [crate::project::PRELUDE_MODULE] {
            continue;
        }
        diagnostics.push(Diagnostic::error(
            "R0023",
            format!(
                "`{}` belongs to the standard library; use `Vec`, `Table`, `Box` or another collection",
                key.name.split('.').next().unwrap_or_default()
            ),
            reference.range.clone(),
        ));
    }
}

/// The name a type or trait declaration takes in the type namespace.
fn declared_type_name(kind: &DeclarationKind) -> Option<(&str, Span)> {
    match kind {
        DeclarationKind::Type(type_decl) => Some((&type_decl.name, type_decl.span)),
        DeclarationKind::Trait(trait_decl) => Some((&trait_decl.name, trait_decl.span)),
        _ => None,
    }
}

/// Identifies a method: its module path, the trait as written (empty for an
/// inherent `impl`), the `impl` target as written (`Pair<i32>`), and the
/// method name.
type MethodKey = (Vec<String>, String, String, String);

/// How an impl's trait is written, arguments included: `From<i32>`.
fn trait_text(implementation: &ImplDeclaration) -> String {
    implementation
        .trait_ref
        .as_ref()
        .map(TypeExpression::written)
        .unwrap_or_default()
}

/// A method signature declared in a schema.
struct Signature {
    function: Function,
    range: SourceRange,
    /// Derived from a `when` section's trait (01 §05.04.06), not written.
    derived: bool,
    /// The section it is the one written member of (`SignatureSite`).
    alone_in: Option<(Span, String)>,
}

/// Matches each `.sr` method body with its `.srd` signature.
///
/// A body takes the parameter and result types it leaves out from its
/// signature, so later passes see one complete function per method. Matched
/// signatures are then removed from the schema's syntax tree; an unmatched
/// signature stays, so calls to it still type-check.
///
/// Reports a signature without a body (R0013), a body without a signature
/// (R0014), a body that disagrees with its signature (R0015), and a schema
/// with signatures whose mirrored code module doesn't exist (R0016). Nothing
/// is reported against a module that failed to parse.
pub(super) fn match_method_signatures(
    modules: &mut [ResolvedModule],
    invalid_modules: &BTreeSet<String>,
    one_sided: &BTreeSet<super::sections::SectionKey>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<(SourceRange, SourceRange)> {
    let is_valid = |module: &ResolvedModule| !invalid_modules.contains(&module.source_path);
    // Module paths of every schema and code module, and whether each parsed.
    let schemas: BTreeMap<Vec<String>, bool> = modules
        .iter()
        .filter(|module| module.kind == ModuleKind::Schema)
        .map(|module| (module.module_path.clone(), is_valid(module)))
        .collect();
    let code_modules: BTreeMap<Vec<String>, bool> = modules
        .iter()
        .filter(|module| module.kind == ModuleKind::Code)
        .map(|module| (module.module_path.clone(), is_valid(module)))
        .collect();

    let mut signatures: BTreeMap<MethodKey, Signature> = BTreeMap::new();
    // Trait impls already seen; a repeated one is the checker's T0047, not
    // one R0009 per method.
    let mut trait_impls = BTreeSet::new();
    for module in modules.iter() {
        if module.kind != ModuleKind::Schema {
            continue;
        }
        for implementation in impls(module) {
            if implementation.trait_ref.is_some()
                && !trait_impls.insert((
                    module.module_path.clone(),
                    trait_text(implementation),
                    implementation.target.written(),
                ))
            {
                continue;
            }
            let written = implementation
                .methods
                .iter()
                .filter(|method| {
                    implementation
                        .trait_ref
                        .as_ref()
                        .is_none_or(|trait_ref| trait_ref.span != method.span)
                })
                .count();
            let alone_in = implementation
                .trait_ref
                .as_ref()
                .filter(|_| {
                    implementation.section
                        && written == 1
                        && implementation.associated_types.is_empty()
                })
                .map(|trait_ref| (implementation.span, trait_ref.written()));
            for method in &implementation.methods {
                let key = (
                    module.module_path.clone(),
                    trait_text(implementation),
                    implementation.target.written(),
                    method.name.clone(),
                );
                let range = module.source.range(method.span);
                if let Some(first) = signatures.get(&key) {
                    let mut diagnostic = Diagnostic::error(
                        "R0009",
                        format!("duplicate method `{}`", qualified_name(&key)),
                        range,
                    );
                    diagnostic.related.push(RelatedLocation {
                        message: "first method declaration is here".to_owned(),
                        range: first.range.clone(),
                    });
                    diagnostics.push(diagnostic);
                } else {
                    signatures.insert(
                        key,
                        Signature {
                            function: method.clone(),
                            range,
                            // A derived signature spans the section's trait.
                            derived: implementation.section
                                && implementation
                                    .trait_ref
                                    .as_ref()
                                    .is_some_and(|trait_ref| trait_ref.span == method.span),
                            alone_in: alone_in.clone(),
                        },
                    );
                }
            }
        }
    }

    let mut matched = BTreeSet::new();
    let mut pairs = Vec::new();
    for module in modules.iter_mut() {
        if module.kind != ModuleKind::Code {
            continue;
        }
        // A schema that didn't parse may have lost the signature.
        let schema_parsed = schemas.get(&module.module_path) != Some(&false);
        let schema_path = mirror_path(ModuleKind::Schema, &module.module_path);
        let mut node_count = module.ast.node_count;
        for declaration in &mut module.ast.declarations {
            let DeclarationKind::Impl(implementation) = &mut declaration.kind else {
                continue;
            };
            let trait_written = trait_text(implementation);
            for method in &mut implementation.methods {
                if method.body.is_none() {
                    continue;
                }
                let key = (
                    module.module_path.clone(),
                    trait_written.clone(),
                    implementation.target.written(),
                    method.name.clone(),
                );
                let Some(signature) = signatures.get(&key) else {
                    // A section the `.srd` lacks is R0027 alone.
                    if !schema_parsed
                        || one_sided.contains(&(key.0.clone(), key.1.clone(), key.2.clone()))
                    {
                        continue;
                    }
                    diagnostics.push(Diagnostic::error(
                        "R0014",
                        format!(
                            "method `{}` has no signature; declare it in an `impl` block in `{schema_path}`",
                            qualified_name(&key)
                        ),
                        module.source.range(method.span),
                    ));
                    continue;
                };
                if let Some(diagnostic) =
                    compare_with_signature(&module.source, method, signature, &key)
                {
                    diagnostics.push(diagnostic);
                }
                pairs.push((module.source.range(method.span), signature.range.clone()));
                fill_from_signature(method, signature, &mut node_count);
                matched.insert(key);
            }
        }
        module.ast.node_count = node_count;
    }

    let mut missing_mirror_reported = BTreeSet::new();
    for (key, signature) in &signatures {
        if matched.contains(key) {
            continue;
        }
        // A section the `.srd` lacks is R0027 alone.
        if one_sided.contains(&(key.0.clone(), key.1.clone(), key.2.clone())) {
            continue;
        }
        let module_path = &key.0;
        match code_modules.get(module_path) {
            Some(false) => {}
            Some(true) => diagnostics.push(Diagnostic::error(
                "R0013",
                format!(
                    "method `{}` is declared but has no body in `{}`",
                    qualified_name(key),
                    mirror_path(ModuleKind::Code, module_path)
                ),
                signature.range.clone(),
            )),
            None => {
                if missing_mirror_reported.insert(module_path.clone()) {
                    diagnostics.push(Diagnostic::error(
                        "R0016",
                        format!(
                            "`{}` declares method signatures, but `{}` does not exist; create it to hold their bodies",
                            mirror_path(ModuleKind::Schema, module_path),
                            mirror_path(ModuleKind::Code, module_path)
                        ),
                        signature.range.clone(),
                    ));
                }
            }
        }
    }

    // Matched signatures now live in their bodies.
    for module in modules.iter_mut() {
        if module.kind != ModuleKind::Schema {
            continue;
        }
        let module_path = module.module_path.clone();
        for declaration in &mut module.ast.declarations {
            let DeclarationKind::Impl(implementation) = &mut declaration.kind else {
                continue;
            };
            let trait_written = trait_text(implementation);
            let target = implementation.target.written();
            implementation.methods.retain(|method| {
                !matched.contains(&(
                    module_path.clone(),
                    trait_written.clone(),
                    target.clone(),
                    method.name.clone(),
                ))
            });
        }
    }
    pairs
}

/// Reports a body whose parameter count, parameter names, or written types
/// disagree with its signature. Types the body leaves out are not compared,
/// and against a signature a section derives only the count is.
fn compare_with_signature(
    source: &SourceFile,
    body: &Function,
    signature: &Signature,
    key: &MethodKey,
) -> Option<Diagnostic> {
    let expected = &signature.function;
    let expected_names: Vec<&str> = expected
        .parameters
        .iter()
        .map(|parameter| parameter.name.as_str())
        .collect();
    let names: Vec<&str> = body
        .parameters
        .iter()
        .map(|parameter| parameter.name.as_str())
        .collect();

    let reason = if names.len() != expected_names.len() {
        format!(
            "it has {} parameters, but the signature has {}",
            names.len(),
            expected_names.len()
        )
    } else if signature.derived {
        // Under a signature the section derives, the body's names and
        // written types are its own; T0042 compares the types with the
        // trait's (01 §05.04.06).
        return None;
    } else if let Some((name, expected_name)) = names
        .iter()
        .zip(&expected_names)
        .find(|(name, expected_name)| name != expected_name)
    {
        format!("parameter `{name}` is named `{expected_name}` in the signature")
    } else if let Some((parameter, _)) =
        body.parameters
            .iter()
            .zip(&expected.parameters)
            .find(|(parameter, expected)| {
                parameter.ty.is_some()
                    && !same_type(&parameter_type(parameter), &parameter_type(expected))
            })
    {
        format!(
            "parameter `{}` has a different type than in the signature",
            parameter.name
        )
    } else if body.result.is_some() && !same_type(&body.result, &expected.result) {
        "its result type differs from the signature".to_owned()
    } else {
        return None;
    };

    let mut diagnostic = Diagnostic::error(
        "R0015",
        format!(
            "method `{}` does not match its signature: {reason}",
            qualified_name(key)
        ),
        source.range(body.span),
    );
    diagnostic.related.push(RelatedLocation {
        message: "the signature is declared here".to_owned(),
        range: signature.range.clone(),
    });
    if names != expected_names {
        if let (Some(first), Some(last)) = (body.parameters.first(), body.parameters.last()) {
            diagnostic.repairs.push(Repair {
                label: "use the signature's parameter names".to_owned(),
                certainty: RepairCertainty::Proven,
                edits: vec![TextEdit {
                    range: source.range(Span {
                        start: first.span.start,
                        end: last.span.end,
                    }),
                    replacement: expected_names.join(", "),
                }],
            });
        }
    }
    Some(diagnostic)
}

/// Gives each body parameter, and the result, the signature's type and mode
/// when the body leaves the type out. The copied types are anchored in the
/// body's file just after the parameter name (or at the start of the method
/// for the result), so their spans never point into the schema file; each
/// copy gets a new node id in the body's module, numbered from `node_count`.
fn fill_from_signature(body: &mut Function, site: &Signature, node_count: &mut u32) {
    let signature = &site.function;
    let mut copies = Copies {
        next: *node_count,
        from: Vec::new(),
    };
    // `@effects` is written on the signature, so its spans, and the place a
    // repair adds one, stay in the schema file.
    body.effects = signature.effects.clone();
    body.attribute_start = signature.attribute_start;
    body.signature = Some(SignatureSite {
        path: site.range.path.clone(),
        result: signature.result.as_ref().map(|result| result.span),
        parameters: signature
            .parameters
            .iter()
            .map(|parameter| parameter.span)
            .collect(),
        copied_types: Vec::new(),
        derived: site.derived,
        span: Span {
            start: signature
                .effects
                .as_ref()
                .map_or(signature.span.start, |effects| effects.span.start)
                .min(signature.attribute_start)
                .min(signature.span.start),
            end: signature.span.end,
        },
        alone_in: site.alone_in.clone(),
    });
    for (parameter, expected) in body.parameters.iter_mut().zip(&signature.parameters) {
        if parameter.ty.is_none() {
            // The `.srd` holds the mode (02 §06.01.06 "Modes").
            parameter.mode = expected.mode;
            if let Some(ty) = &expected.ty {
                let anchor = Span {
                    start: parameter.span.end,
                    end: parameter.span.end,
                };
                parameter.ty = Some(anchored(ty, anchor, &mut copies));
            }
        }
    }
    if body.result.is_none() {
        if let Some(result) = &signature.result {
            let anchor = Span {
                start: body.span.start,
                end: body.span.start,
            };
            body.result = Some(anchored(result, anchor, &mut copies));
        }
    }
    // The signature's bounds hold in the body, so it can call through them
    // (`f(x)` with `F: Fn(T) -> U`, `u.show()` with `U: Show`).
    for parameter in &mut body.type_parameters {
        let Some(expected) = signature
            .type_parameters
            .iter()
            .find(|expected| expected.name == parameter.name)
        else {
            continue;
        };
        if parameter.bounds.is_empty() {
            let anchor = Span {
                start: parameter.span.end,
                end: parameter.span.end,
            };
            parameter.bounds = expected
                .bounds
                .iter()
                .map(|bound| anchored(bound, anchor, &mut copies))
                .collect();
        }
    }
    if body.where_clause.is_empty() {
        let anchor = Span {
            start: body.span.start,
            end: body.span.start,
        };
        body.where_clause = signature
            .where_clause
            .iter()
            .map(|predicate| WherePredicate {
                ty: anchored(&predicate.ty, anchor, &mut copies),
                bounds: predicate
                    .bounds
                    .iter()
                    .map(|bound| anchored(bound, anchor, &mut copies))
                    .collect(),
                span: anchor,
            })
            .collect();
    }
    *node_count = copies.next;
    if let Some(site) = &mut body.signature {
        site.copied_types = copies.from;
    }
}

/// The nodes a body copies from its signature: the next fresh id, and each
/// copy with the span of the type it copies.
pub(super) struct Copies {
    pub(super) next: u32,
    pub(super) from: Vec<(NodeId, Span)>,
}

/// A copy of `ty` with every node, nested ones included, renumbered from
/// `copies.next` and spanning `anchor`.
pub(super) fn anchored(ty: &TypeExpression, anchor: Span, copies: &mut Copies) -> TypeExpression {
    let id = NodeId(copies.next);
    copies.next += 1;
    copies.from.push((id, ty.span));
    TypeExpression {
        id,
        package: ty.package.clone(),
        path: ty.path.clone(),
        arguments: ty
            .arguments
            .iter()
            .map(|argument| anchored(argument, anchor, copies))
            .collect(),
        associated: ty
            .associated
            .iter()
            .map(|argument| AssociatedTypeArgument {
                name: argument.name.clone(),
                ty: anchored(&argument.ty, anchor, copies),
                span: anchor,
            })
            .collect(),
        references: ty.references.clone(),
        callable: ty.callable.as_ref().map(|callable| {
            Box::new(CallableType {
                parameters: callable
                    .parameters
                    .iter()
                    .map(|parameter| anchored(parameter, anchor, copies))
                    .collect(),
                modes: callable.modes.clone(),
                result: anchored(&callable.result, anchor, copies),
                effects: callable.effects,
                effects_stated: callable.effects_stated,
            })
        }),
        dynamic: ty.dynamic,
        effects: ty.effects,
        capabilities: Default::default(),
        constant: ty.constant,
        tuple: ty.tuple,
        path_span: anchor,
        span: anchor,
    }
}

/// A parameter's written type; a bare `this` is `&Self`.
pub(super) fn parameter_type(parameter: &Parameter) -> Option<TypeExpression> {
    parameter.ty.clone().or_else(|| {
        (parameter.name == "this").then(|| TypeExpression {
            package: None,
            id: parameter.id,
            path: vec!["Self".to_owned()],
            arguments: Vec::new(),
            associated: Vec::new(),
            references: vec![ReferenceKind::Shared],
            callable: None,
            dynamic: false,
            effects: EffectSet::EMPTY,
            capabilities: Default::default(),
            tuple: false,
            constant: None,
            path_span: parameter.span,
            span: parameter.span,
        })
    })
}

pub(super) fn same_type(left: &Option<TypeExpression>, right: &Option<TypeExpression>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => same_type_expression(left, right),
        (None, None) => true,
        _ => false,
    }
}

/// Whether two written types are the same, nested arguments and callable
/// parts included.
fn same_type_expression(left: &TypeExpression, right: &TypeExpression) -> bool {
    let same_callable = match (&left.callable, &right.callable) {
        (Some(left), Some(right)) => {
            left.parameters.len() == right.parameters.len()
                && left
                    .parameters
                    .iter()
                    .zip(&right.parameters)
                    .all(|(left, right)| same_type_expression(left, right))
                && same_type_expression(&left.result, &right.result)
                && left.effects == right.effects
        }
        (None, None) => true,
        _ => false,
    };
    left.path == right.path
        && left.tuple == right.tuple
        && left.references == right.references
        && same_callable
        && left.arguments.len() == right.arguments.len()
        && left
            .arguments
            .iter()
            .zip(&right.arguments)
            .all(|(left, right)| same_type_expression(left, right))
}

fn impls(module: &ResolvedModule) -> impl Iterator<Item = &ImplDeclaration> {
    module
        .ast
        .declarations
        .iter()
        .filter_map(|declaration| match &declaration.kind {
            DeclarationKind::Impl(implementation) => Some(implementation),
            _ => None,
        })
}

fn qualified_name((_, _, target, method): &MethodKey) -> String {
    SymbolKey::member_name(target, method)
}

/// The project-relative path of the `kind` file for `module_path`.
fn mirror_path(kind: ModuleKind, module_path: &[String]) -> String {
    match kind {
        ModuleKind::Code => format!("src/{}.sr", module_path.join("/")),
        ModuleKind::Schema => format!("types/{}.srd", module_path.join("/")),
    }
}
