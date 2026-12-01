//! The extension's own key-value store. Prism keeps it in its database, and
//! it survives a restart.

use crate::bindings::prism::extension::store;

/// The value of `key`, or none.
pub fn get(key: &str) -> Option<Vec<u8>> {
    store::get(key)
}

/// Sets `key` to `value`. Fails when the store is over its size limit.
pub fn set(key: &str, value: &[u8]) -> Result<(), String> {
    store::set(key, value)
}

/// Removes `key`.
pub fn delete(key: &str) {
    store::delete(key);
}

/// The keys that start with `prefix`, in byte order.
pub fn keys(prefix: &str) -> Vec<String> {
    store::keys(prefix)
}
