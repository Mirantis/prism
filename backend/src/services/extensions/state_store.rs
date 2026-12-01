//! Each extension's enabled state, the access its owner approved, and its install
//! time (`extensions`).

use diesel::prelude::*;

use crate::db::models::{Extension, NewExtension};
use crate::db::schema::extensions::dsl as ext;
use crate::db::sql_types::DbDateTime;

pub async fn all() -> anyhow::Result<Vec<Extension>> {
    crate::db::read(|conn| {
        Ok(ext::extensions
            .select(Extension::as_select())
            .order(ext::id.asc())
            .load(conn)?)
    })
    .await
}

/// Records an install: enabled with `access` approved. The install time is the first
/// install's.
pub async fn record_install(id: &str, access: String) -> anyhow::Result<Extension> {
    write(id, Some(access), true).await
}

/// Enables the extension with `access` approved, or disables it when `access` is
/// `None`. A development extension gets a row with no install time.
pub async fn set_enabled(id: &str, access: Option<String>) -> anyhow::Result<Extension> {
    write(id, access, false).await
}

/// Writes the row: enabled when `access` is set, and installed now when `install`.
async fn write(id: &str, access: Option<String>, install: bool) -> anyhow::Result<Extension> {
    let id = id.to_string();
    let enabled = access.is_some();
    crate::db::run(move |conn| {
        let now = DbDateTime::now();
        let installed_at = install.then_some(now);
        diesel::insert_into(ext::extensions)
            .values(NewExtension {
                id: id.clone(),
                enabled,
                approved_access: access.clone(),
                installed_at,
                updated_at: now,
            })
            .on_conflict(ext::id)
            .do_update()
            .set((
                ext::enabled.eq(enabled),
                ext::approved_access.eq(access),
                ext::updated_at.eq(now),
            ))
            .execute(conn)?;
        if install {
            diesel::update(
                ext::extensions
                    .find(&id)
                    .filter(ext::installed_at.is_null()),
            )
            .set(ext::installed_at.eq(installed_at))
            .execute(conn)?;
        }
        Ok(ext::extensions
            .find(&id)
            .select(Extension::as_select())
            .first(conn)?)
    })
    .await
}

pub async fn remove(id: &str) -> anyhow::Result<()> {
    let id = id.to_string();
    crate::db::run(move |conn| {
        diesel::delete(ext::extensions.find(&id)).execute(conn)?;
        Ok(())
    })
    .await
}
