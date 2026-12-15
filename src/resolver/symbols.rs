use super::packages::PackageScope;
use super::*;

/// The bounds the checker knows before traits exist.
pub(crate) const BUILTIN_BOUNDS: &[&str] = &["Copy", "Send", "Sync"];

struct LocalSymbol {
    name: String,
    kind: LocalKind,
    declaration: SourceRange,
    node: NodeId,
}

/// What declared a local, for the R0010 shadowing message.
#[derive(Clone, Copy)]
pub(super) enum LocalKind {
    Receiver,
    Parameter,
    /// A `move` parameter: the function owns its value.
    MoveParameter,
    Local,
    Function,
    LoopVariable,
    MatchBinding,
}

impl LocalKind {
    fn describe(self) -> &'static str {
        match self {
            LocalKind::Receiver => "receiver",
            LocalKind::Parameter | LocalKind::MoveParameter => "parameter",
            LocalKind::Local => "local",
            LocalKind::Function => "local function",
            LocalKind::LoopVariable => "loop variable",
            LocalKind::MatchBinding => "match binding",
        }
    }
}

/// A lambda being resolved: its node, the index of its parameter scope, and
/// whether it moves its captures. A local declared in a lower scope is a
/// capture.
struct OpenLambda {
    node: NodeId,
    depth: usize,
    is_move: bool,
    /// Whether it leaves its function: the locals it captures move in
    /// (02 §06.01.06 "Modes").
    escapes: bool,
}

pub(super) struct ModuleResolver<'a> {
    module: &'a ResolvedModule,
    symbols: &'a SymbolIndex,
    imports: &'a BTreeMap<(Namespace, String), SymbolKey>,
    bindings: &'a AssociatedBindings,
    /// Which package each module belongs to (06 §15.12).
    package_scope: &'a PackageScope,
    scopes: Vec<BTreeMap<String, LocalSymbol>>,
    /// The impl target key while resolving impl methods, so `Self` types resolve.
    self_type: Option<SymbolKey>,
    /// The target of a generic impl (`impl<T> Pair<T>`): there `Self` is
    /// that type, arguments included, which the checker reads.
    generic_target: Option<NodeId>,
    /// Inside a trait: `Self` is the trait's own parameter, its declaration
    /// node; each associated type is one too.
    trait_self: Option<(NodeId, BTreeMap<String, NodeId>)>,
    /// Inside `impl Trait for Type`: the trait, so `Self.Item` finds the
    /// impl's binding.
    /// The trait of the impl being resolved, and how it is written.
    impl_trait: Option<(SymbolKey, String)>,
    lambdas: Vec<OpenLambda>,
    /// The lambdas that leave their function: those a `return` gives out
    /// and those in a field of a record or variant (03 §09.02).
    escaping: BTreeSet<NodeId>,
    /// The type parameters in scope, innermost list last: each name with its
    /// declaring node and range.
    type_parameters: Vec<BTreeMap<String, (NodeId, SourceRange)>>,
    pub(super) type_parameter_info: BTreeMap<NodeKey, TypeParameterInfo>,
    pub(super) associated_types: BTreeMap<NodeKey, NodeKey>,
    pub(super) projections: BTreeMap<NodeKey, (NodeKey, String)>,
    pub(super) associated_type_parameters: BTreeMap<NodeKey, Vec<NodeKey>>,
    /// The type parameters of the impl being resolved, in order.
    impl_parameters: Vec<NodeId>,
    /// The target of a blanket impl (`impl<T: Stream> Loud for T`): its
    /// type parameter's declaring node, so `Self.Item` is `T.Item`.
    blanket_target: Option<NodeId>,
    pub(super) trait_bounds: BTreeMap<NodeKey, Vec<TypeExpression>>,
    pub(super) self_types: BTreeMap<NodeKey, NodeKey>,
    pub(super) where_predicates: BTreeMap<NodeKey, Vec<WherePredicate>>,
    pub(super) references: Vec<ResolvedReference>,
    pub(super) locals: Vec<super::LocalBinding>,
    pub(super) captures: BTreeMap<NodeKey, Vec<Capture>>,
    pub(super) open_stages: BTreeSet<NodeKey>,
    pub(super) diagnostics: Vec<Diagnostic>,
}

impl<'a> ModuleResolver<'a> {
    /// Reports the error `code` at `range`.
    pub(super) fn error(&mut self, code: &str, message: impl Into<String>, range: SourceRange) {
        self.diagnostics
            .push(Diagnostic::error(code, message, range));
    }

    pub(super) fn new(
        module: &'a ResolvedModule,
        symbols: &'a SymbolIndex,
        imports: &'a BTreeMap<(Namespace, String), SymbolKey>,
        bindings: &'a AssociatedBindings,
        package_scope: &'a PackageScope,
    ) -> Self {
        Self {
            module,
            symbols,
            imports,
            bindings,
            package_scope,
            scopes: Vec::new(),
            self_type: None,
            generic_target: None,
            trait_self: None,
            impl_trait: None,
            lambdas: Vec::new(),
            escaping: BTreeSet::new(),
            type_parameters: Vec::new(),
            type_parameter_info: BTreeMap::new(),
            associated_types: BTreeMap::new(),
            projections: BTreeMap::new(),
            associated_type_parameters: BTreeMap::new(),
            impl_parameters: Vec::new(),
            blanket_target: None,
            trait_bounds: BTreeMap::new(),
            self_types: BTreeMap::new(),
            where_predicates: BTreeMap::new(),
            references: Vec::new(),
            locals: Vec::new(),
            captures: BTreeMap::new(),
            open_stages: BTreeSet::new(),
            diagnostics: Vec::new(),
        }
    }

