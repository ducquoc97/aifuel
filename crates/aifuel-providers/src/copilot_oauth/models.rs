//! `GET {api_base}/models` against the Copilot API: a free metadata
//! listing that sends no prompt and consumes no premium requests.

use super::{ADAPTER, RELOGIN_HINT};
use crate::oauth::http as oauth_http;
use aifuel_core::RunCancellationToken;
use serde_json::Value;

/// The account's Copilot model listing as returned by the API. The call
/// reuses the adapter's token flow (managed grant, then the Copilot CLI
/// and editor-plugin stores). `Err` is a diagnostic safe to show: it never
/// carries token material.
pub async fn list_models() -> Result<Value, String> {
    let adapter = &ADAPTER;
    let oauth_token = adapter.oauth_token().map_err(|error| error.to_string())?;
    let client = adapter.client().map_err(|error| error.to_string())?;
    let cancellation = RunCancellationToken::new();
    let session = adapter
        .session(client, &oauth_token, None, &cancellation)
        .await
        .map_err(|error| error.to_string())?;
    let headers = super::CopilotOAuthAdapter::chat_headers(&session.bearer)
        .map_err(|error| error.to_string())?;
    let url = format!("{}/models", session.api_base.trim_end_matches('/'));
    let response = oauth_http::send(
        client.get(&url).headers(headers).send(),
        None,
        &cancellation,
    )
    .await
    .map_err(|error| error.to_string())?;
    let status = response.status();
    if matches!(status.as_u16(), 401 | 403) {
        return Err(format!("HTTP {status} - {RELOGIN_HINT}"));
    }
    if !status.is_success() {
        return Err(format!(
            "the Copilot models endpoint answered HTTP {status}"
        ));
    }
    response
        .json::<Value>()
        .await
        .map_err(|error| format!("the Copilot models response is not JSON: {error}"))
}
