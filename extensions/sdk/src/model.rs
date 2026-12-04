//! The agent's model. Prism records and prices each call as the agent's
//! spend. Only an extension that declares `model = true` in
//! [`export!`](crate::export) may call it.

use crate::Error;
use crate::bindings::prism::extension::model;

pub use model::{Message, Request, Role};

/// Sends `request` to the model and returns the reply's text.
pub fn complete(request: &Request) -> Result<String, Error> {
    model::complete(request)
}
