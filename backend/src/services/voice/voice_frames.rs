//! The frames a call answers its client with, on the chat socket and on the call server's
//! socket alike.

use serde_json::{Map, Value, json};

use crate::protocol::chat_protocol::DirectFrame;
use crate::services::voice::voice_chat_service::{VoiceChatLiveInfo, VoiceChatState};
use crate::services::voice::voice_turns::VoiceCaption;

/// `voice_state`. `desktop` rides the live state: the client needs it before it decides
/// whether to offer the pointer and the keyboard on the screen it is about to show.
pub fn state_frame(state: VoiceChatState, info: Option<VoiceChatLiveInfo>) -> DirectFrame {
    let mut payload = Map::new();
    payload.insert("state".into(), json!(state.as_str()));
    if let Some(Value::Object(fields)) = info.map(|info| json!(info)) {
        payload.extend(fields);
    }
    DirectFrame::VoiceState {
        payload: Value::Object(payload),
    }
}

/// `voice_error`.
pub fn error_frame(message: &str) -> DirectFrame {
    DirectFrame::VoiceError {
        payload: json!({ "error": message }),
    }
}

/// `voice_transcript`.
pub fn caption_frame(caption: &VoiceCaption) -> DirectFrame {
    DirectFrame::VoiceTranscript {
        payload: json!(caption),
    }
}
