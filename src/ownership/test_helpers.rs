//! Helpers the ownership tests and the effects tests share.

use crate::diagnostic::Diagnostic;
pub(crate) use crate::driver::test_helpers::check_source;
use crate::driver::{analyze, Analysis};
use crate::project::load_project;
use crate::resolver::resolve_project;
use crate::test_support::TempProject;

/// Runs the full pipeline over a test project.
pub(crate) trait Analyze {
    fn output(&self) -> Analysis;

    fn diagnostics(&self) -> Vec<Diagnostic> {
        self.output().diagnostics
    }
}

impl Analyze for TempProject {
    /// The full analysis, including the normalized safety facts.
    fn output(&self) -> Analysis {
        let project = load_project(self.path()).unwrap();
        let mut resolved = resolve_project(&project);
        assert!(
            resolved.diagnostics.is_empty(),
            "{:?}",
            resolved.diagnostics
        );
        analyze(&mut resolved)
    }
}

/// A project of a schema module and a code module.
pub(crate) fn temp_project(types: &str, source: &str) -> TempProject {
    TempProject::with_files("ownership", types, source)
}

pub(crate) fn count_code(diagnostics: &[Diagnostic], code: &str) -> usize {
    diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == code)
        .count()
}

// A borrow ends at the last use of the reference that holds
// it (02 §06.01, rule 7).
pub(crate) const BOX_TYPES: &str = "type Bin = { value: i32; }";

pub(crate) const BOX_SOURCE: &str = "let touch(mut b: Bin) { }";

pub(crate) fn checked(body: &str) -> Vec<Diagnostic> {
    check_source(BOX_TYPES, &format!("{BOX_SOURCE} {body}"))
}

// A non-generic function declares its effects with
// `@effects`, and its body is checked against them (03 §09.03).
pub(crate) const PUTS: &str = "extern \"C\" { @effects(io) import let puts(n: i32): i32; }";

// `Option`, `Result`, tuples, `Box` and the standard
// containers may hold references; the source is frozen while they live.
pub(crate) const P: &str = "type P = { x: i32; }";

// A column is a field place of its table, an index of it
// overlaps the whole column, and a row view borrows the whole table
// (02 §07.02).
pub(crate) const TABLES: &str = "type Vec2 = { x: f32; y: f32; } impl Vec2 = { when Copy; }\
     @handles table Player { id: u32; position: Vec2; velocity: Vec2; health: f32; name: String; }\
     table Particle { @flatten position: Vec2; mass: f32; }";
