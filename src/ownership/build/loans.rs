//! Loans and scopes: issuing a loan, binding it to the local that holds it,
//! and ending the loans of a scope that closes.

use super::super::cfg::{LoanData, LoanId, Op};
use super::{holds_arena, CfgBuilder, Scope, BOTH};
use crate::ast::Block;
use crate::ownership::*;
use std::collections::BTreeSet;

impl<'c, 'a> CfgBuilder<'c, 'a> {
    pub(super) fn new_loan(
        &mut self,
        place: Place,
        mutable: bool,
        range: SourceRange,
        through: Option<NodeKey>,
    ) -> LoanId {
        self.graph.loans.push(LoanData {
            place,
            mutable,
            range,
            holders: BTreeSet::new(),
            two_phase: false,
            through,
            note: None,
        });
        self.graph.loans.len() - 1
    }

    /// Issues a loan held by the reference local `owner` until its scope
    /// ends. A reborrow `through` a reference also keeps that reference's
    /// loans: `owner` holds them too. Called once per source, so a result
    /// borrowed `from` two arguments holds both; its target is then unknown.
    pub(super) fn bind_loan(
        &mut self,
        owner: NodeKey,
        place: Place,
        mutable: bool,
        range: SourceRange,
        through: Option<NodeKey>,
    ) {
        let loan = self.new_loan(place.clone(), mutable, range, through);
        self.graph.loans[loan].holders.insert(owner);
        self.push(Op::Borrow(loan));
        // A reference reassigned in an inner block holds the loan until
        // the scope that declares it ends, not the inner block.
        let depth = match self.declared_in.get(&owner) {
            Some(&(body, depth)) if body == self.body && depth < self.scopes.len() => Some(depth),
            _ => self.scopes.len().checked_sub(1),
        };
        if let Some(scope) = depth.map(|depth| &mut self.scopes[depth]) {
            scope.loans.push(loan);
        }
        let mut held = vec![loan];
        if let Some(source) = through {
            for inherited in self.loans_of.get(&source).cloned().unwrap_or_default() {
                self.graph.loans[inherited].holders.insert(owner);
                held.push(inherited);
            }
        }
        self.hold(owner, held, Some(place));
    }

    /// `owner` holds `loans` as well as any it already holds; `target` is
    /// what it borrows, kept only while that is a single place.
    pub(super) fn hold(&mut self, owner: NodeKey, loans: Vec<LoanId>, target: Option<Place>) {
        if let Some((rebound, held)) = &mut self.rebinding {
            if *rebound == owner {
                held.extend(loans.iter().copied());
            }
        }
        match self.loans_of.get_mut(&owner) {
            Some(existing) => {
                existing.extend(loans);
                self.references.remove(&owner);
            }
            None => {
                self.loans_of.insert(owner, loans);
                if let Some(target) = target {
                    self.references.insert(owner, target);
                }
            }
        }
    }

    /// Makes each alias hold every loan its source may hold, wherever it was
    /// lowered: in a loop, `let s = r;` before `r = &b;` holds `&b`'s loan
    /// from the second iteration on.
    pub(super) fn close_aliases(&mut self) {
        let mut changed = true;
        while changed {
            changed = false;
            for (alias, source) in self.aliases.clone() {
                for loan in self.loans_of.get(&source).cloned().unwrap_or_default() {
                    if self.graph.loans[loan].holders.insert(alias) {
                        self.loans_of.entry(alias).or_default().push(loan);
                        changed = true;
                    }
                }
            }
        }
    }

    /// `alias` now holds every loan `source` holds.
    pub(super) fn alias(&mut self, alias: NodeKey, source: NodeKey) {
        let captured = self
            .captured_parameters
            .get(&source)
            .cloned()
            .unwrap_or_default();
        if self.borrowed_parameters.contains_key(&source) || !captured.is_empty() {
            let held = self.captured_parameters.entry(alias).or_default();
            held.extend(captured);
            if self.borrowed_parameters.contains_key(&source) {
                held.insert(source);
            }
        }
        self.aliases.push((alias, source));
        let loans = self.loans_of.get(&source).cloned().unwrap_or_default();
        for loan in &loans {
            self.graph.loans[*loan].holders.insert(alias);
        }
        let target = self.references.get(&source).cloned();
        self.hold(alias, loans, target);
    }

    /// A `reborrow` fact: a borrow of `place` taken through the reference
    /// local `through`, whose declaration is the fact's related range.
    pub(super) fn reborrow_fact(
        &mut self,
        range: SourceRange,
        place: &Place,
        mutable: bool,
        through: Option<NodeKey>,
    ) {
        let related = through
            .and_then(|reference| self.context.local_declarations.get(&reference))
            .cloned()
            .into_iter()
            .collect();
        let state = if mutable {
            OwnershipState::BorrowedMutable
        } else {
            OwnershipState::BorrowedShared
        };
        self.push(Op::Fact(fact(
            range,
            Some(place),
            SafetyOperation::Reborrow,
            state,
            None,
            related,
        )));
    }

    pub(super) fn exit_scope(&mut self, scope: &Scope) {
        // Deterministic teardown: owned locals are destroyed in reverse
        // initialization order.
        for (place, range, ty) in scope.locals.iter().rev() {
            // Dropping a box in an arena destroys its value in the arena's
            // memory: it uses the arena's borrow up to here.
            if ty.as_ref().is_some_and(holds_arena) {
                self.push(Op::Touch {
                    local: place.declaration,
                    range: range.clone(),
                });
            }
            self.push(Op::Drop {
                place: place.clone(),
                range: range.clone(),
                ty: ty.clone(),
            });
        }
        if !scope.loans.is_empty() {
            self.push(Op::EndLoans {
                loans: scope.loans.clone(),
                range: scope.range.clone(),
                scope: true,
            });
        }
    }

    pub(super) fn block_scope(&mut self, block: &'a Block) {
        self.block_scope_with(block, |_| {});
    }

    /// Lowers `block` in a new scope, running `enter` first inside it.
    pub(super) fn block_scope_with(&mut self, block: &'a Block, enter: impl FnOnce(&mut Self)) {
        self.scopes.push(Scope {
            range: span_range(self.path, block.span),
            locals: Vec::new(),
            loans: Vec::new(),
        });
        enter(self);
        for statement in &block.statements {
            self.statement(statement);
        }
        if let Some(tail) = &block.tail {
            self.expression(tail, true, BOTH);
        }
        let scope = self.scopes.pop().expect("scope pushed above");
        self.exit_scope(&scope);
    }
}
