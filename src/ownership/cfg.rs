//! The control-flow graph the ownership pass checks.
//!
//! A function body lowers to basic blocks of [`Op`]s over [`Place`]s. Edges
//! come from `if`, `match`, loops and `return`. Each op records one thing an
//! expression does to a place: use or move it, check an access against the
//! live loans, issue or end a loan, reinitialize or drop it.

use super::{BorrowAccess, Place};
use crate::resolver::NodeKey;
use crate::safety::SafetyFact;
use crate::source::SourceRange;
use std::collections::BTreeSet;

pub(crate) type BlockId = usize;
pub(crate) type BodyId = usize;
pub(crate) type LoanId = usize;

/// One function: its body (`bodies[0]`), the bodies of the lambdas inside
/// it, and every loan any of them can issue.
#[derive(Default)]
pub(crate) struct Graph {
    pub(crate) bodies: Vec<Body>,
    pub(crate) loans: Vec<LoanData>,
    /// The names of one destructuring that share its loans, such as the
    /// halves of `let (a, b) = Slice.splitAtMut(v, 1);`, by group. Each
    /// holds a part of what the value lends, disjoint from the others', so
    /// reborrows through two of them don't conflict (02 §07.04).
    pub(crate) parts: std::collections::BTreeMap<NodeKey, usize>,
}

impl Graph {
    /// Whether `a` and `b` are different names of one destructuring.
    pub(crate) fn disjoint_parts(&self, a: Option<NodeKey>, b: Option<NodeKey>) -> bool {
        match (a, b) {
            (Some(a), Some(b)) => {
                a != b
                    && self
                        .parts
                        .get(&a)
                        .is_some_and(|g| self.parts.get(&b) == Some(g))
            }
            _ => false,
        }
    }
}

/// A body's blocks; block 0 is the entry.
#[derive(Default)]
pub(crate) struct Body {
    pub(crate) blocks: Vec<BasicBlock>,
}

pub(crate) struct BasicBlock {
    pub(crate) ops: Vec<Op>,
    pub(crate) next: Terminator,
}

#[derive(Clone, Debug)]
pub(crate) enum Terminator {
    Goto(BlockId),
    /// Control continues in any one of the blocks.
    Branch(Vec<BlockId>),
    Return,
}

impl Terminator {
    pub(crate) fn successors(&self) -> &[BlockId] {
        match self {
            Self::Goto(target) => std::slice::from_ref(target),
            Self::Branch(targets) => targets,
            Self::Return => &[],
        }
    }
}

/// A borrow of a place.
pub(crate) struct LoanData {
    pub(crate) place: Place,
    pub(crate) mutable: bool,
    /// The borrow expression.
    pub(crate) range: SourceRange,
    /// The reference locals that hold this loan. The loan is live while any
    /// of them is used later. Empty for a call argument's loan, which lives
    /// until the call ends.
    pub(crate) holders: BTreeSet<NodeKey>,
    /// A `&mut` call argument or receiver: it acts as a shared borrow while
    /// the arguments are evaluated and becomes mutable at the call.
    pub(crate) two_phase: bool,
    /// The reference local a reborrow goes through (`&mut *r`, or `r` lent
    /// to a call). Loans that reference holds don't conflict with this one.
    pub(crate) through: Option<NodeKey>,
    /// For a field a method call lends (02 §06.01.08): the message of a
    /// conflict, naming the method and the field, and where the method
    /// uses the field.
    pub(crate) note: Option<(String, crate::diagnostic::RelatedLocation)>,
}

pub(crate) enum Op {
    /// Reads a place, or moves it when `moving`: a use of a moved value is
    /// `O0001`.
    Use {
        place: Place,
        range: SourceRange,
        moving: bool,
    },
    /// Reads which case a matched place holds, not its fields: a use only
    /// if the place or one it is part of was moved, so a match on a value
    /// whose payload field an earlier arm moved out is accepted.
    Inspect { place: Place, range: SourceRange },
    /// Checks an access against the live loans: a conflict is `O0004`.
    /// `through` is the reference local the place is reached through; its
    /// own loans don't conflict.
    Access {
        place: Place,
        range: SourceRange,
        access: BorrowAccess,
        through: Option<NodeKey>,
    },
    /// Issues a loan unless the place is moved or the borrow conflicts.
    Borrow(LoanId),
    /// Turns a call's two-phase loans into mutable borrows, in order,
    /// checking each again; a conflict between two of them is reported once.
    Activate(Vec<LoanId>),
    /// Ends loans: at a call's end, or at the end of the scope that holds
    /// them (`scope`), with an `end_borrow` fact for each.
    EndLoans {
        loans: Vec<LoanId>,
        range: SourceRange,
        scope: bool,
    },
    /// Assigns a whole place: clears its moves. Assigning a field of a
    /// moved value is `O0002`.
    Reinit { place: Place, range: SourceRange },
    /// Destroys an owned value at the end of its scope unless it was moved.
    Drop {
        place: Place,
        range: SourceRange,
        ty: Option<crate::typecheck::Type>,
    },
    /// Drops a temporary that nothing takes: one only projected, indexed
    /// or borrowed as a receiver (`mk().fd`), or an expression statement's
    /// value. Only the effect analysis reads it.
    DropTemporary {
        range: SourceRange,
        ty: crate::typecheck::Type,
    },
    /// An assignment drops the place's old value unless it was moved.
    /// Only the effect analysis reads it.
    DropOld {
        place: Place,
        range: SourceRange,
        ty: crate::typecheck::Type,
    },
    /// A fact that holds whenever this point is reached.
    Fact(SafetyFact),
    /// Declares a local: it is dead before this point, and its value here is
    /// a new one, not moved.
    Bind(NodeKey),
    /// Points the reference local elsewhere (`r = &b`): its value here is
    /// a new one, so it is dead before this point, and the loans it held
    /// end unless they are in `keep` (the ones its new value holds) or
    /// another reference live after this point holds them.
    Rebind { local: NodeKey, keep: Vec<LoanId> },
    /// Uses a local without touching any place, such as a reference passed
    /// to a call: it keeps the reference's loans live up to here.
    Touch { local: NodeKey, range: SourceRange },
    /// A lambda: its body is checked from the state at this point.
    Closure(BodyId),
}

impl Op {
    /// The locals this op uses, for liveness.
    pub(crate) fn uses(&self, loans: &[LoanData], out: &mut BTreeSet<NodeKey>) {
        match self {
            Self::Use { place, .. } | Self::Inspect { place, .. } => {
                out.insert(place.declaration);
            }
            Self::Access { place, through, .. } => {
                out.insert(place.declaration);
                out.extend(*through);
            }
            Self::Borrow(loan) => {
                out.insert(loans[*loan].place.declaration);
                out.extend(loans[*loan].through);
            }
            Self::Touch { local, .. } => {
                out.insert(*local);
            }
            _ => {}
        }
    }

    /// Where the op uses the locals [`Op::uses`] gives: the range an
    /// `end_borrow` fact names when the use is a loan's last.
    pub(crate) fn use_range<'g>(&'g self, loans: &'g [LoanData]) -> Option<&'g SourceRange> {
        match self {
            Self::Use { range, .. }
            | Self::Inspect { range, .. }
            | Self::Access { range, .. }
            | Self::Touch { range, .. } => Some(range),
            Self::Borrow(loan) => Some(&loans[*loan].range),
            _ => None,
        }
    }

    /// The local this op declares, for liveness.
    pub(crate) fn defines(&self) -> Option<NodeKey> {
        match self {
            Self::Bind(local) | Self::Rebind { local, .. } => Some(*local),
            _ => None,
        }
    }
}
