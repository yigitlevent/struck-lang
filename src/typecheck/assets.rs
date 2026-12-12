//! `Asset.bytes("logo")` (02 §08.02.03): the name is a string literal the
//! manifest's `assets` lists, so the checker knows the file.

use super::*;

impl TypeChecker<'_> {
    /// Whether `callee` is a call of an operation that reads an asset,
    /// outside the prelude, whose own body passes its parameter on.
    pub(super) fn reads_asset(&self, module_index: usize, callee: &Expression) -> bool {
        let ExpressionKind::Field { value, name } = &callee.kind else {
            return false;
        };
        let module = &self.project.modules[module_index];
        if module.module_path.first().map(String::as_str) == Some(crate::project::PRELUDE_MODULE) {
            return false;
        }
        self.references
            .get(&module.key(value.id))
            .and_then(global_reference)
            .is_some_and(|key| {
                key.module == [crate::project::PRELUDE_MODULE]
                    && crate::project::reads_asset(&key.name, name)
            })
    }

    /// T0098 unless the asset's name is a string literal that the
    /// manifest's `assets` lists.
    pub(super) fn check_asset_name(
        &mut self,
        module_index: usize,
        call: &Expression,
        arguments: &[Expression],
    ) {
        let Some(argument) = arguments.first() else {
            return;
        };
        let module = &self.project.modules[module_index];
        let range = module.source.range(argument.span);
        let ExpressionKind::Literal(Literal::String(name)) = &argument.kind else {
            self.error(
                "T0098",
                "the asset's name must be a string literal, so the checker knows the file: write `Asset.bytes(\"logo\")`".to_owned(),
                range,
            );
            return;
        };
        let assets = self
            .project
            .manifest
            .as_ref()
            .map(|manifest| manifest.assets.as_slice())
            .unwrap_or_default();
        if assets.iter().any(|asset| asset.name == *name) {
            let read = (name.clone(), module.source.range(call.span));
            self.output.asset_reads.insert(module.key(call.id), read);
            return;
        }
        let listed = if assets.is_empty() {
            "it lists none".to_owned()
        } else {
            let names: Vec<String> = assets
                .iter()
                .map(|asset| format!("`{}`", asset.name))
                .collect();
            format!("it lists {}", names.join(", "))
        };
        self.error(
            "T0098",
            format!("`struck.json`'s `assets` doesn't list `{name}`; {listed}"),
            range,
        );
    }
}
