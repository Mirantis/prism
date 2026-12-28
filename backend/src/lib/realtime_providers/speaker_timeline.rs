//! Who said the words of a group's call.
//!
//! The call reaches the model as one mixed channel, so a transcript says what was said and
//! when, but not by whom. The call server that mixes the channel knows: it names everyone on
//! the call, and says who can be heard each time that changes, ahead of the audio the change
//! begins with. A provider marks each change at the audio it has given the model so far, the
//! clock its transcripts are stamped on, and looks the speaker of a stretch up.

use std::collections::VecDeque;
use std::sync::Arc;

/// Someone on a group's call besides the agent, as the call server names them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Participant {
    pub id: String,
    pub name: String,
    pub kind: ParticipantKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParticipantKind {
    /// Another agent.
    Agent,
    Person,
    /// Whoever said words that no named voice can be heard near.
    Unknown,
}

impl Participant {
    /// The one participant with no id.
    pub fn unknown() -> Arc<Self> {
        Arc::new(Self {
            id: String::new(),
            name: "Unknown speaker".to_string(),
            kind: ParticipantKind::Unknown,
        })
    }
}

/// Who said something: someone on a group's call, or `None` on a call with one person.
pub type Speaker = Option<Arc<Participant>>;

/// How far outside a stretch of text its speaker is looked for, in ms. A provider's stamps
/// are approximate, and a voice is noticed a moment after it begins.
const NEARBY_MS: f64 = 1_000.0;

/// How many changes are kept. Text is looked up within seconds of its audio, and speakers
/// change a few times a second at most.
const CHANGES_KEPT: usize = 256;

/// Who can be heard, against the audio given to the model.
#[derive(Debug, Default)]
pub struct SpeakerTimeline {
    /// Each change, as where it begins in ms and who can be heard from there on.
    changes: VecDeque<(f64, Vec<Arc<Participant>>)>,
}

impl SpeakerTimeline {
    /// From `at_ms` on, `speaking` can be heard. Nobody can when it is empty.
    pub fn change(&mut self, at_ms: f64, speaking: Vec<Arc<Participant>>) {
        // No audio lies between two changes at one place, so the later one stands.
        if self.changes.back().is_some_and(|(last, _)| *last >= at_ms) {
            self.changes.pop_back();
        }
        // The same voices again are no change.
        if self
            .changes
            .back()
            .is_some_and(|(_, last)| *last == speaking)
        {
            return;
        }
        if self.changes.len() == CHANGES_KEPT {
            self.changes.pop_front();
        }
        self.changes.push_back((at_ms, speaking));
    }

    /// Who said the text of `stretch`, given as where it starts and ends in ms: whoever can
    /// be heard in it for longest, and otherwise whoever can be heard nearest to it.
    /// `continuing` is the speaker of the text before it, who keeps a stretch they share with
    /// another one. Text nobody can be heard near is an unknown speaker's.
    pub fn speaker(
        &self,
        stretch: Option<(f64, f64)>,
        continuing: Option<&Participant>,
    ) -> Arc<Participant> {
        stretch
            .and_then(|(start_ms, end_ms)| {
                let heard = self.heard(start_ms, end_ms);
                let longest = heard.iter().map(|(_, ms)| *ms).fold(0.0, f64::max);
                heard
                    .into_iter()
                    .filter(|(_, ms)| *ms == longest)
                    .max_by_key(|(who, _)| continuing == Some(&***who))
                    .map(|(who, _)| who)
                    .or_else(|| self.nearest(start_ms, end_ms))
            })
            .cloned()
            .unwrap_or_else(Participant::unknown)
    }

    /// How long nobody has been heard at `now_ms`: for ever before the first change.
    pub fn quiet_ms(&self, now_ms: f64) -> f64 {
        match self.changes.back() {
            Some((_, speaking)) if !speaking.is_empty() => 0.0,
            Some((at_ms, _)) => now_ms - at_ms,
            None => f64::INFINITY,
        }
    }

    /// How long somebody has been heard at `now_ms`, over silences shorter than `pause_ms`.
    pub fn unbroken_ms(&self, now_ms: f64, pause_ms: f64) -> f64 {
        let mut from_ms = None;
        for (from, to, speaking) in self.stretches() {
            if !speaking.is_empty() {
                from_ms.get_or_insert(from);
            } else if to.min(now_ms) - from >= pause_ms {
                from_ms = None;
            }
        }
        from_ms.map_or(0.0, |from| now_ms - from)
    }

    /// How long anybody can be heard between two places, in ms.
    pub fn voice_ms(&self, start_ms: f64, end_ms: f64) -> f64 {
        self.stretches()
            .filter(|(_, _, speaking)| !speaking.is_empty())
            .map(|(from, to, _)| (to.min(end_ms) - from.max(start_ms)).max(0.0))
            .sum()
    }

