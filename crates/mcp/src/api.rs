//! HTTP client for the Open HRMS API. Every request carries the token this server was
//! started with, so the API applies that user's permissions and audits the change.
use std::time::Duration;

use reqwest::Method;
use serde_json::Value;

/// Calls `/api/v1` on one HRMS server with one bearer token.
pub struct ApiClient {
    http: reqwest::Client,
    base: String,
    token: String,
}

impl ApiClient {
    /// `api_url` is the server root, e.g. `http://127.0.0.1:7400`. Requests bypass
    /// proxy settings, because the HRMS server is a local or LAN service.
    pub fn new(api_url: &str, token: &str) -> anyhow::Result<Self> {
        let http = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(30))
            .build()?;
        Ok(Self {
            http,
            base: format!("{}/api/v1", api_url.trim_end_matches('/')),
            token: token.to_string(),
        })
    }

    /// Sends one request. `path` is relative to `/api/v1`. Returns the parsed JSON body
    /// on 2xx, or a readable error (status, message and field errors) otherwise.
    pub async fn send(
        &self,
        method: Method,
        path: &str,
        query: &[(String, String)],
        body: Option<&Value>,
    ) -> Result<(u16, Value), String> {
        let url = format!("{}{}", self.base, path);
        let mut req = self.http.request(method, &url).bearer_auth(&self.token);
        if !query.is_empty() {
            req = req.query(query);
        }
        if let Some(body) = body {
            req = req.json(body);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| format!("could not reach the HRMS API at {}: {e}", self.base))?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| format!("could not read the HRMS API response: {e}"))?;
        let parsed = if text.trim().is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).unwrap_or(Value::String(text))
        };
        if status.is_success() {
            Ok((status.as_u16(), parsed))
        } else {
            Err(describe_error(status.as_u16(), &parsed))
        }
    }
}

/// Formats an API error body (`{"error": {code, message, fields}}`) as text for the agent.
pub fn describe_error(status: u16, body: &Value) -> String {
    let Some(error) = body.get("error") else {
        return match body {
            Value::String(s) => format!("HTTP {status}: {s}"),
            Value::Null => format!("HTTP {status}"),
            other => format!("HTTP {status}: {other}"),
        };
    };
    let code = error.get("code").and_then(Value::as_str).unwrap_or("error");
    let message = error
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("request failed");
    let mut out = format!("HTTP {status} {code}: {message}");
    if let Some(fields) = error.get("fields").and_then(Value::as_array) {
        for f in fields {
            let field = f.get("field").and_then(Value::as_str).unwrap_or("?");
            let detail = f
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("invalid");
            out.push_str("\n- ");
            out.push_str(field);
            out.push_str(": ");
            out.push_str(detail);
        }
    }
    out
}
