//! An embedding provider over the OpenAI Embeddings API, at any base URL.

use prism_extension::embeddings::{EmbedRequest, EmbedResponse, Provider};
use prism_extension::http::Request;
use prism_extension::{Error, Extension, require_env};
use serde::Deserialize;
use serde_json::json;

const PROVIDER: &str = "openai-compatible-embeddings";
const DEFAULT_MODEL: &str = "text-embedding-3-small";
/// The vector size that Prism stores.
const DIMENSIONS: u32 = 1024;

#[derive(Deserialize)]
struct Embeddings {
    data: Vec<Embedding>,
    usage: Option<Usage>,
}

#[derive(Deserialize)]
struct Embedding {
    index: usize,
    embedding: Vec<f32>,
}

#[derive(Deserialize)]
struct Usage {
    prompt_tokens: u32,
}

struct OpenAiEmbeddings;

impl Extension for OpenAiEmbeddings {
    fn embedding_providers() -> Vec<Provider> {
        let model = model();
        vec![Provider {
            name: PROVIDER.into(),
            models: vec![model.clone()],
            default_model: model,
        }]
    }

    fn embed(request: EmbedRequest) -> Result<EmbedResponse, Error> {
        let base_url = require_env("OPENAI_COMPATIBLE_BASE_URL")?;
        let mut http = Request::post(format!("{}/embeddings", base_url.trim_end_matches('/')));
        if let Ok(key) = std::env::var("OPENAI_COMPATIBLE_API_KEY") {
            http = http.bearer(&key);
        }
        let body = json!({
            "model": request.model,
            "input": request.inputs,
            "dimensions": DIMENSIONS,
            "encoding_format": "float",
        });
        let mut response: Embeddings = http.json(&body).send()?.error_for_status()?.json()?;
        response.data.sort_by_key(|item| item.index);
        Ok(EmbedResponse {
            vectors: response
                .data
                .into_iter()
                .map(|item| item.embedding)
                .collect(),
            input_tokens: response.usage.map_or(0, |usage| usage.prompt_tokens),
        })
    }
}

fn model() -> String {
    std::env::var("OPENAI_COMPATIBLE_EMBEDDING_MODEL").unwrap_or_else(|_| DEFAULT_MODEL.into())
}

prism_extension::export!(
    OpenAiEmbeddings,
    name = "OpenAI-compatible embeddings",
    hosts = ["$OPENAI_COMPATIBLE_BASE_URL"],
    env = [
        "OPENAI_COMPATIBLE_BASE_URL",
        "OPENAI_COMPATIBLE_API_KEY",
        "OPENAI_COMPATIBLE_EMBEDDING_MODEL",
    ],
);
