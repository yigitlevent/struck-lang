//! `when Trait` sections of a type's `impl` block (01 §05.04): the parser
//! gives each section its own `impl Trait for Type`. Here a section's `.srd`
//! signatures come from the trait, and the `.srd` and `.sr` must list the
//! same sections.

use super::schema::{anchored, parameter_type, same_type, Copies};
use super::*;
use crate::diagnostic::{Repair, RepairCertainty, Severity, TextEdit};
use crate::project::{ModuleKind, PRELUDE_MODULE};

/// A section: its module, the trait as written and the target as written.
pub(super) type SectionKey = (Vec<String>, String, String);

/// Fills each `.srd` section with the signatures its trait gives for the
/// bodies its `.sr` section writes and the `.srd` section doesn't. The
/// trait's type parameters take the section's arguments (or their
/// defaults). A derived signature spans the section's trait. A method the
/// trait requires and neither file writes is T0040, as for any impl.
///
/// Reports a written signature equal to the trait's (W0007, removed by its
/// repair) and a `.sr` section the `.srd` doesn't declare (R0027).
/// Returns those sections, whose bodies R0014 then skips. A `.srd` section
/// alone is a marker trait or one whose defaults the type keeps.
pub(super) fn derive_section_signatures(
    modules: &mut [ResolvedModule],
    invalid_modules: &BTreeSet<String>,
    diagnostics: &mut Vec<Diagnostic>,
) -> BTreeSet<SectionKey> {
    let traits: BTreeMap<(Vec<String>, String), TraitDeclaration> = modules
        .iter()
        .filter(|module| module.kind == ModuleKind::Schema)
        .flat_map(|module| {
            module
                .ast
                .declarations
                .iter()
                .filter_map(move |declaration| match &declaration.kind {
                    DeclarationKind::Trait(declaration) => Some((
                        (module.module_path.clone(), declaration.name.clone()),
                        declaration.clone(),
                    )),
                    _ => None,
                })
        })
        .collect();
    let written = |kind: ModuleKind| -> BTreeMap<Vec<String>, Written> {
        modules
            .iter()
            .filter(|module| module.kind == kind)
            .map(|module| {
                (
                    module.module_path.clone(),
                    Written::of(module, !invalid_modules.contains(&module.source_path)),
                )
            })
            .collect()
    };
    let schemas = written(ModuleKind::Schema);
    let codes = written(ModuleKind::Code);

    let mut one_sided = BTreeSet::new();
    for (path, code) in &codes {
        let Some(schema) = schemas.get(path) else {
            continue;
        };
        if !(code.parsed && schema.parsed) {
            continue;
        }
        for (key, section) in &code.sections {
            if !schema.sections.contains_key(key) {
                diagnostics.push(missing_section(code, schema, key, section));
                one_sided.insert(key.clone());
            }
        }
    }

    for module in modules.iter_mut() {
        if module.kind != ModuleKind::Schema {
            continue;
        }
        let code = codes.get(&module.module_path);
        let imports = imports_of(module);
        let source = module.source.clone();
        let mut copies = Copies {
            next: module.ast.node_count,
            from: Vec::new(),
        };
        for declaration in &mut module.ast.declarations {
            let DeclarationKind::Impl(section) = &mut declaration.kind else {
                continue;
            };
            let Some(trait_ref) = section.trait_ref.clone().filter(|_| section.section) else {
                continue;
            };
            let key = (
                module.module_path.clone(),
                trait_ref.written(),
                section.target.written(),
            );
            let bodies = code
                .and_then(|code| code.sections.get(&key))
                .map(|section| section.bodies.clone())
                .unwrap_or_default();
            let Some(declared) = find_trait(&traits, &module.module_path, &imports, &trait_ref)
            else {
                continue;
            };
            // Arguments that don't fit the trait are T0035: nothing derives.
            let Some(arguments) = trait_arguments(declared, &trait_ref) else {
                continue;
            };
            let anchor = trait_ref.span;
            for method in &declared.methods {
                let from_trait = substituted_function(method, &arguments);
                if let Some(signature) = section
                    .methods
                    .iter()
                    .find(|signature| signature.name == method.name)
                {
                    if same_signature(signature, &from_trait) {
                        diagnostics.push(repeated_signature(&source, signature, &trait_ref));
                    }
                    continue;
                }
                if !bodies.contains(&method.name) {
                    continue;
                }
                section
                    .methods
                    .push(derived(&from_trait, anchor, &mut copies));
            }
        }
        module.ast.node_count = copies.next;
    }

    // A `.sr` section the `.srd` doesn't declare (R0027): its bodies take
    // the types the trait gives, so R0027 is the one error.
    for module in modules.iter_mut() {
        if module.kind != ModuleKind::Code {
            continue;
        }
        let imports = imports_of(module);
        let mut copies = Copies {
            next: module.ast.node_count,
            from: Vec::new(),
        };
        for declaration in &mut module.ast.declarations {
            let DeclarationKind::Impl(section) = &mut declaration.kind else {
                continue;
            };
            let Some(trait_ref) = section.trait_ref.clone().filter(|_| section.section) else {
                continue;
            };
            let key = (
                module.module_path.clone(),
                trait_ref.written(),
                section.target.written(),
            );
            if !one_sided.contains(&key) {
                continue;
            }
            let Some(declared) = find_trait(&traits, &module.module_path, &imports, &trait_ref)
            else {
                continue;
            };
            // Arguments that don't fit the trait are T0035: nothing derives.
            let Some(arguments) = trait_arguments(declared, &trait_ref) else {
                continue;
            };
            for body in &mut section.methods {
                let Some(method) = declared
                    .methods
                    .iter()
                    .find(|method| method.name == body.name)
                else {
                    continue;
                };
                let from_trait = substituted_function(method, &arguments);
                let signature = derived(&from_trait, body.span, &mut copies);
                for (parameter, expected) in body.parameters.iter_mut().zip(signature.parameters) {
                    if parameter.ty.is_none() {
                        parameter.mode = expected.mode;
                        parameter.ty = expected.ty;
                    }
                }
                if body.result.is_none() {
                    body.result = signature.result;
                }
            }
        }
        module.ast.node_count = copies.next;
    }
    one_sided
}

