//! Event Stream Service
//!
//! Owns the numbered stream of chat events that every connected client reads,
//! and the window of recent events a reconnecting client can have again.
//!
//! A client on a phone loses its socket every time the screen locks, and a reply
//! published in that gap used to reach nobody. So every event gets the next
//! `seq`, is kept for a while, and a client that comes back names the last `seq`
//! it saw and is sent the rest. When the gap is no longer covered the client is
//! told so, and reads history over REST instead — it is never silently behind.
//!
//! `stream_id` names this process. Numbers from a previous process mean nothing
//! here, so a client that brings one after a restart is told to reload.
//!
//! The window is memory, bounded by a count and a byte budget. The runtime is one
//! process per agent, so memory is where the rest of its coordination lives too.
//!
//! There are two views of the stream. A client that asked for groups reads every
//! event, and any other client reads the ones that are not a group's. Each view has
//! numbers without gaps and a stream id of its own, since a client takes a skipped
//! number for a lost event, and a cursor of one view means nothing in the other.
//!
//! Every event of a group's conversation names the group as `groupId`, which `publish`
//! fills in. An event without it is never a group's.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};

use parking_lot::{Mutex, ReentrantMutex};
use serde_json::{Map, Value};

use crate::protocol::chat_protocol::{SequencedEvent, StreamEvent};
use crate::services::groups::group_threads::group_of;

/// Which events a client reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamView {
    /// Every event but the ones of group conversations.
    WithoutGroups,
    /// Every event.
    WithGroups,
}

/// What an event is in the view without groups.
#[derive(Debug, Clone)]
enum PlainEvent {
    /// A group's event, which the view leaves out.
    LeftOut,
    /// The same event, under the view's own number.
    Same { seq: i64 },
    /// The event without what it holds of groups, as its frame.
    Trimmed { seq: i64, frame: String },
}

/// One event, numbered and serialized once for every socket that sends it.
#[derive(Debug, Clone)]
pub struct StreamEntry {
    pub seq: i64,
    pub event: SequencedEvent,
    /// The frame as sent on the wire.
    pub frame: String,
    /// Its size in bytes, which is what the replay budgets count.
    pub bytes: usize,
    plain: PlainEvent,
}

impl StreamEntry {
    /// The event's number in `view`, or `None` when the view leaves it out.
    fn seq_in(&self, view: StreamView) -> Option<i64> {
        match (view, &self.plain) {
            (StreamView::WithGroups, _) => Some(self.seq),
            (StreamView::WithoutGroups, PlainEvent::LeftOut) => None,
            (
                StreamView::WithoutGroups,
                PlainEvent::Same { seq } | PlainEvent::Trimmed { seq, .. },
            ) => Some(*seq),
        }
    }

    /// The frame as `view` sends it, or `None` when the view leaves the event out.
    pub fn frame_in(&self, view: StreamView) -> Option<String> {
        if view == StreamView::WithGroups {
            return Some(self.frame.clone());
        }
        match &self.plain {
            PlainEvent::LeftOut => None,
            PlainEvent::Same { seq } if *seq == self.seq => Some(self.frame.clone()),
            PlainEvent::Same { seq } => Some(renumbered(&self.frame, self.seq, *seq)),
            PlainEvent::Trimmed { frame, .. } => Some(frame.clone()),
        }
    }
}

/// `frame`, which ends in its number `from`, with the number `to`.
fn renumbered(frame: &str, from: i64, to: i64) -> String {
    match frame.strip_suffix(&format!("{from}}}")) {
        Some(head) => format!("{head}{to}}}"),
        None => frame.to_string(),
    }
}

/// The state of the computers without what it holds of groups, or `None` when it holds
/// nothing of them. The requests for help of groups are left out, and a computer that a
/// group's turn uses or waits for is in use by no named conversation.
pub fn computers_without_groups(state: &Map<String, Value>) -> Option<Map<String, Value>> {
    if !state.values().any(names_group) {
        return None;
    }
    let mut state = state.clone();
    if let Some(Value::Array(requests)) = state.get_mut("help") {
        requests.retain(|request| !names_group(request));
    }
    state.values_mut().for_each(forget_group);
    Some(state)
}

