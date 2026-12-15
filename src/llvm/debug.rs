//! DWARF debug information as LLVM metadata (04 §11.02): source places,
//! types and subprograms.

use super::{escape_metadata, Emitter};
use crate::ir::{FloatKind, Function, IrType, Loc};

impl<'m> Emitter<'m> {
    /// `loc`'s file node, line and column (0 where the source map has
    /// none, as in the prelude).
    pub(super) fn source_place(&mut self, loc: Loc) -> (usize, u32, u32) {
        let path = self
            .module
            .files
            .get(loc.file as usize)
            .map_or("program", String::as_str);
        let file = self.debug.file(path);
        let text = (self.locate)(loc);
        let mut parts = text.rsplitn(3, ':');
        let column = parts.next().and_then(|part| part.parse().ok());
        let line = parts.next().and_then(|part| part.parse().ok());
        match (line, column) {
            (Some(line), Some(column)) => (file, line, column),
            _ => (file, 0, 0),
        }
    }

    /// The `, !dbg !N` suffix of an instruction at `loc` in `scope`.
    pub(super) fn debug_location(&mut self, scope: usize, loc: Loc) -> String {
        let (_, line, column) = self.source_place(loc);
        let node = self.debug.node(format!(
            "!DILocation(line: {line}, column: {column}, scope: !{scope})"
        ));
        format!(", !dbg !{node}")
    }

