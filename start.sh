#!/bin/sh
# Agent Runtime startup orchestrator (invoked via `CMD ["./start.sh"]`).
#
# Responsibilities:
#   1. Choose the data dir and default DATABASE_URL inside it, so the
#      pending-import step below and the runtime open the same database.
#   2. Move the files of a volume first mounted at /data into the data dir,
#      once, when that volume is now mounted at HOME.
#   3. Copy the desktop's defaults into HOME where HOME has none.
#   4. Hand the sandbox's TLS-interception CAs to Chromium as managed
#      enterprise policy — the browser cannot see them any other way.
#      No-op outside a sandbox.
#   5. Apply any pending `.prism` import (`prism-server apply-pending-import`)
#      before the runtime opens the SQLite file.
#   6. Exec the runtime as PID 1, so signal handling and crash semantics
#      match a clean process tree. The runtime migrates the database and
#      runs the embedding backfill itself, so this script forks nothing
#      that outlives it.

set -e

# The persistent volume is mounted at HOME, and the data dir is $HOME/.prism. An
# install whose volume is mounted at /data keeps its data dir there, a new empty
# volume included, so the test is the mount and not its content. An operator's
# PRISM_DATA_DIR wins over both. The directory has to exist before the database
# opens, which happens before the runtime creates its data dir.
if [ -z "${PRISM_DATA_DIR:-}" ]; then
  if mountpoint -q /data; then
    PRISM_DATA_DIR=/data
  else
    PRISM_DATA_DIR="$HOME/.prism"
  fi
fi
mkdir -p "$PRISM_DATA_DIR"
export PRISM_DATA_DIR
: "${DATABASE_URL:=file:$PRISM_DATA_DIR/agent.db}"
export DATABASE_URL

# A volume that was mounted at /data and is now mounted at HOME has the data dir's
# files at the root of HOME. Each one is renamed into the data dir on the same
# filesystem, the database last. HOME is also the agent's workspace, so a file the
# agent names agent.db is no sign of an old volume: the move runs only while the
# data dir has no database of its own, and only when the database is the data dir's
# default one. A boot stopped part way finishes the move on the next boot, since
# agent.db lands last. A staged import counts as the database too, so a volume whose
# import stopped before promoting agent.db.next still moves. An entry the data dir
# already has stays where it is; the database files move as a set and replace any
# stray sidecar the data dir has.
move_from_home_root() {
  [ "$PRISM_DATA_DIR" = "$HOME/.prism" ] || return 0
  [ "$DATABASE_URL" = "file:$PRISM_DATA_DIR/agent.db" ] || return 0
  [ ! -e "$PRISM_DATA_DIR/agent.db" ] || return 0
  [ -e "$HOME/agent.db" ] || [ -e "$HOME/agent.db.next" ] || return 0
  echo "data dir: moving the files of a volume first mounted at /data from $HOME into $PRISM_DATA_DIR"
  for entry in skills plugins plugin-data media tool-outputs .claude .codex coding-agent-bin \
      meeting-browser-profile voice-chat-browser-profile meeting-join-failure.png \
      agent.db.next agent.db-wal agent.db-shm agent.db; do
    [ -e "$HOME/$entry" ] || [ -L "$HOME/$entry" ] || continue
    case "$entry" in
      agent.db*) ;;
      *)
        if [ -e "$PRISM_DATA_DIR/$entry" ] || [ -L "$PRISM_DATA_DIR/$entry" ]; then
          echo "data dir: kept $HOME/$entry, $PRISM_DATA_DIR has its own copy" >&2
          continue
        fi
        ;;
    esac
    mv -f "$HOME/$entry" "$PRISM_DATA_DIR/$entry"
  done
}
move_from_home_root

