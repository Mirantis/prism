//! Whether the runtime runs on this machine, from the host name `GET /agents/me`
//! reports. A runtime on another host, a container on this machine included, cannot
//! see this machine's folders, so a conversation started from here records none.

use serde_json::Value;

/// Whether the runtime that answered `GET /agents/me` with `me` runs on this machine.
/// A runtime that reports no host name predates the field and is taken as local,
/// since it serves a missing folder from its own workspace.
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
