use crate::resolver::{NodeKey, ReferenceTarget, SymbolKey, SymbolKind};

use super::*;

impl<'a> TypeChecker<'a> {
    pub(crate) fn declare_symbols(&mut self) {
        for symbol in self.project.symbols.iter().cloned() {
            match symbol.key.kind {
                SymbolKind::Type
                    if symbol.key.module.len() == 1 && symbol.key.module[0] == "builtin" =>
                {
                    if let Some(ty) = primitive_type(&symbol.key.name) {
                        self.declarations
                            .global_types
                            .insert(symbol.key.clone(), ty);
                    }
                }
                SymbolKind::Type | SymbolKind::Variant => {
                    self.declarations.global_types.insert(
                        symbol.key.clone(),
                        Type::Named(symbol.key.clone(), Vec::new()),
                    );
                }
                SymbolKind::Value => {
                    if let Some((ty, mutable)) = self.extern_data_type(&symbol.key) {
                        self.declarations
                            .global_types
                            .insert(symbol.key.clone(), ty);
                        // Imported data is read-only unless declared `mut`.
                        self.declarations
                            .global_mutability
                            .insert(symbol.key.clone(), mutable);
                    } else {
                        let variable = self.fresh_variable();
                        self.declarations
                            .global_types
                            .insert(symbol.key.clone(), variable);
                        self.declarations
                            .global_mutability
                            .insert(symbol.key.clone(), false);
                    }
                }
                SymbolKind::Function => {
                    if let Some((module_index, function, exported)) =
                        self.find_function(&symbol.key, false)
                    {
                        self.register_generic_function(
                            module_index,
                            &function,
                            Some(Generic::Symbol(symbol.key.clone())),
                        );
                        let ty =
                            self.function_type(module_index, &function, exported, false, false);
                        self.declarations
                            .global_types
                            .insert(symbol.key.clone(), ty.clone());
                        std::rc::Rc::make_mut(&mut self.declarations.functions).push(
                            FunctionEntry {
                                module_index,
                                function,
                                key: symbol.key.clone(),
                                receiver: None,
                                receiver_mutable: false,
                                exported: symbol.exported,
                                impl_parameters: Vec::new(),
                            },
                        );
                    } else if let Some(ty) = self.extern_function_type(&symbol.key) {
                        // A foreign function has no Struck body: only its
                        // declared signature participates in call inference.
                        self.declarations
                            .global_types
                            .insert(symbol.key.clone(), ty);
                    }
                }
                SymbolKind::Method | SymbolKind::Trait => {}
            }
        }

        self.declare_methods();
    }

    /// A method signature is public: each `.srd`
    /// impl or trait method declares the type of every parameter but
    /// `this`. A body in `.sr` already carries its signature's types.
    pub(crate) fn check_declared_signatures(&mut self) {
        for module in &self.project.modules {
            for declaration in &module.ast.declarations {
                let methods = match &declaration.kind {
                    DeclarationKind::Impl(implementation) => &implementation.methods,
                    DeclarationKind::Trait(trait_decl) => &trait_decl.methods,
                    _ => continue,
                };
                for method in methods {
                    let skip = usize::from(method.declared_receiver().is_some());
                    for parameter in method.parameters.iter().skip(skip) {
                        if parameter.ty.is_none() {
                            self.error(
                                "T0001",
                                format!(
                                    "method `{}` must declare the type of parameter `{}` in its signature",
                                    method.name, parameter.name
                                ),
                                module.source.range(parameter.span),
                            );
                        }
                    }
                    // `drop` has its own form, reported as O0009.
                    // A method with no signature at all is R0014 alone.
                    let unsigned = self.project.diagnostics.iter().any(|seen| {
                        seen.code == "R0014" && seen.primary == module.source.range(method.span)
                    });
                    if method.result.is_none() && method.name != "drop" && !unsigned {
                        self.error(
                            "T0001",
                            format!(
                                "method `{}` must declare its result type in its signature; write `: unit` if it returns nothing",
                                method.name
                            ),
                            module.source.range(method.span),
                        );
                    }
                }
            }
        }
    }

