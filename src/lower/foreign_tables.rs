//! Tables across the C ABI in lowering (04 §12.06): the columns record a
//! table or row view crosses as, built on the stack at each call of an
//! imported function and passed by address.

use super::{FnLowerer, Lowerer};
use crate::ir::{
    self, AggregateKind, CastKind, Constant, IntKind, IrType, Loc, Operand, Place, Projection,
    Rvalue, TypeDefKind,
};
use crate::resolver::{SymbolKey, SymbolKind};
use crate::typecheck::{TableCrossing, Type};

const USIZE: IrType = IrType::Int(IntKind::Usize);

/// How one argument of an imported function crosses: the record it
/// becomes, and whether C may write through it.
#[derive(Clone, Debug)]
pub(super) struct TableArgument {
    crossing: TableCrossing,
    mutable: bool,
    record: ColumnsRecord,
}

/// The IR record C sees, and what fills it.
#[derive(Clone, Debug)]
struct ColumnsRecord {
    ty: u32,
    shape: Shape,
}

#[derive(Clone, Debug)]
enum Shape {
    Rows(Rows),
    /// A table of a union: one per variant, each from the sub-table in
    /// the same field of the table record.
    Variants(Vec<Rows>),
}

/// One table's columns record: its type, the table's row record, the
/// columns that cross and, for a `@handles` row type, the `Option` of a
/// pointer to the handles with its `Some` and `None` variants.
#[derive(Clone, Debug)]
struct Rows {
    ty: u32,
    row: u32,
    columns: Vec<u32>,
    handles: Option<(u32, u32, u32)>,
}

fn prelude_key(name: &str) -> SymbolKey {
    SymbolKey {
        module: vec![crate::project::PRELUDE_MODULE.to_owned()],
        name: name.to_owned(),
        kind: SymbolKind::Type,
    }
}

