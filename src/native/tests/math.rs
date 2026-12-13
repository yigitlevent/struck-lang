//! `Math` natively as the interpreter runs it (02 §07.06.11): on one
//! machine both call the same C library, so even the functions that may
//! differ between targets print the same digits.

use super::*;

#[test]
fn accepts_the_same_digits_from_both_backends_on_one_machine() {
    let project = TempProject::with_source(
        "native",
        "let show(x: f64): unit {
  let line = \"{x}\";
  print(line);
}

let showSingle(x: f32): unit {
  let line = \"{x}\";
  print(line);
}

let main(): i32 {
  let x: f64 = 0.7;
  show(Math.sin(x));
  show(Math.cos(x));
  show(Math.tan(x));
  show(Math.asin(x));
  show(Math.acos(x));
  show(Math.atan(x));
  show(Math.atan2(x, 1.3));
  show(Math.hypot(x, 1.3));
  show(Math.pow(x, 1.3));
  show(Math.exp(x));
  show(Math.log(x));
  show(Math.log2(x));
  show(Math.log10(x));
  let y: f32 = 0.7;
  showSingle(Math.sin(y));
  showSingle(Math.exp(y));
  showSingle(Math.pow(y, 1.3));
  return Math.abs(-3) + Math.abs(3);
}",
    );
    if let Some((did, _, printed)) = compare_printing(&project, None) {
        assert_eq!(did, Did::Returned("6".to_owned()), "{did:?}");
        assert_eq!(printed.len(), 16, "{printed:?}");
    }
}

#[test]
fn accepts_abs_of_the_smallest_integer_aborting_natively() {
    let project = TempProject::with_source(
        "native",
        "let main(): i32 {
  let smallest: i32 = -2147483647 - 1;
  return Math.abs(smallest);
}",
    );
    if let Some((did, _, _)) = compare_printing(&project, None) {
        assert!(matches!(did, Did::Aborted(..)), "{did:?}");
    }
}

#[test]
fn accepts_a_constant_lent_to_a_parameter_that_reads_it_natively() {
    let project = TempProject::with_source(
        "native",
        "let near(x: f64, y: f64): bool { return Math.abs(x - y) < 0.000001; }
let main(): i32 {
  if (near(Math.log(Math.e()), 1.0)) { return 1; }
  return 0;
}",
    );
    if let Some((did, _, _)) = compare_printing(&project, None) {
        assert_eq!(did, Did::Returned("1".to_owned()), "{did:?}");
    }
}