fn imports_of(module: &ResolvedModule) -> Vec<ImportDeclaration> {
    module
        .ast
        .declarations
        .iter()
        .filter_map(|declaration| match &declaration.kind {
            DeclarationKind::Import(import) => Some(import.clone()),
            _ => None,
        })
        .collect()
}

/// Each of the trait's type parameters, with the section's argument for it
/// or its default; `None` when the arguments don't fit the parameters.
fn trait_arguments<'t>(
    declared: &'t TraitDeclaration,
    trait_ref: &TypeExpression,
) -> Option<BTreeMap<&'t str, TypeExpression>> {
    if trait_ref.arguments.len() > declared.type_parameters.len() {
        return None;
    }
    declared
        .type_parameters
        .iter()
        .enumerate()
        .map(|(index, parameter)| {
            let argument = trait_ref
                .arguments
                .get(index)
                .or(parameter.default.as_ref())?;
            Some((parameter.name.as_str(), argument.clone()))
        })
        .collect()
}

/// The sections one file writes, and whether it parsed.
struct Written {
    parsed: bool,
    source: SourceFile,
    /// Each section, by its key.
    sections: BTreeMap<SectionKey, WrittenSection>,
    /// Each block's target as written, and the block's span.
    blocks: BTreeMap<String, Span>,
}

struct WrittenSection {
    span: Span,
    trait_written: String,
    /// The methods with a body.
    bodies: BTreeSet<String>,
}

impl Written {
    fn of(module: &ResolvedModule, parsed: bool) -> Self {
        let mut sections = BTreeMap::new();
        let mut blocks = BTreeMap::new();
        for declaration in &module.ast.declarations {
            let DeclarationKind::Impl(implementation) = &declaration.kind else {
                continue;
            };
            let target = implementation.target.written();
            match &implementation.trait_ref {
                Some(trait_ref) if implementation.section => {
                    sections.insert(
                        (module.module_path.clone(), trait_ref.written(), target),
                        WrittenSection {
                            span: implementation.span,
                            trait_written: trait_ref.written(),
                            bodies: implementation
                                .methods
                                .iter()
                                .filter(|method| method.body.is_some())
                                .map(|method| method.name.clone())
                                .collect(),
                        },
                    );
                }
                None => {
                    blocks.entry(target).or_insert(implementation.span);
                }
                Some(_) => {}
            }
        }
        Self {
            parsed,
            source: module.source.clone(),
            sections,
            blocks,
        }
    }
}

