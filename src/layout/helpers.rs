use super::*;

pub(super) fn align_up(value: u64, alignment: u64) -> Option<u64> {
    if alignment == 0 {
        return None;
    }
    let multiple = value.div_ceil(alignment);
    multiple
        .checked_mul(alignment)
        .filter(|aligned| *aligned >= value)
}

pub(super) fn primitive_layout(name: &str, target: &Target) -> Option<(u64, u64)> {
    let pointer = target.pointer_size;
    Some(match name {
        "u8" | "i8" | "bool" => (1, 1),
        "u16" | "i16" | "f16" => (2, 2),
        "u32" | "i32" | "f32" => (4, 4),
        "u64" | "i64" | "f64" => (8, 8),
        "isize" | "usize" => (pointer, pointer),
        "u128" | "i128" => (16, target.int128_alignment),
        "char" => (4, 4),
        "str" => (pointer * 2, pointer),
        _ => return None,
    })
}

pub(super) fn parse_repr(attributes: &[Attribute]) -> Result<Representation, LayoutError> {
    let mut repr = None;
    for attribute in attributes
        .iter()
        .filter(|attribute| attribute.name == "repr")
    {
        let Some(name) = attribute.arguments.first() else {
            return Err(LayoutError::unsupported(
                "`@repr` requires an argument; `@repr(C)` requests C-compatible layout",
            ));
        };
        // `@repr(u16)` types a union's numeric codes; the checker allows it
        // only there (T0070), and the union is laid out as that integer.
        let representation = match name {
            AttributeArgument::Identifier(name) if name == "C" => Representation::C,
            AttributeArgument::Identifier(name)
                if primitive_type(name).is_some_and(|ty| {
                    matches!(ty, Type::Integer { .. } | Type::Isize | Type::Usize)
                }) =>
            {
                Representation::Struck
            }
            _ => {
                return Err(LayoutError::unsupported(
                    "`@repr` takes `C` or an integer type",
                ))
            }
        };
        if repr.is_some() {
            return Err(LayoutError::unsupported(
                "a type may declare only one `@repr` attribute",
            ));
        }
        repr = Some(representation);
    }
    Ok(repr.unwrap_or(Representation::Struck))
}

pub(super) fn parse_alignment(
    attributes: &[Attribute],
    target: &Target,
) -> Result<Option<u64>, LayoutError> {
    let mut alignment = None;
    for attribute in attributes
        .iter()
        .filter(|attribute| attribute.name == "align")
    {
        let [AttributeArgument::Literal(Literal::Integer(text))] = attribute.arguments.as_slice()
        else {
            return Err(LayoutError::invalid_alignment(
                "`@align` takes a single integer literal argument",
            ));
        };
        let Some(requested) = literal_alignment(text) else {
            return Err(LayoutError::invalid_alignment(
                "`@align` takes a single non-negative integer literal argument with a supported size suffix",
            ));
        };
        if requested == 0 || !requested.is_power_of_two() {
            return Err(LayoutError::invalid_alignment(format!(
                "alignment {requested} is not a power of two",
            )));
        }
        if requested > target.max_alignment {
            return Err(LayoutError::invalid_alignment(format!(
                "alignment {requested} exceeds the target's maximum alignment",
            )));
        }
        if alignment.is_some() {
            return Err(LayoutError::invalid_alignment(
                "a type may declare only one `@align` attribute",
            ));
        }
        alignment = Some(requested);
    }
    Ok(alignment)
}

pub(super) fn literal_alignment(text: &str) -> Option<u64> {
    let clean: String = text.replace('_', "");
    let digits_only = |value: &str| -> Option<u64> {
        (!value.is_empty() && value.chars().all(|ch| ch.is_ascii_digit()))
            .then(|| value.parse::<u64>().ok())
            .flatten()
    };
    match clean.find(['u', 'i']) {
        Some(pos) => {
            let width = &clean[pos + 1..];
            let width_ok = matches!(
                width.parse::<u32>().ok(),
                Some(width) if [8, 16, 32, 64, 128].contains(&width)
            );
            width_ok.then(|| digits_only(&clean[..pos])).flatten()
        }
        None => digits_only(&clean),
    }
}
