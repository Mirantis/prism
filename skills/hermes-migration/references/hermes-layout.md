# Where Hermes Agent keeps its data

## Home and profiles

| Setting | Home |
|---------|------|
| `HERMES_HOME` | that path |
| `HERMES_DATA_DIR_SUFFIX=<s>` | `~/.hermes<s>` |
| The official Docker image | `/opt/data`, a volume |
| default | `~/.hermes` (`%LOCALAPPDATA%\hermes` on Windows) |

A profile is its own home under `<root>/profiles/<name>`, with the same layout.
A folder there is a profile when it holds `config.yaml`, `.env`, `SOUL.md`,
`profile.yaml`, `auth.json` or `state.db`. The root itself is the `default`
profile. `<root>/active_profile` names the profile a bare `hermes` uses.
`hermes -p <name>` and the `<name>` command alias select a profile.

## Files in a home

| File | Content |
|------|---------|
| `SOUL.md` | The persona, first in the system prompt. Hermes seeds it on first run |
| `memories/MEMORY.md` | The agent's notes. Entries are separated by a line holding `§` |
| `memories/USER.md` | The user profile, in the same format |
| `config.yaml` | Settings, MCP servers, personalities, command approvals. Not copied |
| `profile.yaml` | Profile metadata: `display_name`, `description`, and the Bot Mode title in `ui_meta.hermes-bots.title` |
| `.env`, `auth.json` | API keys, bot tokens and logins. Not copied |
| `state.db` | Sessions and messages (SQLite) |
| `cron/jobs.json` | Scheduled jobs; `cron/output/` holds each run's output |
| `scripts/` | Scripts that cron jobs run |
| `skills/` | Skills, in category folders such as `skills/research/arxiv/SKILL.md` |
| `sessions/sessions.json` | The gateway's map from a chat to its session |

`AGENTS.md`, `.hermes.md` and `HERMES.md` belong to a project folder, not to the
home. They stay with the project.

## Persona

- **SOUL.md** is the user's own text, unless it is one of the texts Hermes
  seeds. The current seed starts "You are Hermes Agent, built by Nous
  Research." Older installers wrote a comment-only `# Hermes Agent Persona`
  scaffold. The export recognises both and marks the document `stock`.
- **Personalities.** `display.personality` in `config.yaml` names the overlay
  applied to every session. The user's own ones are in `personalities` or
  `agent.personalities`, as text or as `{ description, system_prompt }`.

## Skills

- **Bundled skills.** Hermes copies its own skills into `skills/` and records
  each one in `skills/.bundled_manifest` as `name:md5`. The hash covers each
  file's relative path and bytes. A skill whose hash still matches is Hermes's.
  A skill whose hash differs is one the user changed.
- **Hub skills.** `skills/.hub/lock.json` lists them under `installed`, each
  with `source`, `identifier` and `install_path`.
- **Agent-created skills** have no record in either file.
- **External folders.** `skills.external_dirs` in `config.yaml`: one path or a
  list. A relative path is taken from the profile's home
  (`agent/skill_utils.py`).
- `.archive/`, `.hub/` and `.curator_backups/` hold no active skill.

## Scheduled jobs

`cron/jobs.json` is `{ "jobs": [...], "updated_at" }`. A job has:

- **`schedule`.** `{ kind: "cron", expr }`, `{ kind: "interval", minutes }` or
  `{ kind: "once", run_at }`. `timezone` pins a job to a zone; without it the
  job runs in the profile's zone: `HERMES_TIMEZONE`, then `timezone` in
  `config.yaml`, else the host's local time. Hermes reads `expr` with
  croniter's defaults: a sixth field is seconds at the end, a seventh is the
  year, and a job whose day-of-month and day-of-week are both restricted runs
  on either day. Prism puts seconds first and needs both days to match.
- **What runs.** `prompt` and `skills`. A job with `no_agent: true` runs only
  its `script`. A job with `script` runs it first and gives its output to the
  agent. A job with `monitor_script` or `monitor_url` runs the agent only when
  the monitor sees a change. `context_from` names jobs whose last output the
  run reads.
- **`deliver`.** A comma-separated list: `local` (files in `cron/output/`),
  `origin` (the chat in `origin.platform`), `inbox`, `bot-chat`, `all`, or a
  platform such as `telegram` or `slack:<channel>`.
- **State.** `enabled`, `state` (`scheduled`, `paused`, `completed`, `error`), and
  `repeat: { times, completed }`, where `times: null` runs until stopped.

## Sessions

`state.db` has the tables `sessions` and `messages`.

- **sessions.** `id`, `source` (`cli`, `telegram`, `discord`, `cron`, ...),
  `title`, `started_at` (Unix seconds), and `parent_session_id`, which links a
  session to the one that a compression or a branch continued. A session from
  `subagent`, `cron`, `batch`, `kanban`, `curator` or `tool` is a run, not a
  chat. The export leaves runs out.
- **messages.** `session_id`, `role` (`user`, `assistant`, `tool`), `content`,
  `tool_calls` (JSON) and `timestamp`. Content that starts with `\0json:` is a
  JSON list of parts. A row with `active = 0` and `compacted = 0` was rewound.
  A row with `_compressed_summary = 1` is a summary that Hermes wrote, not a
  message.

Older databases can lack some of these columns. The export reads the columns
that exist.

## Not migrated

- **Secrets.** `.env`, `auth.json`, and the commands, URLs, headers and env of
  the MCP servers in `config.yaml`.
- **External memory.** `memory.provider` names a service such as Honcho or
  mem0 that keeps memories outside the home.
- **Loops.** `/loop` and the retired `/heartbeat` belong to one session.
- **Kanban boards, goals, checkpoints, logs and caches.**

## Hermes's own commands

| Command | What it does |
|---------|--------------|
| `hermes profile list` | Lists the profiles |
| `hermes [-p <name>] gateway stop` / `start` | Stops or starts the gateway, which runs the messaging platforms and the cron jobs |
| `hermes gateway list` | Shows each profile's gateway and whether it runs |
| `hermes cron list` | Lists the jobs |
| `hermes sessions export` | Writes sessions as Markdown or JSONL |
