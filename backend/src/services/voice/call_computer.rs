//! The computer a call started from the chat works on, the way a typed turn does: the call
//! holds a use of it from the start, and the computer opens on the first tool that needs it.

use std::sync::Arc;

use futures::FutureExt;
use parking_lot::Mutex;

use crate::services::computer::computer_access::{ComputerCaller, ComputerUse};
use crate::services::computer::computer_service::COMPUTER_SERVICE;
use crate::services::computer::screen_size::{DEFAULT_SCREEN, picture_for};
use crate::services::extensions::tool_hooks::{ToolHookRun, with_tool_hooks};
use crate::services::voice::realtime_tools::{
    PreparedTools, RealtimeToolsOptions, ToolRun, prepare_realtime_tools,
};
use crate::services::voice::voice_chat_tools::VOICE_CHAT_TRUNCATION_GUIDANCE;
use crate::services::voice::voice_instructions::DesktopSize;
use crate::tools::computer::{VoiceChannel, get_computer_tools};

/// What a call from the answer a Stop interrupted gets.
const STOPPED: &str = "Your user stopped this computer task.";

pub struct CallComputer {
    caller: ComputerCaller,
    voice_channel: VoiceChannel,
    /// The call's run, which every use's tools share, so the plugins see one session.
    hook_run: ToolHookRun,
    state: Mutex<State>,
}

struct State {
    /// The use the tools run on now, and the tools bound to it.
    current: (Arc<ComputerUse>, PreparedTools),
    /// A Stop ended the use while the answer that used it went on. That answer's further
    /// calls are refused until it ends.
    stopped: bool,
    /// A computer tool ran since the last answer ended.
    used: bool,
    /// How many Stops the call has had.
    stops: u64,
}

impl CallComputer {
    pub fn new(
        caller: ComputerCaller,
        voice_channel: VoiceChannel,
        hook_run: ToolHookRun,
    ) -> Arc<Self> {
        let current = bind(&caller, &voice_channel, &hook_run);
        Arc::new(Self {
            caller,
            voice_channel,
            hook_run,
            state: Mutex::new(State {
                current,
                stopped: false,
                used: false,
                stops: 0,
            }),
        })
    }

    /// The use the call holds now.
    pub fn current(&self) -> Arc<ComputerUse> {
        self.state.lock().current.0.clone()
    }

    /// The call's computer tools. Each call runs on the use the call holds at that moment,
    /// and is refused while the answer a Stop interrupted goes on.
    pub fn tools(self: &Arc<Self>) -> PreparedTools {
        let first = self.state.lock().current.1.clone();
        let this = self.clone();
        PreparedTools {
            declarations: first.declarations.clone(),
            count: first.count,
            execute: Arc::new(move |name, arguments_json, channel| {
                let Some(tools) = this.next_call() else {
                    return async { ToolRun::failed(STOPPED) }.boxed();
                };
                async move { tools.execute(&name, &arguments_json, channel).await }.boxed()
            }),
            catalog: None,
        }
    }

    /// The tools the next call runs on. `None` while the answer a Stop interrupted goes on,
    /// including before `renew` has run for that Stop.
    fn next_call(&self) -> Option<PreparedTools> {
        let mut state = self.state.lock();
        state.used = true;
        if state.stopped || state.current.0.signal.is_cancelled() {
            return None;
        }
        Some(state.current.1.clone())
    }

    /// A Stop ended the current use. The call goes on with a new one; the ended use is
    /// returned to be finished. When a computer tool ran in the answer the Stop interrupted,
    /// that answer's further calls are refused until it ends.
    pub fn renew(&self) -> (Arc<ComputerUse>, Arc<ComputerUse>) {
        let next = bind(&self.caller, &self.voice_channel, &self.hook_run);
        let new_use = next.0.clone();
        let mut state = self.state.lock();
        let (ended, _) = std::mem::replace(&mut state.current, next);
        if std::mem::take(&mut state.used) {
            state.stopped = true;
        }
        state.stops += 1;
        (ended, new_use)
    }

    /// An answer ended. Returns the use it ran on, and the mark to `settle` once its tools
    /// have ended.
    pub fn answer_ended(&self) -> (Arc<ComputerUse>, u64) {
        let mut state = self.state.lock();
        state.used = false;
        (state.current.0.clone(), state.stops)
    }

    /// The tools of the answer that ended at `mark` have ended, so calls reach the call's
    /// use again, unless a Stop came after that answer.
    pub fn settle(&self, mark: u64) {
        let mut state = self.state.lock();
        if state.stops == mark {
            state.stopped = false;
        }
    }
}

fn bind(
    caller: &ComputerCaller,
    voice_channel: &VoiceChannel,
    hook_run: &ToolHookRun,
) -> (Arc<ComputerUse>, PreparedTools) {
    let computer_use = COMPUTER_SERVICE.create_use(caller.clone(), None);
    let tools = with_tool_hooks(
        get_computer_tools(
            Some(computer_use.clone()),
            Some(voice_channel.clone()),
            None,
            false,
        ),
        hook_run.clone(),
    );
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
        CallComputer::new(
            caller(),
            Arc::new(|| None),
            crate::services::meeting::tool_bridge::voice_hook_run(Some("thread-1".to_string())),
        )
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
        assert!(!names.iter().any(|name| name == "computer_user_screen"));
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

    #[tokio::test]
    async fn refuses_the_stopped_answers_further_calls_until_it_ends() {
        let call_computer = call_computer();
        call_computer.next_call();
        call_computer.current().controller.cancel();
        let (ended, next) = call_computer.renew();
        for name in ["computer_move", "computer_continue", "computer_instruct"] {
            let refused = call_computer.tools().execute(name, "{}", None).await;
            assert!(!refused.success, "{name}");
            assert!(refused.output.contains(STOPPED), "{name}");
        }

        let (current, mark) = call_computer.answer_ended();
        assert!(Arc::ptr_eq(&current, &next));
        call_computer.settle(mark);
        assert!(call_computer.next_call().is_some());
        COMPUTER_SERVICE.finish(&ended);
        COMPUTER_SERVICE.finish(&next);
    }

    #[test]
    fn refuses_a_call_between_the_stop_and_the_renew() {
        let call_computer = call_computer();
        call_computer.current().controller.cancel();
        assert!(call_computer.next_call().is_none());
        let (ended, next) = call_computer.renew();
        assert!(call_computer.next_call().is_none());
        COMPUTER_SERVICE.finish(&ended);
        COMPUTER_SERVICE.finish(&next);
    }

    #[test]
    fn refuses_nothing_after_a_stop_with_no_computer_call() {
        let call_computer = call_computer();
        call_computer.current().controller.cancel();
        let (ended, next) = call_computer.renew();
        assert!(call_computer.next_call().is_some());
        COMPUTER_SERVICE.finish(&ended);
        COMPUTER_SERVICE.finish(&next);
    }

    #[test]
    fn keeps_refusing_when_the_stop_came_after_the_answer_that_ended() {
        let call_computer = call_computer();
        let (_, mark) = call_computer.answer_ended();
        call_computer.next_call();
        call_computer.current().controller.cancel();
        let (ended, next) = call_computer.renew();
        call_computer.settle(mark);
        assert!(call_computer.next_call().is_none());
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
