---
name: setup
description: Install the vexus program if it is missing and index the current repo
disable-model-invocation: true
---

Set up vexus for the repo this session is in. The plugin already supplies the
prompt hook, so don't run `vexus init`.

1. Find the repo root with `git rev-parse --show-toplevel`. If this isn't a git
   repo, or the root is the home directory, stop and say so.
2. Look for the program: `command -v vexus`, then `~/.local/bin/vexus`, or
   `%LOCALAPPDATA%\vexus\bin\vexus.exe` on Windows. If it's missing, tell the
   user it will be downloaded from https://github.com/faique43/vexus/releases
   and checked against the release checksums, then run:
   - macOS or Linux:
     `curl -fsSL https://raw.githubusercontent.com/faique43/vexus/main/install.sh | sh`
   - Windows (PowerShell):
     `irm https://raw.githubusercontent.com/faique43/vexus/main/install.ps1 | iex`
3. Run `vexus index <repo root>` as a background command, using the full path
   if it isn't on PATH. The first run on a machine also downloads a search
   model of about 160 MB.
4. Say that hints start on the first prompt after indexing finishes, and that
   the index lives in `.vexus/`, which git ignores. If indexing fails, show the
   error.
