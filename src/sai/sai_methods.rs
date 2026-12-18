use super::*;
use crate::sai::handlers::{
    code_check, code_explain, code_fix, decode_params, initialize, layout_inspect, symbol_inspect,
    symbol_resolve, type_inspect,
};
use crate::sai::helpers::{internal_error, session_root};

impl Sai {
    pub fn new(project_root: impl Into<PathBuf>) -> Self {
        Self {
            project_root: std::sync::RwLock::new(project_root.into()),
            schema_version: std::sync::RwLock::new(crate::semantic::SCHEMA_VERSION),
            cache: CheckCache::default(),
            history: History::default(),
            pages: Pages::default(),
        }
    }

    /// A session at the newest schema, for a client in this process (the
    /// language server).
    pub fn newest(project_root: impl Into<PathBuf>) -> Self {
        let sai = Self::new(project_root);
        *sai.schema_version
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
            crate::semantic::SUPPORTED_SCHEMA_VERSIONS[0];
        sai
    }

    fn project_root(&self) -> PathBuf {
        self.project_root
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// The JSON adapter over [`Sai::call`]: decodes the parameters, calls the
    /// typed handler and encodes its result.
    pub fn dispatch(&self, method: &str, params: Value) -> Result<Value, SaiCallError> {
        #[cfg(test)]
        super::transcript::record(&self.project_root(), method, &params);
        let request = match method {
            "sai.initialize" => SaiRequest::Initialize(decode_params(params)?),
            "symbol.resolve" => SaiRequest::SymbolResolve(decode_params(params)?),
            "symbol.inspect" => SaiRequest::SymbolInspect(decode_params(params)?),
            "type.inspect" => SaiRequest::TypeInspect(decode_params(params)?),
            "layout.inspect" => SaiRequest::LayoutInspect(decode_params(params)?),
            "code.check" => SaiRequest::CodeCheck(decode_params(params)?),
            "code.explain" => SaiRequest::CodeExplain(decode_params(params)?),
            "code.fix" => SaiRequest::CodeFix(decode_params(params)?),
            "code.format" => SaiRequest::CodeFormat(decode_params(params)?),
            "refactor.rename" => SaiRequest::Rename(decode_params(params)?),
            "symbol.at" => SaiRequest::SymbolAt(decode_params(params)?),
            "symbol.references" => SaiRequest::SymbolReferences(decode_params(params)?),
            "scope.names" => SaiRequest::ScopeNames(decode_params(params)?),
            "symbol.outline" => SaiRequest::SymbolOutline(decode_params(params)?),
            "signature.help" => SaiRequest::SignatureHelp(decode_params(params)?),
            "symbol.search" => SaiRequest::SymbolSearch(decode_params(params)?),
            "symbol.implementations" => SaiRequest::SymbolImplementations(decode_params(params)?),
            "tokens.classify" => SaiRequest::TokensClassify(decode_params(params)?),
            "hints.list" => SaiRequest::HintsList(decode_params(params)?),
            "module.imports" => SaiRequest::ModuleImports(decode_params(params)?),
            "symbol.graph" => SaiRequest::SymbolGraph(decode_params(params)?),
            "performance.inspect" => SaiRequest::PerformanceInspect(decode_params(params)?),
            "change.analyze" => SaiRequest::ChangeAnalyze(decode_params(params)?),
            "test.run" => SaiRequest::TestRun(decode_params(params)?),
            "test.list" => SaiRequest::TestList(decode_params(params)?),
            "project.describe" => SaiRequest::ProjectDescribe(decode_params(params)?),
            "context.render" => SaiRequest::ContextRender(decode_params(params)?),
            "signature.change" => SaiRequest::SignatureChange(decode_params(params)?),
            _ => return Err(SaiCallError::MethodNotFound),
        };
        let result = match self.call(request)? {
            SaiResponse::Initialize(result) => serde_json::to_value(result),
            SaiResponse::SymbolResolve(result) => serde_json::to_value(result),
            SaiResponse::SymbolInspect(result) => serde_json::to_value(result),
            SaiResponse::TypeInspect(result) => serde_json::to_value(result),
            SaiResponse::LayoutInspect(result) => serde_json::to_value(result),
            SaiResponse::CodeCheck(result) => serde_json::to_value(result),
            SaiResponse::CodeExplain(result) => serde_json::to_value(result),
            SaiResponse::CodeFix(result) => serde_json::to_value(result),
            SaiResponse::CodeFormat(result) => serde_json::to_value(result),
            SaiResponse::Rename(result) => serde_json::to_value(result),
            SaiResponse::SymbolAt(result) => serde_json::to_value(result),
            SaiResponse::SymbolReferences(result) => serde_json::to_value(result),
            SaiResponse::ScopeNames(result) => serde_json::to_value(result),
            SaiResponse::SymbolOutline(result) => serde_json::to_value(result),
            SaiResponse::SignatureHelp(result) => serde_json::to_value(result),
            SaiResponse::SymbolSearch(result) => serde_json::to_value(result),
            SaiResponse::SymbolImplementations(result) => serde_json::to_value(result),
            SaiResponse::TokensClassify(result) => serde_json::to_value(result),
            SaiResponse::HintsList(result) => serde_json::to_value(result),
            SaiResponse::ModuleImports(result) => serde_json::to_value(result),
            SaiResponse::SymbolGraph(result) => serde_json::to_value(result),
            SaiResponse::PerformanceInspect(result) => serde_json::to_value(result),
            SaiResponse::ChangeAnalyze(result) => serde_json::to_value(result),
            SaiResponse::TestRun(result) => serde_json::to_value(result),
            SaiResponse::TestList(result) => serde_json::to_value(result),
            SaiResponse::ProjectDescribe(result) => serde_json::to_value(result),
            SaiResponse::ContextRender(result) => serde_json::to_value(result),
            SaiResponse::SignatureChange(result) => serde_json::to_value(result),
        };
        result.map_err(internal_error)
    }

    /// The SAI API: runs one typed request, on a large stack (see
    /// [`crate::driver::on_large_stack`]).
    pub fn call(&self, request: SaiRequest) -> Result<SaiResponse, SaiCallError> {
        crate::driver::on_large_stack(|| self.call_here(request))
    }

    fn session(&self) -> Session<'_> {
        let version = *self
            .schema_version
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Session::new(
            self.project_root(),
            version,
            &self.cache,
            &self.history,
            &self.pages,
        )
    }

