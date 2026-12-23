//! `vexus-eval`: retrieval-metric runner over the hand-authored fixture
//! corpora under `eval/`. Indexes each corpus into a fresh
//! temp-directory index, runs every applicable query through the same code
//! paths the MCP tools use, computes `recall@5`/`recall@10`/`mrr`/`ndcg@10`/
//! `answer_in_bundle`/`map_ndcg@10`/`edge_precision`/`edge_recall` (see
//! `metrics.rs` for the exact formulas and `corpus.rs` for how each is fed),
//! prints a table, and writes `eval/last-run.json`.
//!
//! Two modes: keyword-only by default (no vectors at all, so the numbers come
//! from the index's own structure and text), and `--real`, which adds the
//! ONNX model. CI's ratchet is the keyword-only one.

mod corpus;
mod history;
mod metrics;
mod padding;
mod perf;
mod prompts;
mod queries;
mod tokenbench;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{ensure, Context, Result};
use clap::{Parser, Subcommand};
use serde::{Deserialize, Serialize};
use vexus_embed::Embedder;

#[derive(Parser)]
#[command(
    name = "vexus-eval",
    about = "Retrieval-metric runner over eval/ fixture corpora"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Index each corpus, run every applicable query, compute metrics, print
    /// a table, and write eval/last-run.json.
    Run {
        /// Add the real ONNX embedder (requires a model already downloaded
        /// under ~/.vexus/models — run `vexus index` once against any repo
        /// first to fetch it) instead of scoring keyword-only.
        #[arg(long)]
        real: bool,
        /// Only evaluate this one corpus (a directory name under
        /// eval/corpora/), instead of every corpus found there.
        #[arg(long)]
        corpus: Option<String>,
    },
    /// Compare a fresh run against the committed baseline
    /// (eval/baseline-mock.json, or eval/baseline-real.json with --real);
    /// exit 1 if any metric dropped more than 0.02 absolute against it.
    Check {
        /// Compare a --real run against eval/baseline-real.json instead of
        /// the keyword-only run against eval/baseline-mock.json. Never used
        /// by CI (real requires a downloaded model) — for local/nightly
        /// pre-release checks only.
        #[arg(long)]
        real: bool,
    },
    /// Overwrite the committed baseline with a fresh run's metrics.
    Bless {
        /// Bless eval/baseline-real.json from a --real run instead of
        /// eval/baseline-mock.json from a keyword-only run.
        #[arg(long)]
        real: bool,
    },
    /// Time indexing/incremental-update/reconcile/search/explore against a
    /// deterministic synthetic 500-file corpus, print a table, append
    /// bench/history.jsonl, and compare against bench/budgets.json.
    Perf {
        /// Exit 1 if any budget is exceeded (otherwise perf always exits 0
        /// locally — a budget violation is printed either way). CI's perf
        /// job never passes this (it's advisory, continue-on-error: true).
        #[arg(long)]
        enforce: bool,
        /// Time the real ONNX model instead of the mock embedder. The
        /// mock never embeds anything, so a default run's embed/search
        /// numbers describe a pipeline with the model taken out — use
        /// this for any figure quoted as vexus's performance.
        #[arg(long)]
        real: bool,
    },
    /// Run the real-prompt set (eval/queries/prompts.yaml) through
    /// `Store::locate` and print how often the right file is near the top.
    /// Advisory: there's no baseline and it never exits 1 on a score.
    Prompts {
        /// Add the real ONNX embedder instead of running keyword-only.
        #[arg(long)]
        real: bool,
    },
    /// Score the prompt hook's ranking on real commits from public repos,
    /// built beforehand by eval/history/build.py. Advisory, never gated.
    History {
        /// `dev` for tuning, `test` for confirming, or `all`.
        #[arg(long, default_value = "dev")]
        split: String,
        /// Score keyword search alone, as a build without the model would.
        #[arg(long)]
        keyword: bool,
        /// Name this run, to compare a later one with.
        #[arg(long, default_value = "last")]
        tag: String,
        /// An earlier run's tag to compare with.
        #[arg(long)]
        baseline: Option<String>,
    },
    /// Measure how many tokens answering each `eval/token-bench/tasks.yaml`
    /// question costs with grep+read versus with vexus, and regenerate
    /// docs/BENCHMARKS.md from the result.
    TokenBench {
        /// Use the real ONNX embedder instead of the mock one. The grep side
        /// is unaffected; only vexus's retrieval quality (and so how much it
        /// needs to return) changes.
        #[arg(long)]
        real: bool,
    },
}

