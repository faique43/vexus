//! Copies the repo's recent git history into the index, for hints to learn
//! which files a kind of change usually touches.

use std::path::Path;
use std::process::Command;

use anyhow::Result;
use vexus_core::history::Commit;
use vexus_core::Store;

/// Reading this many takes git about 0.1s, on NestJS too.
const MAX_COMMITS: u32 = 3000;
/// A commit that touched more than this was a rename, a reformat or a release,
/// and says little about any one of them.
const MAX_PATHS: usize = 15;
const MAX_MESSAGE_CHARS: usize = 1500;

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "-c",
            "core.quotePath=false",
            "-c",
            "log.showSignature=false",
        ])
        .args(args)
        // A partial clone would otherwise fetch what it's missing.
        .env("GIT_NO_LAZY_FETCH", "1")
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Commits out of `git log --name-only` output whose format is `%x1e%B%x1f`.
fn parse_log(log: &str) -> Vec<Commit> {
    log.split('\x1e')
        .filter_map(|record| record.split_once('\x1f'))
        .map(|(message, paths)| Commit {
            message: message.trim().chars().take(MAX_MESSAGE_CHARS).collect(),
            paths: paths
                .lines()
                .filter(|line| !line.is_empty())
                .map(str::to_string)
                .collect(),
        })
        .filter(|commit| (1..=MAX_PATHS).contains(&commit.paths.len()))
        .collect()
}

/// Brings the index's copy of the history up to HEAD. Nothing happens outside
/// a git checkout, or while HEAD is where it was. Hints work without this, so
/// a git that fails leaves the old copy in place.
pub fn update_history(root: &Path, store: &mut Store) -> Result<()> {
    if !root.join(".git").exists() {
        return Ok(());
    }
    let Some(head) = git(root, &["rev-parse", "HEAD"]) else {
        return Ok(());
    };
    let head = head.trim();
    if store.history_head()?.as_deref() == Some(head) {
        return Ok(());
    }
    let count = format!("-n{MAX_COMMITS}");
    let log = git(
        root,
        &[
            "log",
            "--no-merges",
            "--no-renames",
            "--name-only",
            &count,
            "--format=%x1e%B%x1f",
            head,
        ],
    );
    match log {
        Some(log) => store.replace_history(head, &parse_log(&log)),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_git(root: &Path, args: &[&str]) {
        let output = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?}: {output:?}");
    }

    fn commit_file(root: &Path, path: &str, message: &str) {
        std::fs::write(root.join(path), message).unwrap();
        run_git(root, &["add", "-A"]);
        run_git(root, &["commit", "-q", "-m", message]);
    }

    fn store_in(dir: &Path) -> Store {
        Store::open(&dir.join("index.db")).unwrap()
    }

    #[test]
    fn a_log_becomes_commits_with_their_files() {
        let log = "\x1efix login\n\nIt looped.\n\x1f\n\na.py\nsrc/b.py\n\x1eempty\x1f\n";
        assert_eq!(
            parse_log(log),
            [Commit {
                message: "fix login\n\nIt looped.".into(),
                paths: vec!["a.py".into(), "src/b.py".into()],
            }]
        );
    }

    #[test]
    fn a_commit_that_touched_everything_is_left_out() {
        let paths: String = (0..=MAX_PATHS).map(|i| format!("f{i}.py\n")).collect();
        assert!(parse_log(&format!("\x1ereformat\x1f\n{paths}")).is_empty());
    }

    #[test]
    fn history_follows_head() {
        let repo = tempfile::tempdir().unwrap();
        let db = tempfile::tempdir().unwrap();
        let mut store = store_in(db.path());
        run_git(repo.path(), &["init", "-q"]);
        update_history(repo.path(), &mut store).unwrap();
        assert_eq!(store.history_head().unwrap(), None, "no commit yet");

        commit_file(repo.path(), "a.py", "one");
        update_history(repo.path(), &mut store).unwrap();
        let first = store.history_head().unwrap();
        assert!(first.is_some());

        commit_file(repo.path(), "a.py", "two");
        update_history(repo.path(), &mut store).unwrap();
        assert_ne!(store.history_head().unwrap(), first);
    }

    #[test]
    fn indexing_and_reconciling_both_record_history() {
        let repo = tempfile::tempdir().unwrap();
        let db = tempfile::tempdir().unwrap();
        let mut store = store_in(db.path());
        run_git(repo.path(), &["init", "-q"]);
        commit_file(repo.path(), "a.py", "one");
        crate::pipeline::index_repo(repo.path(), &mut store).unwrap();
        let indexed = store.history_head().unwrap();
        assert!(indexed.is_some());

        commit_file(repo.path(), "a.py", "two");
        crate::reconcile(&mut store, None, repo.path()).unwrap();
        assert_ne!(store.history_head().unwrap(), indexed);
    }

    #[test]
    fn a_plain_directory_has_no_history() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store_in(dir.path());
        update_history(dir.path(), &mut store).unwrap();
        assert_eq!(store.history_head().unwrap(), None);
    }
}
