//! The derived `clone`, `eq`, `hash`, `cmp` and `show` of a record, a union or a
//! tuple (01 §05.04.07): each part by its own method, a part that has none
//! by the same rule.

use super::*;
use std::cmp::Ordering;

/// The methods a type has from its parts.
const DERIVED_METHODS: [&str; 5] = ["clone", "eq", "hash", "cmp", "show"];

/// Whether `value`'s method `name` is derived when its type has none.
pub(super) fn is_derived(value: &Value<'_>, name: &str) -> bool {
    DERIVED_METHODS.contains(&name)
        && matches!(
            value,
            Value::Record { .. } | Value::Variant { .. } | Value::Tuple(_)
        )
}

impl<'a> Interpreter<'a> {
    /// `values[0].name(values[1..])` for a value whose type has no method
    /// `name`: the derived method, or `None` when `name` is not one.
    pub(super) fn derived_call(
        &mut self,
        name: &str,
        mut values: Vec<Value<'a>>,
        range: SourceRange,
    ) -> Eval<'a, Option<Value<'a>>> {
        if values.is_empty() {
            return Ok(None);
        }
        let receiver = settled(values.remove(0))?;
        if !is_derived(&receiver, name) {
            return Ok(None);
        }
        let result = match (name, values.as_slice()) {
            ("clone", []) => self.derived_clone(receiver, &range)?,
            ("eq", [other]) => {
                let other = settled(other.clone())?;
                let order = self.derived_order(receiver, other, true, &range)?;
                Value::Bool(order == Some(Ordering::Equal))
            }
            ("cmp", [other]) => {
                let other = settled(other.clone())?;
                let Some(order) = self.derived_order(receiver, other, false, &range)? else {
                    return fault("`cmp` of unordered values");
                };
                let name = match order {
                    Ordering::Less => "Less",
                    Ordering::Equal => "Equal",
                    Ordering::Greater => "Greater",
                };
                self.unit_variant("Ordering", name)?
            }
            ("show", [out]) => {
                let out = out.clone();
                self.derived_show(receiver, &out, &range)?;
                Value::Unit
            }
            ("hash", [state]) => {
                let state = state.clone();
                self.derived_hash(receiver, &state, &range)?;
                Value::Unit
            }
            _ => return Ok(None),
        };
        Ok(Some(result))
    }

    /// Calls `method` with `receiver` as `this`: a scalar by value, any
    /// other value through a reference.
    fn call_with_receiver(
        &mut self,
        method: Method<'a>,
        receiver: Value<'a>,
        rest: Vec<Value<'a>>,
        range: &SourceRange,
    ) -> Eval<'a, Value<'a>> {
        let scalar = matches!(
            receiver,
            Value::Int(..) | Value::Float(..) | Value::Bool(_) | Value::Char(_)
        );
        let this = if scalar {
            receiver
        } else {
            Value::Ref(Place {
                slot: slot(receiver),
                path: Vec::new(),
            })
        };
        let arguments = std::iter::once(this).chain(rest).collect();
        self.call_value(
            Value::Function(method.module, method.body),
            arguments,
            range.clone(),
        )
    }

    /// A clone of `value`: its own `clone`, else a clone of each part.
    fn derived_clone(&mut self, value: Value<'a>, range: &SourceRange) -> Eval<'a, Value<'a>> {
        let value = settled(value)?;
        if let Some(method) = self.method_for(&value, "clone") {
            return self.call_with_receiver(method, value, Vec::new(), range);
        }
        Ok(match value {
            Value::Record { ty, fields } => Value::Record {
                ty,
                fields: self.clone_fields(fields, range)?,
            },
            Value::Variant {
                ty,
                variant,
                fields,
            } => Value::Variant {
                ty,
                variant,
                fields: self.clone_fields(fields, range)?,
            },
            Value::Tuple(fields) => Value::Tuple(self.clone_fields(fields, range)?),
            other => other,
        })
    }

    fn clone_fields(
        &mut self,
        fields: Vec<(String, Value<'a>)>,
        range: &SourceRange,
    ) -> Eval<'a, Vec<(String, Value<'a>)>> {
        fields
            .into_iter()
            .map(|(name, field)| Ok((name, self.derived_clone(field, range)?)))
            .collect()
    }

