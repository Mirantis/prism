//! Feedback for the Prism team. The agent's `send_feedback` tool and the person's
//! `/feedback` form (`POST /agents/feedback`) both send it here, as the
//! `feedback sent` product event.
//!
//! The event's `feedback.text` attribute holds free text, the one event that does:
//! the person read that exact text and agreed to send it to the Prism team.
//! Feedback is offered only while product telemetry goes to the Prism team's
//! collector, so the text never lands in an operator's own collector under the
//! team's name.

use indexmap::IndexMap;

use crate::config::CONFIG;
use crate::lib::telemetry::{agent_props, reaches_prism_team, track_event_and_flush};

/// The kinds of feedback, as the event's `feedback.kind` names them.
pub const FEEDBACK_KINDS: [&str; 3] = ["feedback", "feature_request", "problem"];

/// The longest feedback text, in UTF-16 code units as a JSON schema counts them.
pub const FEEDBACK_TEXT_LIMIT: usize = 4000;

/// Who wrote the text, as the event's `feedback.source` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedbackSource {
    /// The agent wrote it with the person, and the person agreed to it.
    Agent,
    /// The person wrote it in the feedback form.
    Form,
}

impl FeedbackSource {
    fn as_str(self) -> &'static str {
        match self {
            FeedbackSource::Agent => "agent",
            FeedbackSource::Form => "form",
        }
    }
}

/// Whether feedback can reach the Prism team: the operator left FEEDBACK_TOOL on,
/// and product telemetry goes to the Prism team's collector.
pub fn feedback_available() -> bool {
    CONFIG.feedback_tool && reaches_prism_team()
}

/// Send `text` as the `feedback sent` event. True when the collector took it;
/// false when telemetry is off, the export failed or the collector rejected it.
pub async fn send_feedback(user_id: &str, kind: &str, text: &str, source: FeedbackSource) -> bool {
    let mut props: IndexMap<String, String> = agent_props();
    props.insert("feedback.kind".to_string(), kind.to_string());
    props.insert("feedback.source".to_string(), source.as_str().to_string());
    props.insert("feedback.text".to_string(), text.to_string());
    track_event_and_flush("feedback sent", Some(user_id), Some(props)).await
}