    /// A readable name for `ty` in the debugger.
    pub(super) fn debug_name(&self, ty: &IrType) -> String {
        match ty {
            IrType::Unit => "unit".to_owned(),
            IrType::Never => "never".to_owned(),
            IrType::Bool => "bool".to_owned(),
            IrType::Char => "char".to_owned(),
            IrType::Int(kind) => format!("{kind:?}").to_lowercase(),
            IrType::Float(kind) => format!("{kind:?}").to_lowercase(),
            IrType::Str => "str".to_owned(),
            IrType::Ptr { mutable, target } => format!(
                "&{}{}",
                if *mutable { "mut " } else { "" },
                self.debug_name(target)
            ),
            IrType::Array(element, count) => format!("[{}; {count}]", self.debug_name(element)),
            IrType::Slice(element) => format!("[{}]", self.debug_name(element)),
            IrType::Tuple(items) => format!(
                "({})",
                items
                    .iter()
                    .map(|item| self.debug_name(item))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            IrType::Fn(_) => "fn".to_owned(),
            IrType::Named(index) => self
                .module
                .types
                .get(*index as usize)
                .map_or_else(|| format!("type{index}"), |def| def.name.clone()),
            IrType::Box(target) | IrType::ArenaBox(target) => {
                format!("Box<{}>", self.debug_name(target))
            }
            IrType::Dyn(index) => format!("dyn{index}"),
            IrType::Buffer(target) | IrType::ArenaBuffer(target) => {
                format!("RawBuffer<{}>", self.debug_name(target))
            }
        }
    }

    /// The debug type node of `ty`: `None` for `unit`, which has no value.
    pub(super) fn debug_type(&mut self, ty: &IrType) -> Result<Option<usize>, String> {
        if let Some(&node) = self.debug.types.get(ty) {
            return Ok(node);
        }
        let name = escape_metadata(&self.debug_name(ty));
        let basic = |encoding: &str, bits: u32| {
            format!("!DIBasicType(name: \"{name}\", size: {bits}, encoding: {encoding})")
        };
        let text = match ty {
            IrType::Unit | IrType::Never => None,
            IrType::Bool => Some(basic("DW_ATE_boolean", 8)),
            IrType::Char => Some(basic("DW_ATE_UTF", 32)),
            IrType::Int(kind) => Some(basic(
                if kind.signed() {
                    "DW_ATE_signed"
                } else {
                    "DW_ATE_unsigned"
                },
                kind.bits(),
            )),
            IrType::Float(FloatKind::F16) => Some(basic("DW_ATE_float", 16)),
            IrType::Float(FloatKind::F32) => Some(basic("DW_ATE_float", 32)),
            IrType::Float(FloatKind::F64) => Some(basic("DW_ATE_float", 64)),
            IrType::Ptr { target, .. } if target.is_sized() => {
                // A pointer to `unit` points at no value: `void *`.
                let base = match self.debug_type(target)? {
                    Some(node) => format!(", baseType: !{node}"),
                    None => ", baseType: null".to_owned(),
                };
                Some(format!(
                    "!DIDerivedType(tag: DW_TAG_pointer_type, name: \"{name}\"{base}, size: 64)"
                ))
            }
            IrType::Named(_) | IrType::Tuple(_) | IrType::Array(..) => {
                let layout = self.layout(ty)?;
                // A record's or tuple's fields, at their offsets; a union's
                // and an array's bytes stay opaque.
                let mut members = Vec::new();
                if !matches!(ty, IrType::Array(..)) {
                    if let Ok(fields) = self.fields(ty, None) {
                        for (index, (field, offset)) in fields.iter().enumerate() {
                            let size = self.layout(field)?.size * 8;
                            // A `unit` field has no value to show.
                            let Some(node) = self.debug_type(field)? else {
                                continue;
                            };
                            let base = format!(", baseType: !{node}");
                            members.push(format!(
                                "!{}",
                                self.debug.node(format!(
                                    "!DIDerivedType(tag: DW_TAG_member, name: \"_{index}\"{base}, size: {size}, offset: {})",
                                    offset * 8
                                ))
                            ));
                        }
                    }
                }
                let elements = self.debug.node(format!("!{{{}}}", members.join(", ")));
                Some(format!(
                    "!DICompositeType(tag: DW_TAG_structure_type, name: \"{name}\", size: {}, align: {}, elements: !{elements})",
                    layout.size * 8,
                    layout.align.max(1) * 8
                ))
            }
            _ => {
                let bits = self.layout(ty).map_or(64, |layout| layout.size * 8);
                Some(format!(
                    "!DICompositeType(tag: DW_TAG_structure_type, name: \"{name}\", size: {bits}, elements: !{{}})"
                ))
            }
        };
        let node = text.map(|text| self.debug.node(text));
        self.debug.types.insert(ty.clone(), node);
        Ok(node)
    }

    /// The subprogram node of `function`, with its source name, line and
    /// type. It has no linkage name: debuggers then show the source name
    /// (`main.double`), not the symbol.
    pub(super) fn subprogram(&mut self, function: &Function) -> Result<usize, String> {
        let (file, line) = match function.loc {
            Some(loc) => {
                let (file, line, _) = self.source_place(loc);
                (file, line)
            }
            None => (
                self.debug
                    .file(self.module.files.first().map_or("program", String::as_str)),
                0,
            ),
        };
        let mut types = vec![match self.debug_type(&function.result)? {
            Some(node) => format!("!{node}"),
            None => "null".to_owned(),
        }];
        for index in 0..function.params {
            let ty = function.locals[index as usize].ty.clone();
            types.push(match self.debug_type(&ty)? {
                Some(node) => format!("!{node}"),
                None => "null".to_owned(),
            });
        }
        let types = self.debug.node(format!("!{{{}}}", types.join(", ")));
        let subroutine = self
            .debug
            .node(format!("!DISubroutineType(types: !{types})"));
        let name = function
            .symbol
            .strip_prefix("_S.")
            .unwrap_or(&function.symbol);
        Ok(self.debug.node(format!(
            "distinct !DISubprogram(name: \"{}\", scope: !{file}, file: !{file}, line: {line}, type: !{subroutine}, scopeLine: {line}, spFlags: DISPFlagDefinition, unit: !{})",
            escape_metadata(name),
            self.debug.unit
        )))
    }
}
