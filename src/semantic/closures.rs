//! Capture facts for `symbol.inspect` (03 §09.01).
//!
//! Every capture copy is reported; a closure that copies at least
//! [`CAPTURE_COPY_THRESHOLD`] bytes also gets the W0002 warning (07
//! §16.04).

use super::*;
use crate::layout::{fields_layout, type_layout, TypeTable};
use crate::resolver::{CaptureKind, NodeKey};
use std::collections::BTreeMap;

/// One lambda inside an inspected symbol and what its environment holds.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ClosureInfo {
    pub range: SourceRange,
    /// In order of first use in the body.
    pub captures: Vec<CaptureInfo>,
    /// Where a captured value is copied (or moved) into the environment.
    pub copy_sites: Vec<SourceRange>,
    /// Sum of the captures' sizes, without padding; `None` when a
    /// capture's size is unknown. `environment` gives the exact layout.
    pub estimated_size: Option<u64>,
    /// The environment's exact layout (1.6.0): the captures in order,
    /// with natural alignment; absent when a capture has no layout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<EnvironmentLayout>,
    /// What calling the lambda does (1.5.0); `unknown` where the effect
    /// analysis has no set, as in a module with errors.
    pub effects: EffectInfo,
    /// Whether the closure is `Send` and `Sync` (schema 1.12.0, 03 §10.01),
    /// with the capture that removes either; absent when unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_safety: Option<super::ThreadSafetyInfo>,
}

/// A closure environment's layout.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentLayout {
    pub size: u64,
    pub alignment: u64,
    pub padding: u64,
    /// One slot per capture, named after it, in capture order.
    pub fields: Vec<EnvironmentField>,
}

/// One slot of a closure's environment: a `LayoutField` (11.03.12), its
/// type as the negotiated schema writes it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentField {
    pub name: String,
    pub offset: u64,
    pub size: u64,
    pub padding: u64,
    pub alignment: u64,
    pub r#type: LayoutFieldType,
    /// The capture's type, for the SAI to write as a `TypeExpr`.
    #[serde(skip)]
    pub field_type: Option<Type>,
}

