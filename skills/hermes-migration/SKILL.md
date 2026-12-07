---
name: hermes-migration
description: Migrate a user's Hermes Agent (Nous Research) on this machine to Prism. Copies the persona (SOUL.md), the user profile and memory, the scheduled cron jobs, the user's own skills and the chat history into the running Prism runtime. Use when the user asks to move, migrate, import or copy their Hermes or Hermes Agent profile, data, memory or settings into Prism.
---

# Migrate from Hermes Agent to Prism

Two scripts do the copying. `scripts/export.py` reads one Hermes profile and
writes a staging folder. `scripts/import.py` loads that folder into Prism. Both
need Python 3.9 or later and nothing outside its standard library. The export
reads Hermes's YAML files with the Python of the Hermes install, which it finds
itself. Neither script writes to the Hermes home, so Hermes stays as it was.

`references/hermes-layout.md` says where Hermes keeps each kind of data. Read it
when a script reports something it could not find.

## What goes where

| Hermes | Prism |
|--------|-------|
| `SOUL.md`, unless it is still the persona Hermes seeds | Soul document |
| `memories/USER.md`, one list item per entry | User document |
| `memories/MEMORY.md`, one list item per entry | Memory document |
| Profile title (`profile.yaml`) | Agent name |
| Cron jobs (`cron/jobs.json`) | Scheduled tasks |
| Skills the user wrote, installed from a hub or changed, from `skills/` and `skills.external_dirs` | Prism skills directory |
| `SOUL.md`, `memories/`, `cron/` (with each run's output) and `scripts/` | `hermes/` in Prism's workspace |
| Chat sessions in `state.db`, as one Markdown file per session | `hermes/transcripts/` in Prism's workspace |
| The selected personality and the command approvals | Merged by you in step 5 |

The bundled skills that Hermes installs and the user never changed stay
behind: they are written for Hermes's own tools.

The scripts leave out files and folders named like credentials (`.env`,
`auth.json`, `config.yaml`, key files and credential folders), and symlinks
that lead out of a copied folder or to a left-out file. Each one left out is a
warning in the plan. Scripts, cron output and chat transcripts are copied as
they are, so a token written in them comes along. The plan lists the channels
and MCP servers by name, so you can tell the user what to set up again.

## Steps

### 1. Find the Hermes profile

```bash
python3 scripts/export.py --list
```

This prints the Hermes root and its profiles. Prism runs one agent. If Hermes
has more than one profile with data, ask the user which one to migrate.
Without `--profile`, the export takes the profile a bare `hermes` uses. If
Hermes lives somewhere else, such as the data volume of its Docker container,
pass `--hermes-home <dir>`.

### 2. Stop the Hermes gateway

```bash
hermes -p <profile> gateway stop
```

A running gateway keeps writing sessions and memory and runs the cron jobs, and
two assistants would then answer the same Telegram or Slack messages. Ask the
user before you stop it. One gateway can serve every profile, so stopping it
can stop the user's other profiles too: say so when `--list` showed more than
one. Tell them that `hermes -p <profile> gateway start` brings it back.

### 3. Export

```bash
python3 scripts/export.py --out "$STAGING" [--profile <name>]
```

Use a new, empty directory for `$STAGING`, such as one in your scratch space.
Read `$STAGING/plan.json` and show the user a short summary: the documents
found, the jobs, the skills, the number of sessions, the channels, the MCP
servers and the warnings. If a warning says `config.yaml` was not read, rerun
the export with the Python of the Hermes install.

Read `$STAGING/documents/SOUL.md`. If it says the agent is Hermes Agent or was
built by Nous Research, ask the user whether to keep those lines, and edit the
staged file as they decide.

Tell the user that `$STAGING/archive/scripts`, the cron output in
`$STAGING/archive/cron` and the transcripts in `$STAGING/archive/transcripts`
go into Prism's workspace as they are, where the agent and its commands can
read them. A token in a job script or a key pasted into a chat comes along.
Delete the folders the user wants left out before the import.

### 4. Import

Prism must be running (`curl -s http://localhost:3003/health`). Run a dry run
first and show the user what it will do:

```bash
python3 scripts/import.py --from "$STAGING" --dry-run
python3 scripts/import.py --from "$STAGING"
```

The import keeps everything that Prism already has:

- **A document** that the user or the agent has edited since install is
  skipped. So is a document on an install from before Prism kept document
  history, since it may hold the user's edits. With the user's agreement,
  rerun with `--overwrite-docs`.
- **The agent's name** is kept when the user has already set it in Prism. The
  dry run shows it. With the user's agreement, rerun with
  `--overwrite-settings`. A profile title that Prism's name rule refuses is
  skipped: ask the user for a name.
- **A task** with the same name as a job is skipped. A paused job becomes a
  paused task.
- **A skill** whose folder or name Prism already has is skipped.
- **An existing `hermes/` folder** in the workspace means the archive is
  skipped.

Bootstrap is cleared when the Soul or User document is imported, because that
onboarding asks for what those documents already say. The same rules apply to
it: `--skip-docs bootstrapMd` keeps it, and an edited one needs
`--overwrite-docs`. Each document write is recorded in its version history with
the note "Imported from Hermes Agent", so the user can restore the earlier
version from the Profile page.

The import finds Prism's folders itself. When a container engine answers, the
agent's commands run in a container and the files go into its volumes.
Otherwise they go to `~/.prism/workspace` and `~/.prism/skills`. If Prism
itself runs in a container, pass `--container <name> --workspace <path>
--skills-dir <path>`. `--only <steps>` runs a subset of `documents`, `name`,
`tasks`, `skills` and `archive`.

### 5. Merge the personality and the approvals

The import does not touch these. Find them in `plan.json`:

- **`personality`.** `selected` is the personality Hermes applied to every new
  session, and `custom` holds the text of the user's own ones. When one is
  selected, show its text to the user and offer to append it to the Soul
  document. A built-in personality has no text in the plan: describe it from
  its name, such as "concise" or "teacher", and ask.
- **`commandAllowlist`.** Each entry is a kind of dangerous command that the
  user approved with "Always" in Hermes. Prism's tool risk gate reads the Agent
  Guide (`agentMd`) as its policy, and that policy outranks the gate's built-in
  rules. So a rule there is security policy. Show each entry on its own, tell
  the user that it relaxes Prism's safety checks, and carry it over only if the
  user says yes to that entry.

Append what the user agreed to: the personality to `soulMd`, and the rules to
`agentMd` under a `## From Hermes` heading. For each document:

```bash
DOC=agentMd   # or soulMd
curl -s http://localhost:3003/agents/details | jq -r ".agent.$DOC" > "$STAGING/$DOC.md"
# append the agreed text to $STAGING/$DOC.md, then:
jq -Rs '{content: ., reason: "Carried over from Hermes Agent"}' "$STAGING/$DOC.md" \
  | curl -s -X PATCH "http://localhost:3003/agents/documents/$DOC" \
      -H 'content-type: application/json' --data @-
```

### 6. Report what still needs the user

Read the import report and tell the user:

- **Refused writes.** `refused` lists each write that Prism answered with an
  error, such as a task for a Slack channel that is not linked to Prism, and
  each skill or archive copy that failed. The import went on after it, and a
  failed copy left no folder behind. Fix the cause, then rerun the import:
  what is already in Prism is skipped.
- **Skipped jobs.** A script-only job, a job that runs a script first and a
  job with a monitor have no direct Prism task. Their scripts are in
  `hermes/scripts/`. A cron schedule that names a year, or one that runs on a
  day of the month or a day of the week, has no Prism schedule that runs at
  the same times: Prism runs a task only on a day that matches both. Offer to
  ask the Prism agent to recreate each one, for example as a task that runs
  when something new appears.
- **Changed jobs.** The warnings name each job that stopped after a number of
  runs, read another job's output, ran in a folder of its own or posted
  somewhere the task does not. A job for a platform Prism does not have posts
  to the web chat. Offer to edit the task.
- **Skills.** A skill written for Hermes can name Hermes's tools. A task that
  used a bundled Hermes skill names a skill that Prism does not have. Offer to
  adapt each one.
- **Timezone.** A job that ran in another timezone now runs in the agent's.
  The user can ask the agent: "Set your timezone to Europe/Helsinki."
- **Channels.** Each channel needs its own setup in Prism. Slack takes
  `SLACK_BOT_TOKEN` and `SLACK_APP_TOKEN` in `~/.prism/.env`. Prism has no
  Telegram, Discord, WhatsApp or Signal channel.
- **MCP servers.** Prism loads MCP servers from Agent Plugins. Offer to
  package each server as a plugin in `~/.prism/plugins/<id>/`, with a
  `plugin.json` and an `mcp.json`. The user's `config.yaml` has each server's
  command or URL. Ask the user for the credentials it needs.
- **A memory provider.** When `memoryProvider` is set, Hermes also kept
  memories in that service. They are not exported.
- **Cron output and transcripts.** They are in `hermes/` in the workspace,
  where the agent can read them. To make them searchable memory, the user can
  ask the agent: "Read hermes/transcripts and record the facts worth keeping
  in your memory." This makes model calls.
- **Hermes itself.** It stays stopped and its data stays where it was. The
  user decides whether to start it again or uninstall it.
