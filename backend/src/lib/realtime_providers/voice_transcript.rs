//! The words of a voice chat, in the order they were said, for the conversation the call
//! continues.
//!
//! A provider learns the words late and out of order: a transcript trails its audio, and
//! the person's words can arrive after the agent has started to answer them. Each provider
//! puts what it learns into one of the two orderings here and hands the listener what they
//! release: `TimedTranscript` for a session whose transcripts carry audio timestamps, and
//! `ItemTranscript` for one whose transcripts name the conversation item they belong to.

use std::collections::VecDeque;

use crate::lib::realtime_providers::speaker_timeline::{Participant, Speaker};

/// Told about the words of a call. Captions arrive as the words do; the rest arrives once,
/// in spoken order. `by` is who said them on a group's call, and `None` on a call with one
/// person.
pub trait VoiceTranscript: Send + Sync {
    /// What `by` has said of the utterance in progress.
    fn listening(&self, by: Option<&Participant>, text: &str);
    /// What the agent has said of its answer in progress, and how many of those
    /// characters the person has heard.
    fn speaking(&self, text: &str, heard: usize);
    /// `by` finished an utterance.
    fn heard(&self, by: Option<&Participant>, text: &str);
    /// The agent started a tool call.
    fn tool_started(&self);
    /// The agent finished a stretch of speech; `text` is what the person heard of it.
    fn said(&self, text: &str);
    /// The call was given message `mark` here, so what the agent says next answers it.
    fn told(&self, _mark: u64) {}
}

/// One released part of the call, in spoken order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Spoken {
    Heard(Speaker, String),
    ToolStarted,
    Said(String),
    Told(u64),
}

impl Spoken {
    /// Hand this to the listener.
    pub fn tell(self, transcript: &dyn VoiceTranscript) {
        match self {
            Spoken::Heard(by, text) => transcript.heard(by.as_deref(), &text),
            Spoken::ToolStarted => transcript.tool_started(),
            Spoken::Said(text) => transcript.said(&text),
            Spoken::Told(mark) => transcript.told(mark),
        }
    }
}

/// Hand each part, in order, to the listener.
pub fn tell(transcript: &dyn VoiceTranscript, spoken: Vec<Spoken>) {
    for part in spoken {
        part.tell(transcript);
    }
}

/// Bytes of the model's pcm16 at 24 kHz in one ms.
pub const MODEL_BYTES_PER_MS: f64 = 48.0;

/// How long a timed piece waits after it arrives before it is released, in ms of the
/// call's audio clock. The two speakers' transcripts arrive with lags that differ by less
/// than this, so a piece this old has every piece that began before it in front of it.
pub const SETTLE_MS: f64 = 2_500.0;

/// How long after the last words arrived an utterance nothing follows is complete. A
/// speaker who pauses longer starts a new one.
pub const QUIET_MS: f64 = 3_000.0;

/// Someone's words that begin this soon after their last ones continue them, though the
/// agent began speaking in between: the agent can start before they have finished.
pub const CONTINUE_MS: f64 = 1_000.0;

/// A gap this long between the starts of the agent's words is a pause in its speech. A
/// tool call goes in the agent's next pause, as the call runs beside the words it is saying.
pub const PAUSE_MS: f64 = 1_000.0;

/// After the end of a sentence, a gap this long is a pause too.
pub const SENTENCE_PAUSE_MS: f64 = 300.0;

/// Whose words a call holds: the agent's, or those of someone it hears.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Side {
    Heard(Speaker),
    Agent,
}

#[derive(Debug, Clone)]
enum PieceKind {
    Words(Side, String),
    /// A tool call, which has no words of its own.
    Tool,
}

#[derive(Debug, Clone)]
struct Piece {
    /// Where the words begin on the session's timeline.
    start_ms: f64,
    /// When they arrived, on the call's audio clock.
    arrived_ms: f64,
    kind: PieceKind,
}

/// Transcript pieces stamped on the session's timeline, put in order once they have
/// settled. Consecutive pieces of one speaker are one utterance; a tool call or another
/// speaker ends it.
#[derive(Debug, Default)]
pub struct TimedTranscript {
    pending: Vec<Piece>,
    /// Tool calls not placed yet, each as the latest start of the words received before it.
    tools: Vec<f64>,
    utterance: Option<(Side, String)>,
    /// Where the last piece released began.
    last_ms: f64,
    /// Where the agent's last released words began, and whether they end a sentence.
    last_agent: Option<(f64, bool)>,
    /// The latest start of any words received.
    latest_ms: f64,
    /// When the last words arrived.
    arrived_ms: f64,
    /// When the open utterance's first words arrived.
    utterance_arrived_ms: f64,
    /// Messages given to the call and not answered yet, with when each was given.
    told: Vec<(u64, f64)>,
    /// The least and the most an agent piece has arrived after its stamp. The stamps run
    /// on another timeline, so only the difference measures how late words can arrive.
    agent_lag_ms: Option<(f64, f64)>,
    /// Set at the hang-up: the last stamp of the agent's words whose audio had played.
    agent_heard_until: Option<f64>,
    /// The sound tags in the words heard, which arrive as one transcript.
    heard_tags: SoundTags,
    /// Who said the piece the last tag opened in.
    tag_by: Speaker,
}

impl TimedTranscript {
    /// Words `by` said that begin at `start_ms`, arriving at `clock_ms`. A piece left with no
    /// letter or digit once its sound tags are removed is dropped.
    pub fn heard(&mut self, by: Speaker, text: &str, start_ms: f64, clock_ms: f64) {
        if text.contains('[') {
            self.tag_by = by.clone();
        }
        let after_space = self.heard_tags.after_space;
        let words = self.heard_tags.strip(text);
        if words != text && !words.chars().any(char::is_alphanumeric) {
            // Its whitespace was never given out.
            self.heard_tags.after_space = after_space;
            return;
        }
        // The mark that ends a sentence arrives with the words after it.
        if let Some(last) = self.last_heard()
            && *last != by
            && let Some((mark, rest)) = closing_mark(&words)
        {
            let last = Side::Heard(last.clone());
            self.push(last, mark, start_ms, clock_ms);
            if !rest.is_empty() {
                self.push(Side::Heard(by), &format!(" {rest}"), start_ms, clock_ms);
            }
            return;
        }
        self.push(Side::Heard(by), &words, start_ms, clock_ms);
    }

    /// The agent's words that begin at `start_ms`, arriving at `clock_ms`.
    pub fn agent(&mut self, text: &str, start_ms: f64, clock_ms: f64) {
        self.push(Side::Agent, text, start_ms, clock_ms);
    }

    /// The agent started a tool call. It goes after the words received so far, at the next
    /// pause in the agent's speech or before the next words it hears.
    pub fn tool(&mut self) {
        self.tools.push(self.latest_ms);
    }

