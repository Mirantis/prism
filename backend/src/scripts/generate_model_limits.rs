//! generate-model-limits: regenerate `src/lib/model_limits.generated.json`, the bundled
//! model catalog, from the models.dev registry (`MODELS_DEV_URL`, else
//! `https://models.dev/api.json`).
//!
//! The runtime needs each model's input-context window to show how much context a
//! conversation has used, and each model's prices to estimate what the agent spends.
//! No provider it talks to reports the window, so models.dev is the source and this
//! command vendors it: the committed
//! JSON is the floor that needs no network. Entries stay provider-scoped and keyed by
//! exact model ID, because regions diverge in the registry.
//!
//! The filter is the runtime's own `reshape_registry`, so it cannot drift between
//! build time and boot time. Only the error policy differs: this command fails on
//! shape drift and leaves the committed JSON untouched, where the runtime degrades
//! to the floor. A model the registry no longer lists keeps its committed entry, the
//! rule `install_remote_catalog` applies at boot, so a regeneration only adds and
//! updates. The registry data is MIT licensed by models.dev and recorded in
//! `THIRD_PARTY_NOTICES`; a regeneration keeps that entry.
//!
//! Run `npm run generate:model-limits` from the repository root, then commit the diff.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, bail};
use serde_json::Value;

use crate::lib::model_catalog::{
    ModelCatalog, REGISTRY_PROVIDERS, bundled_model_catalog, reshape_registry,
};

const DEFAULT_SOURCE: &str = "https://models.dev/api.json";

/// Where the bundled catalog lives in the source tree this binary was built from.
fn output_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/lib/model_limits.generated.json")
}

/// The catalog for `registry` over `committed`, sorted by model ID for a stable diff.
/// The registry wins per entry, and an entry only `committed` has stays. Fails when
/// a configured provider is missing or yields no usable model.
pub fn snapshot(registry: &Value, committed: &ModelCatalog) -> anyhow::Result<ModelCatalog> {
    for (registry_id, _) in REGISTRY_PROVIDERS {
        if registry
            .get(registry_id)
            .and_then(|p| p.get("models"))
            .is_none()
        {
            bail!("models.dev has no \"{registry_id}\" provider — did the registry shape change?");
        }
    }
    let reshaped = reshape_registry(registry).unwrap_or_default();
    let mut out = ModelCatalog::new();
    for (registry_id, provider) in REGISTRY_PROVIDERS {
        let Some(models) = reshaped.get(provider) else {
            bail!("no usable models found under \"{registry_id}\"");
        };
        let mut models = models.clone();
        for (id, entry) in committed.get(provider).into_iter().flatten() {
            models.entry(id.clone()).or_insert_with(|| entry.clone());
        }
        models.sort_keys();
        out.insert(provider.to_string(), models);
    }
    Ok(out)
}

pub async fn main() -> i32 {
    match run().await {
        Ok(()) => 0,
        Err(err) => {
            eprintln!("{err:#}");
            1
        }
    }
}

async fn run() -> anyhow::Result<()> {
    // `off` stops the runtime's own fetch, not this command's.
    let source = std::env::var("MODELS_DEV_URL")
        .ok()
        .map(|url| url.trim().to_string())
        .filter(|url| !url.is_empty() && !url.eq_ignore_ascii_case("off"))
        .unwrap_or_else(|| DEFAULT_SOURCE.to_string());
    let response = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()?
        .get(&source)
        .send()
        .await
        .with_context(|| format!("could not fetch {source}"))?;
    let status = response.status();
    if !status.is_success() {
        bail!("{source} returned {status}");
    }
    let registry: Value = response.json().await?;
    let snapshot = snapshot(&registry, &bundled_model_catalog())?;

    let out = output_path();
    std::fs::write(
        &out,
        format!("{}\n", serde_json::to_string_pretty(&snapshot)?),
    )
    .with_context(|| format!("could not write {}", out.display()))?;
    let counts = snapshot
        .iter()
        .map(|(provider, models)| format!("{provider}={}", models.len()))
        .collect::<Vec<_>>()
        .join(" ");
    println!("wrote {} ({counts})", out.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A catalog price written back in the registry's field names.
    fn registry_cost(price: &crate::lib::model_catalog::ModelPrice) -> Value {
        let mut cost = serde_json::json!({ "input": price.input, "output": price.output });
        for (name, value) in [
            ("cache_read", price.cache_read),
            ("cache_write", price.cache_write),
            ("input_audio", price.input_audio),
            ("output_audio", price.output_audio),
        ] {
            if let Some(value) = value {
                cost[name] = serde_json::json!(value);
            }
        }
        if let Some(tiers) = &price.tiers {
            cost["tiers"] = tiers
                .iter()
                .map(|tier| {
                    let mut entry = serde_json::json!({
                        "input": tier.input,
                        "output": tier.output,
                        "tier": { "type": "context", "size": tier.above },
                    });
                    if let Some(read) = tier.cache_read {
                        entry["cache_read"] = serde_json::json!(read);
                    }
                    if let Some(write) = tier.cache_write {
                        entry["cache_write"] = serde_json::json!(write);
                    }
                    entry
                })
                .collect();
        }
        cost
    }

    #[test]
    fn fails_when_a_provider_is_missing() {
        let err = snapshot(&serde_json::json!({}), &ModelCatalog::new()).unwrap_err();
        assert!(err.to_string().contains("models.dev has no"));
    }

    /// `catalog` written back in the registry's shape.
    fn registry_of(catalog: &ModelCatalog) -> Value {
        let mut registry = serde_json::Map::new();
        for (registry_id, provider) in REGISTRY_PROVIDERS {
            let models: serde_json::Map<String, Value> = catalog[provider]
                .iter()
                .map(|(id, entry)| {
                    let mut model = serde_json::json!({ "limit": { "context": entry.context, "output": entry.output } });
                    if let Some(price) = &entry.cost {
                        model["cost"] = registry_cost(price);
                    }
                    (id.clone(), model)
                })
                .collect();
            registry.insert(
                registry_id.to_string(),
                serde_json::json!({ "models": models }),
            );
        }
        Value::Object(registry)
    }

    #[test]
    fn regenerates_the_bundled_catalog_from_itself() {
        let bundled = bundled_model_catalog();
        let regenerated = snapshot(&registry_of(&bundled), &ModelCatalog::new()).unwrap();
        for (_, provider) in REGISTRY_PROVIDERS {
            let mut expected = bundled[provider].clone();
            expected.sort_keys();
            assert_eq!(regenerated[provider], expected);
        }
    }

    #[test]
    fn keeps_committed_entries_the_registry_no_longer_lists() {
        let committed = (*bundled_model_catalog()).clone();
        let mut listed = committed.clone();
        let mut dropped = Vec::new();
        for (_, provider) in REGISTRY_PROVIDERS {
            let models = listed.get_mut(provider).unwrap();
            dropped.push((provider, models.shift_remove_index(0).unwrap()));
            models[0].context += 1;
        }

        let regenerated = snapshot(&registry_of(&listed), &committed).unwrap();

        for (provider, (id, entry)) in dropped {
            assert_eq!(regenerated[provider][&id], entry);
            let (updated, update) = listed[provider].get_index(0).unwrap();
            assert_eq!(regenerated[provider][updated], *update);
            assert_eq!(regenerated[provider].len(), committed[provider].len());
        }
    }
}
