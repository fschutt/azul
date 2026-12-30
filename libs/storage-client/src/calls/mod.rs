//! The questions that change or read the two signed logs, the keys, the logs inside a space and the devices: one file for each family.
//!
//! They are thin. Each one asks with every repeat that is allowed, checks what can be checked with what this client has, and gives back
//! the rest as [`Claimed`]. Whether an entry may stand in a log is worked out by `azlin_teamlog` and `azlin_spaces`, and the program
//! writes into its own copy what they accept.

use azlin_chain::{Document, DocumentRefusal, DocumentVerifier, Signed};
use azlin_regbase::AccountId;
use azlin_sync_node::SignedRecord;
use azlin_wire::{
    body::Body,
    frame::{room, FRAME_PREFIX_BYTES},
    head::Header,
    question::Ask,
    values::{List, RecordBytes, Rows, Signatures},
    verbs::{EntryAdded, Record},
};
use bytes::Bytes;

use crate::{
    client::{unwritable, Client, Unanswered},
    fault::{Lost, NotDone},
    group::GroupKey,
    never::NoWord,
    nodes::Whom,
    Claimed,
};

mod devices;
mod drops;
mod inbox;
mod keys;
mod links;
mod locks;
mod logs;
mod members;
mod node_orders;
mod older;
mod own_spaces;
mod prices;
mod spaces;
mod team;

pub use devices::{Assertion, Renewal, Renewed};
pub use drops::Handed;
pub use keys::{LeftNote, WrapsLeft};
pub use links::{Beside, LinkPage};
pub use logs::{LogPart, SpaceEnds};
pub use members::WhoIsThere;
pub use older::OlderHeads;
pub use own_spaces::Spaces;
pub use prices::Prices;
pub use spaces::{AddsToSpace, SpacePart};
pub use team::TeamPart;

/// An answer that is none. The storage is as it was.
fn odd<E>(_: E) -> NotDone {
    NotDone::NoAnswer(Lost::Odd)
}

/// An answer to a write that is none. It may have been done.
fn odd_after_a_write<E>(_: E) -> NotDone {
    NotDone::Unknown(Lost::Odd)
}

/// A document as the body of a question.
fn written<H: Header>(document: &H) -> Result<Bytes, NotDone> {
    Ok(Bytes::from(document.encode().map_err(|_| unwritable())?))
}

/// A signed record as the body of a question. Its text goes out as it was signed.
pub(crate) fn signed(record: &SignedRecord) -> Result<Bytes, NotDone> {
    let record = || {
        Some(Record {
            text: RecordBytes::new(record.text_bytes().to_vec())?,
            signatures: Signatures::new(record.signatures().to_vec())?,
            passkeys: List::new(record.passkeys().to_vec())?,
        })
    };
    written(&record().ok_or_else(unwritable)?)
}

/// The same for one that has a check of its own.
fn checked<B: Body>(document: &B) -> Result<Bytes, NotDone> {
    Ok(Bytes::from(document.write().map_err(|_| unwritable())?))
}

/// The most bytes of `count` documents, each with its length in front.
fn most_of<H: Header>(count: u64) -> u64 {
    count.saturating_mul(H::MOST.saturating_add(FRAME_PREFIX_BYTES as u64))
}

/// Reads a row of documents, each with its length in front. The header of the answer said how many there are, so a row that broke off is
/// no answer.
fn row<H: Header>(body: &[u8], count: Rows) -> Result<Vec<H>, NotDone> {
    let count = usize::try_from(count.get()).map_err(odd)?;
    let mut rows = Vec::new();
    let mut left = body;
    while !left.is_empty() {
        if rows.len() == count {
            return Err(odd(()));
        }
        let (prefix, rest) = left
            .split_first_chunk::<FRAME_PREFIX_BYTES>()
            .ok_or_else(|| odd(()))?;
        let length = room::<H>(*prefix).map_err(odd)?;
        let (document, rest) = rest.split_at_checked(length).ok_or_else(|| odd(()))?;
        rows.push(H::decode(document).map_err(odd)?);
        left = rest;
    }
    if rows.len() == count {
        Ok(rows)
    } else {
        Err(odd(()))
    }
}

impl Client {
    /// Adds an entry to a signed log. When the answer gets lost, the same bytes are sent again: the storage knows them by their hash and
    /// says `again: Already`.
    async fn add<Q>(&self, question: Q, change: Bytes) -> Result<Claimed<EntryAdded>, NotDone>
    where
        Q: Ask<Answer = EntryAdded> + Clone + Send + Sync + 'static,
    {
        let make = |_| Ok(question.clone());
        let answer = self.ask(make, change, 0, Whom::Leader).await;
        Ok(answer.map_err(Unanswered::into_not_done)?.said)
    }

    /// What a document of the metadata group says about an account, after its signature was checked with the keys of the newest map, on a
    /// thread that may take its time.
    async fn says<T, S>(
        &self,
        account: AccountId,
        document: Signed<T>,
        check: impl FnOnce(&Signed<T>, DocumentVerifier<'_>) -> Result<S, DocumentRefusal>
            + Send
            + 'static,
    ) -> Result<S, NotDone>
    where
        T: Document + Send + 'static,
        S: Send + 'static,
    {
        let key = self.group_key();
        let checking = self.tasks.blocking(move || {
            let key = key().map_err(NoWord::NoKey)?;
            key.signs_for(account).map_err(NoWord::NoKey)?;
            if !key.is_named_by(&document) {
                return Err(NoWord::OtherKey);
            }
            key.checks(|by| check(&document, by))
                .map_err(NoWord::Refused)
        });
        let checked = checking.await.map_err(|_| NotDone::Stopped)?;
        checked.map_err(NotDone::NoWord)
    }
}

#[cfg(test)]
#[path = "mod_test.rs"]
mod tests;
