//! LLVM types and the C ABI: how an IR type is written, passed and
//! returned, and how constants are spelled.

use super::c_extension;
use crate::ir::{Collection, FloatKind, IntKind, IrType, Module, TypeDefKind};
use std::fmt::Write as _;

/// A symbol, quoted: Struck symbols hold dots.
pub(super) fn quote(symbol: &str) -> String {
    format!("\"{symbol}\"")
}

/// Whether values of `ty` live in memory, as bytes, rather than in SSA
/// registers.
pub fn is_memory(ty: &IrType) -> bool {
    matches!(ty, IrType::Named(_) | IrType::Tuple(_) | IrType::Array(..))
}

/// The LLVM type of a value of IR type `ty` held in a register.
pub fn llvm_type(ty: &IrType) -> Result<String, String> {
    Ok(match ty {
        IrType::Unit => "{}".to_owned(),
        IrType::Bool => "i1".to_owned(),
        IrType::Char => "i32".to_owned(),
        IrType::Int(kind) => format!("i{}", kind.bits()),
        IrType::Float(FloatKind::F16) => "half".to_owned(),
        IrType::Float(FloatKind::F32) => "float".to_owned(),
        IrType::Float(FloatKind::F64) => "double".to_owned(),
        IrType::Ptr { target, .. } if target.is_sized() => "ptr".to_owned(),
        IrType::Box(target) | IrType::ArenaBox(target) if !target.is_sized() => {
            "{ ptr, ptr }".to_owned()
        }
        IrType::Box(_) | IrType::ArenaBox(_) | IrType::Buffer(_) => "ptr".to_owned(),
        IrType::ArenaBuffer(_) => "{ ptr, ptr }".to_owned(),
        IrType::Ptr { target, .. } if matches!(**target, IrType::Str | IrType::Slice(_)) => {
            "{ ptr, i64 }".to_owned()
        }
        IrType::Ptr { target, .. } if matches!(**target, IrType::Dyn(_)) => {
            "{ ptr, ptr }".to_owned()
        }
        IrType::Fn(_) => "ptr".to_owned(),
        IrType::Never => return Err("a value of type `never`".to_owned()),
        other => {
            return Err(format!(
                "values of IR type `{other:?}` in a register (not in the native backend yet)"
            ))
        }
    })
}

/// How a parameter of type `ty` is passed: by address when it lives in
/// memory.
pub(super) fn param_type(ty: &IrType) -> Result<String, String> {
    if is_memory(ty) {
        Ok("ptr".to_owned())
    } else {
        llvm_type(ty)
    }
}

/// Whether `ty` is `&str` or `&mut str`, which C sees as a pointer and a
/// byte length.
pub(super) fn is_text(ty: &IrType) -> bool {
    matches!(ty, IrType::Ptr { target, .. } if **target == IrType::Str)
}

/// The one word a value in memory crosses to C as: a `u64` for a handle
/// or `Option` of one, 0 for `None` (04 §12.06), and otherwise `Option` of
/// a raw pointer's address, null for `None` (02 §06.06).
pub(super) fn c_word(ty: &IrType, module: &Module) -> &'static str {
    let is_handle = |ty: &IrType| {
        matches!(ty, IrType::Named(index)
            if module.types.get(*index as usize).is_some_and(|def| def.collection == Some(Collection::Handle)))
    };
    let IrType::Named(index) = ty else {
        return "ptr";
    };
    let Some(def) = module.types.get(*index as usize) else {
        return "ptr";
    };
    let holds_handle = match &def.kind {
        TypeDefKind::Union(variants) => variants
            .iter()
            .any(|variant| variant.fields.iter().any(|field| is_handle(&field.ty))),
        TypeDefKind::Record(_) => is_handle(ty),
    };
    if holds_handle {
        "i64"
    } else {
        "ptr"
    }
}

/// A C-ABI parameter's LLVM types and attributes: `&str` is two, a
/// pointer and a length; every other bridge type is one. A value in
/// memory crosses by value as one word (`c_word`).
pub(super) fn c_params(ty: &IrType, module: &Module, extends: bool) -> Result<Vec<String>, String> {
    if is_text(ty) {
        return Ok(vec!["ptr".to_owned(), "i64".to_owned()]);
    }
    if is_memory(ty) {
        return Ok(vec![c_word(ty, module).to_owned()]);
    }
    Ok(vec![format!(
        "{}{}",
        llvm_type(ty)?,
        c_extension(ty, extends)
    )])
}

/// A C-ABI result's LLVM type, its attribute first: `void` for `()`.
pub(super) fn c_result(ty: &IrType, module: &Module, extends: bool) -> Result<String, String> {
    match ty {
        IrType::Unit | IrType::Never => Ok("void".to_owned()),
        ty if is_memory(ty) => Ok(c_word(ty, module).to_owned()),
        ty => {
            let text = llvm_type(ty)?;
            Ok(match c_extension(ty, extends) {
                "" => text,
                extension => format!("{} {text}", extension.trim_start()),
            })
        }
    }
}

/// A function's LLVM result type: `void` for one that never returns.
pub(super) fn result_type(ty: &IrType) -> Result<String, String> {
    match ty {
        IrType::Never => Ok("void".to_owned()),
        ty => llvm_type(ty),
    }
}

/// A Struck function's LLVM result type: `void` when it writes its result
/// through the pointer it takes first.
pub(super) fn return_type(ty: &IrType) -> Result<String, String> {
    if is_memory(ty) {
        Ok("void".to_owned())
    } else {
        result_type(ty)
    }
}

/// An integer constant in LLVM's text, which reads it as signed.
pub(super) fn int_text(value: i128, kind: IntKind) -> String {
    let bits = kind.bits();
    if bits == 128 {
        return value.to_string();
    }
    let modulus = 1i128 << bits;
    let wrapped = value.rem_euclid(modulus);
    let signed = if wrapped >= modulus / 2 {
        wrapped - modulus
    } else {
        wrapped
    };
    signed.to_string()
}

/// Bytes as an LLVM `c"..."` string.
pub(super) fn bytes_text(bytes: &[u8]) -> String {
    let mut text = String::from("c\"");
    for byte in bytes {
        if byte.is_ascii_graphic() && *byte != b'"' && *byte != b'\\' || *byte == b' ' {
            text.push(*byte as char);
        } else {
            let _ = write!(text, "\\{byte:02X}");
        }
    }
    text.push('"');
    text
}

/// The name a value of a named type shows: the source type's own name,
/// without its module or arguments (`core.Option<i32>` shows `Option`).
pub(super) fn shown_name(name: &str) -> &str {
    let base = name.split('<').next().unwrap_or(name);
    base.rsplit('.').next().unwrap_or(base)
}