/// A layout field's type: a `TypeExpr` from schema 1.5.0 (an environment's
/// from 1.43.0), a type name before it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(untagged)]
pub enum LayoutFieldType {
    Expr(TypeExpr),
    Name(String),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CaptureInfo {
    pub name: String,
    pub kind: CaptureKindInfo,
    /// The capture's first use in the lambda body.
    pub range: SourceRange,
    pub r#type: Option<TypeExpr>,
    /// Bytes the environment holds for it: the value for a copy or move,
    /// a reference for a borrow.
    pub estimated_size: Option<u64>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureKindInfo {
    Copy,
    Move,
    Borrow,
    BorrowMutable,
}

/// The lambdas whose source lies inside `within`, in source order.
pub fn closure_facts(
    types: &TypeCheckOutput,
    table: &TypeTable,
    effects: &BTreeMap<NodeKey, crate::effect::EffectSet>,
    within: &SourceRange,
) -> Vec<ClosureInfo> {
    let ranges: BTreeMap<_, _> = types
        .expressions
        .iter()
        .map(|expression| (expression.node, &expression.range))
        .collect();
    let mut closures: Vec<ClosureInfo> = types
        .captures
        .iter()
        .filter_map(|(lambda, captures)| {
            let range = (*ranges.get(lambda)?).clone();
            contains(within, &range).then(|| ClosureInfo {
                effects: match effects.get(lambda) {
                    Some(names) => EffectInfo {
                        status: EffectStatus::Known,
                        names: names.names(),
                        causes: Vec::new(),
                    },
                    None => EffectInfo {
                        status: EffectStatus::Unknown,
                        names: Vec::new(),
                        causes: Vec::new(),
                    },
                },
                thread_safety: types
                    .closure_thread_safety
                    .get(lambda)
                    .map(super::ThreadSafetyInfo::from),
                ..closure_info(types, table, range, captures)
            })
        })
        .collect();
    closures.sort_by_key(|closure| closure.range.start_byte);
    closures
}

fn closure_info(
    types: &TypeCheckOutput,
    table: &TypeTable,
    range: SourceRange,
    captures: &[crate::resolver::Capture],
) -> ClosureInfo {
    let mut held_fields = Some(Vec::new());
    let captures: Vec<CaptureInfo> = captures
        .iter()
        .map(|capture| {
            let ty = types.local_types.get(&capture.declaration);
            let held = ty.map(|ty| match capture.kind {
                CaptureKind::Copy | CaptureKind::Move => ty.clone(),
                // `&mut T` is laid out as `&T`: same size.
                CaptureKind::Borrow | CaptureKind::BorrowMutable => Type::Reference {
                    mutable: false,
                    target: Box::new(ty.clone()),
                },
            });
            match (&mut held_fields, &held) {
                (Some(fields), Some(held)) => fields.push((capture.name.clone(), held.clone())),
                _ => held_fields = None,
            }
            CaptureInfo {
                name: capture.name.clone(),
                kind: match capture.kind {
                    CaptureKind::Copy => CaptureKindInfo::Copy,
                    CaptureKind::Move => CaptureKindInfo::Move,
                    CaptureKind::Borrow => CaptureKindInfo::Borrow,
                    CaptureKind::BorrowMutable => CaptureKindInfo::BorrowMutable,
                },
                range: capture.range.clone(),
                r#type: ty.and_then(|ty| type_expr_from_type(types, ty)),
                estimated_size: held
                    .and_then(|held| type_layout(&held, table).ok())
                    .map(|layout| layout.size),
            }
        })
        .collect();
    let copy_sites = captures
        .iter()
        .filter(|capture| matches!(capture.kind, CaptureKindInfo::Copy | CaptureKindInfo::Move))
        .map(|capture| capture.range.clone())
        .collect();
    let estimated_size = captures
        .iter()
        .map(|capture| capture.estimated_size)
        .sum::<Option<u64>>();
    let environment = held_fields
        .and_then(|fields| fields_layout(&fields, table).ok())
        .map(|facts| EnvironmentLayout {
            size: facts.size,
            alignment: facts.alignment,
            padding: facts.padding,
            fields: facts
                .fields
                .into_iter()
                .map(|field| EnvironmentField {
                    name: field.name,
                    offset: field.offset,
                    size: field.size,
                    padding: field.padding,
                    alignment: field.alignment,
                    r#type: LayoutFieldType::Name(field.r#type),
                    field_type: field.field_type,
                })
                .collect(),
        });
    ClosureInfo {
        range,
        captures,
        copy_sites,
        estimated_size,
        environment,
        effects: EffectInfo {
            status: EffectStatus::Unknown,
            names: Vec::new(),
            causes: Vec::new(),
        },
        thread_safety: None,
    }
}

fn contains(outer: &SourceRange, inner: &SourceRange) -> bool {
    outer.path == inner.path
        && outer.start_byte <= inner.start_byte
        && inner.end_byte <= outer.end_byte
}

/// The capture-copy warning threshold, in bytes (07 "Capture-copy warning
/// threshold"): from 256 bytes, copying a value costs at least as much as
/// one allocation and its free, the cost of borrowing or boxing it instead
/// (`docs/perf/baselines/2026-12-08-x86_64-linux-capture-copy.json`,
/// `native::tests::accepts_recording_the_capture_copy_costs`).
pub const CAPTURE_COPY_THRESHOLD: u64 = 256;

/// W0002 for each lambda whose copy and move captures hold at least
/// [`CAPTURE_COPY_THRESHOLD`] bytes, copied where the lambda is made.
pub fn capture_copy_warnings(types: &TypeCheckOutput, table: &TypeTable) -> Vec<Diagnostic> {
    let ranges: BTreeMap<_, _> = types
        .expressions
        .iter()
        .map(|expression| (expression.node, &expression.range))
        .collect();
    let mut warnings = Vec::new();
    for (lambda, captures) in &types.captures {
        let Some(range) = ranges.get(lambda) else {
            continue;
        };
        if range.path.starts_with('<') {
            continue;
        }
        let info = closure_info(types, table, (*range).clone(), captures);
        let copied: Vec<(&str, u64)> = info
            .captures
            .iter()
            .filter(|capture| matches!(capture.kind, CaptureKindInfo::Copy | CaptureKindInfo::Move))
            .filter_map(|capture| Some((capture.name.as_str(), capture.estimated_size?)))
            .collect();
        let total: u64 = copied.iter().map(|(_, size)| size).sum();
        if total < CAPTURE_COPY_THRESHOLD {
            continue;
        }
        let listed: Vec<String> = copied
            .iter()
            .map(|(name, size)| format!("`{name}` {size} bytes"))
            .collect();
        let mut diagnostic = Diagnostic::error(
            "W0002",
            format!(
                "this closure copies {total} bytes of captures where it is made ({}); from {CAPTURE_COPY_THRESHOLD} bytes a copy costs more than an allocation, so borrow the value or keep it in a `Box`",
                listed.join(", ")
            ),
            (*range).clone(),
        );
        diagnostic.severity = crate::diagnostic::Severity::Warning;
        warnings.push(diagnostic);
    }
    warnings
}
