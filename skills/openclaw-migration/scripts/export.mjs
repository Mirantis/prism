#!/usr/bin/env node
// Reads one agent from an OpenClaw state directory and writes a staging folder for
// import.mjs. It opens every OpenClaw file read-only.
//
// Usage: node export.mjs --out <dir> [--state-dir <dir>] [--agent <id>] [--list]
//
// Staging layout:
//   plan.json             what was found, and the warnings
//   archive/workspace/    the agent's workspace, without node_modules and secrets
//   archive/transcripts/  one Markdown file per session
//   skills/<name>/        the user's own skills (managed and workspace), without secrets
//
// Secrets stay behind: `.env` files, key files, credential folders and symlinks that
// lead out of the folder being copied. Each one left out is listed in the warnings.

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import zlib from "node:zlib";
import { createRequire } from "node:module";
import { execFileSync } from "node:child_process";

const args = parseArgs(process.argv.slice(2));
const warnings = [];

// Names that hold credentials, as files or folders, wherever they are in the tree.
const SECRET_NAMES = [
  /^\.env(\..*)?$/,
  /^\.(envrc|netrc|npmrc|pypirc|pgpass|git-credentials)$/,
  /^\.(ssh|aws|gnupg|kube|docker)$/,
  /^(credentials|secrets)$/i,
  /^credentials\.json$/i,
  /^auth-profiles\.json$/,
  /\.(pem|key|p12|pfx|keystore|jks)$/i,
  /^id_(rsa|dsa|ecdsa|ed25519)(\.pub)?$/,
];

const home = process.env.OPENCLAW_HOME || os.homedir();
const stateDir = resolveStateDir();
const config = readConfig();
const agents = listAgents();

if (args.list) {
  console.log(JSON.stringify({ stateDir, agents }, null, 2));
  process.exit(0);
}
if (!args.out) fail("--out <dir> is required");
const out = path.resolve(args.out);
if (fs.existsSync(out) && fs.readdirSync(out).length > 0) fail(`${out} is not empty`);

const agent = args.agent
  ? agents.find((a) => a.id === args.agent)
  : agents.find((a) => a.isDefault);
if (!agent) fail(`no agent ${args.agent ?? "(default)"}; run with --list`);

fs.mkdirSync(out, { recursive: true });
const docs = readDocs(agent.workspace);
copyWorkspace(agent.workspace, path.join(out, "archive", "workspace"));
const transcripts = exportTranscripts(agent.id, path.join(out, "archive", "transcripts"));
const skills = exportSkills(agent.workspace, path.join(out, "skills"));
const allJobs = readCronJobs(agent);
// Since 2026.11.5 the heartbeat is a job that skips its run while its scratch
// checklist is empty; jobs a plugin declares belong to OpenClaw itself.
const heartbeatJob = allJobs.find((j) => j.heartbeat && j.enabled && j.scratch?.trim());
const jobs = allJobs.filter((j) => !j.heartbeat && !j.managed);
for (const j of allJobs.filter((j) => j.managed)) warnings.push(`skipped OpenClaw's own job "${j.name}"`);

const plan = {
  source: { stateDir, configPath: config.path, era: agentEra(agent.id) },
  agent: {
    id: agent.id,
    name: identityName(agent, docs.IDENTITY),
    workspace: agent.workspace,
    otherAgents: agents.filter((a) => a.id !== agent.id).map((a) => a.id),
  },
  documents: Object.fromEntries(
    Object.entries(docs).map(([name, text]) => [name, text === null ? null : { chars: text.length }]),
  ),
  heartbeat: heartbeatJob ? jobHeartbeat(heartbeatJob) : legacyHeartbeat(agent),
  cronJobs: jobs,
  skills,
  transcripts,
  channels: Object.keys(config.data.channels ?? {}),
  // Name and transport only: arguments, URLs and env can hold credentials.
  mcpServers: Object.entries(config.data.mcp?.servers ?? {}).map(([name, s]) => ({
    name,
    transport: s.url ? "http" : "stdio",
  })),
  warnings,
};
fs.writeFileSync(path.join(out, "plan.json"), JSON.stringify(plan, null, 2));
console.log(JSON.stringify({ out, ...summary(plan) }, null, 2));

// ---------------------------------------------------------------------------
// Locations

