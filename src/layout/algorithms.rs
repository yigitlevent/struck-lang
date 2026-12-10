use super::*;

pub(super) fn leaf_layout(ty: &Type, target: &Target) -> Result<LayoutFacts, LayoutError> {
    let (size, alignment) = match ty {
        Type::Unit => (0, 1),
        primitive => primitive_layout(&type_name(primitive), target)
            .ok_or_else(|| LayoutError::unsupported("unsupported type"))?,
    };
    Ok(LayoutFacts {
        target: target.triple.to_owned(),
        representation: Representation::Struck,
        size,
        alignment,
        fields: Vec::new(),
        padding: 0,
        union: None,
        table: None,
        niche: false,
    })
}
pub(super) fn resolve_field_type(
    field: &crate::ast::FieldDeclaration,
    types: &TypeCheckOutput,
    module: &ResolvedModule,
    targets: &BTreeMap<NodeKey, ReferenceTarget>,
) -> Type {
    let name = field.ty.path.first().cloned().unwrap_or_default();
    let base = primitive_type(&name)
        .or_else(|| match targets.get(&module.key(field.ty.id)) {
            Some(ReferenceTarget::Global(key)) => types.symbol_types.get(key).cloned(),
            _ => None,
        })
        .unwrap_or(Type::Error);
    let mut ty = base;
    for reference in &field.ty.references {
        ty = Type::Reference {
            mutable: *reference == ReferenceKind::Mutable,
            target: Box::new(ty),
        };
    }
    ty
}

/// Packs `fields` in declaration order with natural alignment. Returns the
/// facts with the record's natural alignment, and the end of the last field.
pub(super) fn pack_record(
    fields: &[(String, Type)],
    layouter: &mut super::layouter::Layouter,
) -> Result<(LayoutFacts, u64), LayoutError> {
    let mut packed = Vec::with_capacity(fields.len());
    let mut offset: u64 = 0;
    let mut padding: u64 = 0;
    let mut natural: u64 = 1;
    let mut niche = false;
    for (name, field_type) in fields {
        let field = layouter.layout_of(field_type)?;
        let Some(start) = align_up(offset, field.alignment) else {
            return Err(overflow());
        };
        let Some(end) = start.checked_add(field.size) else {
            return Err(overflow());
        };
        let slot_padding = start - offset;
        natural = natural.max(field.alignment);
        niche |= field.niche;
        packed.push(LayoutField {
            r#type: type_name(field_type),
            name: name.clone(),
            offset: start,
            padding: slot_padding,
            size: field.size,
            alignment: field.alignment,
            field_type: Some(field_type.clone()),
        });
        offset = end;
        padding = padding.saturating_add(slot_padding);
    }
    let facts = LayoutFacts {
        target: layouter.target().triple.to_owned(),
        representation: Representation::Struck,
        size: offset,
        alignment: natural,
        fields: packed,
        padding,
        union: None,
        table: None,
        niche,
    };
    Ok((facts, offset))
}

/// Pads the record's end out to `alignment`. Field offsets don't depend on
/// the record's own alignment, so a requested alignment only changes this.
pub(super) fn finish_record(
    mut facts: LayoutFacts,
    end: u64,
    alignment: u64,
) -> Result<LayoutFacts, LayoutError> {
    let size = align_up(end, alignment).ok_or_else(overflow)?;
    facts.alignment = alignment;
    facts.padding += size - end;
    facts.size = size;
    Ok(facts)
}

fn overflow() -> LayoutError {
    LayoutError::unsupported("the layout overflows the address space")
}
