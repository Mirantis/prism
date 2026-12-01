use crate::bindings::prism::extension::types::{Error, ErrorCode};

impl Error {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// A failure of the host's connection to a remote service.
pub(crate) fn unavailable(message: String) -> Error {
    Error::new(ErrorCode::Unavailable, message)
}

/// The value of the environment variable `name`. Prism passes only the
/// variables that the extension's details list.
pub fn require_env(name: &str) -> Result<String, Error> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| Error::new(ErrorCode::Unavailable, format!("{name} is not set")))
}
