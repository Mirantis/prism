#!/usr/bin/env bash
set -euo pipefail

NAME=""
USE_CODEX=false
for arg in "$@"; do
  case "$arg" in
    --codex) USE_CODEX=true ;;
    -*)
      echo "Error: unknown option $arg" >&2
      exit 1
      ;;
    *)
      if [ -n "$NAME" ]; then
        echo "Error: expected one worktree name" >&2
        exit 1
      fi
      NAME="$arg"
      ;;
  esac
done

if [ -z "$NAME" ]; then
  echo "Usage: $0 [--codex] <worktree-name>"
  exit 1
fi

REPO_ROOT="$(git rev-parse --show-toplevel)"
WORKTREE_DIR="$REPO_ROOT/.claude/worktrees/$NAME"

if [ -d "$WORKTREE_DIR" ]; then
  echo "Error: worktree already exists at $WORKTREE_DIR"
  exit 1
fi

WORKTREE_BRANCH="worktree/$NAME"

# On macOS `/bin/cp -c` clones a file on APFS in constant time, and copies it
# elsewhere. The path names the system `cp`, because a GNU `cp` on PATH rejects `-c`.
CP=(cp)
case "$OSTYPE" in darwin*) CP=(/bin/cp -c) ;; esac

# The fetch runs while the worktree is built from the last fetched origin/main.
# When the fetch ends, the worktree moves to the fetched origin/main.
echo "Fetching latest from remote..."
git fetch --all --quiet &
FETCH_PID=$!

echo "Creating worktree '$NAME' from origin/main..."
WORKTREE_PARENT_DIR="$(dirname "$WORKTREE_DIR")"
mkdir -p "$WORKTREE_PARENT_DIR"
# `checkout.workers=0` writes the files with one worker for each core.
git -c checkout.workers=0 worktree add --quiet -b "$WORKTREE_BRANCH" "$WORKTREE_DIR" origin/main

# Copy .env files, preserving directory structure
ENV_FILES=(
  ".env"
  "web/.env.local"
)

for env_file in "${ENV_FILES[@]}"; do
  src="$REPO_ROOT/$env_file"
  if [ -f "$src" ]; then
    dest="$WORKTREE_DIR/$env_file"
    mkdir -p "$(dirname "$dest")"
    cp "$src" "$dest"
    echo "Copied $env_file"
  else
    echo "Skipped $env_file (not found)"
  fi
done

# Pin DATABASE_URL to this worktree's own agent.db by absolute path, so the
# shared Prisma client can't resolve the relative URL to a different worktree's
# database. Only rewrites a SQLite (file:) URL; other setups are left alone.
SQLITE_REL="prisma/sqlite"
WORKTREE_ENV="$WORKTREE_DIR/.env"
WORKTREE_DB="$WORKTREE_DIR/$SQLITE_REL/agent.db"
if [ -f "$WORKTREE_ENV" ] && grep -q '^DATABASE_URL=file:' "$WORKTREE_ENV"; then
  sed -i.bak "s#^DATABASE_URL=.*#DATABASE_URL=file:$WORKTREE_DB#" "$WORKTREE_ENV"
  rm -f "$WORKTREE_ENV.bak"
  echo "Pinned DATABASE_URL to file:$WORKTREE_DB"
fi

