//! Each extension's key-value store (`extension_store_entries`).

use anyhow::bail;
use diesel::prelude::*;
use diesel::sql_types::Binary;

use crate::db::models::NewExtensionStoreEntry;
use crate::db::schema::extension_store_entries::dsl as kv;
use crate::db::sql_types::DbDateTime;

pub const MAX_KEY_BYTES: usize = 512;
pub const MAX_VALUE_BYTES: usize = 1024 * 1024;
/// The most one extension may keep, keys and values together.
pub const MAX_STORE_BYTES: i64 = 16 * 1024 * 1024;

diesel::define_sql_function! {
    /// SQLite's `length` of a blob: its size in bytes.
    #[sql_name = "length"]
    fn blob_length(value: Binary) -> BigInt;
}

pub async fn get(extension_id: &str, key: &str) -> anyhow::Result<Option<Vec<u8>>> {
    let (extension_id, key) = (extension_id.to_string(), key.to_string());
    crate::db::read(move |conn| {
        Ok(kv::extension_store_entries
            .filter(kv::extension_id.eq(&extension_id).and(kv::key.eq(&key)))
            .select(kv::value)
            .first(conn)
            .optional()?)
    })
    .await
}

pub async fn set(extension_id: &str, key: &str, value: Vec<u8>) -> anyhow::Result<()> {
    if key.len() > MAX_KEY_BYTES {
        bail!("the key is longer than {MAX_KEY_BYTES} bytes");
    }
    if value.len() > MAX_VALUE_BYTES {
        bail!("the value is larger than {MAX_VALUE_BYTES} bytes");
    }
    let (extension_id, key) = (extension_id.to_string(), key.to_string());
    crate::db::run(move |conn| {
        conn.transaction(|conn| {
            let others: Vec<(String, i64)> = kv::extension_store_entries
                .filter(kv::extension_id.eq(&extension_id).and(kv::key.ne(&key)))
                .select((kv::key, blob_length(kv::value)))
                .load(conn)?;
            let used: i64 = others
                .iter()
                .map(|(key, value)| key.len() as i64 + value)
                .sum();
            if used + (key.len() + value.len()) as i64 > MAX_STORE_BYTES {
                bail!("the store is over its {MAX_STORE_BYTES}-byte limit");
            }
            let now = DbDateTime::now();
            diesel::insert_into(kv::extension_store_entries)
                .values(NewExtensionStoreEntry {
                    extension_id,
                    key,
                    value: value.clone(),
                    updated_at: now,
                })
                .on_conflict((kv::extension_id, kv::key))
                .do_update()
                .set((kv::value.eq(value), kv::updated_at.eq(now)))
                .execute(conn)?;
            Ok(())
        })
    })
    .await
}

pub async fn delete(extension_id: &str, key: &str) -> anyhow::Result<()> {
    let (extension_id, key) = (extension_id.to_string(), key.to_string());
    crate::db::run(move |conn| {
        diesel::delete(
            kv::extension_store_entries
                .filter(kv::extension_id.eq(&extension_id).and(kv::key.eq(&key))),
        )
        .execute(conn)?;
        Ok(())
    })
    .await
}

/// The keys that start with `prefix`, in byte order.
pub async fn keys(extension_id: &str, prefix: &str) -> anyhow::Result<Vec<String>> {
    let (extension_id, prefix) = (extension_id.to_string(), prefix.to_string());
    let all: Vec<String> = crate::db::read(move |conn| {
        Ok(kv::extension_store_entries
            .filter(kv::extension_id.eq(&extension_id))
            .select(kv::key)
            .order(kv::key.asc())
            .load(conn)?)
    })
    .await?;
    Ok(all
        .into_iter()
        .filter(|key| key.starts_with(&prefix))
        .collect())
}

/// Removes every key of an extension.
pub async fn clear(extension_id: &str) -> anyhow::Result<()> {
    let extension_id = extension_id.to_string();
    crate::db::run(move |conn| {
        diesel::delete(kv::extension_store_entries.filter(kv::extension_id.eq(&extension_id)))
            .execute(conn)?;
        Ok(())
    })
    .await
}
