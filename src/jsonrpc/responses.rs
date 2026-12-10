use crate::sai::SaiError;
use serde_json::{json, Value};

pub(crate) const JSONRPC_VERSION: &str = "2.0";

fn error_response(id: Option<Value>, code: i64, message: &str, data: Option<Value>) -> Value {
    let mut error = serde_json::Map::new();
    error.insert("code".to_owned(), json!(code));
    error.insert("message".to_owned(), json!(message));
    if let Some(data) = data {
        error.insert("data".to_owned(), data);
    }
    json!({
        "jsonrpc": JSONRPC_VERSION,
        "id": id.unwrap_or(Value::Null),
        "error": Value::Object(error)
    })
}

pub fn success_response(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": JSONRPC_VERSION, "id": id, "result": result })
}

pub fn sai_error(id: Option<Value>, error: &SaiError) -> Value {
    error_response(
        id,
        -32000,
        "SAI operation failed",
        Some(json!({
            "sai_code": error.sai_code,
            "details": error.details
        })),
    )
}

pub fn method_not_found(id: Option<Value>) -> Value {
    error_response(id, -32601, "Method not found", None)
}

pub fn invalid_params(id: Option<Value>, message: String) -> Value {
    error_response(
        id,
        -32602,
        "Invalid params",
        Some(json!({ "message": message })),
    )
}

pub fn internal_error(id: Option<Value>, message: String) -> Value {
    error_response(
        id,
        -32603,
        "Internal error",
        Some(json!({ "message": message })),
    )
}

pub fn parse_error() -> Value {
    error_response(None, -32700, "Parse error", None)
}

pub fn invalid_request() -> Value {
    error_response(None, -32600, "Invalid Request", None)
}
