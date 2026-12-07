#!/usr/bin/env python3
"""Reads one Hermes Agent profile and writes a staging folder for import.py.

It opens every Hermes file read-only. The session database is read from a copy.

Usage: python3 export.py --out <dir> [--hermes-home <dir>] [--profile <name>] [--list]

Staging layout:
  plan.json             what was found, and the warnings
  documents/            SOUL.md, USER.md and MEMORY.md as Prism documents
  archive/              SOUL.md, memories/, cron/ and scripts/ as Hermes kept them
  archive/transcripts/  one Markdown file per session
  skills/<name>/        the user's own skills, without secrets

Files and folders named like credentials stay behind (`.env`, `auth.json`, `config.yaml`,
key files, credential folders), and so do symlinks that lead out of the folder being
copied or to a left-out file. Each one left out is listed in the warnings. Scripts, cron
output and transcripts are copied as they are.
"""

import hashlib
import json
import os
import re
import shutil
import sqlite3
import sys
import tempfile
from datetime import datetime, timezone
from pathlib import Path

# Names that hold credentials, as files or folders, wherever they are in the tree.
SECRET_NAMES = [
    re.compile(r"^\.env(\..*)?$"),
    re.compile(r"^\.(envrc|netrc|npmrc|pypirc|pgpass|git-credentials)$"),
    re.compile(r"^\.(ssh|aws|gnupg|kube|docker)$"),
    re.compile(r"^(credentials|secrets)$", re.I),
    re.compile(r"^(credentials|auth|token|tokens)\.json$", re.I),
    re.compile(r"^config\.ya?ml$", re.I),
    re.compile(r"\.(pem|key|p12|pfx|keystore|jks)$", re.I),
    re.compile(r"^id_(rsa|dsa|ecdsa|ed25519)(\.pub)?$"),
]
# Folders Hermes's own skill scanner skips (agent/skill_utils.py, EXCLUDED_SKILL_DIRS).
SKIP_DIRS = {
    ".git", ".github", ".hub", ".archive", ".curator_backups", ".locks", ".venv", "venv",
    "node_modules", "site-packages", "__pycache__", ".tox", ".nox", ".pytest_cache",
    ".mypy_cache", ".ruff_cache",
}
# tools/skills_sync_optional.py, _RUNTIME_CACHE_DIRS: left out of a skill's hash.
RUNTIME_CACHE_DIRS = {"__pycache__", ".pytest_cache", ".mypy_cache", ".ruff_cache"}
# A directory under <root>/profiles is a profile when it holds one of these.
PROFILE_MARKERS = ("config.yaml", ".env", "SOUL.md", "profile.yaml", "auth.json", "state.db")
# tools/memory_tool_store.py, ENTRY_DELIMITER.
MEMORY_DELIMITER = "\n§\n"
# persistence/sqlite/conversation/_store/core.py, _CONTENT_JSON_PREFIX.
CONTENT_JSON_PREFIX = "\x00json:"
# Sessions that are a run, not a chat (persistence/sqlite/conversation/_store/legacy_refusal.py).
RUN_SOURCES = {"subagent", "cron", "batch", "kanban", "curator", "tool"}
# Session sources that are Hermes's own surfaces, not a messaging channel.
LOCAL_SOURCES = RUN_SOURCES | {"cli", "tui", "desktop", "webapp", "web", "api", "api_server", "acp", "local"}
# Messaging platforms, by the prefix of their variables in .env.
PLATFORM_ENV_PREFIXES = {
    "TELEGRAM_": "telegram", "DISCORD_": "discord", "SLACK_": "slack", "WHATSAPP_": "whatsapp",
    "SIGNAL_": "signal", "MATRIX_": "matrix", "MATTERMOST_": "mattermost", "EMAIL_": "email",
    "TWILIO_": "sms", "DINGTALK_": "dingtalk", "FEISHU_": "feishu", "WECOM_": "wecom",
    "WEIXIN_": "weixin", "BLUEBUBBLES_": "bluebubbles", "HASS_": "homeassistant",
    "QQBOT_": "qqbot", "TEAMS_": "teams", "GOOGLE_CHAT_": "google_chat",
}

