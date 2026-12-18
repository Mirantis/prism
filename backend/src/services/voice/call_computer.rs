//! The computer a call started from the chat works on, the way a typed turn does: the call
//! holds a use of it from the start, and the computer opens on the first tool that needs it.
//! The call can also see the screen its user shares, when its client can share one.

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
    /// The call's client can share its user's screen, so the call offers `computer_user_screen`.
    pub user_screen: bool,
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
        user_screen: bool,
    ) -> Arc<Self> {
        let current = bind(&caller, &voice_channel, &hook_run, user_screen);
        Arc::new(Self {
            caller,
            voice_channel,
            hook_run,
            user_screen,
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
        let next = bind(
            &self.caller,
            &self.voice_channel,
            &self.hook_run,
            self.user_screen,
        );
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

/// Whether a call is offered its user's screen and recordings of it. The Computer page's
/// call always sends the screen; a call from the chat sends it when its client said it can.
pub fn offers_user_screen(page_call: bool, call_computer: Option<&CallComputer>) -> bool {
    page_call || call_computer.is_some_and(|call_computer| call_computer.user_screen)
}

fn bind(
    caller: &ComputerCaller,
    voice_channel: &VoiceChannel,
    hook_run: &ToolHookRun,
    user_screen: bool,
) -> (Arc<ComputerUse>, PreparedTools) {
    let computer_use = COMPUTER_SERVICE.create_use(caller.clone(), None);
    let tools = with_tool_hooks(
        get_computer_tools(
            Some(computer_use.clone()),
            Some(voice_channel.clone()),
            None,
            user_screen,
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
        CallComputer::new(caller(), Arc::new(|| None), hook_run(), true)
    }

    fn hook_run() -> ToolHookRun {
        crate::services::meeting::tool_bridge::voice_hook_run(Some("thread-1".to_string()))
    }

    fn tool_names(call_computer: &Arc<CallComputer>) -> Vec<String> {
        call_computer
            .tools()
            .declarations()
            .iter()
            .map(|tool| tool.name.clone())
            .collect()
    }

    #[test]
    fn offers_the_user_screen_only_to_a_client_that_can_share_one() {
        let offers = |call_computer: &Arc<CallComputer>| {
            tool_names(call_computer)
                .iter()
                .any(|name| name == "computer_user_screen")
        };
        let sharing = call_computer();
        let other = CallComputer::new(caller(), Arc::new(|| None), hook_run(), false);
        assert!(offers(&sharing));
        assert!(!offers(&other));
        assert!(
            tool_names(&other)
                .iter()
                .any(|name| name == "computer_screen")
        );
        assert!(offers_user_screen(false, Some(&sharing)));
        assert!(!offers_user_screen(false, Some(&other)));
        assert!(!offers_user_screen(false, None));
        assert!(offers_user_screen(true, None));
        // A Stop binds the tools again, with the same offer.
        for (call_computer, offered) in [(&sharing, true), (&other, false)] {
            let (ended, next) = call_computer.renew();
            assert_eq!(offers(call_computer), offered);
            COMPUTER_SERVICE.finish(&ended);
            COMPUTER_SERVICE.finish(&next);
        }
    }

    #[test]
    fn works_in_the_calls_conversation() {
        let call_computer = call_computer();
        assert_eq!(
            call_computer.current().thread_id.as_deref(),
            Some("thread-1")
        );
        COMPUTER_SERVICE.finish(&call_computer.current());
    }

    #[tokio::test]
    async fn looks_at_the_user_screen_without_taking_the_computer_from_a_chat_turn() {
        let turn = COMPUTER_SERVICE.create_use(
            ComputerCaller {
                mode: "chat".to_string(),
                ..caller()
            },
            None,
        );
        COMPUTER_SERVICE.local.access.acquire(&turn).await.unwrap();
        let call_computer = call_computer();
        let result = call_computer
            .tools()
            .execute("computer_user_screen", "{}", None)
            .await;
        assert!(
            result.output.contains("not sharing their screen"),
            "{}",
            result.output
        );
        let owner = COMPUTER_SERVICE.local.access.owner();
        assert!(owner.is_some_and(|owner| Arc::ptr_eq(&owner, &turn)));
        COMPUTER_SERVICE.finish(&call_computer.current());
        COMPUTER_SERVICE.finish(&turn);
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
