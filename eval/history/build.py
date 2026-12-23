#!/usr/bin/env python3
"""Builds a hint-ranking benchmark out of public git history.

Each task is a real commit. The prompt is its message, or the issue it closed,
and the source files it changed are the answer, down to the lines. The repo is
indexed at the commit before its oldest task, so no index holds a fix it's
asked about.

The two kinds of prompt answer different questions. There are more messages, but
their authors knew the fix, and wrote the repo's history in the same words.
Issues are what a user would paste.

  build.py tasks    clone, pick tasks, check each repo out at its base. Reads
                    issues through `gh`, which has to be signed in.
  build.py index    index every repo with $VEXUS_BIN, two at a time. Takes about
                    25 minutes, or seconds if they already are. To index one
                    from scratch, after a change to chunking, delete its .vexus.

Then: cargo run --release -p vexus-eval -- history

DEV repos are for tuning. TEST repos are only for confirming a choice already
made on DEV: a number tuned on both says nothing about the next repo.
"""
import concurrent.futures as cf
import difflib
import json
import os
import re
import subprocess
import sys

WORK = os.environ.get("VEXUS_HISTORY_WORK", os.path.expanduser("~/.cache/vexus-eval/history"))
BIN = os.environ.get("VEXUS_BIN", "vexus")
DEV = ["fastify/fastify", "encode/httpx", "caddyserver/caddy", "tokio-rs/axum", "jhy/jsoup",
       "sinatra/sinatra", "psf/black", "serilog/serilog", "nestjs/nest", "pallets/click", "gin-gonic/gin",
       "BurntSushi/ripgrep", "google/gson", "guzzle/guzzle", "honojs/hono", "jqlang/jq", "casey/just",
       "celery/celery", "spf13/cobra", "junegunn/fzf", "sharkdp/bat", "mockito/mockito", "rack/rack",
       "Seldaek/monolog", "tmux/tmux", "koajs/koa", "App-vNext/Polly", "marshmallow-code/marshmallow", "axios/axios"]
TEST = ["pallets/flask", "psf/requests", "pallets/jinja", "labstack/echo", "go-chi/chi", "clap-rs/clap",
        "sharkdp/fd", "puma/puma", "slimphp/Slim", "FluentValidation/FluentValidation", "libuv/libuv", "colinhacks/zod"]
PER_REPO = 40
# Commits looked through for them. Further back, the base stops resembling the repo.
WINDOW = 1500
# Commits after the base looked through for ones that closed an issue.
ISSUE_WINDOW = 250

SOURCE = re.compile(r"\.(py|js|mjs|cjs|ts|tsx|jsx|go|rs|java|rb|php|c|h|cs)$")
NOT_CORE = re.compile(r"(^|/)(tests?|__tests__|specs?|test[-_]\w+|\w+[-_]tests?|examples?|samples?|docs?|benchmarks?|bench|"
                      r"e2e|fixtures?|integration|vendor|third_party|demos?|scripts?|runtime-tests|fuzz)/|"
                      r"(_test|\.test|\.spec|\.test-d|_spec|Tests?)\.\w+$|(^|/)test_[^/]*$", re.I)
CHORE = re.compile(r"^(chore|docs?|style|release|deps|test|tests|ci|build|bump|merge|revert|version|prepare|update "
                   r"(changelog|readme|version|dep)|changelog|v?\d+\.\d+|typo|fix typo|lint|format)\b", re.I)
PREFIX = re.compile(r"^[a-z]+(\([^)]*\))?!?:\s*", re.I)
TRAILER = re.compile(r"^(co-authored-by|signed-off-by|reviewed-by|closes?|fixes|resolves|refs?|pr-url|see|cc)\b.*$", re.I | re.M)


def git(repo, *args):
    done = subprocess.run(["git", "-C", f"{WORK}/repos/{repo}", *args], capture_output=True, text=True, errors="replace")
    if done.returncode:
        raise RuntimeError(f"{repo}: git {args[0]}: {done.stderr.strip()}")
    return done.stdout


