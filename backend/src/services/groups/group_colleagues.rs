//! A question to an agent of a group stays in the group. In a turn of a group's
//! conversation, the platform's tool that messages agents takes no agent of that group:
//! the people there would not see the question, and the agent would answer it twice.

use serde_json::{Value, json};
use unicode_normalization::UnicodeNormalization;

use crate::ai::{ToolSet, execute_fn};
use crate::db::models::Group;
use crate::lib::mcp_client::{MESSAGE_AGENT_TOOL, is_client_tool};
use crate::services::groups::group_service::{GROUP_SERVICE, agents_of, name_of};
use crate::services::groups::group_threads::{active_group, is_group_thread};

/// The words with which the tool takes every agent of the project.
const EVERYONE_WORDS: [&str; 3] = ["everyone", "all", "everybody"];

/// `tools` of a turn in `thread_id`. In a group's conversation, a call that messages an
/// agent of the group, or everyone, is answered here. The tools read the same to the model.
pub fn asking_in_the_group(mut tools: ToolSet, thread_id: Option<&str>) -> ToolSet {
    let Some(thread_id) = thread_id.filter(|id| is_group_thread(id)) else {
        return tools;
    };
    for (name, tool) in &mut tools {
        if !is_client_tool(name, MESSAGE_AGENT_TOOL) {
            continue;
        }
        let Some(send) = tool.execute.clone() else {
            continue;
        };
        let thread_id = thread_id.to_string();
        tool.execute = Some(execute_fn(move |input, options| {
            let (send, thread_id) = (send.clone(), thread_id.clone());
            async move {
                match answer_for(&thread_id, &input).await? {
                    Some(answer) => Ok(json!({
                        "content": [{ "type": "text", "text": answer }],
                        "isError": true,
                    })),
                    None => send(input, options).await,
                }
            }
        }));
    }
    tools
}

/// What the call is answered with instead of being made, or `None` for one to an agent
/// outside the group.
async fn answer_for(thread_id: &str, input: &Value) -> anyhow::Result<Option<String>> {
    let Some(to) = input.get("to").and_then(Value::as_str) else {
        return Ok(None);
    };
    let Some(group_id) = active_group(thread_id) else {
        return Ok(None);
    };
    let group = GROUP_SERVICE.find(&group_id).await?;
    Ok(group.and_then(|group| refusal(&group, to)))
}

/// A name as the platform compares it.
fn key(name: &str) -> String {
    let folded: String = name.nfkc().collect();
    folded
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn refusal(group: &Group, to: &str) -> Option<String> {
    let wanted = key(to.trim().trim_start_matches('@'));
    if EVERYONE_WORDS.contains(&wanted.as_str()) {
        return Some(
            "That goes to all agents of the project, not only to this group. Ask the agents of this group here with @everyone, and message an agent outside it by its name."
                .to_string(),
        );
    }
    let named = agents_of(group)
        .into_iter()
        .filter(|agent| agent.id != group.you)
        .find(|agent| {
            [&agent.id, &agent.name]
                .into_iter()
                .chain([&name_of(agent)])
                .any(|known| key(known) == wanted)
        })?;
    let name = name_of(&named);
    Some(format!("{name} is in this group. Ask here with @{name}."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn group() -> Group {
        Group {
            id: "g".into(),
            name: None,
            you: "agent-susan".into(),
            members: json!([
                { "id": "agent-susan", "name": "Susan" },
                { "id": "Agent-Peter", "name": "Peter \"the\"  Rock" },
            ]),
            removed: false,
            thread_id: "t".into(),
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    #[test]
    fn a_member_is_asked_in_the_group_by_id_or_name_in_any_case() {
        for to in [
            "agent-peter",
            "AGENT-PETER",
            "Peter \"the\" Rock",
            " peter  the rock ",
            "@Peter the Rock",
            "ＰＥＴＥＲ the rock",
        ] {
            assert_eq!(
                refusal(&group(), to).as_deref(),
                Some("Peter the Rock is in this group. Ask here with @Peter the Rock."),
                "{to}"
            );
        }
    }

    #[test]
    fn everyone_is_more_than_the_group() {
        for to in ["everyone", "All", " @everybody "] {
            let answer = refusal(&group(), to).unwrap();
            assert!(
                answer.starts_with("That goes to all agents of the project"),
                "{to}"
            );
        }
    }

    #[test]
    fn any_other_agent_is_the_platforms_to_find() {
        // Its own name too: the platform says that it is the agent itself.
        for to in ["Grace", "Peter", "agent-grace", "Susan", "agent-susan", ""] {
            assert_eq!(refusal(&group(), to), None, "{to}");
        }
    }
}
