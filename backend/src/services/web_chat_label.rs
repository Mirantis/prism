//! How the web chat appears in the agent's system prompt, for the channel
//! participation instructions it gets once a second person writes there, or from
//! the first message with `CHAT_SENDER_NAMES=always`.

use diesel::prelude::*;

use crate::config::{CONFIG, ChatSenderNames};
use crate::db::schema::conversation_threads::dsl as t;
use crate::prompts::group_prompt::group_chat_label;
use crate::services::conversation_service::CONVERSATION_SERVICE;
use crate::services::groups::group_service::GROUP_SERVICE;

pub const WEB_CHAT_LABEL: &str = "this agent's web chat, which every person who opens the agent sees, and where you address people by name, because the chat shows a token as text";

/// The label for a web conversation that two or more people wrote in, or for every
/// web conversation with `CHAT_SENDER_NAMES=always`. Read from
/// the thread's rows, so every turn on it agrees and the system prompt changes once.
/// A group's conversation has the group's label. A thread that a channel keeps its own
/// id for is that channel's, and gets none.
pub async fn web_chat_label(thread_id: &str) -> anyhow::Result<Option<String>> {
    label_with(thread_id, CONFIG.chat_sender_names).await
}

/// `web_chat_label` with the mode passed in, so a test can run both.
async fn label_with(
    thread_id: &str,
    sender_names: ChatSenderNames,
) -> anyhow::Result<Option<String>> {
    let id = thread_id.to_string();
    let thread = crate::db::run(move |conn| {
        Ok(t::conversation_threads
            .filter(t::id.eq(id))
            .select(t::external_thread_id)
            .first::<Option<String>>(conn)
            .optional()?)
    })
    .await?;
    // A missing thread, or one with an external id (an empty id is no id).
    let Some(external_thread_id) = thread else {
        return Ok(None);
    };
    if external_thread_id.is_some_and(|id| !id.is_empty()) {
        let group = GROUP_SERVICE.chat_of(thread_id).await?;
        return Ok(group.map(|group| group_chat_label(&group.title)));
    }
    if sender_names == ChatSenderNames::Always {
        return Ok(Some(WEB_CHAT_LABEL.to_string()));
    }
    Ok(CONVERSATION_SERVICE
        .has_several_senders(thread_id)
        .await?
        .then(|| WEB_CHAT_LABEL.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::models::{
        MessageRole, MessageTrigger, NewAgentWorkspace, NewConversationThread,
    };
    use crate::db::schema::agent_workspaces;
    use crate::services::conversation_service::MessageInput;

    const AGENT: &str = "agent-123";
    const USER: &str = "user-123";

    /// The agent, a web thread `web`, and a thread `slack` that a channel keeps its own id for.
    async fn seed() {
        crate::db::run(|conn| {
            let mut agent = NewAgentWorkspace::new(USER, "", "", "", "", "");
            agent.id = AGENT.into();
            diesel::insert_into(agent_workspaces::table)
                .values(&agent)
                .execute(conn)?;
            for (id, external) in [("web", None), ("slack", Some("C1:1"))] {
                let mut row = NewConversationThread::new(AGENT, USER);
                row.id = id.into();
                row.external_thread_id = external.map(str::to_string);
                diesel::insert_into(t::conversation_threads)
                    .values(&row)
                    .execute(conn)?;
            }
            Ok(())
        })
        .await
        .unwrap();
    }

    async fn write(thread_id: &str, sender: &str) {
        let mut row = MessageInput::new("hi", MessageRole::User, MessageTrigger::UserInput);
        row.sender_external_id = Some(sender.into());
        CONVERSATION_SERVICE
            .add_message(thread_id, row)
            .await
            .unwrap();
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn labels_a_one_person_web_chat_only_with_always() {
        let _db = crate::db::testing::test_db();
        seed().await;
        write("web", "ada").await;
        write("slack", "ada").await;
        write("slack", "grace").await;

        assert_eq!(
            label_with("web", ChatSenderNames::Auto).await.unwrap(),
            None
        );
        assert_eq!(
            label_with("web", ChatSenderNames::Always)
                .await
                .unwrap()
                .as_deref(),
            Some(WEB_CHAT_LABEL)
        );
        assert_eq!(
            label_with("slack", ChatSenderNames::Always).await.unwrap(),
            None
        );
        assert_eq!(
            label_with("missing", ChatSenderNames::Always)
                .await
                .unwrap(),
            None
        );

        write("web", "grace").await;
        assert_eq!(
            label_with("web", ChatSenderNames::Auto)
                .await
                .unwrap()
                .as_deref(),
            Some(WEB_CHAT_LABEL)
        );
    }
}
