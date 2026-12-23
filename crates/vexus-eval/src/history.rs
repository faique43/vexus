//! Scores the prompt hook's ranking on real commits: the prompt is a commit's
//! message or the issue it closed, and the files it changed are the answer. `eval/history/build.py`
//! picks the tasks and indexes each repo at a commit before all of them.
//!
//! `prompts.yaml` has too few prompts to tell a ranking change from luck.
//! This has hundreds, on repos nobody wrote for the eval, split into `dev` for
//! tuning and `test` for confirming.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use vexus_core::locate::{FileHints, SHOWN_PER_FILE};
use vexus_core::Store;
use vexus_embed::Embedder;

use crate::prompts::{rank_of, EMBEDDED_PROMPT_CHARS, LOCATED_FILES};

#[derive(Debug, Deserialize)]
struct Task {
    repo: String,
    sha: String,
    kind: String,
    split: String,
    prompt: String,
    files: Vec<String>,
    /// The lines of each file the commit changed.
    spans: HashMap<String, Vec<(u32, u32)>>,
}

impl Task {
    /// One commit can be two tasks: its message, and the issue it closed.
    fn id(&self) -> String {
        match self.kind.as_str() {
            "issue" => format!("{}-issue", self.sha),
            _ => self.sha.clone(),
        }
    }
}

/// How one task went.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Outcome {
    /// 0-based, of the first file the commit changed.
    rank: Option<usize>,
    /// Whether a range the hook would show overlaps a changed line.
    on_the_spot: bool,
}

fn on_the_spot(files: &[FileHints], spans: &HashMap<String, Vec<(u32, u32)>>) -> bool {
    files.iter().zip(SHOWN_PER_FILE).any(|(file, shown)| {
        let changed = spans.get(&file.path).map_or(&[][..], Vec::as_slice);
        file.hints.iter().take(shown).any(|hint| {
            changed
                .iter()
                .any(|(start, end)| *start <= hint.end_line && hint.start_line <= *end)
        })
    })
}

#[derive(Debug, Default, Clone)]
struct Tally {
    n: usize,
    top_1: usize,
    shown: usize,
    on_the_spot: usize,
    reciprocal: f64,
}

impl Tally {
    fn record(&mut self, outcome: Outcome) {
        self.n += 1;
        self.on_the_spot += usize::from(outcome.on_the_spot);
        if let Some(rank) = outcome.rank {
            self.top_1 += usize::from(rank < 1);
            self.shown += usize::from(rank < SHOWN_PER_FILE.len());
            self.reciprocal += 1.0 / (rank + 1) as f64;
        }
    }

    /// First, shown and spot as percentages, then MRR.
    fn rates(&self) -> [f64; 4] {
        let n = self.n as f64;
        let percent = |hits: usize| 100.0 * hits as f64 / n;
        [
            percent(self.top_1),
            percent(self.shown),
            percent(self.on_the_spot),
            self.reciprocal / n,
        ]
    }
}

fn work_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("VEXUS_HISTORY_WORK") {
        return Ok(dir.into());
    }
    let home = std::env::var_os("HOME").context("no HOME to find the benchmark in")?;
    Ok(Path::new(&home).join(".cache/vexus-eval/history"))
}

/// Prompt vectors, kept on disk between runs: ranking changes leave them alone,
/// and embedding is nearly all of a run's time.
struct Vectors {
    path: PathBuf,
    known: HashMap<String, Vec<f32>>,
}

impl Vectors {
    fn load(path: PathBuf) -> Self {
        let known = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self { path, known }
    }

    fn fill(&mut self, texts: Vec<String>, embedder: &dyn Embedder) -> Result<()> {
        let missing: Vec<&str> = texts
            .iter()
            .map(String::as_str)
            .filter(|text| !self.known.contains_key(*text))
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        let vectors = embedder.embed(&missing)?;
        for (text, vector) in missing.into_iter().zip(vectors) {
            self.known.insert(text.to_string(), vector);
        }
        std::fs::write(&self.path, serde_json::to_vec(&self.known)?)?;
        Ok(())
    }
}

