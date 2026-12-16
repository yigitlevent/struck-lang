//! The language server's handshake, open documents and
//! position conversion.

use super::position::{offset_of, position_of, Encoding};
use super::{serve, Server};
use lsp_server::{Connection, Message, Notification, Request, RequestId};
use lsp_types::Position;
use serde_json::{json, Value};
use std::thread;

/// Runs `serve` on one end of an in-memory connection and returns the other.
fn start() -> (Connection, thread::JoinHandle<Result<(), String>>) {
    let (server, client) = Connection::memory();
    let handle = thread::spawn(move || serve(&server));
    (client, handle)
}

fn request(client: &Connection, id: i32, method: &str, params: Value) -> Value {
    client
        .sender
        .send(Message::Request(Request::new(
            RequestId::from(id),
            method.to_owned(),
            params,
        )))
        .expect("send the request");
    loop {
        match client.receiver.recv().expect("a reply") {
            Message::Response(response) if response.id == RequestId::from(id) => {
                return serde_json::to_value(&response).expect("the response as JSON");
            }
            _ => continue,
        }
    }
}

fn notify(client: &Connection, method: &str, params: Value) {
    client
        .sender
        .send(Message::Notification(Notification::new(
            method.to_owned(),
            params,
        )))
        .expect("send the notification");
}

fn initialize(client: &Connection, capabilities: Value) -> Value {
    let reply = request(
        client,
        1,
        "initialize",
        json!({ "capabilities": capabilities }),
    );
    notify(client, "initialized", json!({}));
    reply
}

fn shut_down(client: Connection, handle: thread::JoinHandle<Result<(), String>>) {
    let reply = request(&client, 99, "shutdown", Value::Null);
    assert!(reply.get("error").is_none(), "shutdown succeeds {reply}");
    notify(&client, "exit", Value::Null);
    let result = handle.join().expect("the server thread ends");
    assert!(result.is_ok(), "serve returns cleanly {result:?}");
}

#[test]
fn accepts_initialize_handshake() {
    let (client, handle) = start();
    let reply = initialize(&client, json!({}));
    let capabilities = &reply["result"]["capabilities"];
    assert_eq!(
        capabilities["textDocumentSync"],
        json!(1),
        "full text sync {reply}"
    );
    assert_eq!(
        capabilities["positionEncoding"],
        json!("utf-16"),
        "UTF-16 positions unless the client offers UTF-8 {reply}"
    );
    assert_eq!(
        reply["result"]["serverInfo"]["name"],
        json!("struck"),
        "names itself {reply}"
    );
    shut_down(client, handle);
}

#[test]
fn accepts_utf8_positions_when_the_client_offers_them() {
    let (client, handle) = start();
    let reply = initialize(
        &client,
        json!({ "general": { "positionEncodings": ["utf-8", "utf-16"] } }),
    );
    assert_eq!(
        reply["result"]["capabilities"]["positionEncoding"],
        json!("utf-8"),
        "picks UTF-8 {reply}"
    );
    shut_down(client, handle);
}

#[test]
fn rejects_an_unknown_request_with_method_not_found() {
    let (client, handle) = start();
    initialize(&client, json!({}));
    let reply = request(&client, 2, "textDocument/nothing", json!({}));
    assert_eq!(
        reply["error"]["code"],
        json!(-32601),
        "MethodNotFound {reply}"
    );
    shut_down(client, handle);
}

#[test]
fn accepts_did_change_updates_open_text() {
    let mut server = Server::new(Encoding::Utf16);
    let uri = "file:///tmp/demo/src/main.sr";
    server.notification(&Notification::new(
        "textDocument/didOpen".to_owned(),
        json!({ "textDocument": { "uri": uri, "languageId": "struck", "version": 1, "text": "let main() { }" } }),
    ));
    assert_eq!(
        server.text(uri),
        Some("let main() { }"),
        "didOpen keeps the text"
    );
    server.notification(&Notification::new(
        "textDocument/didChange".to_owned(),
        json!({ "textDocument": { "uri": uri, "version": 2 }, "contentChanges": [{ "text": "let main(): i32 { return 1; }" }] }),
    ));
    assert_eq!(
        server.text(uri),
        Some("let main(): i32 { return 1; }"),
        "didChange replaces the text"
    );
    server.notification(&Notification::new(
        "textDocument/didClose".to_owned(),
        json!({ "textDocument": { "uri": uri } }),
    ));
    assert_eq!(server.text(uri), None, "didClose forgets the text");
}

#[test]
fn accepts_utf16_and_utf8_positions() {
    // `é` is 2 UTF-8 bytes and 1 UTF-16 unit; `😀` is 4 bytes and 2 units.
    let text = "let a = 1;\nlet é = \"😀\"; x\n";
    let x = text.find('x').expect("x");
    let utf16 = position_of(text, x, Encoding::Utf16);
    assert_eq!(utf16, Position::new(1, 14), "UTF-16 column {utf16:?}");
    let utf8 = position_of(text, x, Encoding::Utf8);
    assert_eq!(utf8, Position::new(1, 17), "UTF-8 column {utf8:?}");
    assert_eq!(offset_of(text, utf16, Encoding::Utf16), x, "UTF-16 back");
    assert_eq!(offset_of(text, utf8, Encoding::Utf8), x, "UTF-8 back");
    assert_eq!(
        offset_of(text, Position::new(0, 99), Encoding::Utf16),
        10,
        "a column past the line's end stops at the end of the line"
    );
    assert_eq!(
        offset_of(text, Position::new(9, 0), Encoding::Utf16),
        text.len(),
        "a line past the end is the end of the text"
    );
    assert_eq!(
        position_of(text, text.len(), Encoding::Utf16),
        Position::new(2, 0),
        "the end of the text"
    );
}

#[test]
fn accepts_a_log_message_after_the_handshake() {
    let (client, handle) = start();
    initialize(&client, json!({}));
    let logged = loop {
        match client.receiver.recv().expect("a message") {
            Message::Notification(notification) if notification.method == "window/logMessage" => {
                break notification.params;
            }
            _ => continue,
        }
    };
    assert_eq!(logged["type"], json!(3), "an info message {logged}");
    let message = logged["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("struck") && message.contains(crate::VERSION),
        "names the server and its version {logged}"
    );
    shut_down(client, handle);
}

// Diagnostics, checked from the editor's text.

use crate::test_support::TempProject;

const BROKEN: &str = "let main(): i32 { return true; }";
const FIXED: &str = "let main(): i32 { return 1; }";

fn open(server: &mut Server, uri: &str, text: &str) {
    server.notification(&Notification::new(
        "textDocument/didOpen".to_owned(),
        json!({ "textDocument": { "uri": uri, "languageId": "struck", "version": 1, "text": text } }),
    ));
}

fn change(server: &mut Server, uri: &str, version: i32, text: &str) {
    server.notification(&Notification::new(
        "textDocument/didChange".to_owned(),
        json!({ "textDocument": { "uri": uri, "version": version }, "contentChanges": [{ "text": text }] }),
    ));
}