    /// The person hung up when the audio up to `heard_ms` on the call's clock had played.
    /// The agent's words not released yet, and those that arrive later, are kept when they
    /// were heard. A piece arrives after its audio, and the least lag measured is the
    /// shortest such delay. So a piece stamped the least lag or more before `heard_ms` was
    /// heard.
    pub fn hang_up(&mut self, heard_ms: f64) {
        let until = self
            .agent_lag_ms
            .map_or(f64::NEG_INFINITY, |(least, _)| heard_ms - least);
        self.agent_heard_until = Some(until);
        self.pending.retain(|piece| {
            !matches!(piece.kind, PieceKind::Words(Side::Agent, _)) || piece.start_ms <= until
        });
    }

    /// The call was given message `mark` at `clock_ms`. The agent answers it with an
    /// utterance whose first words arrive `SETTLE_MS`, plus how much later than others the
    /// agent's words have arrived, or more after that: words arriving sooner can have been
    /// spoken before it.
    pub fn told(&mut self, mark: u64, clock_ms: f64) {
        self.told.push((mark, clock_ms));
    }

    /// The words not released yet, in spoken order, joined for each side that has some.
    pub fn captions(&self) -> Vec<(Side, String)> {
        let mut pieces: Vec<&Piece> = self.pending.iter().collect();
        pieces.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
        let pending = pieces.into_iter().filter_map(|piece| match &piece.kind {
            PieceKind::Words(side, words) => Some((side, words)),
            PieceKind::Tool => None,
        });
        let mut captions: Vec<(Side, String)> = Vec::new();
        for (side, words) in self
            .utterance
            .iter()
            .map(|(side, words)| (side, words))
            .chain(pending)
        {
            match captions.iter_mut().find(|(known, _)| known == side) {
                Some((_, caption)) => caption.push_str(words),
                None => captions.push((side.clone(), words.clone())),
            }
        }
        captions.retain_mut(|(_, caption)| {
            *caption = caption.trim().to_string();
            !caption.is_empty()
        });
        captions
    }

    /// The last speaker heard, whose words go on until another's begin.
    pub fn last_heard(&self) -> Option<&Speaker> {
        let pending = self.pending.iter().filter_map(|piece| match &piece.kind {
            PieceKind::Words(Side::Heard(by), _) => Some((piece.start_ms, by)),
            _ => None,
        });
        match pending.max_by(|(a, _), (b, _)| a.total_cmp(b)) {
            Some((_, by)) => Some(by),
            None => match &self.utterance {
                Some((Side::Heard(by), _)) => Some(by),
                _ => None,
            },
        }
    }

    fn push(&mut self, side: Side, text: &str, start_ms: f64, clock_ms: f64) {
        if side == Side::Agent {
            match self.agent_heard_until {
                Some(until) if start_ms > until => return,
                // The clock stops at the hang-up, so lag is measured only before it.
                Some(_) => {}
                None => {
                    let lag = clock_ms - start_ms;
                    self.agent_lag_ms = Some(match self.agent_lag_ms {
                        Some((least, most)) => (least.min(lag), most.max(lag)),
                        None => (lag, lag),
                    });
                }
            }
        }
        self.latest_ms = self.latest_ms.max(start_ms);
        self.arrived_ms = clock_ms;
        self.pending.push(Piece {
            start_ms,
            arrived_ms: clock_ms,
            kind: PieceKind::Words(side, text.to_string()),
        });
    }

    /// What has settled by `clock_ms`. An utterance is released when what follows it is,
    /// or when nothing has arrived for `QUIET_MS`.
    pub fn release(&mut self, clock_ms: f64) -> Vec<Spoken> {
        let mut spoken = self.take(|piece| piece.arrived_ms + SETTLE_MS <= clock_ms);
        if self.pending.is_empty() && self.arrived_ms + QUIET_MS <= clock_ms {
            spoken.extend(self.close_with_tools());
        }
        spoken
    }

    /// Everything, for a call that ended.
    pub fn finish(&mut self) -> Vec<Spoken> {
        let held = self.heard_tags.finish();
        if held.chars().any(char::is_alphanumeric) {
            let (start_ms, clock_ms) = (self.latest_ms, self.arrived_ms);
            let by = Side::Heard(self.tag_by.take());
            self.push(by, &held, start_ms, clock_ms);
        }
        let mut spoken = self.take(|_| true);
        spoken.extend(self.close_with_tools());
        spoken
    }

    fn take(&mut self, settled: impl Fn(&Piece) -> bool) -> Vec<Spoken> {
        // Stable, so pieces stamped alike keep the order they arrived in.
        self.pending
            .sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
        self.join_split_words();
        self.place_tools();
        let count = self
            .pending
            .iter()
            .take_while(|piece| settled(piece))
            .count();
        let mut spoken = Vec::new();
        for piece in self.pending.drain(..count).collect::<Vec<_>>() {
            self.last_ms = piece.start_ms;
            match piece.kind {
                PieceKind::Tool => {
                    spoken.extend(self.close());
                    spoken.push(Spoken::ToolStarted);
                }
                PieceKind::Words(side, text) => {
                    if side == Side::Agent {
                        self.last_agent = Some((piece.start_ms, ends_a_sentence(&text)));
                    }
                    match &mut self.utterance {
                        Some((current, words)) if *current == side => words.push_str(&text),
                        _ => {
                            spoken.extend(self.close());
                            self.utterance = Some((side, text));
                            self.utterance_arrived_ms = piece.arrived_ms;
                        }
                    }
                }
            }
        }
        spoken
    }

    /// Put each tool call before the first piece after the words received before it that
    /// was heard or follows a pause in the agent's speech. A call with no such piece yet
    /// waits for one.
    fn place_tools(&mut self) {
        while let Some(&after_ms) = self.tools.first() {
            let mut previous_agent = self.last_agent;
            let mut at = None;
            for (index, piece) in self.pending.iter().enumerate() {
                let PieceKind::Words(side, text) = &piece.kind else {
                    continue;
                };
                let boundary = match side {
                    Side::Heard(_) => true,
                    Side::Agent => previous_agent.is_none_or(|(previous_ms, sentence_end)| {
                        let gap = piece.start_ms - previous_ms;
                        gap >= PAUSE_MS || (sentence_end && gap >= SENTENCE_PAUSE_MS)
                    }),
                };
                if boundary && piece.start_ms > after_ms {
                    at = Some(index);
                    break;
                }
                if *side == Side::Agent {
                    previous_agent = Some((piece.start_ms, ends_a_sentence(text)));
                }
            }
            let Some(at) = at else {
                return;
            };
            self.tools.remove(0);
            let placed = Piece {
                start_ms: self.pending[at].start_ms,
                arrived_ms: self.pending[at].arrived_ms,
                kind: PieceKind::Tool,
            };
            self.pending.insert(at, placed);
        }
    }

