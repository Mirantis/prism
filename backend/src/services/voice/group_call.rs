//! A group's voice call, as the runtime of one agent on it keeps it: who on it is signed in,
//! and where its words go.
//!
//! The call server mixes the call and names everyone on it. That says who speaks, and gives
//! nobody authority. A person has a user's authority while a chat socket of theirs says that
//! they are on the call (`on_call`), because the ingress signed that socket in.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, OnceLock};

use async_trait::async_trait;
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::lib::realtime_providers::speaker_timeline::{Participant, ParticipantKind};
use crate::lib::realtime_providers::voice_session::{SignedIn, VoiceSession};
use crate::prompts::voice_chat_prompt::{group_call_changed, sign_ins_changed};
use crate::services::voice::call_participants::CallParticipants;
use crate::services::voice::voice_chat_service::VoiceChatSignal;
use crate::services::voice::voice_turns::{ConversationTurns, TurnRow, TurnStore};

/// A chat socket whose person says they are on a group's call.
struct SignIn {
    /// The person's id as the ingress writes it (`forwarded_id`).
    person_id: String,
    group_id: String,
    call_id: String,
}

/// By the gateway's id of the socket. A person can have several.
static SIGN_INS: LazyLock<Mutex<HashMap<u64, SignIn>>> = LazyLock::new(Mutex::default);

/// The person `person_id`, signed in on `socket`, is on the call. A socket is on one call at
/// a time.
pub fn sign_in(socket: u64, person_id: &str, group_id: &str, call_id: &str) {
    SIGN_INS.lock().insert(
        socket,
        SignIn {
            person_id: person_id.to_string(),
            group_id: group_id.to_string(),
            call_id: call_id.to_string(),
        },
    );
}

/// `socket` is on no call of `group_id` any more.
pub fn sign_out(socket: u64, group_id: &str) {
    let mut sign_ins = SIGN_INS.lock();
    if sign_ins
        .get(&socket)
        .is_some_and(|sign_in| sign_in.group_id == group_id)
    {
        sign_ins.remove(&socket);
    }
}

/// `socket` closed. Answers whether it was on a call.
pub fn socket_closed(socket: u64) -> bool {
    SIGN_INS.lock().remove(&socket).is_some()
}

/// The call of a group that this agent is on.
pub struct GroupCall {
    pub group_id: String,
    pub call_id: String,
    /// The group's conversation.
    pub thread_id: String,
    /// The group's name, or its agents' names when it has none.
    pub title: String,
    /// Whether the call server can show everyone the agent's screen.
    pub screen_share: bool,
    on_it: Mutex<OnIt>,
    /// Why the call ended, once it has.
    ended: OnceLock<String>,
}

#[derive(Default)]
struct OnIt {
    participants: CallParticipants,
    /// The people the model was last told are signed in, by id.
    told: HashSet<String>,
}

impl GroupCall {
    pub fn new(
        group_id: String,
        call_id: String,
        thread_id: String,
        title: String,
        screen_share: bool,
        participants: CallParticipants,
    ) -> Arc<Self> {
        Arc::new(Self {
            group_id,
            call_id,
            thread_id,
            title,
            screen_share,
            on_it: Mutex::new(OnIt {
                participants,
                told: HashSet::new(),
            }),
            ended: OnceLock::new(),
        })
    }

    /// Everyone on the call now besides this agent.
    pub fn participants(&self) -> Vec<Arc<Participant>> {
        self.on_it.lock().participants.all().to_vec()
    }

    /// Who can be heard, as a `voice_speaking` payload says.
    pub fn speaking(&self, payload: &Map<String, Value>) -> Option<Vec<Arc<Participant>>> {
        self.on_it.lock().participants.speaking(payload)
    }

    /// Whether a participant is a person who is signed in to this call now. Both ids are as the
    /// platform writes them.
    pub fn is_signed_in(&self, participant: &Participant) -> bool {
        participant.kind == ParticipantKind::Person
            && SIGN_INS.lock().values().any(|sign_in| {
                sign_in.person_id == participant.id
                    && sign_in.call_id == self.call_id
                    && sign_in.group_id == self.group_id
            })
    }

