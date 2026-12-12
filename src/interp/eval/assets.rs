//! `Asset.bytes(name)` (02 §08.02.03): a view of an asset's bytes.

use super::*;

impl<'a> Interpreter<'a> {
    /// The bytes of the asset `values[0]` names, as a slice. The file is
    /// read from the project's `assets/` folder at the first call and kept
    /// for the rest of the run, as a native build carries it.
    pub(super) fn asset_bytes(&mut self, values: Vec<Value<'a>>) -> Eval<'a, Value<'a>> {
        let Some(Value::Str(name)) = values.first() else {
            return fault("`Asset.bytes` of another value");
        };
        if let Some(found) = self.assets.get(&**name) {
            return Ok(Value::Ref(Place {
                slot: found.clone(),
                path: Vec::new(),
            }));
        }
        let Some(asset) = self
            .checked
            .resolved
            .manifest
            .as_ref()
            .and_then(|manifest| manifest.assets.iter().find(|asset| *asset.name == **name))
        else {
            return fault(format!("no asset `{name}` in the manifest"));
        };
        let path = self
            .checked
            .project
            .root
            .join(crate::project::manifest::ASSETS_FOLDER)
            .join(&asset.path);
        let bytes = std::fs::read(&path)
            .or_else(|error| fault(format!("can't read `{}`: {error}", path.display())))?;
        let byte = IntType::of(&Type::Integer {
            signed: false,
            bits: 8,
        })
        .expect("u8");
        let items = bytes
            .into_iter()
            .map(|value| Value::Int(i128::from(value), byte))
            .collect();
        let held = slot(Value::Seq {
            items,
            buffer: Buffer::default(),
        });
        self.assets.insert(name.to_string(), held.clone());
        Ok(Value::Ref(Place {
            slot: held,
            path: Vec::new(),
        }))
    }
}
