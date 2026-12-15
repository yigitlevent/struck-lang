use super::*;

// 04 §12.01: ARM64 Linux lays out a C record as x86-64 Linux does.
#[test]
fn accepts_inspecting_a_layout_for_arm64_linux() {
    let project = temp_project(
        "@repr(C) type Bin = { header: i8; payload: f64; tail: u32; wide: i128; }",
        "let x: i32 = 0;",
    );
    let sai = sai(&project);
    let bin = call(
        &sai,
        "layout.inspect",
        json!({
            "type": { "module": "main", "name": "Bin" },
            "target": "aarch64-unknown-linux-gnu"
        }),
    );
    assert_eq!(bin["target"], "aarch64-unknown-linux-gnu", "{bin}");
    assert_eq!(
        (&bin["size"], &bin["alignment"], &bin["fields"][3]["offset"]),
        (&json!(48), &json!(16), &json!(32)),
        "{bin}"
    );
}

#[test]
fn accepts_inspecting_deterministic_record_layout_with_guarantee_kinds() {
    let project = temp_project(
        "type Point = { x: i32; y: i32; }\
         @repr(C)\
         type Bin = { header: i8; payload: f64; tail: u32; }",
        "let x: i32 = 0;",
    );
    let sai = sai(&project);
    let point = call(
        &sai,
        "layout.inspect",
        json!({
            "type": { "module": "main", "name": "Point" },
            "target": "x86_64-unknown-linux-gnu"
        }),
    );
    assert_eq!(point["representation"], "struck");
    assert_eq!(point["size"], 8);
    assert_eq!(point["alignment"], 4);
    assert_eq!(point["padding"], 0);
    assert_eq!(point["fields"][0]["name"], "x");
    assert_eq!(point["fields"][0]["offset"], 0);
    assert_eq!(point["fields"][1]["name"], "y");
    assert_eq!(point["fields"][1]["offset"], 4);
    assert_eq!(point["meta"]["truncated"], false);

    let boxed = call(
        &sai,
        "layout.inspect",
        json!({
            "type": { "module": "main", "name": "Bin" },
            "target": "x86_64-unknown-linux-gnu"
        }),
    );
    assert_eq!(boxed["representation"], "c");
    assert_eq!(boxed["size"], 24);
    assert_eq!(boxed["alignment"], 8);
    assert_eq!(boxed["padding"], 11);
    assert_eq!(boxed["fields"][1]["offset"], 8);
    assert_eq!(boxed["fields"][1]["padding"], 7);
    assert_eq!(boxed["fields"][2]["name"], "tail");
    assert_eq!(boxed["fields"][2]["offset"], 16);
    assert_eq!(
        boxed["fields"][2]["type"],
        json!({ "kind": "primitive", "name": "u32" })
    );

    let primitive = call(
        &sai,
        "layout.inspect",
        json!({
            "type": { "module": "builtin", "name": "i32" },
            "target": "x86_64-unknown-linux-gnu"
        }),
    );
    assert_eq!(primitive["size"], 4);
    assert_eq!(primitive["alignment"], 4);

    // Repeated queries return identical facts.
    let again = call(
        &sai,
        "layout.inspect",
        json!({
            "type": { "module": "main", "name": "Bin" },
            "target": "x86_64-unknown-linux-gnu"
        }),
    );
    assert_eq!(again, boxed);
    assert_eq!(primitive["fields"].as_array().unwrap().len(), 0);

    let typed = sai
        .call(SaiRequest::LayoutInspect(LayoutInspectParams {
            r#type: TypeRef {
                module: "main".to_owned(),
                name: "Point".to_owned(),
            },
            target: "x86_64-unknown-linux-gnu".to_owned(),
            output_budget: None,
            continuation: None,
            expected_snapshot: None,
        }))
        .unwrap();
    assert!(matches!(
        typed,
        SaiResponse::LayoutInspect(result) if result.size == 8
    ));
}

#[test]
fn accepts_applying_align_attributes_and_reports_invalid_ones() {
    let project = temp_project("@align(16)\ntype Vec3 = { x: f32; y: f32; z: f32; }", "");
    let facts = call(
        &sai(&project),
        "layout.inspect",
        json!({
            "type": { "module": "main", "name": "Vec3" },
            "target": "x86_64-unknown-linux-gnu"
        }),
    );
    assert_eq!(facts["size"], 16);
    assert_eq!(facts["alignment"], 16);
    assert_eq!(facts["padding"], 4);
    assert_eq!(facts["fields"][0]["offset"], 0);
    assert_eq!(facts["fields"][2]["offset"], 8);

    let bad = temp_project("@align(3)\ntype Vec3 = { x: f32; y: f32; z: f32; }", "");
    let Err(SaiCallError::Operation(error)) = sai(&bad).dispatch(
        "layout.inspect",
        json!({
            "type": { "module": "main", "name": "Vec3" },
            "target": "x86_64-unknown-linux-gnu"
        }),
    ) else {
        panic!("expected invalid alignment error");
    };
    assert_eq!(error.sai_code, "layout.invalid_alignment");
    assert_eq!(error.details["code"], "B0002");
}

