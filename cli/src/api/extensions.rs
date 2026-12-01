//! The runtime's extension endpoints: the installed extensions and the slash
//! commands they provide.

use reqwest::Method;
use serde_json::{Value, json};

use super::{
    ApiClient, ApiError, ApiResult, boolean, encode_component, list_of, opt_s, s, strings,
};

/// An installed extension, as `GET /agents/extensions` lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct ExtensionSummary {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: Option<String>,
    pub author: String,
    pub license: String,
    pub source: Option<String>,
    /// The hosts the extension may send HTTP requests to.
    pub hosts: Vec<String>,
    /// Each environment variable the extension reads, and whether it is set.
    pub env: Vec<(String, bool)>,
    /// A fingerprint of `hosts` and `env`. An enable request sends it back, and the
    /// runtime refuses it when the extension declares other access by then.
    pub access: String,
    pub enabled: bool,
    /// Loaded from the development directory, which the runtime reloads on change.
    pub development: bool,
    /// `loaded`, `disabled` or `failed`.
    pub status: String,
    pub error: Option<String>,
    pub commands: Vec<String>,
    pub llm_providers: Vec<String>,
    pub embedding_providers: Vec<String>,
    pub realtime_providers: Vec<String>,
}

impl ExtensionSummary {
    fn parse(v: &Value) -> ExtensionSummary {
        let names = |key: &str| list_of(v.get(key).unwrap_or(&Value::Null), |p| s(p, "name"));
        ExtensionSummary {
            id: s(v, "id"),
            name: s(v, "name"),
            version: s(v, "version"),
            description: opt_s(v, "description"),
            author: s(v, "author"),
            license: s(v, "license"),
            source: opt_s(v, "source"),
            hosts: strings(v, "hosts"),
            env: list_of(v.get("env").unwrap_or(&Value::Null), |e| {
                (s(e, "name"), boolean(e, "set"))
            }),
            access: s(v, "access"),
            enabled: boolean(v, "enabled"),
            development: boolean(v, "development"),
            status: s(v, "status"),
            error: opt_s(v, "error"),
            commands: names("commands"),
            llm_providers: names("llmProviders"),
            embedding_providers: names("embeddingProviders"),
            realtime_providers: names("realtimeProviders"),
        }
    }

    /// The status, with `dev` added for a development extension.
    pub fn status_label(&self) -> String {
        if self.development {
            format!("{} (dev)", self.status)
        } else {
            self.status.clone()
        }
    }

    /// The hosts and environment variables the extension may use, one line each,
    /// as `hosts: api.example.com` and `env: KEY (not set)`. No line when it uses none.
    pub fn access_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if !self.hosts.is_empty() {
            lines.push(format!("hosts: {}", self.hosts.join(", ")));
        }
        if !self.env.is_empty() {
            let env: Vec<String> = self
                .env
                .iter()
                .map(|(name, set)| format!("{name} ({})", if *set { "set" } else { "not set" }))
                .collect();
            lines.push(format!("env: {}", env.join(", ")));
        }
        lines
    }

    /// What the extension adds, as `/hello, /hello-agent; llm: openai-compatible`.
    pub fn provides(&self) -> String {
        let mut parts = Vec::new();
        if !self.commands.is_empty() {
            let commands: Vec<String> = self.commands.iter().map(|c| format!("/{c}")).collect();
            parts.push(commands.join(", "));
        }
        let providers = [
            ("llm", &self.llm_providers),
            ("embeddings", &self.embedding_providers),
            ("realtime", &self.realtime_providers),
        ];
        for (kind, names) in providers {
            if !names.is_empty() {
                parts.push(format!("{kind}: {}", names.join(", ")));
            }
        }
        parts.join("; ")
    }
}

/// A slash command of a loaded, enabled extension.
#[derive(Clone, Debug, PartialEq)]
pub struct ExtensionCommand {
    /// The name without the slash.
    pub name: String,
    pub description: String,
    pub argument_hint: Option<String>,
}