impl Lowerer<'_> {
    /// The IR type an imported function's parameter of checked type
    /// `ty` has, and how its argument crosses when it is a table or a
    /// row view.
    pub(super) fn foreign_parameter(
        &mut self,
        ty: &Type,
    ) -> Result<(IrType, Option<TableArgument>), String> {
        let Type::Reference { mutable, target } = ty else {
            return Ok((self.ir_type(ty)?, None));
        };
        let Some((crossing, row)) = crate::typecheck::crossing_table(target) else {
            return Ok((self.ir_type(ty)?, None));
        };
        let row = row.clone();
        let IrType::Named(source) = self.ir_type(target)? else {
            return Err("a table that isn't a record".to_owned());
        };
        let record = self.columns_record(source, crossing, &row)?;
        let mutable = *mutable || crossing == TableCrossing::RowMut;
        Ok((
            IrType::Ptr {
                mutable,
                target: Box::new(IrType::Named(record.ty)),
            },
            Some(TableArgument {
                crossing,
                mutable,
                record,
            }),
        ))
    }

    /// The columns record of the table or row view `source` (an IR
    /// type) whose row type is `row`.
    fn columns_record(
        &mut self,
        source: u32,
        crossing: TableCrossing,
        row: &Type,
    ) -> Result<ColumnsRecord, String> {
        let c_table =
            crate::layout::c_table(row, &self.layout_table).map_err(|error| error.reason)?;
        match c_table {
            crate::layout::CTable::Rows(c) => {
                let ir_row = match crossing {
                    TableCrossing::Table => self.table_row(&IrType::Named(source)),
                    TableCrossing::Row | TableCrossing::RowMut => {
                        self.row_views.get(&source).copied()
                    }
                }
                .ok_or("a table without its row record")?;
                let rows = self.rows(&c, ir_row, row)?;
                Ok(ColumnsRecord {
                    ty: rows.ty,
                    shape: Shape::Rows(rows),
                })
            }
            crate::layout::CTable::Variants { name, variants } => {
                let TypeDefKind::Record(subtables) =
                    self.module.types[source as usize].kind.clone()
                else {
                    return Err("a table of a union that isn't a record".to_owned());
                };
                let mut all = Vec::new();
                for ((_, c), subtable) in variants.iter().zip(&subtables) {
                    let ir_row = self
                        .table_row(&subtable.ty)
                        .ok_or("a sub-table without its row record")?;
                    all.push(self.rows(c, ir_row, row)?);
                }
                let fields = variants
                    .iter()
                    .zip(&all)
                    .map(|((variant, _), rows)| ir::Field {
                        name: variant.clone(),
                        ty: IrType::Named(rows.ty),
                    })
                    .collect();
                let ty = self.columns_type(&name, fields);
                Ok(ColumnsRecord {
                    ty,
                    shape: Shape::Variants(all),
                })
            }
        }
    }

    /// One columns record: a buffer per crossing column, `count`, and the
    /// handles of a `@handles` row type.
    fn rows(
        &mut self,
        c: &crate::layout::CColumns,
        row: u32,
        row_type: &Type,
    ) -> Result<Rows, String> {
        let columns = self.table_columns(row);
        let mut indices = Vec::new();
        let mut fields = Vec::new();
        for column in c.crossing() {
            let index = columns
                .iter()
                .position(|ir_column| ir_column.name == column.name)
                .ok_or_else(|| format!("no column `{}` to pass to C", column.name))?;
            indices.push(index as u32);
            fields.push(ir::Field {
                name: column.c_name.clone(),
                ty: IrType::Buffer(Box::new(columns[index].ty.clone())),
            });
        }
        fields.push(ir::Field {
            name: "count".to_owned(),
            ty: USIZE,
        });
        let handles = if c.handles {
            let pointer = Type::Named(
                prelude_key("Pointer"),
                vec![Type::Named(
                    prelude_key("RawHandles"),
                    vec![row_type.clone()],
                )],
            );
            let option = Type::Named(prelude_key("Option"), vec![pointer]);
            let IrType::Named(option) = self.ir_type(&option)? else {
                return Err("an `Option` that isn't a union".to_owned());
            };
            let TypeDefKind::Union(variants) = &self.module.types[option as usize].kind else {
                return Err("an `Option` that isn't a union".to_owned());
            };
            let at = |name: &str| variants.iter().position(|variant| variant.name == name);
            let (Some(some), Some(none)) = (at("Some"), at("None")) else {
                return Err("an `Option` without its variants".to_owned());
            };
            fields.push(ir::Field {
                name: "handles".to_owned(),
                ty: IrType::Named(option),
            });
            Some((option, some as u32, none as u32))
        } else {
            None
        };
        let ty = self.columns_type(&c.name, fields);
        Ok(Rows {
            ty,
            row,
            columns: indices,
            handles,
        })
    }

    /// The record type `c.<name>`, made once.
    fn columns_type(&mut self, name: &str, fields: Vec<ir::Field>) -> u32 {
        let name = format!("c.{name}");
        if let Some(index) = self.module.types.iter().position(|def| def.name == name) {
            return index as u32;
        }
        let index = self.module.types.len() as u32;
        self.module.types.push(ir::TypeDef {
            name,
            repr: ir::Repr::C,
            align: None,
            flatten: Vec::new(),
            kind: TypeDefKind::Record(fields),
            drop: None,
            collection: None,
        });
        self.copy_types.insert(index);
        index
    }
}

impl FnLowerer<'_, '_> {
    /// `args` of a call of `callee`, each table or row view replaced by
    /// the address of its columns record (04 §12.06).
    pub(super) fn columns_arguments(
        &mut self,
        callee: &ir::Callee,
        args: Vec<Operand>,
        loc: Loc,
    ) -> Vec<Operand> {
        let ir::Callee::Direct(symbol) = callee else {
            return args;
        };
        let Some(plan) = self.cx.foreign_tables.get(symbol).cloned() else {
            return args;
        };
        args.into_iter()
            .zip(plan.into_iter().map(Some).chain(std::iter::repeat(None)))
            .map(|(arg, plan)| match plan.flatten() {
                Some(plan) => self.columns_argument(arg, &plan, loc),
                None => arg,
            })
            .collect()
    }

