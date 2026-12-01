//! Outbound HTTP for extensions: only to the hosts an extension declares, and
//! never following a redirect, so a redirect cannot leave that list. A host the
//! extension names itself must resolve to public addresses only; a host taken from
//! an operator's `$NAME` URL may be private, which is how a local model is reached.

use std::pin::Pin;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use anyhow::{Context, bail};
use bytes::Bytes;
use futures::{Stream, StreamExt};

use crate::lib::public_url::{PublicResolver, assert_public_literal};

/// A request with no time limit of its own gets this one, and no request gets more. A
/// streamed model call can run for minutes.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(600);

/// For a host from an operator's `$NAME` URL.
static OPERATOR_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(30))
        .build()
        .expect("the extension HTTP client builds")
});

/// For every other host: each DNS answer must be public, as `get_public_dispatcher`
/// checks them.
static PUBLIC_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(30))
        .dns_resolver(Arc::new(PublicResolver))
        .no_proxy()
        .build()
        .expect("the extension HTTP client builds")
});

/// The hosts one extension may call, with each `$NAME` resolved from the
/// environment the extension was loaded with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostAllowlist {
    exact: Vec<String>,
    /// `*.example.com` as `.example.com`.
    suffixes: Vec<String>,
    /// The hosts of the `$NAME` URLs.
    operator: Vec<String>,
}

/// Where a request to an allowed host may connect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// A host from an operator's `$NAME` URL: any address.
    Operator,
    /// A host the extension names: public addresses only.
    Public,
}

impl HostAllowlist {
    /// `env` holds the declared variables that are set. A `$NAME` whose variable is
    /// unset or holds no URL adds no host.
    pub fn resolve(hosts: &[String], env: &[(String, String)]) -> Self {
        let mut list = Self::default();
        for host in hosts {
            if let Some(name) = host.strip_prefix('$') {
                let value = env
                    .iter()
                    .find(|(key, _)| key == name)
                    .map(|(_, value)| value);
                if let Some(host) = value
                    .and_then(|url| url::Url::parse(url).ok())
                    .and_then(|url| url.host_str().map(str::to_lowercase))
                {
                    list.operator.push(host);
                }
                continue;
            }
            match host.strip_prefix('*') {
                Some(suffix) => list.suffixes.push(suffix.to_lowercase()),
                None => list.exact.push(host.to_lowercase()),
            }
        }
        list
    }

    /// Where `url` may connect, or why it may not. A literal address outside the
    /// public internet is refused unless an operator's URL named it.
    pub fn check(&self, url: &url::Url) -> anyhow::Result<Reach> {
        let host = url.host_str().map(str::to_lowercase).unwrap_or_default();
        if self.operator.contains(&host) {
            return Ok(Reach::Operator);
        }
        let listed = self.exact.contains(&host)
            || self
                .suffixes
                .iter()
                .any(|suffix| host.ends_with(suffix.as_str()));
        if !listed {
            bail!("the extension may not call {host}: the host is not in its hosts list");
        }
        assert_public_literal(&host).map_err(|_| {
            anyhow::anyhow!("the extension may not call {host}: the address is not public")
        })?;
        Ok(Reach::Public)
    }
}

/// A response whose body is read in chunks. It is the `http.response` resource.
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    body: Pin<Box<dyn Stream<Item = reqwest::Result<Bytes>> + Send>>,
}

impl HttpResponse {
    /// The next chunk, or `None` at the end of the body.
    pub async fn read(&mut self) -> anyhow::Result<Option<Vec<u8>>> {
        match self.body.next().await {
            Some(chunk) => Ok(Some(
                chunk.context("reading the response body failed")?.to_vec(),
            )),
            None => Ok(None),
        }
    }
}

pub struct OutboundRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub timeout_ms: Option<u32>,
}