fn embedded_text(prompt: &str) -> String {
    prompt.chars().take(EMBEDDED_PROMPT_CHARS).collect()
}

/// Every task's outcome, by id, saved so the next run can say which moved.
type Outcomes = BTreeMap<String, Outcome>;

pub fn run(split: &str, keyword: bool, tag: &str, baseline: Option<&str>) -> Result<()> {
    let work = work_dir()?;
    let tasks: Vec<Task> = serde_json::from_slice(
        &std::fs::read(work.join("tasks.json"))
            .context("no tasks: run eval/history/build.py tasks, then index")?,
    )?;
    let tasks: Vec<Task> = tasks
        .into_iter()
        .filter(|t| split == "all" || t.split == split)
        .collect();

    let mut vectors = Vectors::load(work.join("prompt-vectors.json"));
    let mut floor = None;
    if !keyword {
        let embedder = vexus_embed::select::make_embedder_for_backlog(tasks.len() as i64)
            .context("no embedder: pass --keyword to score without one")?;
        floor = vexus_embed::effective_distance_floor(embedder.as_ref());
        vectors.fill(
            tasks.iter().map(|t| embedded_text(&t.prompt)).collect(),
            embedder.as_ref(),
        )?;
    }

    let mut by_repo: BTreeMap<&str, Vec<&Task>> = BTreeMap::new();
    for task in &tasks {
        by_repo.entry(&task.repo).or_default().push(task);
    }
    let outcomes: Mutex<Outcomes> = Mutex::default();
    std::thread::scope(|scope| -> Result<()> {
        let workers: Vec<_> = by_repo
            .iter()
            .map(|(repo, tasks)| {
                let (work, vectors, outcomes) = (&work, &vectors, &outcomes);
                scope.spawn(move || -> Result<()> {
                    let db = work.join("repos").join(repo).join(".vexus/index.db");
                    let store = Store::open_read_only(&db)
                        .with_context(|| format!("{repo} has no index"))?;
                    for task in tasks {
                        let vector = vectors.known.get(&embedded_text(&task.prompt));
                        let vector = vector.filter(|_| !keyword).map(Vec::as_slice);
                        let files = store.locate(&task.prompt, vector, floor, LOCATED_FILES)?;
                        let outcome = Outcome {
                            rank: rank_of(&files, &task.files),
                            on_the_spot: on_the_spot(&files, &task.spans),
                        };
                        outcomes.lock().unwrap().insert(task.id(), outcome);
                    }
                    Ok(())
                })
            })
            .collect();
        for worker in workers {
            worker.join().expect("a scoring thread panicked")?;
        }
        Ok(())
    })?;
    let outcomes = outcomes.into_inner().unwrap();

    let dir = work.join("runs");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(
        dir.join(format!("{tag}.json")),
        serde_json::to_vec(&outcomes)?,
    )?;
    let before: Option<Outcomes> = match baseline {
        Some(tag) => Some(serde_json::from_slice(
            &std::fs::read(dir.join(format!("{tag}.json")))
                .with_context(|| format!("no earlier run tagged {tag}"))?,
        )?),
        None => None,
    };
    print_report(&tasks, &outcomes, before.as_ref());
    Ok(())
}

/// How many tasks a change won and lost.
#[derive(Default)]
struct Changes {
    gained: u32,
    lost: u32,
}

impl Changes {
    fn record(&mut self, now: bool, before: bool) {
        self.gained += u32::from(now && !before);
        self.lost += u32::from(!now && before);
    }
}

