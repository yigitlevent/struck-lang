//! The bytes of values: layouts, table columns, constants, copies, and the
//! discriminants and fields of records and unions.

use super::{bytes_text, int_text, quote, Body, Emitter};
use crate::ir::layout::{self, Layout, Shape, Tag};
use crate::ir::{Constant, FloatKind, IrType, TypeDefKind};

impl<'m> Emitter<'m> {
    pub(super) fn layout(&mut self, ty: &IrType) -> Result<Layout, String> {
        if let Some(layout) = self.layouts.get(ty) {
            return Ok(layout.clone());
        }
        let layout = layout::layout(self.module, ty)?;
        self.layouts.insert(ty.clone(), layout.clone());
        Ok(layout)
    }

    pub(super) fn needs_drop(&self, ty: &IrType) -> bool {
        self.module.needs_drop(ty)
    }

    /// The size and alignment of each column of a table of `row`, a
    /// record: one per field (02 §07.01).
    pub(super) fn columns(&mut self, row: u32) -> Result<Vec<(IrType, u64, u64)>, String> {
        let Some(columns) = self.module.table_columns(row) else {
            return Err(format!("a table whose row type %#{row} isn't a record"));
        };
        let types: Vec<IrType> = columns.into_iter().map(|column| column.ty).collect();
        types
            .into_iter()
            .map(|ty| {
                let layout = self.layout(&ty)?;
                Ok((ty, layout.size, layout.align.max(1)))
            })
            .collect()
    }

    /// The constant the runtime lays a table of `row` out by: each
    /// column's size, then alignment. Its name and the column count.
    pub(super) fn table_layout(&mut self, row: u32) -> Result<(String, usize), String> {
        if let Some(found) = self.tables.get(&row) {
            return Ok(found.clone());
        }
        let columns = self.columns(row)?;
        let name = format!("@.t{row}");
        let words: Vec<String> = columns
            .iter()
            .flat_map(|(_, size, align)| [format!("i64 {size}"), format!("i64 {align}")])
            .collect();
        self.constants.push(format!(
            "{name} = private unnamed_addr constant [{} x i64] [{}]",
            words.len(),
            words.join(", ")
        ));
        let found = (name, columns.len());
        self.tables.insert(row, found.clone());
        Ok(found)
    }

    /// The address of column `column` in a table of `row` whose memory is
    /// at `memory` and holds `capacity` rows: each column starts where the
    /// one before ends, rounded up to its alignment (04 §11.02).
    pub(super) fn column_address(
        &mut self,
        body: &mut Body,
        row: u32,
        column: u32,
        memory: &str,
        capacity: &str,
    ) -> Result<String, String> {
        let columns = self.columns(row)?;
        let mut offset = "0".to_owned();
        for (at, (_, size, align)) in columns.iter().enumerate() {
            if *align > 1 {
                let up = body.value(format!("add i64 {offset}, {}", align - 1));
                offset = body.value(format!("and i64 {up}, {}", -(*align as i128)));
            }
            if at == column as usize {
                return Ok(body.value(format!(
                    "getelementptr inbounds i8, ptr {memory}, i64 {offset}"
                )));
            }
            let bytes = body.value(format!("mul i64 {capacity}, {size}"));
            offset = body.value(format!("add i64 {offset}, {bytes}"));
        }
        Err(format!("a table's row type has no column {column}"))
    }

    /// A private byte array; returns its name.
    pub(super) fn bytes(&mut self, bytes: &[u8]) -> String {
        let name = format!("@.c{}", self.constants.len());
        self.constants.push(format!(
            "{name} = private unnamed_addr constant [{} x i8] {}",
            bytes.len(),
            bytes_text(bytes)
        ));
        name
    }

    /// A constant's value in LLVM's text.
    pub(super) fn constant(&mut self, constant: &Constant) -> Result<String, String> {
        Ok(match constant {
            Constant::Unit => "zeroinitializer".to_owned(),
            Constant::Bool(value) => value.to_string(),
            Constant::Char(value) => (*value as u32).to_string(),
            Constant::Int(value, kind) => int_text(*value, *kind),
            // LLVM writes `half` as its own bits and the other float types
            // as the bits of a `double`.
            Constant::Float(value, FloatKind::F16) => format!("0xH{:04X}", half_bits(*value)),
            Constant::Float(value, _) => format!("0x{:016X}", value.to_bits()),
            Constant::Str(text) => {
                let name = self.bytes(text.as_bytes());
                format!("{{ ptr {name}, i64 {} }}", text.len())
            }
            Constant::Bytes(bytes) => bytes_text(bytes),
            Constant::Function(symbol) => format!("@{}", quote(symbol)),
        })
    }

    /// Copies `size` bytes.
    pub(super) fn copy(
        &mut self,
        body: &mut Body,
        to: &str,
        from: &str,
        ty: &IrType,
    ) -> Result<(), String> {
        let size = self.layout(ty)?.size;
        if size > 0 {
            body.line(format!(
                "call void @llvm.memcpy.p0.p0.i64(ptr {to}, ptr {from}, i64 {size}, i1 false)"
            ));
        }
        Ok(())
    }