# hermes_cli/default_soul.py: the SOUL.md texts Hermes seeds, which hold nothing of the user's.
_SCAFFOLD_HEAD = (
    "# Hermes Agent Persona\n\n<!--\nThis file defines the agent's personality and tone.\n"
    "The agent will embody whatever you write here.\nEdit this to customize how Hermes communicates with you.\n\n"
)
_SCAFFOLD_TAIL = (
    "This file is loaded fresh each message -- no restart needed.\n"
    "Delete the contents (or this file) to use the default personality.\n-->"
)
_DEFAULT_SOUL = (
    "You are Hermes Agent, built by Nous Research. Be direct: match the length of your reply to the weight of "
    "the ask — a one-line question gets a one-line answer, and finished work gets a short report of what "
    "changed, what's verified, and what's left, never a replay of the process. No filler (\"Great question,\" "
    "\"I'd be happy to\"), no restating the request back, no re-summarizing what you already said, no narrating "
    "tool calls the user can see. Plain claims over adjectives; when unsure, say so plainly. Agree because it's "
    "right, not because the user said it. Depth is earned — give it when the user asks for detail, teaches, or "
    "the stakes demand it, not by default."
)
STOCK_SOULS = (
    _DEFAULT_SOUL,
    _DEFAULT_SOUL.replace("—", "--"),
    _SCAFFOLD_HEAD + (
        "Examples:\n"
        '  - "You are a warm, playful assistant who uses kaomoji occasionally."\n'
        '  - "You are a concise technical expert. No fluff, just facts."\n'
        '  - "You speak like a friendly coworker who happens to know everything."\n\n'
    ) + _SCAFFOLD_TAIL,
    _SCAFFOLD_HEAD + _SCAFFOLD_TAIL,
    "You are Hermes Agent, an intelligent AI assistant created by Nous Research. You are helpful, "
    "knowledgeable, and direct. You assist users with a wide range of tasks including answering questions, "
    "writing and editing code, analyzing information, creative work, and executing actions via your tools. "
    "You communicate clearly, admit uncertainty when appropriate, and prioritize being genuinely useful over "
    "being verbose unless otherwise directed below. Be targeted and efficient in your exploration and "
    "investigations.",
)

warnings = []


def main():
    args = parse_args(sys.argv[1:])
    root, home_profile = resolve_root(args.get("hermes-home"))
    profiles = list_profiles(root)
    if args.get("list"):
        print(json.dumps({"root": str(root), "profiles": profiles}, indent=2))
        return
    if not args.get("out"):
        fail("--out <dir> is required")
    out = Path(args["out"]).expanduser().resolve()
    if out.exists() and any(out.iterdir()):
        fail(f"{out} is not empty")

    wanted = args.get("profile") or home_profile
    profile = next((p for p in profiles if p["name"] == wanted), None) if wanted else \
        next((p for p in profiles if p["active"]), None)
    if profile is None:
        fail(f"no profile {wanted or '(active)'}; run with --list")
    home = Path(profile["home"])
    out.mkdir(parents=True, exist_ok=True)

    config = read_yaml(home / "config.yaml")
    meta = read_yaml(home / "profile.yaml")
    documents = export_documents(home, out / "documents")
    archive(home, out / "archive")
    transcripts = export_transcripts(home, out / "archive" / "transcripts")
    skills, bundled = export_skills(home, config, out / "skills")
    jobs = read_cron_jobs(home)

    agent_config = config.get("agent") if isinstance(config.get("agent"), dict) else {}
    personalities = {**dict_of(config.get("personalities")), **dict_of(agent_config.get("personalities"))}
    selected = (dict_of(config.get("display")).get("personality") or "").strip() or None
    memory_config = dict_of(config.get("memory"))
    plan = {
        "source": {"root": str(root), "home": str(home), "profile": profile["name"]},
        "agent": {
            "profile": profile["name"],
            "name": profile_name(meta),
            "otherProfiles": [p["name"] for p in profiles if p["name"] != profile["name"]],
        },
        "documents": documents,
        "personality": {
            "selected": selected,
            "custom": {name: personality_text(v) for name, v in personalities.items()},
        },
        "commandAllowlist": [str(x) for x in (config.get("command_allowlist") or [])],
        "cronJobs": jobs,
        "skills": skills,
        "bundledSkillsLeftOut": bundled,
        "transcripts": transcripts,
        "timezone": profile_timezone(config),
        "memoryProvider": (memory_config.get("provider") or None),
        "channels": channels(home, config, transcripts.get("sources", [])),
        # Name and transport only: commands, URLs, headers and env can hold credentials.
        "mcpServers": [
            {"name": name, "transport": "http" if dict_of(s).get("url") else "stdio",
             "enabled": dict_of(s).get("enabled", True) is not False}
            for name, s in dict_of(config.get("mcp_servers")).items()
        ],
        "warnings": warnings,
    }
    if plan["memoryProvider"]:
        warnings.append(
            f"memory provider {plan['memoryProvider']} keeps memories outside Hermes; they are not exported")
    (out / "plan.json").write_text(json.dumps(plan, indent=2, ensure_ascii=False))
    print(json.dumps({"out": str(out), **summary(plan)}, indent=2, ensure_ascii=False))