function resolveStateDir() {
  if (args["state-dir"]) return expand(args["state-dir"]);
  if (process.env.OPENCLAW_STATE_DIR) return expand(process.env.OPENCLAW_STATE_DIR);
  const profile = process.env.OPENCLAW_PROFILE;
  if (profile && profile !== "default") return path.join(home, `.openclaw-${profile}`);
  const current = path.join(home, ".openclaw");
  if (fs.existsSync(current)) return current;
  // Installs from the Clawdbot era keep their state here until Doctor renames it.
  const legacy = path.join(home, ".clawdbot");
  if (fs.existsSync(legacy)) return legacy;
  fail(`no OpenClaw state directory at ${current}; pass --state-dir`);
}

function readConfig() {
  const candidates = [
    process.env.OPENCLAW_CONFIG_PATH,
    path.join(stateDir, "openclaw.json"),
    path.join(stateDir, "clawdbot.json"),
  ].filter(Boolean);
  const file = candidates.find((f) => fs.existsSync(f));
  if (!file) {
    warnings.push("no openclaw.json; using default locations");
    return { path: null, data: {} };
  }
  const text = fs.readFileSync(file, "utf8");
  const data = parseJson5(text);
  if (JSON.stringify(data).includes('"$include"')) {
    warnings.push("openclaw.json uses $include; settings in included files were not read");
  }
  return { path: file, data };
}

// The config is JSON5. The json5 package comes from the OpenClaw install itself.
function parseJson5(text) {
  try {
    return JSON.parse(text);
  } catch {}
  try {
    const bin = fs.realpathSync(execFileSync("which", ["openclaw"], { encoding: "utf8" }).trim());
    return createRequire(bin)("json5").parse(text);
  } catch {}
  fail("openclaw.json is JSON5 and the json5 package of the OpenClaw install was not found");
}

function listAgents() {
  const section = config.data.agents ?? {};
  const defaults = section.defaults ?? {};
  // Current releases keep a keyed map `entries`; older ones an array `list`.
  const declared = section.entries
    ? Object.entries(section.entries).map(([id, e]) => ({ ...e, id }))
    : (section.list ?? []);
  const ids = new Set(declared.map((e) => e.id));
  const agentsDir = path.join(stateDir, "agents");
  if (fs.existsSync(agentsDir)) {
    for (const d of fs.readdirSync(agentsDir)) ids.add(d);
  }
  if (ids.size === 0) ids.add("main");
  const defaultId =
    declared.find((e) => e.default)?.id ?? (ids.has("main") ? "main" : [...ids][0]);

  return [...ids].map((id) => {
    const entry = declared.find((e) => e.id === id) ?? {};
    return {
      id,
      isDefault: id === defaultId,
      name: entry.name ?? entry.identity?.name ?? null,
      workspace: agentWorkspace(id, id === defaultId, entry, defaults),
      heartbeat: entry.heartbeat ?? null,
    };
  });
}

function agentWorkspace(id, isDefault, entry, defaults) {
  if (entry.workspace) return expand(entry.workspace);
  if (!isDefault) {
    return defaults.workspace
      ? path.join(expand(defaults.workspace), id)
      : path.join(stateDir, `workspace-${id}`);
  }
  if (defaults.workspace) return expand(defaults.workspace);
  if (process.env.OPENCLAW_WORKSPACE_DIR) return expand(process.env.OPENCLAW_WORKSPACE_DIR);
  const current = path.join(stateDir, "workspace");
  const profile = process.env.OPENCLAW_PROFILE;
  // Older releases kept a profile's workspace beside the default one.
  const legacy = profile ? path.join(home, ".openclaw", `workspace-${profile}`) : null;
  return !fs.existsSync(current) && legacy && fs.existsSync(legacy) ? legacy : current;
}

function agentEra(id) {
  return fs.existsSync(agentDb(id)) ? "sqlite" : "files";
}

function agentDb(id) {
  return path.join(stateDir, "agents", id, "agent", "openclaw-agent.sqlite");
}

// ---------------------------------------------------------------------------
// Workspace

function readDocs(workspace) {
  const read = (...names) => {
    for (const name of names) {
      const file = path.join(workspace, name);
      if (fs.existsSync(file)) return fs.readFileSync(file, "utf8");
    }
    return null;
  };
  return {
    SOUL: read("SOUL.md"),
    USER: read("USER.md"),
    IDENTITY: read("IDENTITY.md"),
    AGENTS: read("AGENTS.md"),
    TOOLS: read("TOOLS.md"),
    HEARTBEAT: read("HEARTBEAT.md"),
    MEMORY: read("MEMORY.md", "memory.md"),
    BOOT: read("BOOT.md"),
    BOOTSTRAP: read("BOOTSTRAP.md"),
  };
}