/// Whether `value`, or something in it, is a group's.
fn names_group(value: &Value) -> bool {
    match value {
        Value::Object(fields) => fields.contains_key("groupId") || fields.values().any(names_group),
        Value::Array(items) => items.iter().any(names_group),
        _ => false,
    }
}

/// Take the group and its conversation out of `value` and everything in it.
fn forget_group(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            if fields.shift_remove("groupId").is_some() {
                fields.shift_remove("threadId");
            }
            fields.values_mut().for_each(forget_group);
        }
        Value::Array(items) => items.iter_mut().for_each(forget_group),
        _ => {}
    }
}

/// Receives every event published after it subscribed.
pub type StreamSubscriber = Arc<dyn Fn(&StreamEntry) + Send + Sync>;

/// Stops a subscription. Calling it again does nothing.
pub type Unsubscribe = Arc<dyn Fn() + Send + Sync>;

/// How many recent events are kept for replay.
pub const REPLAY_MAX_EVENTS: usize = 2_000;

/// How many bytes of recent events are kept for replay.
pub const REPLAY_MAX_BYTES: usize = 16 * 1024 * 1024;

/// The most a single resume replays. A slow client past this is told to reload
/// instead: feeding it a replay it cannot drain only gets it closed for falling
/// behind, and it would reconnect and ask for the same replay again.
pub const REPLAY_MAX_GAP_BYTES: usize = 2 * 1024 * 1024;

/// The bounds of the replay window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplayLimits {
    pub max_events: usize,
    pub max_bytes: usize,
    pub max_gap_bytes: usize,
}

impl Default for ReplayLimits {
    fn default() -> Self {
        Self {
            max_events: REPLAY_MAX_EVENTS,
            max_bytes: REPLAY_MAX_BYTES,
            max_gap_bytes: REPLAY_MAX_GAP_BYTES,
        }
    }
}

/// The numbered stream: this process's id, the newest `seq`, and the window.
struct StreamState {
    stream_id: String,
    last_seq: i64,
    /// The newest number of the view without groups.
    last_plain_seq: i64,
    /// The newest number of the view without groups that is no longer kept.
    evicted_plain_seq: i64,
    entries: VecDeque<StreamEntry>,
    bytes: usize,
}

impl StreamState {
    fn fresh() -> Self {
        Self {
            stream_id: uuid::Uuid::new_v4().to_string(),
            last_seq: 0,
            last_plain_seq: 0,
            evicted_plain_seq: 0,
            entries: VecDeque::new(),
            bytes: 0,
        }
    }

    /// The id of `view`'s stream.
    fn id_of(&self, view: StreamView) -> String {
        match view {
            StreamView::WithoutGroups => self.stream_id.clone(),
            StreamView::WithGroups => format!("{}.groups", self.stream_id),
        }
    }

    /// `event` in the view without groups, numbered when the view has it.
    fn plain(&mut self, event: &StreamEvent, of_group: bool) -> PlainEvent {
        if of_group {
            return PlainEvent::LeftOut;
        }
        self.last_plain_seq += 1;
        let seq = self.last_plain_seq;
        let trimmed = match event {
            StreamEvent::Computer(state) => computers_without_groups(state),
            _ => None,
        };
        let Some(state) = trimmed else {
            return PlainEvent::Same { seq };
        };
        let event = StreamEvent::Computer(state);
        let frame = serde_json::to_string(&SequencedEvent { event, seq })
            .expect("a stream event serializes");
        PlainEvent::Trimmed { seq, frame }
    }
}

pub struct EventStreamService {
    limits: ReplayLimits,
    state: Mutex<StreamState>,
    /// The subscribers in subscription order, each under the id its `Unsubscribe` removes.
    subscribers: Arc<Mutex<Vec<(u64, StreamSubscriber)>>>,
    next_subscriber: AtomicU64,
    /// Held from taking a number until every subscriber has the event, so no
    /// subscriber sees a later event before an earlier one. Reentrant, so a
    /// subscriber may publish.
    publishing: ReentrantMutex<()>,
}

