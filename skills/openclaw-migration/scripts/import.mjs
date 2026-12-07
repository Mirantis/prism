#!/usr/bin/env node
// Loads a staging folder written by export.mjs into a running Prism runtime.
//
// Usage: node import.mjs --from <staging> [--dry-run] [--url <runtime url>]
//          [--only documents,name,heartbeat,tasks,skills,archive]
//          [--skip-docs soulMd,userMd] [--overwrite-docs] [--overwrite-settings]
//          [--data-dir <dir>] [--workspace <dir>] [--skills-dir <dir>] [--container <name>]
//
// Every step leaves what Prism already has: a document the user has edited, a name or
// heartbeat interval other than the default, a skill or a task with the same name, and
// an existing openclaw/ archive folder. --overwrite-docs and --overwrite-settings
// replace the first two, with the user's agreement. Running it twice changes nothing
// the second time.
//
// skills/hermes-migration/scripts/import.py is the same importer for Hermes Agent: a fix
// to a route, a field or a delivery target here belongs there too.

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import crypto from "node:crypto";
import { execFileSync } from "node:child_process";

const STEPS = ["documents", "name", "heartbeat", "tasks", "skills", "archive"];
const MIN_HEARTBEAT_MS = 60_000;
const MAX_HEARTBEAT_MS = 7 * 24 * 3_600_000;
const REASON = "Imported from OpenClaw";
// A new agent's values: AGENT_NAME's default in backend/src/config.rs and the column
// default in prisma/sqlite/schema.prisma, and DEFAULT_HEARTBEAT_INTERVAL_MS.
const DEFAULT_NAMES = ["Prism", "Prism Agent"];
const DEFAULT_HEARTBEAT_MS = 28_800_000;
// SEED_REASON in backend/src/services/document_revision_service.rs. The upgrade
// baseline is a `seed` revision too, but it holds whatever the user wrote before it.
const SEED_REASON = "Created with the agent.";

const args = parseArgs(process.argv.slice(2));
if (!args.from) fail("--from <staging> is required");
const staging = path.resolve(args.from);
const plan = JSON.parse(fs.readFileSync(path.join(staging, "plan.json"), "utf8"));
const url = (args.url ?? process.env.PRISM_HTTP_URL ?? "http://localhost:3003").replace(/\/$/, "");
const dryRun = Boolean(args["dry-run"]);
const steps = args.only ? args.only.split(",") : STEPS;
const unknown = steps.filter((s) => !STEPS.includes(s));
if (unknown.length > 0) fail(`unknown step ${unknown.join(", ")}; the steps are ${STEPS.join(", ")}`);
const skipDocs = new Set(args["skip-docs"] ? args["skip-docs"].split(",") : []);
const report = { dryRun, done: [], skipped: [], warnings: [] };

await api("GET", "/health");
const { agent } = await api("GET", "/agents/details");
const target = resolveFileTarget();

for (const step of steps) {
  await { documents, name, heartbeat, tasks, skills, archive }[step]();
}
console.log(JSON.stringify({ target: target.describe, ...report }, null, 2));

// ---------------------------------------------------------------------------
// Steps

