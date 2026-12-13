//! Bit operators and rotation natively as the interpreter runs them
//! (01 §05.04.08).

use super::*;

#[test]
fn accepts_bit_operators_on_every_width_from_both_backends() {
    let project = TempProject::with_source(
        "native",
        "let show(line: String): unit {
  print(line);
}

let main(): i32 {
  let a: u8 = 0xF0;
  let b: u8 = 0x3C;
  show(\"{a & b} {a | b} {a ^ b} {!a} {a << 1} {a >> 7} {a.rotateLeft(3)} {a.rotateRight(9)}\");
  let c: i8 = -100;
  show(\"{c & 0x0F} {c | 1} {c ^ -1} {!c} {c << 1} {c >> 3} {c.rotateLeft(1)} {c.rotateRight(0)}\");
  let d: u16 = 0xBEEF;
  show(\"{d & 0xFF} {d >> 8} {d << 15} {d.rotateLeft(4)}\");
  let e: i32 = -16;
  show(\"{e >> 2} {e << 27} {e >> 31} {!e} {e.rotateRight(4)}\");
  let mut f: u64 = 0x0123_4567_89AB_CDEF;
  f ^= f >> 33;
  f = f.wrappingMul(0xC2B2_AE3D_27D4_EB4F);
  f <<= 1;
  f |= 1;
  f &= 0xFFFF_FFFF_0000_FFFF;
  show(\"{f} {f.rotateLeft(31)} {f >> 63}\");
  let g: i64 = -1;
  show(\"{g >> 63} {g << 63} {g.rotateLeft(17)}\");
  let h: u128 = 1;
  show(\"{h << 127} {(h << 127) >> 127} {!h} {(h << 127).rotateLeft(1)}\");
  let i: i128 = -2;
  show(\"{i >> 1} {i << 126} {!i}\");
  let j: usize = 5;
  let k: isize = -5;
  show(\"{j & 3} {j << 60} {k >> 1} {!k}\");
  return 0;
}",
    );
    if let Some((did, _, printed)) = compare_printing(&project, None) {
        assert_eq!(did, Did::Returned("0".to_owned()), "{did:?}");
        let expected = [
            "48 252 204 15 224 1 135 120",
            "12 -99 99 99 56 -13 57 -100",
            "239 190 32768 61179",
            "-4 -2147483648 -1 15 268435455",
            "1559974341435761353 89492267668019 0",
            "-1 -9223372036854775808 -1",
            "170141183460469231731687303715884105728 1 340282366920938463463374607431768211454 1",
            "-1 -170141183460469231731687303715884105728 1",
            "1 5764607523034234880 -3 4",
        ];
        assert_eq!(printed, expected, "{printed:?}");
    }
}

#[test]
fn accepts_a_shift_by_the_width_aborting_natively() {
    let project = TempProject::with_source(
        "native",
        "let shift(x: u32, n: u32): u32 {
  return x << n;
}

let main(): i32 {
  let last = shift(1, 31);
  let past = shift(1, 32);
  return i32.fromLossy(last + past);
}",
    );
    if let Some((did, _, _)) = compare_printing(&project, None) {
        let Did::Aborted(report) = &did else {
            panic!("a shift by 32 aborts: {did:?}");
        };
        assert!(report.contains("overflow"), "{report}");
    }
}

/// 01 §05.04.02: an assignment operator on a user type moves its right
/// operand into the method, so the call passes it by value.
#[test]
fn accepts_assignment_operators_on_a_user_type_natively() {
    let project = TempProject::with_files(
        "native",
        "type Amount = { value: i32; }

impl Amount = {
  when Copy;
  when DivAssign;
  when RemAssign;
  when BitOrAssign;
  when ShlAssign;
}",
        "impl Amount = {
  when DivAssign {
    let divAssign(this, other) { this.value = this.value / other.value; }
  }
  when RemAssign {
    let remAssign(this, other) { this.value = this.value % other.value; }
  }
  when BitOrAssign {
    let bitOrAssign(this, other) { this.value = this.value | other.value; }
  }
  when ShlAssign {
    let shlAssign(this, other) { this.value = this.value << other; }
  }
}

let main(): i32 {
  let mut a = Amount { value: 100 };
  a /= Amount { value: 3 };
  a %= Amount { value: 20 };
  a |= Amount { value: 16 };
  a <<= 2;
  return a.value;
}",
    );
    if let Some((did, _, _)) = compare_printing(&project, None) {
        assert_eq!(did, Did::Returned("116".to_owned()), "{did:?}");
    }
}