def prompt_of(subject, body):
    """The message as someone would ask for the change, and which kind it is."""
    subject = re.sub(r"\s*\(?#\d+\)?", "", PREFIX.sub("", subject)).strip()
    # Squash merges list their commits in the body, which nobody would ask for.
    body = "" if re.search(r"^\* ", body, re.M) else TRAILER.sub("", body).strip()
    if len(body) < 80:
        return subject, "short"
    return f"{subject}\n\n{body[:2000]}", "long"


def prefetch(repo, base, tasks):
    """Every blob `changed_spans` will read, in one request. Left to itself, git
    makes a round trip for each, and GitHub starts dropping them."""
    blobs = set()
    for t in tasks:
        for rev in (base, f"{t['sha']}^", t["sha"]):
            blobs.update(line.split()[2] for line in git(repo, "ls-tree", rev, "--", *t["files"]).splitlines())
    subprocess.run(["git", "-C", f"{WORK}/repos/{repo}", "-c", "fetch.negotiationAlgorithm=noop", "fetch", "-q", "origin",
                    "--no-tags", "--no-write-fetch-head", "--filter=blob:none", "--stdin"],
                   input="\n".join(sorted(blobs)), text=True, check=True)


def changed_spans(repo, base, sha, path):
    """Line ranges `sha` changed in `path`, as they're numbered at `base`."""
    diff = git(repo, "diff", "-U0", f"{sha}^", sha, "--", path)
    hunks = [(int(at), int(n or 1)) for at, n in re.findall(r"^@@ -(\d+)(?:,(\d+))? ", diff, re.M)]
    if git(repo, "rev-parse", f"{base}:{path}") == git(repo, "rev-parse", f"{sha}^:{path}"):
        return [[at, at + max(n, 1) - 1] for at, n in hunks]
    old = git(repo, "show", f"{base}:{path}").split("\n")
    new = git(repo, "show", f"{sha}^:{path}").split("\n")
    at_base = {}
    for a, b, size in difflib.SequenceMatcher(None, old, new, autojunk=False).get_matching_blocks():
        at_base.update((b + i + 1, a + i + 1) for i in range(size))
    spans = []
    for at, n in hunks:
        lines = [at_base[line] for line in range(at, at + max(n, 1)) if line in at_base]
        if lines:
            spans.append([min(lines), max(lines)])
    return spans


def pick(slug):
    repo = slug.split("/")[1]
    if not os.path.isdir(f"{WORK}/repos/{repo}"):
        os.makedirs(f"{WORK}/repos", exist_ok=True)
        subprocess.run(["git", "clone", "-q", "--filter=blob:none", "--no-checkout",
                        f"https://github.com/{slug}", f"{WORK}/repos/{repo}"], check=True)
    # The branch, not HEAD: a second run finds HEAD at the base the first left.
    tip = git(repo, "rev-parse", "origin/HEAD").strip()
    log = git(repo, "log", "--no-merges", "--no-renames", f"-{WINDOW}", "--name-status",
              "--format=%x1e%H%x1f%P%x1f%s%x1f%b%x1f", tip)
    picked = []
    for record in log.split("\x1e")[1:]:
        sha, parent, subject, body, names = record.split("\x1f", 4)
        changes = [line.split("\t", 1) for line in names.strip().splitlines() if "\t" in line]
        src = [(status, path) for status, path in changes if SOURCE.search(path) and not NOT_CORE.search(path)]
        if not 1 <= len(src) <= 3 or any(status != "M" for status, _ in src) or CHORE.match(subject):
            continue
        if re.match(r"(chore|docs|test|ci|build|style)\b", subject, re.I):
            continue
        prompt, kind = prompt_of(subject, body)
        if len(prompt) >= 20:
            picked.append(dict(repo=repo, sha=sha, parent=parent.split()[0], kind=kind, prompt=prompt, files=[p for _, p in src]))
        if len(picked) == PER_REPO:
            break
    base = picked[-1]["parent"]
    present = set(git(repo, "ls-tree", "-r", "--name-only", base).splitlines())
    for t in picked:
        t["files"] = [f for f in t["files"] if f in present]
    picked = [t for t in picked if t["files"]]
    picked += pick_issues(slug, base)
    prefetch(repo, base, picked)
    for t in picked:
        t.pop("parent", None)
        t["spans"] = {f: changed_spans(repo, base, t["sha"], f) for f in t["files"]}
        t["split"] = "dev" if slug in DEV else "test"
    git(repo, "checkout", "-q", "--detach", "-f", base)
    return repo, base, picked