/// The full `eval/last-run.json` shape: metrics per corpus, plus "overall"
/// pooled across every corpus evaluated this run (see `metrics.rs`'s
/// aggregation note — pooled, not a mean of the per-corpus figures).
/// `per_corpus` is a `BTreeMap` so both the printed table and the JSON's key
/// order are stable (alphabetical), not insertion-order-dependent.
#[derive(Debug, Serialize, Deserialize)]
struct Report {
    mode: String,
    per_corpus: BTreeMap<String, metrics::MetricSet>,
    overall: metrics::MetricSet,
    /// `pending: true` queries per corpus, plus "overall". `diff_reports`
    /// never reads this, which is what keeps them from failing the gate.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pending: BTreeMap<String, metrics::PendingSet>,
}

/// `crates/vexus-eval` -> repo root's `eval/` — resolved from the crate's
/// build-time manifest dir (not the process's current working directory),
/// same as `eval_corpora_validation.rs::eval_root()`, so this works
/// regardless of where `cargo run -p vexus-eval` is invoked from within the
/// workspace.
fn eval_root() -> Result<PathBuf> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../eval")
        .canonicalize()
        .context("eval/ must exist at the repo root")
}

/// The real model for `--real`, otherwise nothing: retrieval then runs
/// keyword-only, the way it does on a machine without the model.
fn scoring_embedder(real: bool) -> Result<Option<Arc<dyn Embedder>>> {
    if real {
        corpus::build_real_embedder().map(Some)
    } else {
        Ok(None)
    }
}

/// The pure computation behind `run`: evaluate every named corpus and pool
/// into a [`Report`] — no printing, no JSON file write. Split out from `run`
/// so the determinism test below can call this twice and diff the result
/// without ever touching `eval/last-run.json`.
fn compute_report(
    embedder: Option<&Arc<dyn Embedder>>,
    root: &Path,
    names: &[String],
) -> Result<Report> {
    ensure!(!names.is_empty(), "no corpora to evaluate");
    let mode = if embedder.is_some() {
        "real"
    } else {
        "keyword"
    };

    let mut per_corpus_scores: BTreeMap<String, corpus::CorpusScores> = BTreeMap::new();
    for name in names {
        eprintln!("vexus-eval: indexing + scoring corpus {name}...");
        let scores = corpus::eval_corpus(root, name, embedder)?;
        per_corpus_scores.insert(name.clone(), scores);
    }

    let pool = |part: fn(&corpus::CorpusScores) -> corpus::CorpusAccum| {
        per_corpus_scores
            .values()
            .map(part)
            .fold(corpus::CorpusAccum::default(), corpus::CorpusAccum::combine)
    };
    let overall_accum = pool(|s| s.gated);

    let per_corpus = per_corpus_scores
        .iter()
        .map(|(name, scores)| (name.clone(), scores.gated.metrics()))
        .collect();

    let mut pending: BTreeMap<String, metrics::PendingSet> = per_corpus_scores
        .iter()
        .map(|(name, scores)| (name.clone(), scores.pending.pending()))
        .collect();
    pending.insert("overall".to_string(), pool(|s| s.pending).pending());
    pending.retain(|_, set| set.search_queries + set.explore_queries > 0);

    Ok(Report {
        mode: mode.to_string(),
        per_corpus,
        overall: overall_accum.metrics(),
        pending,
    })
}

