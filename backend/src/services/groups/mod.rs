//! Group chats of several people and several agents (`docs/groups.md`).
//!
//! The delivery service keeps each group, its agents and its messages in one order, and
//! brings them here. A person's message acts only when it arrives on that person's own
//! connection. What this agent writes in a group goes back through the platform's tools.

pub mod group_addressing;
pub mod group_colleagues;
pub mod group_mentions;
pub mod group_names;
pub mod group_outbox;
pub mod group_people;
pub mod group_service;
pub mod group_text;
pub mod group_threads;
pub mod group_tools;

#[cfg(test)]
pub(crate) mod tests;
