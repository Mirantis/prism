//! The realtime sessions an extension opens, as the generated resources.

use std::cell::RefCell;

use crate::Error;
use crate::bindings::exports::prism::extension::realtime::{
    DictationEvent, DictationInput, GuestDictationSession, GuestVoiceSession, VoiceEvent,
    VoiceInput,
};

/// What runs one voice session.
pub trait VoiceHandler {
    fn send(&mut self, input: VoiceInput) -> Result<(), Error>;

    /// The next event, waiting at most `timeout_ms`. None when no event
    /// arrived in that time.
    fn next(&mut self, timeout_ms: u32) -> Result<Option<VoiceEvent>, Error>;
}

/// What runs one dictation.
pub trait DictationHandler {
    fn send(&mut self, input: DictationInput) -> Result<(), Error>;

    /// The next event, waiting at most `timeout_ms`. None when no event
    /// arrived in that time.
    fn next(&mut self, timeout_ms: u32) -> Result<Option<DictationEvent>, Error>;
}

pub struct VoiceSession(RefCell<Box<dyn VoiceHandler>>);

impl VoiceSession {
    pub fn new(handler: impl VoiceHandler + 'static) -> Self {
        Self(RefCell::new(Box::new(handler)))
    }
}

impl GuestVoiceSession for VoiceSession {
    fn send(&self, input: VoiceInput) -> Result<(), Error> {
        self.0.borrow_mut().send(input)
    }

    fn next(&self, timeout_ms: u32) -> Result<Option<VoiceEvent>, Error> {
        self.0.borrow_mut().next(timeout_ms)
    }
}

pub struct DictationSession(RefCell<Box<dyn DictationHandler>>);

impl DictationSession {
    pub fn new(handler: impl DictationHandler + 'static) -> Self {
        Self(RefCell::new(Box::new(handler)))
    }
}

impl GuestDictationSession for DictationSession {
    fn send(&self, input: DictationInput) -> Result<(), Error> {
        self.0.borrow_mut().send(input)
    }

    fn next(&self, timeout_ms: u32) -> Result<Option<DictationEvent>, Error> {
        self.0.borrow_mut().next(timeout_ms)
    }
}