/// The diagnostics `flush` published for `uri`, from the last
/// `publishDiagnostics` for it.
fn published(sent: &[Notification], uri: &str) -> Option<Vec<Value>> {
    sent.iter()
        .rev()
        .filter(|notification| notification.method == "textDocument/publishDiagnostics")
        .find(|notification| notification.params["uri"] == json!(uri))
        .map(|notification| {
            notification.params["diagnostics"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
}

fn main_uri(project: &TempProject) -> String {
    super::uri::file_uri(&project.path().join("src/main.sr"))
}

#[test]
fn rejects_invalid_file_with_published_diagnostic() {
    let project = TempProject::with_source("lsp-broken", BROKEN);
    let uri = main_uri(&project);
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, BROKEN);
    let sent = server.flush();
    let diagnostics = published(&sent, &uri).expect("diagnostics for main.sr");
    assert_eq!(diagnostics.len(), 1, "one error {diagnostics:?}");
    let error = &diagnostics[0];
    assert_eq!(error["code"], json!("T0002"), "the pinned code {error}");
    assert_eq!(error["severity"], json!(1), "an error {error}");
    assert_eq!(error["source"], json!("struck"), "names its source {error}");
    assert_eq!(
        error["range"]["start"],
        json!({ "line": 0, "character": 25 }),
        "starts at `true` {error}"
    );
    let message = error["message"].as_str().unwrap_or_default();
    assert!(
        message.ends_with(')') && message.contains("type."),
        "the message names the rule {error}"
    );
}

#[test]
fn accepts_fixed_file_clears_diagnostics() {
    let project = TempProject::with_source("lsp-fixed", BROKEN);
    let uri = main_uri(&project);
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, BROKEN);
    server.flush();
    change(&mut server, &uri, 2, FIXED);
    let sent = server.flush();
    assert_eq!(
        published(&sent, &uri),
        Some(Vec::new()),
        "an empty list clears the old error {sent:?}"
    );
}

#[test]
fn accepts_unsaved_text_checked_instead_of_disk() {
    let project = TempProject::with_source("lsp-unsaved", FIXED);
    let uri = main_uri(&project);
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, BROKEN);
    let sent = server.flush();
    let diagnostics = published(&sent, &uri).expect("diagnostics for main.sr");
    assert_eq!(
        diagnostics.len(),
        1,
        "the editor's text has the error, the file doesn't {diagnostics:?}"
    );
}

#[test]
fn accepts_a_burst_of_changes_checked_once() {
    let project = TempProject::with_source("lsp-burst", FIXED);
    let uri = main_uri(&project);
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, FIXED);
    for version in 2..6 {
        change(&mut server, &uri, version, BROKEN);
    }
    let before = server.checks();
    server.flush();
    assert_eq!(server.checks() - before, 1, "one check for five messages");
    assert!(server.flush().is_empty(), "nothing left to check");
}

#[test]
fn accepts_closing_a_file_checks_the_disk_again() {
    let project = TempProject::with_source("lsp-close", FIXED);
    let uri = main_uri(&project);
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, BROKEN);
    server.flush();
    server.notification(&Notification::new(
        "textDocument/didClose".to_owned(),
        json!({ "textDocument": { "uri": uri } }),
    ));
    let sent = server.flush();
    assert_eq!(
        published(&sent, &uri),
        Some(Vec::new()),
        "the file on disk has no error {sent:?}"
    );
}

#[test]
fn accepts_file_uris_with_escapes() {
    let path = std::path::Path::new("/tmp/a b/é#.sr");
    let uri = super::uri::file_uri(path);
    assert_eq!(uri, "file:///tmp/a%20b/%C3%A9%23.sr", "escaped {uri}");
    assert_eq!(
        super::uri::file_path(&uri).as_deref(),
        Some(path),
        "and back"
    );
    assert_eq!(
        super::uri::file_path("untitled:Untitled-1"),
        None,
        "not a file"
    );
}

// Hover and go to definition, over SAI `symbol.at`.

const NAV_TYPES: &str = "type Point = { x: i32; y: i32; }\nimpl Point = {\n    // Adds the coordinates.\n    let sum(this): i32;\n}\n";
const NAV_SOURCE: &str = "impl Point = { let sum(this): i32 { return this.x + this.y; } }\nlet main(): i32 {\n    let p = Point { x: 1; y: 2; };\n    return p.sum();\n}\n";

fn nav_project(name: &str) -> (TempProject, String, Server) {
    let project = TempProject::with_files(name, NAV_TYPES, NAV_SOURCE);
    let uri = main_uri(&project);
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, NAV_SOURCE);
    (project, uri, server)
}

/// `method` at `needle` in `main.sr`, `skip` bytes in.
fn ask(server: &mut Server, method: &str, uri: &str, needle: &str, skip: usize) -> Value {
    let offset = NAV_SOURCE.find(needle).expect("needle") + skip;
    let position = position_of(NAV_SOURCE, offset, Encoding::Utf16);
    let response = server.request(Request::new(
        RequestId::from(7),
        method.to_owned(),
        json!({ "textDocument": { "uri": uri }, "position": position }),
    ));
    assert!(
        response.response_result.is_ok(),
        "{method} answers {response:?}"
    );
    response.response_result.unwrap_or(Value::Null)
}

#[test]
fn accepts_hover_and_definition_capabilities() {
    let (client, handle) = start();
    let result = initialize(&client, json!({}));
    let capabilities = &result["result"]["capabilities"];
    assert!(
        capabilities["hoverProvider"] == json!(true)
            && capabilities["definitionProvider"] == json!(true),
        "hover and definition offered {capabilities}"
    );
    shut_down(client, handle);
}

#[test]
fn accepts_hover_on_local_shows_type() {
    let (_project, uri, mut server) = nav_project("lsp-hover-local");
    let hover = ask(&mut server, "textDocument/hover", &uri, "p.sum", 0);
    let value = hover["contents"]["value"].as_str().unwrap_or_default();
    assert!(
        hover["contents"]["kind"] == "markdown" && value.contains("let p: main:Point"),
        "the local's type {hover}"
    );
    let line = NAV_SOURCE[..NAV_SOURCE.find("p.sum").unwrap()]
        .matches('\n')
        .count();
    assert!(
        hover["range"]["start"]["line"] == json!(line),
        "the name's range {hover}"
    );
}

#[test]
fn accepts_hover_on_method_shows_srd_signature() {
    let (_project, uri, mut server) = nav_project("lsp-hover-method");
    let hover = ask(&mut server, "textDocument/hover", &uri, "sum()", 0);
    let value = hover["contents"]["value"].as_str().unwrap_or_default();
    assert!(
        value.contains("let sum(this): i32;") && value.contains("Adds the coordinates."),
        "the schema signature and its comment {hover}"
    );
    // The fields of `this` the call lends (02 §06.01.08).
    assert!(
        value.contains("lends of `this`: reads `x`, `y`"),
        "the receiver's fields {hover}"
    );
}

#[test]
fn accepts_definition_from_sr_to_srd() {
    let (project, uri, mut server) = nav_project("lsp-definition");
    let locations = ask(&mut server, "textDocument/definition", &uri, "sum()", 1);
    let locations = locations.as_array().cloned().unwrap_or_default();
    let schema = super::uri::file_uri(&project.path().join("types/main.srd"));
    assert!(
        locations.len() == 2
            && locations[0]["uri"] == json!(schema)
            && locations[0]["range"]["start"]["line"] == json!(3)
            && locations[1]["uri"] == json!(uri),
        "the .srd signature, then the .sr body {locations:?}"
    );
    let point = ask(&mut server, "textDocument/definition", &uri, "Point {", 0);
    assert!(
        point[0]["uri"] == json!(schema) && point[0]["range"]["start"]["line"] == json!(0),
        "the type in the schema {point}"
    );
}

#[test]
fn rejects_hover_outside_symbol_returns_null() {
    let (_project, uri, mut server) = nav_project("lsp-hover-null");
    let hover = ask(&mut server, "textDocument/hover", &uri, "    return", 1);
    assert!(hover.is_null(), "nothing at a space {hover}");
    let definition = ask(&mut server, "textDocument/definition", &uri, "1;", 0);
    assert!(definition.is_null(), "nothing at a literal {definition}");
}