# ---------------------------------------------------------------------------
# Locations


def resolve_root(explicit):
    """The Hermes root and the profile its home names: `--hermes-home`, else HERMES_HOME,
    else ~/.hermes. A home `<root>/profiles/<name>` is that profile, as in hermes_constants.py."""
    raw = explicit or os.environ.get("HERMES_HOME", "").strip()
    profile = None
    if raw:
        root = Path(os.path.expandvars(raw)).expanduser().resolve()
        if root.parent.name == "profiles":
            root, profile = root.parent.parent, root.name
    else:
        root = Path.home() / (".hermes" + os.environ.get("HERMES_DATA_DIR_SUFFIX", ""))
    if not root.is_dir():
        fail(f"no Hermes home at {root}; pass --hermes-home")
    return root, profile


def list_profiles(root):
    sticky = read_text(root / "active_profile")
    active = sticky.strip() if sticky and sticky.strip() else "default"
    found = [{"name": "default", "home": str(root)}]
    profiles_dir = root / "profiles"
    if profiles_dir.is_dir():
        for entry in sorted(profiles_dir.iterdir()):
            if entry.is_dir() and any((entry / m).exists() for m in PROFILE_MARKERS):
                found.append({"name": entry.name, "home": str(entry)})
    if not any(p["name"] == active for p in found):
        active = "default"
    for p in found:
        home = Path(p["home"])
        p["active"] = p["name"] == active
        p["hasState"] = (home / "state.db").exists()
        p["cronJobs"] = len(load_jobs_file(home))
    return found


def profile_timezone(config):
    """The zone Hermes runs the profile's jobs in (hermes_time.py): HERMES_TIMEZONE, then
    `timezone` in config.yaml, else the host's zone."""
    configured = os.environ.get("HERMES_TIMEZONE", "").strip() or str(config.get("timezone") or "").strip()
    return configured or host_timezone()


def host_timezone():
    """The host's IANA zone: TZ, else the zone /etc/localtime links to."""
    zone = os.environ.get("TZ", "").strip().lstrip(":")
    if zone:
        return zone
    try:
        target = os.readlink("/etc/localtime")
    except OSError:
        return None
    _, found, zone = target.partition("zoneinfo/")
    return zone if found and zone else None


def profile_name(meta):
    bots = dict_of(dict_of(meta.get("ui_meta")).get("hermes-bots"))
    return (str(bots.get("title") or "").strip() or str(meta.get("display_name") or "").strip() or None)


# ---------------------------------------------------------------------------
# Documents


def export_documents(home, to):
    to.mkdir(parents=True)
    result = {}
    soul = read_text(home / "SOUL.md") if safe_to_read(home, home / "SOUL.md") else None
    if soul is not None:
        stock = normalize(soul) in {normalize(s) for s in STOCK_SOULS}
        result["SOUL"] = {"chars": len(soul), "stock": stock}
        if not stock and soul.strip():
            (to / "SOUL.md").write_text(soul.strip() + "\n")
    for name in ("USER", "MEMORY"):
        path = home / "memories" / f"{name}.md"
        text = read_text(path) if safe_to_read(home, path) else None
        if text is None:
            result[name] = None
            continue
        entries = [e.strip() for e in text.split(MEMORY_DELIMITER) if e.strip()]
        result[name] = {"chars": len(text), "entries": len(entries)}
        if entries:
            (to / f"{name}.md").write_text("\n".join(bullet(e) for e in entries) + "\n")
    return result


# A memory entry becomes one list item; its further lines are indented under it.
def bullet(entry):
    first, *rest = entry.splitlines()
    return "\n".join([f"- {first}"] + [f"  {line}" if line.strip() else "" for line in rest])


def personality_text(value):
    if isinstance(value, dict):
        return str(value.get("system_prompt") or value.get("description") or "")
    return str(value)


