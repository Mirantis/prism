//! The computer a call started from the chat works on, the way a typed turn does: the call
//! holds a use of it from the start, and the computer opens on the first tool that needs it.

use std::sync::Arc;

use futures::FutureExt;
use parking_lot::Mutex;

use crate::services::computer::computer_access::{ComputerCaller, ComputerUse};
use crate::services::computer::computer_service::COMPUTER_SERVICE;
use crate::services::computer::screen_size::{DEFAULT_SCREEN, picture_for};
use crate::services::extensions::tool_hooks::with_extension_hooks;
use crate::services::meeting::tool_bridge::voice_hook_run;
use crate::services::voice::realtime_tools::{
    PreparedTools, RealtimeToolsOptions, prepare_realtime_tools,
};
use crate::services::voice::voice_chat_tools::VOICE_CHAT_TRUNCATION_GUIDANCE;
use crate::services::voice::voice_instructions::DesktopSize;
use crate::tools::computer::{VoiceChannel, get_computer_tools};

/// The tool that reads the user's own screen, which only the Computer page sends.
const USER_SCREEN_TOOL: &str = "computer_user_screen";

pub struct CallComputer {
    caller: ComputerCaller,
    voice_channel: VoiceChannel,
    /// The use the tools run on now, and the tools bound to it.
    current: Mutex<(Arc<ComputerUse>, PreparedTools)>,
}

impl CallComputer {
    pub fn new(caller: ComputerCaller, voice_channel: VoiceChannel) -> Arc<Self> {
        let current = bind(&caller, &voice_channel);
        Arc::new(Self {
            caller,
            voice_channel,
            current: Mutex::new(current),
        })
    }

    /// The use the call holds now.
    pub fn current(&self) -> Arc<ComputerUse> {
        self.current.lock().0.clone()
    }

    /// The call's computer tools. Each call runs on the use the call holds at that moment.
    pub fn tools(self: &Arc<Self>) -> PreparedTools {
        let first = self.current.lock().1.clone();
        let this = self.clone();
        PreparedTools {
            declarations: first.declarations.clone(),
            count: first.count,
            execute: Arc::new(move |name, arguments_json, channel| {
                let tools = this.current.lock().1.clone();
                async move { tools.execute(&name, &arguments_json, channel).await }.boxed()
            }),
            catalog: None,
        }
    }

    /// A Stop ended the current use. The call goes on with a new one; the ended use is
    /// returned to be finished.
    pub fn renew(&self) -> (Arc<ComputerUse>, Arc<ComputerUse>) {
        let next = bind(&self.caller, &self.voice_channel);
        let new_use = next.0.clone();
        let (ended, _) = std::mem::replace(&mut *self.current.lock(), next);
        (ended, new_use)
    }
}

fn bind(
    caller: &ComputerCaller,
    voice_channel: &VoiceChannel,
) -> (Arc<ComputerUse>, PreparedTools) {
    let computer_use = COMPUTER_SERVICE.create_use(caller.clone(), None);
    let mut tools = with_extension_hooks(
        get_computer_tools(
            Some(computer_use.clone()),
            Some(voice_channel.clone()),
            None,
        ),
        voice_hook_run(caller.thread_id.clone()),
    );
    tools.shift_remove(USER_SCREEN_TOOL);
    let prepared = prepare_realtime_tools(
        &tools,
        RealtimeToolsOptions {
            label: "Computer".to_string(),
            truncation_guidance: VOICE_CHAT_TRUNCATION_GUIDANCE.to_string(),
            ..Default::default()
        },
    );
    (computer_use, prepared)
}

/// The picture size the model's coordinates use on the runtime's desktop: the open
/// computer's, or the size the desktop opens at. `None` for an open computer with no
/// desktop.
pub fn desktop_size() -> Option<DesktopSize> {
    if let Some(computer) = COMPUTER_SERVICE.local.computer() {
        let (width, height) = (computer.width(), computer.height());
        return (width > 0 && height > 0).then_some(DesktopSize { width, height });
    }
    let picture = picture_for(DEFAULT_SCREEN);
    Some(DesktopSize {
        width: picture.width,
        height: picture.height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caller() -> ComputerCaller {
        ComputerCaller {
            user_id: "user-1".to_string(),
            agent_id: "agent-1".to_string(),
            thread_id: Some("thread-1".to_string()),
            mode: "voice".to_string(),
            origin_channel: None,
            origin_channel_id: None,
        }
    }

    fn call_computer() -> Arc<CallComputer> {
        CallComputer::new(caller(), Arc::new(|| None))
    }

    #[test]
    fn works_in_the_calls_conversation_without_the_user_screen() {
        let call_computer = call_computer();
        assert_eq!(
            call_computer.current().thread_id.as_deref(),
            Some("thread-1")
        );
        let names: Vec<String> = call_computer
            .tools()
            .declarations()
            .iter()
            .map(|tool| tool.name.clone())
            .collect();
        assert!(names.iter().any(|name| name == "computer_screen"));
        assert!(!names.iter().any(|name| name == USER_SCREEN_TOOL));
        COMPUTER_SERVICE.finish(&call_computer.current());
    }

    #[test]
    fn goes_on_with_a_new_use_after_a_stop() {
        let call_computer = call_computer();
        let first = call_computer.current();
        first.controller.cancel();
        let (ended, next) = call_computer.renew();
        assert!(Arc::ptr_eq(&ended, &first));
        assert!(Arc::ptr_eq(&next, &call_computer.current()));
        assert!(!next.signal.is_cancelled());
        assert_eq!(next.thread_id.as_deref(), Some("thread-1"));
        COMPUTER_SERVICE.finish(&ended);
        COMPUTER_SERVICE.finish(&next);
    }

    #[test]
    fn sizes_the_desktop_it_will_open() {
        let picture = picture_for(DEFAULT_SCREEN);
        let size = desktop_size().unwrap();
        assert_eq!((size.width, size.height), (picture.width, picture.height));
    }
}
