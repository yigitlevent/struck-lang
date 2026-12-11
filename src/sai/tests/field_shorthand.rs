//! 06 §15.08 "Field shorthand": tools see the field a shorthand reads.

use super::*;

const TYPES: &str = "type Player = { health: i32; score: i32; }\n";

const SOURCE: &str = "let half(n: i32): Option<i32> {\n\
      if (n % 2 == 0) { return Option.Some { value: n / 2 }; }\n\
      return Option.None;\n\
    }\n\
    let quarter(n: i32): Option<i32> { return half(n) |> try |> half($); }\n\
    let healthOf(p: Player): i32 { return p.health; }\n\
    let main(): i32 {\n\
      let mut players: Vec<Player> = Vec.new();\n\
      players |> push(mut $, Player { health: 3; score: 10 });\n\
      return players |> filter(.health > 0) |> map(.score) |> sum;\n\
    }\n";

fn at(sai: &Sai, needle: &str) -> Value {
    let offset = SOURCE.find(needle).expect("needle");
    call(
        sai,
        "symbol.at",
        json!({ "path": "src/main.sr", "offset": offset }),
    )
}

#[test]
fn accepts_hover_on_a_shorthand_as_the_field_it_reads() {
    let project = temp_project(TYPES, SOURCE);
    let sai = sai(&project);
    for (needle, field) in [("health > 0", "health"), ("score) |>", "score")] {
        let target = &at(&sai, needle)["target"];
        assert_eq!(target["kind"], json!("field"), "{needle}: {target}");
        assert_eq!(target["name"], json!(field), "{target}");
        assert_eq!(
            range_text(TYPES, SOURCE, &target["range"]),
            field,
            "{target}"
        );
        assert_eq!(target["type"]["name"], json!("i32"), "{target}");
        let declared = &target["declarations"][0];
        assert_eq!(declared["path"], json!("types/main.srd"), "{target}");
    }
}

#[test]
fn accepts_references_that_find_the_shorthand_and_the_access() {
    let project = temp_project(TYPES, SOURCE);
    let sai = sai(&project);
    let offset = SOURCE.find("health > 0").expect("needle");
    let result = call(
        &sai,
        "symbol.references",
        json!({ "path": "src/main.sr", "offset": offset }),
    );
    let uses: Vec<(&str, &str)> = result["references"]
        .as_array()
        .expect("references")
        .iter()
        .filter(|reference| reference["declaration"] == json!(false))
        .map(|reference| {
            let range = &reference["range"];
            (
                range["path"].as_str().unwrap(),
                range_text(TYPES, SOURCE, range),
            )
        })
        .collect();
    assert_eq!(
        uses,
        [
            ("src/main.sr", "health"),
            ("src/main.sr", "health"),
            ("src/main.sr", "health")
        ],
        "`p.health`, the literal's `health` and `.health`: {result}"
    );
}