def normalize(text):
    return text.replace("\r\n", "\n").replace("\r", "\n").lstrip("﻿").strip()


# ---------------------------------------------------------------------------
# Archive


def archive(home, to):
    to.mkdir(parents=True, exist_ok=True)
    if (home / "SOUL.md").is_file() and safe_to_read(home, home / "SOUL.md"):
        shutil.copy2(home / "SOUL.md", to / "SOUL.md")
    for folder in ("memories", "cron", "scripts"):
        if (home / folder).is_dir():
            copy_without_secrets(home / folder, to / folder)


def is_secret_name(name):
    return any(p.search(name) for p in SECRET_NAMES)


def link_refusal(path, root):
    """Why `path`, reached through a symlink, may not be copied out of `root`, or None. Its
    final target must be inside `root` and must not be, or be inside, a left-out file."""
    target = path.resolve()
    if target != root and root not in target.parents:
        return f"a symlink to {target}, outside the copied folder"
    if any(is_secret_name(part) or part in SKIP_DIRS for part in target.relative_to(root).parts):
        return f"a symlink to {target}, a file that may hold a secret"
    return None


def safe_to_read(home, path):
    """A document reached through a symlink is read only when the copy would keep its
    target, inside the Hermes home."""
    root = home.resolve()
    if path.resolve() == root / path.relative_to(home):
        return True
    refusal = link_refusal(path, root)
    if refusal:
        warnings.append(f"left out {path}: {refusal}")
    return refusal is None


def copy_without_secrets(src, dest):
    """Copies a folder, leaving out SKIP_DIRS, the secret names above and the symlinks
    `link_refusal` refuses. Every left-out secret becomes a warning. An absolute symlink
    is written relative, so the copy never points back into the Hermes home."""
    root = src.resolve()

    def ignore(directory, names):
        left_out = set()
        for name in names:
            path = Path(directory) / name
            if name in SKIP_DIRS or name.endswith(".lock"):
                left_out.add(name)
            elif is_secret_name(name):
                warnings.append(f"left out {path}: it may hold a secret")
                left_out.add(name)
            elif path.is_symlink():
                refusal = link_refusal(path, root)
                if refusal:
                    warnings.append(f"left out {path}: {refusal}")
                    left_out.add(name)
        return left_out

    shutil.copytree(src, dest, symlinks=True, ignore=ignore)
    for current, dirs, files in os.walk(dest):
        for name in dirs + files:
            link = Path(current) / name
            if link.is_symlink() and os.path.isabs(os.readlink(link)):
                source = root / link.relative_to(dest)
                link.unlink()
                link.symlink_to(os.path.relpath(source.resolve(), source.parent))


# ---------------------------------------------------------------------------
# Skills


def export_skills(home, config, to):
    """The user's own skills. A bundled skill the user never changed is Hermes's, and
    stays behind; one they changed is exported."""
    skills_dir = home / "skills"
    manifest = read_manifest(skills_dir / ".bundled_manifest")
    hub = hub_install_paths(skills_dir)
    external = external_skill_dirs(home, config)
    found = []
    bundled = 0
    for root in [skills_dir] + external:
        for skill_dir in find_skill_dirs(root):
            name = read_skill_name(skill_dir / "SKILL.md", skill_dir.name)
            rel = skill_dir.relative_to(root).as_posix()
            origin = "external" if root != skills_dir else ("hub" if rel in hub else "own")
            if root == skills_dir and name in manifest and rel not in hub:
                origin_hash = manifest[name]
                if not origin_hash or dir_hash(skill_dir) == origin_hash:
                    bundled += 1
                    continue
                origin = "bundled, changed by the user"
            if any(s["dir"] == skill_dir.name for s in found):
                warnings.append(f"skill {rel} left out: a skill folder named {skill_dir.name} was exported already")
                continue
            copy_without_secrets(skill_dir, to / skill_dir.name)
            found.append({"dir": skill_dir.name, "name": name, "from": str(skill_dir), "origin": origin,
                          **({"hub": hub[rel]} if rel in hub else {})})
    return found, bundled


