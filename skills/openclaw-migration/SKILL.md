---
name: openclaw-migration
description: Migrate a user's OpenClaw assistant (formerly Clawdbot or Moltbot) on this machine to Prism. Copies the persona, user profile, curated memory, heartbeat checklist and interval, scheduled jobs, skills, the whole workspace and the chat transcripts into the running Prism runtime. Use when the user asks to move, migrate, import or copy their OpenClaw (or Clawdbot or Moltbot) agent, data, memory or settings into Prism.
---

# Migrate from OpenClaw to Prism

Two scripts do the copying. `scripts/export.mjs` reads OpenClaw and writes a
staging folder. `scripts/import.mjs` loads that folder into Prism. Both need
Node 22.15 or later, which every OpenClaw install has. Neither script writes to
the OpenClaw state directory, so OpenClaw stays as it was.

`references/openclaw-layout.md` says where OpenClaw keeps each kind of data.
Read it when a script reports something it could not find.

## What goes where

| OpenClaw | Prism |
|----------|-------|
| `SOUL.md`, with `IDENTITY.md` as an `## Identity` section | Soul document |
| `USER.md` | User document |
| `MEMORY.md` (or `memory.md`) | Memory document |
| Heartbeat checklist: `HEARTBEAT.md`, or the scratch of the proactive check job | Heartbeat document |
| Heartbeat interval: `every` in `openclaw.json`, or the proactive check job's cadence | Heartbeat interval |
| Agent name (config `identity.name`, else the `Name:` line of `IDENTITY.md`) | Agent name |
| Scheduled jobs (`cron/jobs.json`, or `cron_jobs` in `state/openclaw.sqlite`), except the jobs OpenClaw's plugins own | Scheduled tasks |
| Skills in `<workspace>/skills`, `<workspace>/.agents/skills`, `~/.openclaw/skills` | Prism skills directory |
| The whole workspace, `memory/` daily notes included | `openclaw/workspace/` in Prism's workspace |
| Session transcripts, as one Markdown file per session | `openclaw/transcripts/` in Prism's workspace |
| `AGENTS.md`, `TOOLS.md` | Copied with the workspace. You merge the user's own rules into the Agent Guide (step 5) |

The scripts never copy secrets: `.env` files, key files, `credentials/` and
other credential folders anywhere in the workspace or a skill, symlinks that
lead out of them, auth profiles, channel tokens, and MCP server arguments, URLs
and env. Each file left out is a warning in the plan. The plan lists the
channels and MCP servers by name, so you can tell the user what to set up
again.

## Steps

### 1. Find the OpenClaw agent

```bash
node scripts/export.mjs --list
```

This prints the state directory and its agents. Prism runs one agent. If
OpenClaw has more than one, ask the user which one to migrate. Without
`--agent`, the export takes the default agent. If OpenClaw lives somewhere
else, pass `--state-dir <dir>`.

### 2. Stop the OpenClaw gateway

```bash
openclaw gateway stop
```

A running gateway keeps writing sessions and jobs, and two assistants would
then answer the same Slack or Telegram messages. Ask the user before you stop
it. Tell them that `openclaw gateway start` brings it back.

### 3. Export

```bash
node scripts/export.mjs --out "$STAGING" [--agent <id>]
```

Use a new, empty directory for `$STAGING`, such as one in your scratch space.
Read `$STAGING/plan.json` and show the user a short summary: the documents
found, the jobs, the skills, the number of sessions, the channels, the MCP
servers and the warnings.

Check each document in `$STAGING/archive/workspace/`. If one is still
OpenClaw's stock template, with only placeholders such as `_(pick something you
like)_`, leave it out in step 4 with `--skip-docs`.

### 4. Import

Prism must be running (`curl -s http://localhost:3003/health`). Run a dry run
first and show the user what it will do:

```bash
node scripts/import.mjs --from "$STAGING" --dry-run
node scripts/import.mjs --from "$STAGING"
```

The import keeps everything that Prism already has:

