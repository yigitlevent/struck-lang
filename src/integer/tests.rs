use super::*;

const U128: Width = Width {
    signed: false,
    bits: 128,
};
const I8: Width = Width {
    signed: true,
    bits: 8,
};

#[test]
fn accepts_u128_values_from_2_pow_127() {
    let top = literal_value("340282366920938463463374607431768211455u128").unwrap() as i128;
    assert_eq!(top, U128.max(), "u128::MAX is held as its bits");
    assert_eq!(U128.text(top), "340282366920938463463374607431768211455");
    let half = i128::MAX;
    assert_eq!(
        U128.checked(Arithmetic::Add, half, 1),
        Some(i128::MIN),
        "2^127 is held as i128::MIN"
    );
    assert_eq!(U128.compare(i128::MIN, half), std::cmp::Ordering::Greater);
}

#[test]
fn rejects_u128_results_past_its_bounds() {
    assert_eq!(U128.checked(Arithmetic::Add, -1, 1), None);
    assert_eq!(U128.checked(Arithmetic::Subtract, 0, 1), None);
    assert_eq!(U128.negate(5), None);
    assert_eq!(U128.saturating(Arithmetic::Add, -1, 1), -1);
    assert_eq!(
        U128.convert(
            -1,
            Width {
                signed: true,
                bits: 128
            }
        ),
        None
    );
}

#[test]
fn accepts_narrow_arithmetic_as_before() {
    assert_eq!(I8.checked(Arithmetic::Add, 127, 1), None);
    assert_eq!(I8.checked(Arithmetic::Remainder, -128, -1), None);
    assert_eq!(I8.saturating(Arithmetic::Multiply, -100, 2), -128);
    assert_eq!(I8.wrap(128), -128);
    assert_eq!(
        literal_value("0xff_u8"),
        Some(255),
        "a suffix after `_` still parses"
    );
}
