# Migrating from another agent

Move an assistant you already use to Prism Agent, with its personality, what it
knows about you, its memory, its scheduled work and its history.

Start Prism Agent first ([Install natively](installation.md) or
[Run with Docker](docker.md)). Then run the migration from a coding agent on the
same machine, such as Claude Code or Codex.

## OpenClaw

Install the migration skill into your coding agent:

```bash
npx skills add Mirantis/prism --skill openclaw-migration
```

Then ask it: "Migrate my OpenClaw to Prism." It also handles installs from the
Clawdbot and Moltbot days.

The agent shows you what it found and what it will change before it writes
anything. It stops the OpenClaw gateway, with your agreement, so that the two
assistants do not both answer your messages.

| From OpenClaw | In Prism Agent |
|---------------|----------------|
| Soul, identity, user profile and long-term memory | The [identity documents](agent-identity.md) of the same purpose, and the agent's name |
| Heartbeat checklist and interval | The [heartbeat](heartbeat.md) |
| Scheduled jobs | [Scheduled tasks](scheduled-tasks.md) |
| Skills | [Skills](skills.md) |
| Workspace, daily notes and chat history | The `openclaw` folder in the agent's workspace |
| Operating rules you added to `AGENTS.md` and `TOOLS.md` | The Agent Guide, for the rules you agree to keep |

A document you have already edited in Prism Agent stays as it is unless you
agree to replace it, and so do a name and a heartbeat interval you have already
set. Every replaced document keeps its earlier version in its history. A rule
from `AGENTS.md` that lets the agent do more is shown to you on its own, since
the Agent Guide is also the policy of Prism Agent's safety checks.

Credentials are not copied. Set up again the channels and the MCP servers you
need: the agent lists them for you at the end. OpenClaw and its data stay where
they were.
