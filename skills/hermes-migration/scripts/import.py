#!/usr/bin/env python3
"""Loads a staging folder written by export.py into a running Prism runtime.

Usage: python3 import.py --from <staging> [--dry-run] [--url <runtime url>]
         [--only documents,name,tasks,skills,archive]
         [--skip-docs soulMd,userMd] [--overwrite-docs] [--overwrite-settings]
         [--data-dir <dir>] [--workspace <dir>] [--skills-dir <dir>] [--container <name>]

Every step leaves what Prism already has: a document the user has edited, a name other
than the default, a skill or a task with the same name, and an existing hermes/ archive
folder. --overwrite-docs and --overwrite-settings replace the first two, with the user's
agreement. Running it twice changes nothing the second time. A write Prism refuses, and
a copy that fails, is listed in the report's `refused`, and the import goes on with the
next one.

skills/openclaw-migration/scripts/import.mjs is the same importer for OpenClaw: a fix to a
route, a field or a delivery target here belongs there too.
"""

import hashlib
import json
import math
import os
import shutil
import subprocess
import sys
import time
import unicodedata
import urllib.error
import urllib.request
from datetime import datetime
from pathlib import Path

STEPS = ["documents", "name", "tasks", "skills", "archive"]
REASON = "Imported from Hermes Agent"
# A new agent's name: AGENT_NAME's default in backend/src/config.rs, and the column
# default in prisma/sqlite/schema.prisma.
DEFAULT_NAMES = {"Prism", "Prism Agent"}
# SEED_REASON in backend/src/services/document_revision_service.rs. The upgrade
# baseline is a `seed` revision too, but it holds whatever the user wrote before it.
SEED_REASON = "Created with the agent."
# The Prism delivery targets that name a chat platform (DELIVER_TARGETS).
PRISM_PLATFORMS = {"slack", "teams"}
# Hermes's own chat surfaces, which are Prism's web chat.
CHAT_SURFACES = {"inbox", "bot-chat", "desktop", "webapp", "web"}
# backend/src/lib/agent_name.rs: the longest name in UTF-16 units, and the punctuation allowed.
AGENT_NAME_MAX = 64
AGENT_NAME_PUNCTUATION = set("-'\u2019.&")


class ApiError(Exception):
    """Prism answered an error status."""


class CopyError(Exception):
    """A folder could not be copied into Prism's skills or workspace."""


def main():
    global args, plan, staging, url, dry_run, report, agent, target
    args = parse_args(sys.argv[1:])
    if not args.get("from"):
        fail("--from <staging> is required")
    staging = Path(args["from"]).expanduser().resolve()
    plan = json.loads((staging / "plan.json").read_text())
    url = str(args.get("url") or os.environ.get("PRISM_HTTP_URL") or "http://localhost:3003").rstrip("/")
    dry_run = bool(args.get("dry-run"))
    steps = args["only"].split(",") if args.get("only") else STEPS
    unknown = [s for s in steps if s not in STEPS]
    if unknown:
        fail(f"unknown step {', '.join(unknown)}; the steps are {', '.join(STEPS)}")
    report = {"dryRun": dry_run, "done": [], "skipped": [], "refused": [], "warnings": []}

    try:
        api("GET", "/health")
        agent = api("GET", "/agents/details")["agent"]
    except ApiError as err:
        fail(str(err))
    target = resolve_file_target()
    actions = {"documents": documents, "name": name, "tasks": tasks, "skills": skills, "archive": archive}
    try:
        for step in steps:
            actions[step]()
    except ApiError as err:
        report["error"] = str(err)
    print(json.dumps({"target": target.describe, **report}, indent=2, ensure_ascii=False))
    if report.get("error"):
        sys.exit(1)


# ---------------------------------------------------------------------------
# Steps