const DOC_SOURCE: &str = "// Says hello.\n// Twice, in fact.\nlet greet(): unit { print(\"hi\"); print(\"hi\"); }\nlet main(): i32 {\n    // How many greetings.\n    let count = 2;\n    greet();\n    return count;\n}\n";

fn hover_text(server: &mut Server, uri: &str, needle: &str) -> String {
    let offset = DOC_SOURCE.find(needle).expect("needle");
    let position = position_of(DOC_SOURCE, offset, Encoding::Utf16);
    let response = server.request(Request::new(
        RequestId::from(8),
        "textDocument/hover".to_owned(),
        json!({ "textDocument": { "uri": uri }, "position": position }),
    ));
    response.response_result.unwrap_or(Value::Null)["contents"]["value"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn accepts_hover_shows_effects_and_comments() {
    let project = TempProject::with_source("lsp-hover-docs", DOC_SOURCE);
    let uri = main_uri(&project);
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, DOC_SOURCE);
    let greet = hover_text(&mut server, &uri, "greet();");
    assert!(
        greet.contains("@effects(io) // computed\nlet greet(): unit")
            && greet.contains("Says hello.\nTwice, in fact."),
        "the function's effects and its comment {greet:?}"
    );
    let count = hover_text(&mut server, &uri, "count;");
    assert!(
        count.contains("let count: i32") && count.contains("How many greetings."),
        "the local's comment {count:?}"
    );
    let main = hover_text(&mut server, &uri, "main()");
    assert!(
        !main.contains("Twice") && !main.contains("How many"),
        "no comment that isn't right above {main:?}"
    );
}

#[test]
fn accepts_hover_on_a_prelude_function_shows_its_signature() {
    let project = TempProject::with_source("lsp-hover-prelude", DOC_SOURCE);
    let uri = main_uri(&project);
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, DOC_SOURCE);
    let print = hover_text(&mut server, &uri, "print(");
    assert!(
        print.contains("let print(message: str): unit")
            && print.contains("@effects(io)")
            && !print.contains("computed"),
        "the prelude's signature {print:?}"
    );
}

#[test]
fn accepts_hover_on_an_extern_shows_its_stated_effects() {
    // 03 §09.03.01: an `extern`'s `@effects` is stated, not computed.
    let source = "extern \"C\" {\n    @effects(io)\n    import let emit(x: i32): i32;\n}\nlet main(): i32 { unsafe { emit(1); } return 0; }\n";
    let project = TempProject::with_source("lsp-hover-extern", source);
    let uri = main_uri(&project);
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, source);
    let offset = source.find("emit(1)").unwrap();
    let response = server.request(Request::new(
        RequestId::from(8),
        "textDocument/hover".to_owned(),
        json!({ "textDocument": { "uri": uri }, "position": position_of(source, offset, Encoding::Utf16) }),
    ));
    let text = response.response_result.unwrap_or(Value::Null)["contents"]["value"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(
        text.contains("@effects(") && !text.contains("computed"),
        "the stated set, unmarked {text:?}"
    );
}

#[test]
fn accepts_hover_on_a_local_bound_to_a_byte_literal_as_u8() {
    // 06 §15.16 "Byte literals": `b'0'` is a `u8`.
    let source = "let main(): i32 {\n    let zero = b'0';\n    return i32.from(zero);\n}\n";
    let project = TempProject::with_source("lsp-hover-byte", source);
    let uri = main_uri(&project);
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, source);
    let offset = source.find("zero);").unwrap();
    let response = server.request(Request::new(
        RequestId::from(8),
        "textDocument/hover".to_owned(),
        json!({ "textDocument": { "uri": uri }, "position": position_of(source, offset, Encoding::Utf16) }),
    ));
    let text = response.response_result.unwrap_or(Value::Null)["contents"]["value"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(text.contains("let zero: u8"), "a u8 local {text:?}");
}

#[test]
fn accepts_hover_on_a_local_bound_to_an_array_literal_as_its_array_type() {
    // 02 §07.03.01: `[3, 1, 4]` is an `Array<i32, 3>`.
    let source =
        "let main(): usize {\n    let cases = [3, 1, 4];\n    return Array.len(cases);\n}\n";
    let project = TempProject::with_source("lsp-hover-array", source);
    let uri = main_uri(&project);
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, source);
    let offset = source.find("cases);").unwrap();
    let response = server.request(Request::new(
        RequestId::from(8),
        "textDocument/hover".to_owned(),
        json!({ "textDocument": { "uri": uri }, "position": position_of(source, offset, Encoding::Utf16) }),
    ));
    let text = response.response_result.unwrap_or(Value::Null)["contents"]["value"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(
        text.contains("let cases: core:Array<i32, 3>"),
        "an array local {text:?}"
    );
}

#[test]
fn accepts_hover_on_a_type_alias_shows_the_type_it_names() {
    // 01 §05.08: an alias's hover is its declaration.
    let types = "type Parsed = Result<(i64, usize), str>;\n";
    let source = "let parse(): Parsed { return .Ok((1, 2)); }\nlet main(): i32 { return 0; }\n";
    let project = TempProject::with_files("lsp-hover-alias", types, source);
    let uri = main_uri(&project);
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, source);
    let offset = source.find("Parsed").unwrap();
    let response = server.request(Request::new(
        RequestId::from(8),
        "textDocument/hover".to_owned(),
        json!({ "textDocument": { "uri": uri }, "position": position_of(source, offset, Encoding::Utf16) }),
    ));
    let text = response.response_result.unwrap_or(Value::Null)["contents"]["value"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(
        text.contains("type Parsed = Result<(i64, usize), str>"),
        "the alias and its type {text:?}"
    );
}

#[test]
fn accepts_hover_on_a_section_method_shows_the_signature_its_trait_gives() {
    // 01 §05.04.06: the `.srd` section doesn't write the signature.
    let types = "type Point = { x: i64; }\ntrait Size = { let size(this): i64; }\nimpl Point = { when Size; }\n";
    let source = "impl Point = {\n  when Size {\n    let size(this) { return this.x; }\n  }\n}\nlet main(): i64 { return Point { x: 1 }.size(); }\n";
    let project = TempProject::with_files("lsp-hover-section", types, source);
    let uri = main_uri(&project);
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, source);
    let offset = source.find("size();").unwrap();
    let response = server.request(Request::new(
        RequestId::from(8),
        "textDocument/hover".to_owned(),
        json!({ "textDocument": { "uri": uri }, "position": position_of(source, offset, Encoding::Utf16) }),
    ));
    let text = response.response_result.unwrap_or(Value::Null)["contents"]["value"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(
        text.contains("let size(this): i64") && text.contains("from `Size`"),
        "the trait's signature and its source {text:?}"
    );
}

#[test]
fn accepts_hover_on_a_builtin_conversion_shows_its_type() {
    let source = "let main(): i32 { let n: usize = 3; let w = i64.fromLossy(n); return 0; }";
    let project = TempProject::with_source("lsp-hover-conversion", source);
    let uri = main_uri(&project);
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, source);
    let offset = source.find("fromLossy").unwrap();
    let response = server.request(Request::new(
        RequestId::from(9),
        "textDocument/hover".to_owned(),
        json!({ "textDocument": { "uri": uri }, "position": position_of(source, offset, Encoding::Utf16) }),
    ));
    let hover = response.response_result.unwrap_or(Value::Null);
    let value = hover["contents"]["value"].as_str().unwrap_or_default();
    assert!(
        value.contains("let i64.fromLossy(usize): i64"),
        "the conversion's type {hover}"
    );
}

// References and rename.

