//! What the repo's own history says about a prompt: the files that past
//! commits with similar messages changed.
//!
//! A message says what a change was for in the words people use to ask for
//! one, which the code itself often doesn't contain.

use std::collections::HashMap;

use anyhow::Result;

use crate::priors::{is_non_core_path, is_test_path};
use crate::Store;

/// A past commit, as far as hints need it.
#[derive(Debug, Clone, PartialEq)]
pub struct Commit {
    pub message: String,
    pub paths: Vec<String>,
}

const HISTORY_HEAD: &str = "history_head";
/// Commits taken as similar to a prompt. 60 and 100 beat 5 to 30 on the dev
/// repos in `eval/history`: many weak votes say more than a few strong ones.
const SIMILAR_COMMITS: u32 = 100;

/// Kept apart from `schema.sql` so that adding them didn't make every existing
/// index one to rebuild. An index without them has no history.
const TABLES: &str = "
DROP TABLE IF EXISTS fts_commits;
DROP TABLE IF EXISTS commit_files;
CREATE VIRTUAL TABLE fts_commits USING fts5(message, terms, content='', tokenize='porter unicode61');
CREATE TABLE commit_files (commit_id INTEGER NOT NULL, path TEXT NOT NULL);
CREATE INDEX idx_commit_files ON commit_files(commit_id);
";

impl Store {
    /// The commit `replace_history` last read up to.
    pub fn history_head(&self) -> Result<Option<String>> {
        self.meta(HISTORY_HEAD)
    }

    /// Makes `commits`, everything up to `head`, the history hints draw on.
    pub fn replace_history(&mut self, head: &str, commits: &[Commit]) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute_batch(TABLES)?;
        {
            let mut add_message =
                tx.prepare("INSERT INTO fts_commits (rowid, message, terms) VALUES (?1, ?2, ?3)")?;
            let mut add_path =
                tx.prepare("INSERT INTO commit_files (commit_id, path) VALUES (?1, ?2)")?;
            for (id, commit) in (1i64..).zip(commits) {
                let terms = crate::search::identifier_parts(&commit.message);
                add_message.execute(rusqlite::params![id, commit.message, terms])?;
                for path in &commit.paths {
                    add_path.execute(rusqlite::params![id, path])?;
                }
            }
        }
        tx.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [HISTORY_HEAD, head],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The project's own files that commits like `query` changed, the likeliest
    /// first. A commit's say is split over its files, though less than evenly:
    /// one that touched four files is still good evidence for each.
    pub(crate) fn files_changed_for(&self, query: &str) -> Result<Vec<String>> {
        if self.history_head()?.is_none() {
            return Ok(Vec::new());
        }
        let Some(fts) = crate::search::sanitize_fts(query) else {
            return Ok(Vec::new());
        };
        let mut similar = self.conn.prepare_cached(
            "SELECT rowid, -bm25(fts_commits) AS score FROM fts_commits
             WHERE fts_commits MATCH ?1 ORDER BY score DESC, rowid LIMIT ?2",
        )?;
        let mut paths_of = self.conn.prepare_cached(
            "SELECT c.path, f.id IS NOT NULL FROM commit_files c
             LEFT JOIN files f ON f.path = c.path WHERE c.commit_id = ?1",
        )?;
        let commits: Vec<(i64, f64)> = similar
            .query_map(rusqlite::params![fts, SIMILAR_COMMITS], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut votes: HashMap<String, f64> = HashMap::new();
        for (id, score) in commits {
            let paths: Vec<(String, bool)> = paths_of
                .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            let share = score / (paths.len() as f64).sqrt();
            for (path, indexed) in paths {
                if indexed && !is_test_path(&path) && !is_non_core_path(&path) {
                    *votes.entry(path).or_default() += share;
                }
            }
        }
        let mut ranked: Vec<(String, f64)> = votes.into_iter().collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        Ok(ranked.into_iter().map(|(path, _)| path).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::FileIndex;

    fn commit(message: &str, paths: &[&str]) -> Commit {
        Commit {
            message: message.into(),
            paths: paths.iter().map(|p| p.to_string()).collect(),
        }
    }

    fn store_with(files: &[&str]) -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("index.db")).unwrap();
        for path in files {
            let empty = FileIndex {
                symbols: vec![],
                edges: vec![],
                chunks: vec![],
            };
            store
                .replace_file(path, "python", &[0; 32], &empty)
                .unwrap();
        }
        (dir, store)
    }

    #[test]
    fn files_rank_by_the_similar_commits_that_changed_them() {
        let (_dir, mut store) = store_with(&["auth.py", "cache.py", "mail.py"]);
        let history = [
            commit("expire login sessions", &["auth.py"]),
            commit(
                "login remembers sessions in the cache",
                &["auth.py", "cache.py"],
            ),
            commit("send mail in the background", &["mail.py"]),
        ];
        store.replace_history("abc", &history).unwrap();
        assert_eq!(
            store.files_changed_for("login sessions").unwrap(),
            ["auth.py", "cache.py"]
        );
    }

    #[test]
    fn words_inside_names_match_a_message() {
        let (_dir, mut store) = store_with(&["auth.py"]);
        store
            .replace_history(
                "abc",
                &[commit("stop parseToken from looping", &["auth.py"])],
            )
            .unwrap();
        assert_eq!(store.files_changed_for("token").unwrap(), ["auth.py"]);
    }

    #[test]
    fn deleted_files_and_tests_are_left_out() {
        let (_dir, mut store) = store_with(&["auth.py", "tests/test_auth.py"]);
        let paths = ["auth.py", "tests/test_auth.py", "gone.py"];
        store
            .replace_history("abc", &[commit("login", &paths)])
            .unwrap();
        assert_eq!(store.files_changed_for("login").unwrap(), ["auth.py"]);
    }

    #[test]
    fn new_history_replaces_the_old() {
        let (_dir, mut store) = store_with(&["auth.py", "mail.py"]);
        store
            .replace_history("abc", &[commit("login", &["auth.py"])])
            .unwrap();
        store
            .replace_history("def", &[commit("mail", &["mail.py"])])
            .unwrap();
        assert_eq!(store.history_head().unwrap().as_deref(), Some("def"));
        assert!(store.files_changed_for("login").unwrap().is_empty());
        assert_eq!(store.files_changed_for("mail").unwrap(), ["mail.py"]);
    }

    #[test]
    fn an_index_without_history_has_nothing_to_say() {
        let (_dir, store) = store_with(&["auth.py"]);
        assert!(store.files_changed_for("login").unwrap().is_empty());
    }
}