# The top-level node_modules is deliberately NOT symlinked. It is a real
# directory holding nothing but this worktree's own generated Prisma client, so
# that `prisma generate` here cannot rewrite any other worktree's client.
#
# Why a copy and not a link: the generated client is code with the column list
# baked in, and `@prisma/client` is a shim that does
# `require('.prisma/client/default')`. That bare specifier resolves from wherever
# the shim physically sits, so a symlinked `@prisma/client` resolves straight back
# to the source repo and the private `.prisma` is ignored. Both have to be real.
# Sharing them means one worktree's `prisma generate` — run directly, or by
# `predev` — leaves every other worktree's runtime
# querying a column its database lacks ("The column ... does not exist in the
# current database").
#
# `prisma` (the CLI) is only symlinked: it needs to be *resolvable* or the CLI
# decides the project is missing its packages and runs a full `npm install` into
# the worktree — 1.5G and a modified package.json. It does not need to be private.
#
# Nothing else is duplicated. The worktree lives inside the repo, so Node
# resolves anything absent here by walking up to $REPO_ROOT/node_modules, and npm
# puts each ancestor's node_modules/.bin on PATH. Cost is ~96M per worktree, and
# less on APFS, where a copy is a clone.
echo "Giving the worktree its own Prisma client..."
mkdir -p "$WORKTREE_DIR/node_modules/@prisma"
for prisma_dir in ".prisma" "@prisma/client"; do
  src="$REPO_ROOT/node_modules/$prisma_dir"
  if [ -d "$src" ]; then
    "${CP[@]}" -R "$src" "$WORKTREE_DIR/node_modules/$prisma_dir"
    echo "Copied node_modules/$prisma_dir"
  else
    echo "Skipped node_modules/$prisma_dir (not found — run npm install in the source repo)"
  fi
done
if [ -d "$REPO_ROOT/node_modules/prisma" ]; then
  ln -s "$REPO_ROOT/node_modules/prisma" "$WORKTREE_DIR/node_modules/prisma"
  echo "Linked node_modules/prisma (CLI)"
fi

