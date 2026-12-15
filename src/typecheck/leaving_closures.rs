//! The lambdas that leave their scope through a call (03 §09.02 "Closures
//! that leave their scope"), which move the captures their function owns:
//! one given to a returned call whose result can hold it, and one given to
//! a parameter that runs on another thread. `Thread.spawn`'s first
//! parameter runs on another thread, and so does a `move` parameter of a
//! function of the package whose body gives it to one, through any number
//! of functions. The resolver marks the lambdas a `return` or a record
//! field gives out directly.

use crate::ast::{
    walk_expression, walk_statement, Expression, ExpressionKind, ParameterMode, RecordInitializer,
    Statement, UnaryOperator, Visitor,
};
use crate::resolver::{CaptureKind, ReferenceTarget, SymbolKind};

use super::*;

/// The parameter a call argument meets.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Target {
    /// A parameter the prelude runs on another thread (`Thread.spawn`).
    Thread,
    /// The parameter at a position of a function or method.
    Parameter(SymbolKey, usize),
}

/// What one function body gives to calls.
#[derive(Default)]
struct Sites {
    /// A `move` parameter of the enclosing function, given on.
    forwards: Vec<((SymbolKey, usize), Target)>,
    /// Every argument, by its node: a lambda's captures and the ownership
    /// check read it.
    arguments: Vec<(NodeKey, Target)>,
    /// The lambdas given to a returned call whose result can hold them.
    returned: Vec<NodeKey>,
}

impl TypeChecker<'_> {
    /// Moves the owned captures of each lambda that leaves through a call,
    /// and records each argument given to a parameter that runs on another
    /// thread.
    pub(crate) fn leaving_captures(&mut self) {
        let mut sites = Sites::default();
        let functions = std::rc::Rc::clone(&self.declarations.functions);
        let mut move_parameters = BTreeMap::new();
        let mut names = BTreeMap::new();
        for entry in functions.iter() {
            let module = &self.project.modules[entry.module_index];
            for (position, parameter) in entry.function.parameters.iter().enumerate() {
                if parameter.mode == ParameterMode::Move {
                    move_parameters.insert(module.key(parameter.id), (entry.key.clone(), position));
                    names.insert((entry.key.clone(), position), parameter.name.clone());
                }
            }
        }
        for entry in functions.iter() {
            let Some(body) = &entry.function.body else {
                continue;
            };
            let mut collector = CallSites {
                checker: self,
                module_index: entry.module_index,
                move_parameters: &move_parameters,
                sites: &mut sites,
            };
            collector.visit_block(body);
        }
        let mut threads: BTreeSet<(SymbolKey, usize)> = BTreeSet::new();
        let runs_on_a_thread =
            |threads: &BTreeSet<(SymbolKey, usize)>, target: &Target| match target {
                Target::Thread => true,
                Target::Parameter(key, position) => threads.contains(&(key.clone(), *position)),
            };
        loop {
            let mut changed = false;
            for (parameter, target) in &sites.forwards {
                if runs_on_a_thread(&threads, target) {
                    changed |= threads.insert(parameter.clone());
                }
            }
            if !changed {
                break;
            }
        }
        let mut leaving = sites.returned;
        for (argument, target) in &sites.arguments {
            if runs_on_a_thread(&threads, target) {
                self.output.thread_arguments.insert(*argument);
                leaving.push(*argument);
            }
        }
        for lambda in leaving {
            if let Some(captures) = self.output.captures.get_mut(&lambda) {
                for capture in captures.iter_mut().filter(|capture| capture.owned) {
                    capture.kind = CaptureKind::Move;
                }
            }
        }
        for parameter in threads {
            if let Some(name) = names.remove(&parameter) {
                self.output.thread_parameters.insert((parameter.0, name));
            }
        }
    }

    /// The function or method a call's callee names, and the position of
    /// its first argument among the parameters: one past `this` for a call
    /// on a value. `Thread` for a prelude operation that runs its argument
    /// on another thread.
    fn call_target(&self, module_index: usize, callee: &Expression) -> Option<(Target, usize)> {
        let module = &self.project.modules[module_index];
        let callee = match &callee.kind {
            ExpressionKind::Turbofish { value, .. } => &**value,
            _ => callee,
        };
        let prelude = |key: &SymbolKey| key.module == [crate::project::PRELUDE_MODULE];
        match &callee.kind {
            ExpressionKind::Name(_) => match self.references.get(&module.key(callee.id)) {
                Some(ReferenceTarget::Global(key)) if key.kind == SymbolKind::Function => {
                    Some((Target::Parameter(key.clone(), 0), 0))
                }
                _ => None,
            },
            ExpressionKind::Field { value, name } => {
                match self.references.get(&module.key(value.id)) {
                    Some(ReferenceTarget::Global(key)) if key.kind == SymbolKind::Type => {
                        if prelude(key) {
                            return crate::project::known(&key.name, name)
                                .filter(|known| known.on_a_thread)
                                .map(|_| (Target::Thread, 0));
                        }
                        Some((
                            Target::Parameter(key.member(name, SymbolKind::Method), 0),
                            0,
                        ))
                    }
                    Some(ReferenceTarget::Global(_)) => None,
                    _ => {
                        let mut ty = self
                            .output
                            .expression_types
                            .get(&module.key(value.id))
                            .map(|ty| self.resolve_type(ty));
                        while let Some(Type::Reference { target, .. }) = ty {
                            ty = Some(*target);
                        }
                        match ty {
                            Some(Type::Named(key, _)) if !prelude(&key) => Some((
                                Target::Parameter(key.member(name, SymbolKind::Method), 0),
                                1,
                            )),
                            _ => None,
                        }
                    }
                }
            }
            _ => None,
        }
    }
}

