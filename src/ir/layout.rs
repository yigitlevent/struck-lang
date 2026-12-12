//! The bytes of IR values (02 §07.05): the backend stores
//! every record, union and tuple as bytes at the offsets `src/layout`
//! gives the source type, so a value's size, alignment, field offsets, tag
//! and niche are the ones `layout.inspect` reports. A test checks the two
//! agree.

use crate::ir::{FloatKind, IntKind, IrType, Module, Repr, TypeDefKind};

/// Where a value's bytes go.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub size: u64,
    pub align: u64,
    /// The offset of a pointer that is never null, which a union can use
    /// for its payload-free variant.
    pub niche: Option<u64>,
    pub shape: Shape,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// A scalar, a pointer or a function address.
    Leaf,
    /// A record's or tuple's field offsets, in declaration order.
    Fields(Vec<u64>),
    Union(UnionLayout),
}

#[derive(Clone, Debug, PartialEq)]
pub struct UnionLayout {
    pub tag: Tag,
    pub payload_offset: u64,
    /// Each variant's field offsets, from the payload's start.
    pub variants: Vec<Vec<u64>>,
}

/// How a union says which variant it holds.
#[derive(Clone, Debug, PartialEq)]
pub enum Tag {
    /// One variant, or none: there is nothing to say.
    None,
    /// An integer at offset 0: the variant's index, or its code when
    /// `codes` is set.
    Int {
        kind: IntKind,
        codes: Option<Vec<i128>>,
    },
    /// The payload variant's pointer at `offset` is null for `empty`.
    Niche { offset: u64, empty: u32, full: u32 },
}

fn align_up(value: u64, align: u64) -> u64 {
    value.div_ceil(align) * align
}

fn leaf(size: u64, align: u64, niche: bool) -> Layout {
    Layout {
        size,
        align,
        niche: niche.then_some(0),
        shape: Shape::Leaf,
    }
}

