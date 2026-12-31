//! Whether a space needs a new key, also because of its guests.

use std::collections::BTreeMap;

use azlin_chain::ChainEntry as _;
use azlin_seams::{AccountId, ChainSeq};
use azlin_spaces::Due;

use super::{servers::Servers, JustRead, NoNewKey};
use crate::Client;

/// Why the space needs a new key now, the first reason first. Empty: it needs none. A program hands the answer to
/// [`keep_space`](super::keep_space).
///
/// [`JustRead::space_key_due`] says it for the account of the space. A guest stands in the log of another account. *Example.* Carol
/// leaves her company with entry 40 of its log. No entry of "Plans" says so, and she has key 7. The entry of key 7 names a table, and
/// by that whoever made the key had read 38 entries of the log of Carol's company. So key 8 is due. Its table says 40, and then the
/// space needs no other one because of Carol, although her right still stands in the list.
///
/// The servers are asked for the table only when a guest has left:
///
/// | the table | for whom the key is due |
/// |---|---|
/// | the entry of the key names none | every guest who has left. There was no guest when the key was made |
/// | it came | whoever has left after the place in it |
/// | no server shows it | whoever has left after the time of the key |
///
/// With the last line a server that hides the table stops no key, and the rounds of a month do not make one key after the other. Of a
/// guest who is not shown himself nobody can say that he has left. [`read_guest_keys`](crate::signed_in::read_guest_keys) asks for him.
///
/// # Errors
///
/// [`NoNewKey::ListsShort`]: the lists do not say. That is no "no".
pub async fn due_in_space(client: &Client, lists: &JustRead<'_>) -> Result<Vec<Due>, NoNewKey> {
    due_by(client, lists).await
}

pub(super) async fn due_by(
    servers: &impl Servers,
    lists: &JustRead<'_>,
) -> Result<Vec<Due>, NoNewKey> {
    let due = lists.space_key_due()?;
    // A new key comes in any case, or no key ever comes into an archive.
    let list = lists.who.list().state();
    if !due.is_empty() || list.archived().is_some() {
        return Ok(due);
    }
    let left = lists.guests_who_left(&BTreeMap::new());
    let epoch = list.key_epoch().ok_or(NoNewKey::ListsShort)?;
    let key = list.epoch_record(epoch).ok_or(NoNewKey::ListsShort)?;
    let named = match &key.guests {
        Some(named) if !left.is_empty() => named,
        Some(_) | None => return Ok(left),
    };
    match servers.guests_of_key(list.id(), epoch, named).await {
        Ok(Some(table)) => {
            let places = table.places.as_slice().iter();
            let places = places.map(|of| (of.account, of.place.seq));
            Ok(lists.guests_who_left(&places.collect()))
        }
        Ok(None) | Err(_) => {
            let made = list.chain().get(key.seq).ok_or(NoNewKey::ListsShort)?.at();
            Ok(left.into_iter().filter(|due| due.since >= made).collect())
        }
    }
}

impl JustRead<'_> {
    /// The guests who may read here and have left their own accounts, each after this place of its log.
    fn guests_who_left(&self, read_to: &BTreeMap<AccountId, ChainSeq>) -> Vec<Due> {
        self.who.ask(|lists| lists.guests_who_left(read_to)).due
    }
}