fn print_report(tasks: &[Task], outcomes: &Outcomes, before: Option<&Outcomes>) {
    let mut now: BTreeMap<String, Tally> = BTreeMap::new();
    let mut then: BTreeMap<String, Tally> = BTreeMap::new();
    let mut first = Changes::default();
    let mut shown = Changes::default();
    for task in tasks {
        let outcome = outcomes[&task.id()];
        let scopes = [
            format!("  {}", task.repo),
            format!(" {} {}", task.split, task.kind),
            task.split.clone(),
            "~all".to_string(),
        ];
        for scope in &scopes {
            now.entry(scope.clone()).or_default().record(outcome);
        }
        if let Some(old) = before.and_then(|b| b.get(&task.id())) {
            for scope in &scopes {
                then.entry(scope.clone()).or_default().record(*old);
            }
            let within = |o: Outcome, k: usize| o.rank.is_some_and(|rank| rank < k);
            first.record(within(outcome, 1), within(*old, 1));
            let k = SHOWN_PER_FILE.len();
            shown.record(within(outcome, k), within(*old, k));
        }
    }
    // First: the top file is one the commit changed. Shown: any of them is.
    // Spot: a line range shown overlaps a line it changed.
    println!(
        "{:12} {:>4} {:>7} {:>7} {:>7} {:>6}",
        "", "n", "first", "shown", "spot", "MRR"
    );
    for (scope, t) in &now {
        let [first, shown, spot, mrr] = t.rates();
        print!(
            "{scope:12} {:4} {first:6.1}% {shown:6.1}% {spot:6.1}% {mrr:6.3}",
            t.n
        );
        if let Some(b) = then.get(scope).map(Tally::rates) {
            print!(
                "   {:+5.1} {:+5.1} {:+5.1} {:+6.3}",
                first - b[0],
                shown - b[1],
                spot - b[2],
                mrr - b[3]
            );
        }
        println!();
    }
    if before.is_some() {
        for (name, Changes { gained, lost }) in [("first", first), ("shown", shown)] {
            println!(
                "{name}: {gained} gained, {lost} lost, sign test p={:.4}",
                sign_test(gained, lost)
            );
        }
    }
}

/// Two-sided odds of a split at least this uneven if the change did nothing.
fn sign_test(a: u32, b: u32) -> f64 {
    let n = a + b;
    let mut coefficient = 0.5f64.powi(n as i32);
    let mut tail = 0.0;
    for k in 0..=a.min(b) {
        tail += coefficient;
        coefficient *= f64::from(n - k) / f64::from(k + 1);
    }
    (2.0 * tail).min(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use vexus_core::locate::Hint;

    #[test]
    fn a_tally_counts_ranks_from_zero() {
        let mut tally = Tally::default();
        for rank in [Some(0), Some(1), Some(4), None] {
            tally.record(Outcome {
                rank,
                on_the_spot: rank == Some(0),
            });
        }
        let mrr = (1.0 + 0.5 + 0.2) / 4.0;
        assert_eq!(tally.rates(), [25.0, 50.0, 25.0, mrr]);
    }

    #[test]
    fn only_a_shown_range_touching_a_change_is_on_the_spot() {
        let hint = |start_line, end_line| Hint {
            path: "a.py".into(),
            qualname: format!("f{start_line}"),
            sig: None,
            sig_line: start_line,
            start_line,
            end_line,
            named: false,
        };
        let files = [FileHints {
            path: "a.py".into(),
            hints: vec![hint(1, 5), hint(10, 20), hint(30, 40), hint(50, 60)],
        }];
        let at = |path: &str, start, end| {
            on_the_spot(&files, &HashMap::from([(path.into(), vec![(start, end)])]))
        };
        assert!(at("a.py", 20, 25));
        assert!(!at("a.py", 21, 29));
        assert!(!at("b.py", 1, 60));
        assert!(!at("a.py", 50, 60), "a fourth place isn't shown");
    }

    #[test]
    fn the_sign_test_matches_known_values() {
        assert_eq!(sign_test(0, 0), 1.0);
        assert_eq!(sign_test(5, 5), 1.0);
        assert!((sign_test(9, 1) - 0.021484375).abs() < 1e-12);
        assert_eq!(sign_test(9, 1), sign_test(1, 9));
    }
}