fn ask_with(
    server: &mut Server,
    method: &str,
    uri: &str,
    needle: &str,
    skip: usize,
    extra: Value,
) -> lsp_server::Response {
    let offset = NAV_SOURCE.find(needle).expect("needle") + skip;
    let mut params = json!({ "textDocument": { "uri": uri }, "position": position_of(NAV_SOURCE, offset, Encoding::Utf16) });
    if let (Some(params), Some(extra)) = (params.as_object_mut(), extra.as_object()) {
        params.extend(extra.clone());
    }
    server.request(Request::new(RequestId::from(10), method.to_owned(), params))
}

#[test]
fn accepts_references_across_sr_and_srd() {
    let (project, uri, mut server) = nav_project("lsp-references");
    let response = ask_with(
        &mut server,
        "textDocument/references",
        &uri,
        "sum()",
        0,
        json!({ "context": { "includeDeclaration": true } }),
    );
    let locations = response
        .response_result
        .unwrap_or(Value::Null)
        .as_array()
        .cloned()
        .unwrap_or_default();
    let schema = super::uri::file_uri(&project.path().join("types/main.srd"));
    assert!(
        locations.len() == 3
            && locations
                .iter()
                .filter(|location| location["uri"] == json!(schema))
                .count()
                == 1,
        "the signature, the body and the call {locations:?}"
    );
    let response = ask_with(
        &mut server,
        "textDocument/references",
        &uri,
        "sum()",
        0,
        json!({ "context": { "includeDeclaration": false } }),
    );
    let uses = response
        .response_result
        .unwrap_or(Value::Null)
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(uses.len() == 1, "only the call {uses:?}");
}

#[test]
fn accepts_rename_as_workspace_edit() {
    let (project, uri, mut server) = nav_project("lsp-rename");
    let response = ask_with(
        &mut server,
        "textDocument/rename",
        &uri,
        "Point {",
        0,
        json!({ "newName": "Spot" }),
    );
    assert!(response.response_result.is_ok(), "renamed {response:?}");
    let changes = response.response_result.unwrap_or(Value::Null)["changes"].clone();
    let schema = super::uri::file_uri(&project.path().join("types/main.srd"));
    let count = |uri: &str| changes[uri].as_array().map_or(0, Vec::len);
    assert!(
        count(&schema) == 2 && count(&uri) == 2,
        "the declaration and impl in the schema, the impl and literal in the code {changes}"
    );
    let on_disk = std::fs::read_to_string(project.path().join("types/main.srd")).unwrap();
    assert!(
        on_disk == NAV_TYPES,
        "the editor applies the edits, not the server"
    );

    let response = ask_with(
        &mut server,
        "textDocument/rename",
        &uri,
        "p.sum",
        0,
        json!({ "newName": "point" }),
    );
    let changes = response.response_result.unwrap_or(Value::Null)["changes"].clone();
    assert!(
        count_in(&changes, &uri) == 2,
        "a local: its `let` and its read {changes}"
    );

    let response = ask_with(
        &mut server,
        "textDocument/rename",
        &uri,
        "p.sum",
        0,
        json!({ "newName": "return" }),
    );
    assert!(
        response.response_result.is_err(),
        "a reserved word is refused {response:?}"
    );
}

fn count_in(changes: &Value, uri: &str) -> usize {
    changes[uri].as_array().map_or(0, Vec::len)
}

/// Completion items at `typed`'s end, after `change` puts `text` in
/// `main.sr`: `(label, kind)` pairs.
fn complete(server: &mut Server, uri: &str, text: &str, typed: &str) -> Vec<(String, u64)> {
    change(server, uri, 2, text);
    let offset = text.find(typed).expect("typed") + typed.len();
    let response = server.request(Request::new(
        RequestId::from(11),
        "textDocument/completion".to_owned(),
        json!({ "textDocument": { "uri": uri }, "position": position_of(text, offset, Encoding::Utf16) }),
    ));
    assert!(
        response.response_result.is_ok(),
        "completion answers {response:?}"
    );
    let result = response.response_result.unwrap_or(Value::Null);
    let items = result
        .as_array()
        .or_else(|| result["items"].as_array())
        .cloned()
        .unwrap_or_default();
    items
        .iter()
        .map(|item| {
            (
                item["label"].as_str().unwrap_or_default().to_owned(),
                item["kind"].as_u64().unwrap_or_default(),
            )
        })
        .collect()
}

#[test]
fn accepts_completion_lists_record_fields_after_dot() {
    let (_project, uri, mut server) = nav_project("lsp-complete-fields");
    let text = NAV_SOURCE.replace("return p.sum();", "p.\n    return 0;");
    let items = complete(&mut server, &uri, &text, "p.");
    // FIELD = 5, METHOD = 2.
    for (label, kind) in [("x", 5), ("y", 5), ("sum", 2)] {
        assert!(
            items.contains(&(label.to_owned(), kind)),
            "lists {label} {items:?}"
        );
    }
    assert!(
        !items.iter().any(|(label, _)| label == "main"),
        "only members {items:?}"
    );
}

#[test]
fn accepts_completion_lists_missing_match_variants() {
    let types = "type Shape = | Circle { r: i32 } | Square { s: i32 } | Dot;";
    let source = "let area(move shape: Shape): i32 {\n    return match (shape) {\n        Shape.Dot => { 0 }\n        \n    };\n}\n";
    let project = TempProject::with_files("lsp-complete-variants", types, source);
    let uri = main_uri(&project);
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, source);
    let items = complete(&mut server, &uri, source, "{ 0 }\n        ");
    // ENUM_MEMBER = 20.
    assert!(
        items.contains(&("Shape.Circle".to_owned(), 20))
            && items.contains(&("Shape.Square".to_owned(), 20))
            && !items.iter().any(|(label, _)| label == "Shape.Dot"),
        "the missing variants {items:?}"
    );
}

#[test]
fn accepts_completion_capability_triggered_on_dot() {
    let (client, handle) = start();
    let result = initialize(&client, json!({}));
    let completion = &result["result"]["capabilities"]["completionProvider"];
    assert!(
        completion["triggerCharacters"] == json!(["."]),
        "completion on `.` {completion}"
    );
    shut_down(client, handle);
}

// A Rust crate's `src/` is no Struck project: a `.sr` file in it is not
// a module of one (05 §14.01).
#[test]
fn rejects_a_cargo_crate_without_a_manifest_as_a_project() {
    let crate_folder = TempProject::new("lsp-cargo-crate");
    crate_folder.write("Cargo.toml", "[package]\nname = \"compiler\"\n");
    crate_folder.write("src/project/prelude.sr", "let f() { return 1; }");
    let prelude = crate_folder.path().join("src/project/prelude.sr");
    assert!(
        super::diagnostics::project_root(&prelude).is_none(),
        "{:?}",
        super::diagnostics::project_root(&prelude)
    );
    let mut server = Server::new(Encoding::Utf16);
    let uri = super::uri::file_uri(&prelude);
    open(&mut server, &uri, "let f() { return 1; }");
    let sent = server.flush();
    assert!(
        published(&sent, &uri).is_none_or(|list| list.is_empty()),
        "{sent:?}"
    );

    // With a manifest it is a project, whatever else is in the folder.
    crate_folder.write("struck.json", "{}");
    assert!(super::diagnostics::project_root(&prelude).is_some());
}