def documents():
    wanted = {
        "soulMd": read_staged("SOUL.md"),
        "userMd": read_staged("USER.md"),
        "memoryMd": read_staged("MEMORY.md"),
    }
    if plan["documents"].get("SOUL", {}) and plan["documents"]["SOUL"].get("stock"):
        report["skipped"].append("soulMd: SOUL.md is still the persona Hermes seeds")
    wrote_identity = False
    for field, content in wanted.items():
        if not content or not may_replace(field):
            continue
        write(f"{field}: {len(content)} chars",
              lambda f=field, c=content: api("PATCH", f"/agents/documents/{f}", {"content": c, "reason": REASON}))
        if field in ("soulMd", "userMd"):
            wrote_identity = True
    # The onboarding script asks who the user is. The imported documents answer that.
    if wrote_identity and (agent.get("bootstrapMd") or "").strip() and may_replace("bootstrapMd"):
        write("bootstrapMd: cleared",
              lambda: api("PATCH", "/agents/documents/bootstrapMd", {"content": "", "reason": REASON}))
    personality = plan.get("personality") or {}
    if personality.get("selected") or personality.get("custom"):
        report["warnings"].append("Hermes personalities not imported: merge the selected one into soulMd by hand")
    if plan.get("commandAllowlist"):
        report["warnings"].append("Hermes command approvals not imported: offer each one for agentMd by hand")


def name():
    title = (plan["agent"].get("name") or "").strip()
    if not title:
        return
    wanted = agent_name(title)
    if not wanted:
        report["skipped"].append(
            f"name: Prism refuses the name {title}; it takes up to {AGENT_NAME_MAX} letters, digits and spaces, "
            "and - ' . &. Ask the user for a name, and set it on the Profile page")
        return
    if wanted == agent["name"]:
        return
    if agent["name"] not in DEFAULT_NAMES and not args.get("overwrite-settings"):
        report["skipped"].append(
            f"name: Prism's agent is already named {agent['name']}; rerun with --overwrite-settings to rename it {wanted}")
        return
    write(f"name: {agent['name']} -> {wanted}", lambda: api("PATCH", "/agents/name", {"name": wanted}))


def tasks():
    existing = {t["name"] for t in api("GET", "/agents/cron-tasks")}
    prism_zone = agent.get("timezone")
    # The export records the zone Hermes used, its host's zone included.
    profile_zone = plan.get("timezone")
    if profile_zone and profile_zone != prism_zone and plan["cronJobs"]:
        report["warnings"].append(
            f"the jobs ran in {profile_zone}; Prism runs them in the agent's timezone {prism_zone}")
    elif not profile_zone and plan["cronJobs"]:
        report["warnings"].append(
            f"the jobs ran in the Hermes host's local time, which the export could not read; "
            f"Prism runs them in the agent's timezone {prism_zone}")
    for job in plan["cronJobs"]:
        task = to_prism_task(job)
        if "skip" in task:
            report["skipped"].append(f"task \"{job['name']}\": {task['skip']}")
            continue
        body = task["body"]
        if body["name"] in existing:
            report["skipped"].append(f"task \"{job['name']}\": a task with this name exists")
            continue
        existing.add(body["name"])
        zone = job.get("timezone")
        if zone and zone != profile_zone and zone != prism_zone:
            report["warnings"].append(
                f"task \"{job['name']}\" ran in {zone}; Prism runs it in the agent's timezone {prism_zone}")
        for note in task["notes"]:
            report["warnings"].append(f"task \"{job['name']}\": {note}")
        target = body["deliverTo"] + (f" ({', '.join(body['channelIds'])})" if body.get("channelIds") else "")
        paused = "" if task["enabled"] else ", paused"
        write(f"task \"{body['name']}\": {body['schedule']} -> {target}{paused}",
              lambda b=body, e=task["enabled"]: create_task(b, e))


def create_task(body, enabled):
    """Prism creates a task active. A paused job's task is paused at once, and removed
    when the pause is refused, so no paused job runs in Prism. A process killed between
    the two requests leaves the task active: the trade for using the public routes."""
    created = api("POST", "/agents/cron-tasks", body)
    if enabled:
        return
    try:
        api("PATCH", f"/agents/cron-tasks/{created['id']}", {"isActive": False})
    except ApiError:
        api("DELETE", f"/agents/cron-tasks/{created['id']}")
        raise


def skills():
    """Prism finds a skill by its frontmatter name, case ignored, so a skill whose name
    Prism already has is skipped like one whose folder exists."""
    folder = staging / "skills"
    if not folder.is_dir():
        return
    names = {s["name"].lower() for s in api("GET", "/agents/skills")}
    skill_names = {s["dir"]: s.get("name") or s["dir"] for s in plan.get("skills") or []}
    for skill in sorted(os.listdir(folder)):
        dest = f"{target.skills_dir}/{skill}"
        skill_name = skill_names.get(skill, skill)
        if target.exists(dest):
            report["skipped"].append(f"skill {skill}: already installed")
            continue
        if skill_name.lower() in names:
            report["skipped"].append(f"skill {skill}: Prism already has a skill named {skill_name}")
            continue
        names.add(skill_name.lower())
        write(f"skill {skill} -> {dest}", lambda s=skill, d=dest: target.copy(folder / s, d))


