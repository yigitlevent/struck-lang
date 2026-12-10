use super::*;
use serde_json::json;
use std::io::Cursor;

#[test]
fn accepts_requests_and_keeps_notifications_silent() {
    let sai = Sai::new(std::env::current_dir().unwrap());
    let input = concat!(
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"sai.initialize\",\"params\":{\"supported_schema_versions\":[\"1.0.0\"]}}\n",
        "{\"jsonrpc\":\"2.0\",\"method\":\"unknown\",\"params\":{}}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":\"bad\",\"method\":\"unknown\",\"params\":{}}\n"
    );
    let mut output = Vec::new();
    serve(Cursor::new(input), &mut output, &sai).unwrap();
    let lines = String::from_utf8(output).unwrap();
    let responses = lines
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(responses.len(), 2);
    assert_eq!(responses[0]["id"], 1);
    assert_eq!(responses[0]["result"]["schema_version"], "1.0.0");
    assert_eq!(responses[1]["error"]["code"], -32601);
    assert_eq!(responses[1]["id"], "bad");
}

#[test]
fn rejects_bad_json_bad_requests_and_invalid_parameters() {
    let sai = Sai::new(std::env::current_dir().unwrap());
    let input = concat!(
        "{broken\n",
        "{\"jsonrpc\":\"1.0\",\"id\":2,\"method\":\"sai.initialize\",\"params\":{}}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"sai.initialize\",\"params\":{\"supported_schema_versions\":[],\"unknown\":true}}\n"
    );
    let mut output = Vec::new();
    serve(Cursor::new(input), &mut output, &sai).unwrap();
    let responses = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(responses[0]["error"]["code"], -32700);
    assert_eq!(responses[1]["error"]["code"], -32600);
    assert_eq!(responses[2]["error"]["code"], -32602);
}

#[test]
fn accepts_batches_and_answers_nothing_to_a_batch_of_notifications() {
    let sai = Sai::new(std::env::current_dir().unwrap());
    let batch = json!([
        {
            "jsonrpc": "2.0",
            "id": "init",
            "method": "sai.initialize",
            "params": { "supported_schema_versions": ["1.0.0"] }
        },
        { "jsonrpc": "2.0", "method": "unknown", "params": {} }
    ]);
    let response = handle_message(batch, &sai).unwrap();
    assert_eq!(response.as_array().unwrap().len(), 1);
    assert!(handle_message(
        json!([{ "jsonrpc": "2.0", "method": "unknown", "params": {} }]),
        &sai
    )
    .is_none());
    assert!(handle_message(json!([]), &sai).is_some());
}