    pub(crate) fn declare_methods(&mut self) {
        for (module_index, module) in self.project.modules.iter().enumerate() {
            for declaration in &module.ast.declarations {
                let DeclarationKind::Impl(implementation) = &declaration.kind else {
                    continue;
                };
                // An impl on an alias is R0030.
                let on_alias = matches!(
                    self.references.get(&module.key(implementation.target.id)),
                    Some(ReferenceTarget::Global(key)) if self.declarations.aliases.contains_key(key)
                );
                if on_alias || !self.check_impl_parameters(module_index, implementation) {
                    self.declarations
                        .invalid_impls
                        .insert((module_index, implementation.span.start));
                    continue;
                }
                let generic_impl = !implementation.type_parameters.is_empty();
                if generic_impl {
                    self.declarations.impl_targets.insert(
                        module.key(implementation.target.id),
                        (module_index, implementation.target.clone()),
                    );
                }
                // `impl<T> Loud for T`: every type.
                let blanket = match self.references.get(&module.key(implementation.target.id)) {
                    Some(ReferenceTarget::Local { node, .. }) => implementation
                        .type_parameters
                        .iter()
                        .any(|parameter| module.key(parameter.id) == *node),
                    _ => false,
                };
                let target_key = self
                    .references
                    .get(&module.key(implementation.target.id))
                    .and_then(global_reference)
                    .cloned();
                let owner = match (&target_key, &implementation.trait_ref) {
                    (Some(key), _) => key.clone(),
                    // A blanket impl's methods are named after their trait.
                    (None, Some(trait_ref)) if blanket => SymbolKey {
                        module: module.module_path.clone(),
                        name: trait_ref.path.join("."),
                        kind: SymbolKind::Type,
                    },
                    _ => continue,
                };
                if target_key
                    .as_ref()
                    .is_some_and(|key| self.is_record_backed_type(key))
                {
                    self.error(
                        "T0021",
                        format!(
                            "record `{}` is a payload type; implement methods on its qualified variant",
                            owner.name
                        ),
                        module.source.range(implementation.target.span),
                    );
                    continue;
                }
                // `i32` for `impl Double for i32`; `Pair<T>` for a generic impl.
                let generic_target = target_key.as_ref().is_some_and(|key| {
                    self.type_generics(key)
                        .is_some_and(|(_, parameters)| !parameters.is_empty())
                });
                // `Self` is the target as written: `View<str>` for
                // `impl View<str>`, as `View<Slice<i32>>` is for
                // `impl View<Slice<i32>>` (01 §05.04.01).
                let self_type = if generic_impl
                    || generic_target
                    || !implementation.target.arguments.is_empty()
                    || !implementation.target.references.is_empty()
                {
                    self.impl_target_type(module, &implementation.target)
                } else {
                    self.declarations
                        .global_types
                        .get(&owner)
                        .cloned()
                        .unwrap_or_else(|| Type::Named(owner.clone(), Vec::new()))
                };
                let impl_parameters: Vec<NodeKey> = implementation
                    .type_parameters
                    .iter()
                    .map(|parameter| module.key(parameter.id))
                    .collect();
                // The arguments this impl gives its trait.
                let trait_arguments = self
                    .impl_trait_arguments(module_index, implementation, &self_type)
                    .unwrap_or_default();
                if !trait_arguments.is_empty() {
                    self.declarations.impl_trait_arguments.insert(
                        module.key(implementation.target.id),
                        trait_arguments.clone(),
                    );
                }
                if generic_impl {
                    self.declarations.impl_patterns.insert(
                        module.key(implementation.target.id),
                        (self_type.clone(), impl_parameters.clone()),
                    );
                }

                for method in &implementation.methods {
                    let method_key = owner.member(&method.name, SymbolKind::Method);
                    let exported = if blanket {
                        declaration.exported
                    } else {
                        let Some(exported) = self
                            .declarations
                            .symbols
                            .get(&method_key)
                            .map(|symbol| symbol.exported)
                        else {
                            continue;
                        };
                        exported
                    };
                    let receiver_mode = method.declared_receiver();
                    if method.name == "drop" {
                        let mutably_borrowing_self =
                            method.parameters.first().is_some_and(|parameter| {
                                parameter.name == "this"
                                    && matches!(
                                        parameter.ty.as_ref(),
                                        Some(parameter_type)
                                            if parameter_type.path == ["Self"]
                                                && parameter_type.references
                                                    == [crate::ast::ReferenceKind::Mutable]
                                    )
                            });
                        let returns_unit = method.result.as_ref().is_some_and(|result| {
                            result.path == ["unit"]
                                && result.references.is_empty()
                                && result.arguments.is_empty()
                        });
                        if method.parameters.len() != 1 || !mutably_borrowing_self || !returns_unit
                        {
                            self.error(
                                "O0009",
                                "destructors must be declared as `drop(mut this): unit`",
                                module.source.range(method.span),
                            );
                        } else if !self.declarations.destructor_targets.insert(owner.clone()) {
                            self.error(
                                "O0009",
                                format!("type `{}` can declare only one destructor", owner.name),
                                module.source.range(method.span),
                            );
                        }
                    }
                    let ty = self.function_type(
                        module_index,
                        method,
                        exported,
                        receiver_mode.is_some(),
                        true,
                    );
                    let node = module.key(method.id);
                    self.declarations.method_node_types.insert(node, ty.clone());
                    self.declarations
                        .impl_methods
                        .entry(method.name.clone())
                        .or_default()
                        .push(generic_impls::ImplMethod {
                            node,
                            name: method.name.clone(),
                            origin: implementation
                                .trait_ref
                                .as_ref()
                                .map(TypeExpression::written)
                                .unwrap_or_default(),
                            self_type: self_type.clone(),
                            impl_parameters: impl_parameters.clone(),
                            own_parameters: (module_index, method.type_parameters.clone()),
                            ty: ty.clone(),
                            receiver: receiver_mode,
                            blanket,
                            inherited: None,
                            trait_arguments: trait_arguments.clone(),
                        });
                    if let Some(trait_ref) = &implementation.trait_ref {
                        self.declarations
                            .method_overloads
                            .entry(method_key.clone())
                            .or_default()
                            .push((
                                trait_ref.written(),
                                node,
                                receiver_mode,
                                trait_arguments.clone(),
                            ));
                    }
                    // Another impl of the same generic trait keeps the
                    // first method's type under the name; calls pick
                    // between them.
                    if !self.declarations.global_types.contains_key(&method_key) {
                        if let Some(mode) = receiver_mode {
                            self.declarations
                                .method_receivers
                                .insert(method_key.clone(), mode);
                        }
                    }
                    self.declarations
                        .global_types
                        .entry(method_key.clone())
                        .or_insert(ty);
                    if generic_impl || !method.type_parameters.is_empty() {
                        let mut parameters = implementation.type_parameters.clone();
                        parameters.extend(method.type_parameters.iter().cloned());
                        self.declarations
                            .generic_functions
                            .insert(Generic::Method(node), (module_index, parameters));
                        self.declarations
                            .generic_nodes
                            .insert(Generic::Method(node), node);
                    }
                    std::rc::Rc::make_mut(&mut self.declarations.functions).push(FunctionEntry {
                        module_index,
                        function: method.clone(),
                        key: method_key,
                        receiver: Some(self_type.clone()),
                        receiver_mutable: matches!(
                            receiver_mode,
                            Some(ReceiverMode::Mutable) | Some(ReceiverMode::Consume)
                        ),
                        exported,
                        impl_parameters: implementation.type_parameters.clone(),
                    });
                }
                // The defaults the impl leaves out: declared
                // under the impl's key, with the trait's body.
                for inherited in self.inherited_methods(module_index, implementation, &self_type) {
                    let (trait_module, method, map) = &inherited;
                    let method_key = owner.member(&method.name, SymbolKind::Method);
                    let node = self.project.modules[*trait_module].key(method.id);
                    let ty = self.inherited_type(&inherited);
                    let receiver_mode = method.declared_receiver();
                    self.declarations.inherited.insert(
                        (module.key(implementation.target.id), method.name.clone()),
                        map.clone(),
                    );
                    let origin = implementation
                        .trait_ref
                        .as_ref()
                        .map(TypeExpression::written)
                        .unwrap_or_default();
                    self.declarations
                        .impl_methods
                        .entry(method.name.clone())
                        .or_default()
                        .push(generic_impls::ImplMethod {
                            node,
                            name: method.name.clone(),
                            origin: origin.clone(),
                            self_type: self_type.clone(),
                            impl_parameters: impl_parameters.clone(),
                            own_parameters: (*trait_module, method.type_parameters.clone()),
                            ty: ty.clone(),
                            receiver: receiver_mode,
                            blanket,
                            inherited: Some(map.clone()),
                            trait_arguments: trait_arguments.clone(),
                        });
                    self.declarations
                        .method_overloads
                        .entry(method_key.clone())
                        .or_default()
                        .push((origin, node, receiver_mode, trait_arguments.clone()));
                    if !self.declarations.global_types.contains_key(&method_key) {
                        if let Some(mode) = receiver_mode {
                            self.declarations
                                .method_receivers
                                .insert(method_key.clone(), mode);
                        }
                    }
                    self.declarations
                        .global_types
                        .entry(method_key)
                        .or_insert(ty);
                }
            }
        }

        for module in &self.project.modules {
            for declaration in &module.ast.declarations {
                if let DeclarationKind::Binding(binding) = &declaration.kind {
                    let key = SymbolKey {
                        module: module.module_path.clone(),
                        name: binding.name.clone(),
                        kind: SymbolKind::Value,
                    };
                    self.declarations
                        .global_mutability
                        .insert(key, binding.mutable);
                }
            }
        }
    }

