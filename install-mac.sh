#!/usr/bin/env bash
#
# Install or update the Prism app on a Mac:
#
#   curl -fsSL https://raw.githubusercontent.com/Mirantis/prism/main/install-mac.sh | bash
#
# It puts Prism.app in /Applications, or in ~/Applications without admin rights, and asks for no password. The agent
# itself is a separate install: the app offers it at its first start, or run install.sh.
#
# Env:
#   PRISM_VERSION            a release tag, such as v2026.5.28123456 (default: the latest release)
#   PRISM_APP_FOLDER         where to put the app
#   PRISM_DOWNLOAD_BASE      where the release's files are, for a mirror
#   PRISM_NO_OPEN            non-empty: don't open the app at the end
set -euo pipefail

main() {
  fail() { echo "$1" >&2; exit 1; }

  [ "$(uname -s)" = Darwin ] || fail "The Prism app is for macOS. Use install.sh on this computer."
  [ "$(sysctl -n hw.optional.arm64 2>/dev/null || echo 0)" = 1 ] || fail "The Prism app needs a Mac with Apple silicon."
  local system
  system="$(sw_vers -productVersion)"
  [ "${system%%.*}" -ge 26 ] || fail "The Prism app needs macOS 26 or later. This Mac has macOS $system."

  local version="${PRISM_VERSION:-}"
  if [ -z "$version" ]; then
    version="$(curl -fsSL https://api.github.com/repos/Mirantis/prism/releases/latest \
      | sed -nE 's/.*"tag_name"[[:space:]]*:[[:space:]]*"([^"]+)".*/\1/p' | head -n1)"
    [ -n "$version" ] || fail "Could not find the latest release. Set PRISM_VERSION to a release tag."
  fi

  local folder="${PRISM_APP_FOLDER:-/Applications}"
  [ -n "${PRISM_APP_FOLDER:-}" ] || [ -w "$folder" ] || folder="$HOME/Applications"
  mkdir -p "$folder"
  local app="$folder/Prism.app"

  # In the target folder, so the last step is a rename.
  local work
  work="$(mktemp -d "$folder/.prism-install.XXXXXX")"
  # shellcheck disable=SC2064
  trap "rm -rf '$work'" EXIT

  local archive="prism-$version-mac-app.zip"
  local base="${PRISM_DOWNLOAD_BASE:-https://github.com/Mirantis/prism/releases/download/$version}"
  echo "Downloading Prism ${version}…"
  if ! curl -fsSL -o "$work/$archive" "$base/$archive"; then
    [ "$(curl -sIL -o /dev/null -w '%{http_code}' "$base/$archive" || true)" != 404 ] \
      || fail "Prism $version has no Mac app. See which releases have one: https://github.com/Mirantis/prism/releases"
    fail "Could not download $base/$archive"
  fi
  curl -fsSL -o "$work/$archive.sha256" "$base/$archive.sha256" || fail "Could not download the checksum of $archive"
  (cd "$work" && shasum -a 256 -c "$archive.sha256" >/dev/null 2>&1) || fail "The download is damaged: its checksum is wrong. Nothing was changed."
  ditto -x -k "$work/$archive" "$work/new"
  codesign --verify --deep --strict "$work/new/Prism.app" 2>/dev/null || fail "The app's signature is not valid. Nothing was changed."

  # An app that runs keeps the files it has open, so ask it to quit and give it time to save.
  local running
  running="$(pgrep -f "^$app/Contents/MacOS/Prism" || true)"
  if [ -n "$running" ]; then
    echo "Quitting Prism…"
    # shellcheck disable=SC2086
    kill -TERM $running 2>/dev/null || true
    for _ in $(seq 50); do pgrep -f "^$app/Contents/MacOS/Prism" >/dev/null || break; sleep 0.1; done
    if pgrep -f "^$app/Contents/MacOS/Prism" >/dev/null; then
      fail "Prism is still open, perhaps with a form that is not saved. Quit it, then run this command again. Nothing was changed."
    fi
  fi

  [ ! -e "$app" ] || mv "$app" "$work/old"
  if ! mv "$work/new/Prism.app" "$app"; then
    [ ! -e "$work/old" ] || mv "$work/old" "$app"
    fail "Could not write $app. The app you had is still there."
  fi
  echo "Installed Prism $version in $app"
  [ -n "${PRISM_NO_OPEN:-}" ] || open "$app"
}

# In a function, so a download that stops halfway runs nothing.
main
