#!/usr/bin/env python3
"""Loads a staging folder written by export.py into a running Prism runtime.

Usage: python3 import.py --from <staging> [--dry-run] [--url <runtime url>]
         [--only documents,name,tasks,skills,archive]
         [--skip-docs soulMd,userMd] [--overwrite-docs] [--overwrite-settings]
         [--data-dir <dir>] [--workspace <dir>] [--skills-dir <dir>] [--container <name>]

Every step leaves what Prism already has: a document the user has edited, a name other
than the default, a skill or a task with the same name, and an existing hermes/ archive
folder. --overwrite-docs and --overwrite-settings replace the first two, with the user's
agreement. Running it twice changes nothing the second time.
"""

import hashlib
import json
import math
import os
import shutil
import subprocess
import sys
import time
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
    report = {"dryRun": dry_run, "done": [], "skipped": [], "warnings": []}

    api("GET", "/health")
    agent = api("GET", "/agents/details")["agent"]
    target = resolve_file_target()
    actions = {"documents": documents, "name": name, "tasks": tasks, "skills": skills, "archive": archive}
    for step in steps:
        actions[step]()
    print(json.dumps({"target": target.describe, **report}, indent=2, ensure_ascii=False))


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
    wanted = (plan["agent"].get("name") or "").strip()
    if not wanted or wanted == agent["name"]:
        return
    if agent["name"] not in DEFAULT_NAMES and not args.get("overwrite-settings"):
        report["skipped"].append(
            f"name: Prism's agent is already named {agent['name']}; rerun with --overwrite-settings to rename it {wanted}")
        return
    write(f"name: {agent['name']} -> {wanted}", lambda: api("PATCH", "/agents/name", {"name": wanted}))


def tasks():
    existing = {t["name"] for t in api("GET", "/agents/cron-tasks")}
    profile_zone = plan.get("timezone")
    if profile_zone and profile_zone != agent.get("timezone") and plan["cronJobs"]:
        report["warnings"].append(
            f"the jobs ran in {profile_zone}; Prism runs them in the agent's timezone {agent.get('timezone')}")
    for job in plan["cronJobs"]:
        task = to_prism_task(job)
        if "skip" in task:
            report["skipped"].append(f"task \"{job['name']}\": {task['skip']}")
            continue
        body = task["body"]
        if body["name"] in existing:
            report["skipped"].append(f"task \"{job['name']}\": a task with this name exists")
            continue
        zone = job.get("timezone")
        if zone and zone != profile_zone and zone != agent.get("timezone"):
            report["warnings"].append(
                f"task \"{job['name']}\" ran in {zone}; Prism runs it in the agent's timezone {agent.get('timezone')}")
        for note in task["notes"]:
            report["warnings"].append(f"task \"{job['name']}\": {note}")

        def create(body=body, enabled=job["enabled"]):
            created = api("POST", "/agents/cron-tasks", body)
            if not enabled:
                api("PATCH", f"/agents/cron-tasks/{created['id']}", {"isActive": False})

        write(f"task \"{body['name']}\": {body['schedule']} -> {body['deliverTo']}", create)


def skills():
    folder = staging / "skills"
    if not folder.is_dir():
        return
    for skill in sorted(os.listdir(folder)):
        dest = f"{target.skills_dir}/{skill}"
        if target.exists(dest):
            report["skipped"].append(f"skill {skill}: already installed")
            continue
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
    if job.get("state") == "error":
        job["enabled"] = False
        notes.append("it had stopped with an error in Hermes, so the task is paused")
    if s["kind"] == "cron" and s.get("expr"):
        schedule = s["expr"]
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

    if times and times > 1 and s["kind"] != "once":
        notes.append(f"it stopped after {times} runs in Hermes; in Prism it runs until stopped")
    if job.get("contextFrom"):
        notes.append("it read the output of another job in Hermes; Prism runs it on its own")
    if job.get("workdir"):
        notes.append(f"it ran in {job['workdir']}; say so in its instruction if the folder matters")
    instruction = job["prompt"] or ""
    if job["skills"]:
        names = ", ".join(job["skills"])
        instruction = f"{instruction}\n\nUse the skill {names}." if instruction else f"Use the skill {names}."
    return {"body": {"name": job["name"], "schedule": schedule, "instruction": instruction,
                     "deliverTo": deliver_to(job)}, "notes": notes}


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


def deliver_to(job):
    """Hermes's `deliver` is a comma-separated list. `local` keeps the output in Hermes's
    files, which is Prism's `none`; the desktop inbox and Bot Chat are Prism's web chat."""
    found = set()
    for token in str(job["deliver"]).split(","):
        platform = token.strip().split(":", 1)[0]
        if platform == "origin":
            platform = job.get("originPlatform") or "local"
        if platform in ("local", "cli", ""):
            found.add("none")
        elif platform in ("inbox", "bot-chat", "desktop", "webapp", "web"):
            found.add("chat")
        elif platform in PRISM_PLATFORMS:
            found.add(platform)
        else:
            found.add("all")
    if len(found) > 1:
        found.discard("none")
    return found.pop() if len(found) == 1 else "all"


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
        t.exists = lambda p: run(["docker", "exec", container, "test", "-e", p], check=False)

        # -a keeps the file owner, which is the runtime's uid inside the container.
        def copy(src, dest):
            run(["docker", "exec", container, "mkdir", "-p", os.path.dirname(dest)])
            run(["docker", "cp", "-a", str(src), f"{container}:{dest}"])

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
    t.copy = lambda src, dest: shutil.copytree(src, dest, symlinks=True)
    return t


def container_running(name):
    if not shutil.which("docker"):
        return False
    result = subprocess.run(["docker", "inspect", "-f", "{{.State.Running}}", name],
                            capture_output=True, text=True)
    return result.returncode == 0 and result.stdout.strip() == "true"


def run(argv, check=True):
    result = subprocess.run(argv, capture_output=True, text=True)
    if check and result.returncode != 0:
        fail(f"{' '.join(argv)} failed: {result.stderr.strip()}")
    return result.returncode == 0


# ---------------------------------------------------------------------------
# Helpers


def write(description, action):
    if not dry_run:
        action()
    report["done"].append(description)


def api(method, route, body=None):
    data = json.dumps(body).encode() if body is not None else None
    request = urllib.request.Request(f"{url}{route}", data=data, method=method,
                                     headers={"content-type": "application/json"} if data else {})
    try:
        with urllib.request.urlopen(request) as response:
            text = response.read().decode()
    except urllib.error.HTTPError as err:
        fail(f"{method} {route} answered {err.code}: {err.read().decode(errors='replace')}")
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