/// A copy of the compiler's crate, as far as the server looks: a
/// `Cargo.toml`, the project `compiler/` and the prelude's layer files in
/// its `assets/stl/`, with `schema` and `code`
/// added to the `alloc` layer's two, which are in the middle of the
/// prelude's text. Gives those two files' text.
fn compiler_crate(label: &str, schema: &str, code: &str) -> (TempProject, String, String) {
    let folder = TempProject::new(label);
    folder.write("Cargo.toml", "[package]\nname = \"compiler\"\n");
    folder.write("compiler/struck.json", "{}");
    let stl = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("compiler/assets/stl");
    let mut alloc = (String::new(), String::new());
    for layer in crate::project::PRELUDE_LAYERS {
        for (file, added, kept) in [
            (format!("types/core/{layer}.srd"), schema, &mut alloc.0),
            (format!("src/core/{layer}.sr"), code, &mut alloc.1),
        ] {
            let Ok(mut text) = std::fs::read_to_string(stl.join(&file)) else {
                continue;
            };
            if layer == "alloc" {
                text.push_str(added);
                kept.clone_from(&text);
            }
            folder.write(&format!("compiler/assets/stl/{file}"), &text);
        }
    }
    (folder, alloc.0, alloc.1)
}

fn layer_uri(folder: &TempProject, file: &str) -> String {
    super::uri::file_uri(&folder.path().join("compiler/assets/stl").join(file))
}

// The compiler's own prelude is checked as the prelude, from the editor's
// text and the other files on disk (05 §14.01.06).
#[test]
fn accepts_the_compilers_prelude_checked_as_the_prelude() {
    let (folder, _, code) = compiler_crate(
        "lsp-prelude",
        "let extraOperation(): i32;",
        "let extraOperation() { return 1; }",
    );
    let uri = layer_uri(&folder, "src/core/alloc.sr");
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, &code);
    let sent = server.flush();
    let diagnostics = published(&sent, &uri).expect("a check of the prelude");
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    for file in ["src/core/core.sr", "types/core/concurrent.srd"] {
        let other = published(&sent, &layer_uri(&folder, file));
        assert!(
            other.as_ref().is_some_and(|list| list.is_empty()),
            "{file} is checked with it {other:?}"
        );
    }

    let broken = format!("{code}\nlet extraOperation() {{ return true; }}");
    change(&mut server, &uri, 2, &broken);
    let sent = server.flush();
    let diagnostics = published(&sent, &uri).expect("a check of the edit");
    let last_line = broken.lines().count() as u64 - 1;
    assert!(
        diagnostics
            .iter()
            .any(|error| error["range"]["start"]["line"] == json!(last_line)),
        "an error on the added line of its own file {diagnostics:?}"
    );
}

// A position in a layer file is a position in the prelude text the file is
// part of, and an answer names the layer file and the line in it
// (05 §14.01.06).
#[test]
fn accepts_navigation_between_the_preludes_layer_files() {
    let (folder, schema, code) = compiler_crate(
        "lsp-prelude-navigation",
        "impl Arena = { let extraOperation(): i32; }\n",
        "impl Arena = { let extraOperation() { return 1; } }\n",
    );
    let uri = layer_uri(&folder, "src/core/alloc.sr");
    let schema_uri = layer_uri(&folder, "types/core/alloc.srd");
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, &code);
    let line = code.lines().count() as u64 - 1;
    let response = server.request(Request::new(
        RequestId::from(20),
        "textDocument/definition".to_owned(),
        json!({ "textDocument": { "uri": uri }, "position": { "line": line, "character": 21 } }),
    ));
    let locations = response.response_result.unwrap_or(Value::Null);
    let schema_line = schema.lines().count() as u64 - 1;
    assert!(
        locations[0]["uri"] == json!(schema_uri)
            && locations[0]["range"]["start"]["line"] == json!(schema_line)
            && locations[1]["uri"] == json!(uri)
            && locations[1]["range"]["start"]["line"] == json!(line),
        "the signature and the body, each in its layer file {locations}"
    );

    let response = server.request(Request::new(
        RequestId::from(21),
        "textDocument/documentSymbol".to_owned(),
        json!({ "textDocument": { "uri": uri } }),
    ));
    let symbols = response.response_result.unwrap_or(Value::Null);
    let symbols = symbols.as_array().cloned().unwrap_or_default();
    assert!(
        symbols
            .iter()
            .any(|symbol| symbol["name"] == "extraOperation"
                && symbol["range"]["start"]["line"] == json!(line))
            && !symbols.iter().any(|symbol| symbol["name"] == "panic"),
        "this file's declarations alone, at their lines {symbols:?}"
    );
}

// Format Document on a layer file lays out the file's own text
// (05 §14.01.06).
#[test]
fn accepts_formatting_a_layer_file_of_the_prelude() {
    let (folder, _, code) = compiler_crate("lsp-prelude-format", "", "");
    let uri = layer_uri(&folder, "src/core/alloc.sr");
    let messy = format!("{code}let   extraOperation(): i32 {{ return 1 ; }}\n");
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, &messy);
    let response = server.request(Request::new(
        RequestId::from(22),
        "textDocument/formatting".to_owned(),
        json!({ "textDocument": { "uri": uri }, "options": { "tabSize": 4, "insertSpaces": true } }),
    ));
    let source = crate::source::SourceFile::new("stl/src/core/alloc.sr".to_owned(), messy)
        .expect("a layer file fits a source file");
    let expected = crate::format::format(&source).expect("the layer file formats");
    let edits = response.response_result.clone().unwrap_or(Value::Null);
    assert!(
        edits.as_array().is_some_and(|edits| edits.len() == 1)
            && edits[0]["newText"] == json!(expected)
            && expected.ends_with("let extraOperation(): i32 { return 1; }\n"),
        "one edit with the file's own text laid out {edits} {:?}",
        response.response_result.as_ref().err()
    );
}

#[test]
fn rejects_a_prelude_body_without_its_signature_in_the_open_schema() {
    let (folder, schema, _) = compiler_crate(
        "lsp-prelude-schema",
        "",
        "impl Arena = { let extra() { return 1; } }",
    );
    let schema_uri = layer_uri(&folder, "types/core/alloc.srd");
    let code_uri = layer_uri(&folder, "src/core/alloc.sr");
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &schema_uri, &schema);
    let sent = server.flush();
    // The body is in the file on disk, which isn't open.
    let diagnostics = published(&sent, &code_uri).expect("the code file's diagnostics");
    assert!(
        diagnostics
            .iter()
            .any(|error| error["code"] == json!("R0014")),
        "{diagnostics:?}"
    );
    change(
        &mut server,
        &schema_uri,
        2,
        &format!("{schema}impl Arena = {{ let extra(): i32; }}"),
    );
    let sent = server.flush();
    let diagnostics = published(&sent, &code_uri).expect("the code file's diagnostics");
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// Formatting, over SAI `code.format` (06 §15.15).
#[test]
fn accepts_formatting_the_open_text_as_one_edit() {
    let (project, uri, mut server) = nav_project("lsp-format");
    let unsaved = "let main(): i32 {   return 2; }\n";
    change(&mut server, &uri, 2, unsaved);
    let response = server.request(Request::new(
        RequestId::from(12),
        "textDocument/formatting".to_owned(),
        json!({ "textDocument": { "uri": uri }, "options": { "tabSize": 4, "insertSpaces": true } }),
    ));
    assert!(response.response_result.is_ok(), "formatted {response:?}");
    let edits = response.response_result.unwrap_or(Value::Null);
    let expected = json!([{
        "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 1, "character": 0 } },
        "newText": "let main(): i32 { return 2; }\n"
    }]);
    assert!(edits == expected, "the unsaved text, as one edit {edits}");
    let on_disk = std::fs::read_to_string(project.path().join("src/main.sr")).unwrap();
    assert!(
        on_disk == NAV_SOURCE,
        "the editor applies the edit, not the server"
    );
}

