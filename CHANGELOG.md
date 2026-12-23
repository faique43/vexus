# Changelog

## Unreleased

### Added

- **A Claude Code plugin.** Run `/plugin marketplace add faique43/vexus`, then
  `/plugin install vexus@vexus`, then `/vexus:setup` once in each repo. It stays
  quiet in repos already set up with `vexus init`.

## v0.6.0 — hints cover more files and learn from git history

Upgrading needs nothing: existing indexes stay valid and pick up the git history
on their next refresh.

### Changed

- **Hints cover four files instead of four places.** Four lines often went to
  one file. Now each line is a file with up to three places in it, the best
  file getting the most, for about 30 more tokens. On 438 commits from 12 repos
  held out for this test, a file the commit changed was among the hints 85% of
  the time instead of 81%. The first hint is the same one as before.
- **Hints learn from the repo's git history.** `vexus index` keeps the messages
  and file lists of the last 3,000 commits in the local index, and files that
  similar commits changed move up. On 590 prompts from 12 repos it was never
  tuned on, a right file was among the hints 82.7% of the time instead of 79.0%.
  How often the first hint is right didn't change measurably. Existing indexes
  pick this up on their next refresh, with nothing to embed again.
- **A hint into a definition over 150 lines points at the part that matched,**
  not the whole of it.