    /// Close the utterance, after the tool calls no pause came after, which ran during it.
    fn close_with_tools(&mut self) -> Vec<Spoken> {
        let mut spoken: Vec<Spoken> = std::mem::take(&mut self.tools)
            .into_iter()
            .map(|_| Spoken::ToolStarted)
            .collect();
        spoken.extend(self.close());
        spoken
    }

    /// Move a piece of someone's words back to their previous one when only the agent's words
    /// lie between and it began within `CONTINUE_MS`. It takes that piece's stamp, so a later
    /// sort keeps it there.
    fn join_split_words(&mut self) {
        let mut previous = match &self.utterance {
            Some((Side::Heard(by), _)) => Some((by.clone(), None, self.last_ms)),
            _ => None,
        };
        let mut index = 0;
        while index < self.pending.len() {
            match &self.pending[index].kind {
                PieceKind::Tool => previous = None,
                PieceKind::Words(Side::Agent, _) => {}
                PieceKind::Words(Side::Heard(by), _) => {
                    let by = by.clone();
                    let start_ms = self.pending[index].start_ms;
                    let to = match &previous {
                        Some((last, at, previous_ms))
                            if *last == by && start_ms - previous_ms < CONTINUE_MS =>
                        {
                            at.map_or(0, |at: usize| at + 1)
                        }
                        _ => index,
                    };
                    if to < index {
                        let mut piece = self.pending.remove(index);
                        piece.start_ms = to
                            .checked_sub(1)
                            .map_or(self.last_ms, |before| self.pending[before].start_ms);
                        self.pending.insert(to, piece);
                    }
                    let previous_ms = self.pending[to].start_ms.max(start_ms);
                    previous = Some((by, Some(to), previous_ms));
                }
            }
            index += 1;
        }
    }

    /// The open utterance, after the messages it answers.
    fn close(&mut self) -> Vec<Spoken> {
        let Some((side, words)) = self.utterance.take() else {
            return Vec::new();
        };
        let words = words.trim();
        // A stray mark, such as a question mark stamped after its sentence, is no utterance.
        if !words.chars().any(char::is_alphanumeric) {
            return Vec::new();
        }
        if let Side::Heard(by) = side {
            return vec![Spoken::Heard(by, words.to_string())];
        }
        let began_ms = self.utterance_arrived_ms;
        let spread_ms = self.agent_lag_ms.map_or(0.0, |(least, most)| most - least);
        let mut spoken = Vec::new();
        self.told.retain(|(mark, at_ms)| {
            let answers = began_ms >= at_ms + SETTLE_MS + spread_ms;
            if answers {
                spoken.push(Spoken::Told(*mark));
            }
            !answers
        });
        spoken.push(Spoken::Said(words.to_string()));
        spoken
    }
}

/// The longest sound tag, such as `[clears throat]`. A `[` with no `]` within this many
/// characters opens no tag, and its text is kept as words.
const TAG_CHARS: usize = 40;

/// Removes the sound tags a transcription writes, such as `[laugh]`, from one speaker's
/// words. A tag can span pieces, so the state is kept from one piece to the next.
#[derive(Debug, Default)]
pub struct SoundTags {
    /// The text of an open tag after its `[`.
    tag: Option<String>,
    /// Whether the words given out so far end with whitespace.
    after_space: bool,
    /// Whether a tag closed since the last word, so whitespace that follows is kept once.
    after_tag: bool,
}

impl SoundTags {
    /// The words of one transcript in full, without its tags. A transcript left with no
    /// letter or digit once its tags are removed gives an empty string.
    pub fn strip_all(text: &str) -> String {
        let mut tags = SoundTags::default();
        let mut words = tags.strip(text);
        words.push_str(&tags.finish());
        if words != text && !words.chars().any(char::is_alphanumeric) {
            words.clear();
        }
        words
    }

    /// The words of `piece` without its tags. A tag still open holds its text back.
    pub fn strip(&mut self, piece: &str) -> String {
        let mut words = String::with_capacity(piece.len());
        for c in piece.chars() {
            match (&mut self.tag, c) {
                (None, '[') => self.tag = Some(String::new()),
                // A stray `]` is part of no word.
                (None, ']') => {}
                (Some(_), ']') => {
                    self.tag = None;
                    self.after_tag = true;
                }
                (Some(tag), c) => {
                    tag.push(c);
                    if tag.chars().count() > TAG_CHARS || matches!(c, '.' | '?' | '!') {
                        let text = self.tag.take().unwrap_or_default();
                        for c in text.chars() {
                            self.give(&mut words, c);
                        }
                    }
                }
                (None, c) => self.give(&mut words, c),
            }
        }
        words
    }

    /// The text of a tag still open when the words end, which was no tag.
    pub fn finish(&mut self) -> String {
        let mut words = String::new();
        for c in self.tag.take().unwrap_or_default().chars() {
            self.give(&mut words, c);
        }
        words
    }

    fn give(&mut self, words: &mut String, c: char) {
        if c.is_whitespace() {
            if self.after_tag && self.after_space {
                return;
            }
            self.after_space = true;
        } else {
            self.after_space = false;
            self.after_tag = false;
        }
        words.push(c);
    }
}

/// The marks `text` begins with that close what was said before it, and the words after them.
/// A mark that is part of a word, as in `.5`, closes nothing.
fn closing_mark(text: &str) -> Option<(&str, &str)> {
    const WIDE: [char; 4] = ['。', '、', '？', '！'];
    let text = text.trim_start();
    let rest = text
        .trim_start_matches(['.', ',', '?', '!', ';', ':', '…'])
        .trim_start_matches(WIDE);
    let mark = &text[..text.len() - rest.len()];
    // No space follows a mark as wide as the characters around it.
    let closes = rest.is_empty() || rest.starts_with(char::is_whitespace) || mark.ends_with(WIDE);
    (!mark.is_empty() && closes).then(|| (mark, rest.trim_start()))
}

fn ends_a_sentence(text: &str) -> bool {
    text.trim_end().ends_with(['.', '?', '!'])
}

#[derive(Debug, Clone)]
enum Entry {
    /// An utterance `by` finished. `None` until its transcript arrives; dropped when it has
    /// none.
    Heard {
        item_id: String,
        by: Speaker,
        text: Option<String>,
    },
    /// An audio item the agent speaks, done when its response ends or it is cut, and played
    /// when the person has heard all of its audio or it is cut.
    Agent {
        item_id: String,
        text: String,
        done: bool,
        played: bool,
    },
    Tool,
    /// The call was given a message here.
    Told(u64),
}