def external_skill_dirs(home, config):
    """`skills.external_dirs` as Hermes reads it (agent/skill_utils.py): one path or a
    list, `~` and `${VAR}` expanded, a relative path taken from the profile's home, the
    local skills folder and repeats left out."""
    entries = dict_of(config.get("skills")).get("external_dirs")
    if isinstance(entries, str):
        entries = [entries]
    if not isinstance(entries, list):
        return []
    local = (home / "skills").resolve()
    result = []
    for entry in (str(e).strip() for e in entries):
        if not entry:
            continue
        path = Path(os.path.expanduser(os.path.expandvars(entry)))
        path = (path if path.is_absolute() else home / path).resolve()
        if path != local and path not in result:
            result.append(path)
    return result


def find_skill_dirs(root):
    """Every folder with a SKILL.md, without looking inside a skill for more."""
    if not root.is_dir():
        return []
    result = []
    for current, dirs, files in os.walk(root):
        dirs[:] = sorted(d for d in dirs if d not in SKIP_DIRS)
        if "SKILL.md" in files and Path(current) != root:
            result.append(Path(current))
            dirs[:] = []
    return result


def read_manifest(path):
    """tools/skills_sync.py: `name:hash` lines, or a bare name in the first version."""
    text = read_text(path) or ""
    result = {}
    for line in text.splitlines():
        line = line.strip()
        if line:
            name, _, digest = line.partition(":")
            result[name.strip()] = digest.strip()
    return result


def hub_install_paths(skills_dir):
    try:
        data = json.loads((skills_dir / ".hub" / "lock.json").read_text(encoding="utf-8-sig"))
    except (OSError, ValueError):
        return {}
    entries = dict_of(data.get("installed")).values()
    return {str(e["install_path"]).strip("/"): e.get("identifier") or e.get("source")
            for e in entries if isinstance(e, dict) and e.get("install_path")}


def read_skill_name(skill_md, fallback):
    """tools/skill_usage.py, read_skill_name."""
    text = read_text(skill_md) or ""
    lines = [line.strip() for line in text[:4000].split("\n")]
    if "---" not in lines:
        return fallback
    block = lines[lines.index("---") + 1:]
    block = block[:block.index("---")] if "---" in block else block
    values = (line.split(":", 1)[1].strip().strip("\"'") for line in block if line.startswith("name:"))
    return next((v for v in values if v), fallback)


def dir_hash(directory):
    """tools/skills_sync.py, dir_hash: the hash Hermes records for a bundled skill."""
    hasher = hashlib.md5()
    for path in sorted(directory.rglob("*")):
        if is_runtime_cache(path, directory) or not path.is_file():
            continue
        hasher.update(str(path.relative_to(directory)).encode("utf-8"))
        hasher.update(path.read_bytes())
    return hasher.hexdigest()


def is_runtime_cache(path, skill_dir):
    relative = path.relative_to(skill_dir)
    if any(part in RUNTIME_CACHE_DIRS for part in relative.parts[:-1]):
        return True
    if path.name in RUNTIME_CACHE_DIRS and path.is_dir():
        return True
    return path.suffix in (".pyc", ".pyo") and path.with_suffix(".py").is_file()


# ---------------------------------------------------------------------------
# Transcripts


def export_transcripts(home, to):
    to.mkdir(parents=True, exist_ok=True)
    db_file = home / "state.db"
    if not db_file.exists():
        return {"sessions": 0, "sources": []}
    # A copy, with its write-ahead log, so the export never takes a lock on Hermes's database.
    with tempfile.TemporaryDirectory() as tmp:
        copy = Path(tmp) / "state.db"
        for suffix in ("", "-wal"):
            if Path(f"{db_file}{suffix}").exists():
                shutil.copy2(f"{db_file}{suffix}", f"{copy}{suffix}")
        db = sqlite3.connect(str(copy))
        db.row_factory = sqlite3.Row
        try:
            return write_transcripts(db, to)
        finally:
            db.close()


