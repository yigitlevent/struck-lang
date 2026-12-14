//! `textDocument/inlayHint` over SAI `hints.list` (04 §11.03.17), and the
//! settings that turn each kind on or off.

use super::{initialize, notify, open, request, shut_down, start};
use crate::lsp::position::Encoding;
use crate::lsp::Server;
use crate::test_support::TempProject;
use lsp_server::{Message, Request, RequestId};
use serde_json::{json, Value};

const CODE: &str = "let main(): i64 {
  let total = 1 + 2;
  let xs: Vec<i64> = Vec.new();
  let doubled = xs |> map(move $, (v) => v * 2) |> sum;
  return doubled + total;
}
";

fn hints(server: &mut Server, uri: &str, id: i32) -> Vec<Value> {
    let response = server.request(Request::new(
        RequestId::from(id),
        "textDocument/inlayHint".to_owned(),
        json!({
            "textDocument": { "uri": uri },
            "range": { "start": { "line": 0, "character": 0 },
                       "end": { "line": 6, "character": 0 } }
        }),
    ));
    response
        .response_result
        .ok()
        .and_then(|result| result.as_array().cloned())
        .unwrap_or_default()
}

fn configure(server: &mut Server, settings: Value) {
    server.notification(&lsp_server::Notification::new(
        "workspace/didChangeConfiguration".to_owned(),
        json!({ "settings": { "struck": { "inlayHints": settings } } }),
    ));
}

#[test]
fn accepts_the_inlay_hint_capability() {
    let (client, handle) = start();
    let reply = initialize(&client, json!({}));
    assert_eq!(
        reply["result"]["capabilities"]["inlayHintProvider"],
        json!(true),
        "{reply}"
    );
    shut_down(client, handle);
}

// 04 §11.03.17: a type hint after each name with no written type, at the
// end of the name; chain hints are off by default.
#[test]
fn accepts_type_hints_after_each_unannotated_let() {
    let project = TempProject::with_source("lsp-inlay-types", CODE);
    let uri = super::main_uri(&project);
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, CODE);
    let hints = hints(&mut server, &uri, 50);
    let placed: Vec<(Value, Value, Value)> = hints
        .iter()
        .map(|hint| {
            (
                hint["position"].clone(),
                hint["label"].clone(),
                hint["kind"].clone(),
            )
        })
        .collect();
    assert_eq!(
        placed,
        vec![
            (
                json!({ "line": 1, "character": 11 }),
                json!(": i64"),
                json!(1)
            ),
            (
                json!({ "line": 3, "character": 13 }),
                json!(": i64"),
                json!(1)
            ),
            (
                json!({ "line": 3, "character": 36 }),
                json!(": i64"),
                json!(1)
            ),
        ],
        "{hints:?}"
    );
}

#[test]
fn accepts_types_off_and_chains_on_without_a_restart() {
    let project = TempProject::with_source("lsp-inlay-settings", CODE);
    let uri = super::main_uri(&project);
    let mut server = Server::new(Encoding::Utf16);
    open(&mut server, &uri, CODE);
    configure(&mut server, json!({ "types": false }));
    assert!(server.hints_changed, "a change asks for a refresh");
    let hints_now = hints(&mut server, &uri, 51);
    assert!(hints_now.is_empty(), "{hints_now:?}");
    configure(&mut server, json!({ "chains": true }));
    let chains = hints(&mut server, &uri, 52);
    assert!(
        chains.len() == 1
            && chains[0]["label"] == "fused"
            && chains[0]["paddingLeft"] == json!(true)
            && chains[0]["tooltip"]
                .as_str()
                .is_some_and(|text| !text.is_empty()),
        "{chains:?}"
    );
}

// The settings the client sends at start, and a refresh asked of a
// client that supports it when they change.
#[test]
fn accepts_initial_settings_and_a_refresh_after_a_change() {
    let (client, handle) = start();
    request(
        &client,
        1,
        "initialize",
        json!({
            "capabilities": { "workspace": { "inlayHint": { "refreshSupport": true } } },
            "initializationOptions": { "inlayHints": { "types": false } }
        }),
    );
    notify(&client, "initialized", json!({}));
    notify(
        &client,
        "workspace/didChangeConfiguration",
        json!({ "settings": { "struck": { "inlayHints": { "types": true } } } }),
    );
    let refresh = loop {
        match client.receiver.recv() {
            Ok(Message::Request(request)) => break request,
            Ok(_) => continue,
            Err(error) => panic!("no refresh: {error}"),
        }
    };
    assert_eq!(refresh.method, "workspace/inlayHint/refresh");
    shut_down(client, handle);
}