    pub(super) fn resolve_module(&mut self) {
        for declaration in &self.module.ast.declarations {
            match &declaration.kind {
                DeclarationKind::Type(type_decl) => {
                    self.declare_type_parameters(&type_decl.type_parameters);
                    if let TypeDefinition::Record(fields) | TypeDefinition::Schema(fields) =
                        &type_decl.definition
                    {
                        for field in fields {
                            self.resolve_type(&field.ty);
                        }
                    } else if let TypeDefinition::Union(variants) = &type_decl.definition {
                        for variant in variants {
                            if let Some(fields) = &variant.fields {
                                for field in fields {
                                    self.resolve_type(&field.ty);
                                }
                            }
                        }
                    } else if let TypeDefinition::Nominal(base) | TypeDefinition::Alias(base) =
                        &type_decl.definition
                    {
                        self.resolve_type(base);
                    }
                    self.type_parameters.pop();
                }
                DeclarationKind::Function(function) => {
                    self.resolve_function(function, false, false);
                }
                DeclarationKind::Binding(binding) => {
                    if let Some(annotation) = &binding.annotation {
                        self.resolve_type(annotation);
                    }
                    self.resolve_expression(&binding.value);
                }
                DeclarationKind::Impl(implementation) => {
                    // `impl<T> Pair<T>`: the parameters are in scope for
                    // the target, the trait and every method.
                    self.declare_type_parameters(&implementation.type_parameters);
                    self.impl_parameters = implementation
                        .type_parameters
                        .iter()
                        .map(|parameter| parameter.id)
                        .collect();
                    self.resolve_type(&implementation.target);
                    self.blanket_target = implementation
                        .type_parameters
                        .iter()
                        .find(|parameter| {
                            implementation.target.path == [parameter.name.as_str()]
                                && implementation.target.arguments.is_empty()
                                && implementation.target.references.is_empty()
                        })
                        .map(|parameter| parameter.id);
                    if !implementation.type_parameters.is_empty() {
                        self.generic_target = Some(implementation.target.id);
                    }
                    self.self_type = helpers::resolve_named_key(
                        &self.module.module_path,
                        &implementation.target,
                        self.symbols,
                        self.imports,
                        self.package_scope,
                    );
                    if let Some(trait_ref) = &implementation.trait_ref {
                        self.impl_trait = self
                            .resolve_trait_ref(trait_ref)
                            .map(|key| (key, trait_ref.written()));
                    }
                    for binding in &implementation.associated_types {
                        self.resolve_type(&binding.ty);
                    }
                    for method in &implementation.methods {
                        self.resolve_function(method, true, false);
                    }
                    self.self_type = None;
                    self.generic_target = None;
                    self.impl_trait = None;
                    self.impl_parameters.clear();
                    self.blanket_target = None;
                    self.type_parameters.pop();
                }
                DeclarationKind::Trait(trait_decl) => self.resolve_trait(trait_decl),
                DeclarationKind::Extern(extern_decl) => {
                    // Resolve the type annotations on every extern item so
                    // that referenced types are required to exist.
                    for item in &extern_decl.items {
                        match item {
                            ExternItem::Function(function) => {
                                for parameter in &function.parameters {
                                    if let Some(ty) = &parameter.ty {
                                        self.resolve_type(ty);
                                    }
                                }
                                self.resolve_type(&function.result);
                            }
                            ExternItem::Data(data) => {
                                self.resolve_type(&data.ty);
                            }
                        }
                    }
                }
                DeclarationKind::Import(_) => {}
            }
        }
    }

    pub(super) fn resolve_function(
        &mut self,
        function: &Function,
        has_receiver: bool,
        local_recursive_name: bool,
    ) {
        self.declare_type_parameters(&function.type_parameters);
        for predicate in &function.where_clause {
            self.resolve_where_predicate(function.id, predicate);
        }
        self.push_scope();
        let declared_receiver = has_receiver && function.declared_receiver().is_some();
        if declared_receiver {
            let range = self.module.source.range(function.span);
            self.insert_local(
                "this".to_owned(),
                LocalKind::Receiver,
                range,
                function.parameters[0].id,
            );
        }
        if function.recursive && local_recursive_name {
            self.insert_local(
                function.name.clone(),
                LocalKind::Function,
                self.module.source.range(function.span),
                function.id,
            );
        }
        for (position, parameter) in function.parameters.iter().enumerate() {
            if let Some(ty) = &parameter.ty {
                self.resolve_type(ty);
            }
            // A declared receiver is the implicit `this` local already inserted at the
            // function head; registering the parameter again would duplicate it.
            if position == 0 && declared_receiver {
                continue;
            }
            if parameter.name == "this" {
                self.misplaced_this(parameter.span);
                continue;
            }
            self.insert_local(
                parameter.name.clone(),
                parameter_kind(parameter),
                self.module.source.range(parameter.span),
                parameter.id,
            );
        }
        if let Some(result) = &function.result {
            self.resolve_type(result);
        }
        if let Some(ref body) = function.body {
            self.resolve_block(body);
        }
        self.pop_scope(
            function
                .body
                .as_ref()
                .map_or(function.span, |body| body.span),
        );
        self.type_parameters.pop();
    }

    /// A trait's parameters, associated types and method signatures. Inside
    /// it `Self` is the implementing type, a parameter of the trait, and
    /// `Self.Item` is another.
    fn resolve_trait(&mut self, trait_decl: &TraitDeclaration) {
        // A parameter's default may name `Self`: `trait Add<Rhs = Self>`.
        self.trait_self = Some((trait_decl.id, BTreeMap::new()));
        self.declare_type_parameters(&trait_decl.type_parameters);
        self.trait_self = None;
        let mut associated = BTreeMap::new();
        let mut first_ranges: BTreeMap<&str, SourceRange> = BTreeMap::new();
        for item in &trait_decl.associated_types {
            let range = self.module.source.range(item.span);
            if let Some(first) = first_ranges.get(item.name.as_str()) {
                let mut diagnostic = Diagnostic::error(
                    "R0001",
                    format!("duplicate declaration of `Self.{}`", item.name),
                    range,
                );
                diagnostic.related.push(RelatedLocation {
                    message: "first declaration is here".to_owned(),
                    range: first.clone(),
                });
                self.diagnostics.push(diagnostic);
                continue;
            }
            first_ranges.insert(&item.name, range);
            associated.insert(item.name.clone(), item.id);
            self.type_parameter_info.insert(
                self.module.key(item.id),
                TypeParameterInfo {
                    name: format!("Self.{}", item.name),
                    bounds: Vec::new(),
                },
            );
            for bound in &item.bounds {
                self.bound_parameter(item.id, bound);
            }
        }
        self.type_parameter_info.insert(
            self.module.key(trait_decl.id),
            TypeParameterInfo {
                name: "Self".to_owned(),
                bounds: Vec::new(),
            },
        );
        self.trait_self = Some((trait_decl.id, associated));
        let mut method_ranges: BTreeMap<&str, SourceRange> = BTreeMap::new();
        for method in &trait_decl.methods {
            let range = self.module.source.range(method.span);
            if let Some(first) = method_ranges.get(method.name.as_str()) {
                let mut diagnostic = Diagnostic::error(
                    "R0009",
                    format!("duplicate method `{}.{}`", trait_decl.name, method.name),
                    range.clone(),
                );
                diagnostic.related.push(RelatedLocation {
                    message: "first method declaration is here".to_owned(),
                    range: first.clone(),
                });
                self.diagnostics.push(diagnostic);
            } else {
                method_ranges.insert(&method.name, range);
            }
            self.resolve_function(method, true, false);
        }
        self.trait_self = None;
        self.type_parameters.pop();
    }

