//! Which conversations are groups', in memory, for the code that cannot wait for the
//! database: the event stream names the group of each event, and leaves a group's events
//! out for a client that did not ask for groups.

use std::collections::HashMap;
use std::sync::LazyLock;

use parking_lot::RwLock;

/// How the external thread id of every group's conversation starts.
pub const GROUP_THREAD_PREFIX: &str = "group:";

/// [`GROUP_THREAD_PREFIX`] as a `LIKE` pattern.
pub const GROUP_THREAD_PATTERN: &str = "group:%";

struct GroupThread {
    group_id: String,
    /// The agent is in the group.
    active: bool,
}

/// Every group conversation this process has seen, by thread id. The conversation of a
/// deleted group stays, since the end of its last turn is still a group's event.
static GROUP_THREADS: LazyLock<RwLock<HashMap<String, GroupThread>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

/// The external thread id, and the channel id, of the conversation of `group_id`.
pub fn group_thread_key(group_id: &str) -> String {
    format!("{GROUP_THREAD_PREFIX}{group_id}")
}

/// Record that `thread_id` holds the conversation of `group_id`, and whether the agent is
/// in that group.
pub fn record(thread_id: &str, group_id: &str, active: bool) {
    GROUP_THREADS.write().insert(
        thread_id.to_string(),
        GroupThread {
            group_id: group_id.to_string(),
            active,
        },
    );
}

/// The group whose conversation `thread_id` holds, also once the agent has left it.
pub fn group_of(thread_id: &str) -> Option<String> {
    GROUP_THREADS
        .read()
        .get(thread_id)
        .map(|thread| thread.group_id.clone())
}

/// Whether `thread_id` holds a group's conversation.
pub fn is_group_thread(thread_id: &str) -> bool {
    GROUP_THREADS.read().contains_key(thread_id)
}

/// The group whose conversation `thread_id` holds, while the agent is in it.
pub fn active_group(thread_id: &str) -> Option<String> {
    GROUP_THREADS
        .read()
        .get(thread_id)
        .filter(|thread| thread.active)
        .map(|thread| thread.group_id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_a_removed_group_as_a_group_without_the_agent() {
        record("thread-registry", "g-registry", true);
        assert!(is_group_thread("thread-registry"));
        assert_eq!(
            active_group("thread-registry").as_deref(),
            Some("g-registry")
        );
        record("thread-registry", "g-registry", false);
        assert!(is_group_thread("thread-registry"));
        assert_eq!(active_group("thread-registry"), None);
        assert_eq!(group_of("thread-registry").as_deref(), Some("g-registry"));
        assert_eq!(group_of("another-thread"), None);
        assert!(!is_group_thread("another-thread"));
    }
}
