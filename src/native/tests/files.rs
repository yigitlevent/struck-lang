//! Files and folders (02 §07.06.21, 02 §07.06.23), natively as the interpreter runs them: a native
//! run starts in a folder holding the run's files, and the files it makes
//! or changes are compared with the interpreter's.

use super::*;

mod sweep {
    use super::*;

    /// Each file fixture gives its pinned result and changes the same
    /// files natively.
    #[test]
    fn accepts_each_file_fixture_natively() {
        compare_concern("files", 12);
    }
}