    /// The trait `impl Trait for Type` names; a name that is not a trait is
    /// R0020.
    fn resolve_trait_ref(&mut self, trait_ref: &TypeExpression) -> Option<SymbolKey> {
        for argument in &trait_ref.arguments {
            self.resolve_type(argument);
        }
        let found = match (&trait_ref.package, trait_ref.path.as_slice()) {
            (Some(package), [name]) => helpers::qualified_type(
                &self.module.module_path,
                package,
                name,
                self.symbols,
                self.package_scope,
            )
            .map_err(Some),
            _ => resolve_type_key(
                &self.module.module_path,
                &trait_ref.path,
                self.symbols,
                self.imports,
                self.package_scope,
            )
            .ok_or(None),
        };
        let key = match found {
            Ok(key) => key,
            Err(message) => {
                let message = message.unwrap_or_else(|| {
                    format!("trait `{}` is not declared", trait_ref.path.join("."))
                });
                self.error(
                    "R0007",
                    message,
                    self.module.source.range(trait_ref.path_span),
                );
                return None;
            }
        };
        if key.kind != SymbolKind::Trait {
            self.error(
                "R0020",
                format!(
                    "`{}` is not a trait; `when X` names a trait",
                    trait_ref.path.join(".")
                ),
                self.module.source.range(trait_ref.path_span),
            );
            return None;
        }
        self.references.push(ResolvedReference {
            name: match &trait_ref.package {
                Some(package) => format!("{package}:{}", trait_ref.path.join(".")),
                None => trait_ref.path.join("."),
            },
            range: self.module.source.range(trait_ref.path_span),
            node: self.module.key(trait_ref.id),
            target: ReferenceTarget::Global(key.clone()),
        });
        Some(key)
    }

    /// Opens a scope with `parameters` and resolves their bounds and
    /// defaults; the caller pops it. A parameter may not reuse a name in
    /// scope (R0010), as nothing else may.
    fn declare_type_parameters(&mut self, parameters: &[TypeParameter]) {
        self.type_parameters.push(BTreeMap::new());
        for parameter in parameters {
            // A default sees only the parameters before it (01 §05.06).
            if let Some(default) = &parameter.default {
                self.resolve_type(default);
            }
            let range = self.module.source.range(parameter.span);
            let shadowed = self
                .type_parameters
                .iter()
                .rev()
                .find_map(|scope| scope.get(&parameter.name))
                .map(|(_, declaration)| ("the type parameter", Some(declaration.clone())))
                .or_else(|| {
                    resolve_type_key(
                        &self.module.module_path,
                        std::slice::from_ref(&parameter.name),
                        self.symbols,
                        self.imports,
                        self.package_scope,
                    )
                    .map(|key| {
                        let declaration = self
                            .symbols
                            .get(&(module_id(&key.module), Namespace::Type, key.name.clone()))
                            .and_then(|symbol| symbol.declaration.clone());
                        ("the type", declaration)
                    })
                });
            if let Some((origin, original)) = shadowed {
                let mut diagnostic = Diagnostic::error(
                    "R0010",
                    format!("`{}` shadows {origin} `{}`", parameter.name, parameter.name),
                    range,
                );
                if let Some(original) = original {
                    diagnostic.related.push(RelatedLocation {
                        message: "original declaration is here".to_owned(),
                        range: original,
                    });
                }
                self.diagnostics.push(diagnostic);
                continue;
            }
            if let Some(scope) = self.type_parameters.last_mut() {
                scope.insert(parameter.name.clone(), (parameter.id, range));
            }
            self.type_parameter_info.insert(
                self.module.key(parameter.id),
                TypeParameterInfo {
                    name: parameter.name.clone(),
                    bounds: Vec::new(),
                },
            );
        }
        for parameter in parameters {
            for bound in &parameter.bounds {
                self.bound_parameter(parameter.id, bound);
            }
        }
    }

    /// Adds `bound` to the type parameter declared at `node`. A bound is
    /// the prelude's `Copy`, which the checker knows, a
    /// trait, with its arguments: `From<i32>`,
    /// `Sequence<Item = E>`, or `Fn(A) -> R`. Anything else is R0018.
    fn bound_parameter(&mut self, node: NodeId, bound: &TypeExpression) {
        let Some(trait_bound) = self.resolve_bound(bound) else {
            return;
        };
        if trait_bound {
            self.add_bound(node, &bound.written());
            self.trait_bounds
                .entry(self.module.key(node))
                .or_default()
                .push(bound.clone());
        } else {
            self.add_bound(node, &bound.path[0]);
        }
    }

    /// Resolves the bound `bound`: `Some(true)` for a trait or an `Fn`
    /// bound, `Some(false)` for a compiler-known one (`Copy`), `None` after
    /// R0018 for anything else.
    fn resolve_bound(&mut self, bound: &TypeExpression) -> Option<bool> {
        // `Fn(A) -> R`: its types resolve like a `dyn Fn`'s.
        if bound.callable.is_some() && !bound.dynamic && bound.references.is_empty() {
            self.resolve_type(bound);
            return Some(true);
        }
        for argument in &bound.arguments {
            self.resolve_type(argument);
        }
        for argument in &bound.associated {
            self.resolve_type(&argument.ty);
        }
        let plain = bound.references.is_empty() && bound.callable.is_none();
        if plain
            && bound.arguments.is_empty()
            && bound.associated.is_empty()
            && matches!(bound.path.as_slice(), [name] if BUILTIN_BOUNDS.contains(&name.as_str()))
        {
            return Some(false);
        }
        let key = plain
            .then(|| {
                helpers::resolve_named_key(
                    &self.module.module_path,
                    bound,
                    self.symbols,
                    self.imports,
                    self.package_scope,
                )
            })
            .flatten();
        let Some(key) = key.filter(|key| key.kind == SymbolKind::Trait) else {
            self.error(
                "R0018",
                format!(
                    "`{}` is not a trait; a bound names a trait, or the prelude's `Copy`",
                    bound.written()
                ),
                self.module.source.range(bound.span),
            );
            return None;
        };
        self.references.push(ResolvedReference {
            name: bound.path.join("."),
            range: self.module.source.range(bound.path_span),
            node: self.module.key(bound.id),
            target: ReferenceTarget::Global(key),
        });
        Some(true)
    }

    /// Adds `bound` to the type parameter declared at `node`.
    fn add_bound(&mut self, node: NodeId, bound: &str) {
        if let Some(info) = self.type_parameter_info.get_mut(&self.module.key(node)) {
            if !info.bounds.iter().any(|existing| existing == bound) {
                info.bounds.push(bound.to_owned());
                info.bounds.sort();
            }
        }
    }

