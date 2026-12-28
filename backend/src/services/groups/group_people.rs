//! Who writes in a group's conversation, as the rows and the group name them: the authors
//! of its messages and the agents it has now.

use std::collections::HashMap;

use diesel::prelude::*;

use crate::db::models::{Group, MessageRole};
use crate::db::schema::conversation_messages::dsl as m;
use crate::services::groups::group_names::shown_name;
use crate::services::groups::group_service::{GROUP_SERVICE, agents_of, name_of};
use crate::services::groups::group_threads::group_of;

/// The id and the name of the author of each message that others wrote, oldest first.
async fn authors_of(thread_id: &str) -> anyhow::Result<Vec<(String, String)>> {
    let id = thread_id.to_string();
    let authors: Vec<(Option<String>, Option<String>)> = crate::db::run(move |conn| {
        Ok(m::conversation_messages
            .filter(m::thread_id.eq(id))
            .filter(m::role.eq(MessageRole::User))
            .filter(m::sender_external_id.is_not_null())
            .order(m::created_at.asc())
            .select((m::sender_external_id, m::sender_name))
            .load(conn)?)
    })
    .await?;
    Ok(authors
        .into_iter()
        .filter_map(|(id, name)| id.zip(name))
        .collect())
}

/// The newest name of each author of the conversation and of each agent of its group, by
/// id. Empty for a conversation that is no group's.
pub async fn names_by_id(thread_id: &str) -> anyhow::Result<HashMap<String, String>> {
    let Some(group_id) = group_of(thread_id) else {
        return Ok(HashMap::new());
    };
    let mut names: HashMap<String, String> = authors_of(thread_id)
        .await?
        .into_iter()
        .map(|(id, name)| (id, shown_name(&name)))
        .collect();
    if let Some(group) = GROUP_SERVICE.find(&group_id).await? {
        let agents = agents_of(&group);
        names.extend(agents.into_iter().map(|agent| {
            let name = name_of(&agent);
            (agent.id, name)
        }));
    }
    Ok(names)
}

/// Every name under which somebody wrote in the group who is not one of its agents now, as
/// stored and as a prompt shows it.
pub async fn names_of_people(group: &Group) -> anyhow::Result<Vec<String>> {
    let agents = agents_of(group);
    let mut names: Vec<String> = authors_of(&group.thread_id)
        .await?
        .into_iter()
        .filter(|(id, _)| agents.iter().all(|agent| agent.id != *id))
        .flat_map(|(_, name)| [shown_name(&name), name])
        .collect();
    names.sort();
    names.dedup();
    Ok(names)
}