async function documents() {
  const soul = readArchived("SOUL.md");
  // Its own title line is dropped, since it sits under the Soul's `## Identity`.
  const identity = readArchived("IDENTITY.md")?.replace(/^#[^\n]*\n+/, "");
  const wanted = {
    soulMd: soul && (identity ? `${soul}\n\n## Identity\n\n${identity}` : soul),
    userMd: readArchived("USER.md"),
    memoryMd: readArchived("MEMORY.md") ?? readArchived("memory.md"),
    heartbeatMd: plan.heartbeat?.checklist ?? readArchived("HEARTBEAT.md"),
  };
  // A checklist the user turned off in OpenClaw would run on Prism's schedule.
  if (plan.heartbeat?.everyMs === 0 && hasContent(wanted.heartbeatMd)) {
    wanted.heartbeatMd = null;
    report.skipped.push("heartbeatMd: the heartbeat was off in OpenClaw, so its checklist was not imported");
  }
  let wroteIdentity = false;
  for (const [field, content] of Object.entries(wanted)) {
    if (!hasContent(content) || !(await mayReplace(field))) continue;
    await write(`${field}: ${content.length} chars`, () =>
      api("PATCH", `/agents/documents/${field}`, { content, reason: REASON }),
    );
    if (field === "soulMd" || field === "userMd") wroteIdentity = true;
  }
  // The onboarding script asks who the user is. The imported documents answer that.
  if (wroteIdentity && agent.bootstrapMd?.trim() && (await mayReplace("bootstrapMd"))) {
    await write("bootstrapMd: cleared", () =>
      api("PATCH", "/agents/documents/bootstrapMd", { content: "", reason: REASON }),
    );
  }
  const guide = ["AGENTS.md", "TOOLS.md"].filter((f) => readArchived(f));
  if (guide.length > 0) {
    report.warnings.push(`${guide.join(" and ")} not imported: merge the user's own rules into agentMd by hand`);
  }
}

async function name() {
  const wanted = plan.agent.name?.trim();
  if (!wanted || wanted === agent.name) return;
  if (!DEFAULT_NAMES.includes(agent.name) && !args["overwrite-settings"]) {
    report.skipped.push(`name: Prism's agent is already named ${agent.name}; rerun with --overwrite-settings to rename it ${wanted}`);
    return;
  }
  await write(`name: ${agent.name} -> ${wanted}`, () => api("PATCH", "/agents/name", { name: wanted }));
}

async function heartbeat() {
  const hb = plan.heartbeat;
  if (!hb) return;
  const everyMs = hb.everyMs;
  if (everyMs === 0) {
    report.warnings.push("the heartbeat was off in OpenClaw; Prism's heartbeat interval was left as it is");
    return;
  }
  if (!everyMs) {
    if (hb.every) report.warnings.push(`heartbeat interval ${hb.every} could not be read; set it by hand`);
    return;
  }
  const intervalMs = Math.min(Math.max(everyMs, MIN_HEARTBEAT_MS), MAX_HEARTBEAT_MS);
  const current = Number(agent.heartbeatIntervalMs);
  if (intervalMs === current) return;
  if (current !== DEFAULT_HEARTBEAT_MS && !args["overwrite-settings"]) {
    report.skipped.push(`heartbeat interval: Prism's is already set to ${current} ms; rerun with --overwrite-settings to use ${intervalMs} ms`);
    return;
  }
  if (intervalMs !== everyMs) report.warnings.push(`heartbeat ${plan.heartbeat.every} clamped to ${intervalMs} ms`);
  await write(`heartbeat interval: ${intervalMs} ms`, () =>
    api("PATCH", "/agents/heartbeat/interval", { intervalMs }),
  );
}

async function tasks() {
  const existing = new Set((await api("GET", "/agents/cron-tasks")).map((t) => t.name));
  for (const job of plan.cronJobs) {
    const task = toPrismTask(job);
    if (task.skip) {
      report.skipped.push(`task "${job.name}": ${task.skip}`);
      continue;
    }
    if (existing.has(task.body.name)) {
      report.skipped.push(`task "${job.name}": a task with this name exists`);
      continue;
    }
    if (job.schedule.tz && job.schedule.tz !== agent.timezone) {
      report.warnings.push(
        `task "${job.name}" ran in ${job.schedule.tz}; Prism runs it in the agent's timezone ${agent.timezone}`,
      );
    }
    await write(`task "${task.body.name}": ${task.body.schedule}`, async () => {
      const created = await api("POST", "/agents/cron-tasks", task.body);
      if (!job.enabled) await api("PATCH", `/agents/cron-tasks/${created.id}`, { isActive: false });
    });
  }
}

async function skills() {
  const dir = path.join(staging, "skills");
  if (!fs.existsSync(dir)) return;
  for (const skill of fs.readdirSync(dir)) {
    const dest = path.posix.join(target.skillsDir, skill);
    if (target.exists(dest)) {
      report.skipped.push(`skill ${skill}: already installed`);
      continue;
    }
    await write(`skill ${skill} -> ${dest}`, () => target.copy(path.join(dir, skill), dest));
  }
}

async function archive() {
  const dest = path.posix.join(target.workspace, "openclaw");
  if (target.exists(dest)) {
    report.skipped.push(`archive: ${dest} exists`);
    return;
  }
  await write(`archive -> ${dest}`, () => target.copy(path.join(staging, "archive"), dest));
}

// ---------------------------------------------------------------------------
// Mapping

// Prism reads a cron expression, "every N minutes|hours" and "in N minutes".
function toPrismTask(job) {
  if (!job.instruction) return { skip: `payload ${job.payloadKind ?? "unknown"} has no prompt` };
  const s = job.schedule;
  let schedule;
  if (s.kind === "cron" && s.expr) schedule = s.expr;
  else if (s.kind === "every") {
    schedule = everySchedule(s.everyMs);
    if (!schedule) {
      return { skip: `an interval of ${s.everyMs} ms has no Prism schedule of the same cadence; ask the agent to recreate it` };
    }
  } else if (s.kind === "at" && s.at) {
    const minutes = Math.ceil((Date.parse(s.at) - Date.now()) / 60_000);
    if (!(minutes > 0)) return { skip: `one-shot time ${s.at} has passed` };
    schedule = `in ${minutes} minutes`;
  } else {
    return { skip: `schedule kind ${s.kind} has no Prism equivalent; ask the agent to recreate it` };
  }
  const instruction = job.scratch ? `${job.instruction}\n\nChecklist:\n${job.scratch}` : job.instruction;
  return { body: { name: job.name, schedule, instruction, deliverTo: deliverTo(job.delivery) } };
}

// Prism turns "every N minutes" into `*/N * * * *` and "every N hours" into
// `0 */N * * *`, so N must divide 60 or 24 to keep the cadence. A day and a week are
// cron expressions. Any other interval would run on a different cadence.
function everySchedule(ms) {
  const minutes = ms / 60_000;
  const hours = ms / 3_600_000;
  if (Number.isInteger(hours) && hours > 0 && 24 % hours === 0) return hours === 24 ? "0 0 * * *" : `every ${hours} hours`;
  if (Number.isInteger(minutes) && minutes > 0 && 60 % minutes === 0) return `every ${minutes} minutes`;
  if (hours === 7 * 24) return "0 0 * * 0";
  return null;
}

function deliverTo(delivery) {
  if (delivery.mode === "none") return "none";
  if (delivery.channel === "slack" || delivery.channel === "teams") return delivery.channel;
  return "all";
}

// A document may be replaced when the user left it out of --skip-docs, and it is
// still the one created with the agent or the user agreed with --overwrite-docs.
async function mayReplace(field) {
  if (skipDocs.has(field)) {
    report.skipped.push(`${field}: skipped by --skip-docs`);
    return false;
  }
  if (!args["overwrite-docs"] && (await editedSinceInstall(field))) {
    report.skipped.push(`${field}: changed since install; rerun with --overwrite-docs to replace it`);
    return false;
  }
  return true;
}

// Only the revision written when the agent was created counts as unedited. The
// upgrade baseline, a document written outside the history (`drifted`) and a
// document with no history may all hold the user's own text.
async function editedSinceInstall(field) {
  const history = await api("GET", `/agents/documents/${field}/revisions`);
  const newest = history.revisions[0];
  return history.drifted || newest?.method !== "seed" || newest.reason !== SEED_REASON;
}

// OpenClaw reads a file of only headings, comments and blank lines as empty.
function hasContent(text) {
  return (text ?? "").split("\n").some((line) => {
    const t = line.trim();
    return t && !t.startsWith("#") && !/^<!--.*-->$/.test(t);
  });
}

function readArchived(file) {
  const p = path.join(staging, "archive", "workspace", file);
  if (!fs.existsSync(p)) return null;
  // Strip a leading YAML frontmatter block; Prism documents are plain Markdown.
  return fs.readFileSync(p, "utf8").replace(/^---\n[\s\S]*?\n---\n+/, "").trim();
}

// ---------------------------------------------------------------------------
// Where files go

// A runtime with a container engine runs the agent's commands in the container
// `prism-agent-exec-<first 12 hex of sha256(data dir)>`, whose skills and workspace
// are volumes. Otherwise they are host paths.
function resolveFileTarget() {
  const dataDir = path.resolve(args["data-dir"] ?? process.env.PRISM_DATA_DIR ?? path.join(os.homedir(), ".prism"));
  const container =
    args.container ??
    `prism-agent-exec-${crypto.createHash("sha256").update(dataDir).digest("hex").slice(0, 12)}`;
  if (containerRunning(container)) {
    const workspace = args.workspace ?? "/prism/workspace";
    const skillsDir = args["skills-dir"] ?? "/prism/skills";
    return {
      describe: { container, workspace, skillsDir },
      workspace,
      skillsDir,
      exists: (p) => run("docker", ["exec", container, "test", "-e", p], true),
      // -a keeps the file owner, which is the runtime's uid inside the container.
      copy: (src, dest) => {
        run("docker", ["exec", container, "mkdir", "-p", path.posix.dirname(dest)]);
        run("docker", ["cp", "-a", src, `${container}:${dest}`]);
      },
    };
  }
  if (args.container) fail(`container ${container} is not running`);
  const workspace = path.resolve(args.workspace ?? process.env.SHELL_WORKSPACE_ROOT ?? path.join(dataDir, "workspace"));
  const skillsDir = path.resolve(args["skills-dir"] ?? process.env.PRISM_SKILLS_DIR ?? path.join(dataDir, "skills"));
  if (!fs.existsSync(workspace)) fail(`workspace ${workspace} does not exist; pass --workspace`);
  return {
    describe: { workspace, skillsDir },
    workspace,
    skillsDir,
    exists: (p) => fs.existsSync(p),
    copy: (src, dest) => fs.cpSync(src, dest, { recursive: true, verbatimSymlinks: true }),
  };
}

function containerRunning(name) {
  try {
    return execFileSync("docker", ["inspect", "-f", "{{.State.Running}}", name], {
      encoding: "utf8",
      stdio: ["ignore", "pipe", "ignore"],
    }).trim() === "true";
  } catch {
    return false;
  }
}

function run(cmd, argv, asTest = false) {
  try {
    execFileSync(cmd, argv, { stdio: ["ignore", "ignore", "pipe"] });
    return true;
  } catch (err) {
    if (asTest) return false;
    throw err;
  }
}

// ---------------------------------------------------------------------------
// Helpers

async function write(description, action) {
  if (!dryRun) await action();
  report.done.push(description);
}

async function api(method, route, body) {
  const res = await fetch(`${url}${route}`, {
    method,
    headers: body ? { "content-type": "application/json" } : {},
    body: body ? JSON.stringify(body) : undefined,
  }).catch((err) => fail(`${url} is not answering (${err.message}); start Prism first`));
  const text = await res.text();
  if (!res.ok) fail(`${method} ${route} answered ${res.status}: ${text}`);
  return text ? JSON.parse(text) : null;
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
  console.error(`import: ${message}`);
  process.exit(1);
}
