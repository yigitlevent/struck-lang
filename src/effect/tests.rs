use super::{Effect, EffectSet};

#[test]
fn accepts_every_effect_name_and_rejects_any_other() {
    for effect in Effect::ALL {
        assert_eq!(Effect::parse(effect.name()), Some(effect));
    }
    assert_eq!(Effect::parse("pure"), None);
    assert_eq!(Effect::parse("IO"), None);
}

#[test]
fn accepts_a_set_that_lists_its_names_sorted_and_once() {
    let set: EffectSet = [Effect::Unsafe, Effect::Io, Effect::Alloc, Effect::Io]
        .into_iter()
        .collect();
    assert_eq!(set.len(), 3);
    assert_eq!(set.names(), ["alloc", "io", "unsafe"]);
    assert_eq!(set.listed(), "alloc, io, unsafe");
    let names: Vec<&str> = Effect::ALL.into_iter().map(Effect::name).collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    assert_eq!(names, sorted, "a set iterates by name");
}

#[test]
fn accepts_the_written_order_of_a_repair() {
    assert_eq!(
        EffectSet::ALL.written(),
        "alloc, io, state, block, unsafe, panic"
    );
    let set: EffectSet = [Effect::Panic, Effect::Block, Effect::Io]
        .into_iter()
        .collect();
    assert_eq!(set.written(), "io, block, panic");
}

#[test]
fn accepts_set_operations() {
    let mut set = EffectSet::new();
    assert!(set.is_empty());
    assert!(set.insert(Effect::Io));
    assert!(!set.insert(Effect::Io));
    set.add(EffectSet::from(Effect::Alloc));
    let allowed = EffectSet::from(Effect::Io);
    assert_eq!(set.without(allowed), EffectSet::from(Effect::Alloc));
    assert!(allowed.is_subset(set));
    assert!(!set.is_subset(allowed));
    assert!(set.remove(Effect::Alloc));
    assert!(!set.remove(Effect::Alloc));
    assert_eq!(set, allowed);
    assert_eq!(EffectSet::ALL.len(), 6);
    assert_eq!(format!("{set:?}"), "{Io}");
}