# Bake the private client against THIS worktree's schema — the copy above is a
# snapshot of whatever the source repo last generated, which may be another
# branch's shape. Invoked via the source repo's binary rather than `npx`, which
# would try to install into the worktree.
#
# The generation is the slowest local step, so a client generated earlier from
# the same inputs is copied instead. The key covers every input of the
# generation: the schema, the Prisma config, the installed Prisma packages and
# this script. The cache holds one client.
PRISMA_CACHE="$REPO_ROOT/node_modules/.cache/worktree-prisma-client"
provide_prisma_client() {
  local client="$WORKTREE_DIR/node_modules/.prisma" key entry tmp other
  key="$(cat "$WORKTREE_DIR/prisma/sqlite/schema.prisma" "$WORKTREE_DIR/prisma.config.ts" \
    "$REPO_ROOT/node_modules/prisma/package.json" "$REPO_ROOT/node_modules/@prisma/client/package.json" \
    "$0" 2>/dev/null | git hash-object --stdin)" || key=""
  entry="$PRISMA_CACHE/$key"

  if [ -n "$key" ] && [ -d "$entry/.prisma" ]; then
    if "${CP[@]}" -R "$entry/.prisma" "$client.cached" 2>/dev/null; then
      rm -rf "$client"
      mv "$client.cached" "$client"
      echo "Copied the Prisma client generated earlier for this schema"
      return
    fi
    rm -rf "$client.cached"
  fi

  echo "Generating Prisma client for this worktree's schema..."
  if ! ( cd "$WORKTREE_DIR" && "$REPO_ROOT/node_modules/.bin/prisma" generate --schema=prisma/sqlite/schema.prisma ); then
    echo "Warning: prisma generate failed — run it manually in the worktree before \`npm run dev\`."
    return
  fi

  # Only one of two parallel runs wins the `mkdir`, and the rename publishes a
  # whole copy, so another run reads all of it or none.
  if [ -n "$key" ] && [ ! -d "$entry" ]; then
    tmp="$PRISMA_CACHE/tmp.$$"
    if mkdir -p "$tmp" && "${CP[@]}" -R "$client" "$tmp/.prisma" 2>/dev/null \
      && mkdir "$entry" 2>/dev/null && mv "$tmp/.prisma" "$entry/.prisma"; then
      for other in "$PRISMA_CACHE"/*; do
        [ "$other" = "$entry" ] || rm -rf "$other"
      done
    else
      rm -rf "$tmp"
    fi
  fi
}
# This runs in the background while the steps below it run. It starts after
# `.env` is pinned, because `prisma.config.ts` reads DATABASE_URL.
provide_prisma_client &
PRISMA_PID=$!

# Materialise the git hooks. core.hooksPath is `.husky/_`, generated by husky on
# the npm `prepare` step. It is untracked and `.husky/_/.gitignore` holds `*`, so
# `git worktree add` never creates it and every hook silently no-ops. Copy the
# source repo's copy in. The hooks themselves — `.husky/commit-msg` and
# `.husky/prepare-commit-msg` — are tracked and arrive with the checkout.
if [ -d "$REPO_ROOT/.husky/_" ]; then
  mkdir -p "$WORKTREE_DIR/.husky/_"
  cp -a "$REPO_ROOT/.husky/_/." "$WORKTREE_DIR/.husky/_/"
  echo "Copied .husky/_ (git hooks)"
else
  echo "Skipped .husky/_ (not found — run npm install in the source repo)"
fi

# Give the worktree its own copy of the SQLite database(s) so it starts from a
# snapshot of the current data and never writes to the source repo's DB. This
# matters because node_modules — and so the single generated Prisma client that
# resolves the relative `file:./agent.db` URL — is symlinked across worktrees,
# so without isolation a worktree can clobber another worktree's (or main's) DB.
if [ -d "$REPO_ROOT/$SQLITE_REL" ]; then
  echo "Copying SQLite database files..."
  mkdir -p "$WORKTREE_DIR/$SQLITE_REL"
  shopt -s nullglob
  for db in "$REPO_ROOT/$SQLITE_REL"/*.db "$REPO_ROOT/$SQLITE_REL"/*.db-wal "$REPO_ROOT/$SQLITE_REL"/*.db-shm; do
    "${CP[@]}" "$db" "$WORKTREE_DIR/$SQLITE_REL/"
    echo "Copied $SQLITE_REL/$(basename "$db")"
  done
  shopt -u nullglob
fi

# Symlink node_modules from main repo (faster than copy or npm install), except
# the top-level one — see above.
echo "Linking node_modules..."
while IFS= read -r -d '' nm_dir; do
  rel="${nm_dir#"$REPO_ROOT/"}"
  [ "$rel" = "node_modules" ] && continue
  dest="$WORKTREE_DIR/$rel"
  mkdir -p "$(dirname "$dest")"
  ln -s "$nm_dir" "$dest"
  echo "Linked $rel"
done < <(find "$REPO_ROOT" -maxdepth 4 \( -name .git -o -name .claude \) -prune -o -name node_modules -type d -prune -print0)

BUILT_FROM="$(git -C "$WORKTREE_DIR" rev-parse HEAD)"
wait "$PRISMA_PID"

# A failed fetch leaves no worktree behind, so a second run can start again.
if ! wait "$FETCH_PID"; then
  echo "Error: git fetch failed. Removing the worktree." >&2
  git worktree remove --force "$WORKTREE_DIR"
  git branch --quiet -D "$WORKTREE_BRANCH"
  exit 1
fi

# The worktree moves only when the fetch brought a new origin/main, and it gets
# a new client only when that move changed the schema or the Prisma config.
# `reset --keep` checks only the files that differ between the two commits.
FETCHED="$(git for-each-ref --format='%(objectname) %(objectname:short) %(contents:subject)' refs/remotes/origin/main)"
if [ "${FETCHED%% *}" != "$BUILT_FROM" ]; then
  echo "Moving the worktree to the fetched origin/main..."
  git -C "$WORKTREE_DIR" reset --keep --quiet origin/main
  if ! git -C "$WORKTREE_DIR" diff-tree --quiet "$BUILT_FROM" HEAD -- prisma/sqlite/schema.prisma prisma.config.ts; then
    provide_prisma_client
  fi
fi
echo "HEAD is now at ${FETCHED#* }"

echo ""
echo "Worktree ready at $WORKTREE_DIR"
if [ "$USE_CODEX" = true ]; then
  echo "Starting Codex..."
  exec codex --cd "$WORKTREE_DIR"
fi

echo "Starting Claude Code..."
exec claude --worktree "$NAME"
