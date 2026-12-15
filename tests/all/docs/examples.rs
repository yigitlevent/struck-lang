//! Every Struck example of `docs/learn/` and `docs/design/` gives the codes
//! its `// XNNNN` comments pin, on those lines, and nothing else (AGENTS.md
//! "Design pages").
//!
//! A fenced block is a unit: `struck` is written to `src/main.sr`,
//! `struck-types` to `types/main.srd` and `struck-tests` to
//! `tests/main.tests.sr`, or to the path `file=PATH` gives. A unit is
//! checked with the page's `struck-types` blocks that pin nothing, unless
//! it says `alone`, and with each block it names by `uses=ID` (a block takes
//! a name with `id=ID`). Blocks for one file are joined in page order.
//! `struck-sketch` is shown and never checked.
//!
//! With `STRUCK_DOCS_ONLY=<text>,…`, only pages whose path holds one of the
//! texts are checked.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use struck_lang::sai::Sai;

/// One fenced block of a page.
#[derive(Clone, Debug)]
struct Block {
    kind: String,
    /// The page line of the block's first line of code, counted from 1.
    first_line: usize,
    lines: Vec<String>,
    id: Option<String>,
    uses: Vec<String>,
    file: Option<String>,
    alone: bool,
}

impl Block {
    fn path(&self) -> String {
        self.file.clone().unwrap_or_else(|| {
            match self.kind.as_str() {
                "struck-types" => "types/main.srd",
                "struck-tests" => "tests/main.tests.sr",
                _ => "src/main.sr",
            }
            .to_owned()
        })
    }

    /// The `(line in the block, code)` pairs its comments pin.
    fn pins(&self) -> BTreeSet<(usize, String)> {
        let mut pins = BTreeSet::new();
        for (index, line) in self.lines.iter().enumerate() {
            for code in pinned_codes(line) {
                pins.insert((index + 1, code));
            }
        }
        pins
    }
}

/// The codes a line's comment starts with: `// O0004`, `// T0045: …`,
/// `// O0003, O0010`. A code named later in the comment's prose is not a
/// pin.
fn pinned_codes(line: &str) -> Vec<String> {
    let Some(start) = line.find("//") else {
        return Vec::new();
    };
    let mut rest = line[start + 2..].trim_start();
    let mut codes = Vec::new();
    loop {
        let bytes = rest.as_bytes();
        let is_code = bytes.len() >= 5
            && b"LPRTOUABFMVW".contains(&bytes[0])
            && bytes[1..5].iter().all(u8::is_ascii_digit)
            && bytes
                .get(5)
                .is_none_or(|next| !next.is_ascii_alphanumeric());
        if !is_code {
            break;
        }
        codes.push(rest[..5].to_owned());
        rest = rest[5..].trim_start();
        if let Some(after) = rest.strip_prefix(',') {
            rest = after.trim_start();
        } else if let Some(after) = rest.strip_prefix("and ") {
            rest = after.trim_start();
        } else {
            break;
        }
    }
    codes
}

const CHECKED: [&str; 3] = ["struck", "struck-types", "struck-tests"];

fn blocks_of(text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut open: Option<Block> = None;
    for (index, line) in text.lines().enumerate() {
        let trimmed = line.trim_start();
        if let Some(block) = open.as_mut() {
            if trimmed.starts_with("```") {
                blocks.push(open.take().expect("a block is open"));
            } else {
                block.lines.push(line.to_owned());
            }
            continue;
        }
        let Some(info) = trimmed.strip_prefix("```") else {
            continue;
        };
        let mut words = info.split_whitespace();
        let kind = words.next().unwrap_or("").to_owned();
        let mut block = Block {
            kind,
            first_line: index + 2,
            lines: Vec::new(),
            id: None,
            uses: Vec::new(),
            file: None,
            alone: false,
        };
        for word in words {
            if let Some(id) = word.strip_prefix("id=") {
                block.id = Some(id.to_owned());
            } else if let Some(used) = word.strip_prefix("uses=") {
                block.uses.push(used.to_owned());
            } else if let Some(file) = word.strip_prefix("file=") {
                block.file = Some(file.to_owned());
            } else if word == "alone" {
                block.alone = true;
            }
        }
        open = Some(block);
    }
    blocks
}

/// A block every unit of its page is checked with: a `struck-types` block,
/// or a `struck` block of `impl` declarations only (the bodies of the
/// signatures a types block gives), that pins nothing and has no name or
/// file of its own.
fn is_shared(block: &Block) -> bool {
    if block.id.is_some() || block.file.is_some() || !block.pins().is_empty() {
        return false;
    }
    match block.kind.as_str() {
        "struck-types" => true,
        "struck" => {
            let mut items = block
                .lines
                .iter()
                .filter(|line| !line.starts_with(' ') && !line.starts_with('}'))
                .filter(|line| !line.trim().is_empty() && !line.trim_start().starts_with("//"));
            let mut any = false;
            let only_impls = items.all(|line| {
                any = true;
                line.starts_with("impl")
            });
            any && only_impls
        }
        _ => false,
    }
}