    /// How `a` orders against `b`: by the type's own `eq` (`equality`) or
    /// `cmp`, else part by part, variants in declaration order. `None` is
    /// unordered: a NaN part, or unequal under `eq`.
    pub(super) fn derived_order(
        &mut self,
        a: Value<'a>,
        b: Value<'a>,
        equality: bool,
        range: &SourceRange,
    ) -> Eval<'a, Option<Ordering>> {
        let (a, b) = (settled(a)?, settled(b)?);
        let name = if equality { "eq" } else { "cmp" };
        if let (Value::Record { .. } | Value::Variant { .. }, Some(method)) =
            (&a, self.method_for(&a, name))
        {
            let other = Value::Ref(Place {
                slot: slot(b),
                path: Vec::new(),
            });
            let result = self.call_with_receiver(method, a, vec![other], range)?;
            return match result {
                Value::Bool(true) => Ok(Some(Ordering::Equal)),
                Value::Bool(false) => Ok(None),
                Value::Variant { variant, .. } => Ok(Some(match variant.as_str() {
                    "Less" => Ordering::Less,
                    "Equal" => Ordering::Equal,
                    _ => Ordering::Greater,
                })),
                other => fault(format!("`{name}` returned `{other}`")),
            };
        }
        if collections::string_text(&a).is_some() || collections::string_text(&b).is_some() {
            return compare(&a, &b);
        }
        if let (Some(x), Some(y)) = (
            collections::vec_elements(&a).map(<[_]>::to_vec),
            collections::vec_elements(&b).map(<[_]>::to_vec),
        ) {
            let lengths = x.len().cmp(&y.len());
            return self.order_parts(x, y, lengths, equality, range);
        }
        match (a, b) {
            (Value::Record { fields: x, .. }, Value::Record { fields: y, .. })
            | (Value::Tuple(x), Value::Tuple(y)) => {
                let (x, y) = (part_values(x), part_values(y));
                self.order_parts(x, y, Ordering::Equal, equality, range)
            }
            (
                Value::Variant {
                    ty,
                    variant: v,
                    fields: x,
                },
                Value::Variant {
                    variant: w,
                    fields: y,
                    ..
                },
            ) => {
                if v != w {
                    if equality {
                        return Ok(None);
                    }
                    let position = |name: &str| self.variant_position(&ty, name);
                    return Ok(Some(position(&v).cmp(&position(&w))));
                }
                let (x, y) = (part_values(x), part_values(y));
                self.order_parts(x, y, Ordering::Equal, equality, range)
            }
            (Value::Box { cell: x, .. }, Value::Box { cell: y, .. }) => {
                let (x, y) = (x.borrow().clone(), y.borrow().clone());
                self.derived_order(x, y, equality, range)
            }
            (a, b) if equality => compare(&a, &b),
            (a, b) => total_compare(&a, &b),
        }
    }

    /// The first part that is not equal decides; `tie` decides when all
    /// are.
    fn order_parts(
        &mut self,
        x: Vec<Value<'a>>,
        y: Vec<Value<'a>>,
        tie: Ordering,
        equality: bool,
        range: &SourceRange,
    ) -> Eval<'a, Option<Ordering>> {
        for (left, right) in x.into_iter().zip(y) {
            let order = self.derived_order(left, right, equality, range)?;
            if order != Some(Ordering::Equal) {
                return Ok(order);
            }
        }
        Ok(if equality && tie.is_ne() {
            None
        } else {
            Some(tie)
        })
    }

    /// A variant's position in its union's declaration.
    fn variant_position(&self, ty: &SymbolKey, name: &str) -> usize {
        self.index
            .type_declarations
            .get(ty)
            .and_then(|declaration| match &declaration.definition {
                TypeDefinition::Union(variants) => {
                    variants.iter().position(|variant| variant.name == name)
                }
                _ => None,
            })
            .unwrap_or(usize::MAX)
    }

    /// Appends `value`'s text to the `String` behind `out`: a text part
    /// quoted, a part with its own `show` by it, any other by its parts.
    fn derived_show(
        &mut self,
        value: Value<'a>,
        out: &Value<'a>,
        range: &SourceRange,
    ) -> Eval<'a, ()> {
        let value = settled(value)?;
        if let Some((helper, text)) = quoted(&value) {
            let key = SymbolKey {
                module: vec![crate::project::PRELUDE_MODULE.to_owned()],
                name: helper.to_owned(),
                kind: SymbolKind::Function,
            };
            let Some(&(module, function)) = self.index.functions.get(&key) else {
                return fault(format!("no prelude function `{helper}`"));
            };
            let arguments = vec![out.clone(), text];
            self.call_value(Value::Function(module, function), arguments, range.clone())?;
            return Ok(());
        }
        if let Some(method) = self.method_for(&value, "show") {
            self.call_with_receiver(method, value, vec![out.clone()], range)?;
            return Ok(());
        }
        let (open, close, named, fields) = match value {
            Value::Record { ty, fields } => (format!("{} {{", ty.name), "}", true, fields),
            Value::Variant {
                variant, fields, ..
            } if fields.is_empty() => return self.push_text(out, variant, range),
            Value::Variant {
                variant, fields, ..
            } => (format!("{variant} {{"), "}", true, fields),
            Value::Tuple(fields) => ("(".to_owned(), ")", false, fields),
            Value::Box { cell, .. } => {
                let inner = cell.borrow().clone();
                return self.derived_show(inner, out, range);
            }
            other => return self.push_text(out, other.to_string(), range),
        };
        if named && fields.is_empty() {
            return self.push_text(out, format!("{open}{close}"), range);
        }
        self.push_text(out, open, range)?;
        let count = fields.len();
        for (index, (name, field)) in fields.into_iter().enumerate() {
            let lead = match (named, index) {
                (true, 0) => format!(" {name}: "),
                (true, _) => format!(", {name}: "),
                (false, 0) => String::new(),
                (false, _) => ", ".to_owned(),
            };
            if !lead.is_empty() {
                self.push_text(out, lead, range)?;
            }
            self.derived_show(field, out, range)?;
            if named && index + 1 == count {
                self.push_text(out, " ".to_owned(), range)?;
            }
        }
        self.push_text(out, close.to_owned(), range)
    }

    /// Gives `value`'s parts to the `Hash64` behind `state` (02 §07.06.12):
    /// a part with its own `hash` by it, a union's variant index before
    /// its fields, an array's elements in order.
    fn derived_hash(
        &mut self,
        value: Value<'a>,
        state: &Value<'a>,
        range: &SourceRange,
    ) -> Eval<'a, ()> {
        let value = settled(value)?;
        if let Some(method) = self.method_for(&value, "hash") {
            self.call_with_receiver(method, value, vec![state.clone()], range)?;
            return Ok(());
        }
        if let Some(elements) = collections::vec_elements(&value).map(<[_]>::to_vec) {
            for element in elements {
                self.derived_hash(element, state, range)?;
            }
            return Ok(());
        }
        let fields = match value {
            Value::Record { fields, .. } | Value::Tuple(fields) => fields,
            Value::Variant {
                ty,
                variant,
                fields,
            } => {
                let position = self.variant_position(&ty, &variant) as i128;
                let key = SymbolKey {
                    module: vec![crate::project::PRELUDE_MODULE.to_owned()],
                    name: "hashWord".to_owned(),
                    kind: SymbolKind::Function,
                };
                let Some(&(module, function)) = self.index.functions.get(&key) else {
                    return fault("no prelude function `hashWord`");
                };
                let index = Value::Int(
                    position,
                    IntType {
                        signed: false,
                        bits: 64,
                    },
                );
                self.call_value(
                    Value::Function(module, function),
                    vec![state.clone(), index],
                    range.clone(),
                )?;
                fields
            }
            other => return fault(format!("no `hash` for `{other}`")),
        };
        for (_, field) in fields {
            self.derived_hash(field, state, range)?;
        }
        Ok(())
    }

    /// `String.push(out, text)`.
    fn push_text(&mut self, out: &Value<'a>, text: String, range: &SourceRange) -> Eval<'a, ()> {
        let push = self.method(&collections::prelude_type("String"), "push")?;
        self.call_value(
            Value::Function(push.module, push.body),
            vec![out.clone(), Value::Str(text.into())],
            range.clone(),
        )?;
        Ok(())
    }
}

/// The value behind any references.
pub(super) fn settled(mut value: Value<'_>) -> Eval<'_, Value<'_>> {
    while let Value::Ref(place) = value {
        value = peek(&place)?;
    }
    Ok(value)
}

fn part_values(fields: Vec<(String, Value<'_>)>) -> Vec<Value<'_>> {
    fields.into_iter().map(|(_, value)| value).collect()
}

/// The prelude function that writes a text part quoted (01 §05.04.07
/// "The text `show` writes"), and the part as it takes it.
fn quoted<'a>(value: &Value<'a>) -> Option<(&'static str, Value<'a>)> {
    match value {
        Value::Str(_) => Some(("pushQuoted", value.clone())),
        Value::Char(_) => Some(("pushQuotedChar", value.clone())),
        other => {
            let text = collections::string_text(other)?;
            Some(("pushQuoted", Value::Str(text.into())))
        }
    }
}
