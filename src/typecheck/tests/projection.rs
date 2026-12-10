use super::*;

// `S.Item`: an associated type named through a type parameter's bounds
// (01 §05.06).
const SOURCES: &str = "trait Source = { type Item; let take(mut this): Self.Item; }";

/// The text `range` covers in `source`, the `src/main.sr` of `check_source`.
fn text_at<'a>(source: &'a str, diagnostic: &Diagnostic) -> &'a str {
    &source[diagnostic.primary.start_byte as usize..diagnostic.primary.end_byte as usize]
}

#[test]
fn accepts_a_projection_in_a_generic_signature() {
    let diagnostics = check_source(
        TRAITS,
        "let keep<S: Stream>(move item: S.Item): S.Item { return item; }\
         let borrow<S: Stream>(item: S.Item): View<S.Item> { return item; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_a_projection_equal_to_its_pinned_parameter() {
    let diagnostics = check_source(
        TRAITS,
        "let same<S: Stream<Item = E>, E>(move item: S.Item): E { return item; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_projection_no_bound_declares() {
    let source = "let take<S: Shape2d>(item: S.Item): unit { }\
                  let bare<S>(item: S.Item): unit { }";
    let diagnostics = check_source(TRAITS, source);
    assert_eq!(codes(&diagnostics), ["T0074", "T0074"], "{diagnostics:?}");
    assert_eq!(
        text_at(source, &diagnostics[0]),
        "S.Item",
        "{diagnostics:?}"
    );
    assert!(diagnostics[0].message.contains("Item"), "{diagnostics:?}");
}

#[test]
fn rejects_a_projection_two_bounds_declare() {
    let source = "let take<S: Stream + Source>(item: S.Item): unit { }";
    let diagnostics = check_source(&format!("{TRAITS}{SOURCES}"), source);
    assert_eq!(codes(&diagnostics), ["T0075"], "{diagnostics:?}");
    assert_eq!(
        text_at(source, &diagnostics[0]),
        "S.Item",
        "{diagnostics:?}"
    );
    assert!(
        diagnostics[0].message.contains("Stream") && diagnostics[0].message.contains("Source"),
        "{diagnostics:?}"
    );
}

#[test]
fn accepts_a_projection_two_bounds_declare_when_one_pins_it() {
    let diagnostics = check_source(
        &format!("{TRAITS}{SOURCES}"),
        "let take<S: Stream<Item = i32> + Source>(item: S.Item): i32 { return item; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_projection_on_a_concrete_type() {
    let project = TempProject::with_files(
        "projection",
        TRAITS,
        "let take(item: Counter.Item): unit { }",
    );
    let resolved = project.resolve_only();
    let codes: Vec<&str> = resolved
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect();
    assert_eq!(codes, ["R0007"], "{:?}", resolved.diagnostics);
}

// A `Stream` over `Counter`, and a generic one over `Wrap<T>`.
const STREAM_IMPLS: &str =
    "type Wrap<T> = { value: T; } type Holder<S: Stream> = { item: S.Item; }\
     impl Stream for Counter = { type Item = i32; let next(mut this): Option<Self.Item>; }\
     impl<T: Copy> Stream for Wrap<T> = { type Item = T; let next(mut this): Option<Self.Item>; }";
const STREAM_BODIES: &str = "impl Stream for Counter = { let next(this) { return Option.Some { value: this.count }; } }\
     impl<T: Copy> Stream for Wrap<T> = { let next(this) { return Option.Some { value: this.value }; } }";

fn check_streams(source: &str) -> Vec<Diagnostic> {
    check_source(
        &format!("{TRAITS}{STREAM_IMPLS}"),
        &format!("{STREAM_BODIES}{source}"),
    )
}

#[test]
fn accepts_a_call_whose_result_is_a_projection() {
    let diagnostics = check_streams(
        "let wrapItem<S: Stream>(mut s: S, move item: S.Item): Option<S.Item> { return Option.Some { value: item }; }\
         let itemFirst<S: Stream>(move item: S.Item, mut s: S): S.Item { return item; }\
         let main(): i32 {\
            let mut counter: Counter = { count: 0; };\
            let next: Option<i32> = wrapItem(mut counter, 5);\
            let inferred = wrapItem(mut counter, 6);\
            let again: Option<i32> = inferred;\
            return itemFirst(7, mut counter);\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_a_projection_through_two_generic_calls() {
    let diagnostics = check_streams(
        "let inner<S: Stream>(mut s: S, move item: S.Item): S.Item { return item; }\
         let outer<S: Stream>(mut s: S, move item: S.Item): S.Item { return inner(s, move item); }\
         let pinned<S: Stream<Item = E>, E>(mut s: S, move item: E): E { return inner(s, move item); }\
         let main(): i32 {\
            let mut counter: Counter = { count: 0; };\
            return outer(mut counter, 1) + pinned(mut counter, 2);\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_a_projection_of_a_generic_impl() {
    let diagnostics = check_streams(
        "let keep<S: Stream>(mut s: S, move item: S.Item): S.Item { return item; }\
         let main(): bool {\
            let mut wrapped: Wrap<bool> = { value: true; };\
            let flag: bool = keep(mut wrapped, false);\
            return flag;\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_projection_result_used_as_the_wrong_type() {
    let diagnostics = check_streams(
        "let keep<S: Stream>(mut s: S, move item: S.Item): S.Item { return item; }\
         let main(): unit {\
            let mut counter: Counter = { count: 0; };\
            let flag: bool = keep(mut counter, 1);\
         }",
    );
    assert_eq!(codes(&diagnostics), ["T0002"], "{diagnostics:?}");
    assert!(
        diagnostics[0].message.contains("i32") && !diagnostics[0].message.contains(".Item"),
        "{diagnostics:?}"
    );
}

#[test]
fn rejects_a_projection_whose_base_is_never_known() {
    let diagnostics = check_streams(
        "let keep<S: Stream>(move item: S.Item): S.Item { return item; }\
         let main(): i32 { return keep(1); }",
    );
    assert_eq!(codes(&diagnostics), ["T0003"], "{diagnostics:?}");
}

// A code module's generic impl names the schema impl's binding through
// its own parameters.
#[test]
fn accepts_a_generic_impl_binding_an_associated_type_to_its_parameter() {
    let diagnostics = check_streams("let main(): unit { }");
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_a_bound_method_that_returns_an_open_associated_type() {
    let diagnostics = check_streams(
        "let first<S: Stream>(mut s: S): Option<S.Item> { return s.next(); }\
         let firstOr<S: Stream>(mut s: S, move fallback: S.Item): S.Item {\
            return match (s.next()) { Option.Some some => { some.value } Option.None => { fallback } };\
         }\
         let main(): i32 {\
            let mut counter: Counter = { count: 3; };\
            let next: Option<i32> = first(mut counter);\
            return firstOr(mut counter, 0);\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_an_open_associated_type_used_as_a_known_type() {
    let diagnostics =
        check_streams("let first<S: Stream>(mut s: S): Option<i32> { return s.next(); }");
    assert_eq!(codes(&diagnostics), ["T0002"], "{diagnostics:?}");
    assert!(diagnostics[0].message.contains("S.Item"), "{diagnostics:?}");
}

#[test]
fn accepts_an_operator_whose_bound_leaves_output_open() {
    let diagnostics = check_source(
        "",
        "let sum<T: Add>(move a: T, move b: T): T.Output { return a + b; }\
         let main(): i32 { return sum(1, 2); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// A blanket impl over streams, and a stream that wraps another.
const BLANKET: &str = "trait Peek = { let peekSome(mut this): bool; }\
     impl<T: Stream> Peek for T = { let peekSome(mut this): bool; }\
     type Loud<S> = { inner: S; }\
     impl<S: Stream> Stream for Loud<S> = { type Item = S.Item; let next(mut this): Option<Self.Item>; }";
const BLANKET_BODIES: &str = "impl<T: Stream> Peek for T = { let peekSome(this) {\
        let item: Option<Self.Item> = this.next();\
        return match (item) { Option.Some some => { true } Option.None => { false } };\
     } }\
     impl<S: Stream> Stream for Loud<S> = { let next(this) { return this.inner.next(); } }";

fn check_blanket(source: &str) -> Vec<Diagnostic> {
    check_source(
        &format!("{TRAITS}{STREAM_IMPLS}{BLANKET}"),
        &format!("{STREAM_BODIES}{BLANKET_BODIES}{source}"),
    )
}

#[test]
fn accepts_self_projection_in_a_blanket_impl() {
    let diagnostics = check_blanket(
        "let main(): bool {\
            let mut counter: Counter = { count: 0; };\
            let mut wrapped: Wrap<bool> = { value: true; };\
            return counter.peekSome() && wrapped.peekSome();\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_a_blanket_impl_binding_an_associated_type_to_a_projection() {
    let diagnostics = check_blanket(
        "let main(): i32 {\
            let mut loud: Loud<Counter> = { inner: { count: 4; }; };\
            let next: Option<i32> = loud.next();\
            return match (next) { Option.Some some => { some.value } Option.None => { 0 } };\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_self_projection_no_bound_declares() {
    let source = "impl<T: Shape2d> Peek for T = { let peekSome(this) {\
                     let item: Self.Item = this.area();\
                     return false;\
                  } }";
    let diagnostics = check_source(
        &format!(
            "{TRAITS}trait Peek = {{ let peekSome(mut this): bool; }}\
             impl<T: Shape2d> Peek for T = {{ let peekSome(mut this): bool; }}"
        ),
        source,
    );
    assert_eq!(codes(&diagnostics), ["T0074"], "{diagnostics:?}");
    assert_eq!(
        text_at(source, &diagnostics[0]),
        "Self.Item",
        "{diagnostics:?}"
    );
}

#[test]
fn accepts_a_projection_in_a_field_type() {
    let diagnostics =
        check_streams("let main(): i32 { let h: Holder<Counter> = { item: 3; }; return h.item; }");
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// An associated type whose declaration bounds it.
const BOUNDED: &str = "trait Echo = { let echo(this): char; }\
     trait Source = { type Item: Copy + Echo; let take(mut this): Self.Item; }";

#[test]
fn rejects_a_second_use_of_a_moved_projection_value() {
    let diagnostics = check_source(
        TRAITS,
        "let twice<S: Stream>(move item: S.Item): unit { let first = item; let second = item; }",
    );
    assert_eq!(codes(&diagnostics), ["O0001"], "{diagnostics:?}");
}

#[test]
fn accepts_a_copy_of_a_projection_bounded_copy() {
    let diagnostics = check_source(
        BOUNDED,
        "let twice<S: Source>(item: S.Item): (S.Item, S.Item) { let first = item; return (first, item); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_a_method_of_a_projection_bounded_by_its_declaration() {
    let diagnostics = check_source(
        BOUNDED,
        "let showNext<S: Source>(mut s: S): char { let item = s.take(); return item.echo(); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_a_where_predicate_on_a_projection() {
    let diagnostics = check_source(
        &format!("{TRAITS}trait Echo = {{ let echo(this): char; }}"),
        "let showItem<S: Stream>(item: S.Item): char where S.Item: Echo { return item.echo(); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_method_a_projection_has_no_bound_for() {
    let diagnostics = check_source(
        &format!("{TRAITS}trait Echo = {{ let echo(this): char; }}"),
        "let showItem<S: Stream>(item: S.Item): char { return item.echo(); }",
    );
    assert!(!diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_a_projection_meeting_a_bound_its_declaration_gives() {
    let diagnostics = check_source(
        BOUNDED,
        "let display<T: Echo>(value: T): char { return value.echo(); }\
         let showNext<S: Source>(mut s: S): char { let item = s.take(); return display(item); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_projection_missing_a_bound() {
    let diagnostics = check_source(
        &format!("{TRAITS}{BOUNDED}"),
        "let display<T: Echo>(value: T): char { return value.echo(); }\
         let showItem<S: Stream>(item: S.Item): char { return display(item); }",
    );
    assert_eq!(codes(&diagnostics), ["T0037"], "{diagnostics:?}");
}
