use crate::ast::{Expression, ExpressionKind};
use crate::safety::{OwnershipState, PlaceInfo, PlaceProjection, PlaceRoot, SafetyFact};
use crate::source::SourceRange;

use super::*;

pub(crate) fn place_info(place: &Place) -> PlaceInfo {
    PlaceInfo {
        root: PlaceRoot::Local {
            name: place.name.clone(),
            declaration: SourceRange {
                path: place.declared_at.0.clone(),
                start_byte: place.declared_at.1,
                end_byte: place.declared_at.1,
            },
        },
        projections: place
            .projections
            .iter()
            .map(|projection| match projection {
                Projection::Field(name) => PlaceProjection::Field { name: name.clone() },
                Projection::Index => PlaceProjection::DynamicIndex,
                Projection::Deref => PlaceProjection::Deref,
            })
            .collect(),
    }
}

pub(crate) fn normalize_facts(facts: &mut Vec<SafetyFact>) {
    facts.sort_by(|left, right| {
        left.range
            .path
            .cmp(&right.range.path)
            .then(left.range.start_byte.cmp(&right.range.start_byte))
            .then(left.range.end_byte.cmp(&right.range.end_byte))
            .then(left.operation.cmp(&right.operation))
            // The text is built only for two facts equal so far.
            .then_with(|| format!("{:?}", left.place).cmp(&format!("{:?}", right.place)))
            .then(left.state.cmp(&right.state))
    });

    let mut normalized: Vec<SafetyFact> = Vec::with_capacity(facts.len());
    for mut fact in facts.drain(..) {
        if let Some(previous) = normalized.last_mut().filter(|previous| {
            previous.range == fact.range
                && previous.place == fact.place
                && previous.operation == fact.operation
        }) {
            if fact.state == OwnershipState::Conflicted
                || previous.state != OwnershipState::Conflicted && fact.state > previous.state
            {
                previous.state = fact.state;
            }
            if previous.lifetime.is_none() {
                previous.lifetime = fact.lifetime.take();
            }
            previous.related.append(&mut fact.related);
            previous.related.sort_by(|left, right| {
                left.path
                    .cmp(&right.path)
                    .then(left.start_byte.cmp(&right.start_byte))
                    .then(left.end_byte.cmp(&right.end_byte))
            });
            previous.related.dedup();
        } else {
            fact.related.sort_by(|left, right| {
                left.path
                    .cmp(&right.path)
                    .then(left.start_byte.cmp(&right.start_byte))
                    .then(left.end_byte.cmp(&right.end_byte))
            });
            fact.related.dedup();
            normalized.push(fact);
        }
    }
    *facts = normalized;
}

pub(crate) fn borrow_operand(expression: &Expression) -> Option<(&Expression, bool)> {
    match &expression.kind {
        ExpressionKind::Unary {
            operator: crate::ast::UnaryOperator::BorrowShared,
            operand,
        } => Some((operand, false)),
        ExpressionKind::Unary {
            operator: crate::ast::UnaryOperator::BorrowMutable,
            operand,
        } => Some((operand, true)),
        _ => None,
    }
}

pub(crate) fn places_overlap(left: &Place, right: &Place) -> bool {
    left.declaration == right.declaration
        && (is_projection_prefix(&left.projections, &right.projections)
            || is_projection_prefix(&right.projections, &left.projections))
}

pub(crate) fn is_projection_prefix(prefix: &[Projection], value: &[Projection]) -> bool {
    prefix.len() <= value.len()
        && prefix.iter().zip(value).all(|(left, right)| {
            // Only a table's flattened column meets an index and a field at
            // one step: `t.position[i]` gathers every subfield column, so
            // it overlaps `t.position.x[j]` (02 §07.02).
            left == right
                || matches!(
                    (left, right),
                    (Projection::Index, Projection::Field(_))
                        | (Projection::Field(_), Projection::Index)
                )
        })
}

/// The projected part of a place: `inner[]`, `left.x`. Through a box it
/// names the local too, as written: `*b`, `(*b).value`.
pub(crate) fn place_path(place: &Place) -> String {
    if !place.projections.contains(&Projection::Deref) {
        let mut path = String::new();
        for projection in &place.projections {
            match projection {
                Projection::Field(name) => {
                    if !path.is_empty() {
                        path.push('.');
                    }
                    path.push_str(name);
                }
                _ => path.push_str("[]"),
            }
        }
        return path;
    }
    let mut path = place.name.clone();
    for projection in &place.projections {
        match projection {
            Projection::Field(name) => {
                path.push('.');
                path.push_str(name);
            }
            Projection::Index => path.push_str("[]"),
            Projection::Deref => path = format!("(*{path})"),
        }
    }
    match path
        .strip_prefix('(')
        .and_then(|inner| inner.strip_suffix(')'))
    {
        Some(inner) if matches!(place.projections.last(), Some(Projection::Deref)) => {
            inner.to_owned()
        }
        _ => path,
    }
}