    pub(crate) fn function_type(
        &mut self,
        module_index: usize,
        function: &Function,
        exported: bool,
        skip_receiver: bool,
        signature: bool,
    ) -> Type {
        let module = &self.project.modules[module_index];
        let generic = !function.type_parameters.is_empty();
        let mut parameters = Vec::with_capacity(function.parameters.len());
        // `Copy` reads lend to a result that may view only when no other
        // parameter can (02 §06.01.06 "Modes").
        let copy_reads_lend = function.result.as_ref().is_some_and(result_may_borrow)
            && !function.parameters.iter().any(|parameter| {
                let Some(written) = &parameter.ty else {
                    return parameter.name == "this";
                };
                parameter.mode == ParameterMode::Mut
                    || !written.references.is_empty()
                    || (parameter.mode == ParameterMode::Read && {
                        let ty = self.mode_parameter_type(module, parameter.mode, written);
                        matches!(ty, Type::Reference { .. }) || super::generics::holds_borrow(&ty)
                    })
            });
        for (position, parameter) in function.parameters.iter().enumerate() {
            let receiver = position == 0 && skip_receiver;
            let by_value = parameter.mode == ParameterMode::Read
                && parameter
                    .ty
                    .as_ref()
                    .is_some_and(|ty| ty.references.is_empty());
            if receiver && !by_value {
                continue;
            }
            // A bare parameter that isn't a receiver reads unless it is
            // `Copy` (02 §06.01.06 "Modes"), so only `this: Self` is given.
            if receiver {
                if let Some(ty) = &parameter.ty {
                    let ty = self.type_from_expression(module, ty);
                    self.output
                        .by_value_parameters
                        .push((module.key(parameter.id), ty));
                }
                continue;
            }
            let written = parameter
                .ty
                .as_ref()
                .map(|ty| self.mode_parameter_type(module, parameter.mode, ty))
                // A `Copy` read the result may view is read through `&`
                // (02 §06.01.06 "Modes").
                .map(|ty| match ty {
                    Type::Reference { .. } => ty,
                    ty if parameter.mode == ParameterMode::Read
                        && !super::generics::holds_borrow(&ty)
                        && function.result.as_ref().is_some_and(result_may_borrow)
                        && copy_reads_lend
                        && parameter
                            .ty
                            .as_ref()
                            .is_some_and(|written| written.references.is_empty()) =>
                    {
                        Type::Reference {
                            mutable: false,
                            target: Box::new(ty),
                        }
                    }
                    ty => ty,
                });
            match written {
                Some(ty) => parameters.push(ty),
                // A method's `.srd` signature: `check_declared_signatures`
                // reports it (T0001), and nothing is inferred for it.
                None if signature => parameters.push(Type::Error),
                // A generic function's signature is written out, so each
                // use instantiates it without sharing inference variables.
                None if generic => {
                    self.error(
                        "T0038",
                        format!(
                            "generic function `{}` must declare the type of parameter `{}`",
                            function.name, parameter.name
                        ),
                        module.source.range(parameter.span),
                    );
                    parameters.push(Type::Error);
                }
                None => {
                    if exported {
                        self.error(
                            "T0001",
                            format!(
                                "exported function `{}` must declare the type of parameter `{}`",
                                function.name, parameter.name
                            ),
                            module.source.range(parameter.span),
                        );
                    }
                    parameters.push(self.fresh_variable());
                }
            }
        }
        let result = match &function.result {
            Some(ty) => self.result_type_from_expression(module, ty),
            // A method's `.srd` signature writes its result, `unit` too:
            // `check_declared_signatures` reports it (T0001).
            None if signature => Type::Error,
            // A generic function writes its result, `unit` too.
            None if generic => {
                self.error(
                    "T0038",
                    format!(
                        "generic function `{}` must declare its result type; write `: unit` if it returns nothing",
                        function.name
                    ),
                    module.source.range(function.span),
                );
                Type::Error
            }
            None => {
                if exported {
                    self.error(
                        "T0001",
                        format!(
                            "exported function `{}` must declare its result type",
                            function.name
                        ),
                        module.source.range(function.span),
                    );
                }
                self.fresh_variable()
            }
        };
        Type::Function(parameters, Box::new(result))
    }

