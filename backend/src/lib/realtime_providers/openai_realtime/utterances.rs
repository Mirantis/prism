//! Which part of the audio given to the model each utterance holds.
//!
//! The turn detector closes an utterance when it hears that a turn is over. The runtime
//! closes the one in progress when somebody else starts to speak, and when the call ends.
//! The server commits both alike. One the detector closed has the item id that came with the
//! end of its speech, and the others come in the order the runtime closed them in.

use std::collections::VecDeque;

/// The utterances of one call, on the clock of the audio given to the model, in ms.
#[derive(Debug, Default)]
pub struct Utterances {
    /// Set while the turn detector hears speech that no committed utterance holds whole.
    in_speech: bool,
    /// Where the detector last heard speech begin.
    started_ms: f64,
    /// Where the detector last heard speech end, and in which item.
    stopped: Option<(String, f64)>,
    /// Where the last committed utterance ends.
    committed_ms: f64,
    /// Where each utterance closed by the runtime ends, until the server answers.
    closed: VecDeque<f64>,
}

impl Utterances {
    /// The detector hears speech. `at_ms` can lie before the end of the last utterance.
    pub fn speech_started(&mut self, at_ms: Option<f64>) {
        self.in_speech = true;
        self.started_ms = at_ms.unwrap_or(self.committed_ms);
    }

    /// The speech ended. The detector commits it as `item_id`, unless the runtime has closed
    /// all of it already.
    pub fn speech_stopped(&mut self, item_id: &str, at_ms: Option<f64>) {
        self.stopped = at_ms.map(|at_ms| (item_id.to_string(), at_ms));
        if at_ms.is_some_and(|at_ms| at_ms <= self.open_from_ms()) {
            self.in_speech = false;
        }
    }

    /// The runtime closes the utterance in progress at `at_ms`.
    pub fn close(&mut self, at_ms: f64) {
        self.closed.push_back(at_ms);
    }

    /// Where the audio no utterance holds yet begins.
    pub fn open_from_ms(&self) -> f64 {
        self.closed.back().copied().unwrap_or(self.committed_ms)
    }

    /// The server committed `item_id`. Answers where it begins and ends, with `given_ms` as
    /// the end of one that neither the detector nor the runtime closed.
    pub fn committed(&mut self, item_id: &str, given_ms: f64) -> (f64, f64) {
        let to_ms = match self.stopped.take_if(|(stopped, _)| stopped == item_id) {
            Some((_, at_ms)) => {
                self.in_speech = false;
                at_ms
            }
            None => self.closed.pop_front().unwrap_or_else(|| {
                self.in_speech = false;
                given_ms
            }),
        };
        let from_ms = self.started_ms.max(self.committed_ms).min(to_ms);
        self.committed_ms = to_ms;
        (from_ms, to_ms)
    }

    /// The server had no audio for the oldest utterance the runtime closed: the detector
    /// closed it first.
    pub fn refused(&mut self) {
        self.closed.pop_front();
    }

    /// Whether the detector hears speech that no committed utterance holds whole.
    pub fn in_speech(&self) -> bool {
        self.in_speech
    }

    /// Whether the server has yet to answer for an utterance the runtime closed.
    pub fn closing(&self) -> bool {
        !self.closed.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The orders below are those a live session sends.
    #[test]
    fn an_utterance_the_detector_closes_ends_where_its_speech_did() {
        let mut utterances = Utterances::default();
        utterances.speech_started(Some(692.0));
        assert!(utterances.in_speech());
        utterances.speech_stopped("u1", Some(4_080.0));
        assert_eq!(utterances.committed("u1", 4_220.0), (692.0, 4_080.0));
        assert!(!utterances.in_speech());
        assert_eq!(utterances.open_from_ms(), 4_080.0);
        // The speech after it can start with audio the first one holds.
        utterances.speech_started(Some(3_796.0));
        utterances.speech_stopped("u2", Some(6_300.0));
        assert_eq!(utterances.committed("u2", 6_400.0), (4_080.0, 6_300.0));
    }

    #[test]
    fn an_utterance_the_runtime_closes_ends_where_it_was_closed() {
        let mut utterances = Utterances::default();
        utterances.speech_started(Some(692.0));
        // The detector hears one speech through three of them.
        for at_ms in [4_080.0, 6_840.0, 9_140.0] {
            utterances.close(at_ms);
            assert_eq!(utterances.open_from_ms(), at_ms);
        }
        assert_eq!(utterances.committed("u1", 9_160.0), (692.0, 4_080.0));
        assert_eq!(utterances.committed("u2", 9_160.0), (4_080.0, 6_840.0));
        assert!(utterances.closing());
        assert_eq!(utterances.committed("u3", 9_200.0), (6_840.0, 9_140.0));
        assert!(!utterances.closing() && utterances.in_speech());
        utterances.speech_stopped("u4", Some(11_000.0));
        assert_eq!(utterances.committed("u4", 11_100.0), (9_140.0, 11_000.0));
    }

    #[test]
    fn tells_apart_what_the_detector_and_the_runtime_close_at_one_moment() {
        // The detector is first, so the server has nothing left for the runtime.
        let mut utterances = Utterances::default();
        utterances.speech_started(Some(300.0));
        utterances.close(2_840.0);
        utterances.speech_stopped("u1", Some(2_820.0));
        assert_eq!(utterances.committed("u1", 2_940.0), (300.0, 2_820.0));
        utterances.refused();
        assert_eq!(utterances.open_from_ms(), 2_820.0);
        // The runtime is first, so the detector commits nothing for the end it heard.
        utterances.speech_started(Some(2_532.0));
        utterances.close(5_420.0);
        assert_eq!(utterances.committed("u2", 5_480.0), (2_820.0, 5_420.0));
        utterances.speech_stopped("u3", Some(5_420.0));
        assert!(!utterances.in_speech());
        utterances.speech_started(Some(5_136.0));
        utterances.close(7_000.0);
        assert_eq!(utterances.committed("u4", 7_100.0), (5_420.0, 7_000.0));
    }

    #[test]
    fn an_utterance_nobody_is_known_to_have_closed_ends_with_the_audio_given() {
        let mut utterances = Utterances::default();
        assert_eq!(utterances.committed("u1", 1_500.0), (0.0, 1_500.0));
        utterances.speech_started(None);
        utterances.speech_stopped("u2", None);
        assert_eq!(utterances.committed("u2", 3_000.0), (1_500.0, 3_000.0));
        assert!(!utterances.in_speech());
    }
}