/// Sends `request` when `allowlist` allows its host, and returns once the headers
/// arrive.
pub async fn send(
    allowlist: &HostAllowlist,
    request: OutboundRequest,
) -> anyhow::Result<HttpResponse> {
    let url =
        url::Url::parse(&request.url).with_context(|| format!("`{}` is not a URL", request.url))?;
    if !matches!(url.scheme(), "http" | "https") {
        bail!("`{}` is not an http or https URL", request.url);
    }
    let client = match allowlist.check(&url)? {
        Reach::Operator => &*OPERATOR_CLIENT,
        Reach::Public => &*PUBLIC_CLIENT,
    };
    let method = reqwest::Method::from_bytes(request.method.to_uppercase().as_bytes())
        .with_context(|| format!("`{}` is not an HTTP method", request.method))?;
    let timeout = request
        .timeout_ms
        .map(|ms| Duration::from_millis(ms.into()).min(DEFAULT_TIMEOUT))
        .unwrap_or(DEFAULT_TIMEOUT);
    let mut builder = client.request(method, url).timeout(timeout);
    for (name, value) in request.headers {
        builder = builder.header(name, value);
    }
    if let Some(body) = request.body {
        builder = builder.body(body);
    }
    let response = builder.send().await.context("the request failed")?;
    let headers = response
        .headers()
        .iter()
        .map(|(name, value)| {
            (
                name.to_string(),
                String::from_utf8_lossy(value.as_bytes()).into_owned(),
            )
        })
        .collect();
    Ok(HttpResponse {
        status: response.status().as_u16(),
        headers,
        body: Box::pin(response.bytes_stream()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allowlist(hosts: &[&str], env: &[(&str, &str)]) -> HostAllowlist {
        let hosts: Vec<String> = hosts.iter().map(|h| h.to_string()).collect();
        let env: Vec<(String, String)> = env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        HostAllowlist::resolve(&hosts, &env)
    }

    fn allows(list: &HostAllowlist, url: &str) -> bool {
        list.check(&url::Url::parse(url).unwrap()).is_ok()
    }

    #[test]
    fn allows_a_listed_host_and_a_wildcard_subdomain() {
        let list = allowlist(&["api.example.com", "*.example.org"], &[]);
        assert!(allows(&list, "https://api.example.com/v1"));
        assert!(allows(&list, "https://eu.example.org/v1"));
        assert!(!allows(&list, "https://example.org/v1"));
        assert!(!allows(&list, "https://evil.example.com.attacker.net/"));
    }

    #[test]
    fn resolves_a_host_from_the_url_in_a_variable() {
        let list = allowlist(&["$BASE_URL"], &[("BASE_URL", "http://127.0.0.1:8080/v1")]);
        assert_eq!(
            list.check(&url::Url::parse("http://127.0.0.1:8080/v1/chat/completions").unwrap())
                .unwrap(),
            Reach::Operator
        );
        assert!(!allows(&list, "https://api.openai.com/v1"));
    }

    #[test]
    fn refuses_a_private_literal_the_extension_names() {
        let list = allowlist(&["169.254.169.254", "localhost", "127.0.0.1"], &[]);
        let err = list
            .check(&url::Url::parse("http://169.254.169.254/latest").unwrap())
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            "the extension may not call 169.254.169.254: the address is not public"
        );
        assert!(!allows(&list, "http://127.0.0.1:3003/agents/extensions"));
        assert_eq!(
            list.check(&url::Url::parse("http://localhost:3003/").unwrap())
                .unwrap(),
            Reach::Public
        );
    }

    #[tokio::test]
    async fn refuses_a_listed_name_that_resolves_to_a_private_address() {
        let request = OutboundRequest {
            method: "GET".into(),
            url: "http://localhost:9/".into(),
            headers: vec![],
            body: None,
            timeout_ms: None,
        };
        let err = send(&allowlist(&["localhost"], &[]), request)
            .await
            .err()
            .unwrap();
        assert!(
            format!("{err:#}").contains("is not a public address"),
            "{err:#}"
        );
    }

    #[test]
    fn an_unset_variable_adds_no_host() {
        let list = allowlist(&["$BASE_URL"], &[]);
        assert_eq!(list, HostAllowlist::default());
    }

    #[tokio::test]
    async fn refuses_a_host_outside_the_list_before_connecting() {
        let request = OutboundRequest {
            method: "GET".into(),
            url: "https://api.example.com/".into(),
            headers: vec![],
            body: None,
            timeout_ms: None,
        };
        let err = send(&HostAllowlist::default(), request)
            .await
            .err()
            .unwrap();
        assert_eq!(
            err.to_string(),
            "the extension may not call api.example.com: the host is not in its hosts list"
        );
    }
}
