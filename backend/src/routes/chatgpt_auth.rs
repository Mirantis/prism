//! Sign in with ChatGPT routes:
//!
//!   GET  /agents/chatgpt-auth/status   — `{ enabled, signedIn, email, expiresAt, signInPending }`
//!   POST /agents/chatgpt-auth/start    — `{ authorizeUrl }`
//!   GET  /auth/callback                — the OAuth 2.0 PKCE browser callback
//!   POST /agents/chatgpt-auth/complete — `{ callbackUrl }`, the callback address pasted by hand
//!   POST /agents/chatgpt-auth/sign-out — clears the stored tokens and ends pending sign-in attempts
//!
//! OpenAI accepts only `http://127.0.0.1:<port>/auth/callback` as the redirect URI, on any
//! port (https://developers.openai.com/siwc/token-sharing-open-source/sign-in). The callback
//! reaches the runtime when the browser runs on the runtime's host. Otherwise the page does
//! not load, and the user pastes its address into `complete`.

use axum::Router;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::json;

use crate::config::CONFIG;
use crate::lib::log_redaction::err_json;
use crate::services::chatgpt_auth_service::{
    CHATGPT_AUTH_SERVICE, ChatGptAuthError, ChatGptAuthStatus, ChatGptCallbackParams,
};
use crate::support::http::{JsonBody, QueryParams, error_json};
use crate::{log_error, log_warn};

const CALLBACK_PATH: &str = "/auth/callback";

pub fn router() -> Router {
    Router::new()
        .route("/agents/chatgpt-auth/status", get(status))
        .route("/agents/chatgpt-auth/start", post(start))
        .route(CALLBACK_PATH, get(callback))
        .route("/agents/chatgpt-auth/complete", post(complete))
        .route("/agents/chatgpt-auth/sign-out", post(sign_out))
}

fn callback_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}{CALLBACK_PATH}")
}

fn callback_params(text: impl Fn(&str) -> Option<String>) -> ChatGptCallbackParams {
    ChatGptCallbackParams {
        code: text("code"),
        state: text("state"),
        client_id: text("client_id"),
        error: text("error"),
        error_description: text("error_description"),
    }
}

/// The callback parameters in an address the user copied from the browser. An address
/// with neither `code` nor `error`, such as the authorize link, gives none, so the pending
/// attempt stays open for the right address.
fn pasted_callback_params(callback_url: &str) -> Option<ChatGptCallbackParams> {
    let url = url::Url::parse(callback_url.trim()).ok()?;
    let params = callback_params(|key| {
        url.query_pairs()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.into_owned())
    });
    (params.code.is_some() || params.error.is_some()).then_some(params)
}

fn auth_failure(err: &anyhow::Error, via: &str) -> (u16, String) {
    let (code, message) = match err.downcast_ref::<ChatGptAuthError>() {
        Some(auth) => (auth.status_code, auth.message.clone()),
        None => (500, "Sign in with ChatGPT failed. Try again.".to_string()),
    };
    log_warn!(
        json!({ "err": err_json(err), "statusCode": code, "via": via }),
        "[ChatGptAuth] Callback failed"
    );
    (code, message)
}

fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn callback_page(status: StatusCode, title: &str, message: &str, ok: bool) -> Response {
    let accent = if ok { "#15803d" } else { "#b91c1c" };
    let title = escape_html(title);
    let message = escape_html(message);
    let page = format!(
        r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>{title}</title>
  <style>
    body {{ font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif; max-width: 30rem; margin: 4rem auto; padding: 0 1.25rem; color: #111827; line-height: 1.5; }}
    h1 {{ font-size: 1.25rem; color: {accent}; margin-bottom: 0.5rem; }}
    p {{ color: #374151; }}
  </style>
</head>
<body>
  <h1>{title}</h1>
  <p>{message}</p>
</body>
</html>"#
    );
    let mut response = (status, page).into_response();
    let headers = response.headers_mut();
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert("x-frame-options", HeaderValue::from_static("DENY"));
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    response
}

async fn status() -> Response {
    crate::support::http::json(200, CHATGPT_AUTH_SERVICE.status())
}

async fn start() -> Response {
    match CHATGPT_AUTH_SERVICE
        .start_sign_in(&callback_url(CONFIG.port))
        .await
    {
        Ok(authorize_url) => {
            crate::support::http::json(201, json!({ "authorizeUrl": authorize_url }))
        }
        Err(err) => {
            log_error!(
                json!({ "err": err_json(&err) }),
                "[ChatGptAuth] Failed to start sign-in"
            );
            error_json(500, "Could not start Sign in with ChatGPT.")
        }
    }
}

async fn callback(query: QueryParams) -> Response {
    let params = callback_params(|key| query.str(key).map(str::to_string));
    match CHATGPT_AUTH_SERVICE.handle_callback(params).await {
        Ok(status) => callback_page(
            StatusCode::OK,
            "Signed in to ChatGPT",
            &signed_in_message(&status),
            true,
        ),
        Err(err) => {
            let (code, message) = auth_failure(&err, "callback");
            let status = StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            callback_page(status, "ChatGPT sign-in failed", &message, false)
        }
    }
}

fn signed_in_message(status: &ChatGptAuthStatus) -> String {
    let who = status
        .email
        .as_ref()
        .map(|email| format!(" as {email}"))
        .unwrap_or_default();
    format!("Prism is now connected{who}. You can close this tab.")
}

async fn complete(body: JsonBody) -> Response {
    let pasted = body.field("callbackUrl").and_then(|v| v.as_str());
    let Some(params) = pasted.and_then(pasted_callback_params) else {
        return error_json(400, "Paste the full address of the page after sign-in.");
    };
    match CHATGPT_AUTH_SERVICE.handle_callback(params).await {
        Ok(status) => crate::support::http::json(200, status),
        Err(err) => {
            let (code, message) = auth_failure(&err, "paste");
            error_json(code, message)
        }
    }
}

async fn sign_out() -> Response {
    match CHATGPT_AUTH_SERVICE.sign_out().await {
        Ok(status) => crate::support::http::json(200, status),
        Err(err) => {
            log_error!(
                json!({ "err": err_json(&err) }),
                "[ChatGptAuth] Sign-out failed"
            );
            error_json(500, "Sign-out failed. Try again.")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirects_to_the_loopback_callback_on_the_runtime_port() {
        assert_eq!(callback_url(3003), "http://127.0.0.1:3003/auth/callback");
    }

    #[test]
    fn reads_the_callback_parameters_from_a_pasted_address() {
        let params = pasted_callback_params(
            " http://127.0.0.1:3003/auth/callback?code=c%2B1&state=s1&client_id=oaiapp_x ",
        )
        .unwrap();
        assert_eq!(params.code.as_deref(), Some("c+1"));
        assert_eq!(params.state.as_deref(), Some("s1"));
        assert_eq!(params.client_id.as_deref(), Some("oaiapp_x"));
        assert_eq!(params.error, None);
        assert!(pasted_callback_params("code=c1&state=s1").is_none());
        assert!(
            pasted_callback_params("https://auth.openai.com/api/accounts/authorize?state=s1")
                .is_none()
        );
        let refused = pasted_callback_params(
            "http://127.0.0.1:3003/auth/callback?error=access_denied&state=s1",
        )
        .unwrap();
        assert_eq!(refused.error.as_deref(), Some("access_denied"));
    }

    #[test]
    fn escapes_the_page_text() {
        assert_eq!(
            escape_html(r#"<a href="x">&'"#),
            "&lt;a href=&quot;x&quot;&gt;&amp;&#39;"
        );
    }
}
