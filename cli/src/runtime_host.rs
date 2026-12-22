//! Whether the runtime runs on this machine, from the host name `GET /agents/me`
//! reports. A runtime with another host name is taken as one that cannot see this
//! machine's folders, so a conversation started from here records none. A container has
//! its own host name unless it shares the host's (Docker's `--network host`): that one
//! reads as local, and the runtime serves the missing folder from its own workspace.

use serde_json::Value;

/// Whether the runtime that answered `GET /agents/me` with `me` runs on this machine.
/// A runtime that reports no host name, because it predates the field or could not
/// read the name, is taken as local.
pub fn is_this_machine(me: &Value) -> bool {
    let Some(runtime_host) = me.get("hostName").and_then(Value::as_str) else {
        return true;
    };
    hostname::get().is_ok_and(|local| local == runtime_host)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn this_host() -> String {
        hostname::get().unwrap().to_string_lossy().into_owned()
    }

    #[test]
    fn a_runtime_with_this_host_name_is_on_this_machine() {
        assert!(is_this_machine(&json!({ "hostName": this_host() })));
    }

    #[test]
    fn a_runtime_with_another_host_name_is_elsewhere() {
        assert!(!is_this_machine(
            &json!({ "hostName": format!("{}-sandbox", this_host()) })
        ));
    }

    #[test]
    fn a_runtime_without_a_host_name_is_taken_as_local() {
        assert!(is_this_machine(&json!({ "threadMode": "multi" })));
    }
}
