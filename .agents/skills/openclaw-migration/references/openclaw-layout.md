# Where OpenClaw keeps its data

OpenClaw has two storage layouts. Releases up to about 2026.5 keep sessions as
JSONL files and jobs in `cron/jobs.json`. Later releases keep both in SQLite,
and `openclaw doctor --fix` converts an older install. `export.mjs` reads both.
It takes the SQLite layout when
`agents/<id>/agent/openclaw-agent.sqlite` exists.

## State directory

| Setting | Directory |
|---------|-----------|
| `OPENCLAW_STATE_DIR` | that path |
| `OPENCLAW_PROFILE=<name>` (or `--profile <name>`, `--dev`) | `~/.openclaw-<name>` |
| default | `~/.openclaw` |
| Clawdbot-era install, not yet renamed | `~/.clawdbot` |

`OPENCLAW_HOME` replaces `$HOME` in every default path. The config is
`<state>/openclaw.json` (`clawdbot.json` before the rename), or
`OPENCLAW_CONFIG_PATH`. It is JSON5.

## Agents and workspaces

- **Agent list.** Current releases use `agents.entries.<id>`, older ones the
  array `agents.list[]`. Each entry can set `workspace`, `name`, `identity`,
  `model` and `heartbeat`. The default agent is `main` in older releases.
  Current onboarding makes the id from the agent's name, such as `nova`.
- **Default agent workspace.** `agents.defaults.workspace`, else
  `OPENCLAW_WORKSPACE_DIR`, else `<state>/workspace`.
- **Other agents' workspaces.** The entry's `workspace`, else
  `<agents.defaults.workspace>/<id>`, else `<state>/workspace-<id>`.

## Workspace files

| File | Content |
|------|---------|
| `AGENTS.md` | Operating rules. Current releases merge `TOOLS.md` into its `## Tools` section |
| `SOUL.md` | Persona, tone and boundaries |
| `USER.md` | Who the user is and how to address them |
| `IDENTITY.md` | `- Name:`, `Creature:`, `Vibe:`, `Emoji:`, `Avatar:` lines |
| `TOOLS.md` | The user's notes on local tools and hosts (older releases) |
| `HEARTBEAT.md` | The heartbeat checklist (before 2026.11.5) |
| `MEMORY.md` | Curated long-term memory (`memory.md` in older releases) |
| `memory/YYYY-MM-DD*.md` | Daily notes |
| `BOOTSTRAP.md` | First-run ritual. If it is still there, onboarding never finished |
| `BOOT.md` | Startup checklist for the `boot-md` hook |

## Heartbeat

- **Before 2026.11.5.** `agents.defaults.heartbeat.every`, or the same key on
  an agent entry. The value is a duration such as `30m` or `1h`, and `0m` turns
  the heartbeat off. The checklist is `HEARTBEAT.md`.
- **From 2026.11.5.** The heartbeat is the "Proactive check (<agent>)" job,
  which onboarding creates disabled. Its payload has `skipIfScratchEmpty: true`.
  Its checklist is the job's scratch, in the `cron_job_scratch` table, and the
  user sets it with `openclaw cron scratch <id> --set`. The export takes an
  enabled job with that flag and a checklist as the heartbeat.

## Scheduled jobs

- **Storage.** Older releases use `<state>/cron/jobs.json` (`{ version, jobs }`,
  or `cron.store`). Current releases use the `cron_jobs.job_json` column in
  `<state>/state/openclaw.sqlite`.
- **Schedules.** `{ kind: "at", at }`, `{ kind: "every", everyMs }` and
  `{ kind: "cron", expr, tz }`. Current releases add `event`, `on-exit` and
  `stream`.
- **Payloads.** `{ kind: "agentTurn", message }`, `{ kind: "systemEvent", text }`,
  and in current releases `command` and `script`.
- **Delivery.** `{ mode: "none" | "announce" | "webhook", channel, to }`.
- **Plugin jobs.** A job with a `declarationKey`, such as
  `memory-core:memory-dreaming-promotion`, belongs to an OpenClaw plugin. The
  export leaves it out.

## Sessions

- **Older releases.** The transcripts are
  `<state>/agents/<id>/sessions/<sessionId>.jsonl`, and the index is
  `sessions.json`. The index maps a session key to its entry, with `sessionId`,
  `origin`, `lastChannel` and `displayName`. A `<sessionId>.trajectory.jsonl`
  beside each transcript is a run trace, not the conversation.
- **Current releases.** `openclaw-agent.sqlite` has the `session_windows` and
  `transcript_events` tables. An event is JSON in `event_json`, or
  zstd-compressed in `event_zstd`. When both are null, the event is in a cold
  archive under `sessions/cold/*.jsonl.zst`.
- **Line format.** Each transcript line is
  `{ type, id, parentId, timestamp, ... }`. The first line has the type
  `session`. A `message` line holds
  `message: { role: "user" | "assistant" | "toolResult", content, timestamp }`.
  The channel and the sender are part of the user text, in a prefix such as
  `[Telegram Alice ...]`.

## Not migrated

- **Secrets.** `<state>/.env`, `credentials/`, `agents/<id>/agent/auth-profiles.json`
  and the `auth_profile_*` tables. Channel tokens in `channels.*` are secrets too.
- **The memory search index.** `memory/<id>.sqlite`, or the `memory_index_*`
  tables. It is built from the Markdown files.

## OpenClaw's own commands

| Command | What it does |
|---------|--------------|
| `openclaw gateway stop` / `start` | Stops or starts the assistant |
| `openclaw backup create` | Writes a `.tar.gz` of config, sessions and workspace |
| `openclaw automations list --all --json` | Lists the jobs in a current release |