    /// Everyone who can be heard for `least_ms` of a stretch, which can differ by speaker, and
    /// an unknown speaker when nobody can. What a signed-in person says has their authority, so
    /// nobody is named for being heard nearby.
    pub fn speakers(
        &self,
        start_ms: f64,
        end_ms: f64,
        least_ms: impl Fn(&Participant) -> f64,
    ) -> Vec<Arc<Participant>> {
        let mut speakers: Vec<Arc<Participant>> = self
            .heard(start_ms, end_ms)
            .into_iter()
            .filter(|(who, ms)| *ms >= least_ms(who))
            .map(|(who, _)| who.clone())
            .collect();
        if speakers.is_empty() {
            speakers.push(Participant::unknown());
        }
        speakers
    }

    /// Who can be heard in a stretch, each with for how long, in the order they are first
    /// heard in it.
    fn heard(&self, start_ms: f64, end_ms: f64) -> Vec<(&Arc<Participant>, f64)> {
        let mut heard: Vec<(&Arc<Participant>, f64)> = Vec::new();
        for (from, to, speaking) in self.stretches() {
            let shared = to.min(end_ms) - from.max(start_ms);
            if shared <= 0.0 {
                continue;
            }
            for speaker in speaking {
                match heard.iter_mut().find(|(known, _)| *known == speaker) {
                    Some((_, ms)) => *ms += shared,
                    None => heard.push((speaker, shared)),
                }
            }
        }
        heard
    }

    /// Whoever can be heard nearest to a stretch.
    fn nearest(&self, start_ms: f64, end_ms: f64) -> Option<&Arc<Participant>> {
        self.stretches()
            .filter_map(|(from, to, speaking)| {
                let away = (from.max(start_ms) - to.min(end_ms)).max(0.0);
                Some((speaking.first()?, away))
            })
            .filter(|(_, away)| *away <= NEARBY_MS)
            .min_by(|(_, one), (_, other)| one.total_cmp(other))
            .map(|(who, _)| who)
    }