/// R0027 at a `.sr` section the `.srd` doesn't declare, with a repair that
/// adds `when Trait;` to the `.srd` block for the type, when it has one.
fn missing_section(
    written: &Written,
    other: &Written,
    key: &SectionKey,
    section: &WrittenSection,
) -> Diagnostic {
    let mut diagnostic = Diagnostic::error(
        "R0027",
        format!(
            "`when {}` has bodies in `{}` but is not declared in `{}`; add it to the type's block there",
            section.trait_written,
            written.source.path(),
            other.source.path()
        ),
        written.source.range(section.span),
    );
    if let Some(block) = other.blocks.get(&key.2) {
        let close = block.end.saturating_sub(1);
        diagnostic.repairs.push(Repair {
            label: format!(
                "add `when {};` to `{}`",
                section.trait_written,
                other.source.path()
            ),
            certainty: RepairCertainty::Proven,
            edits: vec![TextEdit {
                range: other.source.range(Span {
                    start: close,
                    end: close,
                }),
                replacement: format!("  when {};\n", section.trait_written),
            }],
        });
    }
    diagnostic
}

/// W0007 at a signature that repeats the one the trait gives, with a repair
/// that removes it.
fn repeated_signature(
    source: &SourceFile,
    signature: &Function,
    trait_ref: &TypeExpression,
) -> Diagnostic {
    // The signature with its attributes: `@effects(…)` goes with it.
    let start = signature
        .effects
        .as_ref()
        .map_or(signature.span.start, |effects| effects.span.start)
        .min(signature.attribute_start)
        .min(signature.span.start);
    let range = source.range(Span {
        start,
        end: signature.span.end,
    });
    let mut diagnostic = Diagnostic::error(
        "W0007",
        format!(
            "`{}` is the signature `{}` gives; leave it out",
            signature.name,
            trait_ref.written()
        ),
        range.clone(),
    );
    diagnostic.severity = Severity::Warning;
    diagnostic.repairs.push(Repair {
        label: "remove the signature".to_owned(),
        certainty: RepairCertainty::Proven,
        edits: vec![TextEdit {
            range,
            replacement: String::new(),
        }],
    });
    diagnostic
}

/// The trait a section names: by its path, or by its name in the section's
/// module, then among the module's imports, then in any schema module of
/// the package, where traits are global (06 §15.12), then in the prelude.
/// The prelude sees only its own.
fn find_trait<'t>(
    traits: &'t BTreeMap<(Vec<String>, String), TraitDeclaration>,
    module_path: &[String],
    imports: &[ImportDeclaration],
    trait_ref: &TypeExpression,
) -> Option<&'t TraitDeclaration> {
    let (name, qualifier) = trait_ref.path.split_last()?;
    if !qualifier.is_empty() {
        return traits.get(&(qualifier.to_vec(), name.clone()));
    }
    if let Some(found) = traits.get(&(module_path.to_vec(), name.clone())) {
        return Some(found);
    }
    for import in imports {
        for item in &import.items {
            if item.alias.as_ref().unwrap_or(&item.name) == name {
                return traits.get(&(import.module.clone(), item.name.clone()));
            }
        }
    }
    let prelude = vec![PRELUDE_MODULE.to_owned()];
    if module_path != prelude.as_slice() {
        if let Some((_, found)) = traits
            .iter()
            .find(|((module, trait_name), _)| trait_name == name && *module != prelude)
        {
            return Some(found);
        }
    }
    traits.get(&(prelude, name.clone()))
}

