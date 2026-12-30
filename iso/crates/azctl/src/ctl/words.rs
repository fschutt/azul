//! What the servers say about themselves, each word checked with the key that the signed row of its server names.
//!
//! Example: server 7 is off, and somebody writes "ready" into its row of `node_status`. The row has no signature of server 7. azctl says so
//! once, shows server 7 as down, and an update does not go on to server 8.
//!
//! The other columns of `node_status` are for people who look into the database. azctl decides with the signed text alone
//! ([`azlin_proto::server_word`]).

use std::collections::BTreeMap;

use azlin_proto::control::{Node, NodeStatus, DB_NOW_SQL};
use azlin_proto::server_word::{NoWord, Word, WordRow};

use super::control::Ctl;
use super::signed::Signed;

/// A server and what it says.
pub struct Said {
    pub node: Signed<Node>,
    pub word: Result<Word, NoWord>,
}

/// The number of a server and the key it signs with, from a row or a map whose own signature was checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Speaker {
    pub server: u64,
    pub sign_pubkey: String,
}

impl Ctl {
    /// What each of `speakers` says, by its number.
    ///
    /// # Errors
    /// The table of the reports could not be read. That is not "they said no word".
    pub async fn words_by(
        &self,
        speakers: &[Speaker],
    ) -> anyhow::Result<BTreeMap<u64, Result<Word, NoWord>>> {
        let sql = format!(
            "select node_id, facts, sig, received_at, {DB_NOW_SQL} as db_now from node_status"
        );
        let rows = self.client.query(&sql, vec![]).await?;
        // every row has the same one
        let db_now = rows.first().map(|r| r.int("db_now")).transpose()?;
        let stored: BTreeMap<u64, WordRow> = rows
            .iter()
            .filter_map(|r| {
                let server = u64::try_from(r.opt_i64("node_id")?).ok()?;
                let row = WordRow {
                    facts: r.opt_str("facts"),
                    sig: r.opt_str("sig"),
                    received_at: r.opt_i64("received_at"),
                };
                Some((server, row))
            })
            .collect();
        Ok(speakers
            .iter()
            .map(|speaker| {
                let word = match (stored.get(&speaker.server), db_now) {
                    (Some(row), Some(db_now)) => {
                        Word::read(speaker.server, &speaker.sign_pubkey, Some(row), db_now)
                    }
                    (Some(_) | None, None) | (None, Some(_)) => Err(NoWord::NoRow),
                };
                (speaker.server, word)
            })
            .collect())
    }

    /// What each of `nodes` says.
    ///
    /// # Errors
    /// As [`Ctl::words_by`].
    pub async fn words_of(&self, nodes: Vec<Signed<Node>>) -> anyhow::Result<Vec<Said>> {
        let speakers: Vec<Speaker> = nodes.iter().filter_map(|n| speaker(n)).collect();
        let mut words = self.words_by(&speakers).await?;
        Ok(nodes
            .into_iter()
            .map(|node| {
                let word = u64::try_from(node.id)
                    .ok()
                    .and_then(|server| words.remove(&server))
                    .unwrap_or(Err(NoWord::NoRow));
                Said { node, word }
            })
            .collect())
    }

    /// What our servers say.
    ///
    /// # Errors
    /// The servers or their reports could not be read.
    pub async fn words(&self) -> anyhow::Result<Vec<Said>> {
        let nodes = self.nodes(None).await?;
        self.words_of(nodes).await
    }

    /// The words of our servers as the pages and the gates read them. A server whose word does not count is not in the list, so every
    /// reader takes it for down. The operator hears why, once in a run.
    ///
    /// # Errors
    /// As [`Ctl::words`].
    pub async fn statuses(&self) -> anyhow::Result<Vec<NodeStatus>> {
        let mut heard = Vec::new();
        for Said { node, word } in self.words().await? {
            match word {
                Ok(word) => heard.push(word.status()),
                // a new server that has not started yet
                Err(NoWord::NoRow) => {}
                Err(why @ (NoWord::NotSigned | NoWord::NotHis(_) | NoWord::Unreadable(_))) => {
                    let line = format!("server {} counts as down: {why}", node.name);
                    if self.seen.is_new(&line) {
                        say!("{line}");
                    }
                }
            }
        }
        Ok(heard)
    }
}

/// The speaker that a signed row names; none for a number that no server has.
pub fn speaker(node: &Node) -> Option<Speaker> {
    Some(Speaker {
        server: u64::try_from(node.id).ok()?,
        sign_pubkey: node.sign_pubkey.clone(),
    })
}

#[cfg(test)]
#[path = "words_tests.rs"]
pub(crate) mod tests;
