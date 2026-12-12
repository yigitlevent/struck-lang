//! Aliases: `type X = T;` names `T`, and an `X` is a `T` in every position
//! (01 §05.08).

use super::generics::generic_arity_message;
use super::*;
use crate::resolver::ResolvedModule;

impl<'a> TypeChecker<'a> {
    /// The type the alias `key` names, with the arguments `expression`
    /// writes in place of the alias's type parameters: `Pair<i32>` under
    /// `type Pair<T> = (T, T);` is `(i32, i32)`. A wrong argument count is
    /// T0035; an alias that reaches itself (R0029) is the error type.
    pub(crate) fn alias_type(
        &mut self,
        module: &ResolvedModule,
        expression: &TypeExpression,
        key: &SymbolKey,
    ) -> Type {
        let Some((_, declaration)) = self.declarations.aliases.get(key) else {
            return Type::Error;
        };
        if expression.arguments.len() != declaration.type_parameters.len() {
            let message = generic_arity_message(
                &key.name,
                &declaration.type_parameters,
                expression.arguments.len(),
            );
            self.error("T0035", message, module.source.range(expression.span));
            return Type::Error;
        }
        let arguments: Vec<Type> = expression
            .arguments
            .iter()
            .map(|argument| self.type_from_expression(module, argument))
            .collect();
        let ty = self.expand_alias(key, arguments);
        self.output
            .alias_expansions
            .insert(module.key(expression.id), ty.clone());
        ty
    }

    /// The type the alias `key` names, with a fresh variable for each of
    /// its type parameters, for a use that leaves them to inference
    /// (`Spot { x: 1 }` under `type Spot = Point;`).
    pub(crate) fn instantiate_alias(&mut self, key: &SymbolKey) -> Type {
        let count = self
            .declarations
            .aliases
            .get(key)
            .map_or(0, |(_, declaration)| declaration.type_parameters.len());
        let arguments = (0..count).map(|_| self.fresh_variable()).collect();
        self.expand_alias(key, arguments)
    }

    /// The alias's type with `arguments` for its type parameters, in order.
    /// Its type is converted once, where it is declared; a value of an
    /// unsized type is checked where the alias is used.
    fn expand_alias(&mut self, key: &SymbolKey, arguments: Vec<Type>) -> Type {
        let Some((alias_module, declaration)) = self.declarations.aliases.get(key).cloned() else {
            return Type::Error;
        };
        let TypeDefinition::Alias(target) = &declaration.definition else {
            return Type::Error;
        };
        if self.state.expanding_aliases.contains(key) {
            return Type::Error;
        }
        self.state.expanding_aliases.push(key.clone());
        let previous = std::mem::replace(&mut self.state.names_unsized, true);
        let named = self.declared_type(alias_module, target);
        self.state.names_unsized = previous;
        self.state.expanding_aliases.pop();
        let declaring = &self.project.modules[alias_module];
        let map = declaration
            .type_parameters
            .iter()
            .map(|parameter| declaring.key(parameter.id))
            .zip(arguments)
            .collect();
        generics::substitute(&named, &map)
    }
}