    /// Each stretch between two changes, with who can be heard in it. The last one is open.
    fn stretches(&self) -> impl Iterator<Item = (f64, f64, &[Arc<Participant>])> {
        let ends = self
            .changes
            .iter()
            .skip(1)
            .map(|(at, _)| *at)
            .chain(std::iter::once(f64::INFINITY));
        self.changes
            .iter()
            .zip(ends)
            .map(|((from, speaking), to)| (*from, to, speaking.as_slice()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn who(name: &str) -> Arc<Participant> {
        Arc::new(Participant {
            id: format!("id-{name}"),
            name: name.into(),
            kind: ParticipantKind::Person,
        })
    }

    /// Ada from 1 s, Susan from 3 s, nobody from 5 s and Peter from 9 s to 10 s.
    fn call() -> SpeakerTimeline {
        let mut timeline = SpeakerTimeline::default();
        timeline.change(1_000.0, vec![who("Ada")]);
        timeline.change(3_000.0, vec![who("Susan")]);
        timeline.change(5_000.0, vec![]);
        timeline.change(9_000.0, vec![who("Peter")]);
        timeline.change(10_000.0, vec![]);
        timeline
    }

    #[test]
    fn names_whoever_can_be_heard_through_most_of_a_stretch() {
        let call = call();
        for (from, to, name) in [
            (1_200.0, 1_400.0, "Ada"),
            (2_850.0, 3_050.0, "Ada"),
            (2_950.0, 3_150.0, "Susan"),
            (4_900.0, 5_900.0, "Susan"),
            (9_500.0, 9_700.0, "Peter"),
        ] {
            assert_eq!(call.speaker(Some((from, to)), None), who(name), "{from}");
        }
    }

    #[test]
    fn says_how_long_anybody_can_be_heard() {
        let call = call();
        for (from, to, ms) in [
            (0.0, 1_000.0, 0.0),
            (500.0, 1_200.0, 200.0),
            (2_500.0, 9_500.0, 3_000.0),
            (10_000.0, 60_000.0, 0.0),
        ] {
            assert_eq!(call.voice_ms(from, to), ms, "{from}");
        }
    }

    #[test]
    fn says_how_long_nobody_has_been_heard() {
        let mut call = call();
        assert_eq!(call.quiet_ms(10_500.0), 500.0);
        call.change(11_000.0, Vec::new());
        assert_eq!(call.quiet_ms(11_500.0), 1_500.0);
        call.change(12_000.0, vec![who("Ada")]);
        assert_eq!(call.quiet_ms(13_000.0), 0.0);
        assert_eq!(SpeakerTimeline::default().quiet_ms(0.0), f64::INFINITY);
    }

    #[test]
    fn says_how_long_a_sound_goes_on_without_a_pause() {
        let mut call = call();
        assert_eq!(call.unbroken_ms(4_000.0, 500.0), 3_000.0);
        assert_eq!(call.unbroken_ms(5_400.0, 500.0), 4_400.0);
        assert_eq!(call.unbroken_ms(10_500.0, 500.0), 0.0);
        call.change(10_300.0, vec![who("Ada")]);
        assert_eq!(call.unbroken_ms(10_500.0, 500.0), 1_500.0);
        assert_eq!(call.unbroken_ms(10_500.0, 300.0), 200.0);
        assert_eq!(SpeakerTimeline::default().unbroken_ms(900.0, 500.0), 0.0);
    }

    #[test]
    fn names_the_nearest_voice_for_a_stretch_nobody_can_be_heard_in() {
        let call = call();
        for (from, to, name) in [
            (400.0, 600.0, "Ada"),
            (5_600.0, 5_800.0, "Susan"),
            (8_400.0, 8_600.0, "Peter"),
        ] {
            assert_eq!(call.speaker(Some((from, to)), None), who(name), "{from}");
        }
    }

    #[test]
    fn names_everyone_who_speaks_for_a_while_in_a_stretch() {
        let mut timeline = call();
        timeline.change(12_000.0, vec![who("Ada"), who("Susan")]);
        timeline.change(12_300.0, vec![who("Ada")]);
        timeline.change(14_000.0, vec![]);
        let names = |from, to, least: &dyn Fn(&Participant) -> f64| -> Vec<String> {
            let speakers = timeline.speakers(from, to, least);
            speakers.iter().map(|who| who.name.clone()).collect()
        };
        for (from, to, who) in [
            (1_200.0, 2_900.0, &["Ada"][..]),
            (2_000.0, 5_000.0, &["Ada", "Susan"]),
            (2_900.0, 5_000.0, &["Susan"]),
            (11_000.0, 14_000.0, &["Ada", "Susan"]),
            // Nobody speaks for long enough.
            (9_900.0, 11_000.0, &["Unknown speaker"]),
            (5_500.0, 6_000.0, &["Unknown speaker"]),
        ] {
            assert_eq!(names(from, to, &|_| 200.0), who, "{from}");
        }
        // A shorter word counts for whoever needs less.
        let least = |speaker: &Participant| if speaker.name == "Susan" { 0.0 } else { 200.0 };
        for (from, who) in [(12_150.0, &["Ada", "Susan"][..]), (12_300.0, &["Ada"])] {
            assert_eq!(names(from, 14_000.0, &least), who, "{from}");
        }
    }

    #[test]
    fn gives_nobody_text_that_no_voice_can_be_heard_near() {
        let call = call();
        for continuing in [None, Some(&*who("Susan"))] {
            for stretch in [Some((7_000.0, 7_200.0)), None] {
                assert_eq!(call.speaker(stretch, continuing), Participant::unknown());
            }
        }
        // Before the call server has said who can be heard.
        let silent = SpeakerTimeline::default();
        assert_eq!(
            silent.speaker(Some((0.0, 200.0)), None),
            Participant::unknown()
        );
    }

    #[test]
    fn leaves_a_stretch_two_share_with_the_one_who_was_speaking() {
        let mut timeline = SpeakerTimeline::default();
        timeline.change(0.0, vec![who("Ada")]);
        timeline.change(2_000.0, vec![who("Ada"), who("Susan")]);
        timeline.change(3_000.0, vec![who("Susan")]);
        for name in ["Ada", "Susan"] {
            let speaker = timeline.speaker(Some((2_400.0, 2_600.0)), Some(&who(name)));
            assert_eq!(speaker, who(name));
        }
        // Once only one of them can be heard, whoever spoke before does not matter.
        let speaker = timeline.speaker(Some((3_100.0, 3_300.0)), Some(&who("Ada")));
        assert_eq!(speaker, who("Susan"));
    }

    #[test]
    fn keeps_the_last_of_the_changes_no_audio_lies_between() {
        let mut timeline = SpeakerTimeline::default();
        timeline.change(0.0, vec![who("Ada")]);
        timeline.change(1_000.0, vec![]);
        timeline.change(1_000.0, vec![who("Peter")]);
        assert_eq!(timeline.speaker(Some((900.0, 1_300.0)), None), who("Peter"));
        assert_eq!(timeline.changes.len(), 2);
    }

    #[test]
    fn forgets_the_oldest_changes_of_a_long_call() {
        let mut timeline = SpeakerTimeline::default();
        for at in 0..CHANGES_KEPT + 10 {
            timeline.change(at as f64 * 10_000.0, vec![who(&at.to_string())]);
        }
        assert_eq!(timeline.changes.len(), CHANGES_KEPT);
        assert_eq!(timeline.changes[0].0, 100_000.0);
    }
}
