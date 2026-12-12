//! `Asset.bytes("logo")` (02 §08.02.03): an asset's bytes are a constant
//! global of the build, one for each asset a call names, viewed as a
//! `&[u8]`.

use super::{FnLowerer, Lowered, Value};
use crate::ast::{Expression, ExpressionKind, Literal};
use crate::ir::{
    Constant, IntKind, IrType, Linkage, Loc, Operand, Place, Projection, Root, Rvalue, SliceKind,
};

impl<'a> FnLowerer<'_, 'a> {
    pub(super) fn asset_bytes(
        &mut self,
        call: &'a Expression,
        arguments: &'a [Expression],
        loc: Loc,
    ) -> Lowered<Value> {
        let Some(ExpressionKind::Literal(Literal::String(name))) =
            arguments.first().map(|argument| &argument.kind)
        else {
            return Err(self.error(call.span, "an asset named by anything but a literal"));
        };
        let (symbol, length) = self
            .cx
            .asset_global(name)
            .map_err(|message| self.error(call.span, message))?;
        let zero = self.local(IrType::Int(IntKind::Usize), None);
        self.assign(
            Place::local(zero),
            Rvalue::Use(Operand::Const(Constant::Int(0, IntKind::Usize))),
            loc,
        );
        let start = Place {
            root: Root::Global(symbol),
            projections: vec![Projection::Index(zero)],
        };
        Ok(Some(self.temp(
            IrType::ptr(false, IrType::Slice(Box::new(IrType::Int(IntKind::U8)))),
            Rvalue::MakeSlice {
                kind: SliceKind::Shared,
                start,
                length: Operand::Const(Constant::Int(i128::from(length), IntKind::Usize)),
            },
            loc,
        )))
    }
}

impl super::Lowerer<'_> {
    /// The global that holds the asset `name`'s bytes, and their count:
    /// made at the first call that names it, from the file in the
    /// project's `assets/` folder.
    fn asset_global(&mut self, name: &str) -> Result<(String, u64), String> {
        if let Some(found) = self.asset_globals.get(name) {
            return Ok(found.clone());
        }
        let manifest = self.checked.resolved.manifest.as_ref();
        let Some((index, asset)) = manifest.and_then(|manifest| {
            manifest
                .assets
                .iter()
                .enumerate()
                .find(|(_, asset)| asset.name == name)
        }) else {
            return Err(format!("no asset `{name}` in the manifest"));
        };
        let path = self
            .checked
            .project
            .root
            .join(crate::project::manifest::ASSETS_FOLDER)
            .join(&asset.path);
        let bytes = std::fs::read(&path)
            .map_err(|error| format!("can't read `{}`: {error}", path.display()))?;
        let symbol = format!("_S.asset.{index}");
        let length = bytes.len() as u64;
        self.module.globals.push(crate::ir::Global {
            symbol: symbol.clone(),
            ty: IrType::Array(Box::new(IrType::Int(IntKind::U8)), length),
            mutable: false,
            linkage: Linkage::Internal,
            init: Some(Constant::Bytes(bytes)),
        });
        self.asset_globals
            .insert(name.to_owned(), (symbol.clone(), length));
        Ok((symbol, length))
    }
}
