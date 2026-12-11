//! The language server: an LSP adapter over SAI, started by `struck
//! --lsp`. It translates LSP messages into SAI calls and SAI results
//! into LSP messages; it holds no model of its own. Anything an editor
//! shows that SAI can't answer is added to SAI first.

pub mod diagnostics;
mod inlay_hints;
mod navigate;
pub mod position;
mod semantic_tokens;
pub mod uri;

use crate::diagnostic::RepairCertainty;
use crate::sai::{
    CodeCheckParams, CodeCheckResult, OutputBudgetRequest, Sai, SaiRequest, SaiResponse,
    SourceOverlay, SymbolAt, SymbolAtKind, SymbolAtParams,
};
use lsp_server::{Connection, ErrorCode, Message, Notification, Request, Response};
use lsp_types::{
    CodeAction, CodeActionKind, CodeActionOptions, CodeActionProviderCapability, CompletionItem,
    CompletionItemKind, CompletionOptions, CompletionParams, CompletionResponse,
    DidChangeTextDocumentParams, DidCloseTextDocumentParams, DidOpenTextDocumentParams,
    DidSaveTextDocumentParams, HoverProviderCapability, InitializeParams, InitializeResult,
    Location, LogMessageParams, MessageType, OneOf, ParameterInformation, ParameterLabel,
    PositionEncodingKind, ReferenceParams, RenameParams, ServerCapabilities, ServerInfo,
    SignatureHelp, SignatureHelpOptions, SignatureHelpParams, SignatureInformation,
    TextDocumentPositionParams, TextDocumentSyncCapability, TextDocumentSyncKind, WorkspaceEdit,
};
use position::Encoding;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Serves LSP on stdin and stdout until the client sends `exit`.
pub fn run_stdio() -> ExitCode {
    let (connection, io_threads) = Connection::stdio();
    let served = serve(&connection);
    drop(connection);
    let joined = io_threads.join();
    match (served, joined) {
        (Ok(()), Ok(())) => ExitCode::SUCCESS,
        (Err(error), _) => {
            eprintln!("struck --lsp: {error}");
            ExitCode::FAILURE
        }
        (_, Err(error)) => {
            eprintln!("struck --lsp: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Runs the server on `connection`: the `initialize` handshake, then every
/// message until `shutdown` and `exit`.
pub fn serve(connection: &Connection) -> Result<(), String> {
    let (id, params) = connection
        .initialize_start()
        .map_err(|error| error.to_string())?;
    let params: InitializeParams =
        serde_json::from_value(params).map_err(|error| format!("bad initialize: {error}"))?;
    let encoding = negotiate_encoding(&params);
    // A client that can't be asked to fetch hints again sees new settings
    // at its next request.
    let refreshes = params
        .capabilities
        .workspace
        .as_ref()
        .and_then(|workspace| workspace.inlay_hint.as_ref())
        .and_then(|hints| hints.refresh_support)
        .unwrap_or(false);
    let options = params.initialization_options.clone().unwrap_or_default();
    let result = InitializeResult {
        capabilities: capabilities(encoding),
        server_info: Some(ServerInfo {
            name: "struck".to_owned(),
            version: Some(crate::VERSION.to_owned()),
        }),
    };
    let result = serde_json::to_value(result).map_err(|error| error.to_string())?;
    connection
        .initialize_finish(id, result)
        .map_err(|error| error.to_string())?;
    // One line in the editor's log, so a working server is visible.
    let started = LogMessageParams {
        typ: MessageType::INFO,
        message: format!(
            "struck {} language server started ({} positions)",
            crate::VERSION,
            match encoding {
                Encoding::Utf8 => "UTF-8",
                Encoding::Utf16 => "UTF-16",
            }
        ),
    };
    connection
        .sender
        .send(Message::Notification(Notification::new(
            "window/logMessage".to_owned(),
            started,
        )))
        .map_err(|error| error.to_string())?;

    let mut server = Server::new(encoding);
    server.hint_settings.update(&options);
    let mut refreshes_sent = 0;
    let send = |message: Message| {
        connection
            .sender
            .send(message)
            .map_err(|error| error.to_string())
    };
    // A request found while taking queued notifications, answered next.
    let mut pending = None;
    loop {
        let message = match pending.take() {
            Some(message) => message,
            None => match connection.receiver.recv() {
                Ok(message) => message,
                Err(_) => return Ok(()),
            },
        };
        match message {
            Message::Request(request) => {
                if connection
                    .handle_shutdown(&request)
                    .map_err(|error| error.to_string())?
                {
                    return Ok(());
                }
                send(Message::Response(server.request(request)))?;
            }
            Message::Response(_) => {}
            Message::Notification(notification) => {
                if notification.method == "exit" {
                    return Ok(());
                }
                server.notification(&notification);
                // Take every notification already queued, so a burst of
                // keystrokes is checked once.
                while let Ok(next) = connection.receiver.try_recv() {
                    match next {
                        Message::Notification(notification) if notification.method != "exit" => {
                            server.notification(&notification)
                        }
                        other => {
                            pending = Some(other);
                            break;
                        }
                    }
                }
                for notification in server.flush() {
                    send(Message::Notification(notification))?;
                }
                if std::mem::take(&mut server.hints_changed) && refreshes {
                    refreshes_sent += 1;
                    send(Message::Request(Request::new(
                        format!("struck-inlay-hint-refresh-{refreshes_sent}").into(),
                        "workspace/inlayHint/refresh".to_owned(),
                        serde_json::Value::Null,
                    )))?;
                }
            }
        }
    }
}

/// UTF-8 when the client offers it, since SAI counts bytes; UTF-16, the
/// protocol's default, otherwise.
fn negotiate_encoding(params: &InitializeParams) -> Encoding {
    let offered = params
        .capabilities
        .general
        .as_ref()
        .and_then(|general| general.position_encodings.as_ref());
    match offered {
        Some(kinds) if kinds.contains(&PositionEncodingKind::UTF8) => Encoding::Utf8,
        _ => Encoding::Utf16,
    }
}

fn capabilities(encoding: Encoding) -> ServerCapabilities {
    ServerCapabilities {
        position_encoding: Some(match encoding {
            Encoding::Utf8 => PositionEncodingKind::UTF8,
            Encoding::Utf16 => PositionEncodingKind::UTF16,
        }),
        text_document_sync: Some(TextDocumentSyncCapability::Kind(TextDocumentSyncKind::FULL)),
        hover_provider: Some(HoverProviderCapability::Simple(true)),
        definition_provider: Some(OneOf::Left(true)),
        implementation_provider: Some(lsp_types::ImplementationProviderCapability::Simple(true)),
        references_provider: Some(OneOf::Left(true)),
        rename_provider: Some(OneOf::Left(true)),
        document_formatting_provider: Some(OneOf::Left(true)),
        document_symbol_provider: Some(OneOf::Left(true)),
        workspace_symbol_provider: Some(OneOf::Left(true)),
        inlay_hint_provider: Some(OneOf::Left(true)),
        semantic_tokens_provider: Some(
            lsp_types::SemanticTokensServerCapabilities::SemanticTokensOptions(
                lsp_types::SemanticTokensOptions {
                    legend: semantic_tokens::legend(),
                    full: Some(lsp_types::SemanticTokensFullOptions::Bool(true)),
                    range: None,
                    ..lsp_types::SemanticTokensOptions::default()
                },
            ),
        ),
        code_action_provider: Some(CodeActionProviderCapability::Options(CodeActionOptions {
            code_action_kinds: Some(vec![CodeActionKind::QUICKFIX]),
            ..CodeActionOptions::default()
        })),
        completion_provider: Some(CompletionOptions {
            trigger_characters: Some(vec![".".to_owned()]),
            ..CompletionOptions::default()
        }),
        signature_help_provider: Some(SignatureHelpOptions {
            trigger_characters: Some(vec!["(".to_owned(), ",".to_owned()]),
            ..SignatureHelpOptions::default()
        }),
        ..ServerCapabilities::default()
    }
}

/// An open document: the editor's text, which may differ from the file,
/// and the project it belongs to.
struct Document {
    text: String,
    /// The project root and the path under it, for a file in a project.
    place: Option<(PathBuf, String)>,
}

/// The server's state between messages.
pub(crate) struct Server {
    encoding: Encoding,
    /// Open documents by URI, as the client wrote it.
    documents: BTreeMap<String, Document>,
    /// One SAI session per project root, made on first use.
    sessions: BTreeMap<PathBuf, Sai>,
    /// Projects whose text changed since their last check.
    dirty: BTreeSet<PathBuf>,
    /// The URIs each project's last check published, so a file that
    /// leaves the check gets its diagnostics cleared.
    published: BTreeMap<PathBuf, BTreeSet<String>>,
    /// Log lines waiting for the next `flush`.
    logs: Vec<Notification>,
    checks: usize,
    /// Which kinds of inlay hint to send, from the client's settings.
    pub(crate) hint_settings: inlay_hints::HintSettings,
    /// Whether the settings changed since the client last fetched hints.
    pub(crate) hints_changed: bool,
}

impl Server {
    pub(crate) fn new(encoding: Encoding) -> Self {
        Server {
            encoding,
            documents: BTreeMap::new(),
            sessions: BTreeMap::new(),
            dirty: BTreeSet::new(),
            published: BTreeMap::new(),
            logs: Vec::new(),
            checks: 0,
            hint_settings: inlay_hints::HintSettings::default(),
            hints_changed: false,
        }
    }

    /// The editor's text of the open document `uri`.
    #[cfg(test)]
    pub(crate) fn text(&self, uri: &str) -> Option<&str> {
        self.documents
            .get(uri)
            .map(|document| document.text.as_str())
    }

    /// How many checks the server has run.
    #[cfg(test)]
    pub(crate) fn checks(&self) -> usize {
        self.checks
    }

    pub(crate) fn request(&mut self, request: Request) -> Response {
        let id = request.id;
        let answer = match request.method.as_str() {
            "textDocument/hover" => self.navigate(request.params, |target, texts, encoding| {
                serde_json::to_value(navigate::hover(target, texts, encoding))
            }),
            "textDocument/definition" => {
                self.navigate(request.params, |target, texts, encoding| {
                    serde_json::to_value(navigate::definition(target, texts, encoding))
                })
            }
            "textDocument/references" => self.references(request.params),
            "textDocument/implementation" => self.implementations(request.params),
            "textDocument/rename" => self.rename(request.params),
            "textDocument/formatting" => self.formatting(request.params),
            "textDocument/completion" => self.completion(request.params),
            "textDocument/signatureHelp" => self.signature_help(request.params),
            "textDocument/documentSymbol" => self.document_symbols(request.params),
            "textDocument/semanticTokens/full" => self.semantic_tokens(request.params),
            "textDocument/inlayHint" => self.inlay_hints(request.params),
            "workspace/symbol" => self.workspace_symbols(request.params),
            "textDocument/codeAction" => self.code_actions(request.params),
            method => {
                return Response::new_err(
                    id,
                    ErrorCode::MethodNotFound as i32,
                    format!("`{method}` isn't supported"),
                )
            }
        };
        match answer {
            Ok(value) => Response::new_ok(id, value),
            Err(message) => Response::new_err(id, ErrorCode::InvalidParams as i32, message),
        }
    }

    /// Answers a request about the symbol at a position: `null` when
    /// nothing is there, or when the file is not open in a project.
    fn navigate(
        &mut self,
        params: serde_json::Value,
        answer: impl Fn(
            &SymbolAt,
            &mut diagnostics::Texts,
            Encoding,
        ) -> serde_json::Result<serde_json::Value>,
    ) -> Result<serde_json::Value, String> {
        let params = serde_json::from_value::<TextDocumentPositionParams>(params)
            .map_err(|error| error.to_string())?;
        let Some(cursor) = self.cursor(&params) else {
            return Ok(serde_json::Value::Null);
        };
        let Some(target) = self.target(&cursor) else {
            return Ok(serde_json::Value::Null);
        };
        let mut texts = cursor.texts();
        answer(&target, &mut texts, self.encoding).map_err(|error| error.to_string())
    }

    /// `textDocument/completion`, over SAI `scope.names`: the names in
    /// scope, a value's members after `.`, a `match`'s missing variants.
    fn completion(&mut self, params: serde_json::Value) -> Result<serde_json::Value, String> {
        let params = serde_json::from_value::<CompletionParams>(params)
            .map_err(|error| error.to_string())?;
        let Some(cursor) = self.cursor(&params.text_document_position) else {
            return Ok(serde_json::Value::Null);
        };
        let request = SaiRequest::ScopeNames(crate::sai::ScopeNamesParams {
            path: cursor.path.clone(),
            offset: cursor.offset as u32,
            sources: Some(overlays(&cursor.open)),
        });
        let names = match self.session(&cursor.root).call(request) {
            Ok(SaiResponse::ScopeNames(result)) => result.names,
            _ => return Ok(serde_json::Value::Null),
        };
        let items = names
            .into_iter()
            .map(|name| CompletionItem {
                kind: Some(match name.kind {
                    SymbolAtKind::Local => CompletionItemKind::VARIABLE,
                    SymbolAtKind::Field => CompletionItemKind::FIELD,
                    SymbolAtKind::Method => CompletionItemKind::METHOD,
                    SymbolAtKind::Function => CompletionItemKind::FUNCTION,
                    SymbolAtKind::Type => CompletionItemKind::STRUCT,
                    SymbolAtKind::Trait => CompletionItemKind::INTERFACE,
                    SymbolAtKind::Value => CompletionItemKind::CONSTANT,
                    SymbolAtKind::Variant => CompletionItemKind::ENUM_MEMBER,
                    SymbolAtKind::Test => CompletionItemKind::FUNCTION,
                }),
                detail: name.detail,
                label: name.name,
                ..CompletionItem::default()
            })
            .collect::<Vec<_>>();
        serde_json::to_value(CompletionResponse::Array(items)).map_err(|error| error.to_string())
    }

    /// `textDocument/signatureHelp`, over SAI `signature.help`: the
    /// callee of the call the cursor is in, with the argument being written.
    fn signature_help(&mut self, params: serde_json::Value) -> Result<serde_json::Value, String> {
        let params = serde_json::from_value::<SignatureHelpParams>(params)
            .map_err(|error| error.to_string())?;
        let Some(cursor) = self.cursor(&params.text_document_position_params) else {
            return Ok(serde_json::Value::Null);
        };
        let request = SaiRequest::SignatureHelp(crate::sai::SignatureHelpParams {
            path: cursor.path.clone(),
            offset: cursor.offset as u32,
            sources: Some(overlays(&cursor.open)),
        });
        let signature = match self.session(&cursor.root).call(request) {
            Ok(SaiResponse::SignatureHelp(result)) => result.signature,
            _ => None,
        };
        let Some(signature) = signature else {
            return Ok(serde_json::Value::Null);
        };
        // Label offsets count UTF-16 code units, whatever the position
        // encoding.
        let units = |byte: u32| signature.label[..byte as usize].encode_utf16().count() as u32;
        let parameters = signature
            .parameters
            .iter()
            .map(|parameter| ParameterInformation {
                label: ParameterLabel::LabelOffsets([units(parameter.start), units(parameter.end)]),
                documentation: None,
            })
            .collect();
        let help = SignatureHelp {
            signatures: vec![SignatureInformation {
                label: signature.label.clone(),
                documentation: None,
                parameters: Some(parameters),
                active_parameter: None,
            }],
            active_signature: Some(0),
            active_parameter: Some(signature.active_parameter),
        };
        serde_json::to_value(help).map_err(|error| error.to_string())
    }

    /// `textDocument/references`, over SAI `symbol.references`.
    fn references(&mut self, params: serde_json::Value) -> Result<serde_json::Value, String> {
        let params =
            serde_json::from_value::<ReferenceParams>(params).map_err(|error| error.to_string())?;
        let Some(cursor) = self.cursor(&params.text_document_position) else {
            return Ok(serde_json::Value::Null);
        };
        let Some(found) = self.references_at(&cursor) else {
            return Ok(serde_json::Value::Null);
        };
        let mut texts = cursor.texts();
        let locations = found
            .references
            .iter()
            .filter(|reference| params.context.include_declaration || !reference.declaration)
            .filter_map(|reference| texts.range(&reference.range, self.encoding))
            .map(|(uri, range)| Location { uri, range })
            .collect::<Vec<_>>();
        serde_json::to_value(locations).map_err(|error| error.to_string())
    }

    /// `textDocument/implementation`: SAI `symbol.implementations` of the
    /// trait or trait's method at the cursor, each impl's section or method.
    fn implementations(&mut self, params: serde_json::Value) -> Result<serde_json::Value, String> {
        let params = serde_json::from_value::<TextDocumentPositionParams>(params)
            .map_err(|error| error.to_string())?;
        let Some(cursor) = self.cursor(&params) else {
            return Ok(serde_json::Value::Null);
        };
        let Some(symbol) = self.target(&cursor).and_then(|target| target.symbol) else {
            return Ok(serde_json::Value::Null);
        };
        let request = SaiRequest::SymbolImplementations(crate::sai::SymbolImplementationsParams {
            symbol,
            sources: Some(overlays(&cursor.open)),
            expected_snapshot: None,
        });
        let found = match self.session(&cursor.root).call(request) {
            Ok(SaiResponse::SymbolImplementations(result)) => result.implementations,
            Ok(_) => return Ok(serde_json::Value::Null),
            Err(error) => return Err(crate::sai::sai_error(&error)),
        };
        let mut texts = cursor.texts();
        let locations = found
            .iter()
            .filter_map(|implementation| texts.range(&implementation.range, self.encoding))
            .map(|(uri, range)| Location { uri, range })
            .collect::<Vec<_>>();
        serde_json::to_value(locations).map_err(|error| error.to_string())
    }

    /// `textDocument/rename`, as a `WorkspaceEdit` the editor applies: a
    /// type, trait, function or value through SAI `refactor.rename`, which
    /// refuses a rename that would change what any name means; a local
    /// at each of its references.
    // `WorkspaceEdit::changes` is keyed by `Uri`, which clippy flags.
    #[allow(clippy::mutable_key_type)]
    fn rename(&mut self, params: serde_json::Value) -> Result<serde_json::Value, String> {
        let params =
            serde_json::from_value::<RenameParams>(params).map_err(|error| error.to_string())?;
        if let Some(reason) = crate::sai::invalid_name(&params.new_name) {
            return Err(format!("can't rename to `{}`: {reason}", params.new_name));
        }
        let Some(cursor) = self.cursor(&params.text_document_position) else {
            return Ok(serde_json::Value::Null);
        };
        let Some(target) = self.target(&cursor) else {
            return Err("there's no name here to rename".to_owned());
        };
        let ranges = match (target.kind, &target.symbol) {
            (
                SymbolAtKind::Type
                | SymbolAtKind::Trait
                | SymbolAtKind::Function
                | SymbolAtKind::Value,
                Some(symbol),
            ) => {
                let request = SaiRequest::Rename(crate::sai::RenameParams {
                    symbol: symbol.clone(),
                    new_name: params.new_name.clone(),
                    dry_run: true,
                    sources: Some(overlays(&cursor.open)),
                    project_root: None,
                    expected_snapshot: None,
                });
                match self.session(&cursor.root).call(request) {
                    Ok(SaiResponse::Rename(result)) => result
                        .edits
                        .into_iter()
                        .map(|edit| (edit.range, edit.replacement))
                        .collect::<Vec<_>>(),
                    Ok(_) => Vec::new(),
                    Err(error) => return Err(crate::sai::sai_error(&error)),
                }
            }
            (SymbolAtKind::Local, _) => self
                .references_at(&cursor)
                .map(|found| found.references)
                .unwrap_or_default()
                .into_iter()
                .map(|reference| (reference.range, params.new_name.clone()))
                .collect(),
            (kind, _) => {
                return Err(format!(
                    "renaming a {} isn't supported yet",
                    serde_json::to_value(kind)
                        .ok()
                        .and_then(|kind| kind.as_str().map(str::to_owned))
                        .unwrap_or_default()
                ))
            }
        };
        let mut texts = cursor.texts();
        let mut changes: std::collections::HashMap<lsp_types::Uri, Vec<lsp_types::TextEdit>> =
            std::collections::HashMap::new();
        for (range, replacement) in ranges {
            if let Some((uri, range)) = texts.range(&range, self.encoding) {
                changes.entry(uri).or_default().push(lsp_types::TextEdit {
                    range,
                    new_text: replacement,
                });
            }
        }
        serde_json::to_value(WorkspaceEdit {
            changes: Some(changes),
            ..WorkspaceEdit::default()
        })
        .map_err(|error| error.to_string())
    }

    /// `textDocument/formatting`: the document in the canonical layout
    /// (06 §15.15), through SAI `code.format` on the editor's text,
    /// as one edit over the whole document. No edits when it is already
    /// formatted or isn't in a project.
    fn formatting(&mut self, params: serde_json::Value) -> Result<serde_json::Value, String> {
        let params = serde_json::from_value::<lsp_types::DocumentFormattingParams>(params)
            .map_err(|error| error.to_string())?;
        let Some(document) = self.documents.get(params.text_document.uri.as_str()) else {
            return Ok(serde_json::Value::Null);
        };
        let Some((root, path)) = document.place.clone() else {
            return Ok(serde_json::Value::Null);
        };
        let text = document.text.clone();
        let Open {
            texts: open, parts, ..
        } = self.open_in(&root);
        // A layer file of the compiler's prelude is part of a joined
        // text, and is formatted alone from its own text (05 §14.01.06).
        let sources = if parts.joined(&path).is_some() {
            vec![SourceOverlay {
                path: path.clone(),
                source: text.clone(),
            }]
        } else {
            overlays(&open)
        };
        let request = SaiRequest::CodeFormat(crate::sai::CodeFormatParams {
            path: Some(path),
            dry_run: true,
            sources: Some(sources),
            project_root: None,
            expected_snapshot: None,
        });
        let replacement = match self.session(&root).call(request) {
            Ok(SaiResponse::CodeFormat(result)) => {
                result.edits.into_iter().next().map(|edit| edit.replacement)
            }
            Ok(_) => None,
            Err(error) => return Err(crate::sai::sai_error(&error)),
        };
        let edits: Vec<lsp_types::TextEdit> = replacement
            .into_iter()
            .map(|new_text| lsp_types::TextEdit {
                range: lsp_types::Range {
                    start: lsp_types::Position::new(0, 0),
                    end: position::position_of(&text, text.len(), self.encoding),
                },
                new_text,
            })
            .collect();
        serde_json::to_value(edits).map_err(|error| error.to_string())
    }

    /// `textDocument/codeAction` (05 §14.01.06): one quick fix for each
    /// proven repair of a diagnostic whose range meets the request's, from
    /// `code.check` of the open text. A suggested repair is not offered.
    fn code_actions(&mut self, params: serde_json::Value) -> Result<serde_json::Value, String> {
        let params = serde_json::from_value::<lsp_types::CodeActionParams>(params)
            .map_err(|error| error.to_string())?;
        let Some((root, path)) = self
            .documents
            .get(params.text_document.uri.as_str())
            .and_then(|document| document.place.clone())
        else {
            return Ok(serde_json::Value::Null);
        };
        let Open {
            texts: open,
            uris,
            parts,
        } = self.open_in(&root);
        let result = self.code_check(&root, &open)?;
        let mut texts = diagnostics::Texts {
            root: &root,
            open: &open,
            parts: &parts,
            read: BTreeMap::new(),
        };
        let uri_of = |path: &str| {
            let uri = uris
                .get(path)
                .cloned()
                .unwrap_or_else(|| uri::file_uri(&diagnostics::file_of(&root, path)));
            uri.parse::<lsp_types::Uri>().ok()
        };
        let mut actions = Vec::new();
        for diagnostic in &result.diagnostics {
            let proven: Vec<_> = diagnostic
                .repairs
                .iter()
                .filter(|repair| repair.certainty == RepairCertainty::Proven)
                .collect();
            if proven.is_empty() {
                continue;
            }
            let Some((found, converted)) =
                diagnostics::convert(diagnostic, &mut texts, self.encoding)
            else {
                continue;
            };
            if found != path || !meets(converted.range, params.range) {
                continue;
            }
            for repair in &proven {
                #[allow(clippy::mutable_key_type)]
                let mut changes: std::collections::HashMap<
                    lsp_types::Uri,
                    Vec<lsp_types::TextEdit>,
                > = std::collections::HashMap::new();
                for edit in &repair.edits {
                    let Some((file, range)) = texts.located(&edit.range, self.encoding) else {
                        continue;
                    };
                    let Some(uri) = uri_of(&file) else {
                        continue;
                    };
                    changes.entry(uri).or_default().push(lsp_types::TextEdit {
                        range,
                        new_text: edit.replacement.clone(),
                    });
                }
                actions.push(CodeAction {
                    title: repair.label.clone(),
                    kind: Some(CodeActionKind::QUICKFIX),
                    diagnostics: Some(vec![converted.clone()]),
                    edit: Some(WorkspaceEdit {
                        changes: Some(changes),
                        ..WorkspaceEdit::default()
                    }),
                    is_preferred: Some(proven.len() == 1),
                    ..CodeAction::default()
                });
            }
        }
        serde_json::to_value(actions).map_err(|error| error.to_string())
    }

    /// `textDocument/inlayHint`: SAI `hints.list` over the visible range,
    /// the kinds the settings turn on (04 §11.03.17).
    fn inlay_hints(&mut self, params: serde_json::Value) -> Result<serde_json::Value, String> {
        let params = serde_json::from_value::<lsp_types::InlayHintParams>(params)
            .map_err(|error| error.to_string())?;
        let settings = self.hint_settings;
        if !settings.types && !settings.chains {
            return Ok(serde_json::json!([]));
        }
        let Some(document) = self.documents.get(params.text_document.uri.as_str()) else {
            return Ok(serde_json::Value::Null);
        };
        let Some((root, path)) = document.place.clone() else {
            return Ok(serde_json::Value::Null);
        };
        let text = document.text.clone();
        let Open {
            texts: open, parts, ..
        } = self.open_in(&root);
        let (path, first) = match parts.joined(&path) {
            Some((joined, part)) => (joined.to_owned(), part.start),
            None => (path, 0),
        };
        let byte = |at| (position::offset_of(&text, at, self.encoding) + first) as u32;
        let range = crate::source::SourceRange {
            path: path.clone(),
            start_byte: byte(params.range.start),
            end_byte: byte(params.range.end),
        };
        let request = SaiRequest::HintsList(crate::sai::HintsListParams {
            path,
            range: Some(range),
            sources: Some(overlays(&open)),
            expected_snapshot: None,
        });
        let hints = match self.session(&root).call(request) {
            Ok(SaiResponse::HintsList(result)) => result.hints,
            Ok(_) => return Ok(serde_json::Value::Null),
            Err(error) => return Err(crate::sai::sai_error(&error)),
        };
        let hints = inlay_hints::encode(&text, first, &hints, settings, self.encoding);
        serde_json::to_value(hints).map_err(|error| error.to_string())
    }

    /// `textDocument/semanticTokens/full`: SAI `tokens.classify` of the
    /// document, each name colored by what it resolves to (04 §11.03.16).
    /// A layer file of the prelude gets the tokens of its own bytes.
    fn semantic_tokens(&mut self, params: serde_json::Value) -> Result<serde_json::Value, String> {
        let params = serde_json::from_value::<lsp_types::SemanticTokensParams>(params)
            .map_err(|error| error.to_string())?;
        let Some(document) = self.documents.get(params.text_document.uri.as_str()) else {
            return Ok(serde_json::Value::Null);
        };
        let Some((root, path)) = document.place.clone() else {
            return Ok(serde_json::Value::Null);
        };
        let text = document.text.clone();
        let Open {
            texts: open, parts, ..
        } = self.open_in(&root);
        let (path, first) = match parts.joined(&path) {
            Some((joined, part)) => (joined.to_owned(), part.start),
            None => (path, 0),
        };
        let request = SaiRequest::TokensClassify(crate::sai::TokensClassifyParams {
            path,
            sources: Some(overlays(&open)),
            expected_snapshot: None,
        });
        let tokens = match self.session(&root).call(request) {
            Ok(SaiResponse::TokensClassify(result)) => result.tokens,
            Ok(_) => return Ok(serde_json::Value::Null),
            Err(error) => return Err(crate::sai::sai_error(&error)),
        };
        let data = semantic_tokens::encode(&text, first, &tokens, self.encoding);
        serde_json::to_value(lsp_types::SemanticTokens {
            result_id: None,
            data,
        })
        .map_err(|error| error.to_string())
    }

    /// `textDocument/documentSymbol`, over SAI `symbol.outline`: the
    /// file's declarations, a test by its written name (05 §13.08).
    fn document_symbols(&mut self, params: serde_json::Value) -> Result<serde_json::Value, String> {
        let params = serde_json::from_value::<lsp_types::DocumentSymbolParams>(params)
            .map_err(|error| error.to_string())?;
        let Some(document) = self.documents.get(params.text_document.uri.as_str()) else {
            return Ok(serde_json::Value::Null);
        };
        let Some((root, path)) = document.place.clone() else {
            return Ok(serde_json::Value::Null);
        };
        let text = document.text.clone();
        let Open {
            texts: open, parts, ..
        } = self.open_in(&root);
        // A layer file of the compiler's prelude: the outline of the
        // prelude text it is part of, cut down to the file's own bytes.
        let (path, first, last) = match parts.joined(&path) {
            Some((joined, part)) => (joined.to_owned(), part.start, part.end),
            None => (path, 0, usize::MAX),
        };
        let request = SaiRequest::SymbolOutline(crate::sai::SymbolOutlineParams {
            path,
            sources: Some(overlays(&open)),
        });
        let symbols = match self.session(&root).call(request) {
            Ok(SaiResponse::SymbolOutline(result)) => result.symbols,
            Ok(_) => return Ok(serde_json::Value::Null),
            Err(error) => return Err(crate::sai::sai_error(&error)),
        };
        let range = |range: &crate::source::SourceRange| lsp_types::Range {
            start: position::position_of(&text, range.start_byte as usize - first, self.encoding),
            end: position::position_of(&text, range.end_byte as usize - first, self.encoding),
        };
        let symbols = symbols
            .iter()
            .filter(|symbol| {
                (first..last).contains(&(symbol.range.start_byte as usize))
                    && symbol.range.end_byte as usize <= last
            })
            .map(|symbol| {
                #[allow(deprecated)]
                lsp_types::DocumentSymbol {
                    name: symbol.name.clone(),
                    detail: (symbol.kind == SymbolAtKind::Test).then(|| "test".to_owned()),
                    kind: symbol_kind(symbol.kind),
                    tags: None,
                    deprecated: None,
                    range: range(&symbol.range),
                    selection_range: range(&symbol.name_range),
                    children: None,
                }
            })
            .collect::<Vec<_>>();
        serde_json::to_value(symbols).map_err(|error| error.to_string())
    }

    /// `workspace/symbol`: SAI `symbol.search` in each project with an
    /// open file, at the name of each declaration. The prelude's have no
    /// file to open, unless the prelude is the project.
    fn workspace_symbols(
        &mut self,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let params = serde_json::from_value::<lsp_types::WorkspaceSymbolParams>(params)
            .map_err(|error| error.to_string())?;
        let roots = self
            .documents
            .values()
            .filter_map(|document| document.place.as_ref().map(|(root, _)| root.clone()))
            .collect::<BTreeSet<_>>();
        let mut symbols = Vec::new();
        for root in roots {
            let Open {
                texts: open, parts, ..
            } = self.open_in(&root);
            let request = SaiRequest::SymbolSearch(crate::sai::SymbolSearchParams {
                query: params.query.clone(),
                limit: None,
                sources: Some(overlays(&open)),
            });
            let found = match self.session(&root).call(request) {
                Ok(SaiResponse::SymbolSearch(result)) => result.symbols,
                Ok(_) => continue,
                Err(error) => return Err(crate::sai::sai_error(&error)),
            };
            let mut texts = diagnostics::Texts {
                root: &root,
                open: &open,
                parts: &parts,
                read: BTreeMap::new(),
            };
            for symbol in found {
                let Some((uri, range)) = texts.range(&symbol.name_range, self.encoding) else {
                    continue;
                };
                #[allow(deprecated)]
                symbols.push(lsp_types::SymbolInformation {
                    name: symbol.name,
                    kind: symbol_kind(symbol.kind),
                    tags: None,
                    deprecated: None,
                    location: Location { uri, range },
                    container_name: symbol.container,
                });
            }
        }
        serde_json::to_value(symbols).map_err(|error| error.to_string())
    }

    /// Where a position request points: its project, the file's path in
    /// it, the byte offset, and the project's open files. `None` for a
    /// file that isn't open in a project.
    fn cursor(&self, params: &TextDocumentPositionParams) -> Option<Cursor> {
        let document = self.documents.get(params.text_document.uri.as_str())?;
        let (root, path) = document.place.clone()?;
        let offset = position::offset_of(&document.text, params.position, self.encoding);
        let Open {
            texts: open, parts, ..
        } = self.open_in(&root);
        // In a layer file of the compiler's prelude, the cursor is that
        // far into the prelude text the file is part of.
        let (path, offset) = match parts.joined(&path) {
            Some((joined, part)) => (joined.to_owned(), part.start + offset),
            None => (path, offset),
        };
        Some(Cursor {
            root,
            path,
            offset,
            open,
            parts,
        })
    }

    fn session(&mut self, root: &Path) -> &Sai {
        self.sessions
            .entry(root.to_path_buf())
            .or_insert_with(|| Sai::newest(root))
    }

    /// SAI `symbol.at` at the cursor.
    fn target(&mut self, cursor: &Cursor) -> Option<SymbolAt> {
        let request = SaiRequest::SymbolAt(SymbolAtParams {
            path: cursor.path.clone(),
            offset: cursor.offset as u32,
            sources: Some(overlays(&cursor.open)),
            expected_snapshot: None,
        });
        match self.session(&cursor.root).call(request) {
            Ok(SaiResponse::SymbolAt(result)) => result.target,
            _ => None,
        }
    }

    /// SAI `symbol.references` at the cursor; `None` when nothing is there.
    fn references_at(&mut self, cursor: &Cursor) -> Option<crate::sai::SymbolReferencesResult> {
        let request = SaiRequest::SymbolReferences(crate::sai::SymbolReferencesParams {
            path: cursor.path.clone(),
            offset: cursor.offset as u32,
            sources: Some(overlays(&cursor.open)),
            expected_snapshot: None,
        });
        match self.session(&cursor.root).call(request) {
            Ok(SaiResponse::SymbolReferences(result)) if result.target.is_some() => Some(result),
            _ => None,
        }
    }

    /// The open files of the project at `root`: their text and the URI
    /// the client knows each by, by project-relative path. For the
    /// compiler's prelude, the two prelude texts, joined from its layer
    /// files, and those files.
    fn open_in(&self, root: &Path) -> Open {
        let mut open = BTreeMap::new();
        let mut uris = BTreeMap::new();
        for (uri, document) in &self.documents {
            if let Some((document_root, path)) = &document.place {
                if document_root == root {
                    open.insert(path.clone(), document.text.clone());
                    uris.insert(path.clone(), uri.clone());
                }
            }
        }
        // The prelude is checked whole: a layer file that isn't open is
        // read from disk, and the check is given the joined texts alone.
        let mut parts = diagnostics::Parts::default();
        if diagnostics::is_prelude_folder(root) {
            let (found, texts) = diagnostics::prelude_parts(root, &open);
            parts = found;
            open = texts;
        }
        Open {
            texts: open,
            uris,
            parts,
        }
    }

    pub(crate) fn notification(&mut self, notification: &Notification) {
        let params = notification.params.clone();
        match notification.method.as_str() {
            "textDocument/didOpen" => {
                if let Ok(params) = serde_json::from_value::<DidOpenTextDocumentParams>(params) {
                    let uri = params.text_document.uri.as_str().to_owned();
                    let place = place_of(&uri);
                    self.mark(&place);
                    self.documents.insert(
                        uri,
                        Document {
                            text: params.text_document.text,
                            place,
                        },
                    );
                }
            }
            "textDocument/didChange" => {
                if let Ok(params) = serde_json::from_value::<DidChangeTextDocumentParams>(params) {
                    // Full sync: the last change holds the whole text.
                    if let (Some(document), Some(change)) = (
                        self.documents.get_mut(params.text_document.uri.as_str()),
                        params.content_changes.into_iter().last(),
                    ) {
                        document.text = change.text;
                        let place = document.place.clone();
                        self.mark(&place);
                    }
                }
            }
            "textDocument/didSave" => {
                if let Ok(params) = serde_json::from_value::<DidSaveTextDocumentParams>(params) {
                    let place = place_of(params.text_document.uri.as_str());
                    self.mark(&place);
                }
            }
            "textDocument/didClose" => {
                if let Ok(params) = serde_json::from_value::<DidCloseTextDocumentParams>(params) {
                    if let Some(document) = self.documents.remove(params.text_document.uri.as_str())
                    {
                        self.mark(&document.place);
                    }
                }
            }
            "workspace/didChangeConfiguration" => {
                let before = self.hint_settings;
                self.hint_settings.update(&params["settings"]["struck"]);
                self.hints_changed |= self.hint_settings != before;
            }
            _ => {}
        }
    }

    fn mark(&mut self, place: &Option<(PathBuf, String)>) {
        if let Some((root, _)) = place {
            self.dirty.insert(root.clone());
        }
    }

    /// Checks every project whose text changed and returns what to send:
    /// one `publishDiagnostics` per checked file, and any log lines.
    pub(crate) fn flush(&mut self) -> Vec<Notification> {
        let mut sent = std::mem::take(&mut self.logs);
        for root in std::mem::take(&mut self.dirty) {
            self.check(&root, &mut sent);
        }
        sent
    }

    /// SAI `code.check` of the project at `root`, with its open files'
    /// text in place of theirs.
    fn code_check(
        &mut self,
        root: &Path,
        open: &BTreeMap<String, String>,
    ) -> Result<CodeCheckResult, String> {
        let params = CodeCheckParams {
            project_root: None,
            sources: Some(overlays(open)),
            since_snapshot: None,
            output_budget: Some(OutputBudgetRequest {
                max_bytes: Some(4_194_304),
                max_items: Some(2_000),
            }),
            continuation: None,
            expected_snapshot: None,
        };
        let session = self
            .sessions
            .entry(root.to_path_buf())
            .or_insert_with(|| Sai::newest(root));
        self.checks += 1;
        match session.call(SaiRequest::CodeCheck(params)) {
            Ok(SaiResponse::CodeCheck(result)) => Ok(result),
            Ok(_) => Err("`code.check` gave another result".to_owned()),
            Err(error) => Err(crate::sai::sai_error(&error)),
        }
    }

    fn check(&mut self, root: &Path, sent: &mut Vec<Notification>) {
        let Open {
            texts: open,
            uris,
            parts,
        } = self.open_in(root);
        let result = match self.code_check(root, &open) {
            Ok(result) => result,
            Err(error) => {
                sent.push(log(
                    MessageType::ERROR,
                    format!("checking {} failed: {error}", root.display()),
                ));
                return;
            }
        };
        if result.meta.truncated {
            sent.push(log(
                MessageType::WARNING,
                format!(
                    "{} has more diagnostics than one check returns; some aren't shown",
                    root.display()
                ),
            ));
        }
        let mut by_path: BTreeMap<String, Vec<lsp_types::Diagnostic>> = result
            .checked_files
            .iter()
            .filter(|path| !path.starts_with('<'))
            .map(|path| (path.clone(), Vec::new()))
            .collect();
        // Every layer file of the prelude is checked when one is open here.
        for path in parts.files() {
            by_path.entry(path.to_owned()).or_default();
        }
        let mut texts = diagnostics::Texts {
            root,
            open: &open,
            parts: &parts,
            read: BTreeMap::new(),
        };
        for diagnostic in &result.diagnostics {
            if let Some((path, converted)) =
                diagnostics::convert(diagnostic, &mut texts, self.encoding)
            {
                by_path.entry(path).or_default().push(converted);
            }
        }
        let previous = self.published.remove(root).unwrap_or_default();
        let mut now = BTreeSet::new();
        for (path, list) in by_path {
            let uri = uris
                .get(&path)
                .cloned()
                .unwrap_or_else(|| uri::file_uri(&diagnostics::file_of(root, &path)));
            sent.push(publish(&uri, list));
            now.insert(uri);
        }
        for uri in previous.difference(&now) {
            sent.push(publish(uri, Vec::new()));
        }
        self.published.insert(root.to_path_buf(), now);
    }
}

/// The project of the file at `uri`, and the file's path in it, for a
/// `.sr` or `.srd` file under `src/` or `types/`: only those can be
/// checked from the editor's text.
fn place_of(uri: &str) -> Option<(PathBuf, String)> {
    let path = uri::file_path(uri)?;
    // The compiler's own prelude is checked as the prelude, though its
    // folders look like a project's.
    if let Some(place) = diagnostics::prelude_place(&path) {
        return Some(place);
    }
    let root = diagnostics::project_root(&path)?;
    let relative = path
        .strip_prefix(&root)
        .ok()?
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/");
    let source = (relative.starts_with("src/") && relative.ends_with(".sr"))
        || (relative.starts_with("types/") && relative.ends_with(".srd"))
        || (relative.starts_with("tests/") && relative.ends_with(".tests.sr"));
    source.then_some((root, relative))
}

/// A position in an open file of a project.
struct Cursor {
    root: PathBuf,
    /// Project-relative.
    path: String,
    offset: usize,
    /// The project's open files, by project-relative path.
    open: BTreeMap<String, String>,
    parts: diagnostics::Parts,
}

/// What a check of a project reads in place of its files.
struct Open {
    /// The open files' text, by the path each is checked at.
    texts: BTreeMap<String, String>,
    /// The URI the client knows each open file by, by the file's path.
    uris: BTreeMap<String, String>,
    /// The layer files of the compiler's own prelude, when the project is
    /// that prelude.
    parts: diagnostics::Parts,
}

impl Cursor {
    fn texts(&self) -> diagnostics::Texts<'_> {
        diagnostics::Texts {
            root: &self.root,
            open: &self.open,
            parts: &self.parts,
            read: BTreeMap::new(),
        }
    }
}

/// The LSP kind of a declaration SAI names.
fn symbol_kind(kind: SymbolAtKind) -> lsp_types::SymbolKind {
    match kind {
        SymbolAtKind::Type => lsp_types::SymbolKind::STRUCT,
        SymbolAtKind::Trait => lsp_types::SymbolKind::INTERFACE,
        SymbolAtKind::Method => lsp_types::SymbolKind::METHOD,
        SymbolAtKind::Value => lsp_types::SymbolKind::CONSTANT,
        SymbolAtKind::Variant => lsp_types::SymbolKind::ENUM_MEMBER,
        SymbolAtKind::Field => lsp_types::SymbolKind::FIELD,
        SymbolAtKind::Local => lsp_types::SymbolKind::VARIABLE,
        SymbolAtKind::Function | SymbolAtKind::Test => lsp_types::SymbolKind::FUNCTION,
    }
}

/// The open files' text as `code.check` and `symbol.at` overlays.
fn overlays(open: &BTreeMap<String, String>) -> Vec<SourceOverlay> {
    open.iter()
        .map(|(path, text)| SourceOverlay {
            path: path.clone(),
            source: text.clone(),
        })
        .collect()
}

/// Whether two ranges meet: they overlap or touch, so a cursor at either
/// end of a diagnostic is on it.
fn meets(a: lsp_types::Range, b: lsp_types::Range) -> bool {
    a.start <= b.end && b.start <= a.end
}

fn publish(uri: &str, diagnostics: Vec<lsp_types::Diagnostic>) -> Notification {
    Notification::new(
        "textDocument/publishDiagnostics".to_owned(),
        serde_json::json!({ "uri": uri, "diagnostics": diagnostics }),
    )
}

fn log(typ: MessageType, message: String) -> Notification {
    Notification::new(
        "window/logMessage".to_owned(),
        LogMessageParams { typ, message },
    )
}

#[cfg(test)]
mod tests;
