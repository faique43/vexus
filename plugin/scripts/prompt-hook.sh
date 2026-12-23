#!/bin/sh
# Runs on every prompt in every repo, so anything unexpected ends in silence
# and exit 0. `vexus hook prompt` itself prints nothing in a repo without an
# index.

# `vexus init` puts the same hook in a settings file. Running both would add the
# hints twice.
project="${CLAUDE_PROJECT_DIR:-.}/.claude"
if grep -qs 'vexus.* hook prompt' "$project/settings.json" \
  "$project/settings.local.json" "${HOME:-}/.claude/settings.json"; then
  exit 0
fi

# The installers' own locations come second: a session started from a desktop
# app often doesn't have them on PATH.
for vexus in \
  "$(command -v vexus 2>/dev/null)" \
  "${HOME:-}/.local/bin/vexus" \
  "${LOCALAPPDATA:-}/vexus/bin/vexus.exe"; do
  if [ -n "$vexus" ] && [ -x "$vexus" ]; then
    "$vexus" hook prompt 2>/dev/null
    exit 0
  fi
done
exit 0
