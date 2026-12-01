//! An extension's embedding provider behind the runtime's `EmbeddingProvider` seam.

use std::sync::Arc;

use anyhow::{anyhow, bail};
use async_trait::async_trait;

use super::engine;
use super::extension_service::{EXTENSION_SERVICE, report_failure};
use super::host::{embeddings, provider_error};
use crate::ai::{
    EmbeddingModel, EmbeddingModelUsage, EmbeddingModelV4CallOptions, EmbeddingModelV4Result,
};
use crate::lib::embedding_providers::embedding_provider::{
    EMBEDDING_DIMENSIONS, EmbeddingProvider,
};
use crate::lib::llm_providers::llm_provider::provider_options;

pub fn create_extension_embedding_provider(name: &str) -> EmbeddingProvider {
    let name = name.to_string();
    EmbeddingProvider {
        model: Arc::new(move |model_id: &str| -> Arc<dyn EmbeddingModel> {
            Arc::new(ExtensionEmbeddingModel {
                provider_name: name.clone(),
                provider_id: format!("extension.{name}"),
                model_id: model_id.to_string(),
            })
        }),
        provider_options: provider_options(serde_json::json!({})),
    }
}

struct ExtensionEmbeddingModel {
    provider_name: String,
    provider_id: String,
    model_id: String,
}

#[async_trait]
impl EmbeddingModel for ExtensionEmbeddingModel {
    fn provider(&self) -> &str {
        &self.provider_id
    }

    fn model_id(&self) -> &str {
        &self.model_id
    }

    async fn do_embed(
        &self,
        options: EmbeddingModelV4CallOptions,
    ) -> anyhow::Result<EmbeddingModelV4Result> {
        let Some((extension, _)) = EXTENSION_SERVICE.embedding_provider(&self.provider_name) else {
            bail!(
                "EMBEDDING_PROVIDER names `extension:{}`, and no enabled extension provides it",
                self.provider_name
            );
        };
        let request = embeddings::EmbedRequest {
            provider: self.provider_name.clone(),
            model: self.model_id.clone(),
            inputs: options.values,
        };
        let mut instance = extension.instantiate().await?;
        let result = engine::within(
            engine::CALL_DEADLINE,
            instance
                .bindings
                .prism_extension_embeddings()
                .call_embed(&mut instance.store, &request),
        )
        .await;
        let response = match result {
            Ok(Ok(response)) => response,
            Ok(Err(err)) => return Err(provider_error("embedding", &self.provider_name, err)),
            Err(err) => {
                report_failure(&extension.details, engine::failure_kind(&err));
                return Err(instance.describe(err));
            }
        };
        if response.vectors.len() != request.inputs.len() {
            return Err(anyhow!(
                "the extension returned {} vectors for {} inputs",
                response.vectors.len(),
                request.inputs.len()
            ));
        }
        if let Some(vector) = response
            .vectors
            .iter()
            .find(|v| v.len() != EMBEDDING_DIMENSIONS)
        {
            bail!(
                "the extension returned a vector of {} values; Prism needs {EMBEDDING_DIMENSIONS}",
                vector.len()
            );
        }
        Ok(EmbeddingModelV4Result {
            embeddings: response
                .vectors
                .into_iter()
                .map(|v| v.into_iter().map(f64::from).collect())
                .collect(),
            usage: Some(EmbeddingModelUsage {
                tokens: f64::from(response.input_tokens),
            }),
            ..EmbeddingModelV4Result::default()
        })
    }
}
