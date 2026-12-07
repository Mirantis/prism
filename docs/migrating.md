# Migrating from another agent

Move an assistant you already use to Prism Agent, with its personality, what it
knows about you, its memory, its scheduled work and its history.

Start Prism Agent first ([Install natively](installation.md) or
[Run with Docker](docker.md)). Then run the migration from a coding agent on the
same machine, such as Claude Code or Codex.

The agent shows you what it found and what it will change before it writes
anything. It stops the other assistant's gateway, with your agreement, so that
the two assistants do not both answer your messages.

A document you have already edited in Prism Agent stays as it is unless you
agree to replace it, and so does a name you have already set. Every replaced
document keeps its earlier version in its history. A rule or an approval that
lets the agent do more is shown to you on its own, since the Agent Guide is also
the policy of Prism Agent's safety checks.

Files that hold credentials, such as `.env` and key files, are not copied.
Other files, such as scripts, notes and chat history, are copied as they are, so
a token written in one of them comes along. Set up again the channels and the MCP servers you need: the agent
lists them for you at the end. The other assistant and its data stay where they
were.

## OpenClaw

Install the migration skill into your coding agent:

```bash
npx skills add Mirantis/prism --skill openclaw-migration
```

Then ask it: "Migrate my OpenClaw to Prism." It also handles installs from the
Clawdbot and Moltbot days.

| From OpenClaw | In Prism Agent |
|---------------|----------------|
| Soul, identity, user profile and long-term memory | The [identity documents](agent-identity.md) of the same purpose, and the agent's name |
| Heartbeat checklist and interval | The [heartbeat](heartbeat.md) |
| Scheduled jobs | [Scheduled tasks](scheduled-tasks.md) |
| Skills | [Skills](skills.md) |
| Workspace, daily notes and chat history | The `openclaw` folder in the agent's workspace |
| Operating rules you added to `AGENTS.md` and `TOOLS.md` | The Agent Guide, for the rules you agree to keep |

A heartbeat interval you have already set stays as it is.

## Hermes Agent

Install the migration skill into your coding agent:

```bash
npx skills add Mirantis/prism --skill hermes-migration
```

Then ask it: "Migrate my Hermes Agent to Prism." If you use more than one Hermes
profile, it asks you which one to move.

| From Hermes Agent | In Prism Agent |
|-------------------|----------------|
| `SOUL.md`, the user profile and the agent's memory | The [identity documents](agent-identity.md) of the same purpose |
| The profile's name | The agent's name |
| Cron jobs | [Scheduled tasks](scheduled-tasks.md) |
| Skills you wrote, installed or changed | [Skills](skills.md) |
| Chat history, cron output and scripts | The `hermes` folder in the agent's workspace |
| Your personality and your "Always" command approvals | The Soul and the Agent Guide, for the ones you agree to keep |