- **`vexus status` says whether the Claude Code hook is installed** (#70).

Measured again in live Claude Code sessions: 288 on change requests cost 12% less
with the hook than without (95% interval 5 to 19), and 100 of 144 passed against
96. 120 on read-only questions cost 21% less (14 to 27). 24 sessions of
seven prompts each cost 8% more, which is too few to tell from noise. Costs drift
between runs, so these don't say whether v0.6.0 saves more than v0.5.2.

### Fixed

- **`vexus init` without a path no longer says "Start Claude Code from ..".** It
  names the directory (#69).
- **Two processes opening a new index at the same moment no longer fail or wipe
  it.** `vexus status` right after `vexus init` could stop with "table meta
  already exists", or delete the index that `init` had just started building.
- **Windows builds from source work with Rust 1.100 and later.**

### Eval

- The live eval keeps a repo's git history in its index. It used to index a
  one-commit copy, which would have switched the new ranking off.
- `vexus-eval history` scores hints on real commits: 1,973 prompts from 41
  public repos, 423 of them the GitHub issue a commit closed, split into repos
  for tuning and repos for confirming. The sets before it had 31 and 34 prompts,
  too few to tell a gain from luck.

## v0.5.2 — hints find the right file more often

Upgrading embeds each index again, once, in the background. On a large repo
that takes a few minutes, and searches use the old vectors until it's done.

### Changed

- **Code is embedded under its file's path and symbol name.** A question names
  the component, "the NATS client", more often than anything inside it. On the
  eval's graded queries with the real model, MRR went from .776 to .812 and
  nDCG@10 from .768 to .835. On 31 real prompts, the prompt hook put the fix's
  file in its top three on 24 instead of 21. A full index takes about a quarter
  longer: NestJS went from 185 s to 237 s.

### Fixed

- **The first prompt after `vexus index` no longer re-indexes the repo.** Only
  the hook's own background refresh recorded that the index was current, so
  the next prompt after a manual index, or after `vexus init` on an indexed
  repo, started indexing an unchanged repo again.

## v0.5.1 — connects on the first run

### Fixed

- **`vexus serve` answers the agent straight away, even with no index.** It
  used to build the whole index, embeddings included, before answering the MCP
  handshake. On a 160-file repo that took about two minutes, and Claude Code
  gives up after 30 s, so vexus failed to connect on a fresh clone and on the
  first session after any upgrade that changes the index schema, 0.4 to 0.5
  included. The index now builds in the background: structure first, in
  seconds, then embeddings. Until the structure is in, tools say the index is
  still being built and `status` shows `freshness: indexing`.
- **A first run no longer waits for the model download.** On a machine that
  had never run vexus, `serve` downloaded the ~160 MB model before answering,
  which took 42 s here. The model now loads in the background too, and tools
  search by keyword until it's ready.
- **`vexus index` clears the mark a `serve` stopped mid-build leaves behind,**
  so other sessions don't keep saying the index is still being built.

## v0.5.0 — a prompt hook instead of tools

Re-run `vexus init --agent claude-code` to get the hook. Older installs can
delete `.claude/skills/vexus`, which never ran.

### Changed

- **`vexus init --agent claude-code` now installs a prompt hook, and that's
  what saves tokens.** Each prompt arrives with a few likely locations, found
  locally for about 100 tokens. Across 288 live sessions on 48 change requests
  that cost 10% less (95% interval 4 to 17) with 16% fewer tool calls and the
  same pass rate. Short requests saved 21%, read-only questions 13%, and
  seven-prompt sessions 9%.
- **The MCP server is now opt-in, with `--mcp`.** Agents ignored it on about
  half of change requests while paying for its definitions, and it saved
  nothing measurable there. On read-only questions it cost 31% less but
  answered less completely.
- **The hook stays silent when a prompt doesn't need it:** on replies, and on
  long reports that already name the code, where even exact hints raised cost
  and lowered the pass rate.

### Fixed

- **`init --agent claude-code` installed nothing that ran.** Neither the skill
  nor its nudge hook fired once in 28 sessions. Hooks now go in
  `.claude/settings.json`, and the pack is gone.

- **Finding fields, enum variants and interface members.** Their lines reached
  neither search nor vectors, so a query for one found nothing. Recall@5 on those
  queries went from 0 to 0.95. The index schema moves to 5, so upgrading
  re-indexes once.
- **`open` returns what's in the file.** For a class or interface it claimed the
  whole range and returned one line.
- **A question naming a symbol still gets a map,** unless it's only that symbol.
- **Call links no longer lose real callees to builtins or real callers to
  tests,** and a guessed caller no longer shows as a real one in `explore`.
- **Sample and example directories rank below the code they copy.** `ParseIntPipe`
  in NestJS came 8th and now comes 1st.
- **Weak matches are labelled honestly** when a question's words only touch the
  repo, and on-topic questions aren't labelled weak on keyword-only builds.
- **Search understands stems and identifier parts:** `send file` finds `sendFile`.
- **Rust methods know their type,** so `Store.open` resolves, and doc comments
  stay attached across a blank line.
- **`install.sh` and `install.ps1` no longer use the GitHub API,** which failed
  after 60 anonymous calls an hour from one address.
- **Model downloads can't collide.** Each process writes its own temporary file,
  and one failing no longer deletes another's finished model.

### Eval

- The CI gate now runs keyword-only. Mock vectors took full weight in ranking, so
  it had been measuring noise.
- Added field and member queries, a medium-tier corpus, graded map order, a
  real-prompt report, and the change-request eval in `eval/agent/change/`.

### Docs

- Replaced the 29% and 17% savings claims. They came from read-only questions
  on the MCP server, and part of that saving was less complete answers.

## v0.4.1 — exact symbols, faster index

### Changed

- **`vexus index` is about five times faster on a real repo.** A first index of
  NestJS (14,806 chunks) took about 15 minutes and now takes 171 s on an 18-core
  machine. Express went from 55 s to 15 s, and from 2.4 GB of memory to 1.4 GB.
  Index size and search quality are unchanged. Three things changed: each text
  now runs through the model alone, where batches were padded to their longest
  member and made the model process 3.5× the tokens that existed; identical
  chunks share one vector, and 16% of NestJS's chunks repeat; and a large
  `vexus index` runs up to four model sessions at once, scaled to your core
  count. `serve` stays on one session, so its memory does not grow.

- **`explore` returns source when a question names one symbol.** That guess is
  nearly certain, so a map only cost the agent an extra call.

### Fixed

- **`open` no longer returns a test file for a dotted name.** v0.4.0 resolved
  `res.sendFile` to the module for `test/res.sendFile.js`, which cost 15,000
  characters of tests for one function.
- **A chunk's vector no longer depends on what it was embedded beside.** Batches
  moved a text's vector (cosine as low as 0.992 against the same text alone), so
  the same code could rank differently after a reindex. Overall MRR on the real
  eval rose from 0.783 to 0.786. Recall is unchanged.

## v0.4.0 — explore returns a map

Live Claude Code sessions showed `explore` costing up to 3.6× what plain
Read/Grep/Glob did on real repos, on the same day the synthetic benchmark said
37× cheaper. The cause was the design: it returned source for every guess, so
an agent paid full price before it could reject one. `explore` now returns a
ranked map, and the model opens what it wants. Over three rounds and 60 sessions,
vexus costs 29% less than plain tools on NestJS and 17% less on Express.

**This release rebuilds your index** (schema 3 → 4), and **removes MCP tools**.
Re-run `vexus init --agent claude-code` to refresh the steering pack.

### Changed

- **`explore` returns a map, not source:** ranked locations, signatures and call
  links, about 800 tokens by default. Follow it with `open`.
- **Four MCP tools, down from seven.** `search` is gone, since `explore` does its
  job. `callers`, `callees` and `impact` become `trace` with a `direction`.
  Definitions were costing about 2,200 tokens on every session. `vexus search`
  stays on the CLI.
- **Fewer, larger chunks.** Code outside named symbols no longer splits at every
  blank line, which halves chunks on real repos (NestJS 29,131 → 14,806, Express
  3,964 → 754). The preamble penalty moves to 0.5 to match. Index time on large
  repos barely changes.
- **`budget_tokens` means real tokens.** Rendered code runs at about 2.5 chars
  per token, not 4.

### Fixed

- **The Claude Code skill now loads.** `vexus init` wrote it to a nested path
  Claude Code never reads.
- **`open` accepts `Class.method`.** It needed the full module path before.
- **Test code stays off the map,** including Rust's inline tests, unless the
  question asks about tests. It used to arrive through the call graph, and took
  58% of one NestJS result.

### Added

- **`eval/agent/compare.sh`** runs each question with and without vexus and
  reports tool calls, final context, cost and answer coverage.

### Known costs

- **The mock eval drops:** recall@10 0.597 → 0.561, answer_in_bundle 0.690 →
  0.621, while recall@5 rises 0.279 → 0.300. Keyword-only builds may notice. The
  real embedder improves: recall@10 0.964 → 0.982, bundle_clean 0.25 → 1.0.

## v0.3.0 — retrieval quality, honest edges, half the index

`explore` used to rank a test function above the production symbol it tests
whenever both matched a query, and there was no eval case capable of
noticing. This release fixes the ranking, builds the ground truth that
proves it, and takes several other things off the "known but unmeasured"
list.

**This release rebuilds your index** (schema 2 → 3, see *Storage*). Run
`vexus index` once after upgrading; `status` will tell you if you forget.

### Retrieval quality

- **Structural ranking priors.** Chunks that are rarely the answer are now
  demoted before the top-N cut, so they no longer decide what `explore`
  expands from: test code ×0.4 (by path convention, or by a `#[cfg(test)]`
  content sniff for Rust's inline test modules, which live on production
  paths), module import preamble ×0.7, and sub-32-token fragments ×0.7. The
  test penalty is suspended entirely when the question is *about* tests, so
  "unit tests for X" still finds them. Coefficients are overridable via
  `VEXUS_PRIOR_*` for tuning, and are backed by a documented sweep rather
  than intuition.

  Measured on the real embedder: `clean@5` 0.3333 → 1.0000,
  `answer_in_bundle` 0.8966 → 1.0000, MRR 0.5719 → 0.7890, nDCG@10 0.5960 →
  0.7191, recall@5 0.8758 → 0.9061.

- **Negative labels in the eval corpora.** Queries can now declare
  `expect_not` — qualnames a correct answer must *not* surface — feeding two
  new metrics: `clean@5` (search) and `bundle_clean` (explore). Every metric
  before this was recall-shaped, so "the right answer is in there, buried
  under four test functions" scored identically to a clean result. The
  corpora gained test code in three shapes (a `tests/` directory, inline
  `#[cfg(test)]` modules on production paths, and `*.test.ts`) plus an
  import-heavy barrel file, and 4 queries that deliberately *seek* tests.

### Call graph

- **The resolver no longer guesses a callee out of a crowd.** A
  receiver-qualified call site (`metrics.push(x)`) extracts as the bare
  method name, so `push` proposed every `push` in the repo and the arity
  tier picked whichever came first — a confidently wrong edge that nothing
  downstream could distinguish from a real one. Cross-file matches now
  require the name to be unambiguous (or the candidate set small); anything
  else stays an honest `[unresolved]` row. Same-file definitions are exempt,
  so a local definition still wins however common the name is elsewhere.
  Edge precision 0.8943 → 0.9091 with **recall unchanged** — every discarded
  match was wrong.

- **Elixir def heads no longer emit self-edges.** `def total(items, tax) do`
  parses as a call containing another call — the def head — so every Elixir
  function carried an edge to itself, indistinguishable from real
  single-line recursion. `@moduledoc` leaked the same way. Edge precision
  0.8871 → 0.8943.

- **Duplicate resolved rows collapse in `callees`.** A parent calling the
  same callee from four sites rendered four byte-identical rows (`EdgeHit`
  carries no call-site position). They now render once with `×4`; headers
  still report the raw call-site count.

### Storage

- **`embed_cache` is gone — indexes are roughly half the size.** Every
  embedding was stored twice: in `vec_chunks` (what KNN searches) and again
  in a content-hash-keyed cache read only when re-embedding. On this repo's
  own index: **18.96 MB → 8.80 MB**. The cost is re-embedding content that
  churns away and comes back; the cache charged every index a third of its
  size for that case.

- **Schema 2 → 3.** Writers rebuild, readers say so. As always, the index is
  a cache with no migration path, on purpose.

### Staying current

- **vexus now tells you when it is out of date.** A stale install is
  invisible — it keeps working, minus whatever the newer version fixed. One
  line now appears in `status`, in `serve`'s stderr banner, and after
  `vexus index`. The read path never touches the network (`status` is on an
  agent's hot path, and the banner runs before the MCP handshake): refreshes
  happen off-thread or after indexing, cached for 24h, silent on failure,
  and disabled entirely by `VEXUS_NO_UPDATE_CHECK=1`.

### Agent adoption — measured for the first time

The agent-in-the-loop harness had never produced a number, and the reason
was a bug rather than neglect: `--output-format json` returns only the final
result object in current Claude Code, with no record of tool calls, so every
counter read zero regardless of how the agent behaved. It now reads
`stream-json` and counts `tool_use` blocks.

First real run (2026-08-09, `claude-sonnet-4-5`, pyapp fixture): **5 vexus
calls, 0 Grep/Glob/Read — a 100% vexus share**, each task answered in a
single `explore`/`impact` call. Four questions on a 30-file fixture is not a
broad result, and the README says so, but the steering claim is no longer
unmeasured. The harness also gained model pinning, real session-cost
reporting, and works with a logged-in `claude` CLI (no separate API key).

### Testing and dependencies

- Explore's **Medium tier** (≥2000 chunks — what real repositories hit) is
  now pinned by a generated 800-file fixture; both eval corpora are small
  enough that its parameters had never been exercised.
- tree-sitter 0.26, tree-sitter-rust 0.24, tree-sitter-python 0.25, ureq 3
  (which also removes a duplicate major from the tree).

## v0.2.1 — assignment-defined functions

A dogfood pass over one real OSS repo per supported language found that
JavaScript, TypeScript and Lua were only indexing functions written as
*declarations*. Every function defined as a *value* — the dominant idiom in
both ecosystems — was invisible to search, `callers`, `callees` and
`impact`.

### Indexing

- **JS/TS: `app.use = function use(fn) {}` and friends now index.** Member
  assignment (`app.use = ...`, `Foo.prototype.bar = ...`,
  `exports.parse = ...`), `var f = function () {}` (a `variable_declaration`
  node, distinct from the `lexical_declaration` `const`/`let` produce) and
  object-literal function values (`module.exports = { parse: () => {} }`)
  are all captured, in each case for the arrow, function-expression and
  generator forms. The property is the symbol name, so the resolver's
  existing `.` suffix matching ties `app.use(...)` call sites back to the
  definition. Measured on express: 123 -> 284 symbols and 5702 -> 6014
  resolved edges, with `lib/application.js`'s entire public API (`use`,
  `route`, `engine`, `param`, `set`, ...) going from two indexed symbols to
  all of them. On a modern TS codebase (zod) it is +19% symbols.
- **Lua: `M.helper = function(...)` now indexes**, along with
  `local f = function(...)` and table-constructor fields
  (`M = { helper = function(...) end }`). Lua defines about as many
  functions this way as it does with `function name(...)`: on plenary.nvim
  the split is 400 declared to 427 assigned, so over half the API was
  missing. Measured there: 399 -> 825 symbols, 2743 -> 4270 resolved edges.

### Measurement

- **`vexus-eval perf --real` times the shipped ONNX model.** The harness
  hardcoded the mock embedder, so its numbers described a pipeline with the
  model taken out and could not honestly be quoted — embedding the 500-file
  synthetic corpus takes ~0.26 s mock and ~13.6 s real. The default is
  still mock (CI never downloads a model); `--real` reports and stops
  rather than gating against mock-calibrated budgets, and every
  `bench/history.jsonl` row now carries a `mode` field so the two scales
  cannot be averaged together.
- Retrieval metrics moved with the fix: against the real model, overall
  recall@5 0.8411 -> 0.8593, MRR 0.5826 -> 0.6010, edge precision/recall
  0.8843/0.9386 -> 0.8871/0.9402. Both baselines were re-blessed. The mock
  baseline's `answer_in_bundle` drops 0.48 -> 0.44 purely because mock
  vectors rank at random, so any corpus growth dilutes bundle coverage by
  construction; the real run holds flat at 0.92.

### Fixed

- **A watcher test that failed intermittently under a full-parallel
  `cargo test --workspace`** was one test spawning a real watcher without
  taking `WATCHER_TEST_LOCK`. A second FSEvents stream in the same process
  starves the first badly enough to blow a 20 s poll deadline — which is
  exactly what that lock exists to prevent. `vexus-watch`'s suite also
  drops from ~28 s to ~10 s.
- Two leftover documentation contradictions from the v0.2.0 merge: the
  README and CONTRIBUTING both still called Intel macOS unsupported a few
  lines after describing the structural build that supports it.

## v0.2.0 — Windows, 18 languages, and small repos that pay their way

The three things that kept vexus off real machines: it did not run on
Windows, it understood three languages, and on a repo of a few dozen
files it cost more tokens than grep. All three are fixed.

### Platforms

- **Windows is supported** (x64 and arm64). The advisory writer lock moved
  from raw `libc::flock` to `std::fs::File::try_lock` — flock(2) on Unix,
  LockFileEx on Windows — replacing a non-unix stub that handed *every*
  process a writer lock, so concurrent `serve` instances raced. Mutual
  exclusion now holds everywhere and its test runs unconditionally. `libc`
  is gone as a dependency. Releases ship `.zip` archives with `vexus.exe`;
  `irm https://raw.githubusercontent.com/faique43/vexus/main/install.ps1 | iex`
  installs to `%LOCALAPPDATA%\vexus\bin` with mandatory SHA256
  verification. CI runs the full suite on `windows-latest`, and a
  `.gitattributes` forces LF checkouts so snapshots and blake3 file hashes
  match across platforms.
- **Intel macOS and glibc < 2.39 are no longer stranded.** A default
  `onnx` cargo feature compiles the embedding runtime out under
  `--no-default-features`, which is what frees those targets from ort's
  prebuilt-binary matrix. Releases ship `-structural` artifacts for
  `x86_64-apple-darwin` and `x86_64-unknown-linux-gnu` (glibc 2.35):
  keyword and call-graph search work fully, semantic search is off, and
  both the startup line and `status` say so. `install.sh` detects pre-2.39
  glibc — it used to install a binary that failed at exec — and Intel
  macOS is no longer a hard error. A CI job keeps the no-ONNX build
  compiling. **musl/Alpine remains unsupported**: compiling ort out is not
  enough there, because `sqlite-vec`'s C source needs the BSD-only
  `u_int8_t` family of typedefs that musl doesn't provide. `install.sh`
  now says so instead of downloading an artifact that doesn't exist.
- **Every release artifact is smoke-tested before packaging**: the built
  binary runs `--version`, indexes a three-file fixture, and must report
  its symbols. Nothing previously executed a release binary, so one that
  linked but crashed at ONNX load would have shipped.
- The watcher canonicalizes its root through `dunce`, so Windows
  `ReadDirectoryChangesW` events (plain `C:\...`) match the watched root
  instead of failing `strip_prefix` against a `\\?\`-prefixed path.

### Languages: 3 → 18

**JavaScript/JSX, Go, Java, C, C++, C#, Kotlin, Swift, Ruby, PHP, Scala,
Elixir, Dart, Lua and Bash** join Python, TypeScript/TSX and Rust. Each is
a grammar dependency, two `.scm` query files and a registry entry — still
no parser code. Notable per-language behavior:

- Go receiver methods index as methods with receiver-free arity; Java
  captures constructors and records; C captures prototypes and typedefs
  (`#define` is a known gap). Plain JS gets its own grammar rather than
  riding TypeScript's, which diverges on legacy and Flow-annotated files.
- C++ namespaces index as modules and out-of-class `Type::method`
  definitions keep their qualified name. C# covers both namespace forms;
  properties are deliberately not symbols. Kotlin objects and enum classes
  index as classes. Swift extensions nest members under the extended
  type's name, and Swift symbols carry no arity (its grammar has no
  parameter-list node), so those edges resolve by name only.
- Ruby captures modules, `def self.x` singletons, and methods with
  optional parameters. PHP exercises the new `\` namespace separator end
  to end. Scala objects index as classes. Elixir's `def`/`defp`/`defmodule`
  are ordinary call nodes discriminated by query predicates; a def's own
  head parses as a call, so every Elixir function currently carries a
  self-edge.
- Dart, Lua (`M.f`/`M:m` names resolve by suffix) and Bash (functions
  only; commands become potential callees) round out the set.

Supporting work: the symbol extractor learned `@def.module` and
`@def.method` captures, the resolver learned PHP's `\` separator, the
chunker learned `--` comments, and tree-sitter moved to 0.25 (C# and Swift
ship ABI-15 parsers that 0.24 refuses to load). Binary size grew ~27 MB
unstripped for all fifteen grammars; release binaries are stripped.

### Small repos

Three retrieval changes, all no-ops at 2,000+ chunks — the scale the
original constants were tuned for:

- **A KNN distance floor.** sqlite-vec's `k = 50` returns the 50 nearest
  chunks regardless of distance, so on a corpus smaller than that, every
  query ranked the entire repo. Candidates above the embedder's L2 floor
  (jina-code-v2: 1.1; `VEXUS_KNN_FLOOR` overrides, `0` disables) no longer
  fuse into results — unless nothing else matched, in which case they come
  back explicitly labeled.
- **Honest weak matches.** With no keyword hit and nothing under the floor,
  `explore` and `search` now say so and point at grep, and `explore` skips
  graph expansion rather than fanning out from a wrong guess. Previously
  `explore` could never answer "no" on a non-empty repo.
- **Corpus-tier limits.** Below 200 chunks `explore` uses 8 entries / 6
  expanded symbols / 12 neighbors / 4,000-token default budget; 200–1,999
  chunks gets 8/6/16/4,000. Real-model token cost on the small benchmark
  corpora fell 35–40% on the worst questions while every real-model
  retrieval metric improved (answer-in-bundle +0.06, recall@10 +0.05).

### First run

- **Cold `vexus serve` no longer loads the embedding model twice.** The
  startup index build and the writer thread each used to construct their
  own ORT session from the ~160 MB file.
- The model download reports progress every ~10% instead of going silent
  for minutes, and a first-ever embedding pass narrates regardless of size
  — previously a small repo's first index, the one that also pays for the
  download, was the quietest.
- The Claude Code pack's grep nudge is now `vexus hook nudge-grep` instead
  of a bash script, so the pack works identically on Windows. Re-run
  `vexus init --agent claude-code --force` to migrate; `nudge-grep.sh`
  ships one more release as a shim.

## v0.1.4 — index every const function form, budget and de-noise the graph tools

Dogfooding on a large TypeScript repo surfaced three defects, all fixed:

- **Symbols**: `const f = function ...` and `const g = async function* ...`
  now index like arrow consts do (they are distinct tree-sitter node types
  the query didn't match), and `function*` declarations are captured too.
  Previously these symbols didn't exist, so `callers`/`callees`/`impact`
  answered "no symbol found" for them.
- **`impact`** takes `budget_tokens` (default 4000, `budget` alias) like
  every other tool. Its 500-row cap bounds rows, not bytes — one hot symbol
  returned ~100k chars and blew the MCP client's token limit. The
  `affected: N symbols across M files` summary is always rendered and is
  computed over the full result set, so truncation costs detail, never the
  headline numbers.
- **`callers`/`callees`** collapse duplicate unresolved names at the same
  depth into one row with a ×count (a React hook's callees were 18 rows of
  duplicated builtins), and synthetic unresolved rows no longer render a
  meaningless `(:0)` location.

## v0.1.3 — tolerate the param names agents actually send

The first real Claude Code session called `explore` with `{"query": ...}` —
the reflex trained by `search`'s own param name — got a raw
`missing field 'question'` error, and fell back to grep for the rest of the
session. One guessable mistake should not kill the tool.

- Every MCP tool now accepts the predictable wrong param spellings as
  deserialize-only aliases: `explore` takes `query`/`q` for `question`,
  `search` takes `question`/`q` for `query`, `open` takes `symbol`/`path`
  for `target`, `callers`/`callees`/`impact` take `target`/`name` for
  `symbol`, and every `budget_tokens` accepts `budget`. The published JSON
  schema is unchanged — one canonical field per param.
- The Claude Code steering pack's SKILL.md now states the param names per
  tool. Re-run `vexus init --agent claude-code --force` in already-set-up
  repos to pick that up.

## v0.1.2 — make the first run legible

The first real-world install surfaced every first-run rough edge at once: the
embedding phase after `vexus index`'s structural summary printed nothing for
minutes and read as a hang, `vexus serve` run by hand blocked silently, and
nothing actually registered the MCP server. All fixed:

- `vexus init --agent claude-code` now registers the MCP server in
  `.mcp.json`: creates the file, or merges into an existing one without
  touching other servers or reordering keys. An identical entry is skipped, a
  customized `vexus` entry is kept unless `--force`, and malformed JSON is
  left alone (the snippet is printed instead).
- `vexus index` reports embedding progress on large backlogs — an upfront
  count plus `embedded X/N chunks` lines — and says it is safe to interrupt
  (it resumes from where it stopped). The watcher's small incremental updates
  stay silent.
- `vexus serve` prints a startup banner on stderr explaining it is a stdio
  MCP server normally launched by an agent via `.mcp.json`, not by hand.
- The model download line now includes a size hint (~160 MB, one-time).
- `-v` is accepted alongside `-V`/`--version`.
- `install.sh`'s next steps no longer suggest running `vexus serve` manually
  and warn that the first index downloads the model and can take minutes.

Also picks up dependency bumps: notify 6→8, tokenizers 0.23, actions/cache 6.

## v0.1.1 — document the real Linux floor, unpin a deprecated runner

The Linux binaries require **glibc 2.39**, so they do not start on Ubuntu
22.04, Debian 12, RHEL 9 or Amazon Linux 2023. v0.1.0 shipped without saying
so; the docs now state it up front.

This floor is not a packaging choice. The prebuilt ONNX Runtime that `ort`
downloads is compiled against glibc 2.38 and references `__isoc23_strtol`, so
building on an older image fails at link time rather than producing a more
portable binary. Ubuntu 24.04 is the oldest image that links. Lowering the
floor means building ONNX Runtime from source or switching backends, and
`cargo install` hits the same wall.

- README, CONTRIBUTING and the limitations section state the glibc floor and
  why building from source does not work around it.
- The release workflow fails if the required glibc drifts above 2.39, so a
  newer runner image cannot raise it unnoticed.
- The Apple Silicon build moved off the deprecated `macos-14` image. A retired
  runner does not fail, it stays queued until the run times out.

No code changes. macOS users are unaffected.

## v0.1.0 — first release

Local code intelligence for coding agents: a semantic + structural index of a
repository, served over MCP.

- **Index.** tree-sitter parsing for Python, TypeScript/TSX and Rust into
  symbols, call and import edges, and doc-comment-aware chunks; local ONNX
  embeddings (jina-code-v2, downloaded and checksum-verified on first run);
  SQLite storage with sqlite-vec and FTS5.
- **Serve.** `vexus serve` speaks MCP over stdio with seven tools —
  `explore`, `search`, `open`, `callers`, `callees`, `impact`, `status` —
  returning token-budgeted verbatim source. Hybrid retrieval fuses vector and
  keyword results; `explore` expands one hop through the graph.
- **Freshness.** A debounced file watcher and a startup reconcile keep the
  index current; every tool response reports when the index is not fresh.
  Concurrent servers coordinate through an advisory lock.
- **Steering.** `vexus init` installs packs for Claude Code, Cursor, or any
  agent reading `AGENTS.md`.
- **Measurement.** Retrieval metrics gated in CI against hand-labelled
  corpora, performance budgets, and a token-cost benchmark versus grep.

Apple Silicon macOS and Linux (x64, arm64, glibc 2.39+) in this release.
Windows needs a non-`flock` writer lock; Intel macOS needs an ONNX Runtime
build that the embedding backend does not ship. See the README's limitations.
