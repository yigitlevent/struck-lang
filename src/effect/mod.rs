//! The effects of 03 §09.03 as values: [`Effect`] and the set [`EffectSet`].
//!
//! A name is parsed once, where `@effects(...)` is read (an unknown name
//! is P0012 there), and written again only at the edge: in a diagnostic's
//! message, a repair, and the semantic model that SAI serves.
//!
//! Two orders exist. A set iterates by name (`alloc, block, io, …`), the
//! order of a type's text and of every SAI list. A repair writes
//! `@effects(...)` in the order of [`Effect::WRITTEN`].

use std::fmt;

/// One effect a function may have.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Effect {
    Alloc,
    Block,
    Io,
    Panic,
    State,
    Unsafe,
}

impl Effect {
    /// Every effect, by name.
    pub const ALL: [Effect; 6] = [
        Effect::Alloc,
        Effect::Block,
        Effect::Io,
        Effect::Panic,
        Effect::State,
        Effect::Unsafe,
    ];

    /// Every effect, in the order a repair writes them (03 §09.03).
    pub const WRITTEN: [Effect; 6] = [
        Effect::Alloc,
        Effect::Io,
        Effect::State,
        Effect::Block,
        Effect::Unsafe,
        Effect::Panic,
    ];

    /// The name as written in `@effects(...)`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Effect::Alloc => "alloc",
            Effect::Block => "block",
            Effect::Io => "io",
            Effect::Panic => "panic",
            Effect::State => "state",
            Effect::Unsafe => "unsafe",
        }
    }

    /// The effect `name` names, if it names one.
    #[must_use]
    pub fn parse(name: &str) -> Option<Effect> {
        Effect::ALL.into_iter().find(|effect| effect.name() == name)
    }

    const fn bit(self) -> u8 {
        1 << self as u8
    }
}

impl fmt::Display for Effect {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

/// A set of effects, in one byte.
#[derive(Clone, Copy, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct EffectSet(u8);

impl EffectSet {
    /// No effect: a pure function's set.
    pub const EMPTY: EffectSet = EffectSet(0);
    /// Every effect: what a foreign function with no `@effects` may do.
    pub const ALL: EffectSet = EffectSet((1 << Effect::ALL.len()) - 1);

    #[must_use]
    pub const fn new() -> Self {
        EffectSet::EMPTY
    }

    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    #[must_use]
    pub const fn len(self) -> usize {
        self.0.count_ones() as usize
    }

    #[must_use]
    pub const fn contains(self, effect: Effect) -> bool {
        self.0 & effect.bit() != 0
    }

    /// Adds `effect`; whether it was absent.
    pub fn insert(&mut self, effect: Effect) -> bool {
        let absent = !self.contains(effect);
        self.0 |= effect.bit();
        absent
    }

    /// Takes `effect` out; whether it was present.
    pub fn remove(&mut self, effect: Effect) -> bool {
        let present = self.contains(effect);
        self.0 &= !effect.bit();
        present
    }

    /// Adds every effect of `other`.
    pub fn add(&mut self, other: EffectSet) {
        self.0 |= other.0;
    }

    /// The effects of either set.
    #[must_use]
    pub const fn union(self, other: EffectSet) -> EffectSet {
        EffectSet(self.0 | other.0)
    }

    /// The effects of both sets.
    #[must_use]
    pub const fn intersection(self, other: EffectSet) -> EffectSet {
        EffectSet(self.0 & other.0)
    }

    /// The effects of this set that `other` lacks.
    #[must_use]
    pub const fn without(self, other: EffectSet) -> EffectSet {
        EffectSet(self.0 & !other.0)
    }

    /// Whether `other` has every effect of this set.
    #[must_use]
    pub const fn is_subset(self, other: EffectSet) -> bool {
        self.0 & !other.0 == 0
    }

    /// The effects, by name.
    #[must_use]
    pub const fn iter(self) -> EffectIter {
        EffectIter(self.0)
    }

    /// The names, sorted: the form of a type's text and of SAI results.
    #[must_use]
    pub fn names(self) -> Vec<String> {
        self.iter().map(|effect| effect.name().to_owned()).collect()
    }

    /// `alloc, io`: the names by name, as a type's text lists them.
    #[must_use]
    pub fn listed(self) -> String {
        self.names().join(", ")
    }

    /// `io, unsafe`: the names in the order a repair writes them.
    #[must_use]
    pub fn written(self) -> String {
        let names: Vec<&str> = Effect::WRITTEN
            .into_iter()
            .filter(|effect| self.contains(*effect))
            .map(Effect::name)
            .collect();
        names.join(", ")
    }
}

/// The effects of a set, by name.
#[derive(Clone, Debug)]
pub struct EffectIter(u8);

impl Iterator for EffectIter {
    type Item = Effect;

    fn next(&mut self) -> Option<Effect> {
        let effect = *Effect::ALL.get(self.0.trailing_zeros() as usize)?;
        self.0 &= !effect.bit();
        Some(effect)
    }
}

impl IntoIterator for EffectSet {
    type Item = Effect;
    type IntoIter = EffectIter;

    fn into_iter(self) -> EffectIter {
        self.iter()
    }
}

impl IntoIterator for &EffectSet {
    type Item = Effect;
    type IntoIter = EffectIter;

    fn into_iter(self) -> EffectIter {
        self.iter()
    }
}

impl fmt::Debug for EffectSet {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_set().entries(self.iter()).finish()
    }
}

impl From<Effect> for EffectSet {
    fn from(effect: Effect) -> Self {
        EffectSet(effect.bit())
    }
}

impl FromIterator<Effect> for EffectSet {
    fn from_iter<I: IntoIterator<Item = Effect>>(effects: I) -> Self {
        let mut set = EffectSet::EMPTY;
        set.extend(effects);
        set
    }
}

impl Extend<Effect> for EffectSet {
    fn extend<I: IntoIterator<Item = Effect>>(&mut self, effects: I) {
        for effect in effects {
            self.insert(effect);
        }
    }
}

impl Extend<EffectSet> for EffectSet {
    fn extend<I: IntoIterator<Item = EffectSet>>(&mut self, sets: I) {
        for set in sets {
            self.add(set);
        }
    }
}

#[cfg(test)]
mod tests;
