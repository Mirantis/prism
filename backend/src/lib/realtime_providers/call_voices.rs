//! Whose voice a model hears on a group's call, for a model that hears the call as it runs.
//! All voices reach it as one channel of sound, so it is told ahead of the audio.

use std::sync::Arc;

use crate::lib::realtime_providers::speaker_timeline::Participant;
use crate::lib::realtime_providers::voice_session::SignedIn;
use crate::prompts::voice_chat_prompt::speaking_now;

/// How long a voice is away before it has left the others, in ms of the call's audio. Voices
/// that talk at once come and go with every breath.
const AWAY_MS: f64 = 500.0;

/// The voices heard now, against those heard when they last changed.
#[derive(Debug, Default)]
pub struct CallVoices {
    speaking: Vec<Arc<Participant>>,
    /// The voices of the last change, each with how long it has been away, in ms.
    known: Vec<(Arc<Participant>, f64)>,
    /// Whether the agent has spoken since that change.
    answered: bool,
}

impl CallVoices {
    /// `speaking` can be heard from now on. Answers whether they are new: another voice, or
    /// the first one after the agent's own words. A silence is nothing new, and neither is
    /// the same voice after one, unless `fell_silent` has answered that it is.
    pub fn change(&mut self, speaking: Vec<Arc<Participant>>) -> bool {
        self.speaking = speaking;
        let known = |who: &Arc<Participant>| self.known.iter().any(|(known, _)| known == who);
        let joined = !self.speaking.iter().all(known);
        self.renew(joined || self.answered)
    }

    /// Take the length of the audio that follows. Answers whether a voice has left others
    /// that go on.
    pub fn audio(&mut self, ms: f64) -> bool {
        for (speaker, away) in &mut self.known {
            *away = if self.speaking.contains(speaker) {
                0.0
            } else {
                *away + ms
            };
        }
        self.renew(false)
    }

    /// Whether everyone has been away for a while. Answers it once for each silence, and any
    /// voice after it is new. Without it, a model takes a voice nobody is named for as that of
    /// whoever spoke last.
    pub fn fell_silent(&mut self) -> bool {
        let silent = self.speaking.is_empty()
            && !self.known.is_empty()
            && self.known.iter().all(|(_, away)| *away >= AWAY_MS);
        if silent {
            self.known.clear();
        }
        silent
    }

    /// The agent speaks. Whose voice follows its question matters, also when it is the one
    /// that was there before.
    pub fn agent_spoke(&mut self) {
        self.answered = true;
    }

    /// What the model is told of the voices heard now.
    pub fn note(&self, signed_in: &SignedIn) -> String {
        speaking_now(&self.speaking, signed_in)
    }

    fn renew(&mut self, new: bool) -> bool {
        let left = self
            .known
            .iter()
            .any(|(who, away)| *away >= AWAY_MS && !self.speaking.contains(who));
        if self.speaking.is_empty() || !(new || left) {
            return false;
        }
        self.known = self.speaking.iter().map(|who| (who.clone(), 0.0)).collect();
        self.answered = false;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lib::realtime_providers::speaker_timeline::ParticipantKind;

    fn who(name: &str, kind: ParticipantKind) -> Arc<Participant> {
        Arc::new(Participant {
            id: name.to_lowercase(),
            name: name.to_string(),
            kind,
        })
    }

    fn alex() -> Arc<Participant> {
        who("Alex", ParticipantKind::Person)
    }

    fn susan() -> Arc<Participant> {
        who("Susan", ParticipantKind::Agent)
    }

    fn jordan() -> Arc<Participant> {
        who("Jordan", ParticipantKind::Person)
    }

    /// The notes for `speaking` and the `ms` of audio after it. Alex is signed in.
    fn hears(voices: &mut CallVoices, speaking: &[Arc<Participant>], ms: f64) -> Vec<String> {
        let signed_in: SignedIn = Arc::new(|who| who.id == "alex");
        let frames = (ms / 20.0) as usize;
        let mut notes = Vec::new();
        if voices.change(speaking.to_vec()) {
            notes.push(voices.note(&signed_in));
        }
        for _ in 0..frames {
            if voices.audio(20.0) || voices.fell_silent() {
                notes.push(voices.note(&signed_in));
            }
        }
        notes
    }

    const ALEX: &str = "Speaking now: \"Alex\", a person who is signed in.";
    const SUSAN: &str = "Speaking now: \"Susan\", another agent.";
    const JORDAN: &str = "Speaking now: \"Jordan\", a person who is not signed in.";
    const BOTH: &str = "Speaking now: \"Alex\", a person who is signed in, and \"Jordan\", a person who is not signed in.";
    const NOBODY: &str = "Speaking now: nobody. A voice you hear before you are told who speaks is one you were not told of.";

    #[test]
    fn tells_of_each_voice_that_follows_another() {
        let mut voices = CallVoices::default();
        assert_eq!(hears(&mut voices, &[alex()], 800.0), [ALEX]);
        // A breath, and the same voice after it.
        assert!(hears(&mut voices, &[], 400.0).is_empty());
        assert!(hears(&mut voices, &[alex()], 800.0).is_empty());
        // A pause is told once, and then the same voice again.
        assert_eq!(hears(&mut voices, &[], 3_000.0), [NOBODY]);
        assert_eq!(hears(&mut voices, &[alex()], 800.0), [ALEX]);
        assert_eq!(hears(&mut voices, &[susan()], 800.0), [SUSAN]);
        assert_eq!(hears(&mut voices, &[alex(), jordan()], 800.0), [BOTH]);
    }

    #[test]
    fn tells_again_of_a_voice_that_answers_the_agent() {
        let mut voices = CallVoices::default();
        assert_eq!(hears(&mut voices, &[susan()], 800.0), [SUSAN]);
        assert!(hears(&mut voices, &[], 200.0).is_empty());
        voices.agent_spoke();
        assert!(hears(&mut voices, &[], 200.0).is_empty());
        assert_eq!(hears(&mut voices, &[susan()], 800.0), [SUSAN]);
        assert!(hears(&mut voices, &[], 200.0).is_empty());
        assert!(hears(&mut voices, &[susan()], 800.0).is_empty());
        // Words of the agent while somebody speaks are followed by their next pause.
        voices.agent_spoke();
        assert!(hears(&mut voices, &[susan()], 0.0).len() == 1);
    }

    #[test]
    fn tells_once_of_voices_that_talk_at_once() {
        let mut voices = CallVoices::default();
        assert_eq!(hears(&mut voices, &[alex()], 800.0), [ALEX]);
        // Each of them breathes while the other talks.
        assert_eq!(hears(&mut voices, &[alex(), jordan()], 200.0), [BOTH]);
        for speaking in [
            &[alex()][..],
            &[alex(), jordan()],
            &[jordan()],
            &[alex(), jordan()],
        ] {
            assert!(hears(&mut voices, speaking, 200.0).is_empty());
        }
        // One of them stops, and the other goes on without a pause.
        assert!(hears(&mut voices, &[jordan()], 400.0).is_empty());
        assert_eq!(hears(&mut voices, &[jordan()], 400.0), [JORDAN]);
        // Both stop, and one of them speaks again.
        assert_eq!(hears(&mut voices, &[alex(), jordan()], 200.0), [BOTH]);
        assert_eq!(hears(&mut voices, &[], 2_000.0), [NOBODY]);
        assert_eq!(hears(&mut voices, &[alex()], 40.0), [ALEX]);
    }
}