/// A trait method's signature with the trait's type parameters replaced by
/// the section's arguments.
fn substituted_function(method: &Function, arguments: &BTreeMap<&str, TypeExpression>) -> Function {
    let mut function = method.clone();
    function.body = None;
    for parameter in &mut function.parameters {
        if let Some(ty) = &mut parameter.ty {
            substitute(ty, arguments);
        }
    }
    if let Some(result) = &mut function.result {
        substitute(result, arguments);
    }
    for parameter in &mut function.type_parameters {
        parameter
            .bounds
            .iter_mut()
            .for_each(|bound| substitute(bound, arguments));
    }
    for predicate in &mut function.where_clause {
        substitute(&mut predicate.ty, arguments);
        predicate
            .bounds
            .iter_mut()
            .for_each(|bound| substitute(bound, arguments));
    }
    function
}

fn substitute(ty: &mut TypeExpression, arguments: &BTreeMap<&str, TypeExpression>) {
    if let [name] = ty.path.as_slice() {
        if ty.arguments.is_empty() {
            if let Some(argument) = arguments.get(name.as_str()) {
                let mut references = ty.references.clone();
                references.extend(argument.references.iter().copied());
                *ty = TypeExpression {
                    references,
                    ..argument.clone()
                };
                return;
            }
        }
    }
    ty.arguments
        .iter_mut()
        .for_each(|argument| substitute(argument, arguments));
    ty.associated
        .iter_mut()
        .for_each(|argument| substitute(&mut argument.ty, arguments));
    if let Some(callable) = &mut ty.callable {
        callable
            .parameters
            .iter_mut()
            .for_each(|parameter| substitute(parameter, arguments));
        substitute(&mut callable.result, arguments);
    }
}

/// Whether a written signature says what the trait's does: the same
/// parameters (names, modes and types), result and no type parameters.
fn same_signature(written: &Function, from_trait: &Function) -> bool {
    written.parameters.len() == from_trait.parameters.len()
        && written.type_parameters.is_empty()
        && from_trait.type_parameters.is_empty()
        && written.where_clause.is_empty()
        && from_trait.where_clause.is_empty()
        && written
            .parameters
            .iter()
            .zip(&from_trait.parameters)
            .all(|(written, from_trait)| {
                written.name == from_trait.name
                    && written.mode == from_trait.mode
                    && same_type(&parameter_type(written), &parameter_type(from_trait))
            })
        && same_type(&written.result, &from_trait.result)
}

/// The signature a section derives: every node renumbered in the schema's
/// module and spanning `anchor`.
fn derived(from_trait: &Function, anchor: Span, copies: &mut Copies) -> Function {
    let mut fresh = || {
        let id = NodeId(copies.next);
        copies.next += 1;
        id
    };
    let id = fresh();
    let type_parameters: Vec<(NodeId, &TypeParameter)> = from_trait
        .type_parameters
        .iter()
        .map(|parameter| (fresh(), parameter))
        .collect();
    let parameters: Vec<(NodeId, &Parameter)> = from_trait
        .parameters
        .iter()
        .map(|parameter| (fresh(), parameter))
        .collect();
    Function {
        id,
        recursive: false,
        name: from_trait.name.clone(),
        type_parameters: type_parameters
            .into_iter()
            .map(|(id, parameter)| TypeParameter {
                id,
                name: parameter.name.clone(),
                bounds: parameter
                    .bounds
                    .iter()
                    .map(|bound| anchored(bound, anchor, copies))
                    .collect(),
                default: parameter
                    .default
                    .as_ref()
                    .map(|default| anchored(default, anchor, copies)),
                span: anchor,
            })
            .collect(),
        parameters: parameters
            .into_iter()
            .map(|(id, parameter)| Parameter {
                id,
                name: parameter.name.clone(),
                ty: parameter.ty.as_ref().map(|ty| anchored(ty, anchor, copies)),
                mode: parameter.mode,
                mutable: parameter.mutable,
                span: anchor,
            })
            .collect(),
        result: from_trait
            .result
            .as_ref()
            .map(|result| anchored(result, anchor, copies)),
        where_clause: from_trait
            .where_clause
            .iter()
            .map(|predicate| WherePredicate {
                ty: anchored(&predicate.ty, anchor, copies),
                bounds: predicate
                    .bounds
                    .iter()
                    .map(|bound| anchored(bound, anchor, copies))
                    .collect(),
                span: anchor,
            })
            .collect(),
        body: None,
        effects: None,
        attribute_start: anchor.start,
        signature: None,
        test: None,
        span: anchor,
    }
}
