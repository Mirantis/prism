//! The bytes of an extension to install: a local `.wasm` file, or an https URL
//! that this machine downloads.

use std::path::Path;
use std::time::Duration;

use crate::attachments::expand_path;

/// The runtime's limit for an extension file, mirrored for the local check.
const MAX_EXTENSION_BYTES: u64 = 64 * 1024 * 1024;

/// The longest a download may take.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);

/// Where the extension comes from.
#[derive(Debug, PartialEq, Eq)]
pub enum Source {
    Url(String),
    File(String),
}

/// Read a source as the user typed it. An `http://` URL is refused, since its bytes can be changed in transit.
pub fn parse_source(source: &str) -> Result<Source, String> {
    let source = source.trim();
    if source.is_empty() {
        return Err("Name a .wasm file or an https URL.".into());
    }
    let lower = source.to_ascii_lowercase();
    if lower.starts_with("http://") {
        return Err("Use an https URL. An http URL is refused.".into());
    }
    if lower.starts_with("https://") {
        return Ok(Source::Url(source.to_string()));
    }
    Ok(Source::File(expand_path(source)))
}

pub async fn read_extension(source: &str) -> Result<Vec<u8>, String> {
    match parse_source(source)? {
        Source::Url(url) => download(&url).await,
        Source::File(path) => read_file(Path::new(&path)).await,
    }
}

fn too_large() -> String {
    format!(
        "The extension is larger than {} MiB.",
        MAX_EXTENSION_BYTES / 1024 / 1024
    )
}

async fn read_file(path: &Path) -> Result<Vec<u8>, String> {
    let shown = path.display();
    let meta = tokio::fs::metadata(path)
        .await
        .map_err(|_| format!("File not found: {shown}"))?;
    if meta.is_dir() {
        return Err(format!("{shown} is a directory. Name a .wasm file."));
    }
    if meta.len() > MAX_EXTENSION_BYTES {
        return Err(too_large());
    }
    tokio::fs::read(path)
        .await
        .map_err(|e| format!("Could not read {shown}: {e}"))
}

async fn download(url: &str) -> Result<Vec<u8>, String> {
    let failed = |e: reqwest::Error| format!("Could not download {url}: {e}");
    // https only, a redirect included, for the reason `parse_source` refuses http.
    let client = crate::tls::http_client_builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(30))
        .timeout(DOWNLOAD_TIMEOUT)
        .build()
        .map_err(failed)?;
    let mut res = client.get(url).send().await.map_err(failed)?;
    if !res.status().is_success() {
        return Err(format!(
            "Could not download {url}: HTTP {}",
            res.status().as_u16()
        ));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(failed)? {
        bytes.extend_from_slice(&chunk);
        if bytes.len() as u64 > MAX_EXTENSION_BYTES {
            return Err(too_large());
        }
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_http_and_keeps_https() {
        assert!(parse_source("http://example.com/x.wasm").is_err());
        assert!(parse_source("HTTP://example.com/x.wasm").is_err());
        assert_eq!(
            parse_source(" https://example.com/x.wasm "),
            Ok(Source::Url("https://example.com/x.wasm".into()))
        );
        assert_eq!(
            parse_source("target/hello.wasm"),
            Ok(Source::File("target/hello.wasm".into()))
        );
        assert!(parse_source("  ").is_err());
    }

    #[tokio::test]
    async fn a_missing_file_says_so() {
        let err = read_extension("/no/such/file.wasm").await.unwrap_err();
        assert_eq!(err, "File not found: /no/such/file.wasm");
    }

    #[tokio::test]
    async fn reads_a_local_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.wasm");
        std::fs::write(&path, b"\0asm").unwrap();
        let bytes = read_extension(path.to_str().unwrap()).await.unwrap();
        assert_eq!(bytes, b"\0asm");
    }
}
