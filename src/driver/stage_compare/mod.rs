//! The comparison of a stage of `compiler/`, the compiler written in
//! Struck, with this compiler's (04 §11.01.01): both print the stage's text
//! for each input, and the texts must be equal.
//!
//! The Struck side is a native program run as `<program> stage <name>
//! <file>…`, which prints `== <file>` and then the text for each file. The
//! Rust side is `driver::stage::stage_text`.

#[cfg(test)]
mod tests;

use crate::source::SourceFile;
use crate::test_support::{for_each_fixture, Rng, TempProject};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Fuzz mutants among the inputs, unless `STRUCK_FUZZ_CASES` says otherwise.
const MUTANTS: usize = 400;
/// Inputs per run of the Struck program.
const BATCH: usize = 64;
/// Projects per run of the Struck program: few enough that every core gets
/// some.
const PROJECT_BATCH: usize = 8;

/// One text a stage runs on.
pub(crate) struct StageInput {
    /// What a failure calls it: a path from the repository root, a docs
    /// block or a fuzz case.
    pub name: String,
    pub text: String,
    /// Whether it is a `.srd` file.
    pub schema: bool,
}

/// The Rust tests among `rust` (the texts of test files) with no test of
/// the same name in camel case among `struck` (the texts of `.tests.sr`
/// files): every test of a ported stage has a counterpart, or a comment
/// line that starts with its name and says what replaces it (04 §11.01.01).
/// The tests of a `mod sweep` compare the two compilers and have none.
pub(crate) fn missing_counterparts(rust: &[&str], struck: &[&str]) -> Vec<String> {
    let named: std::collections::BTreeSet<&str> = struck
        .iter()
        .flat_map(|text| text.lines())
        .filter_map(|line| {
            // A test, or a comment that names a replacement:
            // `// acceptsAB: not ported, …`.
            match (line.strip_prefix("test \""), line.strip_prefix("// ")) {
                (Some(rest), _) => rest.split('"').next(),
                (None, Some(rest)) => rest.split_once(':').map(|(name, _)| name),
                (None, None) => None,
            }
        })
        .collect();
    let mut missing = Vec::new();
    for text in rust {
        let text = text.split("mod sweep").next().unwrap_or_default();
        let mut after_test = false;
        for line in text.lines().map(str::trim) {
            if line == "#[test]" {
                after_test = true;
            } else if let (true, Some(rest)) = (after_test, line.strip_prefix("fn ")) {
                after_test = false;
                let name = rest.split('(').next().unwrap_or_default();
                if !named.contains(camel_case(name).as_str()) {
                    missing.push(name.to_owned());
                }
            }
        }
    }
    missing
}

/// `accepts_two_words` as `acceptsTwoWords`.
fn camel_case(name: &str) -> String {
    let mut out = String::new();
    for (index, word) in name.split('_').enumerate() {
        let mut chars = word.chars();
        match (index, chars.next()) {
            (0, Some(first)) => out.push(first),
            (_, Some(first)) => out.extend(first.to_uppercase()),
            (_, None) => {}
        }
        out.push_str(chars.as_str());
    }
    out
}

/// A native program built from a Struck project, in a directory removed
/// with it when it has one.
pub(crate) struct StageProgram {
    _directory: Option<TempProject>,
    pub path: PathBuf,
}

/// `compiler/` built natively at `-O2`; `None` without `clang`. Each stage
/// comparison checks the prelude again for every project, and `-O0` takes
/// 3.4 times as long. Every test of a run shares one build, kept in
/// `target/stage-compiler/` until the next run replaces it: the native
/// tests compare their programs' LLVM text throughout a run, and a build
/// takes minutes. `None` too unless `STRUCK_COMPARE=1`: the comparisons
/// run only when asked for.
pub(crate) fn struck_compiler() -> Option<&'static StageProgram> {
    if std::env::var("STRUCK_COMPARE").as_deref() != Ok("1") {
        return None;
    }
    static BUILT: OnceLock<Option<StageProgram>> = OnceLock::new();
    BUILT
        .get_or_init(|| {
            let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
            let folder = manifest.join("target/stage-compiler");
            std::fs::create_dir_all(&folder).unwrap();
            // Built under a name of its own, then renamed, so a run that
            // starts meanwhile never reads half a file.
            let building = folder.join(format!("program-{}", std::process::id()));
            build_at(&manifest.join("compiler"), "-O2", &building)?;
            let path = folder.join("program");
            std::fs::rename(&building, &path).unwrap();
            Some(StageProgram {
                _directory: None,
                path,
            })
        })
        .as_ref()
}