    fn call_here(&self, request: SaiRequest) -> Result<SaiResponse, SaiCallError> {
        let session = self.session();
        let session = &session;
        Ok(match request {
            SaiRequest::Initialize(params) => {
                let root = params
                    .project_root
                    .as_deref()
                    .map(session_root)
                    .transpose()?;
                let expected = params.expected_snapshot.clone();
                let mut result = initialize(params)?;
                let version = SUPPORTED_SCHEMA_VERSIONS
                    .iter()
                    .find(|version| **version == result.schema_version)
                    .copied()
                    .unwrap_or(session.version);
                let root = root.unwrap_or_else(|| session.root().to_path_buf());
                // The session changes only once the request has succeeded.
                let next = Session::new(
                    root.clone(),
                    version,
                    &self.cache,
                    &self.history,
                    &self.pages,
                );
                result.meta.snapshot = next.current(expected.as_deref())?;
                *self
                    .project_root
                    .write()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()) = root;
                *self
                    .schema_version
                    .write()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()) = version;
                SaiResponse::Initialize(result)
            }
            SaiRequest::SymbolResolve(params) => {
                SaiResponse::SymbolResolve(symbol_resolve(session, params)?)
            }
            SaiRequest::SymbolInspect(params) => {
                SaiResponse::SymbolInspect(Box::new(symbol_inspect(session, params)?))
            }
            SaiRequest::TypeInspect(params) => {
                SaiResponse::TypeInspect(type_inspect(session, params)?)
            }
            SaiRequest::LayoutInspect(params) => {
                SaiResponse::LayoutInspect(layout_inspect(session, params)?)
            }
            SaiRequest::CodeCheck(params) => SaiResponse::CodeCheck(code_check(session, params)?),
            SaiRequest::CodeExplain(params) => {
                SaiResponse::CodeExplain(code_explain(session, params)?)
            }
            SaiRequest::CodeFix(params) => SaiResponse::CodeFix(code_fix(session, params)?),
            SaiRequest::CodeFormat(params) => {
                SaiResponse::CodeFormat(crate::sai::format::code_format(session, params)?)
            }
            SaiRequest::Rename(params) => {
                SaiResponse::Rename(crate::sai::rename::refactor_rename(session, params)?)
            }
            SaiRequest::SymbolAt(params) => {
                SaiResponse::SymbolAt(crate::sai::at::symbol_at(session, params)?)
            }
            SaiRequest::SymbolReferences(params) => SaiResponse::SymbolReferences(
                crate::sai::references::symbol_references(session, params)?,
            ),
            SaiRequest::ScopeNames(params) => {
                SaiResponse::ScopeNames(crate::sai::scope::scope_names(session, params)?)
            }
            SaiRequest::SymbolOutline(params) => {
                SaiResponse::SymbolOutline(crate::sai::outline::symbol_outline(session, params)?)
            }
            SaiRequest::SignatureHelp(params) => {
                SaiResponse::SignatureHelp(crate::sai::signature::signature_help(session, params)?)
            }
            SaiRequest::SymbolSearch(params) => {
                SaiResponse::SymbolSearch(crate::sai::search::symbol_search(session, params)?)
            }
            SaiRequest::SymbolImplementations(params) => SaiResponse::SymbolImplementations(
                crate::sai::implementations::symbol_implementations(session, params)?,
            ),
            SaiRequest::TokensClassify(params) => {
                SaiResponse::TokensClassify(crate::sai::tokens::tokens_classify(session, params)?)
            }
            SaiRequest::HintsList(params) => {
                SaiResponse::HintsList(crate::sai::hints::hints_list(session, params)?)
            }
            SaiRequest::ModuleImports(params) => {
                SaiResponse::ModuleImports(crate::sai::imports::module_imports(session, params)?)
            }
            SaiRequest::SymbolGraph(params) => {
                SaiResponse::SymbolGraph(crate::sai::graph::symbol_graph(session, params)?)
            }
            SaiRequest::PerformanceInspect(params) => SaiResponse::PerformanceInspect(
                crate::sai::performance::performance_inspect(session, params)?,
            ),
            SaiRequest::ChangeAnalyze(params) => {
                SaiResponse::ChangeAnalyze(crate::sai::changes::change_analyze(session, params)?)
            }
            SaiRequest::TestRun(params) => {
                SaiResponse::TestRun(crate::sai::test_run::test_run(session, params)?)
            }
            SaiRequest::TestList(params) => {
                SaiResponse::TestList(crate::sai::test_run::test_list(session, params)?)
            }
            SaiRequest::ProjectDescribe(params) => SaiResponse::ProjectDescribe(
                crate::sai::describe::project_describe(session, params)?,
            ),
            SaiRequest::ContextRender(params) => {
                SaiResponse::ContextRender(crate::sai::context::context_render(session, params)?)
            }
            SaiRequest::SignatureChange(params) => SaiResponse::SignatureChange(
                crate::sai::signature_change::signature_change(session, params)?,
            ),
        })
    }
}