def archive():
    dest = f"{target.workspace}/hermes"
    if target.exists(dest):
        report["skipped"].append(f"archive: {dest} exists")
        return
    write(f"archive -> {dest}", lambda: target.copy(staging / "archive", dest))


# ---------------------------------------------------------------------------
# Mapping


def to_prism_task(job):
    """Prism reads a cron expression, "every N minutes|hours" and "in N minutes"."""
    if job["noAgent"]:
        return {"skip": "a script-only job; ask the agent to recreate it"}
    if job["monitor"]:
        return {"skip": "a job that runs only when its monitor sees a change; ask the agent to recreate it as a task triggered by an event"}
    if job["script"]:
        return {"skip": "a job that runs a script before the agent; ask the agent to recreate it"}
    if not job["prompt"] and not job["skills"]:
        return {"skip": "it has no prompt"}
    times, completed = job["repeat"]["times"], job["repeat"]["completed"]
    if job.get("state") == "completed" or (times and completed >= times):
        return {"skip": "it has finished its runs"}

    s = job["schedule"]
    notes = []
    enabled = job["enabled"]
    if job.get("state") == "error":
        enabled = False
        notes.append("it had stopped with an error in Hermes, so the task is paused")
    if s["kind"] == "cron" and s.get("expr"):
        schedule, skip = cron_expression(s["expr"])
        if skip:
            return {"skip": f"{skip}; ask the agent to recreate it"}
    elif s["kind"] == "interval" and s.get("minutes"):
        schedule = every_schedule(int(s["minutes"]))
        if not schedule:
            return {"skip": f"an interval of {s['minutes']} minutes has no Prism schedule of the same cadence; ask the agent to recreate it"}
    elif s["kind"] == "once" and s.get("runAt"):
        minutes = math.ceil((parse_time(s["runAt"]) - time.time()) / 60)
        if minutes <= 0:
            return {"skip": f"one-shot time {s['runAt']} has passed"}
        schedule = f"in {minutes} minutes"
    else:
        return {"skip": f"schedule kind {s['kind']} has no Prism equivalent; ask the agent to recreate it"}

    if times and s["kind"] != "once":
        runs = "1 run" if times == 1 else f"{times} runs"
        notes.append(f"it stopped after {runs} in Hermes; in Prism it runs until stopped")
    if job.get("contextFrom"):
        notes.append("it read the output of another job in Hermes; Prism runs it on its own")
    if job.get("workdir"):
        notes.append(f"it ran in {job['workdir']}; say so in its instruction if the folder matters")
    instruction = job["prompt"] or ""
    if job["skills"]:
        names = ", ".join(job["skills"])
        instruction = f"{instruction}\n\nUse the skill {names}." if instruction else f"Use the skill {names}."
    deliver, channels, delivery_notes = delivery(job)
    body = {"name": job["name"], "schedule": schedule, "instruction": instruction, "deliverTo": deliver}
    if channels:
        body["channelIds"] = channels
    return {"body": body, "enabled": enabled, "notes": notes + delivery_notes}


def cron_expression(expr):
    """Hermes's expression in Prism's dialect, or the reason it has none. Hermes reads a
    cron expression with croniter's defaults (cron/jobs.py): a sixth field is seconds at
    the end, a seventh is the year, and a day-of-month and a day-of-week that are both
    restricted match on either day. Prism reads it as node-cron does
    (backend/src/services/cron_schedule.rs): seconds come first, and both day fields
    must match."""
    fields = str(expr).split()
    if len(fields) == 7:
        return None, f"its schedule {expr} names a year, which Prism's schedules do not have"
    if len(fields) == 6:
        fields = fields[5:] + fields[:5]
    day_of_month, day_of_week = fields[-3], fields[-1]
    if day_of_month not in ("*", "?") and day_of_week not in ("*", "?"):
        return None, (f"its schedule {expr} runs on a day of the month or a day of the week, "
                      "and Prism runs a task only on a day that is both")
    return " ".join(fields), None