    /// Whose words count on this call.
    pub fn signed_in(self: &Arc<Self>) -> SignedIn {
        let call = self.clone();
        Arc::new(move |participant| call.is_signed_in(participant))
    }

    /// Keep why the call ended, for a start it ended.
    pub fn end(&self, reason: &str) {
        let _ = self.ended.set(reason.to_string());
    }

    /// Why the call ended, once it has.
    pub fn ended(&self) -> Option<&str> {
        self.ended.get().map(String::as_str)
    }

    /// Tell the model who signed in or out since it was last told.
    pub fn tell_sign_ins(&self, conversation: &dyn VoiceSession) {
        // Held while the model is told, so it reads two changes in their order.
        let mut on_it = self.on_it.lock();
        let (signed_in, not): (Vec<_>, Vec<_>) = on_it
            .participants
            .all()
            .iter()
            .cloned()
            .partition(|participant| self.is_signed_in(participant));
        let was_told = |person: &Arc<Participant>| on_it.told.contains(&person.id);
        let new: Vec<_> = signed_in
            .iter()
            .filter(|one| !was_told(one))
            .cloned()
            .collect();
        let gone: Vec<_> = not.into_iter().filter(was_told).collect();
        on_it.told = ids(&signed_in);
        for (people, signed_in) in [(new, true), (gone, false)] {
            if !people.is_empty() {
                conversation.notify(&sign_ins_changed(&people, signed_in));
            }
        }
    }

    /// `now` are on the call. Tell the model who joined and who left, and who of those on the
    /// call is signed in.
    pub fn set_participants(
        self: &Arc<Self>,
        now: CallParticipants,
        conversation: &dyn VoiceSession,
    ) {
        let mut on_it = self.on_it.lock();
        let before = std::mem::replace(&mut on_it.participants, now);
        let now = &on_it.participants;
        let (joined, left) = (now.missing_in(&before), before.missing_in(now));
        if joined.is_empty() && left.is_empty() {
            return;
        }
        let names: Vec<String> = now.all().iter().map(|one| one.name.clone()).collect();
        let note = group_call_changed(&joined, &left, now.all(), &self.signed_in());
        conversation.set_others(&names, &note);
        let signed_in = now.all().iter().filter(|one| self.is_signed_in(one));
        on_it.told = ids(signed_in);
    }
}

fn ids<'a>(people: impl IntoIterator<Item = &'a Arc<Participant>>) -> HashSet<String> {
    people.into_iter().map(|person| person.id.clone()).collect()
}

/// A finished utterance, for the call server, which stores it as a message of the group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VoiceSaid {
    /// A v4 uuid. For the agent's own words, the id its steps before them were stored under.
    pub id: String,
    /// Who said it, by the call server's id. `None` is the agent itself, and an empty id a
    /// voice nobody could be named for.
    pub participant: Option<String>,
    pub text: String,
}

/// Where a group's call puts its turns. Words go to the call server, and come back as messages
/// the delivery service brings, so they are stored once and in the group's order. The agent's
/// steps stay in this runtime, under the id of the words after them.
pub struct GroupCallTurns {
    pub conversation: ConversationTurns,
    pub signal: Arc<dyn VoiceChatSignal>,
}

#[async_trait]
impl TurnStore for GroupCallTurns {
    async fn store(&self, row: TurnRow) -> anyhow::Result<()> {
        let said = match row {
            TurnRow::Heard { by, text } => VoiceSaid {
                id: Uuid::new_v4().to_string(),
                participant: Some(by.map(|by| by.id).unwrap_or_default()),
                text,
            },
            TurnRow::Reply { reply, text } if !text.is_empty() => VoiceSaid {
                id: reply.unwrap_or_else(Uuid::new_v4).to_string(),
                participant: None,
                text,
            },
            kept => return self.conversation.store(kept).await,
        };
        anyhow::ensure!(
            self.signal.said(&said),
            "the call server was gone before it got what was said"
        );
        Ok(())
    }
}