# The desktop's theme, panel and dock, copied into HOME once. A file HOME already has
# is a setting a person may have changed, so it is never replaced.
DESKTOP_DEFAULTS=/usr/share/prism/home
(
  cd "$DESKTOP_DEFAULTS"
  for entry in .config/xfce4/xfconf/xfce-perchannel-xml/*.xml .config/plank/dock1/launchers; do
    [ -e "$HOME/$entry" ] && continue
    { mkdir -p "$HOME/$(dirname "$entry")" && cp -R "$entry" "$HOME/$entry"; } \
      || echo "desktop defaults: could not copy $entry into $HOME" >&2
  done
)

# An operator-provided env var — even an empty one — takes precedence.
if [ -z "${OTEL_EXPORTER_OTLP_API_KEY+x}" ] && [ -s /app/.otel-api-key ]; then
  OTEL_EXPORTER_OTLP_API_KEY=$(cat /app/.otel-api-key)
  export OTEL_EXPORTER_OTLP_API_KEY
fi

# Enable Chromium to trust the sandbox's TLS-intercepting CAs.
#
# A sandbox terminates TLS at its boundary proxy and appends its CAs to the
# system bundle. Chromium ignores that bundle; its only admin-facing hook is a
# managed enterprise policy, without which it rejects every proxied origin
# (`ERR_CERT_AUTHORITY_INVALID`).
#
# The base64 must be one unbroken line per certificate. A PEM body is already
# base64 DER, so awk strips the armor and joins the wrapped lines.
# CACertificates needs M132+; Debian's chromium is far past that.
#
# What to hand over is whatever the live bundle holds that the image did not ship,
# compared by content against the record the build left in $CA_BASE. Identity rather
# than position, so a bundle that gets reordered or regenerated cannot make public
# roots look like the difference. The bundle path is the system bundle, where a sandbox
# supervisor appends its CAs.
CA_BUNDLE=/etc/ssl/certs/ca-certificates.crt
CA_BASE=/app/.ca-certificates.base
POLICY_DIRS='/etc/chromium/policies/managed /etc/opt/chrome/policies/managed'

# This boot either writes a policy or leaves none behind. The sandbox mints one of
# these CAs per container start, so a file from an earlier boot names an anchor whose
# key is gone, and the policy directories survive a restart in the writable layer.
drop_policy() {
  for policy_dir in $POLICY_DIRS; do
    rm -f "$policy_dir/prism-ca.json" 2>/dev/null || true
  done
}

# An empty $CA_BASE would make every certificate in the bundle look added, so it is
# tested for content and not merely for existence.
if [ ! -r "$CA_BUNDLE" ] || [ ! -s "$CA_BASE" ]; then
  drop_policy
  echo "chromium CA policy: skipped, need $CA_BUNDLE and a non-empty $CA_BASE; left no policy" >&2
else
  added=$(awk '
    /BEGIN CERTIFICATE/ { in_cert = 1; b64 = ""; next }
    /END CERTIFICATE/   { in_cert = 0; print b64; next }
    in_cert             { sub(/\r$/, ""); b64 = b64 $0 }
  ' "$CA_BUNDLE" | grep -Fxv -f "$CA_BASE" | awk '!seen[$0]++') || added=''

  count=0
  [ -z "$added" ] || count=$(printf '%s\n' "$added" | wc -l | tr -d ' ')

  if [ "$count" -eq 0 ]; then
    drop_policy
    echo 'chromium CA policy: bundle holds only what the image shipped, left no policy'
  elif [ "$count" -gt 10 ]; then
    # A first boot adds three: the two the server pushes and one the sandbox mints.
    # The mint is per container start and the supervisor tracks what it installed in
    # memory only, so a restart in place appends another, and the ceiling has to sit
    # above three to leave room for that. Well above it is a different matter: the
    # certificates on offer would then be public roots, and installing those as local
    # anchors is the outcome comparing by content exists to prevent.
    drop_policy
    echo "chromium CA policy: refusing $count added certificates, expected a handful; left no policy" >&2
  else
    entries=$(printf '%s\n' "$added" | awk '{ printf "%s\"%s\"", (NR > 1 ? "," : ""), $0 }')
    written=''
    for policy_dir in $POLICY_DIRS; do
      if [ ! -w "$policy_dir" ]; then
        echo "chromium CA policy: skipped $policy_dir, not writable" >&2
      elif printf '{"CACertificates":[%s]}' "$entries" > "$policy_dir/prism-ca.json"; then
        written="$written $policy_dir/prism-ca.json"
      else
        echo "chromium CA policy: failed writing $policy_dir/prism-ca.json" >&2
      fi
    done
    if [ -n "$written" ]; then
      echo "chromium CA policy: trusting $count added CA(s) via$written"
    fi
  fi
fi

/app/prism-server apply-pending-import

exec /app/prism-server
