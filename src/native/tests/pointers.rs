//! Raw pointers (02 §06.06) across the C bridge.

use super::*;

/// A C function gives a block of memory, null for none; the program walks
/// it with `offset`, writes through it and gives it back to C to free.
#[test]
fn accepts_a_c_buffer_that_the_program_walks_and_frees() {
    let project = TempProject::with_source(
        "native",
        "extern \"C\" {
            @effects(alloc) import let cMake(count: i32): Option<PointerMut<i32>>;
            @effects() import let cNothing(): Option<Pointer<i32>>;
            @effects() import let cFree(block: PointerMut<i32>): unit;
        }
        let main(): i32 {
            let mut total = 0;
            unsafe {
                if (cMake(4) is .Some(block)) {
                    let mut i: isize = 0;
                    while (i < 4) {
                        total = total + PointerMut.read(PointerMut.offset(block, i));
                        i = i + 1;
                    }
                    PointerMut.write(PointerMut.offset(block, 3), 100);
                    total = total + PointerMut.read(PointerMut.offset(block, 3));
                    cFree(block);
                }
                if (cNothing() is .None) {
                    total = total + 1000;
                }
            }
            return total;
        }",
    );
    let dir = project.path().to_owned();
    let ran = linked(&project, move |_| {
        let file = dir.join("pointers.c");
        std::fs::write(
            &file,
            "#include <stdint.h>\n#include <stdlib.h>\n\
             int32_t *cMake(int32_t count) {\n\
               int32_t *block = malloc(sizeof(int32_t) * count);\n\
               for (int32_t i = 0; i < count; i++) block[i] = i + 1;\n\
               return block;\n\
             }\n\
             const int32_t *cNothing(void) { return NULL; }\n\
             void cFree(int32_t *block) { free(block); }\n",
        )
        .unwrap();
        Link {
            files: vec![file],
            libraries: Vec::new(),
        }
    });
    if let Some(ran) = ran {
        // 1 + 2 + 3 + 4, then 100 written and read, then 1000 for the null.
        let values = ran.unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(values, ["1110", "1110"], "{values:?}");
    }
}

/// C calls Struck functions that take and give `Option` of a pointer, as
/// one address with null for `None`.
#[test]
fn accepts_exported_functions_that_take_and_give_optional_pointers() {
    let project = TempProject::with_source(
        "native",
        "extern \"C\" {
            export let firstOr(p: Option<Pointer<i32>>, fallback: i32): i32;
            export let some(keep: bool, p: PointerMut<i32>): Option<PointerMut<i32>>;
            @effects() import let cDrive(): i32;
        }
        let firstOr(p: Option<Pointer<i32>>, fallback: i32): i32 {
            unsafe {
                if (p is .Some(at)) { return Pointer.read(at); }
            }
            return fallback;
        }
        let some(keep: bool, p: PointerMut<i32>): Option<PointerMut<i32>> {
            if (keep) { return .Some(p); }
            return .None;
        }
        let main(): i32 {
            unsafe { return cDrive(); }
            return 0;
        }",
    );
    let dir = project.path().to_owned();
    let ran = linked(&project, move |_| {
        let file = dir.join("drive.c");
        std::fs::write(
            &file,
            "#include <stdint.h>\n#include <stdbool.h>\n#include <stddef.h>\n\
             int32_t firstOr(const int32_t *p, int32_t fallback);\n\
             int32_t *some(bool keep, int32_t *p);\n\
             int32_t cDrive(void) {\n\
               int32_t x = 7;\n\
               int32_t total = firstOr(&x, 100) + firstOr(NULL, 100);\n\
               if (some(true, &x) == &x) total += 1000;\n\
               if (some(false, &x) == NULL) total += 10000;\n\
               return total;\n\
             }\n",
        )
        .unwrap();
        Link {
            files: vec![file],
            libraries: Vec::new(),
        }
    });
    if let Some(ran) = ran {
        // 7 read through the pointer, 100 for null, then both results.
        let values = ran.unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(values, ["11107", "11107"], "{values:?}");
    }
}