    /// Records `function`'s type parameters, under `generic` and, for a
    /// recursive call in its body, under its own node.
    pub(crate) fn register_generic_function(
        &mut self,
        module_index: usize,
        function: &Function,
        generic: Option<Generic>,
    ) {
        if function.type_parameters.is_empty() {
            return;
        }
        let module = &self.project.modules[module_index];
        let node = module.key(function.id);
        let entry = (module_index, function.type_parameters.clone());
        self.declarations
            .generic_functions
            .insert(Generic::Local(node), entry.clone());
        self.declarations
            .generic_nodes
            .insert(Generic::Local(node), node);
        if let Some(generic) = generic {
            self.declarations
                .generic_nodes
                .insert(generic.clone(), node);
            self.declarations.generic_functions.insert(generic, entry);
        }
    }

    pub(crate) fn find_function(
        &self,
        key: &SymbolKey,
        method: bool,
    ) -> Option<(usize, Function, bool)> {
        for (module_index, module) in self.project.modules.iter().enumerate() {
            for declaration in &module.ast.declarations {
                match &declaration.kind {
                    DeclarationKind::Function(function)
                        if !method
                            && module.module_path == key.module
                            && function.name == key.name =>
                    {
                        return Some((module_index, function.clone(), declaration.exported));
                    }
                    DeclarationKind::Impl(implementation) if method => {
                        let target = self
                            .references
                            .get(&module.key(implementation.target.id))
                            .and_then(global_reference);
                        for function in &implementation.methods {
                            if target.is_some_and(|target| {
                                target.module == key.module
                                    && SymbolKey::member_name(&target.name, &function.name)
                                        == key.name
                            }) {
                                return Some((
                                    module_index,
                                    function.clone(),
                                    declaration.exported,
                                ));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        None
    }

    /// Finds a foreign function declaration matching the key and resolves its
    /// declared signature. Foreign functions have no Struck body.
    pub(crate) fn extern_function_type(&mut self, key: &SymbolKey) -> Option<Type> {
        let (module_index, parameters, result) =
            self.project
                .modules
                .iter()
                .enumerate()
                .find_map(|(module_index, module)| {
                    if module.module_path != key.module {
                        return None;
                    }
                    for declaration in &module.ast.declarations {
                        let DeclarationKind::Extern(extern_decl) = &declaration.kind else {
                            continue;
                        };
                        for item in &extern_decl.items {
                            let ExternItem::Function(function) = item else {
                                continue;
                            };
                            if function.name != key.name
                                || function.direction == ExternDirection::Export
                            {
                                continue;
                            }
                            return Some((
                                module_index,
                                function
                                    .parameters
                                    .iter()
                                    .map(|parameter| (parameter.mode, parameter.ty.clone()))
                                    .collect::<Vec<_>>(),
                                function.result.clone(),
                            ));
                        }
                    }
                    None
                })?;
        let module = &self.project.modules[module_index];
        let parameters = parameters
            .into_iter()
            .map(|(mode, ty)| match ty {
                Some(ty) => {
                    let written = ty.references.is_empty();
                    match self.mode_parameter_type(module, mode, &ty) {
                        // A record read crosses by address, `Copy` or not
                        // (04 §12.05); a raw pointer is an address itself
                        // (02 §06.06) and a handle a `u64` (04 §12.06).
                        Type::Named(key, arguments)
                            if mode == ParameterMode::Read
                                && written
                                && !super::is_prelude_type(&key, "Pointer")
                                && !super::is_prelude_type(&key, "PointerMut")
                                && !super::is_prelude_type(&key, "Handle")
                                && matches!(
                                    self.declarations.type_definitions.get(&key),
                                    Some((_, declaration))
                                        if matches!(declaration.definition, TypeDefinition::Record(_))
                                ) =>
                        {
                            Type::Reference {
                                mutable: false,
                                target: Box::new(Type::Named(key, arguments)),
                            }
                        }
                        ty => ty,
                    }
                }
                None => Type::Error,
            })
            .collect::<Vec<_>>();
        // A foreign `str` result is the ABI's to refuse (A0001, 04 §12.05),
        // not T0061.
        let outer = std::mem::replace(&mut self.state.names_unsized, true);
        let result = self.result_type_from_expression(module, &result);
        self.state.names_unsized = outer;
        Some(Type::Function(parameters, Box::new(result)))
    }

    /// Finds a foreign data declaration matching the key and resolves its
    /// declared type.
    pub(crate) fn extern_data_type(&mut self, key: &SymbolKey) -> Option<(Type, bool)> {
        let (module_index, ty, mutable) =
            self.project
                .modules
                .iter()
                .enumerate()
                .find_map(|(module_index, module)| {
                    if module.module_path != key.module {
                        return None;
                    }
                    for declaration in &module.ast.declarations {
                        let DeclarationKind::Extern(extern_decl) = &declaration.kind else {
                            continue;
                        };
                        for item in &extern_decl.items {
                            let ExternItem::Data(data) = item else {
                                continue;
                            };
                            if data.name != key.name || data.direction == ExternDirection::Export {
                                continue;
                            }
                            return Some((module_index, data.ty.clone(), data.mutable));
                        }
                    }
                    None
                })?;
        let module = &self.project.modules[module_index];
        let ty = self.type_from_expression(module, &ty);
        Some((ty, mutable))
    }
}

/// Whether a result written as `ty` may hold a borrow: a reference, a view
/// type, or a type with one among its arguments (02 §06.01.06 "Modes").
fn result_may_borrow(ty: &crate::ast::TypeExpression) -> bool {
    !ty.references.is_empty()
        || (ty.path.len() == 1 && matches!(ty.path[0].as_str(), "str" | "Slice" | "Row" | "RowMut"))
        || ty.arguments.iter().any(result_may_borrow)
}
