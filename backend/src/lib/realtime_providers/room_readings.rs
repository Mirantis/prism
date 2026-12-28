//! What the meeting platform shows about the room — who is speaking and who is in it — as a
//! voice session keeps it, whichever provider runs the session.

use std::cmp::Ordering;

use unicode_normalization::UnicodeNormalization;

use crate::log_debug;
use crate::services::meeting::audio_playback::clock_ms;
use crate::services::meeting::meeting_provider_interface::SpeakerReading;

/// How long a speaker reading stays worth believing.
///
/// The poll adds up to a second and a gate verdict about 1.3 more, so a reading is already
/// a couple of seconds old when an utterance's words arrive — that part is expected and
/// fine. What this bounds is the other end: the meters go still when nobody has spoken for
/// a while, and a read then names nobody at all. Holding the last name indefinitely would
/// keep naming somebody who stopped talking a minute ago.
///
/// Six seconds is comfortably past the lag and well short of a conversational pause.
const SPEAKER_FRESHNESS_MS: i64 = 6_000;

/// Most names handed to the transcriber at once.
///
/// These are decoding hints, and a long list is not free: every name biases the
/// recognizer toward hearing it, so a thirty-person roster would make near-misses on
/// *all* of them likelier — including the agent's own name, where a false hit is the
/// failure this feature exists to prevent.
const KEYWORD_LIMIT: usize = 12;

#[derive(Default)]
pub struct RoomReadings {
    /// The last speaker the platform showed, and when it was read (ms).
    ///
    /// Kept rather than replaced on a failed or empty read, and aged out by
    /// `SPEAKER_FRESHNESS_MS` instead — see `set_current_speaker`.
    speaker: Option<(SpeakerReading, i64)>,
    /// Everyone else the room currently holds, agent excluded.
    ///
    /// Handed to the gate on every judgement, because "Prism, ask Emma about the
    /// cluster" and "Emma, ask Prism about the cluster" are the same words in a
    /// different order and only one of them is the agent's to answer. Empty until the
    /// first successful roster read.
    roster: Vec<String>,
    /// Last keyword list sent, so the poll doesn't resend an unchanged roster.
    keyword_signature: Option<String>,
}

/// A roster that changed: what to tell the transcriber and the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RosterChange {
    /// The agent's name, then the others, cut to `KEYWORD_LIMIT`.
    pub keywords: Vec<String>,
    /// The note that tells the model who is in the call.
    pub note: String,
}

impl RoomReadings {
    /// Keep who the meeting platform last showed as speaking.
    ///
    /// `None` means "could not tell", which covers the panel not being open, nobody talking,
    /// two people talking at once, and the read having failed. All of them leave the last
    /// known speaker in place to age out rather than clearing it: a read that failed is not
    /// evidence that the person who was talking has stopped, and a moment of quiet is usually
    /// a pause.
    pub fn set_current_speaker(&mut self, reading: Option<SpeakerReading>) {
        if let Some(reading) = reading {
            self.speaker = Some((reading, clock_ms()));
        }
    }

    /// The human who currently has the floor, or `None`.
    ///
    /// `None` for all three of "nobody has been identified", "the reading is too old to
    /// believe" and "that was the agent's own voice". A caller wanting the agent's own turns
    /// wants `AudioPlayback`, which knows for certain rather than by scrape.
    pub fn current_speaker(&self) -> Option<SpeakerReading> {
        let (reading, at) = self.speaker.as_ref()?;
        if clock_ms() - at > SPEAKER_FRESHNESS_MS || reading.is_self {
            return None;
        }
        Some(reading.clone())
    }

    /// The other people the platform last listed, agent excluded. Empty until the first read.
    pub fn roster(&self) -> Vec<String> {
        self.roster.clone()
    }

    /// Take the names the room's platform shows, and answer what changed.
    ///
    /// The others are those not equal to the agent's name case-insensitively, sorted by
    /// their lowercase forms with `localeCompare`. Meet reorders participant tiles by who is
    /// speaking and virtualizes the grid, so the *same* people arrive from the scrape in a
    /// different order poll after poll; keyed on arrival order, that read as a roster change
    /// every ten seconds. None left is a failed read, not an empty room (`[Meeting]
    /// Participant names came back empty — leaving the roster as it was` at debug). The
    /// agent's own name leads the keywords and is never displaced by the cap: it is the one
    /// word the gate cannot do without. `None` unless the keywords' `\u{0}`-joined signature
    /// changed. The roster keeps the others uncapped, since a prompt has no cost per name.
    pub fn set_participant_names(
        &mut self,
        agent_name: &str,
        names: &[String],
    ) -> Option<RosterChange> {
        let agent = agent_name.to_lowercase();
        let mut others: Vec<String> = names
            .iter()
            .filter(|name| name.to_lowercase() != agent)
            .cloned()
            .collect();
        others.sort_by(|a, b| locale_compare(&a.to_lowercase(), &b.to_lowercase()));

        // A scrape that found nobody but the agent is a failed read, not an empty room:
        // tiles render late, and the grid drops off-screen participants. Saying "you appear
        // to be alone" on that evidence is a false statement the model may act on.
        if others.is_empty() {
            log_debug!(
                "[Meeting] Participant names came back empty — leaving the roster as it was"
            );
            return None;
        }

        let keywords = self.new_keywords(agent_name, &others)?;
        // The model has no other way to know who is present: the room arrives as one mixed
        // audio channel with no speaker labels.
        let note = format!(
            "The people in the call with you are now: {}. The audio is still one mixed channel, so you cannot hear which of them is speaking — call `meeting_speaker` when you need to know who you are answering or who just spoke. Never guess at a name.",
            others.join(", ")
        );
        self.roster = others;
        Some(RosterChange { keywords, note })
    }

    /// Take the names of the others on a group's call, none included, and answer the
    /// transcriber's keywords when they changed.
    pub fn set_others(&mut self, agent_name: &str, names: &[String]) -> Option<Vec<String>> {
        let mut others = names.to_vec();
        others.sort_by(|a, b| locale_compare(&a.to_lowercase(), &b.to_lowercase()));
        let keywords = self.new_keywords(agent_name, &others);
        self.roster = others;
        keywords
    }

    /// The agent's name, then `others`, cut to `KEYWORD_LIMIT`, when that differs from the
    /// last list.
    fn new_keywords(&mut self, agent_name: &str, others: &[String]) -> Option<Vec<String>> {
        let keywords: Vec<String> = std::iter::once(agent_name.to_string())
            .chain(others.iter().cloned())
            .take(KEYWORD_LIMIT)
            .collect();
        let signature = keywords.join("\u{0}");
        if self.keyword_signature.as_deref() == Some(signature.as_str()) {
            return None;
        }
        self.keyword_signature = Some(signature);
        Some(keywords)
    }
}

/// `localeCompare` in the root locale, close enough for display names: letters compare
/// without their accents first, then as written.
fn locale_compare(a: &str, b: &str) -> Ordering {
    fn base(text: &str) -> String {
        text.nfd()
            .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
            .collect()
    }
    base(a).cmp(&base(b)).then_with(|| a.cmp(b))
}