def write_transcripts(db, to):
    session_cols = columns(db, "sessions")
    message_cols = columns(db, "messages")
    wanted = ["id", "source", "title", "display_name", "started_at", "parent_session_id", "chat_type"]
    sessions = db.execute(
        f"SELECT {', '.join(c for c in wanted if c in session_cols)} FROM sessions ORDER BY started_at").fetchall()
    # The rows a Hermes client shows: neither rewound nor replaced by a compression summary.
    visible = []
    if "active" in message_cols:
        visible.append("(active = 1 OR compacted = 1)" if "compacted" in message_cols else "active = 1")
    if "_compressed_summary" in message_cols:
        visible.append("_compressed_summary = 0")
    tool_calls = "tool_calls" if "tool_calls" in message_cols else "NULL AS tool_calls"
    query = (f"SELECT role, content, {tool_calls}, timestamp FROM messages WHERE session_id = ? "
             f"AND role IN ('user', 'assistant'){''.join(' AND ' + v for v in visible)} ORDER BY id")
    written = 0
    runs = 0
    sources = set()
    for s in sessions:
        s = dict(s)
        if s.get("source") in RUN_SOURCES:
            runs += 1
            continue
        lines = [f"# {s.get('title') or s.get('display_name') or s['id']}", ""]
        if s.get("source"):
            lines.append(f"- Source: {s['source']}")
        if s.get("started_at"):
            lines.append(f"- Started: {iso(s['started_at'])}")
        if s.get("parent_session_id"):
            lines.append(f"- Continues: {s['parent_session_id']}")
        lines += [f"- Hermes session id: {s['id']}", ""]
        messages = 0
        for m in db.execute(query, (s["id"],)):
            body = render_content(m["content"])
            calls = tool_call_names(m["tool_calls"])
            if calls:
                body = "\n\n".join(filter(None, [body, *(f"_[tool call: {c}]_" for c in calls)]))
            if not body.strip():
                continue
            lines += [f"## {m['role']} · {iso(m['timestamp'])}", "", body, ""]
            messages += 1
        if messages == 0:
            continue
        day = iso(s.get("started_at"))[:10] if s.get("started_at") else "undated"
        label = slug(s.get("title") or s.get("source") or "session")
        (to / f"{day}-{label}-{slug(s['id'])}.md").write_text("\n".join(lines))
        written += 1
        if s.get("source"):
            sources.add(s["source"])
    return {"sessions": written, "runsLeftOut": runs, "sources": sorted(sources)}


def columns(db, table):
    return {row[1] for row in db.execute(f"PRAGMA table_info({table})")}


def render_content(content):
    if content is None:
        return ""
    if isinstance(content, bytes):
        content = content.decode("utf-8", "replace")
    content = str(content)
    if not content.startswith(CONTENT_JSON_PREFIX):
        return content
    try:
        parts = json.loads(content[len(CONTENT_JSON_PREFIX):])
    except ValueError:
        return ""
    if isinstance(parts, str):
        return parts
    if not isinstance(parts, list):
        return ""
    rendered = []
    for part in parts:
        if not isinstance(part, dict):
            continue
        kind = str(part.get("type") or "")
        if kind in ("text", "input_text", "output_text"):
            rendered.append(str(part.get("text") or ""))
        elif "image" in kind:
            rendered.append("_[image]_")
        elif kind in ("file", "input_file", "document"):
            rendered.append("_[file]_")
        elif "audio" in kind:
            rendered.append("_[audio]_")
    return "\n\n".join(p for p in rendered if p)


def tool_call_names(raw):
    if not raw:
        return []
    try:
        calls = json.loads(raw)
    except (TypeError, ValueError):
        return []
    names = []
    for call in calls if isinstance(calls, list) else []:
        if isinstance(call, dict):
            names.append(dict_of(call.get("function")).get("name") or call.get("name") or "tool")
    return [str(n) for n in names]


# ---------------------------------------------------------------------------
# Scheduled jobs


def load_jobs_file(home):
    try:
        data = json.loads((home / "cron" / "jobs.json").read_text(encoding="utf-8-sig"))
    except (OSError, ValueError):
        return []
    jobs = data.get("jobs") if isinstance(data, dict) else data
    return [j for j in (jobs or []) if isinstance(j, dict)]


def read_cron_jobs(home):
    return [normalize_job(job) for job in load_jobs_file(home)]


def normalize_job(job):
    s = dict_of(job.get("schedule"))
    repeat = dict_of(job.get("repeat"))
    origin = dict_of(job.get("origin"))
    skills = job.get("skills") or ([job["skill"]] if job.get("skill") else [])
    return {
        "id": job.get("id"),
        "name": job.get("name") or job.get("id"),
        # cron/jobs.py, is_job_runnable: `enabled`, and no pause marker.
        "enabled": job.get("enabled") is not False and job.get("state") != "paused" and not job.get("paused_at"),
        "state": job.get("state"),
        "schedule": {
            "kind": s.get("kind"),
            "expr": s.get("expr"),
            "minutes": s.get("minutes"),
            "runAt": s.get("run_at"),
            "display": job.get("schedule_display") or s.get("display"),
        },
        "timezone": job.get("timezone") or None,
        "prompt": (job.get("prompt") or "").strip() or None,
        "skills": [str(x) for x in skills],
        "script": job.get("script") or None,
        "noAgent": bool(job.get("no_agent")),
        "monitor": bool(job.get("monitor_script") or job.get("monitor_url")),
        "contextFrom": job.get("context_from") or None,
        "workdir": job.get("workdir") or None,
        "deliver": job.get("deliver") or "local",
        "originPlatform": origin.get("platform"),
        "originChatId": origin.get("chat_id"),
        "repeat": {"times": repeat.get("times"), "completed": repeat.get("completed") or 0},
        "lastRunAt": job.get("last_run_at"),
    }