/// What running an extension command did.
#[derive(Clone, Debug, PartialEq)]
pub enum CommandRun {
    /// Text for the user, which the model does not see.
    Reply(String),
    /// The runtime started a turn, which streams over the chat socket.
    Prompt,
}

impl ApiClient {
    pub async fn list_extensions(&self) -> ApiResult<Vec<ExtensionSummary>> {
        self.get_list("/agents/extensions", ExtensionSummary::parse)
            .await
    }

    /// Install a `.wasm` extension, or update the installed one with the same id.
    pub async fn install_extension(&self, wasm: Vec<u8>) -> ApiResult<ExtensionSummary> {
        let res = self
            .http
            .post(format!("{}/agents/extensions", self.base))
            .header(reqwest::header::CONTENT_TYPE, "application/wasm")
            .body(wasm)
            .send()
            .await
            .map_err(|e| ApiError::local(super::network_message(&e)))?;
        Ok(ExtensionSummary::parse(&super::handle(res).await?))
    }

    /// Enable `id` with the access the owner saw: the `access` of its summary. The
    /// runtime answers 409 when the extension declares other access now.
    pub async fn enable_extension(&self, id: &str, access: &str) -> ApiResult<ExtensionSummary> {
        self.extension_action(id, "enable", Some(json!({ "access": access })))
            .await
    }

    pub async fn disable_extension(&self, id: &str) -> ApiResult<ExtensionSummary> {
        self.extension_action(id, "disable", None).await
    }

    async fn extension_action(
        &self,
        id: &str,
        action: &str,
        body: Option<Value>,
    ) -> ApiResult<ExtensionSummary> {
        let path = format!("/agents/extensions/{}/{action}", encode_component(id));
        let body = self.request(Method::POST, &path, body).await?;
        Ok(ExtensionSummary::parse(&body))
    }

    pub async fn uninstall_extension(&self, id: &str) -> ApiResult<()> {
        self.delete(&format!("/agents/extensions/{}", encode_component(id)))
            .await
    }

    pub async fn list_extension_commands(&self) -> ApiResult<Vec<ExtensionCommand>> {
        self.get_list("/agents/extensions/commands", |v| ExtensionCommand {
            name: s(v, "name"),
            description: s(v, "description"),
            argument_hint: opt_s(v, "argumentHint"),
        })
        .await
    }