/// What a block declares: its types, traits, tables and functions by name,
/// each method as `Type.method` and each `when` section as `Type:Trait`.
/// Two blocks of one file that declare one name are never joined.
fn declared_names(block: &Block) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut target: Option<String> = None;
    for line in &block.lines {
        let mut code = line.split("//").next().unwrap_or("");
        let top = !code.starts_with(' ');
        // Attributes before a declaration on its line: `@repr(C) type Point`.
        while let Some(rest) = code.trim_start().strip_prefix('@') {
            let name_end = rest
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .unwrap_or(rest.len());
            let after = &rest[name_end..];
            code = match after.strip_prefix('(') {
                Some(arguments) => arguments.split_once(')').map_or("", |(_, rest)| rest),
                None => after,
            };
        }
        let words: Vec<&str> = code
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .filter(|word| !word.is_empty())
            .collect();
        if top {
            target = None;
            match words.as_slice() {
                ["impl", rest @ ..] => {
                    target = rest
                        .iter()
                        .find(|word| {
                            word.chars().next().is_some_and(char::is_uppercase)
                                || ["i32", "i64", "u8", "u32", "f32", "f64", "bool", "str"]
                                    .contains(word)
                        })
                        .map(|word| (*word).to_owned());
                    if let Some(position) = words.iter().position(|word| *word == "when") {
                        if let (Some(target), Some(name)) = (&target, words.get(position + 1)) {
                            names.insert(format!("{target}:{name}"));
                        }
                    }
                }
                [first, name, ..] | ["pub", first, name, ..]
                    if ["type", "trait", "table", "let"].contains(first) =>
                {
                    names.insert((*name).to_owned());
                }
                _ => {}
            }
            if !code.trim_end().ends_with('{') && !code.contains("= {") {
                target = None;
            }
            continue;
        }
        let Some(target) = &target else {
            continue;
        };
        match words.as_slice() {
            ["let", "mut", name, ..] | ["let", name, ..] => {
                names.insert(format!("{target}.{name}"));
            }
            ["when", name, ..] => {
                names.insert(format!("{target}:{name}"));
            }
            _ => {}
        }
    }
    names
}

/// Where each block of a unit lands: its file and its first line there.
struct Placed {
    block: usize,
    path: String,
    first: usize,
}