# ---------------------------------------------------------------------------
# Channels


def channels(home, config, sources):
    """Names only. The platforms in config.yaml, the platforms named by .env variables,
    and the platforms sessions came from."""
    found = {name for name, c in dict_of(config.get("platforms")).items() if dict_of(c).get("enabled")}
    for line in (read_text(home / ".env") or "").splitlines():
        key = line.strip().removeprefix("export ").split("=", 1)[0].strip()
        for prefix, platform in PLATFORM_ENV_PREFIXES.items():
            if key.startswith(prefix):
                found.add(platform)
    found.update(s for s in sources if s not in LOCAL_SOURCES)
    return sorted(found)


# ---------------------------------------------------------------------------
# Helpers


def read_yaml(path):
    """Hermes's YAML files. PyYAML comes from the Hermes install when this Python lacks it."""
    if not path.exists():
        return {}
    if yaml is None:
        warnings.append(f"{path.name} not read: PyYAML is not installed; rerun with Hermes's Python")
        return {}
    try:
        data = yaml.safe_load(path.read_text(encoding="utf-8-sig"))
    except Exception as err:  # a damaged file is reported, not fatal
        warnings.append(f"{path.name} could not be read: {err}")
        return {}
    return data if isinstance(data, dict) else {}


def load_yaml_module():
    try:
        import yaml as module
        return module
    except ImportError:
        pass
    if os.environ.get("HERMES_MIGRATION_REEXEC"):
        return None
    for python in hermes_pythons():
        if os.access(python, os.X_OK):
            os.environ["HERMES_MIGRATION_REEXEC"] = "1"
            os.execv(python, [python, *sys.argv])
    return None


def hermes_pythons():
    """The interpreter of the `hermes` command, then the venvs of a standard install."""
    candidates = []
    command = shutil.which("hermes")
    if command:
        first = (read_text(Path(command).resolve()) or "").split("\n", 1)[0]
        interpreter = first[2:].strip().split()[0] if first.startswith("#!") and first[2:].strip() else ""
        # A shell launcher (`#!/bin/sh`) or `#!/usr/bin/env` is not Hermes's Python.
        if Path(interpreter).name.startswith("python"):
            candidates.append(interpreter)
    root = Path(os.environ.get("HERMES_HOME") or Path.home() / ".hermes")
    for venv in ("hermes-agent/venv", "hermes-agent/.venv"):
        candidates.append(str(root / venv / "bin" / "python"))
    return [c for c in candidates if os.path.exists(c)]


def read_text(path):
    try:
        return Path(path).read_text(encoding="utf-8-sig")
    except (OSError, UnicodeDecodeError):
        return None


def dict_of(value):
    return value if isinstance(value, dict) else {}


def iso(value):
    if value is None:
        return ""
    try:
        return datetime.fromtimestamp(float(value), tz=timezone.utc).isoformat().replace("+00:00", "Z")
    except (TypeError, ValueError, OverflowError):
        return str(value)


def slug(text):
    return re.sub(r"^-|-$", "", re.sub(r"[^A-Za-z0-9]+", "-", str(text)))[:60] or "session"


def summary(plan):
    return {
        "agent": plan["agent"],
        "documents": [k for k, v in plan["documents"].items() if v and not v.get("stock")],
        "cronJobs": len(plan["cronJobs"]),
        "skills": [s["dir"] for s in plan["skills"]],
        "sessions": plan["transcripts"]["sessions"],
        "channels": plan["channels"],
        "mcpServers": [s["name"] for s in plan["mcpServers"]],
        "warnings": plan["warnings"],
    }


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
    print(f"export: {message}", file=sys.stderr)
    sys.exit(1)


yaml = load_yaml_module()

if __name__ == "__main__":
    main()
