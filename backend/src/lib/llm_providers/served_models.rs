//! Startup model-list probes shared by the providers whose model ids the operator
//! chooses (`GET {base_url}/models`).

use std::sync::LazyLock;
use std::time::Duration;

use serde_json::{Value, json};

/// How long startup probes wait for the server's model list.
pub const PROBE_TIMEOUT_MS: u64 = 10_000;
/// How many served model ids a startup warning names.
pub const LISTED_MODELS: usize = 50;

/// Shared HTTP client for provider startup probes (ignores proxy env vars).
static PROBE_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("the provider probe client builds")
});

pub fn probe_client() -> &'static reqwest::Client {
    &PROBE_CLIENT
}

/// `GET {base_url}/models`: the ids of the models the server exposes.
pub async fn read_served_models(
    base_url: &str,
    api_key: Option<&str>,
) -> anyhow::Result<Vec<String>> {
    let mut req = PROBE_CLIENT
        .get(format!("{base_url}/models"))
        .timeout(Duration::from_millis(PROBE_TIMEOUT_MS));
    if let Some(key) = api_key {
        req = req.header("x-api-key", key);
    }
    served_model_ids(req).await
}

/// Sends `request`, a `GET …/models`, and reads the ids of the models it lists.
pub async fn served_model_ids(request: reqwest::RequestBuilder) -> anyhow::Result<Vec<String>> {
    Ok(served_model_entries(request)
        .await?
        .iter()
        .filter_map(|model| model.get("id").and_then(Value::as_str))
        .map(str::to_string)
        .collect())
}

/// Sends `request`, a `GET …/models`, and returns the entries of its `data` array.
pub async fn served_model_entries(request: reqwest::RequestBuilder) -> anyhow::Result<Vec<Value>> {
    let response = request.send().await?;
    if !response.status().is_success() {
        anyhow::bail!("GET /models answered {}", response.status().as_u16());
    }
    let mut body: Value = response.json().await?;
    match body.get_mut("data").map(Value::take) {
        Some(Value::Array(data)) => Ok(data),
        _ => anyhow::bail!("GET /models response has no data array"),
    }
}

/// Warning fields and messages for each configured model the server does not
/// serve, in the order of `checks`. Models for which `is_exempt(served, model)`
/// returns `true` produce no warning.
pub fn unserved_model_warnings(
    served: &[String],
    checks: &[(&'static str, String)],
    vendor_label: &str,
    is_exempt: impl Fn(&[String], &str) -> bool,
) -> Vec<(Value, String)> {
    checks
        .iter()
        .filter(|(_, model)| !is_exempt(served, model) && !served.contains(model))
        .map(|(variable, model)| {
            (
                json!({
                    "variable": variable,
                    "model": model,
                    "served": &served[..served.len().min(LISTED_MODELS)],
                    "servedCount": served.len(),
                }),
                format!(
                    "[Startup] {vendor_label} does not serve {model}; set {variable} to one of the models it serves"
                ),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn serve_once(
        status: &str,
        body: &'static str,
    ) -> (String, tokio::task::JoinHandle<String>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!(
            "http://127.0.0.1:{}/v1",
            listener.local_addr().unwrap().port()
        );
        let status = status.to_string();
        let handle = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") {
                socket.read_exact(&mut byte).await.unwrap();
                head.push(byte[0]);
            }
            let response = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
            String::from_utf8_lossy(&head).to_string()
        });
        (base_url, handle)
    }

    #[tokio::test]
    async fn reads_served_models_with_optional_api_key() {
        let (base_url, server) = serve_once(
            "200 OK",
            r#"{"object":"list","data":[{"id":"model-a"},{"id":"model-b"}]}"#,
        )
        .await;
        let served = read_served_models(&base_url, None).await.unwrap();
        assert_eq!(served, ["model-a", "model-b"]);
        let head = server.await.unwrap();
        assert!(head.starts_with("GET /v1/models HTTP/1.1"), "{head}");
        assert!(!head.to_lowercase().contains("\r\nx-api-key:"), "{head}");

        let (base_url, server) =
            serve_once("200 OK", r#"{"object":"list","data":[{"id":"model-a"}]}"#).await;
        let served = read_served_models(&base_url, Some("secret")).await.unwrap();
        assert_eq!(served, ["model-a"]);
        let head = server.await.unwrap();
        assert!(
            head.to_lowercase().contains("\r\nx-api-key: secret\r\n"),
            "{head}"
        );
    }

    #[tokio::test]
    async fn errors_on_non_success_status_or_missing_data_array() {
        let (base_url, _server) = serve_once("401 Unauthorized", r#"{"error":"auth"}"#).await;
        let err = read_served_models(&base_url, Some("key"))
            .await
            .unwrap_err();
        assert_eq!(err.to_string(), "GET /models answered 401");

        let (base_url, _server) = serve_once("200 OK", r#"{"models":[]}"#).await;
        let err = read_served_models(&base_url, None).await.unwrap_err();
        assert_eq!(err.to_string(), "GET /models response has no data array");
    }

    #[test]
    fn formats_warnings_with_vendor_label_exemption_and_list_cap() {
        let ids: Vec<String> = (0..80).map(|i| format!("model-{i}")).collect();
        let checks = vec![
            ("VAR_A", "missing".to_string()),
            ("VAR_B", "exempt".to_string()),
        ];
        let warnings =
            unserved_model_warnings(&ids, &checks, "example-server", |_, m| m == "exempt");
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].0["variable"], "VAR_A");
        assert_eq!(warnings[0].0["served"], json!(ids[..LISTED_MODELS]));
        assert_eq!(warnings[0].0["servedCount"], 80);
        assert_eq!(
            warnings[0].1,
            "[Startup] example-server does not serve missing; set VAR_A to one of the models it serves"
        );
    }
}