/// The layout of a value of type `ty`.
pub fn layout(module: &Module, ty: &IrType) -> Result<Layout, String> {
    Ok(match ty {
        IrType::Unit => leaf(0, 1, false),
        IrType::Bool => leaf(1, 1, false),
        IrType::Char => leaf(4, 4, false),
        IrType::Int(kind) => {
            let bytes = u64::from(kind.bits() / 8);
            leaf(bytes, bytes, false)
        }
        IrType::Float(FloatKind::F16) => leaf(2, 2, false),
        IrType::Float(FloatKind::F32) => leaf(4, 4, false),
        IrType::Float(FloatKind::F64) => leaf(8, 8, false),
        IrType::Ptr { target, .. } if target.is_sized() => leaf(8, 8, true),
        // A box of a `dyn` value: its address, then its vtable's.
        IrType::Box(target) | IrType::ArenaBox(target) if !target.is_sized() => leaf(16, 8, true),
        IrType::Box(_) | IrType::ArenaBox(_) => leaf(8, 8, true),
        // A buffer's address, then its arena's.
        IrType::ArenaBuffer(_) => leaf(16, 8, false),
        // As `src/layout` lays a `Vec` out: its buffer gives no niche.
        IrType::Buffer(_) => leaf(8, 8, false),
        IrType::Ptr { .. } => leaf(16, 8, true),
        IrType::Fn(_) => leaf(8, 8, true),
        IrType::Tuple(elements) => record(module, elements)?,
        // `N` elements, each at a multiple of the element's size.
        IrType::Array(element, count) => {
            let element = layout(module, element)?;
            let size = element
                .size
                .checked_mul(*count)
                .ok_or("an array too large for memory")?;
            leaf(size, element.align, false)
        }
        IrType::Named(index) => {
            let def = module
                .types
                .get(*index as usize)
                .ok_or_else(|| format!("no type %{index}"))?;
            match &def.kind {
                TypeDefKind::Record(fields) => {
                    let types: Vec<IrType> = fields.iter().map(|f| f.ty.clone()).collect();
                    let mut layout = record(module, &types)?;
                    if let Some(align) = def.align.filter(|align| *align > layout.align) {
                        layout.align = align;
                        layout.size = align_up(layout.size, align);
                    }
                    // A handle's generation is never 0, so its eight bytes
                    // are never all zero (02 §07.05).
                    if def.collection == Some(crate::ir::Collection::Handle) {
                        layout.niche = Some(0);
                    }
                    layout
                }
                TypeDefKind::Union(variants) => {
                    let mut payloads = Vec::new();
                    for variant in variants {
                        let types: Vec<IrType> =
                            variant.fields.iter().map(|f| f.ty.clone()).collect();
                        payloads.push(record(module, &types)?);
                    }
                    let with_payload: Vec<usize> = variants
                        .iter()
                        .enumerate()
                        .filter(|(_, variant)| !variant.fields.is_empty())
                        .map(|(index, _)| index)
                        .collect();
                    let payload_size = payloads.iter().map(|p| p.size).max().unwrap_or(0);
                    let payload_align = payloads.iter().map(|p| p.align).max().unwrap_or(1);
                    let codes = matches!(def.repr, Repr::Int(_));
                    let niche = match with_payload.as_slice() {
                        [full] if def.repr == Repr::Default && !codes && variants.len() == 2 => {
                            payloads[*full].niche.map(|offset| (*full, offset))
                        }
                        _ => None,
                    };
                    let (tag, tag_size) = if let Some((full, offset)) = niche {
                        (
                            Tag::Niche {
                                offset,
                                empty: 1 - full as u32,
                                full: full as u32,
                            },
                            0,
                        )
                    } else if let Repr::Int(kind) = def.repr {
                        let codes = variants
                            .iter()
                            .map(|variant| variant.code.unwrap_or(0))
                            .collect();
                        (
                            Tag::Int {
                                kind,
                                codes: Some(codes),
                            },
                            u64::from(kind.bits() / 8),
                        )
                    } else if def.repr == Repr::C {
                        (
                            Tag::Int {
                                kind: IntKind::I32,
                                codes: None,
                            },
                            4,
                        )
                    } else {
                        match variants.len() {
                            0 | 1 => (Tag::None, 0),
                            2..=256 => (
                                Tag::Int {
                                    kind: IntKind::U8,
                                    codes: None,
                                },
                                1,
                            ),
                            257..=65_536 => (
                                Tag::Int {
                                    kind: IntKind::U16,
                                    codes: None,
                                },
                                2,
                            ),
                            _ => (
                                Tag::Int {
                                    kind: IntKind::U32,
                                    codes: None,
                                },
                                4,
                            ),
                        }
                    };
                    let payload_offset = align_up(tag_size, payload_align);
                    let align = tag_size.max(1).max(payload_align);
                    let size = align_up(payload_offset + payload_size, align);
                    let tag = match tag {
                        Tag::Niche {
                            offset,
                            empty,
                            full,
                        } => Tag::Niche {
                            offset: payload_offset + offset,
                            empty,
                            full,
                        },
                        tag => tag,
                    };
                    Layout {
                        size,
                        align,
                        niche: None,
                        shape: Shape::Union(UnionLayout {
                            tag,
                            payload_offset,
                            variants: payloads
                                .into_iter()
                                .map(|payload| match payload.shape {
                                    Shape::Fields(offsets) => offsets,
                                    _ => Vec::new(),
                                })
                                .collect(),
                        }),
                    }
                }
            }
        }
        IrType::Never => return Err("a value of type `never`".to_owned()),
        other => {
            return Err(format!(
                "the layout of `{other:?}` (not in the native backend yet)"
            ))
        }
    })
}

/// Fields in declaration order, each at its alignment; the end padded to
/// the largest.
fn record(module: &Module, fields: &[IrType]) -> Result<Layout, String> {
    let mut offsets = Vec::new();
    let mut offset = 0;
    let mut align = 1;
    let mut niche = None;
    for field in fields {
        let inner = layout(module, field)?;
        let start = align_up(offset, inner.align);
        if niche.is_none() {
            niche = inner.niche.map(|at| start + at);
        }
        offsets.push(start);
        offset = start + inner.size;
        align = align.max(inner.align);
    }
    Ok(Layout {
        size: align_up(offset, align),
        align,
        niche,
        shape: Shape::Fields(offsets),
    })
}