    /// `where T: Copy + Ord`: the bounds join the parameter's. A predicate
    /// on another type, `where Pair<T>: Show`,
    /// must mention a type parameter in scope (R0019); its bounds name
    /// traits or `Copy` (R0018), and the checker reads it from
    /// `where_predicates`, keyed by the declaration.
    fn resolve_where_predicate(&mut self, declaration: NodeId, predicate: &WherePredicate) {
        let parameter = match predicate.ty.path.as_slice() {
            [name]
                if predicate.ty.references.is_empty()
                    && predicate.ty.arguments.is_empty()
                    && predicate.ty.callable.is_none() =>
            {
                self.type_parameters
                    .iter()
                    .rev()
                    .find_map(|scope| scope.get(name))
                    .map(|(node, _)| *node)
            }
            _ => None,
        };
        self.resolve_type(&predicate.ty);
        if let Some(parameter) = parameter {
            for bound in &predicate.bounds {
                self.bound_parameter(parameter, bound);
            }
            return;
        }
        if !self.mentions_type_parameter(&predicate.ty) {
            self.error(
                "R0019",
                format!(
                    "a `where` predicate constrains the declaration's type parameters, and `{}` names none of them",
                    predicate.ty.written()
                ),
                self.module.source.range(predicate.ty.span),
            );
            return;
        }
        let mut bounds = Vec::new();
        for bound in &predicate.bounds {
            if bound.callable.is_some() {
                self.error(
                    "R0018",
                    format!(
                        "an `Fn` bound belongs on a type parameter; `{}` is not one",
                        predicate.ty.written()
                    ),
                    self.module.source.range(bound.span),
                );
                continue;
            }
            if self.resolve_bound(bound).is_some() {
                bounds.push(bound.clone());
            }
        }
        self.where_predicates
            .entry(self.module.key(declaration))
            .or_default()
            .push(WherePredicate {
                ty: predicate.ty.clone(),
                bounds,
                span: predicate.span,
            });
    }

    /// Whether `ty` names a type parameter in scope anywhere inside it.
    fn mentions_type_parameter(&self, ty: &TypeExpression) -> bool {
        // `T`, or the projection `T.Item` (01 §05.06).
        let named = matches!(ty.path.as_slice(), [name] | [name, _] if self
            .type_parameters
            .iter()
            .any(|scope| scope.contains_key(name)));
        named
            || ty
                .arguments
                .iter()
                .any(|argument| self.mentions_type_parameter(argument))
            || ty.callable.as_ref().is_some_and(|callable| {
                callable
                    .parameters
                    .iter()
                    .any(|parameter| self.mentions_type_parameter(parameter))
                    || self.mentions_type_parameter(&callable.result)
            })
    }

    pub(super) fn resolve_block(&mut self, block: &Block) {
        self.push_scope();
        for statement in &block.statements {
            match statement {
                Statement::Binding(binding) => {
                    if let Some(annotation) = &binding.annotation {
                        self.resolve_type(annotation);
                    }
                    self.resolve_expression(&binding.value);
                    self.insert_local(
                        binding.name.clone(),
                        LocalKind::Local,
                        self.module.source.range(binding.span),
                        binding.id,
                    );
                }
                Statement::Destructure { pattern, value, .. } => {
                    self.resolve_expression(value);
                    let mut bindings = Vec::new();
                    collect_pattern_bindings(pattern, &mut bindings);
                    for (name, span, node) in bindings {
                        self.insert_local(
                            name,
                            LocalKind::Local,
                            self.module.source.range(span),
                            node,
                        );
                    }
                }
                Statement::Function(function) => {
                    self.resolve_function(function, false, function.recursive);
                    self.insert_local(
                        function.name.clone(),
                        LocalKind::Function,
                        self.module.source.range(function.span),
                        function.id,
                    );
                }
                Statement::Return { value, .. } => {
                    if let Some(value) = value {
                        escaping_lambdas(value, &mut self.escaping);
                        self.resolve_expression(value);
                    }
                }
                Statement::Assignment { target, value, .. } => {
                    self.resolve_expression(target);
                    self.resolve_expression(value);
                }
                Statement::Expression { expression, .. } => {
                    self.resolve_expression(expression);
                }
                Statement::If {
                    condition,
                    then_block,
                    else_block,
                    ..
                } => {
                    self.resolve_expression(condition);
                    self.resolve_then_block(condition, then_block);
                    if let Some(else_block) = else_block {
                        self.resolve_block(else_block);
                    }
                }
                Statement::ForEach {
                    binding_id,
                    binding,
                    binding_span,
                    iterable,
                    body,
                    ..
                } => {
                    self.resolve_expression(iterable);
                    self.push_scope();
                    self.insert_local(
                        binding.clone(),
                        LocalKind::LoopVariable,
                        self.module.source.range(*binding_span),
                        *binding_id,
                    );
                    self.resolve_block(body);
                    self.pop_scope(body.span);
                }
                Statement::ForC(statement) => {
                    if let Some(annotation) = &statement.binding.annotation {
                        self.resolve_type(annotation);
                    }
                    self.resolve_expression(&statement.binding.value);
                    self.push_scope();
                    self.insert_local(
                        statement.binding.name.clone(),
                        LocalKind::LoopVariable,
                        self.module.source.range(statement.binding.span),
                        statement.binding.id,
                    );
                    self.resolve_expression(&statement.condition);
                    self.resolve_expression(&statement.update_target);
                    self.resolve_expression(&statement.update_value);
                    self.resolve_block(&statement.body);
                    self.pop_scope(statement.body.span);
                }
                Statement::While {
                    condition, body, ..
                } => {
                    self.resolve_expression(condition);
                    self.resolve_block(body);
                }
                Statement::Unsafe { block, .. } => {
                    self.resolve_block(block);
                }
                Statement::CompoundAssignment { target, value, .. } => {
                    self.resolve_expression(target);
                    self.resolve_expression(value);
                }
            }
        }
        if let Some(tail) = &block.tail {
            self.resolve_expression(tail);
        }
        self.pop_scope(block.span);
    }