function copyWorkspace(from, to) {
  if (!fs.existsSync(from)) {
    warnings.push(`workspace ${from} does not exist`);
    return;
  }
  copyWithoutSecrets(from, to);
}

// Copies a folder like `fs.cpSync`, leaving out node_modules, the secret names above
// and symlinks that point outside `from`. Every left-out secret becomes a warning.
function copyWithoutSecrets(from, to) {
  const root = fs.realpathSync(from);
  fs.cpSync(from, to, {
    recursive: true,
    verbatimSymlinks: true,
    filter: (src) => {
      const name = path.basename(src);
      if (name === "node_modules") return false;
      if (SECRET_NAMES.some((re) => re.test(name))) {
        warnings.push(`left out ${src}: it may hold a secret`);
        return false;
      }
      if (fs.lstatSync(src).isSymbolicLink()) {
        const target = path.resolve(path.dirname(src), fs.readlinkSync(src));
        const real = fs.existsSync(target) ? fs.realpathSync(target) : target;
        if (real !== root && !real.startsWith(root + path.sep)) {
          warnings.push(`left out ${src}: a symlink to ${target}, outside the copied folder`);
          return false;
        }
      }
      return true;
    },
  });
}

function identityName(agent, identityDoc) {
  if (agent.name) return agent.name;
  for (const line of (identityDoc ?? "").split("\n")) {
    const m = line.match(/^\s*-\s*\**name\**\s*:?\s*\**\s*:?\s*(.+)$/i);
    if (m && !m[1].trim().startsWith("_(")) return m[1].replace(/\*/g, "").trim();
  }
  return null;
}

// Before 2026.11.5 the checklist is HEARTBEAT.md in the workspace.
function legacyHeartbeat(agent) {
  const hb = agent.heartbeat ?? config.data.agents?.defaults?.heartbeat;
  if (!hb?.every) return null;
  return { every: hb.every, everyMs: durationMs(hb.every), checklist: null };
}

function jobHeartbeat(job) {
  const everyMs = job.schedule.kind === "every" ? job.schedule.everyMs : null;
  if (!everyMs) warnings.push(`heartbeat job "${job.name}" has a ${job.schedule.kind} schedule; set the interval by hand`);
  return { every: everyMs ? `${everyMs}ms` : null, everyMs, checklist: job.scratch };
}

// ---------------------------------------------------------------------------
// Skills

function exportSkills(workspace, to) {
  // Highest precedence first, so the first copy of a name wins, as in OpenClaw.
  const roots = [
    path.join(workspace, "skills"),
    path.join(workspace, ".agents", "skills"),
    path.join(stateDir, "skills"),
  ];
  const found = [];
  for (const root of roots) {
    if (!fs.existsSync(root)) continue;
    for (const dir of fs.readdirSync(root)) {
      const src = path.join(root, dir);
      if (!fs.existsSync(path.join(src, "SKILL.md"))) continue;
      if (found.some((s) => s.dir === dir)) continue;
      copyWithoutSecrets(src, path.join(to, dir));
      found.push({ dir, from: src });
    }
  }
  return found;
}

// ---------------------------------------------------------------------------
// Transcripts

function exportTranscripts(agentId, to) {
  fs.mkdirSync(to, { recursive: true });
  return agentEra(agentId) === "sqlite"
    ? sqliteTranscripts(agentId, to)
    : jsonlTranscripts(agentId, to);
}