impl TypeChecker<'_> {
    /// Whether a value of type `ty` may hold a closure: a closure or `dyn
    /// Fn`, a type parameter, a type of the package, or a prelude type or
    /// tuple with such a part.
    fn can_hold_a_closure(&self, ty: &Type) -> bool {
        match ty {
            Type::Closure { .. }
            | Type::DynamicFunction { .. }
            | Type::Parameter { .. }
            | Type::Variable(_) => true,
            Type::Named(key, arguments) => {
                key.module != [crate::project::PRELUDE_MODULE]
                    || arguments
                        .iter()
                        .any(|argument| self.can_hold_a_closure(argument))
            }
            Type::Tuple(elements) => elements
                .iter()
                .any(|element| self.can_hold_a_closure(element)),
            _ => false,
        }
    }
}

/// Collects what one body gives to calls.
struct CallSites<'c, 'a> {
    checker: &'c TypeChecker<'a>,
    module_index: usize,
    move_parameters: &'c BTreeMap<NodeKey, (SymbolKey, usize)>,
    sites: &'c mut Sites,
}

impl CallSites<'_, '_> {
    /// Collects the lambdas a returned `value` gives to calls whose result
    /// can hold them, through the boxes, records and tuples it builds.
    fn returned(&mut self, value: &Expression, in_call: bool) {
        match &value.kind {
            ExpressionKind::Lambda { .. } if in_call => {
                let module = &self.checker.project.modules[self.module_index];
                self.sites.returned.push(module.key(value.id));
            }
            ExpressionKind::Call { arguments, .. } => {
                let module = &self.checker.project.modules[self.module_index];
                let holds = self
                    .checker
                    .output
                    .expression_types
                    .get(&module.key(value.id))
                    .is_some_and(|ty| {
                        self.checker
                            .can_hold_a_closure(&self.checker.resolve_type(ty))
                    });
                if holds {
                    for argument in arguments {
                        self.returned(argument, true);
                    }
                }
            }
            ExpressionKind::Tuple(elements) | ExpressionKind::ArrayLiteral(elements) => {
                for element in elements {
                    self.returned(element, in_call);
                }
            }
            ExpressionKind::Record { fields, .. } => {
                for field in fields {
                    if let RecordInitializer::Field { value, .. } = field {
                        self.returned(value, in_call);
                    }
                }
            }
            ExpressionKind::Unary {
                operator: UnaryOperator::Move,
                operand,
            } => self.returned(operand, in_call),
            _ => {}
        }
    }
}

impl<'ast> Visitor<'ast> for CallSites<'_, '_> {
    fn visit_statement(&mut self, statement: &'ast Statement) {
        if let Statement::Return {
            value: Some(value), ..
        } = statement
        {
            self.returned(value, false);
        }
        walk_statement(self, statement);
    }

    fn visit_expression(&mut self, expression: &'ast Expression) {
        if let ExpressionKind::Call { callee, arguments } = &expression.kind {
            if let Some((target, offset)) = self.checker.call_target(self.module_index, callee) {
                let module = &self.checker.project.modules[self.module_index];
                for (index, argument) in arguments.iter().enumerate() {
                    let target = match &target {
                        Target::Thread if index == 0 => Target::Thread,
                        Target::Thread => continue,
                        Target::Parameter(key, _) => Target::Parameter(key.clone(), index + offset),
                    };
                    let argument = match &argument.kind {
                        ExpressionKind::Unary {
                            operator: UnaryOperator::Move,
                            operand,
                        } => &**operand,
                        _ => argument,
                    };
                    if let ExpressionKind::Name(_) = &argument.kind {
                        if let Some(ReferenceTarget::Local { node, .. }) =
                            self.checker.references.get(&module.key(argument.id))
                        {
                            if let Some(parameter) = self.move_parameters.get(node) {
                                self.sites
                                    .forwards
                                    .push((parameter.clone(), target.clone()));
                            }
                        }
                    }
                    self.sites.arguments.push((module.key(argument.id), target));
                }
            }
        }
        walk_expression(self, expression);
    }
}