    pub(super) fn resolve_expression(&mut self, expression: &Expression) {
        match &expression.kind {
            ExpressionKind::Literal(_) | ExpressionKind::Placeholder => {}
            ExpressionKind::Name(name) => {
                self.resolve_value_name(name, expression.span, expression.id)
            }
            ExpressionKind::Unary { operand, .. } => self.resolve_expression(operand),
            ExpressionKind::Binary {
                operator: crate::ast::BinaryOperator::Pipeline,
                left,
                right,
            } => {
                self.resolve_expression(left);
                self.resolve_stage(right);
            }
            // What an `is` on the left binds is in scope on the right (01
            // §05.03 "`is` expressions").
            ExpressionKind::Binary {
                operator: crate::ast::BinaryOperator::And,
                left,
                right,
            } => {
                self.resolve_expression(left);
                self.push_scope();
                self.declare_condition_bindings(left);
                self.resolve_expression(right);
                self.pop_scope(right.span);
            }
            ExpressionKind::Is { value, pattern } => {
                self.resolve_expression(value);
                self.resolve_pattern(pattern);
            }
            ExpressionKind::Variant { payload, .. } => match payload {
                crate::ast::VariantArguments::None => {}
                crate::ast::VariantArguments::Positional(arguments) => {
                    for argument in arguments {
                        self.resolve_expression(argument);
                    }
                }
                crate::ast::VariantArguments::Record(fields) => {
                    for field in fields {
                        match field {
                            RecordInitializer::Field { value, .. }
                            | RecordInitializer::Update(value) => self.resolve_expression(value),
                        }
                    }
                }
            },
            ExpressionKind::Tuple(elements) | ExpressionKind::ArrayLiteral(elements) => {
                for element in elements {
                    self.resolve_expression(element);
                }
            }
            ExpressionKind::Binary { left, right, .. }
            | ExpressionKind::Range {
                start: left,
                end: right,
            } => {
                self.resolve_expression(left);
                self.resolve_expression(right);
            }
            ExpressionKind::Call { callee, arguments } => {
                self.resolve_expression(callee);
                for argument in arguments {
                    self.resolve_expression(argument);
                }
            }
            ExpressionKind::Field { value, .. } => self.resolve_field_base(value),
            ExpressionKind::Turbofish { value, arguments } => {
                self.resolve_expression(value);
                for argument in arguments {
                    self.resolve_type(argument);
                }
            }
            ExpressionKind::Index { value, index } => {
                self.resolve_expression(value);
                self.resolve_expression(index);
            }
            ExpressionKind::Record { type_path, fields } => {
                if let Some(path) = type_path {
                    self.resolve_expression_path(path, expression.span, expression.id);
                }
                // A record or variant holds no view (T0024): a lambda in a field leaves.
                for field in fields {
                    if let RecordInitializer::Field { value, .. } = field {
                        escaping_lambdas(value, &mut self.escaping);
                    }
                }
                for field in fields {
                    match field {
                        RecordInitializer::Field { value, .. }
                        | RecordInitializer::Update(value) => self.resolve_expression(value),
                    }
                }
            }
            ExpressionKind::If {
                condition,
                then_block,
                else_block,
            } => {
                self.resolve_expression(condition);
                self.resolve_then_block(condition, then_block);
                self.resolve_block(else_block);
            }
            ExpressionKind::Match { scrutinee, arms } => {
                self.resolve_expression(scrutinee);
                for arm in arms {
                    self.resolve_pattern(&arm.pattern);
                    // Each arm has its own scope. The names its pattern binds
                    // are locals declared at their own nodes.
                    self.push_scope();
                    let mut bindings = Vec::new();
                    collect_pattern_bindings(&arm.pattern, &mut bindings);
                    for (name, span, node) in bindings {
                        self.insert_local(
                            name,
                            LocalKind::MatchBinding,
                            self.module.source.range(span),
                            node,
                        );
                    }
                    if let Some(guard) = &arm.guard {
                        self.resolve_expression(guard);
                    }
                    self.resolve_block(&arm.block);
                    self.pop_scope(arm.block.span);
                }
            }
            ExpressionKind::Lambda {
                is_move,
                parameters,
                body,
                ..
            } => {
                self.lambdas.push(OpenLambda {
                    node: expression.id,
                    depth: self.scopes.len(),
                    is_move: *is_move,
                    escapes: self.escaping.contains(&expression.id),
                });
                self.push_scope();
                for param in parameters {
                    if param.name == "this" {
                        self.misplaced_this(param.span);
                        continue;
                    }
                    if let Some(ty) = &param.ty {
                        self.resolve_type(ty);
                    }
                    self.insert_local(
                        param.name.clone(),
                        parameter_kind(param),
                        self.module.source.range(param.span),
                        param.id,
                    );
                }
                self.resolve_block(body);
                self.lambdas.pop();
                self.pop_scope(body.span);
            }
        }
    }

    pub(super) fn resolve_pattern(&mut self, pattern: &Pattern) {
        match &pattern.kind {
            PatternKind::Variant { path, payload } => {
                // A lone name is one of the scrutinee's variants, which the
                // type checker looks up. A qualified `Shape.Hexagon` names a
                // variant of `Shape`.
                if let [ty, variant] = path.as_slice() {
                    self.references.push(ResolvedReference {
                        name: path.join("."),
                        range: self.module.source.range(pattern.span),
                        node: self.module.key(pattern.id),
                        target: ReferenceTarget::GlobalVariant(ty.clone(), variant.clone()),
                    });
                }
                match payload {
                    VariantPayload::Record(fields) => self.resolve_field_patterns(fields),
                    VariantPayload::Positional(elements) => {
                        for element in elements {
                            self.resolve_pattern(element);
                        }
                    }
                    VariantPayload::None | VariantPayload::Binding(..) => {}
                }
            }
            PatternKind::Or(alternatives) => {
                for alternative in alternatives {
                    self.resolve_pattern(alternative);
                }
            }
            PatternKind::Record(fields) => self.resolve_field_patterns(fields),
            PatternKind::Tuple(elements) => {
                for element in elements {
                    self.resolve_pattern(element);
                }
            }
            PatternKind::Move(inner) | PatternKind::Copy(inner) => self.resolve_pattern(inner),
            PatternKind::Binding { .. }
            | PatternKind::Literal(_)
            | PatternKind::Ignore
            | PatternKind::Reference { .. } => {}
        }
    }

    fn resolve_field_patterns(&mut self, fields: &[FieldPattern]) {
        for field in fields {
            if let Some(pattern) = &field.pattern {
                self.resolve_pattern(pattern);
            }
        }
    }

    pub(super) fn resolve_type(&mut self, ty: &TypeExpression) {
        if let Some(callable) = &ty.callable {
            for parameter in &callable.parameters {
                self.resolve_type(parameter);
            }
            self.resolve_type(&callable.result);
            return;
        }
        // A constant argument names nothing (02 §07.03).
        if ty.constant.is_some() {
            return;
        }
        // A tuple type names only its elements.
        if let (Some(package), [name]) = (&ty.package, ty.path.as_slice()) {
            self.resolve_qualified_type(package, name, ty.path_span, ty.id);
        } else if !ty.tuple {
            self.resolve_type_path(&ty.path, ty.path_span, ty.id);
        }
        for argument in &ty.arguments {
            self.resolve_type(argument);
        }
        for argument in &ty.associated {
            self.resolve_type(&argument.ty);
        }
    }

    /// The type path at the head of an expression: `Self` in an impl is the
    /// impl's type by name, as if the name were written, and `Self.Circle`
    /// its variant (01 §05.04.01). Any other path, and `Self` in a trait or
    /// outside an impl, is a type path.
    fn resolve_expression_path(&mut self, path: &[String], span: Span, node: NodeId) {
        let target = match (path.first(), &self.self_type) {
            (Some(head), Some(target)) if head == "Self" && self.trait_self.is_none() => {
                target.clone()
            }
            _ => return self.resolve_type_path(path, span, node),
        };
        let key = match path {
            [_] => Some(target.clone()),
            [_, name] => self
                .symbols
                .get(&(
                    module_id(&target.module),
                    Namespace::Variant,
                    SymbolKey::member_name(&target.name, name),
                ))
                .map(|symbol| symbol.key.clone()),
            _ => None,
        };
        let range = self.module.source.range(span);
        match key {
            Some(key) => self.references.push(ResolvedReference {
                name: path.join("."),
                range,
                node: self.module.key(node),
                target: ReferenceTarget::Global(key),
            }),
            None => self.error(
                "R0007",
                format!("`{}` is not a variant of `{}`", path.join("."), target.name),
                range,
            ),
        }
    }