/// [`compute_report`] plus the Medium-tier scope, which is what a command
/// reports. It's kept apart because it re-indexes a padded corpus, and it stays
/// out of "overall", which already counts these queries once.
fn full_report(
    embedder: Option<&Arc<dyn Embedder>>,
    root: &Path,
    names: &[String],
) -> Result<Report> {
    let mut report = compute_report(embedder, root, names)?;
    if names.iter().any(|name| name == corpus::MEDIUM_CORPUS) {
        let scope = format!("{}@medium", corpus::MEDIUM_CORPUS);
        eprintln!("vexus-eval: indexing + scoring {scope}...");
        let scores = corpus::eval_corpus_at_medium(root, corpus::MEDIUM_CORPUS, embedder)?;
        report.per_corpus.insert(scope, scores.gated.metrics());
    }
    Ok(report)
}

fn print_table(report: &Report) {
    println!("mode: {}\n", report.mode);
    for (name, m) in &report.per_corpus {
        print_metric_set(name, m);
        println!();
    }
    print_metric_set("overall", &report.overall);
    println!();
    print_pending(report);
}

/// Queries waiting on a known fix. Low numbers here are the expected state.
fn print_pending(report: &Report) {
    if report.pending.is_empty() {
        return;
    }
    println!("pending, scored but never gated:");
    for (scope, p) in &report.pending {
        println!(
            "  {scope:<10} search {:>2}  recall@5 {:.4}  recall@10 {:.4}  mrr {:.4}  \
             explore {:>2}  answer_in_bundle {:.4}",
            p.search_queries,
            p.recall_at_5,
            p.recall_at_10,
            p.mrr,
            p.explore_queries,
            p.answer_in_bundle
        );
    }
    println!();
}

fn print_metric_set(label: &str, m: &metrics::MetricSet) {
    println!("{label}:");
    println!("  recall@5          {:.4}", m.recall_at_5);
    println!("  recall@10         {:.4}", m.recall_at_10);
    println!("  mrr               {:.4}", m.mrr);
    println!("  ndcg@10           {:.4}", m.ndcg_at_10);
    println!("  clean@5           {:.4}", m.clean_at_5);
    println!("  answer_in_bundle  {:.4}", m.answer_in_bundle);
    println!("  map_ndcg@10       {:.4}", m.map_ndcg_at_10);
    println!("  bundle_clean      {:.4}", m.bundle_clean);
    println!("  edge_precision    {:.4}", m.edge_precision);
    println!("  edge_recall       {:.4}", m.edge_recall);
}

fn run(real: bool, only_corpus: Option<String>) -> Result<()> {
    let embedder = scoring_embedder(real)?;

    let root = eval_root()?;
    let names = match only_corpus {
        Some(name) => vec![name],
        None => corpus::discover_corpora(&root)?,
    };

    let report = full_report(embedder.as_ref(), &root, &names)?;
    print_table(&report);

    let out_path = root.join("last-run.json");
    let mut json = serde_json::to_string_pretty(&report).context("serialize report")?;
    json.push('\n');
    std::fs::write(&out_path, json).with_context(|| format!("write {}", out_path.display()))?;
    eprintln!("vexus-eval: wrote {}", out_path.display());

    Ok(())
}

/// The ratchet rule: ANY metric dropping more than 0.02 absolute fails
/// the gate. Strict `>` (not `>=`) — a drop of exactly 0.02
/// passes.
const REGRESSION_THRESHOLD: f64 = 0.02;

/// Floating-point tolerance around [`REGRESSION_THRESHOLD`] so a drop that's
/// meant to land exactly on the boundary (e.g. two values that are each
/// already rounded to 4 decimal places by [`metrics::round4`]) isn't
/// mis-classified by binary-float representation noise a few ULPs either
/// side of the mathematical `0.02`.
const REGRESSION_EPSILON: f64 = 1e-9;

/// One named metric's baseline vs. current value — `label` is
/// `"{scope}.{metric}"`, e.g. `"pyapp.recall@5"` or `"overall.mrr"`, which
/// is what `check`'s printed regression/improvement list names.
#[derive(Debug, Clone, PartialEq)]
struct MetricDelta {
    label: String,
    baseline: f64,
    current: f64,
}

