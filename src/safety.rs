use crate::source::SourceRange;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SafetyFact {
    pub range: SourceRange,
    pub place: Option<PlaceInfo>,
    pub operation: SafetyOperation,
    pub state: OwnershipState,
    pub reference_kind: Option<ReferenceKind>,
    pub lifetime: Option<LifetimeRegion>,
    pub related: Vec<SourceRange>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PlaceInfo {
    pub root: PlaceRoot,
    pub projections: Vec<PlaceProjection>,
}

impl PlaceRoot {
    pub fn is_local(&self) -> bool {
        matches!(self, Self::Local { .. })
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PlaceRoot {
    Local {
        name: String,
        declaration: SourceRange,
    },
    Global {
        module: String,
        name: String,
    },
    Temporary {
        range: SourceRange,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PlaceProjection {
    Field {
        name: String,
    },
    DynamicIndex,
    /// The value a box owns (`*b`).
    Deref,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SafetyOperation {
    Initialize,
    Read,
    Move,
    Write,
    Reinitialize,
    BorrowShared,
    BorrowMutable,
    /// A borrow taken through a reference: a `&mut` lent to a call, or an
    /// explicit `&mut *r`.
    Reborrow,
    ReturnBorrow,
    EndBorrow,
    Destroy,
    /// A heap allocation: `Box.new(value)` (03 §09.01).
    Allocate,
    /// A call through a `dyn Fn`, dispatched at run time (03 §09.01).
    DynamicCall,
    /// An index or sub-slice of a `Vec`, `Array` or `Slice`, checked at
    /// run time: it aborts out of range (02 §07.04).
    BoundsCheck,
    /// `unsafe impl Send for T`: a thread capability the checker takes on
    /// trust (03 §10.01).
    UnsafeImpl,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnershipState {
    Uninitialized,
    Initialized,
    Moved,
    PartiallyMoved,
    BorrowedShared,
    BorrowedMutable,
    Conflicted,
    Unknown,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReferenceKind {
    Shared,
    Mutable,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum LifetimeRegion {
    Parameter { index: u32 },
    LastUse { range: SourceRange },
    LexicalScope { range: SourceRange },
    Call { range: SourceRange },
    Temporary { range: SourceRange },
}

/// What a named local holds where it is dropped, as one of the two move
/// analyses found it: the ownership pass on its own graph, and drop
/// elaboration on the typed IR. The two must agree (04 §11.02); the native
/// test harness compares them.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum DropState {
    /// Nothing of it was moved on any path here.
    Whole,
    /// A part of it may have been moved; the value itself was not.
    Partial,
    /// The value itself may have been moved.
    Moved,
}