    /// `physics2d:Body`: a type of a package the module may name (06
    /// §15.12 "Names from other packages").
    fn resolve_qualified_type(&mut self, package: &str, name: &str, span: Span, node: NodeId) {
        let range = self.module.source.range(span);
        match helpers::qualified_type(
            &self.module.module_path,
            package,
            name,
            self.symbols,
            self.package_scope,
        ) {
            Ok(key) => self.references.push(ResolvedReference {
                name: format!("{package}:{name}"),
                range,
                node: self.module.key(node),
                target: ReferenceTarget::Global(key),
            }),
            Err(message) => self.error("R0007", message, range),
        }
    }

    pub(super) fn resolve_type_path(&mut self, path: &[String], span: Span, node: NodeId) {
        let node = self.module.key(node);
        if let [name] = path {
            let parameter = self
                .type_parameters
                .iter()
                .rev()
                .find_map(|scope| scope.get(name))
                .cloned();
            if let Some((declaration_node, declaration)) = parameter {
                self.references.push(ResolvedReference {
                    name: name.clone(),
                    range: self.module.source.range(span),
                    node,
                    target: ReferenceTarget::Local {
                        name: name.clone(),
                        declaration,
                        node: self.module.key(declaration_node),
                    },
                });
                return;
            }
        }
        // `S.Item`: an associated type of a bound of the type parameter `S`
        // (01 §05.06); the checker finds which bound.
        if let [base, name] = path {
            let parameter = self
                .type_parameters
                .iter()
                .rev()
                .find_map(|scope| scope.get(base))
                .cloned();
            if let Some((declaration_node, declaration)) = parameter {
                let range = self.module.source.range(span);
                let base_range = SourceRange {
                    end_byte: range.start_byte + base.len() as u32,
                    ..range
                };
                self.references.push(ResolvedReference {
                    name: base.clone(),
                    range: base_range,
                    node,
                    target: ReferenceTarget::Local {
                        name: base.clone(),
                        declaration,
                        node: self.module.key(declaration_node),
                    },
                });
                self.projections
                    .insert(node, (self.module.key(declaration_node), name.clone()));
                return;
            }
        }
        if let Some((trait_node, associated)) = &self.trait_self {
            let declaration = match path {
                [name] if name == "Self" => Some(*trait_node),
                [base, name] if base == "Self" => associated.get(name).copied(),
                _ => None,
            };
            if let Some(declaration_node) = declaration {
                self.references.push(ResolvedReference {
                    name: path.join("."),
                    range: self.module.source.range(span),
                    node,
                    target: ReferenceTarget::Local {
                        name: path.join("."),
                        declaration: self.module.source.range(span),
                        node: self.module.key(declaration_node),
                    },
                });
                return;
            }
            if path.first().is_some_and(|base| base == "Self") {
                self.error(
                    "R0007",
                    format!(
                        "type `{}` is not declared; the trait declares no such associated type",
                        path.join(".")
                    ),
                    self.module.source.range(span),
                );
                return;
            }
        }
        if let [base, name] = path {
            if base == "Self" {
                let binding = match (&self.impl_trait, &self.self_type) {
                    (Some((trait_key, written)), Some(target)) => self
                        .bindings
                        .get(&(
                            trait_key.clone(),
                            written.clone(),
                            target.clone(),
                            name.clone(),
                        ))
                        .copied(),
                    _ => None,
                };
                match binding {
                    Some(binding) => {
                        self.associated_types.insert(node, binding);
                        if !self.impl_parameters.is_empty() {
                            let parameters = self
                                .impl_parameters
                                .iter()
                                .map(|parameter| self.module.key(*parameter))
                                .collect();
                            self.associated_type_parameters.insert(node, parameters);
                        }
                    }
                    // In a blanket impl, `Self.Item` is `T.Item` (01 §05.04).
                    None if self.blanket_target.is_some() => {
                        let parameter = self.blanket_target.expect("checked");
                        self.projections
                            .insert(node, (self.module.key(parameter), name.clone()));
                    }
                    None => self.error(
                        "R0007",
                        format!("type `Self.{name}` is not declared"),
                        self.module.source.range(span),
                    ),
                }
                return;
            }
        }
        if path == ["Self"] {
            if let Some(target) = self.generic_target {
                self.self_types.insert(node, self.module.key(target));
                return;
            }
            match &self.self_type {
                Some(target) => self.references.push(ResolvedReference {
                    name: "Self".to_owned(),
                    range: self.module.source.range(span),
                    node,
                    target: ReferenceTarget::Global(target.clone()),
                }),
                None => self.error(
                    "R0007",
                    "type `Self` is not declared",
                    self.module.source.range(span),
                ),
            }
            return;
        }
        if let Some(symbol) = resolve_type_key(
            &self.module.module_path,
            path,
            self.symbols,
            self.imports,
            self.package_scope,
        ) {
            self.references.push(ResolvedReference {
                name: path.join("."),
                range: self.module.source.range(span),
                node,
                target: ReferenceTarget::Global(symbol),
            });
        } else {
            let mut message = format!("type `{}` is not declared", path.join("."));
            // A dependency's type is written qualified (06 §15.12).
            if let [name] = path {
                let owner = self
                    .package_scope
                    .visible(&self.module.module_path)
                    .into_iter()
                    .find(|package| {
                        helpers::qualified_type(
                            &self.module.module_path,
                            package,
                            name,
                            self.symbols,
                            self.package_scope,
                        )
                        .is_ok()
                    });
                if let Some(package) = owner {
                    message = format!(
                        "{message}; the dependency `{package}` has one: write `{package}:{name}`, or import it with `import {package}({name});`"
                    );
                }
            }
            self.error("R0007", message, self.module.source.range(span));
        }
    }

    pub(super) fn resolve_field_base(&mut self, value: &Expression) {
        let ExpressionKind::Name(name) = &value.kind else {
            self.resolve_expression(value);
            return;
        };
        // `Self.from(x)`: the impl's type, or the trait's `Self` in a
        // default body (01 §05.04.01).
        if name == "Self" {
            self.resolve_expression_path(std::slice::from_ref(name), value.span, value.id);
            return;
        }
        let has_local = self
            .scopes
            .iter()
            .rev()
            .any(|scope| scope.contains_key(name));
        if has_local {
            self.resolve_value_name(name, value.span, value.id);
            return;
        }
        // `T.make(x)`: a static call through `T`'s bounds.
        if self
            .type_parameters
            .iter()
            .rev()
            .any(|scope| scope.contains_key(name))
        {
            self.resolve_type_path(std::slice::from_ref(name), value.span, value.id);
            return;
        }
        let has_value = self.symbols.contains_key(&(
            module_id(&self.module.module_path),
            Namespace::Value,
            name.clone(),
        )) || self.imports.contains_key(&(Namespace::Value, name.clone()));
        let type_key = resolve_type_key(
            &self.module.module_path,
            std::slice::from_ref(name),
            self.symbols,
            self.imports,
            self.package_scope,
        );
        if has_value && type_key.is_some() {
            self.error(
                "R0008",
                format!("qualified name `{name}` is ambiguous between type and value namespaces"),
                self.module.source.range(value.span),
            );
            return;
        }
        if has_value {
            self.resolve_value_name(name, value.span, value.id);
            return;
        }
        if let Some(key) = type_key {
            self.references.push(ResolvedReference {
                name: name.clone(),
                range: self.module.source.range(value.span),
                node: self.module.key(value.id),
                target: ReferenceTarget::Global(key),
            });
        } else {
            self.resolve_value_name(name, value.span, value.id);
        }
    }