impl MetricDelta {
    /// `current - baseline`: negative is a drop, positive is an improvement.
    fn delta(&self) -> f64 {
        self.current - self.baseline
    }
}

/// The 10 named metrics paired up
/// between `base` and `cur` for one scope (a corpus name, or "overall").
fn metric_pairs(
    base: &metrics::MetricSet,
    cur: &metrics::MetricSet,
) -> [(&'static str, f64, f64); 10] {
    [
        ("recall@5", base.recall_at_5, cur.recall_at_5),
        ("recall@10", base.recall_at_10, cur.recall_at_10),
        ("mrr", base.mrr, cur.mrr),
        ("ndcg@10", base.ndcg_at_10, cur.ndcg_at_10),
        ("clean@5", base.clean_at_5, cur.clean_at_5),
        (
            "answer_in_bundle",
            base.answer_in_bundle,
            cur.answer_in_bundle,
        ),
        ("map_ndcg@10", base.map_ndcg_at_10, cur.map_ndcg_at_10),
        ("bundle_clean", base.bundle_clean, cur.bundle_clean),
        ("edge_precision", base.edge_precision, cur.edge_precision),
        ("edge_recall", base.edge_recall, cur.edge_recall),
    ]
}

/// Compares every named metric (per matching corpus, plus "overall")
/// between `baseline` and `current`, returning `(regressions,
/// improvements)`:
/// - a regression is any metric whose value dropped by strictly more than
///   [`REGRESSION_THRESHOLD`] absolute (the binding ratchet rule).
/// - an improvement is any metric that went up at all (no threshold — the
///   binding only says "improvements print but don't fail").
///
/// A corpus present in only one of the two reports is skipped entirely for
/// that scope (comparing a corpus against nothing has no well-defined
/// "drop") — this never happens for CI's own `check` invocation (no
/// `--corpus` filter, so both sides always cover every corpus
/// `discover_corpora` finds), but guards a hand-built `Report` in a test, or
/// a future corpus addition mid-development, from panicking or silently
/// mis-scoring.
fn diff_reports(baseline: &Report, current: &Report) -> (Vec<MetricDelta>, Vec<MetricDelta>) {
    let mut regressions = Vec::new();
    let mut improvements = Vec::new();

    let mut scopes: Vec<(&str, &metrics::MetricSet, &metrics::MetricSet)> = baseline
        .per_corpus
        .iter()
        .filter_map(|(name, base)| {
            current
                .per_corpus
                .get(name)
                .map(|cur| (name.as_str(), base, cur))
        })
        .collect();
    scopes.push(("overall", &baseline.overall, &current.overall));

    for (scope, base, cur) in scopes {
        for (metric, base_val, cur_val) in metric_pairs(base, cur) {
            let delta = MetricDelta {
                label: format!("{scope}.{metric}"),
                baseline: base_val,
                current: cur_val,
            };
            let d = delta.delta();
            if d < -(REGRESSION_THRESHOLD + REGRESSION_EPSILON) {
                regressions.push(delta);
            } else if d > REGRESSION_EPSILON {
                improvements.push(delta);
            }
        }
    }
    (regressions, improvements)
}

/// Scopes in `current` that `diff_reports` has nothing to compare against.
fn scopes_without_baseline<'a>(
    baseline: &Report,
    current: &'a Report,
) -> Vec<(&'a str, &'a metrics::MetricSet)> {
    current
        .per_corpus
        .iter()
        .filter(|(name, _)| !baseline.per_corpus.contains_key(*name))
        .map(|(name, set)| (name.as_str(), set))
        .collect()
}

/// `eval/baseline-mock.json`, or `eval/baseline-real.json` when `real`.
fn baseline_path(eval_root: &Path, real: bool) -> PathBuf {
    eval_root.join(if real {
        "baseline-real.json"
    } else {
        "baseline-mock.json"
    })
}