    /// The address of the columns record of the table or row view `arg`
    /// points at.
    fn columns_argument(&mut self, arg: Operand, plan: &TableArgument, loc: Loc) -> Operand {
        let source = match arg {
            Operand::Copy(place) | Operand::Move(place) => place,
            Operand::Const(_) => return arg,
        };
        let pointer = self.local(self.place_type(&source), None);
        self.assign(
            Place::local(pointer),
            Rvalue::Use(Operand::Copy(source)),
            loc,
        );
        let mut target = Place::local(pointer);
        target.projections.push(Projection::Deref);
        let record = match (&plan.record.shape, plan.crossing) {
            (Shape::Rows(rows), TableCrossing::Table) => self.table_record(&target, rows, loc),
            (Shape::Rows(rows), _) => self.view_record(&target, rows, plan.mutable, loc),
            (Shape::Variants(variants), _) => {
                let parts = variants
                    .iter()
                    .enumerate()
                    .map(|(index, rows)| {
                        let mut subtable = target.clone();
                        subtable.projections.push(Projection::Field(index as u32));
                        self.table_record(&subtable, rows, loc)
                    })
                    .collect();
                self.record_of(plan.record.ty, parts, loc)
            }
        };
        let Operand::Copy(place) = record else {
            return record;
        };
        let address = self.local(
            IrType::Ptr {
                mutable: plan.mutable,
                target: Box::new(IrType::Named(plan.record.ty)),
            },
            None,
        );
        self.assign(
            Place::local(address),
            Rvalue::Ref {
                mutable: plan.mutable,
                place,
            },
            loc,
        );
        Operand::Copy(Place::local(address))
    }

    /// A record of `ty` holding `parts`, in a fresh local.
    fn record_of(&mut self, ty: u32, parts: Vec<Operand>, loc: Loc) -> Operand {
        let local = self.local(IrType::Named(ty), None);
        self.assign(
            Place::local(local),
            Rvalue::Aggregate(AggregateKind::Record(ty), parts),
            loc,
        );
        Operand::Copy(Place::local(local))
    }

    /// The columns record of the table at `table`: each crossing column,
    /// the row count and the handles.
    fn table_record(&mut self, table: &Place, rows: &Rows, loc: Loc) -> Operand {
        let field = |index: u32| {
            let mut field = table.clone();
            field.projections.push(Projection::Field(index));
            field
        };
        let mut parts = Vec::new();
        for column in &rows.columns {
            let buffer = self.column(table, rows.row, *column, loc);
            parts.push(Operand::Copy(buffer));
        }
        parts.push(Operand::Copy(field(1)));
        if let Some((option, some, _)) = rows.handles {
            let handles = field(3);
            let ty = IrType::Ptr {
                mutable: false,
                target: Box::new(self.place_type(&handles)),
            };
            let pointer = self.local(ty, None);
            self.assign(
                Place::local(pointer),
                Rvalue::Ref {
                    mutable: false,
                    place: handles,
                },
                loc,
            );
            parts.push(self.variant_of(
                option,
                some,
                vec![Operand::Copy(Place::local(pointer))],
                loc,
            ));
        }
        self.record_of(rows.ty, parts, loc)
    }

    /// The columns record of the row view at `view`: each crossing
    /// column's pointer at the row's cell, `count` 1 and no handles.
    fn view_record(&mut self, view: &Place, rows: &Rows, mutable: bool, loc: Loc) -> Operand {
        let mut parts = Vec::new();
        for column in &rows.columns {
            let (slot, element) = self.view_slot(view, rows.row, *column, loc);
            let cell = self.local(
                IrType::Ptr {
                    mutable,
                    target: Box::new(element.clone()),
                },
                None,
            );
            self.assign(
                Place::local(cell),
                Rvalue::Ref {
                    mutable,
                    place: slot,
                },
                loc,
            );
            let buffer = self.local(IrType::Buffer(Box::new(element.clone())), None);
            self.assign(
                Place::local(buffer),
                Rvalue::Cast(
                    CastKind::Address,
                    Operand::Copy(Place::local(cell)),
                    IrType::Buffer(Box::new(element)),
                ),
                loc,
            );
            parts.push(Operand::Copy(Place::local(buffer)));
        }
        parts.push(Operand::Const(Constant::Int(1, IntKind::Usize)));
        if let Some((option, _, none)) = rows.handles {
            parts.push(self.variant_of(option, none, Vec::new(), loc));
        }
        self.record_of(rows.ty, parts, loc)
    }

    /// Variant `variant` of the union `ty` holding `parts`.
    fn variant_of(&mut self, ty: u32, variant: u32, parts: Vec<Operand>, loc: Loc) -> Operand {
        let local = self.local(IrType::Named(ty), None);
        self.assign(
            Place::local(local),
            Rvalue::Aggregate(AggregateKind::Variant(ty, variant), parts),
            loc,
        );
        Operand::Copy(Place::local(local))
    }
}