function jsonlTranscripts(agentId, to) {
  const dir = path.join(stateDir, "agents", agentId, "sessions");
  if (!fs.existsSync(dir)) return { sessions: 0 };
  const keys = new Map();
  const index = path.join(dir, "sessions.json");
  if (fs.existsSync(index)) {
    for (const [key, entry] of Object.entries(JSON.parse(fs.readFileSync(index, "utf8")))) {
      keys.set(entry.sessionId, { key, ...entry });
    }
  }
  let sessions = 0;
  // `<id>.trajectory.jsonl` beside each transcript is a run trace, not the conversation.
  const transcriptFiles = fs
    .readdirSync(dir)
    .filter((f) => f.endsWith(".jsonl") && !f.endsWith(".trajectory.jsonl"));
  for (const file of transcriptFiles) {
    const events = fs
      .readFileSync(path.join(dir, file), "utf8")
      .split("\n")
      .filter(Boolean)
      .flatMap((line) => {
        try {
          return [JSON.parse(line)];
        } catch {
          return [];
        }
      });
    const header = events.find((e) => e.type === "session");
    const id = header?.id ?? file.replace(/\.jsonl$/, "");
    const meta = keys.get(id) ?? {};
    writeTranscript(to, {
      id,
      key: meta.key ?? null,
      channel: meta.lastChannel ?? meta.origin?.provider ?? null,
      title: meta.displayName ?? meta.subject ?? null,
      startedAt: header?.timestamp ?? null,
      events,
    });
    sessions++;
  }
  return { sessions };
}

function sqliteTranscripts(agentId, to) {
  const db = openSqlite(agentDb(agentId));
  const windows = db
    .prepare(
      "SELECT session_id, session_key, created_at, channel, display_name FROM session_windows ORDER BY created_at",
    )
    .all();
  const events = db.prepare(
    "SELECT event_json, event_zstd FROM transcript_events WHERE session_id = ? ORDER BY seq",
  );
  let sessions = 0;
  let coldEvents = 0;
  for (const w of windows) {
    const parsed = [];
    for (const row of events.all(w.session_id)) {
      const text =
        row.event_json ??
        (row.event_zstd ? zlib.zstdDecompressSync(row.event_zstd).toString("utf8") : null);
      if (text === null) coldEvents++;
      else parsed.push(JSON.parse(text));
    }
    if (parsed.length === 0) continue;
    writeTranscript(to, {
      id: w.session_id,
      key: w.session_key,
      channel: w.channel,
      title: w.display_name,
      startedAt: isoFromEpoch(w.created_at),
      events: parsed,
    });
    sessions++;
  }
  db.close();
  // Events moved to the cold tier are zstd JSONL files; they are kept as they are.
  const cold = path.join(stateDir, "agents", agentId, "sessions", "cold");
  const hasCold = fs.existsSync(cold);
  if (hasCold) fs.cpSync(cold, path.join(to, "cold"), { recursive: true });
  if (coldEvents > 0) {
    warnings.push(
      hasCold
        ? `${coldEvents} transcript events are in cold archives, copied as archive/transcripts/cold`
        : `${coldEvents} transcript events are in cold archives, and ${cold} does not exist`,
    );
  }
  return { sessions, coldEvents };
}

// Every message entry is rendered in file order. Tool results and thinking are left
// out: they are the agent's working state, not the conversation.
function writeTranscript(to, s) {
  const lines = [`# ${s.title ?? s.key ?? s.id}`, ""];
  if (s.key) lines.push(`- Session: ${s.key}`);
  if (s.channel) lines.push(`- Channel: ${s.channel}`);
  if (s.startedAt) lines.push(`- Started: ${s.startedAt}`);
  lines.push(`- OpenClaw session id: ${s.id}`, "");
  let messages = 0;
  for (const e of s.events) {
    if (e.type !== "message" || !e.message) continue;
    const m = e.message;
    if (m.role !== "user" && m.role !== "assistant") continue;
    const body = renderContent(m.content);
    if (!body.trim()) continue;
    const at = e.timestamp ?? isoFromEpoch(m.timestamp);
    lines.push(`## ${m.role}${at ? ` · ${at}` : ""}`, "", body, "");
    messages++;
  }
  if (messages === 0) return;
  const day = (s.startedAt ?? "undated").slice(0, 10);
  const name = `${day}-${slug(s.key ?? "session")}-${s.id.slice(0, 8)}.md`;
  fs.writeFileSync(path.join(to, name), lines.join("\n"));
}

function renderContent(content) {
  if (typeof content === "string") return content;
  if (!Array.isArray(content)) return "";
  return content
    .map((part) => {
      if (part.type === "text") return part.text;
      if (part.type === "image") return "_[image]_";
      if (part.type === "toolCall") return `_[tool call: ${part.name}]_`;
      return "";
    })
    .filter(Boolean)
    .join("\n\n");
}

// ---------------------------------------------------------------------------
// Scheduled jobs