#[test]
fn accepts_test_blocks_as_document_symbols() {
    let tests = "test \"doubles\" {\n    assert(double(2) == 4);\n}\n";
    let project = TempProject::with_source(
        "lsp-outline",
        "let double(n: i32): i32 {\n    return n * 2;\n}\n",
    );
    project.write("tests/main.tests.sr", tests);
    let uri = super::uri::file_uri(&project.path().join("tests/main.tests.sr"));
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, tests);
    let response = server.request(Request::new(
        RequestId::from(9),
        "textDocument/documentSymbol".to_owned(),
        json!({ "textDocument": { "uri": uri } }),
    ));
    assert!(
        response.response_result.is_ok(),
        "documentSymbol answers {response:?}"
    );
    let symbols = response.response_result.unwrap_or(Value::Null);
    assert!(
        symbols[0]["name"] == "doubles"
            && symbols[0]["detail"] == "test"
            && symbols[0]["selectionRange"]["start"] == json!({ "line": 0, "character": 5 })
            && symbols[0]["range"]["end"]["line"] == json!(2),
        "the test by its written name {symbols}"
    );
    let hover = server.request(Request::new(
        RequestId::from(10),
        "textDocument/hover".to_owned(),
        json!({ "textDocument": { "uri": uri }, "position": { "line": 0, "character": 8 } }),
    ));
    let hover = hover.response_result.unwrap_or(Value::Null);
    let value = hover["contents"]["value"].as_str().unwrap_or_default();
    assert!(
        value.contains("test \"doubles\""),
        "hover on the name shows the test {hover}"
    );

    let (client, handle) = start();
    let result = initialize(&client, json!({}));
    assert!(
        result["result"]["capabilities"]["documentSymbolProvider"] == json!(true),
        "document symbols offered {result}"
    );
    shut_down(client, handle);
}

// A part of a string literal is a name in the tree, with its written range
// (06 §15.09), so hover, definition, references and rename
// reach it like any other use (05 §14).
#[test]
fn accepts_navigation_inside_a_string_part() {
    let source = "@effects(alloc, io)\nlet main(): i32 {\n    let count = 3;\n    let p = Point { x: 1; y: 2; };\n    let line: String = \"{count} at {p.x}\";\n    print(line);\n    return count;\n}\n";
    let project = TempProject::with_files("lsp-part", "type Point = { x: i32; y: i32; }\n", source);
    let uri = main_uri(&project);
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, source);
    let mut ask = |method: &str, needle: &str, extra: Value| {
        let offset = source.find(needle).expect("needle");
        let mut params = json!({ "textDocument": { "uri": uri }, "position": position_of(source, offset, Encoding::Utf16) });
        if let (Some(params), Some(extra)) = (params.as_object_mut(), extra.as_object()) {
            params.extend(extra.clone());
        }
        let response = server.request(Request::new(RequestId::from(11), method.to_owned(), params));
        assert!(
            response.response_result.is_ok(),
            "{method} answers {response:?}"
        );
        response.response_result.unwrap_or(Value::Null)
    };
    let hover = ask("textDocument/hover", "count} at", json!({}));
    let value = hover["contents"]["value"].as_str().unwrap_or_default();
    assert!(value.contains("count: i32"), "the part's type {hover}");
    let hover = ask("textDocument/hover", "p.x}", json!({}));
    let value = hover["contents"]["value"].as_str().unwrap_or_default();
    assert!(
        value.contains("main:Point"),
        "the field path's root {hover}"
    );

    let definition = ask("textDocument/definition", "count} at", json!({}));
    let line = definition["range"]["start"]["line"]
        .as_u64()
        .or_else(|| definition[0]["range"]["start"]["line"].as_u64());
    assert!(line == Some(2), "the `let count` {definition}");

    let references = ask(
        "textDocument/references",
        "count} at",
        json!({ "context": { "includeDeclaration": true } }),
    );
    assert!(
        references.as_array().map_or(0, Vec::len) == 3,
        "the `let`, the part and the return {references}"
    );

    let renamed = ask(
        "textDocument/rename",
        "count} at",
        json!({ "newName": "total" }),
    );
    let edits = renamed["changes"][&uri]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let part_offset = source.find("count} at").unwrap();
    let part = position_of(source, part_offset, Encoding::Utf16);
    assert!(
        edits.len() == 3
            && edits
                .iter()
                .any(|edit| edit["range"]["start"] == json!(part)
                    && edit["range"]["end"]["character"] == json!(part.character + 5)),
        "the part's text is renamed in place {edits:?}"
    );
}

/// The code actions for `range` (start and end line and column) in `uri`.
fn code_actions(server: &mut Server, uri: &str, range: [u32; 4]) -> Vec<Value> {
    server.flush();
    let response = server.request(Request::new(
        RequestId::from(30),
        "textDocument/codeAction".to_owned(),
        json!({
            "textDocument": { "uri": uri },
            "range": {
                "start": { "line": range[0], "character": range[1] },
                "end": { "line": range[2], "character": range[3] }
            },
            "context": { "diagnostics": [] }
        }),
    ));
    assert!(response.response_result.is_ok(), "{response:?}");
    let result = response.response_result.unwrap_or(Value::Null);
    result.as_array().cloned().unwrap_or_default()
}

/// `text` with an action's edits to `uri` applied, last first.
fn applied(text: &str, action: &Value, uri: &str, encoding: Encoding) -> String {
    let mut edits = action["edit"]["changes"][uri]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let offset = |position: &Value| {
        let position: Position = serde_json::from_value(position.clone()).unwrap();
        offset_of(text, position, encoding)
    };
    edits.sort_by_key(|edit| std::cmp::Reverse(offset(&edit["range"]["start"])));
    let mut out = text.to_owned();
    for edit in edits {
        let (start, end) = (
            offset(&edit["range"]["start"]),
            offset(&edit["range"]["end"]),
        );
        out.replace_range(start..end, edit["newText"].as_str().unwrap());
    }
    out
}

/// Whether the last check of `uri` published a diagnostic with `code`.
fn publishes(server: &mut Server, uri: &str, code: &str) -> bool {
    let sent = server.flush();
    published(&sent, uri)
        .unwrap_or_default()
        .iter()
        .any(|diagnostic| diagnostic["code"] == json!(code))
}

const REDUNDANT: &str = "// Prints.\n@effects(io) let main(): i32 { print(\"hi\"); return 0; }\n";

#[test]
fn accepts_a_code_action_for_a_proven_repair() {
    let project = TempProject::with_source("lsp-action", REDUNDANT);
    let uri = main_uri(&project);
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, REDUNDANT);
    assert!(
        publishes(&mut server, &uri, "W0006"),
        "`@effects` on a body is redundant"
    );
    let actions = code_actions(&mut server, &uri, [1, 5, 1, 5]);
    assert!(
        actions.len() == 1
            && actions[0]["kind"] == json!("quickfix")
            && actions[0]["isPreferred"] == json!(true)
            && actions[0]["diagnostics"][0]["code"] == json!("W0006"),
        "one preferred quick fix for W0006 {actions:?}"
    );
    let fixed = applied(REDUNDANT, &actions[0], &uri, Encoding::Utf16);
    change(&mut server, &uri, 2, &fixed);
    assert!(
        !publishes(&mut server, &uri, "W0006"),
        "the fixed text has no `@effects`: {fixed}"
    );
}

#[test]
fn accepts_no_code_action_outside_the_diagnostic_range() {
    let project = TempProject::with_source("lsp-action-outside", REDUNDANT);
    let uri = main_uri(&project);
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, REDUNDANT);
    let actions = code_actions(&mut server, &uri, [0, 0, 0, 5]);
    assert!(
        actions.is_empty(),
        "the comment line has no fix {actions:?}"
    );
}