/// The project at `root` built natively with `optimize`; `None` without
/// `clang`. Its `print` writes plain lines.
pub(crate) fn build_program(root: &Path, optimize: &str) -> Option<StageProgram> {
    let directory = TempProject::new("stage-program");
    let path = directory.path().join("program");
    build_at(root, optimize, &path)?;
    Some(StageProgram {
        _directory: Some(directory),
        path,
    })
}

/// [`build_program`] into the file `path`.
fn build_at(root: &Path, optimize: &str, path: &Path) -> Option<()> {
    if !crate::native::clang_available() {
        return None;
    }
    let loaded = crate::project::load_project(root).unwrap();
    let options = crate::native::BuildOptions {
        optimize: optimize.to_owned(),
        standalone: true,
        ..crate::native::BuildOptions::default()
    };
    let built = super::on_large_stack({
        let path = path.to_owned();
        move || {
            let checked = super::check_project(loaded);
            crate::native::build_for(&checked, Some("main"), &options, &path)
        }
    });
    assert!(
        built.is_ok(),
        "{} builds natively: {built:?}",
        root.display()
    );
    Some(())
}

/// The inputs every stage is compared on: each `.sr` and `.srd` file of the
/// fixtures, and `compiler/` (with the standard library), each Struck block of the
/// docs, and fuzz mutants.
pub(crate) fn stage_inputs() -> Vec<StageInput> {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut inputs = Vec::new();
    for folder in ["tests/fixtures", "compiler"] {
        let mut files = Vec::new();
        sources(&manifest.join(folder), &mut files);
        for file in files {
            inputs.push(StageInput {
                name: file.strip_prefix(manifest).unwrap().display().to_string(),
                text: std::fs::read_to_string(&file).unwrap(),
                schema: file.extension().is_some_and(|e| e == "srd"),
            });
        }
    }
    for folder in ["docs/learn", "docs/design"] {
        let mut pages = Vec::new();
        markdown(&manifest.join(folder), &mut pages);
        for page in pages {
            let name = page.strip_prefix(manifest).unwrap().display().to_string();
            docs_blocks(&name, &std::fs::read_to_string(&page).unwrap(), &mut inputs);
        }
    }
    let corpus = crate::sai::fuzz_tests::corpus();
    let mutants = crate::test_support::fuzz_cases(MUTANTS);
    let mut rng = Rng::from_env(0x5eed_1e8e);
    for case in 0..mutants {
        let original = &corpus[rng.below(corpus.len())];
        let donor = &corpus[rng.below(corpus.len())].code;
        inputs.push(StageInput {
            name: format!("fuzz case {case}"),
            text: crate::sai::fuzz_tests::mutate(&mut rng, &original.code, donor),
            schema: false,
        });
    }
    inputs
}

/// Every `.sr` and `.srd` file under `directory`, in path order, leaving
/// out build output.
fn sources(directory: &Path, out: &mut Vec<PathBuf>) {
    for path in entries(directory) {
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name != ".out") {
                sources(&path, out);
            }
        } else if path
            .extension()
            .is_some_and(|extension| extension == "sr" || extension == "srd")
        {
            out.push(path);
        }
    }
}

fn markdown(directory: &Path, out: &mut Vec<PathBuf>) {
    for path in entries(directory) {
        if path.is_dir() {
            markdown(&path, out);
        } else if path.extension().is_some_and(|extension| extension == "md") {
            out.push(path);
        }
    }
}

fn entries(directory: &Path) -> Vec<PathBuf> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();
    entries
}

/// Each `struck`, `struck-types`, `struck-tests` and `struck-sketch` block
/// of the page `name`.
fn docs_blocks(name: &str, page: &str, out: &mut Vec<StageInput>) {
    let mut block: Option<(bool, String)> = None;
    let mut count = 0;
    for line in page.lines() {
        let fence = line.trim_start();
        match &mut block {
            None => {
                let language = fence
                    .strip_prefix("```")
                    .and_then(|rest| rest.split_whitespace().next());
                if let Some(
                    language @ ("struck" | "struck-types" | "struck-tests" | "struck-sketch"),
                ) = language
                {
                    block = Some((language == "struck-types", String::new()));
                }
            }
            Some((schema, text)) => {
                if fence.starts_with("```") {
                    count += 1;
                    out.push(StageInput {
                        name: format!("{name} block {count}"),
                        text: std::mem::take(text),
                        schema: *schema,
                    });
                    block = None;
                } else {
                    text.push_str(line);
                    text.push('\n');
                }
            }
        }
    }
}