    /// Run an extension command in `thread_id`, or in the latest thread when it is `None`.
    pub async fn run_extension_command(
        &self,
        name: &str,
        arguments: &str,
        thread_id: Option<&str>,
    ) -> ApiResult<CommandRun> {
        let path = format!("/agents/extensions/commands/{}/run", encode_component(name));
        let body = self
            .request(
                Method::POST,
                &path,
                Some(json!({ "arguments": arguments, "threadId": thread_id })),
            )
            .await?;
        Ok(match s(&body, "kind").as_str() {
            "reply" => CommandRun::Reply(s(&body, "text")),
            _ => CommandRun::Prompt,
        })
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::sync::oneshot;

    use super::*;

    /// A runtime that answers one request with `status` and `body`, and reports
    /// the request's head and body.
    async fn runtime(
        status: &'static str,
        body: &'static str,
    ) -> (ApiClient, oneshot::Receiver<(String, Vec<u8>)>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = oneshot::channel();
        tokio::spawn(async move {
            let (mut tcp, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut chunk = [0u8; 4096];
            let (head, body_start) = loop {
                let n = tcp.read(&mut chunk).await.unwrap();
                request.extend_from_slice(&chunk[..n]);
                if let Some(at) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                    break (String::from_utf8_lossy(&request[..at]).to_string(), at + 4);
                }
            };
            let length = head
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|v| v.trim().parse::<usize>().unwrap())
                })
                .unwrap_or(0);
            while request.len() < body_start + length {
                let n = tcp.read(&mut chunk).await.unwrap();
                request.extend_from_slice(&chunk[..n]);
            }
            let answer = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            tcp.write_all(answer.as_bytes()).await.unwrap();
            let _ = tx.send((head, request[body_start..].to_vec()));
        });
        (ApiClient::new(&url), rx)
    }

    const SUMMARY: &str = r#"{"id":"hello-command","name":"Hello command","version":"0.1.0",
        "description":null,"author":"A","license":"MIT","source":null,
        "hosts":["api.example.com"],"env":[{"name":"KEY","set":false}],"access":"a1b2","enabled":true,"development":false,"status":"loaded","error":null,
        "commands":[{"name":"hello","description":"Greets","argumentHint":"<name>"}],
        "llmProviders":[],"embeddingProviders":[{"name":"emb","models":["m"],"selected":false}],
        "realtimeProviders":[{"name":"voice","models":["v"],"selected":true}]}"#;

    #[tokio::test]
    async fn installs_the_raw_bytes_as_wasm() {
        let (api, request) = runtime("201 Created", SUMMARY).await;
        let installed = api
            .install_extension(b"\0asm-bytes".to_vec())
            .await
            .unwrap();
        let (head, body) = request.await.unwrap();
        assert!(
            head.starts_with("POST /agents/extensions HTTP/1.1"),
            "{head}"
        );
        assert!(
            head.to_ascii_lowercase()
                .contains("content-type: application/wasm"),
            "{head}"
        );
        assert_eq!(body, b"\0asm-bytes");
        assert_eq!(installed.id, "hello-command");
        assert_eq!(
            installed.provides(),
            "/hello; embeddings: emb; realtime: voice"
        );
        assert_eq!(installed.env, vec![("KEY".to_string(), false)]);
        assert_eq!(installed.access, "a1b2");
        assert_eq!(
            installed.access_lines(),
            vec!["hosts: api.example.com", "env: KEY (not set)"]
        );
    }

    #[tokio::test]
    async fn enables_with_the_access_the_owner_saw() {
        let (api, request) = runtime("200 OK", SUMMARY).await;
        api.enable_extension("hello-command", "a1b2").await.unwrap();
        let (head, body) = request.await.unwrap();
        assert!(
            head.starts_with("POST /agents/extensions/hello-command/enable "),
            "{head}"
        );
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body, json!({ "access": "a1b2" }));
    }

    #[tokio::test]
    async fn runs_a_command_in_the_thread() {
        let (api, request) = runtime("200 OK", r#"{"kind":"reply","text":"Hello, Ada!"}"#).await;
        let run = api
            .run_extension_command("hello", "Ada", Some("t-1"))
            .await
            .unwrap();
        assert_eq!(run, CommandRun::Reply("Hello, Ada!".into()));
        let (head, body) = request.await.unwrap();
        assert!(
            head.starts_with("POST /agents/extensions/commands/hello/run "),
            "{head}"
        );
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body, json!({ "arguments": "Ada", "threadId": "t-1" }));
    }

    #[tokio::test]
    async fn a_prompt_command_has_nothing_to_show() {
        let (api, _request) =
            runtime("202 Accepted", r#"{"kind":"prompt","threadId":"t-1"}"#).await;
        let run = api.run_extension_command("hello-agent", "hi", None).await;
        assert_eq!(run.unwrap(), CommandRun::Prompt);
    }

    #[tokio::test]
    async fn a_failed_command_reports_the_runtime_message() {
        let (api, _request) = runtime(
            "422 Unprocessable Entity",
            r#"{"error":"The service is down."}"#,
        )
        .await;
        let err = api
            .run_extension_command("hello", "", None)
            .await
            .unwrap_err();
        assert_eq!(err.message, "The service is down.");
        assert_eq!(err.status, Some(422));
    }
}