#[test]
fn accepts_no_code_action_for_a_suggested_repair() {
    let source = "let main(): i32 { let _x = 1; return 0; }\n";
    let project = TempProject::with_source("lsp-action-suggested", source);
    let uri = main_uri(&project);
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, source);
    assert!(
        publishes(&mut server, &uri, "L0013"),
        "a leading `_` is L0013"
    );
    let actions = code_actions(&mut server, &uri, [0, 0, 0, 41]);
    assert!(
        actions.is_empty(),
        "a suggested rename isn't offered {actions:?}"
    );
}

#[test]
fn accepts_a_code_action_in_utf16_positions() {
    let source =
        "let greet(): i32 { let s = \"h\u{e9}\u{1f600}\"; return 0; } @effects(io) let main(): i32 { print(\"hi\"); return greet(); }\n";
    let project = TempProject::with_source("lsp-action-utf16", source);
    let uri = main_uri(&project);
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, source);
    let main = source.find("@effects").unwrap();
    let column = position_of(source, main, Encoding::Utf16).character;
    assert!(
        column < main as u32,
        "the line has wide characters before `@effects`"
    );
    let actions = code_actions(&mut server, &uri, [0, column + 3, 0, column + 3]);
    let edit = &actions
        .first()
        .unwrap_or_else(|| panic!("a fix {actions:?}"))["edit"]["changes"][&uri][0];
    assert!(
        edit["range"]["start"]["character"] == json!(column),
        "the removal starts at `@effects` in UTF-16 units {edit}"
    );
    let fixed = applied(source, &actions[0], &uri, Encoding::Utf16);
    change(&mut server, &uri, 2, &fixed);
    assert!(!publishes(&mut server, &uri, "W0006"), "{fixed}");
}

#[test]
fn accepts_a_diagnostic_with_a_code_description() {
    let project = TempProject::with_source("lsp-explain-link", BROKEN);
    let uri = main_uri(&project);
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, BROKEN);
    let sent = server.flush();
    let diagnostics = published(&sent, &uri).expect("diagnostics for main.sr");
    assert!(
        diagnostics
            .first()
            .map(|error| &error["codeDescription"]["href"])
            == Some(&json!("struck-explain:T0002.md")),
        "the code links to its explanation {diagnostics:?}"
    );
}

#[test]
fn accepts_signature_help_at_an_open_paren() {
    let source =
        "let add(a: i32, b: i32): i32 { return a + b; }\nlet main(): i32 {\n    return add(\n}\n";
    let project = TempProject::with_source("lsp-signature-help", source);
    let uri = main_uri(&project);
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, source);
    let offset = source.find("add(\n").unwrap() + "add(".len();
    let response = server.request(Request::new(
        RequestId::from(12),
        "textDocument/signatureHelp".to_owned(),
        json!({ "textDocument": { "uri": uri }, "position": position_of(source, offset, Encoding::Utf16) }),
    ));
    assert!(
        response.response_result.is_ok(),
        "signature help answers {response:?}"
    );
    let result = response.response_result.unwrap_or(Value::Null);
    let signature = &result["signatures"][0];
    assert!(
        signature["label"] == "let add(a: i32, b: i32): i32",
        "the callee's header {result:?}"
    );
    // Offsets in UTF-16 code units of the label.
    assert!(
        signature["parameters"] == json!([{ "label": [8, 14] }, { "label": [16, 22] }]),
        "both parameters {result:?}"
    );
    assert!(result["activeParameter"] == 0, "the first {result:?}");
}

#[test]
fn accepts_signature_help_capability_triggered_on_paren_and_comma() {
    let (client, handle) = start();
    let result = initialize(&client, json!({}));
    let help = &result["result"]["capabilities"]["signatureHelpProvider"];
    assert!(
        help["triggerCharacters"] == json!(["(", ","]),
        "signature help on `(` and `,` {help}"
    );
    shut_down(client, handle);
}

const MODES_SOURCE: &str = "\
let bump(mut n: i32) { n = n + 1; }
let lengths(move e: E): usize {
    let name = e.name;
    let size = String.len(name);
    return size + String.len(e.name);
}
let main(): i32 { let mut k = 1; bump(mut k); return k; }
";

fn hover_in(server: &mut Server, uri: &str, source: &str, needle: &str) -> String {
    let offset = source.find(needle).expect("needle");
    let position = position_of(source, offset, Encoding::Utf16);
    let response = server.request(Request::new(
        RequestId::from(9),
        "textDocument/hover".to_owned(),
        json!({ "textDocument": { "uri": uri }, "position": position }),
    ));
    response.response_result.unwrap_or(Value::Null)["contents"]["value"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

// 02 §06.01.04 and §06.01.06: a hover says whether a `let` is a view and
// shows a parameter with its mode.
#[test]
fn accepts_hover_shows_a_view_let_and_a_parameter_mode() {
    let project = TempProject::with_files(
        "lsp-hover-modes",
        "type E = { name: String; }",
        MODES_SOURCE,
    );
    let uri = main_uri(&project);
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, MODES_SOURCE);
    let name = hover_in(&mut server, &uri, MODES_SOURCE, "name);");
    assert!(
        name.contains("let name: View<core:String") && name.contains("a view of its place"),
        "the view `let` {name}"
    );
    let size = hover_in(&mut server, &uri, MODES_SOURCE, "size +");
    assert!(
        size.contains("let size: usize") && !size.contains("view"),
        "a `let` that holds its value {size}"
    );
    let n = hover_in(&mut server, &uri, MODES_SOURCE, "n + 1");
    assert!(n.contains("mut n: i32"), "the `mut` parameter {n}");
    let e = hover_in(&mut server, &uri, MODES_SOURCE, "e.name;");
    assert!(e.contains("move e: main:E"), "the `move` parameter {e}");
}

// 01 §05.04.07: hovering a type lists its derived traits and the part that
// blocks a missing one.
#[test]
fn accepts_hover_shows_derived_traits() {
    let types = "type Ledger = { tags: Vec<u8>; count: u32; }";
    let source = "let copyOf(l: Ledger): Ledger { return l.clone(); }\n\
                  let main(): i32 { return 0; }\n";
    let project = TempProject::with_files("lsp-hover-derived", types, source);
    let uri = main_uri(&project);
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, source);
    let ledger = hover_in(&mut server, &uri, source, "Ledger)");
    assert!(
        ledger.contains("derived: `Clone`, `Eq`, `Ord`;")
            && ledger.contains("no `Hash`: its field `tags`"),
        "the derived traits and the blocker {ledger}"
    );
}

#[test]
fn accepts_hover_on_a_variant_shows_its_union() {
    let types = "type Shape = | Circle { r: i32 } | Dot;";
    let source = "let area(move shape: Shape): i32 {\n    return match (shape) {\n        .Circle { r } => { r }\n        .Dot => { 0 }\n    };\n}\n";
    let project = TempProject::with_files("lsp-hover-variant", types, source);
    let uri = main_uri(&project);
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, source);
    let dot = hover_in(&mut server, &uri, source, "Dot =>");
    assert!(
        dot.contains("```struck\nShape.Dot\n```"),
        "the variant with its union {dot}"
    );
    let circle = hover_in(&mut server, &uri, source, "Circle {");
    assert!(
        circle.contains("```struck\nShape.Circle { r: i32 }\n```"),
        "the variant with its union and payload {circle}"
    );
}

