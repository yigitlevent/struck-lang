use crate::sai::{Sai, SaiCallError};
use serde_json::Value;

use super::responses::*;

pub fn handle_message(message: Value, sai: &Sai) -> Option<Value> {
    if let Value::Array(requests) = message {
        if requests.is_empty() {
            return Some(invalid_request());
        }
        let responses: Vec<Value> = requests
            .into_iter()
            .filter_map(|request| handle_request(request, sai))
            .collect();
        return (!responses.is_empty()).then_some(Value::Array(responses));
    }
    handle_request(message, sai)
}

pub fn handle_request(request: Value, sai: &Sai) -> Option<Value> {
    let Some(object) = request.as_object() else {
        return Some(invalid_request());
    };
    let id = object.get("id").cloned();
    let notification = !object.contains_key("id");
    let valid_id = id
        .as_ref()
        .map(|value| {
            value.is_null()
                || value.is_string()
                || value.is_number()
                    && value
                        .as_number()
                        .is_some_and(|number| !number.is_f64() || number.as_f64().is_some())
        })
        .unwrap_or(true);
    if object.get("jsonrpc").and_then(Value::as_str) != Some(JSONRPC_VERSION)
        || !object.get("method").is_some_and(Value::is_string)
        || !valid_id
    {
        return Some(invalid_request());
    }
    let params = match object.get("params") {
        None => Value::Object(Default::default()),
        Some(Value::Object(params)) => Value::Object(params.clone()),
        Some(_) => {
            return (!notification)
                .then(|| invalid_params(id, "SAI parameters must be a named object".to_string()))
        }
    };
    let method = object
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let response = match sai.dispatch(method, params) {
        Ok(result) => success_response(id.clone().unwrap_or(Value::Null), result),
        Err(SaiCallError::MethodNotFound) => method_not_found(id),
        Err(SaiCallError::InvalidParams(message)) => invalid_params(id, message),
        Err(SaiCallError::Operation(error)) => sai_error(id, &error),
        Err(SaiCallError::Internal(message)) => internal_error(id, message),
    };
    (!notification).then_some(response)
}
