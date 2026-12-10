use super::*;
pub(crate) use crate::test_support::TempProject;

/// The default SAI test project: a record, a union and one function.
pub(crate) const DEFAULT_TYPES: &str = "type Point = { y: i32; x: i32; }\
     type Shape = | Empty | Circle { radius: f32 }";
pub(crate) const DEFAULT_SOURCE: &str =
    "export let add(left: i32, right: i32): i32 { return left + right; }";

/// A project of a schema module and a code module.
pub(crate) fn temp_project(types: &str, source: &str) -> TempProject {
    TempProject::with_files("sai", types, source)
}

pub(crate) fn sai(project: &TempProject) -> Sai {
    Sai::new(project.path())
}

pub(crate) fn call(sai: &Sai, method: &str, params: Value) -> Value {
    sai.dispatch(method, params).unwrap()
}