def ask_github(slug, numbers):
    """`numbers` as issues: an issue as itself, a pull request as the one it closes."""
    owner, name = slug.split("/")
    fields = "number title body"
    asks = " ".join(f"n{n}: issueOrPullRequest(number: {n}) {{ ... on Issue {{ {fields} }} ... on PullRequest "
                    f"{{ closingIssuesReferences(first: 1) {{ nodes {{ {fields} }} }} }} }}" for n in numbers)
    query = f'query {{ repository(owner: "{owner}", name: "{name}") {{ {asks} }} }}'
    # A number that is neither fails the command and leaves the others in its output.
    done = subprocess.run(["gh", "api", "graphql", "-f", f"query={query}"], capture_output=True, text=True)
    try:
        answers = json.loads(done.stdout)["data"]["repository"]
    except (json.JSONDecodeError, KeyError, TypeError):
        raise RuntimeError(f"{slug}: gh: {done.stderr.strip()}")
    found = {}
    for key, answer in answers.items():
        if answer and "closingIssuesReferences" in answer:
            answer = next(iter(answer["closingIssuesReferences"]["nodes"]), None)
        if answer:
            found[int(key[1:])] = answer
    return found


def pick_issues(slug, base):
    """Tasks whose prompt is the issue a commit after `base` closed."""
    repo = slug.split("/")[1]
    present = set(git(repo, "ls-tree", "-r", "--name-only", base).splitlines())
    log = git(repo, "log", "--reverse", "--no-merges", "--no-renames", "--name-only", "--format=%x1e%H%x1f%B%x1f",
              f"{base}..origin/HEAD")
    commits = []
    for record in log.split("\x1e")[1:]:
        sha, message, names = record.split("\x1f", 2)
        src = [p for p in names.split("\n") if p in present and SOURCE.search(p) and not NOT_CORE.search(p)]
        numbers = [int(n) for n in re.findall(r"#(\d{1,6})\b", message)][:4]
        if 1 <= len(src) <= 3 and numbers:
            commits.append((sha, src, numbers))
    commits = commits[:ISSUE_WINDOW]
    numbers = sorted({n for _, _, asked in commits for n in asked})
    issues = {}
    for at in range(0, len(numbers), 40):
        issues.update(ask_github(slug, numbers[at:at + 40]))
    picked, seen = [], set()
    for sha, src, asked in commits:
        issue = next((issues[n] for n in asked if n in issues), None)
        if not issue or issue["number"] in seen or len(issue["body"]) < 40:
            continue
        seen.add(issue["number"])
        body = re.sub(r"<!--.*?-->", "", issue["body"], flags=re.S).strip()
        picked.append(dict(repo=repo, sha=sha, kind="issue", prompt=f"{issue['title']}\n\n{body}"[:6000], files=src))
    return picked[:PER_REPO]


def tasks():
    with cf.ThreadPoolExecutor(6) as pool:
        done = list(pool.map(pick, DEV + TEST))
    with open(f"{WORK}/tasks.json", "w") as f:
        json.dump([t for _, _, found in done for t in found], f, indent=1)
    for repo, base, found in done:
        print(f"{repo:10} {base[:10]} {len(found):3} tasks, {sum(t['kind'] == 'issue' for t in found)} issues")


def index_one(repo):
    done = subprocess.run([BIN, "index", f"{WORK}/repos/{repo}"], capture_output=True, text=True)
    print(repo, done.returncode, done.stdout.strip().splitlines()[-1:], flush=True)


def index():
    # One index already spreads over a dozen threads.
    with cf.ThreadPoolExecutor(2) as pool:
        list(pool.map(index_one, [slug.split("/")[1] for slug in DEV + TEST]))


if __name__ == "__main__":
    {"tasks": tasks, "index": index}[sys.argv[1]]()