def every_schedule(minutes):
    """Prism turns "every N minutes" into `*/N * * * *` and "every N hours" into
    `0 */N * * *`, so N must divide 60 or 24 to keep the cadence. A day and a week are
    cron expressions. Any other interval would run on a different cadence."""
    if minutes % 60 == 0:
        hours = minutes // 60
        if hours == 24:
            return "0 0 * * *"
        if hours == 7 * 24:
            return "0 0 * * 0"
        if 24 % hours == 0:
            return f"every {hours} hours"
    if 0 < minutes < 60 and 60 % minutes == 0:
        return f"every {minutes} minutes"
    return None


def delivery(job):
    """The Prism target, its channel ids and the notes for one job. Hermes's `deliver` is a
    comma-separated list of `platform[:chat_id[:thread_id]]`. `local` keeps the output in
    Hermes's files, which is Prism's `none`; the desktop inbox and Bot Chat are Prism's web
    chat. Only Hermes's own `all` becomes `all`: a platform Prism does not have goes to the
    web chat, which only the user reads. A Prism task posts to one target, the first one."""
    targets = []
    channels = {}
    unsupported = []
    for token in str(job["deliver"]).split(","):
        platform, _, rest = token.strip().partition(":")
        platform = platform.lower()
        chat_id = rest.split(":", 1)[0]
        if platform == "origin":
            platform = (job.get("originPlatform") or "local").lower()
            chat_id = str(job.get("originChatId") or "")
        if platform in ("local", "cli", ""):
            continue
        if platform in CHAT_SURFACES:
            kind = "chat"
        elif platform == "all" or platform in PRISM_PLATFORMS:
            kind = platform
        else:
            unsupported.append(platform)
            continue
        if kind not in targets:
            targets.append(kind)
        if chat_id and kind in PRISM_PLATFORMS:
            channels.setdefault(kind, [])
            if chat_id not in channels[kind]:
                channels[kind].append(chat_id)
    notes = [f"it was delivered to {p}, which Prism does not have" for p in unsupported]
    if "all" in targets:
        return "all", None, notes
    if not targets:
        if not unsupported:
            return "none", None, notes
        notes.append("the task posts to the web chat")
        return "chat", None, notes
    first = targets[0]
    if len(targets) > 1:
        label = lambda kind: "the web chat" if kind == "chat" else kind
        notes.append(f"it was also delivered to {', '.join(map(label, targets[1:]))}; "
                     f"the task posts to {label(first)} only")
    if first in PRISM_PLATFORMS and first not in channels:
        notes.append(f"it went to the {first} home channel in Hermes; the task posts to every linked {first} channel")
    return first, channels.get(first), notes


def may_replace(field):
    """A document may be replaced when the user left it out of --skip-docs, and it is
    still the one created with the agent or the user agreed with --overwrite-docs."""
    skip = set(args["skip-docs"].split(",")) if args.get("skip-docs") else set()
    if field in skip:
        report["skipped"].append(f"{field}: skipped by --skip-docs")
        return False
    if not args.get("overwrite-docs") and edited_since_install(field):
        report["skipped"].append(f"{field}: changed since install; rerun with --overwrite-docs to replace it")
        return False
    return True


def edited_since_install(field):
    """Only the revision written when the agent was created counts as unedited. The
    upgrade baseline, a document written outside the history (`drifted`) and a document
    with no history may all hold the user's own text."""
    history = api("GET", f"/agents/documents/{field}/revisions")
    revisions = history.get("revisions") or []
    newest = revisions[0] if revisions else None
    return bool(history.get("drifted")) or not newest or newest.get("method") != "seed" \
        or newest.get("reason") != SEED_REASON


def read_staged(file):
    path = staging / "documents" / file
    return path.read_text().strip() if path.exists() else None


def parse_time(text):
    return datetime.fromisoformat(str(text).replace("Z", "+00:00")).timestamp()


# ---------------------------------------------------------------------------
# Where files go


class FileTarget:
    pass