/// A failure of one unit, as the report prints it.
fn check_unit(page: &str, blocks: &[Block], unit: usize, root: &Path) -> Option<String> {
    let own = &blocks[unit];
    let mut members: BTreeSet<usize> = BTreeSet::new();
    members.insert(unit);
    let mut declared: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    declared.insert(own.path(), declared_names(own));
    if !own.alone {
        // The nearest shared block before the unit first, then those after
        // it: a page that shows a type twice gets the version the unit
        // follows.
        let mut order: Vec<usize> = (0..unit).rev().collect();
        order.extend(unit + 1..blocks.len());
        for index in order {
            let block = &blocks[index];
            if !is_shared(block) {
                continue;
            }
            let names = declared_names(block);
            let file = declared.entry(block.path()).or_default();
            if names.is_disjoint(file) {
                file.extend(names);
                members.insert(index);
            }
        }
    }
    let mut pending: Vec<String> = own.uses.clone();
    let mut seen_names = BTreeSet::new();
    while let Some(name) = pending.pop() {
        if !seen_names.insert(name.clone()) {
            continue;
        }
        match blocks
            .iter()
            .position(|block| block.id.as_deref() == Some(name.as_str()))
        {
            Some(index) => {
                members.insert(index);
                pending.extend(blocks[index].uses.clone());
            }
            None => {
                return Some(format!(
                    "{page}:{} uses `{name}`, which no block of the page names",
                    own.first_line
                ))
            }
        }
    }
    // Write the files: each file's blocks in page order.
    let mut files: BTreeMap<String, String> = BTreeMap::new();
    let mut placed = Vec::new();
    for &index in &members {
        let block = &blocks[index];
        let path = block.path();
        let text = files.entry(path.clone()).or_default();
        let first = text.lines().count() + 1;
        placed.push(Placed {
            block: index,
            path,
            first,
        });
        for line in &block.lines {
            text.push_str(line);
            text.push('\n');
        }
    }
    if fs::remove_dir_all(root).is_err() && root.exists() {
        return Some(format!(
            "{}: can't clear the scratch project",
            root.display()
        ));
    }
    for (path, text) in &files {
        let full = root.join(path);
        fs::create_dir_all(full.parent().expect("a file has a folder")).expect("a scratch folder");
        fs::write(&full, text).expect("a scratch file");
    }
    if !files.contains_key("src/main.sr") {
        fs::create_dir_all(root.join("src")).expect("a scratch folder");
    }
    let result = Sai::new(root).dispatch(
        "code.check",
        serde_json::json!({
            "project_root": root.display().to_string(),
            "output_budget": { "max_items": 2000, "max_bytes": 4_194_304 },
        }),
    );
    let payload = match result {
        Ok(payload) => payload,
        Err(error) => {
            return Some(format!(
                "{page}:{} code.check failed: {error:?}",
                own.first_line
            ))
        }
    };
    // Each diagnostic, as the block it falls in and the line there.
    let mut got: BTreeMap<usize, BTreeSet<(usize, String)>> = BTreeMap::new();
    let mut outside = Vec::new();
    for diagnostic in payload["diagnostics"].as_array().into_iter().flatten() {
        let code = diagnostic["code"].as_str().unwrap_or("?").to_owned();
        let path = diagnostic["primary"]["path"].as_str().unwrap_or("");
        let start = diagnostic["primary"]["start_byte"].as_u64().unwrap_or(0) as usize;
        let line = files.get(path).map(|text| {
            text.get(..start.min(text.len()))
                .map_or(1, |before| before.matches('\n').count() + 1)
        });
        let found = line.and_then(|line| {
            placed.iter().find_map(|place| {
                let count = blocks[place.block].lines.len();
                (place.path == path && line >= place.first && line < place.first + count)
                    .then(|| (place.block, line - place.first + 1))
            })
        });
        match found {
            Some((block, line)) => {
                got.entry(block).or_default().insert((line, code));
            }
            None => outside.push(format!(
                "{code} at {path}{}",
                line.map(|line| format!(":{line}")).unwrap_or_default()
            )),
        }
    }
    // A page shows a type's signatures in one block and their bodies in
    // another, or not at all: a `struck-types` block that is context, or a
    // unit with no `struck` block beside it, is not asked for the bodies.
    let bodies = members.iter().any(|&index| blocks[index].kind == "struck");
    for (&block, found) in &mut got {
        if blocks[block].kind == "struck-types" && (block != unit || !bodies) {
            let pins = blocks[block].pins();
            found.retain(|pin| pins.contains(pin) || !UNSHOWN_BODY.contains(&pin.1.as_str()));
        }
    }
    let mut problems = Vec::new();
    let own_got = got.remove(&unit).unwrap_or_default();
    let own_pins = own.pins();
    if own_got != own_pins {
        problems.push(format!(
            "pins {} gives {}",
            shown(&own_pins),
            shown(&own_got)
        ));
    }
    for (block, found) in got {
        let pins = blocks[block].pins();
        let extra: BTreeSet<_> = found.difference(&pins).cloned().collect();
        if !extra.is_empty() {
            problems.push(format!(
                "context block at line {} gives {}",
                blocks[block].first_line,
                shown(&extra)
            ));
        }
    }
    if !outside.is_empty() {
        problems.push(format!("outside the blocks: {}", outside.join(", ")));
    }
    (!problems.is_empty()).then(|| {
        format!(
            "{page}:{} [{}] {}",
            own.first_line,
            own.kind,
            problems.join("; ")
        )
    })
}

/// The codes of a signature whose body the page does not show: R0013 (a
/// method), R0016 (a module) and T0040 (a trait's item).
const UNSHOWN_BODY: [&str; 3] = ["R0013", "R0016", "T0040"];