/// Loads a previously-`bless`ed baseline [`Report`]. A missing file gets its
/// own clear message (the binding "missing baseline → exit 1 telling user
/// to bless" rule) instead of a generic I/O error; any other failure
/// (unreadable permissions, corrupt JSON) keeps its own `Context`-wrapped
/// message instead, since re-`bless`ing over a permissions error or a
/// genuinely corrupt file wouldn't actually fix that problem.
fn load_baseline(path: &Path, real: bool) -> Result<Report> {
    let raw = match std::fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let flag = if real { " --real" } else { "" };
            anyhow::bail!(
                "no baseline at {} — run `cargo run -p vexus-eval -- bless{flag}` first, then commit it",
                path.display()
            );
        }
        Err(e) => return Err(e).with_context(|| format!("read {}", path.display())),
    };
    serde_json::from_str(&raw).with_context(|| format!("parse {}", path.display()))
}

/// Numbers from two modes differ by far more than any regression threshold,
/// so comparing them would only ever report nonsense.
fn ensure_same_mode(baseline: &Report, current: &Report) -> Result<()> {
    ensure!(
        baseline.mode == current.mode,
        "baseline is from a {} run but this is a {} run — `bless` it deliberately before comparing",
        baseline.mode,
        current.mode
    );
    Ok(())
}

fn check(real: bool) -> Result<()> {
    let root = eval_root()?;
    let embedder = scoring_embedder(real)?;
    let names = corpus::discover_corpora(&root)?;
    let current = full_report(embedder.as_ref(), &root, &names)?;

    let baseline_file = baseline_path(&root, real);
    let baseline = load_baseline(&baseline_file, real)?;
    ensure_same_mode(&baseline, &current)?;

    let (regressions, improvements) = diff_reports(&baseline, &current);

    let ungated = scopes_without_baseline(&baseline, &current);
    if !ungated.is_empty() {
        println!("scored but not gated, no baseline yet:");
        for (scope, set) in ungated {
            print_metric_set(scope, set);
        }
        println!();
    }

    if !improvements.is_empty() {
        println!("improvements:");
        for m in &improvements {
            println!(
                "  {:<28} {:.4} -> {:.4}  (+{:.4})",
                m.label,
                m.baseline,
                m.current,
                m.delta()
            );
        }
        println!();
    }

    print_pending(&current);

    if regressions.is_empty() {
        println!(
            "eval-gate: PASS — no metric dropped more than {REGRESSION_THRESHOLD:.2} absolute against {}",
            baseline_file.display()
        );
        Ok(())
    } else {
        println!("regressions (> {REGRESSION_THRESHOLD:.2} absolute drop):");
        for m in &regressions {
            println!(
                "  {:<28} {:.4} -> {:.4}  ({:.4})",
                m.label,
                m.baseline,
                m.current,
                m.delta()
            );
        }
        anyhow::bail!(
            "eval-gate: FAIL — {} metric(s) regressed against {}",
            regressions.len(),
            baseline_file.display()
        );
    }
}

fn bless(real: bool) -> Result<()> {
    let root = eval_root()?;
    let embedder = scoring_embedder(real)?;
    let names = corpus::discover_corpora(&root)?;
    let report = full_report(embedder.as_ref(), &root, &names)?;
    print_table(&report);

    let path = baseline_path(&root, real);
    let mut json = serde_json::to_string_pretty(&report).context("serialize baseline")?;
    json.push('\n');
    std::fs::write(&path, &json).with_context(|| format!("write {}", path.display()))?;
    eprintln!("vexus-eval: wrote baseline {}", path.display());
    Ok(())
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Run { real, corpus } => run(real, corpus),
        Cmd::Check { real } => check(real),
        Cmd::Bless { real } => bless(real),
        Cmd::Perf { enforce, real } => perf::run(enforce, real),
        Cmd::Prompts { real } => prompts_report(real),
        Cmd::History {
            split,
            keyword,
            tag,
            baseline,
        } => history::run(&split, keyword, &tag, baseline.as_deref()),
        Cmd::TokenBench { real } => token_bench(real),
    }
}

fn prompts_report(real: bool) -> Result<()> {
    let embedder = scoring_embedder(real)?;
    let report = prompts::score_prompts(&eval_root()?, embedder.as_ref())?;
    prompts::print_report(if real { "real" } else { "keyword" }, &report);
    Ok(())
}