/// The failures of `program`'s `stage` against `rust` on `inputs`, in the
/// inputs' order: each names its input and the first line that differs, or
/// says how the program ended. The inputs are split over one program per
/// core; when a program dies, the inputs it had not finished each run in a
/// program of their own, so a crash fails only the input that crashes.
pub(crate) fn compare_stage(
    program: &Path,
    stage: &str,
    inputs: &[StageInput],
    rust: impl Fn(&SourceFile) -> String + Sync,
) -> Vec<String> {
    let scratch = TempProject::new("stage-inputs");
    let paths: Vec<PathBuf> = inputs
        .iter()
        .enumerate()
        .map(|(index, input)| {
            let extension = if input.schema { "srd" } else { "sr" };
            let relative = format!("inputs/{index}.{extension}");
            scratch.write(&relative, &input.text);
            scratch.path().join(relative)
        })
        .collect();
    let batches: Vec<Vec<usize>> = (0..inputs.len())
        .collect::<Vec<_>>()
        .chunks(BATCH)
        .map(<[usize]>::to_vec)
        .collect();
    let compare = |index: usize, struck: &str| -> Option<String> {
        let source = SourceFile::new(
            paths[index].display().to_string(),
            inputs[index].text.clone(),
        )
        .unwrap();
        difference(&inputs[index].name, struck, &rust(&source))
    };
    for_each_fixture(
        &batches,
        |batch| format!("inputs {} to {}", batch[0], batch[batch.len() - 1]),
        |batch| {
            let (printed, finished) = run(program, stage, batch, &paths);
            let mut failures = Vec::new();
            for (at, &index) in batch.iter().enumerate() {
                let text = match &printed[at] {
                    Some(text) => text.clone(),
                    None if finished => String::new(),
                    None => match run(program, stage, &[index], &paths) {
                        (printed, true) => printed[0].clone().unwrap_or_default(),
                        (_, false) => {
                            failures.push(format!(
                                "{}: the Struck program ended without finishing it",
                                inputs[index].name
                            ));
                            continue;
                        }
                    },
                };
                failures.extend(compare(index, &text));
            }
            failures
        },
    )
    .into_iter()
    .flatten()
    .collect()
}

/// The project folders the project loader's stage runs on: every
/// conformance fixture, every package and example of the repository, and
/// `compiler/`.
pub(crate) fn project_inputs() -> Vec<PathBuf> {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut roots = Vec::new();
    for concern in entries(&manifest.join("tests/fixtures/conformance")) {
        for side in ["valid", "invalid"].map(|side| concern.join(side)) {
            if !side.is_dir() {
                continue;
            }
            roots.extend(entries(&side).into_iter().filter(|path| path.is_dir()));
        }
    }
    for folder in ["packages", "examples"] {
        roots.extend(
            entries(&manifest.join(folder))
                .into_iter()
                .filter(|path| path.is_dir()),
        );
    }
    roots.push(manifest.join("compiler"));
    roots
}

/// [`compare_stage`] for a stage that reads project folders: each of
/// `roots` is given to the Struck program as it is. The two sides of a
/// batch run at once: on `compiler/` each takes minutes.
pub(crate) fn compare_projects(
    program: &Path,
    stage: &str,
    roots: &[PathBuf],
    rust: impl Fn(&Path) -> String + Sync,
) -> Vec<String> {
    let batches: Vec<Vec<usize>> = (0..roots.len())
        .collect::<Vec<_>>()
        .chunks(PROJECT_BATCH)
        .map(<[usize]>::to_vec)
        .collect();
    for_each_fixture(
        &batches,
        |batch| format!("projects {} to {}", batch[0], batch[batch.len() - 1]),
        |batch| {
            let ((printed, finished), expected) = std::thread::scope(|scope| {
                let struck = scope.spawn(|| run(program, stage, batch, roots));
                let expected: Vec<String> =
                    batch.iter().map(|&index| rust(&roots[index])).collect();
                (struck.join().unwrap(), expected)
            });
            batch
                .iter()
                .enumerate()
                .filter_map(|(at, &index)| {
                    let name = roots[index].display().to_string();
                    match &printed[at] {
                        Some(text) => difference(&name, text, &expected[at]),
                        None if finished => difference(&name, "", &expected[at]),
                        None => Some(format!(
                            "{name}: the Struck program ended without finishing it"
                        )),
                    }
                })
                .collect::<Vec<_>>()
        },
    )
    .into_iter()
    .flatten()
    .collect()
}