def resolve_file_target():
    """A runtime with a container engine runs the agent's commands in the container
    `prism-agent-exec-<first 12 hex of sha256(data dir)>`, whose skills and workspace are
    volumes. Otherwise they are host paths."""
    data_dir = os.path.abspath(os.path.expanduser(
        args.get("data-dir") or os.environ.get("PRISM_DATA_DIR") or "~/.prism"))
    container = args.get("container") or \
        f"prism-agent-exec-{hashlib.sha256(data_dir.encode()).hexdigest()[:12]}"
    t = FileTarget()
    if container_running(container):
        t.workspace = args.get("workspace") or "/prism/workspace"
        t.skills_dir = args.get("skills-dir") or "/prism/skills"
        t.describe = {"container": container, "workspace": t.workspace, "skillsDir": t.skills_dir}
        t.exists = lambda p: run(["docker", "exec", container, "test", "-e", p])

        # -a keeps the file owner, which is the runtime's uid inside the container.
        def copy(src, dest):
            for argv in (["docker", "exec", container, "mkdir", "-p", os.path.dirname(dest)],
                         ["docker", "cp", "-a", str(src), f"{container}:{dest}"]):
                result = subprocess.run(argv, capture_output=True, text=True)
                if result.returncode != 0:
                    subprocess.run(["docker", "exec", container, "rm", "-rf", dest], capture_output=True)
                    raise CopyError(f"{' '.join(argv)} failed: {result.stderr.strip()}")

        t.copy = copy
        return t
    if args.get("container"):
        fail(f"container {container} is not running")
    t.workspace = os.path.abspath(os.path.expanduser(
        args.get("workspace") or os.environ.get("SHELL_WORKSPACE_ROOT") or os.path.join(data_dir, "workspace")))
    t.skills_dir = os.path.abspath(os.path.expanduser(
        args.get("skills-dir") or os.environ.get("PRISM_SKILLS_DIR") or os.path.join(data_dir, "skills")))
    if not os.path.isdir(t.workspace):
        fail(f"workspace {t.workspace} does not exist; pass --workspace")
    t.describe = {"workspace": t.workspace, "skillsDir": t.skills_dir}
    t.exists = os.path.exists
    t.copy = copy_tree
    return t


def copy_tree(src, dest):
    try:
        shutil.copytree(src, dest, symlinks=True)
    except OSError as err:
        shutil.rmtree(dest, ignore_errors=True)
        raise CopyError(f"copying {src} to {dest} failed: {err}") from err


def container_running(name):
    if not shutil.which("docker"):
        return False
    result = subprocess.run(["docker", "inspect", "-f", "{{.State.Running}}", name],
                            capture_output=True, text=True)
    return result.returncode == 0 and result.stdout.strip() == "true"


def run(argv):
    return subprocess.run(argv, capture_output=True, text=True).returncode == 0


# ---------------------------------------------------------------------------
# Helpers


def agent_name(title):
    """The title as Prism's name rule (backend/src/lib/agent_name.rs) normalises it, or None
    when the rule refuses it."""
    value = " ".join(unicodedata.normalize("NFC", title).split())
    if not value or len(value.encode("utf-16-le")) // 2 > AGENT_NAME_MAX:
        return None
    marks = 0
    after_letter = False
    has_letter_or_digit = False
    for ch in value:
        category = unicodedata.category(ch)
        if category == "Cf":
            return None
        if category.startswith("L"):
            after_letter, marks, has_letter_or_digit = True, 0, True
        elif category.startswith("M"):
            marks += 1
            if not after_letter or marks > 3:
                return None
        elif category == "Nd":
            after_letter, marks, has_letter_or_digit = False, 0, True
        elif ch == " " or ch in AGENT_NAME_PUNCTUATION:
            after_letter, marks = False, 0
        else:
            return None
    return value if has_letter_or_digit else None


def write(description, action):
    """Runs one write. A write Prism refuses, or a copy that fails, is reported, and the
    import goes on. A failed copy leaves no folder behind, so a rerun copies it again."""
    if not dry_run:
        try:
            action()
        except (ApiError, CopyError) as err:
            report["refused"].append(f"{description}: {err}")
            return
    report["done"].append(description)


def api(method, route, body=None):
    data = json.dumps(body).encode() if body is not None else None
    request = urllib.request.Request(f"{url}{route}", data=data, method=method,
                                     headers={"content-type": "application/json"} if data else {})
    try:
        with urllib.request.urlopen(request) as response:
            text = response.read().decode()
    except urllib.error.HTTPError as err:
        raise ApiError(f"{method} {route} answered {err.code}: {err.read().decode(errors='replace')}") from err
    except urllib.error.URLError as err:
        fail(f"{url} is not answering ({err.reason}); start Prism first")
    return json.loads(text) if text else None


def parse_args(argv):
    result = {}
    i = 0
    while i < len(argv):
        key = argv[i].lstrip("-")
        if i + 1 < len(argv) and not argv[i + 1].startswith("--"):
            result[key] = argv[i + 1]
            i += 2
        else:
            result[key] = True
            i += 1
    return result


def fail(message):
    print(f"import: {message}", file=sys.stderr)
    sys.exit(1)


if __name__ == "__main__":
    main()