    /// Which variant the union of type `ty` at `address` holds: its index,
    /// an `i32`.
    pub(super) fn discriminant(
        &mut self,
        body: &mut Body,
        address: &str,
        ty: &IrType,
    ) -> Result<String, String> {
        let layout = self.layout(ty)?;
        let Shape::Union(union) = layout.shape else {
            return Err(format!("the discriminant of `{ty:?}`, which isn't a union"));
        };
        Ok(match union.tag {
            Tag::None => "0".to_owned(),
            Tag::Int { kind, codes } => {
                let bits = kind.bits();
                let tag = body.value(format!("load i{bits}, ptr {address}"));
                match codes {
                    None if bits == 32 => tag,
                    None => body.value(format!("zext i{bits} {tag} to i32")),
                    // Codes that count from zero are the indices.
                    Some(codes)
                        if codes
                            .iter()
                            .enumerate()
                            .all(|(at, &code)| code == at as i128) =>
                    {
                        if bits == 32 {
                            tag
                        } else {
                            body.value(format!("zext i{bits} {tag} to i32"))
                        }
                    }
                    Some(codes) => {
                        let mut index = "0".to_owned();
                        for (at, code) in codes.iter().enumerate() {
                            let same = body
                                .value(format!("icmp eq i{bits} {tag}, {}", int_text(*code, kind)));
                            index = body.value(format!("select i1 {same}, i32 {at}, i32 {index}"));
                        }
                        index
                    }
                }
            }
            Tag::Niche {
                offset,
                empty,
                full,
            } => {
                let at = body.offset(address, offset);
                let pointer = body.value(format!("load ptr, ptr {at}, align 1"));
                let null = body.value(format!("icmp eq ptr {pointer}, null"));
                body.value(format!("select i1 {null}, i32 {empty}, i32 {full}"))
            }
        })
    }

    /// Writes which variant the union of type `ty` at `address` holds.
    pub(super) fn set_variant(
        &mut self,
        body: &mut Body,
        address: &str,
        ty: &IrType,
        variant: u32,
    ) -> Result<(), String> {
        let layout = self.layout(ty)?;
        let Shape::Union(union) = layout.shape else {
            return Err(format!("a variant of `{ty:?}`, which isn't a union"));
        };
        match union.tag {
            Tag::None => {}
            Tag::Int { kind, codes } => {
                let value = match codes {
                    Some(codes) => codes[variant as usize],
                    None => i128::from(variant),
                };
                body.line(format!(
                    "store i{} {}, ptr {address}",
                    kind.bits(),
                    int_text(value, kind)
                ));
            }
            Tag::Niche { offset, empty, .. } => {
                if variant == empty {
                    let at = body.offset(address, offset);
                    body.line(format!("store ptr null, ptr {at}, align 1"));
                }
            }
        }
        Ok(())
    }

    /// The fields of a value of type `ty`, or of its variant `variant`:
    /// each one's type and offset from the value's start.
    pub(super) fn fields(
        &mut self,
        ty: &IrType,
        variant: Option<u32>,
    ) -> Result<Vec<(IrType, u64)>, String> {
        let layout = self.layout(ty)?;
        let types: Vec<IrType> = match (ty, variant) {
            (IrType::Tuple(elements), None) => elements.clone(),
            (IrType::Named(index), variant) => {
                match (&self.module.types[*index as usize].kind, variant) {
                    (TypeDefKind::Record(fields), None) => {
                        fields.iter().map(|f| f.ty.clone()).collect()
                    }
                    (TypeDefKind::Union(variants), Some(variant)) => variants[variant as usize]
                        .fields
                        .iter()
                        .map(|f| f.ty.clone())
                        .collect(),
                    _ => return Err(format!("the fields of `{ty:?}`")),
                }
            }
            _ => return Err(format!("the fields of `{ty:?}`")),
        };
        let offsets = match (layout.shape, variant) {
            (Shape::Fields(offsets), None) => offsets,
            (Shape::Union(union), Some(variant)) => union.variants[variant as usize]
                .iter()
                .map(|offset| union.payload_offset + offset)
                .collect(),
            _ => return Err(format!("the field offsets of `{ty:?}`")),
        };
        Ok(types.into_iter().zip(offsets).collect())
    }
}

/// The bits of the `f16` whose value `value` is exactly (06 §15.09.06).
fn half_bits(value: f64) -> u16 {
    let sign = if value.is_sign_negative() { 0x8000 } else { 0 };
    let magnitude = value.abs();
    if magnitude.is_nan() {
        return sign | 0x7e00;
    }
    if magnitude.is_infinite() || magnitude > 65504.0 {
        return sign | 0x7c00;
    }
    // A subnormal is a count of 2^-24.
    if magnitude < f64::powi(2.0, -14) {
        return sign | (magnitude * f64::powi(2.0, 24)) as u16;
    }
    let exponent = ((magnitude.to_bits() >> 52) & 0x7ff) as i32 - 1023;
    let fraction = (magnitude / f64::powi(2.0, exponent) - 1.0) * 1024.0;
    sign | (((exponent + 15) as u16) << 10) | fraction as u16
}