#[test]
fn accepts_reporting_layout_errors_for_unsupported_targets_and_types() {
    // Unions are laid out; a generic type named
    // without its arguments is not.
    let project = temp_project(
        "type Shape<T> = | Empty | Circle { radius: T; }\
         type Point = { x: i32; y: i32; }",
        "let x: i32 = 0;",
    );
    let sai = sai(&project);
    for (params, expected) in [
        (
            json!({
                "type": { "module": "main", "name": "Point" },
                "target": "x86_64-unknown-linux-musl"
            }),
            "abi.target",
        ),
        (
            json!({
                "type": { "module": "main", "name": "Shape" },
                "target": "x86_64-unknown-linux-gnu"
            }),
            "layout.unsupported_type",
        ),
        (
            json!({
                "type": { "module": "main", "name": "Absent" },
                "target": "x86_64-unknown-linux-gnu"
            }),
            "type.not_found",
        ),
    ] {
        let Err(SaiCallError::Operation(error)) = sai.dispatch("layout.inspect", params) else {
            panic!("expected layout operation error");
        };
        assert_eq!(error.sai_code, expected);
    }
}

// Layout of a self-containing record is an error, not a crash.
#[test]
fn rejects_layout_inspect_records_that_contain_themselves() {
    let project = temp_project(
        "type L = { v: i32; next: L; }\
         type A = { b: B; } type B = { a: A; }",
        "",
    );
    let sai = sai(&project);
    for name in ["L", "A"] {
        let error = sai
            .dispatch(
                "layout.inspect",
                json!({
                    "type": { "module": "main", "name": name },
                    "target": "x86_64-unknown-linux-gnu"
                }),
            )
            .unwrap_err();
        assert!(
            format!("{error:?}").contains("layout.unsupported_type"),
            "{name}: {error:?}"
        );
    }
}

// A `.srd` overlay is checked as a schema, and it can fix
// an error that only exists on disk.
#[test]
fn accepts_code_check_treats_schema_overlays_as_schemas() {
    let project = temp_project(
        "type Point = { x: i32",
        "let main(move p: Point): i32 { return p.x; }",
    );
    let sai = sai(&project);
    let on_disk = call(
        &sai,
        "code.check",
        json!({ "project_root": project.0.to_string_lossy() }),
    );
    assert!(!on_disk["diagnostics"].as_array().unwrap().is_empty());

    let fixed = call(
        &sai,
        "code.check",
        json!({
            "project_root": project.0.to_string_lossy(),
            "sources": [{ "path": "types/main.srd", "source": "type Point = { x: i32; }" }]
        }),
    );
    assert_eq!(fixed["diagnostics"], json!([]), "{fixed}");
    assert_eq!(
        fixed["checked_files"],
        json!(["src/main.sr", "types/main.srd"])
    );
}

#[test]
fn rejects_code_check_overlays_outside_the_source_trees() {
    let project = temp_project(DEFAULT_TYPES, DEFAULT_SOURCE);
    let sai = sai(&project);
    for path in ["lib/main.sr", "src/main.srd", "main.sr"] {
        let error = sai
            .dispatch(
                "code.check",
                json!({
                    "project_root": project.0.to_string_lossy(),
                    "sources": [{ "path": path, "source": "" }]
                }),
            )
            .unwrap_err();
        assert!(
            format!("{error:?}").contains("project.invalid_source_path"),
            "{path}: {error:?}"
        );
    }
}

#[test]
fn accepts_giving_layout_field_types_as_type_exprs_from_1_5_0() {
    let project = temp_project(DEFAULT_TYPES, DEFAULT_SOURCE);
    let sai = sai(&project);
    let params = json!({ "type": { "module": "main", "name": "Point" }, "target": crate::layout::default_target().triple });
    initialize_at(&sai, "1.5.0");
    let layout = call(&sai, "layout.inspect", params.clone());
    assert_eq!(
        layout["fields"][0]["type"],
        json!({ "kind": "primitive", "name": "i32" }),
        "{layout}"
    );
    initialize_at(&sai, "1.4.0");
    let layout = call(&sai, "layout.inspect", params);
    assert_eq!(layout["fields"][0]["type"], "i32", "{layout}");
}

// What C sees of a table (04 §12.06).
#[test]
fn accepts_the_c_declaration_of_a_tables_columns() {
    let project = temp_project(
        "@repr(u8) type Kind = | Star = 1 | Planet;\n\
         type Vec2 = { x: f64; y: f64; }\n\
         @handles table Body { name: String; @flatten position: Vec2; mass: f64; kind: Kind; }\n\
         table Shape | Circle { radius: f64 } | Dot;",
        "let x: i32 = 0;",
    );
    let sai = sai(&project);
    initialize_at(&sai, "1.23.0");
    let body = layout_of(&sai, "Table<Body>");
    assert_eq!(
        body["c_declaration"],
        "typedef struct {\n  const double *position_x;\n  const double *position_y;\n  const double *mass;\n  const uint8_t *kind;\n  size_t count;\n  const struck_handles *handles;\n} BodyColumns;\n\
         typedef struct {\n  double *position_x;\n  double *position_y;\n  double *mass;\n  uint8_t *kind;\n  size_t count;\n  const struck_handles *handles;\n} BodyColumnsMut;\n",
        "the read and writable records, `name` left out {body}"
    );
    let shapes = layout_of(&sai, "Table<Shape>")["c_declaration"].clone();
    let shapes = shapes.as_str().unwrap_or_default();
    assert!(
        shapes.contains("} ShapeCircleColumns;")
            && shapes
                .contains("  ShapeCircleColumns Circle;\n  ShapeDotColumns Dot;\n} ShapeColumns;"),
        "a record of the variants' records {shapes}"
    );
    let point = layout_of(&sai, "Vec2");
    assert!(point.get("c_declaration").is_none(), "only tables {point}");

    initialize_at(&sai, "1.22.0");
    let before = layout_of(&sai, "Table<Body>");
    assert!(
        before.get("c_declaration").is_none(),
        "not before 1.23.0 {before}"
    );
}