fn shown(pins: &BTreeSet<(usize, String)>) -> String {
    if pins.is_empty() {
        return "nothing".to_owned();
    }
    pins.iter()
        .map(|(line, code)| format!("{code}@{line}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The parts the examples are checked in, each a test of its own, so that
/// none takes more than the suite's time limit alone (AGENTS.md "Heavy
/// runs"): a part is the pages under its folders of `docs/`. Every page is
/// in exactly one part.
const PARTS: [(&str, &[&str]); 4] = [
    ("learn", &["learn/"]),
    ("memory", &["design/02-memory/"]),
    ("syntax", &["design/06-syntax/", "design/07-validation/"]),
    (
        "design",
        &[
            "design/00-intro.md",
            "design/01-foundation/",
            "design/03-functional/",
            "design/04-compiler/",
            "design/05-tooling/",
        ],
    ),
];

/// Every page with examples, as its path under `docs/` with `/` between
/// folders.
fn all_example_pages() -> Vec<String> {
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs");
    let mut pages = Vec::new();
    super::files_with(&docs.join("learn"), &["md"], &mut pages);
    super::files_with(&docs.join("design"), &["md"], &mut pages);
    pages
        .iter()
        .map(|page| {
            let relative = page.strip_prefix(&docs).unwrap_or(page);
            relative
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/")
        })
        .collect()
}

/// The parts that hold `page`.
fn parts_of(page: &str) -> Vec<&'static str> {
    PARTS
        .iter()
        .filter(|(_, folders)| folders.iter().any(|folder| page.starts_with(folder)))
        .map(|(name, _)| *name)
        .collect()
}

/// The pages of `part`, less those `STRUCK_DOCS_ONLY` leaves out.
fn example_pages(part: &str) -> Vec<PathBuf> {
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs");
    let only = std::env::var("STRUCK_DOCS_ONLY").unwrap_or_default();
    let wanted: Vec<&str> = only.split(',').filter(|text| !text.is_empty()).collect();
    all_example_pages()
        .into_iter()
        .filter(|page| parts_of(page).contains(&part))
        .map(|page| docs.join(page))
        .filter(|page| {
            let shown = page.display().to_string();
            wanted.is_empty() || wanted.iter().any(|text| shown.contains(text))
        })
        .collect()
}

#[test]
fn accepts_every_example_page_in_exactly_one_part() {
    let wrong: Vec<String> = all_example_pages()
        .into_iter()
        .filter_map(|page| {
            let parts = parts_of(&page);
            (parts.len() != 1).then(|| format!("{page}: in {parts:?}"))
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "each page of `docs/learn/` and `docs/design/` is in exactly one part of `PARTS`:\n{}",
        wrong.join("\n")
    );
}

#[test]
fn accepts_every_learn_example_with_the_codes_it_pins() {
    check_part("learn");
}

#[test]
fn accepts_every_memory_example_with_the_codes_it_pins() {
    check_part("memory");
}

#[test]
fn accepts_every_syntax_example_with_the_codes_it_pins() {
    check_part("syntax");
}

#[test]
fn accepts_every_other_design_example_with_the_codes_it_pins() {
    check_part("design");
}

/// Checks every example of the pages of `part`.
fn check_part(part: &str) {
    let docs = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut units: Vec<(String, Vec<Block>, usize)> = Vec::new();
    for page in example_pages(part) {
        let text = fs::read_to_string(&page).expect("the page is readable");
        let blocks: Vec<Block> = blocks_of(&text)
            .into_iter()
            .filter(|block| CHECKED.contains(&block.kind.as_str()) || block.kind == "struck-sketch")
            .collect();
        let shown = page
            .strip_prefix(docs)
            .unwrap_or(&page)
            .display()
            .to_string();
        for (index, block) in blocks.iter().enumerate() {
            if CHECKED.contains(&block.kind.as_str()) {
                units.push((shown.clone(), blocks.clone(), index));
            }
        }
    }
    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(4, usize::from);
    let scratch = std::env::temp_dir().join(format!(
        "struck-docs-examples-{part}-{}",
        std::process::id()
    ));
    let mut failures: Vec<String> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|worker| {
                let (units, next, scratch) = (&units, &next, &scratch);
                std::thread::Builder::new()
                    .stack_size(256 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        let root = scratch.join(worker.to_string());
                        let mut found = Vec::new();
                        loop {
                            let index = next.fetch_add(1, Ordering::Relaxed);
                            let Some((page, blocks, unit)) = units.get(index) else {
                                break;
                            };
                            found.extend(check_unit(page, blocks, *unit, &root));
                        }
                        found
                    })
                    .expect("a worker thread starts")
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| handle.join().expect("a worker finishes"))
            .collect()
    });
    let _ = fs::remove_dir_all(&scratch);
    failures.sort();
    assert!(
        failures.is_empty(),
        "{} of {} docs examples don't give the codes they pin (AGENTS.md \"Design pages\"):\n{}",
        failures.len(),
        units.len(),
        failures.join("\n")
    );
}

#[test]
fn accepts_pins_at_the_start_of_a_comment_only() {
    assert_eq!(pinned_codes("  x = 1; // O0004"), ["O0004"]);
    assert_eq!(
        pinned_codes("// T0045: no impl (and T0003 for `F`)"),
        ["T0045"]
    );
    assert_eq!(pinned_codes("f(); // O0003, O0010"), ["O0003", "O0010"]);
    assert!(pinned_codes("// the `Make<f32>` impl").is_empty());
    assert!(pinned_codes("let a = 1;").is_empty());
}

#[test]
fn accepts_a_declaration_after_attributes_on_its_line() {
    let block = &blocks_of("```struck-types\n@repr(C) type Point = { x: f32; }\n```\n")[0];
    let names = declared_names(block);
    assert!(
        names.contains("Point"),
        "the attribute is not the name {names:?}"
    );
}