    pub(super) fn resolve_value_name(&mut self, name: &str, span: Span, node: NodeId) {
        if name == "Self" {
            self.error(
                "R0005",
                "`Self` names a type, not a value: call one of its functions, as in `Self.from(x)`",
                self.module.source.range(span),
            );
            return;
        }
        if !self.find_value_name(name, span, node) {
            let range = self.module.source.range(span);
            self.error("R0005", format!("name `{name}` is not declared"), range);
        }
    }

    /// A pipeline stage: a callee that is an unqualified name found nowhere
    /// in scope is left open for the type checker (06 §15.08
    /// "Pipeline-directed names").
    fn resolve_stage(&mut self, stage: &Expression) {
        let (callee, arguments) = match &stage.kind {
            ExpressionKind::Call { callee, arguments } => (callee.as_ref(), arguments.as_slice()),
            _ => (stage, &[][..]),
        };
        let ExpressionKind::Name(name) = &callee.kind else {
            self.resolve_expression(stage);
            return;
        };
        if !self.find_value_name(name, callee.span, callee.id) {
            self.open_stages.insert(self.module.key(callee.id));
        }
        for argument in arguments {
            self.resolve_expression(argument);
        }
    }

    /// Records the reference `name` makes when it is in scope; `false`
    /// when it is found nowhere.
    fn find_value_name(&mut self, name: &str, span: Span, node: NodeId) -> bool {
        let range = self.module.source.range(span);
        let reference = self.module.key(node);
        if let Some((depth, local)) = self
            .scopes
            .iter()
            .enumerate()
            .rev()
            .find_map(|(depth, scope)| scope.get(name).map(|local| (depth, local)))
        {
            let declaration = self.module.key(local.node);
            self.references.push(ResolvedReference {
                name: name.to_owned(),
                range: range.clone(),
                node: reference,
                target: ReferenceTarget::Local {
                    name: local.name.clone(),
                    declaration: local.declaration.clone(),
                    node: declaration,
                },
            });
            // Every open lambda whose scopes start above the local's captures it.
            for lambda in &self.lambdas {
                if lambda.depth <= depth {
                    continue;
                }
                let captures = self
                    .captures
                    .entry(self.module.key(lambda.node))
                    .or_default();
                if captures
                    .iter()
                    .any(|capture| capture.declaration == declaration)
                {
                    continue;
                }
                let owned = matches!(
                    local.kind,
                    LocalKind::Local
                        | LocalKind::MoveParameter
                        | LocalKind::LoopVariable
                        | LocalKind::MatchBinding
                );
                captures.push(Capture {
                    name: name.to_owned(),
                    kind: capture_kind(lambda.is_move || (lambda.escapes && owned)),
                    range: range.clone(),
                    reference,
                    declaration,
                    owned,
                });
            }
            return true;
        }

        let current_module = module_id(&self.module.module_path);
        let symbol = self
            .symbols
            .get(&(current_module.clone(), Namespace::Value, name.to_owned()))
            .or_else(|| {
                self.imports
                    .get(&(Namespace::Value, name.to_owned()))
                    .and_then(|key| {
                        self.symbols.get(&(
                            module_id(&key.module),
                            Namespace::Value,
                            key.name.clone(),
                        ))
                    })
            })
            // The prelude's exported functions (`panic`), after the
            // module's own names and its imports.
            .or_else(|| {
                self.symbols
                    .get(&(
                        crate::project::PRELUDE_MODULE.to_owned(),
                        Namespace::Value,
                        name.to_owned(),
                    ))
                    .filter(|symbol| symbol.exported)
                    .filter(|symbol| {
                        !crate::project::known::test_only(&symbol.key.name)
                            || self.module.module_path.first().map(String::as_str)
                                == Some(crate::project::TEST_MODULE)
                    })
            });

        if let Some(symbol) = symbol {
            self.references.push(ResolvedReference {
                name: name.to_owned(),
                range,
                node: reference,
                target: ReferenceTarget::Global(symbol.key.clone()),
            });
            return true;
        }

        // For unqualified names, also check variants — a bare variant name like
        // `Circle` can be used to construct a variant (e.g. Shape.Circle).
        if let Some(symbol) = self.symbols.iter().find(|((mod_id, ns, var_name), _)| {
            *ns == Namespace::Variant
                && *mod_id == current_module
                && var_name.ends_with(&format!(".{}", name))
        }) {
            let (_key, sym) = symbol;
            // Symbol key name is "Type.Variant" — extract both parts for
            // the GlobalVariant target.
            let type_name_and_variant = &sym.key.name;
            if let Some(dot_pos) = type_name_and_variant.rfind('.') {
                let module_path: Vec<&str> = type_name_and_variant[..dot_pos].split('.').collect();
                let variant_name = &type_name_and_variant[dot_pos + 1..];
                let module_part = module_path.join(".");
                self.references.push(ResolvedReference {
                    name: name.to_owned(),
                    range,
                    node: reference,
                    target: ReferenceTarget::GlobalVariant(module_part, variant_name.to_owned()),
                });
            }
            return true;
        }
        false
    }

    /// A then-block, with the names the condition's `is` tests bind when
    /// it holds (01 §05.03 "`is` expressions").
    fn resolve_then_block(&mut self, condition: &Expression, then_block: &crate::ast::Block) {
        self.push_scope();
        self.declare_condition_bindings(condition);
        self.resolve_block(then_block);
        self.pop_scope(then_block.span);
    }

    /// Declares what `condition` binds when it holds: an `is` test's names,
    /// through `&&`, and never under `!` or `||`.
    fn declare_condition_bindings(&mut self, condition: &Expression) {
        let mut bindings = Vec::new();
        condition_bindings(condition, &mut bindings);
        for (name, span, node) in bindings {
            self.insert_local(
                name,
                LocalKind::MatchBinding,
                self.module.source.range(span),
                node,
            );
        }
    }

    /// R0011: `this` is valid only as a method's first parameter (06 §15.06).
    fn misplaced_this(&mut self, span: Span) {
        self.error(
            "R0011",
            "`this` is valid only as the first parameter of a method in an `impl` or `trait` block",
            self.module.source.range(span),
        );
    }

