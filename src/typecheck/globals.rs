//! A global whose initializer reaches the global itself (01 §04.01 "Globals"). A
//! global that isn't a constant is initialized on
//! first use, so such a global would recurse without end. The checker
//! follows what each initializer names: other globals, the functions it
//! names (called or passed as values) and the methods it calls, then the
//! same in their bodies. A method call is followed to every method of that
//! name in the package's impls, since the checker doesn't keep which impl
//! a call picks; the prelude's bodies name no global of the package.

use std::collections::{BTreeMap, BTreeSet};

use crate::ast::{DeclarationKind, Expression, ExpressionKind, Visitor};
use crate::resolver::{ReferenceTarget, SymbolKind};

use super::TypeChecker;

/// A node of the reach graph: a global, a function or a method name.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Item {
    Global(Vec<String>, String),
    Function(Vec<String>, String),
    Method(String),
}

/// What one body names.
struct Names<'c> {
    references: &'c BTreeMap<crate::resolver::NodeKey, ReferenceTarget>,
    module: crate::resolver::ModuleId,
    found: BTreeSet<Item>,
}

impl<'ast> Visitor<'ast> for Names<'_> {
    fn visit_expression(&mut self, expression: &'ast Expression) {
        let key = crate::resolver::NodeKey {
            module: self.module,
            node: expression.id,
        };
        match &expression.kind {
            ExpressionKind::Name(_) => {
                if let Some(ReferenceTarget::Global(symbol)) = self.references.get(&key) {
                    match symbol.kind {
                        SymbolKind::Value => {
                            self.found
                                .insert(Item::Global(symbol.module.clone(), symbol.name.clone()));
                        }
                        SymbolKind::Function => {
                            self.found
                                .insert(Item::Function(symbol.module.clone(), symbol.name.clone()));
                        }
                        _ => {}
                    }
                }
            }
            ExpressionKind::Call { callee, .. } => {
                if let ExpressionKind::Field { name, .. } = &callee.kind {
                    self.found.insert(Item::Method(name.clone()));
                }
            }
            _ => {}
        }
        crate::ast::walk_expression(self, expression);
    }
}

impl TypeChecker<'_> {
    /// T0072 at each global whose initializer reaches it.
    pub(super) fn check_global_cycles(&mut self) {
        let mut edges: BTreeMap<Item, BTreeSet<Item>> = BTreeMap::new();
        let mut globals = Vec::new();
        for module in &self.project.modules {
            if module.module_path.first().map(String::as_str)
                == Some(crate::project::PRELUDE_MODULE)
            {
                continue;
            }
            let names = |visit: &dyn Fn(&mut Names)| {
                let mut names = Names {
                    references: self.references.written,
                    module: module.id,
                    found: BTreeSet::new(),
                };
                visit(&mut names);
                names.found
            };
            for declaration in &module.ast.declarations {
                match &declaration.kind {
                    DeclarationKind::Binding(binding) => {
                        let item = Item::Global(module.module_path.clone(), binding.name.clone());
                        let found = names(&|names| names.visit_expression(&binding.value));
                        edges.entry(item.clone()).or_default().extend(found);
                        globals.push((item, module.source.range(binding.span)));
                    }
                    DeclarationKind::Function(function) => {
                        let item =
                            Item::Function(module.module_path.clone(), function.name.clone());
                        let found = names(&|names| names.visit_function(function));
                        edges.entry(item).or_default().extend(found);
                    }
                    DeclarationKind::Impl(implementation) => {
                        for method in &implementation.methods {
                            let found = names(&|names| names.visit_function(method));
                            edges
                                .entry(Item::Method(method.name.clone()))
                                .or_default()
                                .extend(found);
                        }
                    }
                    _ => {}
                }
            }
        }
        for (global, range) in globals {
            if reaches(&edges, &global) {
                let Item::Global(_, name) = &global else {
                    continue;
                };
                self.error(
                    "T0072",
                    format!(
                        "the initializer of `{name}` reaches `{name}` itself, through the globals, functions or methods it uses, so initializing it would never end; compute the value without reading `{name}`"
                    ),
                    range,
                );
            }
        }
    }
}

/// Whether `start`'s initializer reaches `start` again.
fn reaches(edges: &BTreeMap<Item, BTreeSet<Item>>, start: &Item) -> bool {
    let mut seen = BTreeSet::new();
    let mut stack: Vec<&Item> = edges.get(start).into_iter().flatten().collect();
    while let Some(item) = stack.pop() {
        if item == start {
            return true;
        }
        if seen.insert(item) {
            stack.extend(edges.get(item).into_iter().flatten());
        }
    }
    false
}