/// Transcript parts that name their conversation item, released in the order the items
/// began. An utterance heard waits for its transcript, which can arrive after the answer to
/// it has started.
#[derive(Debug, Default)]
pub struct ItemTranscript {
    entries: VecDeque<Entry>,
    /// The agent's recent items released or cut, which take no more words.
    ended: VecDeque<String>,
    /// The recent utterances heard, so one committed twice is kept once.
    committed: VecDeque<String>,
}

/// How many recent item ids `ItemTranscript` remembers of each kind.
const ITEMS_KEPT: usize = 32;

fn remember(ids: &mut VecDeque<String>, item_id: &str) {
    if ids.len() == ITEMS_KEPT {
        ids.pop_front();
    }
    ids.push_back(item_id.to_string());
}

impl ItemTranscript {
    /// `by` finished an utterance, which will be transcribed.
    pub fn heard_committed(&mut self, item_id: &str, by: Speaker) {
        // An utterance with no id can never be given its words.
        if item_id.is_empty() || self.committed.iter().any(|id| id == item_id) {
            return;
        }
        remember(&mut self.committed, item_id);
        self.entries.push_back(Entry::Heard {
            item_id: item_id.to_string(),
            by,
            text: None,
        });
    }

    /// Whether an utterance heard waits for its transcript.
    pub fn awaiting_heard(&self) -> bool {
        self.entries
            .iter()
            .any(|entry| matches!(entry, Entry::Heard { text: None, .. }))
    }

    /// Who said the utterance `item_id`, while it waits to be released.
    pub fn speaker_of(&self, item_id: &str) -> Option<&Speaker> {
        let item_id = self.waiting_for(item_id);
        self.entries.iter().find_map(|entry| match entry {
            Entry::Heard {
                item_id: id, by, ..
            } if *id == item_id => Some(by),
            _ => None,
        })
    }

    /// The utterance a transcript of `item_id` is for. The words of one the hang-up closed can
    /// come under an id the server gave no utterance, so they are for the only one that waits.
    fn waiting_for(&self, item_id: &str) -> String {
        let mut waiting = self.entries.iter().filter_map(|entry| match entry {
            Entry::Heard {
                item_id,
                text: None,
                ..
            } => Some(item_id),
            _ => None,
        });
        let known = self.committed.iter().any(|id| id == item_id);
        match (waiting.next(), waiting.next()) {
            (Some(only), None) if !known => only.clone(),
            _ => item_id.to_string(),
        }
    }

    /// An utterance's transcript; empty for one that has no words or is not kept.
    pub fn heard_text(&mut self, item_id: &str, text: &str) {
        let text = SoundTags::strip_all(text);
        let item_id = self.waiting_for(item_id);
        for entry in &mut self.entries {
            if let Entry::Heard {
                item_id: id,
                text: slot,
                ..
            } = entry
                && *id == item_id
            {
                *slot = Some(text.clone());
            }
        }
    }

    /// A piece of what the agent says in `item_id`. Answers the item's text so far.
    /// A cut item takes no more words, and neither does one released or cut recently.
    pub fn agent_text(&mut self, item_id: &str, delta: &str) -> String {
        if let Some(Entry::Agent { text, done, .. }) = self.agent_entry(item_id) {
            if !*done {
                text.push_str(delta);
            }
            return text.clone();
        }
        if self.ended.iter().any(|id| id == item_id) {
            return String::new();
        }
        self.entries.push_back(Entry::Agent {
            item_id: item_id.to_string(),
            text: delta.to_string(),
            done: false,
            played: false,
        });
        delta.to_string()
    }

    /// The agent's item was cut after `played_ms` of its `total_ms` of audio: it keeps the
    /// words heard by then, to the last whole one.
    pub fn agent_cut(&mut self, item_id: &str, played_ms: f64, total_ms: f64) {
        if let Some(Entry::Agent {
            text, done, played, ..
        }) = self.agent_entry(item_id)
            // An item heard to its end keeps its words.
            && !*played
        {
            *text = heard_part(text, heard_chars(text, played_ms, total_ms));
            *done = true;
            *played = true;
        }
    }

    /// Playback stopped: an item none of whose audio was played keeps no words.
    pub fn cut_unplayed(&mut self) {
        for entry in &mut self.entries {
            if let Entry::Agent {
                text, done, played, ..
            } = entry
                && !*played
            {
                text.clear();
                *done = true;
                *played = true;
            }
        }
    }

    /// The agent's items whose response ended and whose audio is still playing.
    pub fn awaiting_playback(&self) -> Vec<String> {
        self.entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Agent {
                    item_id,
                    done: true,
                    played: false,
                    ..
                } => Some(item_id.clone()),
                _ => None,
            })
            .collect()
    }

    /// Whether the item is still waiting to be released.
    pub fn holds(&self, item_id: &str) -> bool {
        self.entries.iter().any(|entry| {
            matches!(entry, Entry::Agent { item_id: id, .. } | Entry::Heard { item_id: id, .. } if id == item_id)
        })
    }

    /// The person has heard all of the item's audio.
    pub fn played(&mut self, item_id: &str) {
        if let Some(Entry::Agent { played, .. }) = self.agent_entry(item_id) {
            *played = true;
        }
    }

    /// The agent started a tool call.
    pub fn tool(&mut self) {
        self.entries.push_back(Entry::Tool);
    }

    /// The call was given message `mark`, after the items begun so far.
    pub fn told(&mut self, mark: u64) {
        self.entries.push_back(Entry::Told(mark));
    }

    /// A response ended, so every item the agent was speaking is complete.
    pub fn response_done(&mut self) {
        for entry in &mut self.entries {
            if let Entry::Agent { done, .. } = entry {
                *done = true;
            }
        }
    }

    /// What is complete, up to the first part still waiting.
    pub fn release(&mut self) -> Vec<Spoken> {
        let mut spoken = Vec::new();
        while let Some(entry) = self.entries.front() {
            let ready = match entry {
                Entry::Heard { text, .. } => text.is_some(),
                Entry::Agent { done, played, .. } => *done && *played,
                Entry::Tool | Entry::Told(_) => true,
            };
            if !ready {
                break;
            }
            let entry = self.entries.pop_front();
            if let Some(Entry::Agent { item_id, .. }) = &entry {
                remember(&mut self.ended, item_id);
            }
            spoken.extend(entry.and_then(Self::spoken));
        }
        spoken
    }

    /// Everything known, for a call that ended. An utterance never transcribed is left out.
    pub fn finish(&mut self) -> Vec<Spoken> {
        self.entries.drain(..).filter_map(Self::spoken).collect()
    }

    fn agent_entry(&mut self, item_id: &str) -> Option<&mut Entry> {
        self.entries
            .iter_mut()
            .find(|entry| matches!(entry, Entry::Agent { item_id: id, .. } if id == item_id))
    }

    fn spoken(entry: Entry) -> Option<Spoken> {
        match entry {
            Entry::Heard { by, text, .. } => {
                let text = text?.trim().to_string();
                (!text.is_empty()).then_some(Spoken::Heard(by, text))
            }
            Entry::Agent { text, .. } => {
                let text = text.trim().to_string();
                (!text.is_empty()).then_some(Spoken::Said(text))
            }
            Entry::Tool => Some(Spoken::ToolStarted),
            Entry::Told(mark) => Some(Spoken::Told(mark)),
        }
    }
}