impl EventStreamService {
    pub fn new() -> Self {
        Self::with_limits(ReplayLimits::default())
    }

    pub fn with_limits(limits: ReplayLimits) -> Self {
        Self {
            limits,
            state: Mutex::new(StreamState::fresh()),
            subscribers: Arc::new(Mutex::new(Vec::new())),
            next_subscriber: AtomicU64::new(0),
            publishing: ReentrantMutex::new(()),
        }
    }

    /// The id of `view`'s stream.
    pub fn stream_id_of(&self, view: StreamView) -> String {
        self.state.lock().id_of(view)
    }

    /// The number of the newest event in `view`, 0 before the first.
    pub fn seq_of(&self, view: StreamView) -> i64 {
        let state = self.state.lock();
        match view {
            StreamView::WithoutGroups => state.last_plain_seq,
            StreamView::WithGroups => state.last_seq,
        }
    }

    /// Number an event, keep it, and hand it to every subscriber.
    ///
    /// **Synchronous on purpose.** Nothing may run between taking a number and
    /// handing the event out, or a socket registering in that gap would see a later
    /// event before an earlier one. Call it only once whatever the event describes
    /// is committed, so a client that reads history on the back of it finds it.
    pub fn publish(&self, mut event: StreamEvent) -> StreamEntry {
        let group_id = event.thread_id().and_then(group_of);
        if let Some(group_id) = &group_id {
            event.set_group_id(group_id);
        }
        let _publishing = self.publishing.lock();
        let entry = {
            let mut state = self.state.lock();
            state.last_seq += 1;
            let seq = state.last_seq;
            let plain = state.plain(&event, group_id.is_some());
            let sequenced = SequencedEvent { event, seq };
            let frame = serde_json::to_string(&sequenced).expect("a stream event serializes");
            let bytes = frame.len();
            let entry = StreamEntry {
                seq,
                event: sequenced,
                frame,
                bytes,
                plain,
            };
            self.keep(&mut state, entry.clone());
            entry
        };
        let subscribers: Vec<StreamSubscriber> = self
            .subscribers
            .lock()
            .iter()
            .map(|(_, subscriber)| Arc::clone(subscriber))
            .collect();
        for subscriber in subscribers {
            subscriber(&entry);
        }
        entry
    }

    /// Run `f` with no event published meanwhile, so what it reads of the stream
    /// and what it subscribes to meet without a gap: an event published by another
    /// thread waits until `f` returns. `f` may publish itself.
    pub fn exclusive<T>(&self, f: impl FnOnce() -> T) -> T {
        let _publishing = self.publishing.lock();
        f()
    }

    /// The events of `view` after its number `seq`, when this process still has every
    /// one of them and they fit one replay. `None` means the client has to reload from
    /// history.
    pub fn replay_after(
        &self,
        view: StreamView,
        stream_id: &str,
        seq: i64,
    ) -> Option<Vec<StreamEntry>> {
        let state = self.state.lock();
        if stream_id != state.id_of(view) {
            return None;
        }
        let (last, evicted) = match view {
            StreamView::WithoutGroups => (state.last_plain_seq, state.evicted_plain_seq),
            StreamView::WithGroups => (
                state.last_seq,
                state.entries.front().map_or(state.last_seq, |e| e.seq - 1),
            ),
        };
        // The next event the client needs has been evicted, or was never published.
        if seq > last || seq < evicted {
            return None;
        }

        let mut size = 0usize;
        let mut missed = Vec::new();
        for entry in &state.entries {
            if entry.seq_in(view).is_none_or(|number| number <= seq) {
                continue;
            }
            size += entry.bytes;
            if size > self.limits.max_gap_bytes {
                return None;
            }
            missed.push(entry.clone());
        }
        Some(missed)
    }