function readCronJobs(agent) {
  const stateDb = path.join(stateDir, "state", "openclaw.sqlite");
  const raw = fs.existsSync(stateDb) ? sqliteJobs(stateDb) : fileJobs();
  return raw
    .filter((job) => (job.agentId ?? defaultAgentId()) === agent.id)
    .map(normalizeJob);
}

function defaultAgentId() {
  return agents.find((a) => a.isDefault).id;
}

function fileJobs() {
  const store = config.data.cron?.store
    ? expand(config.data.cron.store)
    : path.join(stateDir, "cron", "jobs.json");
  if (!fs.existsSync(store)) return [];
  const data = JSON.parse(fs.readFileSync(store, "utf8"));
  return Array.isArray(data) ? data : (data.jobs ?? []);
}

function sqliteJobs(file) {
  const db = openSqlite(file);
  const rows = db
    .prepare(
      `SELECT j.job_json, j.enabled, j.agent_id, s.content AS scratch
         FROM cron_jobs j
         LEFT JOIN cron_job_scratch s ON s.store_key = j.store_key AND s.job_id = j.job_id
        ORDER BY j.sort_order, j.updated_at`,
    )
    .all();
  db.close();
  return rows.map((r) => ({
    ...JSON.parse(r.job_json),
    enabled: r.enabled === 1,
    agentId: r.agent_id ?? undefined,
    scratch: r.scratch ?? undefined,
  }));
}

// Older stores hold `atMs`, a bare cron string and flat delivery fields; current
// ones hold `{ kind, ... }` objects. Both become one shape here.
function normalizeJob(job) {
  const s = typeof job.schedule === "string" ? { kind: "cron", expr: job.schedule } : (job.schedule ?? {});
  const kind =
    s.kind ?? (s.at || s.atMs ? "at" : s.everyMs ? "every" : s.expr || s.cron ? "cron" : "unknown");
  const p = job.payload ?? {};
  const instruction = p.message ?? p.text ?? null;
  const d = job.delivery ?? {};
  return {
    id: job.id,
    name: job.name ?? job.id,
    enabled: job.enabled !== false,
    schedule: {
      kind,
      expr: s.expr ?? s.cron ?? null,
      tz: s.tz ?? null,
      everyMs: s.everyMs ?? null,
      at: s.at ?? (s.atMs ? new Date(s.atMs).toISOString() : null),
    },
    payloadKind: p.kind ?? null,
    instruction,
    scratch: job.scratch ?? null,
    heartbeat: p.skipIfScratchEmpty === true,
    managed: Boolean(job.declarationKey),
    delivery: {
      mode: d.mode ?? (job.deliver === false ? "none" : null),
      channel: d.channel ?? job.channel ?? p.channel ?? null,
    },
  };
}

// ---------------------------------------------------------------------------
// Helpers

function openSqlite(file) {
  const { DatabaseSync } = createRequire(import.meta.url)("node:sqlite");
  return new DatabaseSync(file, { readOnly: true });
}

function durationMs(text) {
  const m = String(text).trim().match(/^(\d+(?:\.\d+)?)\s*(ms|s|m|h|d)$/);
  if (!m) return null;
  const unit = { ms: 1, s: 1e3, m: 6e4, h: 36e5, d: 864e5 }[m[2]];
  return Math.round(Number(m[1]) * unit);
}

function isoFromEpoch(value) {
  if (typeof value !== "number") return null;
  return new Date(value < 1e12 ? value * 1000 : value).toISOString();
}

function slug(text) {
  return text.replace(/[^A-Za-z0-9]+/g, "-").replace(/^-|-$/g, "").slice(0, 60);
}

function expand(p) {
  return path.resolve(p.startsWith("~") ? path.join(home, p.slice(1)) : p);
}

function summary(plan) {
  return {
    agent: plan.agent,
    era: plan.source.era,
    documents: Object.keys(plan.documents).filter((k) => plan.documents[k]),
    cronJobs: plan.cronJobs.length,
    skills: plan.skills.map((s) => s.dir),
    sessions: plan.transcripts.sessions,
    warnings: plan.warnings,
  };
}

function parseArgs(argv) {
  const result = {};
  for (let i = 0; i < argv.length; i++) {
    const key = argv[i].replace(/^--/, "");
    const next = argv[i + 1];
    if (next === undefined || next.startsWith("--")) result[key] = true;
    else result[key] = argv[++i];
  }
  return result;
}

function fail(message) {
  console.error(`export: ${message}`);
  process.exit(1);
}