/// The first `heard` characters of `text`, ending on the last whole word. In a script
/// written without spaces between words, each character counts as a word.
pub fn heard_part(text: &str, heard: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if heard >= chars.len() {
        return text.to_string();
    }
    // The word under the cut was not finished, so it goes. A word ends before a space, and
    // before and after each character of an unspaced script.
    let end = (1..=heard)
        .rev()
        .find(|&at| chars[at].is_whitespace() || unspaced(chars[at]) || unspaced(chars[at - 1]))
        .unwrap_or(0);
    chars[..end]
        .iter()
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// Whether `c` belongs to a script written without spaces between words: Thai, and the
/// Chinese and Japanese characters, kana and punctuation.
fn unspaced(c: char) -> bool {
    matches!(
        c,
        '\u{0E00}'..='\u{0E7F}'
            | '\u{3000}'..='\u{30FF}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{FF00}'..='\u{FFEF}'
    )
}

/// How many characters of `text` were heard when `played_ms` of its `total_ms` of audio
/// had played. Speech is taken as even across the audio, and words with no audio yet are
/// unheard.
pub fn heard_chars(text: &str, played_ms: f64, total_ms: f64) -> usize {
    let length = text.chars().count();
    if total_ms <= 0.0 {
        return 0;
    }
    if played_ms >= total_ms {
        return length;
    }
    ((played_ms.max(0.0) / total_ms) * length as f64).floor() as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lib::realtime_providers::speaker_timeline::ParticipantKind;

    #[test]
    fn orders_pieces_by_where_they_began_once_they_have_settled() {
        let mut transcript = TimedTranscript::default();
        transcript.heard(None, " Are they merged", 4_200.0, 5_000.0);
        transcript.agent(" Sure—", 6_800.0, 7_600.0);
        // The person's last word arrives after the agent began, stamped before it.
        transcript.heard(None, " now?", 6_000.0, 7_800.0);
        transcript.agent("go ahead.", 7_000.0, 7_900.0);
        assert_eq!(transcript.release(10_200.0), vec![]);
        assert_eq!(
            transcript.release(10_400.0),
            vec![Spoken::Heard(None, "Are they merged now?".into())]
        );
        assert_eq!(
            transcript.finish(),
            vec![Spoken::Said("Sure—go ahead.".into())]
        );
    }

    #[test]
    fn puts_a_tool_call_in_the_next_pause_of_the_agents_speech() {
        let mut transcript = TimedTranscript::default();
        transcript.heard(None, " What time is it?", 0.0, 1_000.0);
        transcript.agent(" Sure, checking", 3_800.0, 5_500.0);
        transcript.tool();
        transcript.agent(" the clock now.", 4_200.0, 5_900.0);
        transcript.agent(" It's two.", 6_200.0, 8_200.0);
        assert_eq!(
            transcript.finish(),
            vec![
                Spoken::Heard(None, "What time is it?".into()),
                Spoken::Said("Sure, checking the clock now.".into()),
                Spoken::ToolStarted,
                Spoken::Said("It's two.".into()),
            ]
        );
    }

    #[test]
    fn puts_a_tool_call_before_the_persons_next_words() {
        let mut transcript = TimedTranscript::default();
        transcript.heard(None, " Hi.", 0.0, 500.0);
        transcript.agent(" One sec", 1_000.0, 1_500.0);
        transcript.tool();
        transcript.agent(" now.", 1_300.0, 1_800.0);
        transcript.heard(None, " Hello?", 2_400.0, 2_900.0);
        assert_eq!(
            transcript.finish(),
            vec![
                Spoken::Heard(None, "Hi.".into()),
                Spoken::Said("One sec now.".into()),
                Spoken::ToolStarted,
                Spoken::Heard(None, "Hello?".into()),
            ]
        );
    }

    #[test]
    fn puts_a_tool_call_after_the_sentence_the_agent_was_saying() {
        let mut transcript = TimedTranscript::default();
        transcript.agent(" Let me check", 0.0, 1_500.0);
        transcript.tool();
        transcript.agent(" the clock.", 300.0, 1_800.0);
        transcript.agent(" It's", 900.0, 2_400.0);
        transcript.agent(" two.", 1_100.0, 2_600.0);
        assert_eq!(
            transcript.finish(),
            vec![
                Spoken::Said("Let me check the clock.".into()),
                Spoken::ToolStarted,
                Spoken::Said("It's two.".into()),
            ]
        );
    }

    #[test]
    fn counts_a_tool_call_no_pause_followed_in_the_utterance_it_ran_in() {
        let mut transcript = TimedTranscript::default();
        transcript.agent(" Let me look", 0.0, 1_000.0);
        transcript.tool();
        assert_eq!(transcript.release(3_600.0), vec![]);
        assert_eq!(
            transcript.release(4_000.0),
            vec![Spoken::ToolStarted, Spoken::Said("Let me look".into())]
        );
        transcript.agent(" Found it.", 9_000.0, 9_500.0);
        assert_eq!(transcript.finish(), vec![Spoken::Said("Found it.".into())]);
    }

    #[test]
    fn counts_a_message_answered_by_words_that_arrive_long_enough_after_it() {
        let mut transcript = TimedTranscript::default();
        transcript.agent(" It is two", 0.0, 1_000.0);
        transcript.told(1, 1_200.0);
        // Spoken before the message, though it arrives after it.
        transcript.agent(" o'clock.", 300.0, 2_000.0);
        transcript.heard(None, " Thanks.", 2_500.0, 3_000.0);
        // Within `SETTLE_MS` of the message, so it may have begun before it.
        transcript.agent(" Sure.", 3_000.0, 3_500.0);
        transcript.heard(None, " Okay.", 4_500.0, 5_000.0);
        transcript.agent(" It is Wednesday.", 5_500.0, 6_000.0);
        assert_eq!(
            transcript.finish(),
            vec![
                Spoken::Said("It is two o'clock.".into()),
                Spoken::Heard(None, "Thanks.".into()),
                Spoken::Said("Sure.".into()),
                Spoken::Heard(None, "Okay.".into()),
                Spoken::Told(1),
                Spoken::Said("It is Wednesday.".into()),
            ]
        );
    }

    #[test]
    fn does_not_count_words_that_arrive_late_as_an_answer() {
        let mut transcript = TimedTranscript::default();
        transcript.agent(" It is two.", 0.0, 1_000.0);
        transcript.heard(None, " And the date?", 8_000.0, 8_500.0);
        transcript.told(1, 10_000.0);
        // Begun before the message, and its words arrive 1.8 s later than usual.
        transcript.agent(" Let me see.", 9_800.0, 12_600.0);
        assert_eq!(
            transcript.finish(),
            vec![
                Spoken::Said("It is two.".into()),
                Spoken::Heard(None, "And the date?".into()),
                Spoken::Said("Let me see.".into()),
            ]
        );
    }

    #[test]
    fn closes_the_open_utterance_when_something_follows_it_or_it_goes_quiet() {
        let mut transcript = TimedTranscript::default();
        transcript.agent(" Hello", 0.0, 500.0);
        transcript.agent(" there.", 200.0, 700.0);
        assert_eq!(transcript.release(3_000.0), vec![]);
        transcript.heard(None, " Hi.", 1_500.0, 3_100.0);
        transcript.agent(" Bye.", 4_000.0, 5_000.0);
        assert_eq!(
            transcript.release(5_600.0),
            vec![Spoken::Said("Hello there.".into())]
        );
        // Nothing arrives after the agent's last words, so they close once it is quiet.
        assert_eq!(
            transcript.release(8_000.0),
            vec![
                Spoken::Heard(None, "Hi.".into()),
                Spoken::Said("Bye.".into())
            ]
        );
    }

    fn agent(name: &str) -> Speaker {
        Some(std::sync::Arc::new(Participant {
            id: name.to_lowercase(),
            name: name.into(),
            kind: ParticipantKind::Agent,
        }))
    }

    #[test]
    fn makes_the_words_of_each_speaker_an_utterance_of_their_own() {
        let mut transcript = TimedTranscript::default();
        transcript.heard(None, " Susan, what is", 0.0, 500.0);
        transcript.heard(None, " the time?", 200.0, 700.0);
        transcript.heard(agent("Susan"), " It is", 1_000.0, 1_500.0);
        transcript.heard(agent("Susan"), " two.", 1_200.0, 1_700.0);
        transcript.heard(agent("Peter"), " My clock says three.", 1_800.0, 2_300.0);
        assert_eq!(
            transcript.captions(),
            [
                (Side::Heard(None), "Susan, what is the time?".into()),
                (Side::Heard(agent("Susan")), "It is two.".into()),
                (Side::Heard(agent("Peter")), "My clock says three.".into()),
            ]
        );
        assert_eq!(
            transcript.finish(),
            [
                Spoken::Heard(None, "Susan, what is the time?".into()),
                Spoken::Heard(agent("Susan"), "It is two.".into()),
                Spoken::Heard(agent("Peter"), "My clock says three.".into()),
            ]
        );
    }

    #[test]
    fn leaves_a_sentences_closing_mark_with_the_one_who_said_it() {
        let mut transcript = TimedTranscript::default();
        transcript.heard(None, " Is it two", 0.0, 500.0);
        transcript.heard(agent("Susan"), "? Yes", 1_000.0, 1_500.0);
        transcript.heard(agent("Susan"), ", exactly", 1_200.0, 1_700.0);
        transcript.heard(None, ".", 2_000.0, 2_500.0);
        transcript.heard(None, " Thanks", 2_200.0, 2_700.0);
        assert_eq!(
            transcript.finish(),
            [
                Spoken::Heard(None, "Is it two?".into()),
                Spoken::Heard(agent("Susan"), "Yes, exactly.".into()),
                Spoken::Heard(None, "Thanks".into()),
            ]
        );
    }

    #[test]
    fn takes_a_mark_that_opens_a_word_for_no_closing_mark() {
        assert_eq!(closing_mark(". Yes"), Some((".", "Yes")));
        assert_eq!(closing_mark(" ?! "), Some(("?!", "")));
        assert_eq!(closing_mark("。好的"), Some(("。", "好的")));
        assert_eq!(closing_mark(" .5 percent"), None);
        assert_eq!(closing_mark(" Yes."), None);
    }

    #[test]
    fn leaves_a_tag_nobody_closed_with_the_one_whose_words_opened_it() {
        let mut transcript = TimedTranscript::default();
        transcript.heard(agent("Susan"), " Take the first [option", 0.0, 500.0);
        transcript.agent(" Done.", 1_500.0, 2_000.0);
        transcript.heard(None, " one", 3_000.0, 3_500.0);
        assert_eq!(
            transcript.finish(),
            [
                Spoken::Heard(agent("Susan"), "Take the first".into()),
                Spoken::Said("Done.".into()),
                Spoken::Heard(agent("Susan"), "option one".into()),
            ]
        );
    }

    #[test]
    fn continues_only_the_same_speakers_words_after_the_agent_starts() {
        let mut transcript = TimedTranscript::default();
        transcript.heard(None, " Tell me", 0.0, 500.0);
        transcript.agent(" All right.", 200.0, 700.0);
        transcript.heard(agent("Peter"), " Me too.", 400.0, 900.0);
        transcript.heard(None, " a story.", 600.0, 1_100.0);
        assert_eq!(
            transcript.finish(),
            [
                Spoken::Heard(None, "Tell me".into()),
                Spoken::Said("All right.".into()),
                Spoken::Heard(agent("Peter"), "Me too.".into()),
                Spoken::Heard(None, "a story.".into()),
            ]
        );
    }

    #[test]
    fn keeps_who_said_an_utterance_until_its_transcript_arrives() {
        let mut items = ItemTranscript::default();
        items.heard_committed("u1", agent("Peter"));
        items.heard_committed("u2", None);
        assert_eq!(items.speaker_of("u1"), Some(&agent("Peter")));
        assert_eq!(items.speaker_of("u2"), Some(&None));
        items.heard_text("u2", "Thanks.");
        assert_eq!(items.release(), []);
        items.heard_text("u1", "It is two.");
        assert_eq!(
            items.release(),
            [
                Spoken::Heard(agent("Peter"), "It is two.".into()),
                Spoken::Heard(None, "Thanks.".into()),
            ]
        );
        assert_eq!(items.speaker_of("u1"), None);
    }

    #[test]
    fn gives_words_under_an_unknown_id_to_the_only_utterance_that_waits() {
        let mut items = ItemTranscript::default();
        items.heard_committed("u1", agent("Peter"));
        assert_eq!(items.speaker_of("x1"), Some(&agent("Peter")));
        items.heard_text("x1", "It is two.");
        let two = Spoken::Heard(agent("Peter"), "It is two.".into());
        assert_eq!(items.release(), [two]);
        // Which of two they are for cannot be told.
        items.heard_committed("u2", None);
        items.heard_committed("u3", agent("Peter"));
        assert_eq!(items.speaker_of("x2"), None);
        items.heard_text("x2", "Delete it.");
        // A second transcript of an utterance stored already is for no other one.
        items.heard_text("u3", "Now?");
        items.heard_text("u3", "Now?");
        items.heard_text("u1", "It is two.");
        assert_eq!(items.release(), []);
        items.heard_text("u2", "Thanks.");
        let rest = [
            Spoken::Heard(None, "Thanks.".into()),
            Spoken::Heard(agent("Peter"), "Now?".into()),
        ];
        assert_eq!(items.release(), rest);
    }

    #[test]
    fn captions_the_words_of_each_side_not_released_yet() {
        let mut transcript = TimedTranscript::default();
        transcript.agent(" Okay,", 0.0, 1_000.0);
        transcript.tool();
        transcript.agent(" checking.", 300.0, 1_300.0);
        transcript.agent(" It's two.", 2_000.0, 3_000.0);
        assert_eq!(
            transcript.captions(),
            [(Side::Agent, "Okay, checking. It's two.".into())]
        );
        assert_eq!(transcript.release(3_600.0), vec![]);
        assert_eq!(
            transcript.captions(),
            [(Side::Agent, "Okay, checking. It's two.".into())]
        );
        assert_eq!(
            transcript.release(5_600.0),
            vec![Spoken::Said("Okay, checking.".into()), Spoken::ToolStarted]
        );
        assert_eq!(transcript.captions(), [(Side::Agent, "It's two.".into())]);
    }

    #[test]
    fn keeps_the_persons_last_words_with_them_when_the_agent_starts_before_they_end() {
        let mut transcript = TimedTranscript::default();
        transcript.heard(None, " Tell me a story,", 0.0, 1_000.0);
        transcript.heard(None, " two minutes", 400.0, 1_400.0);
        transcript.agent(" All right.", 700.0, 1_700.0);
        transcript.heard(None, " long.", 900.0, 1_900.0);
        transcript.agent(" Once,", 1_200.0, 2_200.0);
        assert_eq!(
            transcript.finish(),
            vec![
                Spoken::Heard(None, "Tell me a story, two minutes long.".into()),
                Spoken::Said("All right. Once,".into()),
            ]
        );
    }

    #[test]
    fn joins_the_persons_late_words_to_an_utterance_already_open() {
        let mut transcript = TimedTranscript::default();
        transcript.heard(None, " What is", 0.0, 500.0);
        transcript.heard(None, " two plus", 300.0, 800.0);
        assert_eq!(transcript.release(3_300.0), vec![]);
        transcript.agent(" Four.", 600.0, 3_400.0);
        transcript.heard(None, " two?", 800.0, 3_500.0);
        assert_eq!(
            transcript.finish(),
            vec![
                Spoken::Heard(None, "What is two plus two?".into()),
                Spoken::Said("Four.".into()),
            ]
        );
    }

    #[test]
    fn starts_a_new_utterance_for_words_the_person_says_after_a_pause() {
        let mut transcript = TimedTranscript::default();
        transcript.heard(None, " Hi.", 0.0, 500.0);
        transcript.agent(" Hello.", 500.0, 1_000.0);
        transcript.heard(None, " Bye.", 1_500.0, 2_000.0);
        assert_eq!(
            transcript.finish(),
            vec![
                Spoken::Heard(None, "Hi.".into()),
                Spoken::Said("Hello.".into()),
                Spoken::Heard(None, "Bye.".into()),
            ]
        );
    }

    #[test]
    fn drops_a_stray_mark_stamped_after_its_sentence() {
        let mut transcript = TimedTranscript::default();
        transcript.heard(None, " What is two plus two", 0.0, 500.0);
        transcript.agent(" Four.", 600.0, 1_100.0);
        transcript.heard(None, "?", 2_400.0, 2_900.0);
        assert_eq!(
            transcript.finish(),
            vec![
                Spoken::Heard(None, "What is two plus two".into()),
                Spoken::Said("Four.".into()),
            ]
        );
    }

    #[test]
    fn waits_for_the_persons_transcript_before_the_answer() {
        let mut transcript = ItemTranscript::default();
        transcript.heard_committed("u1", None);
        transcript.agent_text("a1", "It is ");
        transcript.agent_text("a1", "two.");
        transcript.response_done();
        transcript.played("a1");
        assert_eq!(transcript.release(), vec![]);
        transcript.heard_text("u1", " What time is it? ");
        assert_eq!(
            transcript.release(),
            vec![
                Spoken::Heard(None, "What time is it?".into()),
                Spoken::Said("It is two.".into()),
            ]
        );
    }

    #[test]
    fn keeps_an_answer_until_its_audio_has_played() {
        let mut transcript = ItemTranscript::default();
        transcript.agent_text("a1", "It is two.");
        assert_eq!(transcript.awaiting_playback(), Vec::<String>::new());
        transcript.response_done();
        assert_eq!(transcript.awaiting_playback(), vec!["a1".to_string()]);
        assert_eq!(transcript.release(), vec![]);
        transcript.played("a1");
        assert_eq!(
            transcript.release(),
            vec![Spoken::Said("It is two.".into())]
        );
    }

    #[test]
    fn puts_a_message_given_during_an_answer_after_it() {
        let mut transcript = ItemTranscript::default();
        transcript.agent_text("a1", "It is two.");
        transcript.told(1);
        assert_eq!(transcript.release(), vec![]);
        transcript.response_done();
        transcript.played("a1");
        assert_eq!(
            transcript.release(),
            vec![Spoken::Said("It is two.".into()), Spoken::Told(1)]
        );
    }

    #[test]
    fn takes_no_words_into_an_answer_once_it_is_cut() {
        let mut transcript = ItemTranscript::default();
        transcript.agent_text("a1", "The first");
        transcript.agent_cut("a1", 1_000.0, 1_000.0);
        transcript.agent_text("a1", " PR");
        assert_eq!(transcript.release(), vec![Spoken::Said("The first".into())]);
        // Released, so a late word starts no answer of its own.
        transcript.agent_text("a1", " and more");
        assert_eq!(transcript.finish(), vec![]);
    }

    #[test]
    fn keeps_no_words_of_an_answer_cut_before_its_audio_played() {
        let mut transcript = ItemTranscript::default();
        transcript.agent_text("a1", "The first PR");
        transcript.agent_cut("a1", 1_000.0, 1_000.0);
        transcript.agent_text("a2", "and the second");
        transcript.cut_unplayed();
        assert_eq!(
            transcript.release(),
            vec![Spoken::Said("The first PR".into())]
        );
    }

    #[test]
    fn keeps_only_what_was_heard_of_a_cut_answer() {
        let mut transcript = ItemTranscript::default();
        transcript.agent_text("a1", "The first PR merged yesterday and");
        transcript.agent_cut("a1", 500.0, 1_000.0);
        transcript.tool();
        assert_eq!(
            transcript.release(),
            vec![Spoken::Said("The first PR".into()), Spoken::ToolStarted]
        );
    }

    #[test]
    fn drops_an_utterance_with_no_words_and_one_never_transcribed() {
        let mut transcript = ItemTranscript::default();
        transcript.heard_committed("u1", None);
        transcript.heard_text("u1", "");
        transcript.heard_committed("u2", None);
        assert_eq!(transcript.release(), vec![]);
        assert_eq!(transcript.finish(), vec![]);
    }

    #[test]
    fn keeps_only_the_agents_words_heard_before_the_hang_up() {
        let mut transcript = TimedTranscript::default();
        transcript.agent(" Done,", 0.0, 600.0);
        transcript.agent(" Not heard.", 1_000.0, 1_600.0);
        transcript.hang_up(1_500.0);
        transcript.agent(" I opened the issue.", 500.0, 1_500.0);
        transcript.agent(" Anything else?", 1_200.0, 1_500.0);
        assert_eq!(
            transcript.finish(),
            vec![Spoken::Said("Done, I opened the issue.".into())]
        );
    }

    #[test]
    fn keeps_none_of_the_agents_words_after_a_hang_up_before_it_spoke() {
        let mut transcript = TimedTranscript::default();
        transcript.hang_up(1_500.0);
        transcript.agent(" Hello.", 0.0, 1_500.0);
        assert_eq!(transcript.finish(), vec![]);
    }

    #[test]
    fn keeps_the_words_of_an_item_heard_to_its_end_when_a_later_cut_names_it() {
        let mut items = ItemTranscript::default();
        items.heard_committed("p1", None);
        items.agent_text("a1", "All merged.");
        items.response_done();
        items.played("a1");
        // The item's audio total is gone once it played, so the cut names it with none.
        items.agent_cut("a1", 0.0, 0.0);
        items.heard_text("p1", "Are they merged?");
        assert_eq!(
            items.release(),
            vec![
                Spoken::Heard(None, "Are they merged?".into()),
                Spoken::Said("All merged.".into())
            ]
        );
    }

    #[test]
    fn keeps_no_sound_tags_and_lets_none_split_the_agents_words() {
        let mut transcript = TimedTranscript::default();
        transcript.heard(None, " [clear throat", 0.0, 400.0);
        transcript.heard(None, "] Uh-huh", 300.0, 700.0);
        transcript.agent(" I heard you imitating", 1_000.0, 1_600.0);
        transcript.heard(None, " [exhale", 1_500.0, 1_700.0);
        transcript.heard(None, "]", 1_600.0, 1_800.0);
        transcript.agent(" a pig?", 1_700.0, 2_300.0);
        transcript.heard(None, " [laugh] Yeah, that's funny", 3_000.0, 3_500.0);
        assert_eq!(
            transcript.finish(),
            vec![
                Spoken::Heard(None, "Uh-huh".into()),
                Spoken::Said("I heard you imitating a pig?".into()),
                Spoken::Heard(None, "Yeah, that's funny".into()),
            ]
        );
        let mut items = ItemTranscript::default();
        items.heard_committed("p1", None);
        items.heard_text("p1", "[cough]");
        assert_eq!(items.release(), vec![]);
        let mut items = ItemTranscript::default();
        items.heard_committed("p1", None);
        items.heard_text("p1", "[laugh].");
        assert_eq!(items.release(), vec![]);
        assert_eq!(SoundTags::strip_all("[laugh]."), "");
        assert_eq!(SoundTags::strip_all("..."), "...");
        assert_eq!(SoundTags::strip_all("Hi [laugh] there"), "Hi there");
    }

    #[test]
    fn keeps_the_words_after_a_bracket_that_opens_no_tag() {
        let mut transcript = TimedTranscript::default();
        transcript.heard(None, " Use option [b", 0.0, 400.0);
        transcript.heard(None, " for staging, please.", 300.0, 700.0);
        transcript.heard(None, " Thanks.", 600.0, 900.0);
        assert_eq!(
            transcript.finish(),
            vec![Spoken::Heard(
                None,
                "Use option b for staging, please. Thanks.".into()
            )]
        );
        assert_eq!(SoundTags::strip_all("Pick [a or b"), "Pick a or b");
    }

    #[test]
    fn drops_a_tag_with_only_a_mark_after_it_and_keeps_spaces_without_tags() {
        let mut transcript = TimedTranscript::default();
        transcript.agent(" It is", 0.0, 600.0);
        transcript.heard(None, " [laugh].", 100.0, 700.0);
        transcript.agent(" two.", 300.0, 900.0);
        assert_eq!(transcript.finish(), vec![Spoken::Said("It is two.".into())]);
        let mut transcript = TimedTranscript::default();
        transcript.heard(None, " Yeah", 0.0, 300.0);
        transcript.heard(None, " [laugh", 200.0, 500.0);
        transcript.heard(None, "] that's funny", 400.0, 700.0);
        transcript.heard(None, " Pick [b", 600.0, 900.0);
        assert_eq!(
            transcript.finish(),
            vec![Spoken::Heard(None, "Yeah that's funny Pick b".into())]
        );
        let mut tags = SoundTags::default();
        assert_eq!(tags.strip("Hello [laugh"), "Hello ");
        assert_eq!(tags.strip("] there"), "there");
        assert_eq!(SoundTags::strip_all("a  b"), "a  b");
    }

    #[test]
    fn cuts_on_a_word_boundary() {
        assert_eq!(heard_part("one two three", 5), "one");
        assert_eq!(heard_part("one two three", 7), "one two");
        assert_eq!(heard_part("one two three", 8), "one two");
        assert_eq!(heard_part("one two three", 99), "one two three");
        assert_eq!(heard_part("one", 2), "");
        assert_eq!(heard_part("今日は晴れです。", 4), "今日は晴");
        assert_eq!(heard_part("It is 今日", 7), "It is 今");
        assert_eq!(heard_part("今日は2025年です", 5), "今日は");
        assert_eq!(heard_part("今日は2025年です", 7), "今日は2025");
        assert_eq!(heard_part("Hello世界", 5), "Hello");
        assert_eq!(heard_chars("abcdefghij", 500.0, 1_000.0), 5);
        assert_eq!(heard_chars("abcdefghij", 2_000.0, 1_000.0), 10);
        assert_eq!(heard_chars("abcdefghij", 0.0, 0.0), 0);
    }
}
