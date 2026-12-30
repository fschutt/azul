//! Which map the servers hold, as each of them says it in its own signed word ([`super::super::words`]).
//!
//! The key that a word is checked with comes from the map that the operator signed, or from the row that he signed for the server. So
//! whoever can write into the control database can say for no server that it holds a map, or that it has moved its pieces.
//!
//! **Before a map is signed, the servers are asked again** ([`ask`]). Example: the control database is set back to last week, when map 7 was
//! the newest. The servers hold 8. This computer never saw 8, because another operator signed it. A map 8 that is signed here now would be
//! the second one with this number, and only the root key ends that. The reports in the database are from last week as well, so they do not
//! help. But every server reports every 30 seconds, and signs the time with it: a report that is newer than the one that lay there says what
//! the server holds now.
//!
//! When no server answers, the person has to say that he knows it ([`without_an_answer`]): all servers of a cluster can be gone for good,
//! and then the map still has to change.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use azlin_proto::cadence::HEARTBEAT;
use azlin_proto::placement::map::ClusterMap;
use azlin_proto::placement::sign::map_hash;
use azlin_proto::server_word::{HeldMap, Word};

use super::super::control::Ctl;
use super::super::words::{speaker, Speaker};
use super::{another_map, newest_held, HeldEpoch, Holder, SETTLED_FRESH};

/// So long the next report of each server is waited for: one that is sent every 30 seconds may be lost once.
const ANSWER_WITHIN: Duration = Duration::from_secs(2 * HEARTBEAT.get());
/// The pause between two looks.
const LOOK_EVERY: Duration = Duration::from_millis(500);

/// What the servers hold beside the newest map of the control database.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    /// At least one server answered, and none holds a newer map or another one with the same number.
    NothingNewer,
    Newer(HeldEpoch),
    /// Another map under the number of the newest one.
    Another(HeldEpoch),
    /// No server answered.
    Nobody,
}

/// The servers of `map`, each with the key that the map names for it.
pub fn members(map: &ClusterMap) -> Vec<Speaker> {
    let speakers = map.members().map(|server| Speaker {
        server: u64::from(server.id),
        sign_pubkey: server.sign_pubkey.clone(),
    });
    speakers.collect()
}

/// Every server that the operator has registered, each with the key in its signed row.
///
/// # Errors
/// The rows could not be read.
pub async fn registered(ctl: &Ctl) -> anyhow::Result<Vec<Speaker>> {
    let nodes = ctl.nodes(None).await?;
    Ok(nodes.iter().filter_map(|node| speaker(node)).collect())
}

/// The last word of each of `servers` that has said one.
///
/// # Errors
/// The reports could not be read. That is not "they said no word".
pub async fn words(ctl: &Ctl, servers: &[Speaker]) -> anyhow::Result<BTreeMap<u64, Word>> {
    let words = ctl.words_by(servers).await?;
    let said = |(server, word): (u64, Result<Word, _>)| Some((server, word.ok()?));
    Ok(words.into_iter().filter_map(said).collect())
}

/// The map that `word` names, and the server that says so. None: it holds none.
fn named(server: u64, word: &Word) -> Option<HeldEpoch> {
    match word.facts().map {
        HeldMap::None => None,
        HeldMap::Map(mark) => Some(HeldEpoch {
            epoch: mark.number().get(),
            hash: Some(*mark.hash()),
            by: Holder::Server(i64::try_from(server).ok()?),
        }),
    }
}

/// Whether the database took one of `words` within [`SETTLED_FRESH`].
pub fn somebody_speaks(words: &BTreeMap<u64, Word>) -> bool {
    let mut words = words.values();
    words.any(|word| word.heard().within(SETTLED_FRESH))
}

/// The maps in those of `words` that the database took within [`SETTLED_FRESH`], by its own clock.
pub fn recently(words: &BTreeMap<u64, Word>) -> Vec<HeldEpoch> {
    let recent = words
        .iter()
        .filter(|(_, word)| word.heard().within(SETTLED_FRESH));
    recent
        .filter_map(|(server, word)| named(*server, word))
        .collect()
}

/// Asks `servers` which map they hold, and waits for the next report of each. `newest` is the newest map of the control database.
///
/// Without a map in the database and without a single report this is a new cluster, and there is nobody to wait for.
///
/// # Errors
/// The reports could not be read.
pub async fn ask(
    ctl: &Ctl,
    servers: &[Speaker],
    newest: Option<&ClusterMap>,
) -> anyhow::Result<Asked> {
    ask_within(ctl, servers, newest, ANSWER_WITHIN).await
}

async fn ask_within(
    ctl: &Ctl,
    servers: &[Speaker],
    newest: Option<&ClusterMap>,
    within: Duration,
) -> anyhow::Result<Asked> {
    let before = words(ctl, servers).await?;
    if newest.is_none() && before.is_empty() {
        return Ok(Asked::NothingNewer);
    }
    say!(
        "asking the servers which map they hold (up to {} seconds)",
        within.as_secs()
    );
    // one that has been silent for long is not waited for, as long as another one speaks
    let speak: BTreeSet<u64> = before
        .iter()
        .filter(|(_, word)| word.heard().within(SETTLED_FRESH))
        .map(|(server, _)| *server)
        .collect();
    let until = tokio::time::Instant::now() + within;
    let mut answers: BTreeMap<u64, Word> = BTreeMap::new();
    loop {
        tokio::time::sleep(LOOK_EVERY.min(within)).await;
        for (server, word) in words(ctl, servers).await? {
            let last = before.get(&server).map(|word| word.facts().said_at);
            if last.is_none_or(|last| word.facts().said_at > last) {
                answers.insert(server, word);
            }
        }
        let all = !answers.is_empty() && speak.iter().all(|server| answers.contains_key(server));
        if all || tokio::time::Instant::now() >= until {
            break;
        }
    }
    // what a server said some minutes ago counts too when it names a newer map: no server goes back
    let mut held = recently(&before);
    held.extend(
        answers
            .iter()
            .filter_map(|(server, word)| named(*server, word)),
    );
    let have = newest.map_or(0, |map| map.epoch);
    if let Some(newer) = newest_held(&held).filter(|held| held.epoch > have) {
        return Ok(Asked::Newer(newer));
    }
    if let Some(other) = newest.and_then(|map| another_map(&held, map.epoch, map_hash(map))) {
        return Ok(Asked::Another(*other));
    }
    Ok(if answers.is_empty() {
        Asked::Nobody
    } else {
        Asked::NothingNewer
    })
}

/// The `draft_hash` of a plan that was made while no server said which map it holds. Whoever gives it back has read [`nobody_said`].
pub fn without_an_answer(draft_hash: &str) -> String {
    format!("{draft_hash}-no-server-answered")
}

/// What the person hears then. `have`: the number of the newest map in the control database.
pub fn nobody_said(have: u64) -> String {
    format!(
        "no server says which map it holds. When the control database was set back to an older day, the servers may hold a newer map than {have}, and a map that is signed now would be the second one with its number: only the root key ends that. Start one of the servers and try again. If all of them are gone for good, `azctl map apply --dry-run` prints a draft_hash that says so; `--draft-hash HASH --yes` signs the map all the same"
    )
}

#[cfg(test)]
#[path = "held_tests.rs"]
pub(crate) mod tests;
