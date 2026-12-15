//! `symbol.inspect` with `examples` (04 §11.03.08, 05 §13.04): a usage
//! example built from a symbol's signature and checked by the compiler,
//! the mistakes a call can make, and the symbols next to it in the graph.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::graph::{project_sites, GraphNode};
use crate::diagnostic::Severity;
use crate::driver::CheckedProject;
use crate::project::{ModuleKind, ModuleSource};
use crate::resolver::{SymbolKey, SymbolKind};
use crate::semantic::{
    ParameterModeName, PayloadKind, SymbolInfo, SymbolRef, TypeArgument, TypeDefinitionKind,
    TypeExpr,
};

/// What `symbol.inspect` gives with `examples` (1.40.0).
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UsageInfo {
    /// Statements that call the symbol, checked by the compiler.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub example: Option<String>,
    /// Why there is no example, when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The catalog entries of the rules a call to the symbol can break.
    pub mistakes: Vec<MistakeInfo>,
    /// The symbols the symbol uses and the symbols that use it.
    pub related: Vec<SymbolRef>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MistakeInfo {
    pub code: String,
    pub rule: String,
    pub summary: String,
}

/// A generic type parameter becomes this type in an example.
const STAND_IN: &str = "i32";

/// The usage of each of `symbols`, in order. The examples are checked
/// together, in one check of the project with each example in a
/// function of its own.
pub(super) fn usages(checked: &CheckedProject, symbols: &[&SymbolInfo]) -> Vec<UsageInfo> {
    let sites = project_sites(checked);
    let mut usages: Vec<UsageInfo> = symbols
        .iter()
        .map(|info| UsageInfo {
            mistakes: mistakes(info),
            related: related(&sites, &info.symbol),
            ..UsageInfo::default()
        })
        .collect();
    let mut pending = Vec::new();
    for (index, info) in symbols.iter().enumerate() {
        match example(checked, info) {
            Ok(body) => pending.push(Pending {
                index,
                module: info.symbol.module.clone(),
                body,
            }),
            Err(reason) => usages[index].reason = Some(reason),
        }
    }
    let mut found = verdicts(checked, &pending);
    if found.is_none() {
        // An error outside every example: check each on its own.
        found = Some(
            pending
                .iter()
                .map(|example| {
                    verdicts(checked, std::slice::from_ref(example))
                        .map_or_else(|| Err(outside_error()), |mut one| one.remove(0))
                })
                .collect(),
        );
    }
    for (example, verdict) in pending.into_iter().zip(found.unwrap_or_default()) {
        match verdict {
            Ok(()) => usages[example.index].example = Some(example.body),
            Err(reason) => usages[example.index].reason = Some(reason),
        }
    }
    usages
}

fn outside_error() -> String {
    "the example gives an error outside its own code".to_owned()
}

/// The rules a call can break, by the signature's parts.
fn mistakes(info: &SymbolInfo) -> Vec<MistakeInfo> {
    let mut codes = Vec::new();
    if let Some(signature) = &info.signature {
        if !signature.parameters.is_empty() {
            codes.extend(["T0005", "T0002"]);
        }
        let mode = |wanted| {
            signature
                .parameters
                .iter()
                .any(|parameter| parameter.mode == Some(wanted))
        };
        if mode(ParameterModeName::Mut) {
            codes.extend(["T0083", "T0013", "O0004"]);
        }
        if mode(ParameterModeName::Move) {
            codes.extend(["T0083", "O0001"]);
        }
    }
    if !info.constraints.is_empty() {
        codes.push("T0037");
    }
    if info.effects.status == crate::semantic::EffectStatus::Known && !info.effects.names.is_empty()
    {
        codes.push("O0016");
    }
    let mut seen = BTreeSet::new();
    codes
        .into_iter()
        .filter(|code| seen.insert(*code))
        .filter_map(crate::diagnostic::explain_diagnostic_code)
        .map(|entry| MistakeInfo {
            code: entry.code,
            rule: entry.rule,
            summary: entry.summary,
        })
        .collect()
}

/// The symbols an edge joins to `symbol`, either way, sorted.
fn related(sites: &[super::graph::Site], symbol: &SymbolRef) -> Vec<SymbolRef> {
    let mut related = BTreeMap::new();
    for site in sites {
        let other = match (&site.from, &site.to) {
            (GraphNode::Symbol { symbol: from }, GraphNode::Symbol { symbol: to })
                if from == symbol =>
            {
                to
            }
            (GraphNode::Symbol { symbol: from }, GraphNode::Symbol { symbol: to })
                if to == symbol =>
            {
                from
            }
            _ => continue,
        };
        if other != symbol {
            related.insert(
                (other.module.clone(), other.name.clone(), other.kind),
                other.clone(),
            );
        }
    }
    related.into_values().collect()
}

/// The example's statements, or why none can be written.
fn example(checked: &CheckedProject, info: &SymbolInfo) -> Result<String, String> {
    let signature = info
        .signature
        .as_ref()
        .ok_or_else(|| "the symbol is not a function".to_owned())?;
    let values = Values { checked };
    let substitutions = substitutions(info);
    let key = SymbolKey {
        module: Vec::new(),
        name: info.symbol.name.clone(),
        kind: SymbolKind::Method,
    };
    let owner = key
        .split_member()
        .filter(|_| info.symbol.kind == crate::semantic::SemanticSymbolKind::Method);
    let callee = owner.map_or(info.symbol.name.as_str(), |(_, method)| method);
    let mut taken: BTreeSet<String> = [callee.to_owned()].into();
    if let Some((owner, _)) = owner {
        taken.insert(owner.to_owned());
    }
    let mut lines = Vec::new();
    let mut arguments = Vec::new();
    let mut receiver = None;
    let module_path: Vec<String> = info.symbol.module.split(':').map(str::to_owned).collect();
    let resolved_key = SymbolKey {
        module: module_path,
        name: info.symbol.name.clone(),
        kind: SymbolKind::Method,
    };
    let receiver_mode = owner
        .and_then(|_| crate::semantic::function_for_symbol(&checked.resolved, &resolved_key))
        .and_then(crate::ast::Function::declared_receiver);
    if let Some((owner, _)) = owner.filter(|_| info.symbol.module == crate::project::PRELUDE_MODULE)
    {
        if is_private(owner) {
            return Err(format!(
                "a method of `{owner}`, which belongs to the standard library"
            ));
        }
    }
    if let (Some((owner, _)), Some(mode)) = (owner, receiver_mode) {
        let ty = stand_in(
            &values.owner_type(&info.symbol.module, owner),
            &substitutions,
        );
        let wanted = if matches!(ty, TypeExpr::Primitive { .. }) {
            "value"
        } else {
            owner
        };
        let name = local_name(wanted, &mut taken);
        let value = values.value(&ty, &info.symbol.module, 0)?;
        let writable = mode == crate::ast::ReceiverMode::Mutable;
        lines.push(format!(
            "let {}{name}{} = {value};",
            if writable { "mut " } else { "" },
            values.annotation(&ty, &info.symbol.module)
        ));
        receiver = Some(name);
    }
    for parameter in &signature.parameters {
        let ty = local_type(stand_in(
            &values.complete(&parameter.r#type),
            &substitutions,
        ));
        let name = local_name(&parameter.name, &mut taken);
        let value = values.value(&ty, &info.symbol.module, 0)?;
        let writable = parameter.mode == Some(ParameterModeName::Mut);
        lines.push(format!(
            "let {}{name}{} = {value};",
            if writable { "mut " } else { "" },
            values.annotation(&ty, &info.symbol.module)
        ));
        arguments.push(match parameter.mode {
            Some(ParameterModeName::Mut) => format!("mut {name}"),
            Some(ParameterModeName::Move) if !values.is_copy(&ty) => format!("move {name}"),
            _ => name,
        });
    }
    let arguments = arguments.join(", ");
    let call = match (owner, receiver) {
        (Some(_), Some(receiver)) => format!("{receiver}.{callee}({arguments})"),
        (Some((owner, _)), None) => format!("{owner}.{callee}({arguments})"),
        (None, _) => format!("{callee}({arguments})"),
    };
    let result = stand_in(&values.complete(&signature.result), &substitutions);
    if matches!(&result, TypeExpr::Primitive { name } if name == "unit")
        || matches!(&result, TypeExpr::Tuple { elements } if elements.is_empty())
    {
        lines.push(format!("{call};"));
    } else {
        let name = local_name("result", &mut taken);
        let annotation = values.annotation(&result, &info.symbol.module);
        lines.push(format!("let {name}{annotation} = {call};"));
    }
    Ok(lines.join("\n"))
}

/// The type of the local an example passes for a parameter of type `ty`:
/// a `Vec` for a slice, which the call views.
fn local_type(ty: TypeExpr) -> TypeExpr {
    match ty {
        TypeExpr::Reference { mutable, target } => match local_type(*target) {
            vec @ TypeExpr::Named { .. } if is_vec(&vec) => vec,
            target => TypeExpr::Reference {
                mutable,
                target: Box::new(target),
            },
        },
        TypeExpr::Named {
            module,
            name,
            mut arguments,
        } if module == crate::project::PRELUDE_MODULE && name == "Slice" => {
            arguments.truncate(1);
            TypeExpr::Named {
                module,
                name: "Vec".to_owned(),
                arguments,
            }
        }
        other => other,
    }
}

fn is_vec(ty: &TypeExpr) -> bool {
    matches!(ty, TypeExpr::Named { module, name, .. } if module == crate::project::PRELUDE_MODULE && name == "Vec")
}

fn is_private(name: &str) -> bool {
    crate::project::PRIVATE_TYPES.contains(&name)
}

fn is_str(ty: &TypeExpr) -> bool {
    match ty {
        TypeExpr::Primitive { name } => name == "str",
        TypeExpr::Reference { target, .. } => is_str(target),
        _ => false,
    }
}

/// `wanted`, or `wanted` with a number when another local has the name.
fn local_name(wanted: &str, taken: &mut BTreeSet<String>) -> String {
    let mut base = wanted.to_owned();
    if let Some(first) = base.get(..1) {
        let lower = first.to_lowercase();
        base.replace_range(..1, &lower);
    }
    let mut name = base.clone();
    let mut number = 2;
    while taken.contains(&name) || crate::lexer::is_reserved_word(&name) {
        name = format!("{base}{number}");
        number += 1;
    }
    taken.insert(name.clone());
    name
}

/// What each of `info`'s type parameters becomes in an example: a
/// lambda for an `Fn` bound, `f64` for `Float`, `Global` for
/// `Allocator`, and the stand-in type otherwise.
fn substitutions(info: &SymbolInfo) -> BTreeMap<String, TypeExpr> {
    let mut found = BTreeMap::new();
    for constraint in &info.constraints {
        let Some((name, bound)) = constraint.split_once(": ") else {
            continue;
        };
        let bound = bound.trim();
        let ty = if let Some(rest) = bound.strip_prefix("Fn(") {
            let Some(close) = closing_paren(rest) else {
                continue;
            };
            let inside = rest[..close].trim();
            let count = if inside.is_empty() {
                0
            } else {
                top_level_commas(inside) + 1
            };
            let result = rest[close + 1..]
                .trim()
                .strip_prefix("->")
                .map_or("unit", str::trim);
            let result = match result {
                "unit" => TypeExpr::Primitive {
                    name: "unit".to_owned(),
                },
                _ if primitive_value(result).is_some() => TypeExpr::Primitive {
                    name: result.to_owned(),
                },
                _ if result.chars().all(char::is_alphanumeric) => TypeExpr::Parameter {
                    name: result.to_owned(),
                },
                _ => continue,
            };
            TypeExpr::Function {
                parameters: vec![
                    TypeExpr::Primitive {
                        name: STAND_IN.to_owned()
                    };
                    count
                ],
                result: Box::new(result),
            }
        } else if bound == "Float" {
            TypeExpr::Primitive {
                name: "f64".to_owned(),
            }
        } else if bound == "Integer" || bound == "Number" {
            TypeExpr::Primitive {
                name: "i64".to_owned(),
            }
        } else if bound == "Allocator" {
            TypeExpr::Named {
                module: crate::project::PRELUDE_MODULE.to_owned(),
                name: "Global".to_owned(),
                arguments: Vec::new(),
            }
        } else {
            continue;
        };
        found.insert(name.to_owned(), ty);
    }
    found
}

/// The index of the `)` that closes a list whose `(` came before `text`.
fn closing_paren(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (index, character) in text.char_indices() {
        match character {
            '(' | '<' => depth += 1,
            ')' if depth == 0 => return Some(index),
            ')' | '>' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    None
}

fn top_level_commas(text: &str) -> usize {
    let mut depth = 0usize;
    let mut commas = 0;
    for character in text.chars() {
        match character {
            '(' | '<' => depth += 1,
            ')' | '>' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => commas += 1,
            _ => {}
        }
    }
    commas
}

/// `ty` with each type parameter replaced as `substitutions` says, or by
/// the stand-in type.
fn stand_in(ty: &TypeExpr, substitutions: &BTreeMap<String, TypeExpr>) -> TypeExpr {
    let all = |types: &[TypeExpr]| {
        types
            .iter()
            .map(|ty| stand_in(ty, substitutions))
            .collect::<Vec<_>>()
    };
    let arguments = |arguments: &[TypeArgument]| {
        arguments
            .iter()
            .map(|argument| match argument {
                TypeArgument::Type(ty) => TypeArgument::Type(stand_in(ty, substitutions)),
                other => other.clone(),
            })
            .collect()
    };
    match ty {
        TypeExpr::Parameter { name } => match substitutions.get(name) {
            // A parameter an `Fn` result names is replaced in turn; no
            // bound names its own parameter.
            Some(found) => {
                let mut rest = substitutions.clone();
                rest.remove(name);
                stand_in(found, &rest)
            }
            None => TypeExpr::Primitive {
                name: STAND_IN.to_owned(),
            },
        },
        TypeExpr::Named {
            module,
            name,
            arguments: named,
        } => TypeExpr::Named {
            module: module.clone(),
            name: name.clone(),
            arguments: arguments(named),
        },
        TypeExpr::Reference { mutable, target } => TypeExpr::Reference {
            mutable: *mutable,
            target: Box::new(stand_in(target, substitutions)),
        },
        TypeExpr::Tuple { elements } => TypeExpr::Tuple {
            elements: all(elements),
        },
        TypeExpr::Function { parameters, result } => TypeExpr::Function {
            parameters: all(parameters),
            result: Box::new(stand_in(result, substitutions)),
        },
        other => other.clone(),
    }
}

struct Values<'c> {
    checked: &'c CheckedProject,
}

impl Values<'_> {
    fn type_info(&self, module: &str, name: &str) -> Option<&crate::semantic::TypeInfo> {
        self.checked
            .model
            .types
            .iter()
            .find(|info| info.r#type.module == module && info.r#type.name == name)
    }

    /// The type that owns a method, with the stand-in for each of its
    /// type parameters.
    fn owner_type(&self, module: &str, owner: &str) -> TypeExpr {
        if module == "builtin" {
            return TypeExpr::Primitive {
                name: owner.to_owned(),
            };
        }
        let arguments = self
            .type_info(module, owner)
            .map(|info| {
                info.type_parameters
                    .iter()
                    .map(|name| TypeArgument::Type(TypeExpr::Parameter { name: name.clone() }))
                    .collect()
            })
            .unwrap_or_default();
        self.complete(&TypeExpr::Named {
            module: module.to_owned(),
            name: owner.to_owned(),
            arguments,
        })
    }

    /// `ty` with a type's default in place of each argument left out or
    /// still a parameter, where the type's declaration gives one:
    /// `Vec<T>` is `Vec<T, Global>`.
    fn complete(&self, ty: &TypeExpr) -> TypeExpr {
        match ty {
            TypeExpr::Named {
                module,
                name,
                arguments,
            } => {
                let mut arguments: Vec<TypeArgument> = arguments
                    .iter()
                    .map(|argument| match argument {
                        TypeArgument::Type(ty) => TypeArgument::Type(self.complete(ty)),
                        other => other.clone(),
                    })
                    .collect();
                let declared = self.declared_parameters(module, name);
                for (index, parameter) in declared.iter().enumerate() {
                    if index >= arguments.len() {
                        arguments.push(TypeArgument::Type(TypeExpr::Parameter {
                            name: parameter.name.clone(),
                        }));
                    }
                    if let (Some(default), TypeArgument::Type(TypeExpr::Parameter { .. })) =
                        (&parameter.default, &arguments[index])
                    {
                        arguments[index] = TypeArgument::Type(TypeExpr::Named {
                            module: module.clone(),
                            name: default.written(),
                            arguments: Vec::new(),
                        });
                    }
                }
                // A trailing argument that is the type's default is left
                // out, as source writes it: `Vec<u8>`.
                while let (
                    Some(TypeArgument::Type(TypeExpr::Named { name: last, .. })),
                    Some(parameter),
                ) = (
                    arguments.last(),
                    declared.get(arguments.len().wrapping_sub(1)),
                ) {
                    if parameter
                        .default
                        .as_ref()
                        .map(crate::ast::TypeExpression::written)
                        .as_ref()
                        != Some(last)
                    {
                        break;
                    }
                    arguments.pop();
                }
                TypeExpr::Named {
                    module: module.clone(),
                    name: name.clone(),
                    arguments,
                }
            }
            TypeExpr::Reference { mutable, target } => TypeExpr::Reference {
                mutable: *mutable,
                target: Box::new(self.complete(target)),
            },
            TypeExpr::Tuple { elements } => TypeExpr::Tuple {
                elements: elements.iter().map(|ty| self.complete(ty)).collect(),
            },
            other => other.clone(),
        }
    }

    fn declared_parameters(&self, module: &str, name: &str) -> &[crate::ast::TypeParameter] {
        for resolved in &self.checked.resolved.modules {
            if resolved.module_path.join(":") != module {
                continue;
            }
            for declaration in &resolved.ast.declarations {
                if let crate::ast::DeclarationKind::Type(declared) = &declaration.kind {
                    if declared.name == name {
                        return &declared.type_parameters;
                    }
                }
            }
        }
        &[]
    }

    /// `: T` for a local of type `ty`, or nothing when the example can't
    /// name the type or a `str` literal needs none.
    fn annotation(&self, ty: &TypeExpr, home: &str) -> String {
        self.source_type(ty, home)
            .filter(|_| !is_str(ty))
            .map(|text| format!(": {text}"))
            .unwrap_or_default()
    }

    fn is_copy(&self, ty: &TypeExpr) -> bool {
        match ty {
            TypeExpr::Primitive { name } => name != "str",
            TypeExpr::Tuple { elements } => elements.iter().all(|ty| self.is_copy(ty)),
            TypeExpr::Named { module, name, .. } => {
                self.type_info(module, name).is_some_and(|info| {
                    info.traits.iter().any(
                        |trait_| matches!(trait_, TypeExpr::Named { name, .. } if name == "Copy"),
                    )
                })
            }
            _ => false,
        }
    }

    /// A value of `ty` written as source, or why there is none.
    fn value(&self, ty: &TypeExpr, home: &str, depth: u8) -> Result<String, String> {
        let none = || {
            Err(format!(
                "no example value for the type `{}`",
                crate::semantic::type_expr_text(ty)
            ))
        };
        if depth > 3 {
            return none();
        }
        match ty {
            TypeExpr::Primitive { name } => primitive_value(name).ok_or(()).or_else(|()| none()),
            TypeExpr::Reference { target, .. } => self.value(target, home, depth + 1),
            TypeExpr::Tuple { elements } => Ok(format!(
                "({})",
                elements
                    .iter()
                    .map(|ty| self.value(ty, home, depth + 1))
                    .collect::<Result<Vec<_>, _>>()?
                    .join(", ")
            )),
            TypeExpr::Function { parameters, result } => {
                let names = (0..parameters.len())
                    .map(|index| format!("p{index}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let body = if matches!(&**result, TypeExpr::Primitive { name } if name == "unit") {
                    "{ }".to_owned()
                } else {
                    format!("{{ return {}; }}", self.value(result, home, depth + 1)?)
                };
                Ok(format!("({names}) => {body}"))
            }
            TypeExpr::Named {
                module,
                name,
                arguments,
            } => {
                if module == crate::project::PRELUDE_MODULE {
                    match name.as_str() {
                        "String" => return Ok("String.from(\"text\")".to_owned()),
                        "Vec" => return Ok("Vec.new()".to_owned()),
                        "Option" => return Ok("Option.None".to_owned()),
                        "Array" => {
                            if let [TypeArgument::Type(element), TypeArgument::IntegerConstant { integer_constant }] =
                                arguments.as_slice()
                            {
                                let length: usize = integer_constant.parse().unwrap_or(usize::MAX);
                                if length <= 32 {
                                    let element = self.value(element, home, depth + 1)?;
                                    return Ok(format!("[{}]", vec![element; length].join(", ")));
                                }
                            }
                            return none();
                        }
                        "Result" => {
                            if let Some(TypeArgument::Type(ok)) = arguments.first() {
                                let ok = self.value(ok, home, depth + 1)?;
                                return Ok(format!("Result.Ok({ok})"));
                            }
                        }
                        _ => {}
                    }
                }
                if module == crate::project::PRELUDE_MODULE
                    && matches!(name.as_str(), "Pointer" | "PointerMut")
                {
                    return Err(format!("`{name}` is made only in unsafe code"));
                }
                if module == crate::project::PRELUDE_MODULE && is_private(name) {
                    return Err(format!("`{name}` belongs to the standard library"));
                }
                if let Some(made) = self.constructor(module, name, home, depth)? {
                    return Ok(made);
                }
                let Some(info) = self.type_info(module, name) else {
                    return none();
                };
                let qualified = module == home || module == crate::project::PRELUDE_MODULE;
                match info.kind {
                    TypeDefinitionKind::Record if qualified && !info.fields.is_empty() => {
                        // A field of type `T` takes the type's argument for `T`.
                        let given: BTreeMap<String, TypeExpr> = info
                            .type_parameters
                            .iter()
                            .zip(arguments)
                            .filter_map(|(parameter, argument)| match argument {
                                TypeArgument::Type(ty) => Some((parameter.clone(), ty.clone())),
                                _ => None,
                            })
                            .collect();
                        let mut fields = Vec::new();
                        for field in &info.fields {
                            let Some(ty) = &field.r#type else {
                                return none();
                            };
                            let value = self.value(&stand_in(ty, &given), home, depth + 1)?;
                            fields.push(format!("{}: {value};", field.name));
                        }
                        Ok(format!("{name} {{ {} }}", fields.join(" ")))
                    }
                    TypeDefinitionKind::Union if qualified => {
                        if let Some(variant) = info
                            .variants
                            .iter()
                            .find(|variant| variant.payload_kind == PayloadKind::Unit)
                        {
                            return Ok(format!("{name}.{}", variant.name));
                        }
                        // A variant with fields, each given a value.
                        for variant in &info.variants {
                            if !matches!(
                                variant.payload_kind,
                                PayloadKind::Record | PayloadKind::Struct
                            ) || variant.fields.is_empty()
                            {
                                continue;
                            }
                            let fields = variant
                                .fields
                                .iter()
                                .map(|field| match &field.r#type {
                                    Some(ty) => self
                                        .value(ty, home, depth + 1)
                                        .map(|value| format!("{}: {value};", field.name)),
                                    None => none(),
                                })
                                .collect::<Result<Vec<_>, _>>();
                            if let Ok(fields) = fields {
                                return Ok(format!(
                                    "{name}.{} {{ {} }}",
                                    variant.name,
                                    fields.join(" ")
                                ));
                            }
                        }
                        none()
                    }
                    _ => none(),
                }
            }
            _ => none(),
        }
    }

    /// A call that makes a value of the type `module:name`, so an example
    /// needs no field the type keeps private: `Type.new(…)`, else the first
    /// function of the type with no receiver that gives the type, else the
    /// first that gives an `Option` of it, unwrapped.
    fn constructor(
        &self,
        module: &str,
        name: &str,
        home: &str,
        depth: u8,
    ) -> Result<Option<String>, String> {
        let prefix = SymbolKey::member_name(name, "");
        let functions: Vec<&SymbolInfo> = self
            .checked
            .model
            .symbols
            .iter()
            .filter(|info| {
                info.symbol.module == module
                    && info.symbol.kind == crate::semantic::SemanticSymbolKind::Method
                    && info.symbol.name.starts_with(&prefix)
            })
            .collect();
        let new = SymbolKey::member_name(name, "new");
        if let Some(info) = functions.iter().find(|info| info.symbol.name == new) {
            return self.call(info, home, depth);
        }
        for unwrap in [false, true] {
            for info in &functions {
                let Some(signature) = &info.signature else {
                    continue;
                };
                let gives = |ty: &TypeExpr| matches!(ty, TypeExpr::Named { module: m, name: n, .. } if m == module && n == name);
                let fits = if unwrap {
                    matches!(&signature.result, TypeExpr::Named { module: m, name: n, arguments }
                        if m == crate::project::PRELUDE_MODULE && n == "Option"
                            && matches!(arguments.first(), Some(TypeArgument::Type(ty)) if gives(ty)))
                } else {
                    gives(&signature.result)
                };
                if !fits || self.has_receiver(info) {
                    continue;
                }
                if let Ok(Some(call)) = self.call(info, home, depth) {
                    return Ok(Some(if unwrap {
                        format!("{call} |> Option.unwrap()")
                    } else {
                        call
                    }));
                }
            }
        }
        Ok(None)
    }

    /// Whether the method `info` takes a receiver.
    fn has_receiver(&self, info: &SymbolInfo) -> bool {
        let key = SymbolKey {
            module: info.symbol.module.split(':').map(str::to_owned).collect(),
            name: info.symbol.name.clone(),
            kind: SymbolKind::Method,
        };
        crate::semantic::function_for_symbol(&self.checked.resolved, &key)
            .is_none_or(|function| function.declared_receiver().is_some())
    }

    /// `Type.function(…)` with a value for each parameter, or `None` when a
    /// parameter is `mut`.
    fn call(&self, info: &SymbolInfo, home: &str, depth: u8) -> Result<Option<String>, String> {
        let Some(signature) = &info.signature else {
            return Ok(None);
        };
        let substitutions = substitutions(info);
        let mut arguments = Vec::new();
        for parameter in &signature.parameters {
            if parameter.mode == Some(ParameterModeName::Mut) {
                return Ok(None);
            }
            let ty = stand_in(&self.complete(&parameter.r#type), &substitutions);
            arguments.push(self.value(&ty, home, depth + 1)?);
        }
        Ok(Some(format!(
            "{}({})",
            info.symbol.name,
            arguments.join(", ")
        )))
    }

    /// `ty` as source, when the example's module can name it.
    fn source_type(&self, ty: &TypeExpr, home: &str) -> Option<String> {
        let list = |types: &[TypeExpr]| {
            types
                .iter()
                .map(|ty| self.source_type(ty, home))
                .collect::<Option<Vec<_>>>()
                .map(|types| types.join(", "))
        };
        match ty {
            TypeExpr::Primitive { name } => Some(name.clone()),
            TypeExpr::Named {
                module,
                name,
                arguments,
            } => {
                if module != home && module != crate::project::PRELUDE_MODULE {
                    return None;
                }
                let arguments = arguments
                    .iter()
                    .map(|argument| match argument {
                        TypeArgument::Type(ty) => self.source_type(ty, home),
                        TypeArgument::IntegerConstant { integer_constant } => {
                            Some(integer_constant.clone())
                        }
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some(if arguments.is_empty() {
                    name.clone()
                } else {
                    format!("{name}<{}>", arguments.join(", "))
                })
            }
            TypeExpr::Tuple { elements } => Some(format!("({})", list(elements)?)),
            _ => None,
        }
    }
}

fn primitive_value(name: &str) -> Option<String> {
    let integer = |rest: &str| rest == "size" || rest.parse::<u32>().is_ok();
    Some(match name {
        "bool" => "false".to_owned(),
        "char" => "'a'".to_owned(),
        "str" => "\"text\"".to_owned(),
        "unit" => "()".to_owned(),
        _ if name
            .strip_prefix('f')
            .is_some_and(|rest| rest.parse::<u32>().is_ok()) =>
        {
            "0.0".to_owned()
        }
        _ if name
            .strip_prefix('i')
            .or_else(|| name.strip_prefix('u'))
            .is_some_and(integer) =>
        {
            "0".to_owned()
        }
        _ => return None,
    })
}

/// Each example's verdict, or `None` when an error lands outside them all.
fn verdicts(checked: &CheckedProject, examples: &[Pending]) -> Option<Vec<Result<(), String>>> {
    if examples.is_empty() {
        return Some(Vec::new());
    }
    let mut project = checked.project.clone();
    let fresh = fresh_path(&project);
    let mut texts: BTreeMap<String, String> = BTreeMap::new();
    let mut regions = Vec::new();
    for (number, example) in examples.iter().enumerate() {
        // An example goes into the code module of its symbol's module, or
        // into a module of its own for a symbol with none (the prelude's).
        let path = project
            .modules
            .iter()
            .find(|source| {
                source.kind == ModuleKind::Code
                    && !source.source_path.starts_with('<')
                    && source.module_path.join(":") == example.module
            })
            .map_or_else(|| fresh.clone(), |source| source.source_path.clone());
        let text = texts.entry(path.clone()).or_insert_with(|| {
            project
                .modules
                .iter()
                .find(|source| source.source_path == path)
                .map(|source| source.source.text().to_owned())
                .unwrap_or_default()
        });
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        let start = text.len();
        text.push_str(&format!("\nlet usageExample{number}() {{\n"));
        for line in example.body.lines() {
            text.push_str("  ");
            text.push_str(line);
            text.push('\n');
        }
        text.push_str("}\n");
        regions.push((path, start, text.len()));
    }
    for (path, text) in &texts {
        let source = ModuleSource::new(path, text.clone()).ok()?;
        match project
            .modules
            .iter_mut()
            .find(|module| &module.source_path == path)
        {
            Some(module) => *module = source,
            None => project.modules.push(source),
        }
    }
    let before: BTreeSet<_> = errors(checked).collect();
    let after = crate::driver::check_project(project);
    let mut verdicts = vec![Ok(()); examples.len()];
    for diagnostic in errors(&after) {
        let (path, start) = &diagnostic.2;
        let inside = regions.iter().position(|(region, from, to)| {
            region == path && (*from..*to).contains(&(*start as usize))
        });
        match inside {
            Some(number) => {
                if verdicts[number].is_ok() {
                    verdicts[number] = Err(format!(
                        "the example doesn't check: {} {}",
                        diagnostic.0, diagnostic.1
                    ));
                }
            }
            None if before.contains(&diagnostic) => {}
            None => return None,
        }
    }
    Some(verdicts)
}

struct Pending {
    index: usize,
    module: String,
    body: String,
}

type ErrorKey = (String, String, (String, u32));

fn errors(checked: &CheckedProject) -> impl Iterator<Item = ErrorKey> + '_ {
    checked
        .model
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .map(|diagnostic| {
            (
                diagnostic.code.clone(),
                diagnostic.message.clone(),
                (
                    diagnostic.primary.path.clone(),
                    diagnostic.primary.start_byte,
                ),
            )
        })
}

/// A code module path no file of the project has.
fn fresh_path(project: &crate::project::Project) -> String {
    let mut number = 0;
    loop {
        let path = if number == 0 {
            "src/usageexamples.sr".to_owned()
        } else {
            format!("src/usageexamples{number}.sr")
        };
        if !project
            .modules
            .iter()
            .any(|module| module.source_path == path)
        {
            return path;
        }
        number += 1;
    }
}
