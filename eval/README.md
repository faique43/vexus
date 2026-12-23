# `eval/` — retrieval-metric fixtures and ratchet baselines

This directory holds the hand-authored fixture corpora, query/edge ground
truth, and baseline metrics that `crates/vexus-eval` (the `vexus-eval`
binary) scores against. It exists so retrieval quality (search ranking,
explore's bundle assembly, call-graph resolution) has a **repeatable,
gated** measurement instead of only ad-hoc manual spot-checks.

## Layout

```text
eval/
  corpora/{pyapp,polyglot}/   hand-authored fixture repos (never real vendored code)
  queries/{pyapp,polyglot}.yaml   >=25 graded/ungraded queries per corpus
  queries/prompts.yaml        change requests and bug reports as agents receive them
  edges/{pyapp,polyglot}.yaml     >=40 labeled caller/callee pairs per corpus
  baseline-mock.json          committed ratchet baseline (keyword-only; the name predates that)
  baseline-real.json          local/nightly baseline (real ONNX embedder) — not committed by CI
  last-run.json                the most recent `run`'s output (gitignored — regeneratable, not ground truth)
```

## Why the corpora are hand-authored, not vendored real repos

Vendoring real open-source repos as fixtures was considered and rejected in
favour of hand-authored ones:

- **No licensing/redistribution risk** — every file in `eval/corpora/` is
  original content written for this repo, so there's nothing to attribute,
  relicense, or accidentally violate by shipping it in this repository's
  history.
- **No size creep** — a vendored real repo pulls in its full history and
  file count; a ~25-30 file hand-authored corpus stays small and fast to
  index on every `check` run (this runs on every PR).
- **Full determinism and control over ground truth** — because we wrote
  every symbol, docstring, and call site, every `expect` qualname in
  `queries/*.yaml` and every labeled pair in `edges/*.yaml` is something we
  can verify by hand (see `crates/vexus-cli/tests/eval_corpora_validation.rs`,
  which asserts every expected qualname actually resolves). A vendored repo's
  "ground truth" would require guessing at what a real user actually wanted,
  which is a much weaker basis for a gate that blocks PRs.

The tradeoff: hand-authored fixtures are smaller and less stylistically
diverse than a large real-world codebase, so they're a proxy for retrieval
quality, not a guarantee real-world quality never regresses. The **real**-
embedder run (`--real`, see below) partially offsets this by testing actual
semantic search quality rather than just structural/keyword behavior, but
still only ever exercises these same two fixture repos.

## The `vexus-eval` CLI

All commands run from the repo root (or anywhere in the workspace — every
path is resolved from `CARGO_MANIFEST_DIR`, not the process's current
directory):

```bash
# Score every corpus under eval/corpora/, print a table, write eval/last-run.json.
cargo run -p vexus-eval -- run [--real] [--corpus NAME]

# Compare the current run against the committed baseline; exit 1 (naming
# every regressed metric) if anything dropped more than 0.02 absolute.
cargo run -p vexus-eval -- check [--real]

# Overwrite the baseline with the current run's metrics. Only ever do this
# deliberately (a real quality improvement, or a corpus/metric-definition
# change) — never just to "make check pass" after an unreviewed regression.
cargo run -p vexus-eval -- bless [--real]
```

### The ratchet gate

`check` (no flags) runs **keyword-only**, with no embedder and no vectors, and
compares against the committed `eval/baseline-mock.json`. This is what CI's
`eval-gate` job runs on every PR. It measures the *structural* pipeline
(chunking, keyword/FTS ranking, priors, explore's map, call-graph resolution)
exactly as a machine without the model would get it. It says nothing about
semantic search; that's what `--real` is for.

The gate used to run the mock embedder, whose vectors are hashes of the text.
They carry no meaning but took full RRF weight, so half of every fused list was
noise: on the same corpora recall@5 was 0.30 through the mock against 0.78
without it, and a change could pass or fail on how hashes happened to fall.
That is why the committed numbers jumped when the gate moved to keyword-only.
Nothing got better; the gate stopped measuring noise.

Rule: **any** of the 10 metrics
(`recall@5`, `recall@10`, `mrr`, `ndcg@10`, `clean@5`, `answer_in_bundle`,
`map_ndcg@10`, `bundle_clean`, `edge_precision`, `edge_recall`), in any corpus
or in the pooled "overall" row, dropping by **more than 0.02 absolute** against
the baseline fails the gate (`exit 1`, every regressed metric named with its
before/after values). A baseline from a different mode is refused rather than
compared.

`answer_in_bundle` only asks whether the answer is on `explore`'s map, so it
passes row 40 as readily as row 1 and can only rise as a map grows.
`map_ndcg@10` grades the rendered row order instead: `graded` qualnames gain
their grade, other `expect` qualnames gain 1, and rows past the tenth score
nothing. A metric missing from a baseline reads as 0.0 and shows up as an
improvement on every `check`, so `map_ndcg@10` can't fail the gate until the
next deliberate `bless` records it.
Improvements are printed too, but never fail the gate. A missing baseline
file fails with a message telling you to run `bless` first (and to commit
the result) rather than a generic file-not-found error.

### The Medium tier: `polyglot@medium`

The fixtures are Tiny, so on their own they never reach the 2000-chunk boundary
real repositories cross, and `explore`'s Medium parameters would go unscored.
`polyglot@medium` runs polyglot's labelled queries and edges again with 420
generated filler files around them (`crates/vexus-eval/src/padding.rs`). The
filler reuses the fixtures' domain words, because a haystack nothing matches
would only change the tier. It's built in a tempdir, adds a second or two to a
release run, and fails loudly if it ever lands in another tier.

It's reported as its own scope and stays out of "overall", which already counts
these queries once. Neither baseline records it yet, so `check` prints it as
scored but not gated until the next deliberate `bless`.

### Pending queries

A row with `pending: true` records a miss the code can't pass yet. It's scored
through the same code as any other row and printed by `run` and `check`, but it
stays out of every gated metric and out of `diff_reports`, so it can't fail the
gate and doesn't dilute the numbers around it. To graduate a row, delete the
flag and `bless`.

The rows at the bottom of `queries/{pyapp,polyglot}.yaml` are the current set:
struct fields, enum variants and interface members, which no chunk holds today
because a container's chunk is its signature and its children's signatures. All
24 score 0 keyword-only, which is the state they exist to record. `expect` names
the container, the symbol a member's text would land on. On the real model a few
pass on the container's name and doc comment alone, so read the keyword numbers.

### Real prompts: `prompts`

```bash
cargo run -p vexus-eval -- prompts [--real]
```

`queries/prompts.yaml` holds change requests and vague bug reports for the
fixture corpora, and each one names the files the work belongs in. This runs
them through `Store::locate`, the code behind the prompt hook, with the hook's
own limits, and prints how often one of those files lands in the top 1, 3 and 5
distinct files, plus every miss. It's advisory: there's no baseline, and CI only
prints it. Read it with the size of the fixtures in mind, since on a few dozen
files the top 5 is a good share of the repository.

### Real commits: `history`

```bash
python3 eval/history/build.py tasks    # clone 41 repos, pick commits: a few minutes
python3 eval/history/build.py index    # index them: about 25 minutes, once
cargo run --release -p vexus-eval -- history --tag main
# change the ranking, then
cargo run --release -p vexus-eval -- history --tag mine --baseline main
```

The benchmark for ranking changes to the prompt hook. Each prompt is a real
commit's message, or the GitHub issue it closed, and the answer is what that
commit changed, in a repo indexed from before it. A run takes seconds and reports how often a changed file came
first, how often one was shown at all, and how often a line range shown touched
a changed line (`spot`). `--keyword` scores a build without the model.

Tune on the default `dev` split. Run `--split test` once, to confirm. This
matters: the first change measured here gained 7 points on the repos it was
tuned on and 1 on the rest. A test split that has been used to make a choice
belongs in `DEV`, with fresh repos in `TEST`.

Look at the `issue` rows on their own. Users wrote those, while a commit message
was written by someone who knew the fix. A change can also favour messages
unfairly: ranking by git history gained more on them, since they're worded like
the history it searches.

Commit messages aren't prompts, so read the scores as a comparison between two
rankings, not as how often hints are right in a session. Many commits can't be
placed by anyone ("fix lints"), and a file that would have been useful to read
but wasn't changed counts as a miss.

Tasks come from each repo's latest commits at the time of cloning, so compare
runs only on one machine's copy.

### Pre-release: `--real --check`

The keyword-only gate never touches a downloaded model and never runs against
real semantic search — by design, so PR CI stays fast and hermetic. Before
cutting a release (or any time you want to check real embedding quality
hasn't regressed), run the real-embedder equivalent locally:

```bash
# First time only: requires a model already downloaded under
# ~/.vexus/models (run `vexus index` once against any repo to fetch it).
cargo run -p vexus-eval -- bless --real   # creates + commits eval/baseline-real.json

# Every pre-release after that:
cargo run -p vexus-eval -- check --real
```

This is never run in PR CI (no model downloads in PR CI) — it's a manual
(or nightly-scheduled, in a later task) pre-release gate only.
