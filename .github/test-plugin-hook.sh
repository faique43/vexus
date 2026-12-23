#!/bin/sh
# Checks when the plugin's prompt-hook.sh runs vexus and when it stays quiet, with a stand-in
# program that echoes its arguments and input.
set -eu
hook="$(cd "$(dirname "$0")/.." && pwd)/plugin/scripts/prompt-hook.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/home/.local/bin" "$tmp/empty-home" "$tmp/bin" "$tmp/repo/.claude"
for dir in "$tmp/home/.local/bin" "$tmp/bin"; do
  printf '#!/bin/sh\necho "$* $(cat)"\n' >"$dir/vexus"
  chmod +x "$dir/vexus"
done

check() { # name, expected output, HOME, PATH prefix
  got="$(printf payload | HOME="$3" LOCALAPPDATA='' PATH="$4/usr/bin:/bin" \
    CLAUDE_PROJECT_DIR="$tmp/repo" sh "$hook")" || { echo "FAIL $1: exit $?" >&2; exit 1; }
  [ "$got" = "$2" ] || { echo "FAIL $1: got '$got'" >&2; exit 1; }
  echo "ok $1"
}

ran="hook prompt payload"
check "found on PATH" "$ran" "$tmp/empty-home" "$tmp/bin:"
check "found where the installer puts it" "$ran" "$tmp/home" ""
check "silent when not installed" "" "$tmp/empty-home" ""
echo '{"hooks":{"Stop":[]}}' >"$tmp/repo/.claude/settings.json"
check "runs beside unrelated settings" "$ran" "$tmp/home" ""
for command in 'vexus hook prompt' '\"/opt/my tools/vexus\" hook prompt'; do
  echo "{\"command\": \"$command\"}" >"$tmp/repo/.claude/settings.json"
  check "silent when vexus init set the repo up" "" "$tmp/home" ""
done