/// Run the token-efficiency benchmark and rewrite docs/BENCHMARKS.md. The
/// doc is committed (unlike eval/last-run.json) because it's the public
/// claim — a reader should be able to see the number and the method that
/// produced it without running anything.
fn token_bench(real: bool) -> Result<()> {
    let root = eval_root()?;
    let embedder: Arc<dyn Embedder> = if real {
        corpus::build_real_embedder()?
    } else {
        Arc::new(vexus_embed::MockEmbedder)
    };
    let results = tokenbench::run(&root, embedder.clone(), real)?;
    let scaling = tokenbench::run_scaling(embedder)?;

    for r in &results {
        let ratio = match r.ratio() {
            Some(x) => format!("{x:.1}x"),
            None => "-".to_string(),
        };
        println!(
            "  {:<8} grep {:>7}  vexus {:>6}  {:>6}   {}",
            r.corpus, r.grep_tokens, r.vexus_tokens, ratio, r.task
        );
    }

    let doc = root
        .parent()
        .context("eval/ has no parent directory")?
        .join("docs")
        .join("BENCHMARKS.md");
    for p in &scaling {
        println!(
            "  scaling {:>4} files  grep {:>7}  vexus {:>6}",
            p.files, p.grep_tokens, p.vexus_tokens
        );
    }

    std::fs::write(&doc, tokenbench::render_markdown(&results, &scaling, real))
        .with_context(|| format!("write {}", doc.display()))?;
    eprintln!("vexus-eval: wrote {}", doc.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The binding determinism requirement: running the whole keyword-only
    /// pipeline twice, in-process, over every real corpus must produce
    /// byte-identical JSON — no reliance on wall-clock time, random seeds,
    /// or HashMap iteration order leaking into the result.
    #[test]
    fn keyword_mode_report_is_identical_across_two_independent_runs() {
        let root = eval_root().unwrap();
        let names = corpus::discover_corpora(&root).unwrap();
        assert!(
            names.len() >= 2,
            "expected >= 2 real corpora, got {names:?}"
        );

        let first = compute_report(None, &root, &names).unwrap();
        let second = compute_report(None, &root, &names).unwrap();

        let first_json = serde_json::to_string_pretty(&first).unwrap();
        let second_json = serde_json::to_string_pretty(&second).unwrap();
        assert_eq!(
            first_json, second_json,
            "keyword-mode metrics must be identical across independent runs"
        );

        // A quick sanity check on the shape itself, so a future regression
        // that made every metric trivially 0 (e.g. an empty query set) would
        // still fail this test even though "0 == 0" is technically stable.
        assert_eq!(first.mode, "keyword");
        assert!(first.overall.recall_at_10 > 0.0, "{:?}", first.overall);
    }

    #[test]
    fn compute_report_errors_on_an_empty_corpus_list() {
        let root = eval_root().unwrap();
        let err = compute_report(None, &root, &[]).unwrap_err();
        assert!(format!("{err:#}").contains("no corpora"));
    }

    // ---- ratchet gate: diff_reports / load_baseline -----------------------

    fn metric_set(v: f64) -> metrics::MetricSet {
        metrics::MetricSet {
            recall_at_5: v,
            recall_at_10: v,
            mrr: v,
            ndcg_at_10: v,
            clean_at_5: v,
            answer_in_bundle: v,
            map_ndcg_at_10: v,
            bundle_clean: v,
            edge_precision: v,
            edge_recall: v,
        }
    }

    fn report_with(
        per_corpus: &[(&str, metrics::MetricSet)],
        overall: metrics::MetricSet,
    ) -> Report {
        Report {
            mode: "mock".to_string(),
            per_corpus: per_corpus
                .iter()
                .map(|(n, m)| (n.to_string(), *m))
                .collect(),
            overall,
            pending: BTreeMap::new(),
        }
    }

    #[test]
    fn diff_reports_flags_a_drop_over_the_threshold_as_a_regression() {
        // Every one of the 10 metrics drops by 0.03 (> 0.02) in both the
        // corpus scope and "overall" -> 20 regressions total, 0 improvements.
        let baseline = report_with(&[("pyapp", metric_set(0.50))], metric_set(0.50));
        let current = report_with(&[("pyapp", metric_set(0.47))], metric_set(0.47));

        let (regressions, improvements) = diff_reports(&baseline, &current);

        assert!(improvements.is_empty(), "{improvements:?}");
        assert_eq!(regressions.len(), 20, "{regressions:?}");
        assert!(regressions.iter().any(|m| m.label == "pyapp.recall@5"));
        assert!(regressions.iter().any(|m| m.label == "overall.mrr"));
        for m in &regressions {
            assert!((m.delta() + 0.03).abs() < 1e-9, "{m:?}");
        }
    }

    #[test]
    fn diff_reports_a_drop_of_exactly_the_threshold_is_not_a_regression() {
        // Binding is "dropping > 0.02 absolute" — strictly greater, so an
        // exact 0.02 drop must pass.
        let base_ms = metrics::MetricSet {
            recall_at_5: 0.50,
            ..metric_set(0.20)
        };
        let cur_ms = metrics::MetricSet {
            recall_at_5: 0.48,
            ..metric_set(0.20)
        };
        let baseline = report_with(&[("pyapp", base_ms)], base_ms);
        let current = report_with(&[("pyapp", cur_ms)], cur_ms);

        let (regressions, _) = diff_reports(&baseline, &current);
        assert!(
            regressions.is_empty(),
            "{regressions:?} — an exact 0.02 drop must not fail, only strictly > 0.02 does"
        );
    }

    #[test]
    fn diff_reports_a_drop_just_over_the_threshold_is_a_regression() {
        // overall's own MetricSet is passed separately from pyapp's here
        // (unlike the other tests above), specifically so this test can
        // isolate the regression to ONE scope ("pyapp" only, not "overall"
        // too) and assert exactly one named regression comes out.
        let base_ms = metrics::MetricSet {
            recall_at_5: 0.50,
            ..metric_set(0.20)
        };
        let cur_ms = metrics::MetricSet {
            recall_at_5: 0.4799,
            ..metric_set(0.20)
        }; // -0.0201
        let overall = metric_set(0.20); // held identical on both sides
        let baseline = report_with(&[("pyapp", base_ms)], overall);
        let current = report_with(&[("pyapp", cur_ms)], overall);

        let (regressions, _) = diff_reports(&baseline, &current);
        assert_eq!(regressions.len(), 1, "{regressions:?}");
        assert_eq!(regressions[0].label, "pyapp.recall@5");
    }

    #[test]
    fn diff_reports_an_increase_is_an_improvement_not_a_regression() {
        let base_ms = metrics::MetricSet {
            mrr: 0.30,
            ..metric_set(0.20)
        };
        let cur_ms = metrics::MetricSet {
            mrr: 0.40,
            ..metric_set(0.20)
        };
        let baseline = report_with(&[("pyapp", base_ms)], base_ms);
        let current = report_with(&[("pyapp", cur_ms)], cur_ms);

        let (regressions, improvements) = diff_reports(&baseline, &current);
        assert!(regressions.is_empty(), "{regressions:?}");
        assert!(
            improvements
                .iter()
                .any(|m| m.label == "pyapp.mrr" && (m.delta() - 0.10).abs() < 1e-9),
            "{improvements:?}"
        );
    }

    #[test]
    fn diff_reports_skips_a_corpus_present_in_only_one_side() {
        // A corpus dropped from (or added to) the corpus set between bless
        // and check has no well-defined "before/after" for itself and must
        // not be treated as a regression or improvement.
        let baseline = report_with(
            &[
                ("pyapp", metric_set(0.5)),
                ("stale_corpus", metric_set(0.9)),
            ],
            metric_set(0.5),
        );
        let current = report_with(
            &[("pyapp", metric_set(0.5)), ("new_corpus", metric_set(0.1))],
            metric_set(0.5),
        );

        let (regressions, improvements) = diff_reports(&baseline, &current);
        assert!(regressions.is_empty(), "{regressions:?}");
        assert!(improvements.is_empty(), "{improvements:?}");
    }

    #[test]
    fn a_pending_collapse_is_not_a_regression() {
        let pending = |recall_at_5| metrics::PendingSet {
            search_queries: 4,
            recall_at_5,
            recall_at_10: recall_at_5,
            mrr: recall_at_5,
            explore_queries: 1,
            answer_in_bundle: recall_at_5,
        };
        let mut baseline = report_with(&[("pyapp", metric_set(0.5))], metric_set(0.5));
        baseline.pending.insert("pyapp".to_string(), pending(1.0));
        let mut current = report_with(&[("pyapp", metric_set(0.5))], metric_set(0.5));
        current.pending.insert("pyapp".to_string(), pending(0.0));

        let (regressions, improvements) = diff_reports(&baseline, &current);
        assert!(regressions.is_empty(), "{regressions:?}");
        assert!(improvements.is_empty(), "{improvements:?}");
    }

    #[test]
    fn a_baseline_written_without_pending_rows_still_parses() {
        let report = report_with(&[("pyapp", metric_set(0.3))], metric_set(0.3));
        let json = serde_json::to_string(&report).unwrap();
        assert!(!json.contains("pending"), "{json}");
        let loaded: Report = serde_json::from_str(&json).unwrap();
        assert!(loaded.pending.is_empty());
    }

    #[test]
    fn a_scope_missing_from_the_baseline_is_named_as_ungated() {
        let baseline = report_with(&[("pyapp", metric_set(0.5))], metric_set(0.5));
        let current = report_with(
            &[
                ("pyapp", metric_set(0.5)),
                ("polyglot@medium", metric_set(0.4)),
            ],
            metric_set(0.5),
        );
        let ungated = scopes_without_baseline(&baseline, &current);
        assert_eq!(ungated.len(), 1);
        assert_eq!(ungated[0].0, "polyglot@medium");
    }

    #[test]
    fn a_baseline_from_another_mode_is_refused_rather_than_compared() {
        let mut stale = report_with(&[("pyapp", metric_set(0.3))], metric_set(0.3));
        stale.mode = "mock".to_string();
        let mut current = report_with(&[("pyapp", metric_set(0.8))], metric_set(0.8));
        current.mode = "keyword".to_string();

        let err = ensure_same_mode(&stale, &current).unwrap_err();
        assert!(format!("{err:#}").contains("bless"), "{err:#}");
    }

    #[test]
    fn load_baseline_missing_file_names_bless_in_the_error() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("baseline-mock.json");
        let err = load_baseline(&missing, false).unwrap_err();
        let msg = format!("{err:#}");
        assert!(msg.contains("bless"), "{msg}");
        assert!(!msg.contains("--real"), "{msg}");
    }

    #[test]
    fn load_baseline_missing_real_file_names_bless_with_the_real_flag() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("baseline-real.json");
        let err = load_baseline(&missing, true).unwrap_err();
        let msg = format!("{err:#}");
        assert!(msg.contains("bless --real"), "{msg}");
    }

    #[test]
    fn load_baseline_round_trips_through_json() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("baseline-mock.json");
        let report = report_with(&[("pyapp", metric_set(0.3))], metric_set(0.3));
        std::fs::write(&path, serde_json::to_string_pretty(&report).unwrap()).unwrap();

        let loaded = load_baseline(&path, false).unwrap();
        assert_eq!(loaded.overall.mrr, 0.3);
        assert_eq!(loaded.per_corpus["pyapp"].mrr, 0.3);
    }

    #[test]
    fn baseline_path_selects_mock_or_real_filename() {
        let root = Path::new("/tmp/eval");
        assert_eq!(
            baseline_path(root, false),
            Path::new("/tmp/eval/baseline-mock.json")
        );
        assert_eq!(
            baseline_path(root, true),
            Path::new("/tmp/eval/baseline-real.json")
        );
    }
}