    pub(super) fn insert_local(
        &mut self,
        name: String,
        kind: LocalKind,
        declaration: SourceRange,
        node: NodeId,
    ) {
        // Forbid shadowing across all enclosing scopes, imports, and module-level names
        // Check all scopes (innermost first) for duplicates within lexical scope
        let mut shadowed_by: Option<(String, SourceRange)> = None;

        for scope in self.scopes.iter().rev() {
            if let Some(existing) = scope.get(&name) {
                shadowed_by = Some((
                    format!("the {} `{name}`", existing.kind.describe()),
                    existing.declaration.clone(),
                ));
                break;
            }
        }

        // Check imported names
        if shadowed_by.is_none() {
            for import in self.imports.iter() {
                if import.0 .1 == name {
                    let imported_sym = import.1.module.as_slice();
                    let imported_ns = import.0 .0;
                    let imported_name = import.1.name.clone();
                    let sym =
                        self.symbols
                            .get(&(module_id(imported_sym), imported_ns, imported_name));
                    shadowed_by = Some((
                        format!("import from module `{}`", imported_sym.join(":")),
                        sym.and_then(|s| s.declaration.clone())
                            .map_or_else(|| declaration.clone(), |d| d.clone()),
                    ));
                    break;
                }
            }
        }

        // Check module-level declarations (type, value functions, value bindings)
        if shadowed_by.is_none() {
            let module = module_id(&self.module.module_path);
            for (namespace, origin) in [
                (Namespace::Type, "module-level type declaration"),
                (Namespace::Value, "module-level declaration"),
            ] {
                if let Some(symbol) = self.symbols.get(&(module.clone(), namespace, name.clone())) {
                    let original = symbol.declaration.clone();
                    shadowed_by = Some((
                        origin.to_owned(),
                        original.unwrap_or_else(|| declaration.clone()),
                    ));
                    break;
                }
            }
        }

        if let Some((origin, original_decl)) = shadowed_by {
            let mut diagnostic = Diagnostic::error(
                "R0010",
                format!("`{name}` shadows {origin}"),
                declaration.clone(),
            );
            diagnostic.related.push(RelatedLocation {
                message: "original declaration is here".to_owned(),
                range: original_decl,
            });
            self.diagnostics.push(diagnostic);
            return;
        }

        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(
                name.clone(),
                LocalSymbol {
                    name,
                    kind,
                    declaration,
                    node,
                },
            );
        }
    }

    pub(super) fn push_scope(&mut self) {
        self.scopes.push(BTreeMap::new());
    }

    /// Closes the innermost scope, which ends at `end`.
    pub(super) fn pop_scope(&mut self, end: Span) {
        let Some(scope) = self.scopes.pop() else {
            return;
        };
        for local in scope.into_values() {
            self.locals.push(super::LocalBinding {
                name: local.name,
                declaration: local.declaration,
                node: self.module.key(local.node),
                scope_end: end.end,
            });
        }
    }
}

/// The names a pattern binds, each with its span and declaring node.
fn collect_pattern_bindings(pattern: &Pattern, bindings: &mut Vec<(String, Span, NodeId)>) {
    match &pattern.kind {
        PatternKind::Variant { payload, .. } => match payload {
            VariantPayload::None => {}
            VariantPayload::Binding(name, node, span) => {
                bindings.push((name.clone(), *span, *node))
            }
            VariantPayload::Record(fields) => collect_field_bindings(fields, bindings),
            VariantPayload::Positional(elements) => {
                for element in elements {
                    collect_pattern_bindings(element, bindings);
                }
            }
        },
        // The alternatives bind the same names on the same nodes; the type
        // checker reports one that differs.
        PatternKind::Or(alternatives) => {
            let mut seen = std::collections::HashSet::new();
            for alternative in alternatives {
                let mut each = Vec::new();
                collect_pattern_bindings(alternative, &mut each);
                for binding in each {
                    if seen.insert(binding.2) {
                        bindings.push(binding);
                    }
                }
            }
        }
        PatternKind::Record(fields) => collect_field_bindings(fields, bindings),
        PatternKind::Binding { name } | PatternKind::Reference { name, .. } => {
            bindings.push((name.clone(), pattern.span, pattern.id))
        }
        PatternKind::Tuple(elements) => {
            for element in elements {
                collect_pattern_bindings(element, bindings);
            }
        }
        PatternKind::Move(inner) | PatternKind::Copy(inner) => {
            collect_pattern_bindings(inner, bindings)
        }
        PatternKind::Literal(_) | PatternKind::Ignore => {}
    }
}

fn collect_field_bindings(fields: &[FieldPattern], bindings: &mut Vec<(String, Span, NodeId)>) {
    for field in fields {
        match &field.pattern {
            // `{ radius }` binds `radius`.
            None => bindings.push((field.name.clone(), field.span, field.id)),
            Some(pattern) => collect_pattern_bindings(pattern, bindings),
        }
    }
}

/// How a lambda captures a variable, as far as the resolver can tell: a
/// `move` lambda moves every capture; otherwise it borrows. The type
/// checker refines a borrow to a copy or a mutable borrow from the
/// captured type and its uses (`TypeCheckOutput::captures`).
fn capture_kind(is_move: bool) -> CaptureKind {
    if is_move {
        CaptureKind::Move
    } else {
        CaptureKind::Borrow
    }
}

/// How a parameter's local captures: a `move` parameter is owned.
fn parameter_kind(parameter: &crate::ast::Parameter) -> LocalKind {
    if parameter.mode == crate::ast::ParameterMode::Move {
        LocalKind::MoveParameter
    } else {
        LocalKind::Parameter
    }
}

/// Collects the lambdas that leave their function through `value` (03
/// §09.02 "How a closure captures"): itself, or one inside the box, record,
/// variant or tuple it builds. The type checker adds those given to a
/// returned call whose result can hold them.
fn escaping_lambdas(value: &Expression, escaping: &mut BTreeSet<NodeId>) {
    match &value.kind {
        ExpressionKind::Lambda { .. } => {
            escaping.insert(value.id);
        }
        ExpressionKind::Tuple(elements) | ExpressionKind::ArrayLiteral(elements) => {
            for element in elements {
                escaping_lambdas(element, escaping);
            }
        }
        ExpressionKind::Record { fields, .. } => {
            for field in fields {
                if let RecordInitializer::Field { value, .. } = field {
                    escaping_lambdas(value, escaping);
                }
            }
        }
        ExpressionKind::Call { callee, arguments } => {
            let boxed = matches!(
                &callee.kind,
                ExpressionKind::Field { value, name }
                    if name == "new" && matches!(&value.kind, ExpressionKind::Name(owner) if owner == "Box")
            );
            if boxed {
                for argument in arguments {
                    escaping_lambdas(argument, escaping);
                }
            }
        }
        _ => {}
    }
}

/// The names `condition` binds when it holds (01 §05.03 "`is`
/// expressions"): an `is` test's, and those of both sides of `&&`.
pub(crate) fn condition_bindings(
    condition: &Expression,
    bindings: &mut Vec<(String, Span, NodeId)>,
) {
    match &condition.kind {
        ExpressionKind::Is { pattern, .. } => collect_pattern_bindings(pattern, bindings),
        ExpressionKind::Binary {
            operator: crate::ast::BinaryOperator::And,
            left,
            right,
        } => {
            condition_bindings(left, bindings);
            condition_bindings(right, bindings);
        }
        _ => {}
    }
}