// `workspace/symbol` over SAI `symbol.search`: the open projects'
// declarations, ranked, each at its file (04 §11.03.15).
#[test]
fn accepts_workspace_symbols_of_an_open_project() {
    let (client, handle) = start();
    let reply = initialize(&client, json!({}));
    assert_eq!(
        reply["result"]["capabilities"]["workspaceSymbolProvider"],
        json!(true),
        "{reply}"
    );
    shut_down(client, handle);

    let code = "let makeCircle(): Circle {\n    return Circle { radius: 1.0 };\n}\n";
    let project = crate::test_support::TempProject::with_files(
        "lsp-workspace-symbols",
        "type Circle = { radius: f64; }\n",
        code,
    );
    let uri = super::uri::file_uri(&project.path().join("src/main.sr"));
    let schema_uri = super::uri::file_uri(&project.path().join("types/main.srd"));
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, code);
    let response = server.request(Request::new(
        RequestId::from(30),
        "workspace/symbol".to_owned(),
        json!({ "query": "circ" }),
    ));
    let symbols = response.response_result.unwrap_or(Value::Null);
    assert!(
        symbols[0]["name"] == "Circle"
            && symbols[0]["location"]["uri"] == json!(schema_uri)
            && symbols[1]["name"] == "makeCircle"
            && symbols[1]["location"]["uri"] == json!(uri)
            && symbols[1]["location"]["range"]["start"] == json!({ "line": 0, "character": 4 }),
        "the type, then the function, each at its name {symbols}"
    );
    assert!(
        symbols
            .as_array()
            .unwrap()
            .iter()
            .all(|symbol| !symbol["location"]["uri"].as_str().unwrap().contains('<')),
        "the prelude has no file to open {symbols}"
    );
}

// Go to implementation over SAI `symbol.implementations`: from a trait to
// each impl's section, and from a trait's method to each impl's method
// (04 §11.03.15).
#[test]
fn accepts_go_to_implementation_of_a_trait_and_its_method() {
    let (client, handle) = start();
    let reply = initialize(&client, json!({}));
    assert_eq!(
        reply["result"]["capabilities"]["implementationProvider"],
        json!(true),
        "{reply}"
    );
    shut_down(client, handle);

    let types = "trait Shape = {\n  let area(this): f64;\n}\ntype Circle = { r: f64; }\nimpl Circle = { when Shape; }\ntype Square = { s: f64; }\nimpl Square = { when Shape; }\n";
    let code = "impl Circle = {\n  when Shape {\n    let area(this) { return this.r; }\n  }\n}\nimpl Square = {\n  when Shape {\n    let area(this) { return this.s; }\n  }\n}\n";
    let project = crate::test_support::TempProject::with_files("lsp-implementation", types, code);
    let schema_uri = super::uri::file_uri(&project.path().join("types/main.srd"));
    let uri = super::uri::file_uri(&project.path().join("src/main.sr"));
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &schema_uri, types);
    let at = |line: u64, character: u64| json!({ "textDocument": { "uri": schema_uri }, "position": { "line": line, "character": character } });
    let response = server.request(Request::new(
        RequestId::from(31),
        "textDocument/implementation".to_owned(),
        at(0, 7),
    ));
    let locations = response.response_result.unwrap_or(Value::Null);
    assert!(
        locations.as_array().map(Vec::len) == Some(2)
            && locations[0]["uri"] == json!(schema_uri)
            && locations[0]["range"]["start"] == json!({ "line": 4, "character": 21 })
            && locations[1]["range"]["start"] == json!({ "line": 6, "character": 21 }),
        "each impl's section, at its trait {locations}"
    );
    let response = server.request(Request::new(
        RequestId::from(32),
        "textDocument/implementation".to_owned(),
        at(1, 7),
    ));
    let locations = response.response_result.unwrap_or(Value::Null);
    assert!(
        locations.as_array().map(Vec::len) == Some(2)
            && locations[0]["uri"] == json!(uri)
            && locations[0]["range"]["start"] == json!({ "line": 2, "character": 8 })
            && locations[1]["range"]["start"] == json!({ "line": 7, "character": 8 }),
        "each impl's method {locations}"
    );
}

// Semantic tokens over SAI `tokens.classify`: each name colored by what it
// resolves to, relative to the one before, in the legend's numbers
// (04 §11.03.16).
#[test]
fn accepts_semantic_tokens_with_their_legend() {
    let (client, handle) = start();
    let reply = initialize(&client, json!({}));
    let provider = &reply["result"]["capabilities"]["semanticTokensProvider"];
    assert!(
        provider["full"] == json!(true)
            && provider["legend"]["tokenTypes"][1] == "type"
            && provider["legend"]["tokenTypes"][8] == "variable"
            && provider["legend"]["tokenModifiers"]
                == json!(["declaration", "readonly", "defaultLibrary"]),
        "full tokens, with the legend {reply}"
    );
    shut_down(client, handle);

    // `😀` is two UTF-16 units and four bytes, before `p` on its line.
    let code = "let main(): i64 {\n  let s = \"😀\"; let p = Point { x: 1 };\n  return p.x;\n}\n";
    let project = crate::test_support::TempProject::with_files(
        "lsp-semantic-tokens",
        "type Point = { x: i64; }\n",
        code,
    );
    let uri = super::uri::file_uri(&project.path().join("src/main.sr"));
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, code);
    let response = server.request(Request::new(
        RequestId::from(40),
        "textDocument/semanticTokens/full".to_owned(),
        json!({ "textDocument": { "uri": uri } }),
    ));
    let data = response.response_result.unwrap_or(Value::Null)["data"].clone();
    // (delta line, delta start, length, type, modifiers): `main` a
    // declared function, `i64` a library type, `s` and `p` read-only
    // declared locals (`p` 14 UTF-16 units after `s`), `Point` a type,
    // the literal's field `x`, then `p` and its field `x`.
    let expected = json!([
        0, 4, 4, 5, 1, 0, 8, 3, 1, 4, 1, 6, 1, 8, 3, 0, 14, 1, 8, 3, 0, 4, 5, 1, 0, 0, 8, 1, 9, 0,
        1, 9, 1, 8, 2, 0, 2, 1, 9, 0
    ]);
    assert!(data == expected, "tokens {data}");
}

mod inlay_hints;

// A local bound to `()` hovers as `unit` (06 §15.16).
#[test]
fn accepts_hover_on_a_local_bound_to_the_unit_literal() {
    let source = "let main(): i32 {\n  let nothing = ();\n  return 0;\n}\n";
    let project = TempProject::with_source("lsp-hover-unit", source);
    let uri = main_uri(&project);
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, source);
    let offset = source.find("nothing").expect("needle");
    let response = server.request(Request::new(
        RequestId::from(7),
        "textDocument/hover".to_owned(),
        json!({ "textDocument": { "uri": uri },
                "position": position_of(source, offset, Encoding::Utf16) }),
    ));
    let hover = response.response_result.unwrap_or(Value::Null);
    let value = hover["contents"]["value"].as_str().unwrap_or_default();
    assert!(
        value.contains("let nothing: unit"),
        "the local's type {hover}"
    );
}

#[test]
fn accepts_hover_on_a_string_literal_unions_text_function() {
    let types = "type Keyword = | \"star\" | \"ship\";\n";
    let source =
        "let main(): i32 {\n  let found = Keyword.tryFromText(\"star\");\n  return 0;\n}\n";
    let project = TempProject::with_files("lsp-hover-text", types, source);
    let uri = main_uri(&project);
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, source);
    let offset = source.find("tryFromText").expect("needle");
    let response = server.request(Request::new(
        RequestId::from(7),
        "textDocument/hover".to_owned(),
        json!({ "textDocument": { "uri": uri },
                "position": position_of(source, offset, Encoding::Utf16) }),
    ));
    let hover = response.response_result.unwrap_or(Value::Null);
    let value = hover["contents"]["value"].as_str().unwrap_or_default();
    assert!(
        value.contains("let Keyword.tryFromText(text: str): Option<Keyword>"),
        "the generated function's signature {hover}"
    );
}