/// How the Struck compiler's `stage` text of the project at `root`
/// differs from `rust`'s; `None` when they agree or without `clang`.
pub(crate) fn struck_difference(stage: &str, root: &Path, rust: &str) -> Option<String> {
    let compiler = struck_compiler()?;
    let roots = [root.to_owned()];
    let (printed, finished) = run(&compiler.path, stage, &[0], &roots);
    let name = root.display().to_string();
    match &printed[0] {
        Some(text) => difference(&name, text, rust),
        None if finished => difference(&name, "", rust),
        None => Some(format!(
            "{name}: the Struck program ended without finishing it"
        )),
    }
}

/// Runs `program stage <stage>` on the inputs of `batch`: the text it
/// printed for each input it finished, and whether it ended well. An
/// input's text runs from its `== <file>` line to the next input's, so one
/// is finished when the next one's line follows it, or when the program
/// ended well.
fn run(
    program: &Path,
    stage: &str,
    batch: &[usize],
    paths: &[PathBuf],
) -> (Vec<Option<String>>, bool) {
    let files: Vec<&PathBuf> = batch.iter().map(|&index| &paths[index]).collect();
    let output = Command::new(program)
        .args(["stage", stage])
        .args(&files)
        .output()
        .unwrap();
    let finished = output.status.success();
    let printed = String::from_utf8_lossy(&output.stdout);
    let headers: Vec<String> = files
        .iter()
        .map(|path| format!("== {}\n", path.display()))
        .collect();
    let starts: Vec<Option<usize>> = headers.iter().map(|header| printed.find(header)).collect();
    let texts = (0..files.len())
        .map(|at| {
            let start = starts[at]? + headers[at].len();
            let end = match starts.get(at + 1) {
                Some(Some(next)) => *next,
                _ if finished => printed.len(),
                _ => return None,
            };
            let text = &printed[start..end.max(start)];
            // `print` ends the text with one more line break.
            Some(text.strip_suffix('\n').unwrap_or(text).to_owned())
        })
        .collect();
    (texts, finished)
}

/// The failure for `name` when `struck` and `rust` differ: the first line
/// that differs, from each.
fn difference(name: &str, struck: &str, rust: &str) -> Option<String> {
    if struck == rust {
        return None;
    }
    let line = struck
        .lines()
        .zip(rust.lines())
        .position(|(a, b)| a != b)
        .unwrap_or_else(|| struck.lines().count().min(rust.lines().count()));
    Some(format!(
        "{name}: line {}: Struck {:?}, Rust {:?}",
        line + 1,
        struck.lines().nth(line),
        rust.lines().nth(line)
    ))
}

/// Fails when `compiler/`'s `stage`, built with `-O2`, takes more than
/// 1.5 times as long as this compiler's on the files of a check-time project
/// (04 §11.01.03), each a whole process. This compiler is `struck` in the
/// `release` folder that holds the test binary, or `STRUCK_RELEASE_BIN`.
pub(crate) fn assert_stage_within_time(stage: &str) {
    let Some(compiler) = struck_compiler() else {
        return;
    };
    let rust = std::env::var_os("STRUCK_RELEASE_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let test = std::env::current_exe().unwrap();
            let release = test
                .ancestors()
                .find(|folder| folder.file_name().is_some_and(|name| name == "release"));
            release.unwrap_or(Path::new("")).join("struck")
        });
    assert!(
        rust.is_file(),
        "a release `struck` at {} (`cargo build --release --bin struck`)",
        rust.display()
    );
    let project = super::tests::sized_project("stage-time", 250);
    let mut files = Vec::new();
    sources(project.path(), &mut files);
    let struck = stage_time(&compiler.path, stage, &files);
    let rust = stage_time(&rust, stage, &files);
    eprintln!(
        "stage {stage}, {} files: compiler/ {struck:?}, this compiler {rust:?}",
        files.len()
    );
    assert!(
        struck.as_secs_f64() <= rust.as_secs_f64() * 1.5,
        "`compiler/` takes {struck:?} for `stage {stage}` on {} files, this compiler {rust:?}",
        files.len()
    );
}

/// The fastest of three runs of `program stage <stage>` on `files`, each a
/// whole process.
fn stage_time(program: &Path, stage: &str, files: &[PathBuf]) -> Duration {
    (0..3)
        .map(|_| {
            let start = Instant::now();
            let output = Command::new(program)
                .args(["stage", stage])
                .args(files)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{} stage {stage} ends well: {}",
                program.display(),
                String::from_utf8_lossy(&output.stderr)
            );
            start.elapsed()
        })
        .min()
        .unwrap()
}
