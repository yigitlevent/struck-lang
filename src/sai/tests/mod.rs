use super::*;
use crate::sai::test_helpers::{
    call, run_main, sai, temp_project, TempProject, DEFAULT_SOURCE, DEFAULT_TYPES,
};
use crate::semantic::SCHEMA_VERSION;

mod aliases;
mod array_literals;
mod basics;
mod borrow;
mod changes;
mod compatibility;
mod context;
mod derived;
mod describe;
mod ffi;
mod field_shorthand;
mod format;
mod generic;
mod graph;
mod hints;
mod impact;
mod implementations;
mod imports;
mod layout;
mod let_else;
mod modes;
mod nominal;
mod packages;
mod performance;
mod pipeline_names;
mod protocol;
mod raw_pointers;
mod rename;
mod repairs;
mod scope;
mod search;
mod self_path;
mod signature;
mod signature_change;
mod sorted_tables;
mod symbols;
mod test_run;
mod testing;
mod threads;
mod tokens;
mod traits;
mod transcripts;
mod usage;
mod variants_and_patterns;

const MOVE_AND_EXTERN_TYPES: &str = "type Bin = { value: i32; }";
const MOVE_AND_EXTERN_SOURCE: &str = "\
    let consume(move value: Bin) { }\
    let main(move value: Bin) {\
        consume(move value);\
        consume(move value);\
    }\
    extern \"C\" {\
        import let add(x: i32): i32;\
        @link_name(\"counter\") import let mut count: i32;\
    }";

fn read(project: &TempProject, path: &str) -> String {
    fs::read_to_string(project.path().join(path)).unwrap()
}

// SAI 1.5.0.
fn initialize_at(sai: &Sai, version: &str) -> Value {
    call(
        sai,
        "sai.initialize",
        json!({ "supported_schema_versions": [version] }),
    )
}

// Unions, tuples, generic instantiations and tables are
// laid out exactly, named by type text.
fn layout_of(sai: &Sai, name: &str) -> serde_json::Value {
    call(
        sai,
        "layout.inspect",
        json!({
            "type": { "module": "main", "name": name },
            "target": "x86_64-unknown-linux-gnu"
        }),
    )
}

// `symbol.at`, the symbol under a cursor.

const AT_TYPES: &str = "type Point = { x: i32; y: i32; }\nimpl Point = { let sum(this): i32; }";
const AT_SOURCE: &str = "let helper(n: i32): i32 { return n; }\nimpl Point = { let sum(this): i32 { return this.x + this.y; } }\nlet main(): i32 { let p = Point { x: 1; y: 2; }; let s = p.sum(); return helper(s + p.x); }";

fn range_text<'a>(types: &'a str, source: &'a str, range: &Value) -> &'a str {
    let text = if range["path"] == "types/main.srd" {
        types
    } else {
        source
    };
    let start = range["start_byte"].as_u64().unwrap() as usize;
    let end = range["end_byte"].as_u64().unwrap() as usize;
    &text[start..end]
}

// Files with parse errors are checked from their
// recovered tree, reporting only their parse errors.

/// A function body with one broken statement, then a good function.
const BROKEN_STATEMENT: &str = "let broken(): i32 {\n    let a = (1 + ;\n    return missing;\n}\nlet main(): i32 {\n    let p = Point { x: 1; y: 2; };\n    return p.x;\n}\n";

fn codes(result: &Value) -> Vec<(String, String)> {
    result["diagnostics"]
        .as_array()
        .expect("diagnostics")
        .iter()
        .map(|diagnostic| {
            (
                diagnostic["code"].as_str().unwrap_or_default().to_owned(),
                diagnostic["primary"]["path"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            )
        })
        .collect()
}

// An inherited default method, through every SAI operation.
const INHERITED_TYPES: &str = "trait Measure = {\
         let area(this): i32;\
         let doubled(this): i32 { return this.area() * 2; }\
     }\
     type Square = { side: i32; }\
     impl Square = { when Measure; }";
const INHERITED_SOURCE: &str =
    "impl Square = { when Measure { let area(this): i32 { return this.side * this.side; } } }\n\
     let main(): i32 { let s = Square { side: 3; }; return s.doubled(); }\n";