- **A document** that the user or the agent has edited since install is
  skipped. So is a document on an install from before Prism kept document
  history, since it may hold the user's edits. With the user's agreement,
  rerun with `--overwrite-docs`.
- **The agent's name and heartbeat interval** are kept when the user has
  already set them in Prism. The dry run shows both. With the user's
  agreement, rerun with `--overwrite-settings`.
- **A task** with the same name as a job is skipped.
- **A skill** that is already installed is skipped.
- **An existing `openclaw/` folder** in the workspace means the archive is
  skipped.

Bootstrap is cleared when the Soul or User document is imported, because that
onboarding asks for what those documents already say. The same rules apply to
it: `--skip-docs bootstrapMd` keeps it, and an edited one needs
`--overwrite-docs`. A heartbeat that was off in OpenClaw stays off: its
checklist is not imported. Each document write is
recorded in its version history with the note "Imported from OpenClaw", so the
user can restore the earlier version from the Profile page.

The import finds Prism's folders itself. When a container engine answers, the
agent's commands run in a container and the files go into its volumes.
Otherwise they go to `~/.prism/workspace` and `~/.prism/skills`. If Prism
itself runs in a container, pass `--container <name> --workspace <path>
--skills-dir <path>`. `--only <steps>` runs a subset of `documents`, `name`,
`heartbeat`, `tasks`, `skills` and `archive`.

### 5. Merge the operating rules

The import does not touch Prism's Agent Guide (`agentMd`). It is Prism's
operating manual and also the policy of the tool risk gate, and it outranks the
gate's built-in rules. So a line in it is security policy, not only a note.
OpenClaw's `AGENTS.md` and `TOOLS.md` describe OpenClaw's own mechanics: its
memory files, its heartbeat reply token and its group-chat rules. OpenClaw's
agent also writes to them, so a rule there may come from the agent and not
from the user.

Read both files in `$STAGING/archive/workspace/` and find what the user added:

- **Preferences and facts**, such as their hosts, devices and how they like
  answers. Show them to the user and carry over the ones they agree to.
- **Rules that permit something**, such as running commands, deleting files or
  sending messages without asking. Show each one on its own and tell the user
  that it relaxes Prism's safety checks. Carry it over only if the user says
  yes to that rule. Rules that forbid something can be carried over with the
  preferences.

Append what the user agreed to under a `## From OpenClaw` heading:

```bash
curl -s http://localhost:3003/agents/details | jq -r .agent.agentMd > "$STAGING/agentMd.md"
# append the agreed section to $STAGING/agentMd.md, then:
jq -Rs '{content: ., reason: "Rules carried over from OpenClaw"}' "$STAGING/agentMd.md" \
  | curl -s -X PATCH http://localhost:3003/agents/documents/agentMd \
      -H 'content-type: application/json' --data @-
```

Leave out everything that names OpenClaw's files or commands.

### 6. Report what still needs the user

Read the import report and tell the user:

- **Skipped tasks.** An `event`, `on-exit` or `stream` trigger, and a `command`
  or `script` job, have no direct Prism task. Offer to ask the Prism agent to
  recreate each one, for example as a task that runs when something new
  appears.
- **Timezone.** A job that ran in another timezone now runs in the agent's.
  The user can ask the agent: "Set your timezone to Europe/Helsinki."
- **Channels.** Each channel needs its own setup in Prism. Slack takes
  `SLACK_BOT_TOKEN` and `SLACK_APP_TOKEN` in `~/.prism/.env`. Prism has no
  Telegram, WhatsApp, Discord or Signal channel.
- **MCP servers.** Prism loads MCP servers from Agent Plugins. Offer to
  package each server as a plugin in `~/.prism/plugins/<id>/`, with a
  `plugin.json` and an `mcp.json`. Ask the user for the credentials it needs.
- **Daily notes.** They are in `openclaw/workspace/memory/`, where the agent
  can read them. To make them searchable memory, the user can ask the agent:
  "Read openclaw/workspace/memory and record the facts worth keeping in your
  memory." This makes model calls.
- **OpenClaw itself.** It stays stopped and its data stays where it was. The
  user decides whether to start it again or uninstall it.
