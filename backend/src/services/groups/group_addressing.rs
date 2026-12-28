//! Who acts on a group message. Each agent of the group applies the same rule to the
//! names in the message, so all of them agree without asking each other.

/// Whom a group message is for, as one agent reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Addressed {
    /// The agent's own message, on which it never acts.
    Own,
    /// The message names this agent, or everyone.
    Named,
    /// The message names other agents only.
    Others,
    /// The message names nobody, so the thread classifier decides.
    Nobody,
}

impl Addressed {
    pub fn as_str(self) -> &'static str {
        match self {
            Addressed::Own => "own",
            Addressed::Named => "named",
            Addressed::Others => "others",
            Addressed::Nobody => "nobody",
        }
    }
}

/// Whom a message is for as the agent `you` reads it. `own` says that `you` wrote it.
pub fn addressed(you: &str, own: bool, mentions: &[String], everyone: bool) -> Addressed {
    if own {
        return Addressed::Own;
    }
    if everyone || mentions.iter().any(|id| id == you) {
        return Addressed::Named;
    }
    if mentions.is_empty() {
        Addressed::Nobody
    } else {
        Addressed::Others
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| id.to_string()).collect()
    }

    #[test]
    fn a_named_agent_acts() {
        assert_eq!(
            addressed("susan", false, &ids(&["peter", "susan"]), false),
            Addressed::Named
        );
    }

    #[test]
    fn everyone_names_every_agent() {
        assert_eq!(addressed("susan", false, &[], true), Addressed::Named);
        assert_eq!(
            addressed("susan", false, &ids(&["peter"]), true),
            Addressed::Named
        );
    }

    #[test]
    fn a_message_for_others_is_only_stored() {
        assert_eq!(
            addressed("susan", false, &ids(&["peter"]), false),
            Addressed::Others
        );
    }

    #[test]
    fn a_message_that_names_nobody_goes_to_the_classifier() {
        assert_eq!(addressed("susan", false, &[], false), Addressed::Nobody);
    }

    #[test]
    fn an_agent_never_acts_on_its_own_message() {
        assert_eq!(
            addressed("susan", true, &ids(&["susan"]), true),
            Addressed::Own
        );
    }
}
