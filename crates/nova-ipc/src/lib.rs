use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const PROTOCOL_VERSION: &str = "1.0";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    pub id: String,
    pub version: String,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Response {
    pub id: String,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorBody>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorBody {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub event: String,
    pub version: String,
    pub payload: Value,
}

impl Response {
    pub fn ok(id: impl Into<String>, result: Value) -> Self {
        Self { id: id.into(), ok: true, result: Some(result), error: None }
    }

    pub fn err(id: impl Into<String>, code: impl Into<String>, message: impl Into<String>, details: Option<Value>) -> Self {
        Self {
            id: id.into(),
            ok: false,
            result: None,
            error: Some(ErrorBody { code: code.into(), message: message.into(), details }),
        }
    }
}

impl Event {
    pub fn new(name: impl Into<String>, payload: Value) -> Self {
        Self { event: name.into(), version: PROTOCOL_VERSION.to_string(), payload }
    }
}

pub fn parse_request(line: &str) -> Result<Request, ErrorBody> {
    serde_json::from_str::<Request>(line).map_err(|e| ErrorBody {
        code: "INVALID_REQUEST".to_string(),
        message: format!("Invalid JSON request: {e}"),
        details: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_request() {
        let req = parse_request(r#"{"id":"1","version":"1.0","method":"core.ping","params":{}}"#).unwrap();
        assert_eq!(req.method, "core.ping");
        assert_eq!(req.id, "1");
    }

    #[test]
    fn builds_error_response() {
        let res = Response::err("1", "BAD", "nope", None);
        assert!(!res.ok);
        assert_eq!(res.error.unwrap().code, "BAD");
    }

    #[test]
    fn serializes_ok_response() {
        let res = Response::ok("1", json!({"pong": true}));
        let s = serde_json::to_string(&res).unwrap();
        assert!(s.contains("\"ok\":true"));
        assert!(s.contains("pong"));
    }
}