    /// Receive every event from now on. The returned function stops that.
    pub fn subscribe(&self, subscriber: StreamSubscriber) -> Unsubscribe {
        let id = self.next_subscriber.fetch_add(1, Ordering::Relaxed);
        self.subscribers.lock().push((id, subscriber));
        let subscribers = Arc::clone(&self.subscribers);
        Arc::new(move || subscribers.lock().retain(|(entry_id, _)| *entry_id != id))
    }

    fn keep(&self, state: &mut StreamState, entry: StreamEntry) {
        state.bytes += entry.bytes;
        state.entries.push_back(entry);
        while state.entries.len() > self.limits.max_events
            || (state.bytes > self.limits.max_bytes && state.entries.len() > 1)
        {
            if let Some(evicted) = state.entries.pop_front() {
                state.bytes -= evicted.bytes;
                if let Some(seq) = evicted.seq_in(StreamView::WithoutGroups) {
                    state.evicted_plain_seq = seq;
                }
            }
        }
    }

    /// Start a new stream, as a restart would. For tests.
    pub fn reset_for_tests(&self) {
        *self.state.lock() = StreamState::fresh();
        self.subscribers.lock().clear();
    }
}

impl Default for EventStreamService {
    fn default() -> Self {
        Self::new()
    }
}

pub static EVENT_STREAM_SERVICE: LazyLock<EventStreamService> =
    LazyLock::new(EventStreamService::new);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::chat_protocol::{ThreadEventPayload, TurnEventPayload, TurnState};

    const PLAIN: StreamView = StreamView::WithoutGroups;
    const GROUPS: StreamView = StreamView::WithGroups;

    fn turn() -> StreamEvent {
        StreamEvent::Turn(TurnEventPayload {
            group_id: None,
            thread_id: "t".into(),
            state: TurnState::Running,
            outcome: None,
            error: None,
            step: None,
        })
    }

    #[test]
    fn numbers_each_event_and_writes_its_frame_once() {
        let stream = EventStreamService::new();
        assert_eq!(stream.seq_of(PLAIN), 0);
        let first = stream.publish(turn());
        let second = stream.publish(StreamEvent::Thread(ThreadEventPayload {
            group_id: None,
            thread_id: "t".into(),
            title: None,
            created_at: None,
            title_is_placeholder: false,
        }));
        assert_eq!((first.seq, second.seq, stream.seq_of(PLAIN)), (1, 2, 2));
        assert_eq!(
            first.frame,
            r#"{"type":"turn","payload":{"threadId":"t","state":"running"},"seq":1}"#
        );
        assert_eq!(first.bytes, first.frame.len());
    }

    #[test]
    fn hands_every_event_to_every_subscriber_until_it_unsubscribes() {
        let stream = EventStreamService::new();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&seen);
        let unsubscribe = stream.subscribe(Arc::new(move |entry: &StreamEntry| {
            sink.lock().push(entry.seq);
        }));
        stream.publish(turn());
        unsubscribe();
        unsubscribe();
        stream.publish(turn());
        assert_eq!(*seen.lock(), vec![1]);
    }

    #[test]
    fn replays_what_a_client_missed_and_nothing_it_cannot_have() {
        let stream = EventStreamService::new();
        let id = stream.stream_id_of(PLAIN);
        for _ in 0..3 {
            stream.publish(turn());
        }
        let missed: Vec<i64> = stream
            .replay_after(PLAIN, &id, 1)
            .unwrap()
            .iter()
            .map(|e| e.seq)
            .collect();
        assert_eq!(missed, vec![2, 3]);
        assert_eq!(stream.replay_after(PLAIN, &id, 3).unwrap().len(), 0);
        assert!(stream.replay_after(PLAIN, &id, 4).is_none());
        assert!(
            stream
                .replay_after(PLAIN, "a-previous-process", 1)
                .is_none()
        );
    }

    #[test]
    fn tells_a_client_to_reload_once_its_gap_is_evicted_or_too_large() {
        let stream = EventStreamService::with_limits(ReplayLimits {
            max_events: 2,
            max_bytes: 1024 * 1024,
            max_gap_bytes: 1024 * 1024,
        });
        let id = stream.stream_id_of(PLAIN);
        for _ in 0..3 {
            stream.publish(turn());
        }
        assert!(stream.replay_after(PLAIN, &id, 0).is_none());
        assert_eq!(stream.replay_after(PLAIN, &id, 1).unwrap().len(), 2);

        let small = EventStreamService::with_limits(ReplayLimits {
            max_events: 10,
            max_bytes: 1024 * 1024,
            max_gap_bytes: 100,
        });
        let id = small.stream_id_of(PLAIN);
        for _ in 0..3 {
            small.publish(turn());
        }
        assert!(small.replay_after(PLAIN, &id, 0).is_none());
        assert_eq!(small.replay_after(PLAIN, &id, 2).unwrap().len(), 1);
    }

    #[test]
    fn keeps_the_newest_event_past_the_byte_budget() {
        let stream = EventStreamService::with_limits(ReplayLimits {
            max_events: 10,
            max_bytes: 10,
            max_gap_bytes: 1024,
        });
        let id = stream.stream_id_of(PLAIN);
        stream.publish(turn());
        stream.publish(turn());
        assert_eq!(stream.replay_after(PLAIN, &id, 1).unwrap().len(), 1);
        assert!(stream.replay_after(PLAIN, &id, 0).is_none());
    }

    fn turn_on(thread_id: &str) -> StreamEvent {
        StreamEvent::Turn(TurnEventPayload {
            group_id: None,
            thread_id: thread_id.into(),
            state: TurnState::Running,
            outcome: None,
            error: None,
            step: None,
        })
    }

    fn seqs(frames: &[StreamEntry], view: StreamView) -> Vec<i64> {
        frames
            .iter()
            .map(|entry| {
                let frame = entry.frame_in(view).unwrap();
                serde_json::from_str::<Value>(&frame).unwrap()["seq"]
                    .as_i64()
                    .unwrap()
            })
            .collect()
    }

    #[test]
    fn numbers_the_view_without_groups_without_gaps() {
        crate::services::groups::group_threads::record("stream-group", "g", true);
        let stream = EventStreamService::new();
        stream.publish(turn_on("t"));
        let left_out = stream.publish(turn_on("stream-group"));
        stream.publish(turn_on("t"));
        assert!(left_out.frame_in(PLAIN).is_none());
        assert_eq!((stream.seq_of(PLAIN), stream.seq_of(GROUPS)), (2, 3));

        let plain = stream
            .replay_after(PLAIN, &stream.stream_id_of(PLAIN), 0)
            .unwrap();
        assert_eq!(seqs(&plain, PLAIN), [1, 2]);
        let all = stream
            .replay_after(GROUPS, &stream.stream_id_of(GROUPS), 1)
            .unwrap();
        assert_eq!(seqs(&all, GROUPS), [2, 3]);
        // A cursor of one view is nothing in the other.
        assert!(
            stream
                .replay_after(PLAIN, &stream.stream_id_of(GROUPS), 1)
                .is_none()
        );
    }

    #[test]
    fn tells_a_client_without_groups_to_reload_only_for_an_event_of_its_own_view() {
        crate::services::groups::group_threads::record("stream-group", "g", true);
        let stream = EventStreamService::with_limits(ReplayLimits {
            max_events: 2,
            max_bytes: 1024 * 1024,
            max_gap_bytes: 1024 * 1024,
        });
        let id = stream.stream_id_of(PLAIN);
        stream.publish(turn_on("t"));
        for _ in 0..4 {
            stream.publish(turn_on("stream-group"));
        }
        assert_eq!(stream.replay_after(PLAIN, &id, 1).unwrap().len(), 0);
        assert!(stream.replay_after(PLAIN, &id, 0).is_none());
    }

    #[test]
    fn leaves_what_is_a_groups_out_of_the_computers_state() {
        crate::services::groups::group_threads::record("stream-group", "g", true);
        let state = serde_json::json!({
            "owner": { "id": "u1", "threadId": "stream-group", "groupId": "g", "mode": "chat" },
            "waiting": [{ "id": "u2", "threadId": "t", "mode": "chat" }],
            "help": [
                { "id": "h1", "threadId": "stream-group", "groupId": "g" },
                { "id": "h2", "threadId": "t" },
            ],
        });
        let Value::Object(state) = state else {
            panic!("an object");
        };
        let stream = EventStreamService::new();
        stream.publish(turn_on("stream-group"));
        let entry = stream.publish(StreamEvent::Computer(state));
        assert_eq!(
            entry.frame_in(PLAIN).unwrap(),
            r#"{"type":"computer","payload":{"owner":{"id":"u1","mode":"chat"},"waiting":[{"id":"u2","threadId":"t","mode":"chat"}],"help":[{"id":"h2","threadId":"t"}]},"seq":1}"#
        );
        assert!(entry.frame_in(GROUPS).unwrap().contains("stream-group"));
    }

    /// An event of each type that is about one conversation, `thread_id`.
    fn events_on(thread_id: &str) -> Vec<StreamEvent> {
        let payload = |fields: Value| match fields {
            Value::Object(fields) => fields,
            _ => panic!("an object"),
        };
        vec![
            StreamEvent::Message(crate::protocol::chat_protocol::MessageEventPayload {
                id: "m".into(),
                thread_id: thread_id.into(),
                role: crate::db::models::MessageRole::Agent,
                content: "A step or a card".into(),
                triggered_by: "USER_INPUT".into(),
                tool_calls: None,
                blocks: None,
                is_compacted: false,
                step: true,
                created_at: "2026-12-28T10:15:00.000Z".into(),
                attachments: None,
                sender_id: None,
                sender_name: None,
                agent_message_kind: None,
                group: None,
                group_id: None,
            }),
            turn_on(thread_id),
            StreamEvent::Thread(ThreadEventPayload {
                thread_id: thread_id.into(),
                title: Some("Launch".into()),
                created_at: None,
                title_is_placeholder: false,
                group_id: None,
            }),
            StreamEvent::Context(payload(
                serde_json::json!({ "threadId": thread_id, "usedPercent": 12.5 }),
            )),
            StreamEvent::Compaction(payload(
                serde_json::json!({ "threadId": thread_id, "status": "completed" }),
            )),
        ]
    }

    #[test]
    fn names_the_group_in_every_event_of_its_conversation() {
        crate::services::groups::group_threads::record("stream-group", "g", true);
        let stream = EventStreamService::new();
        for event in events_on("stream-group") {
            let kind = event.type_name();
            let entry = stream.publish(event);
            let frame: Value = serde_json::from_str(&entry.frame_in(GROUPS).unwrap()).unwrap();
            assert_eq!(frame["type"], kind);
            assert_eq!(frame["payload"]["groupId"], "g", "{kind}");
            assert!(entry.frame_in(PLAIN).is_none(), "{kind}");
        }
    }

    #[test]
    fn writes_the_events_of_any_other_conversation_as_before() {
        let stream = EventStreamService::new();
        let frames: Vec<String> = events_on("t")
            .into_iter()
            .map(|event| {
                let entry = stream.publish(event);
                assert_eq!(entry.frame_in(PLAIN), entry.frame_in(GROUPS));
                entry.frame
            })
            .collect();
        assert_eq!(
            frames,
            [
                r#"{"type":"message","payload":{"id":"m","threadId":"t","role":"AGENT","content":"A step or a card","triggeredBy":"USER_INPUT","toolCalls":null,"blocks":null,"isCompacted":false,"step":true,"createdAt":"2026-12-28T10:15:00.000Z","attachments":null,"senderId":null,"senderName":null,"agentMessageKind":null},"seq":1}"#,
                r#"{"type":"turn","payload":{"threadId":"t","state":"running"},"seq":2}"#,
                r#"{"type":"thread","payload":{"threadId":"t","title":"Launch"},"seq":3}"#,
                r#"{"type":"context","payload":{"threadId":"t","usedPercent":12.5},"seq":4}"#,
                r#"{"type":"compaction","payload":{"threadId":"t","status":"completed"},"seq":5}"#,
            ]
        );
    }
}
