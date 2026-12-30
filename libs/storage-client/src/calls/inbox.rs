//! What lies in the file requests of a space, for a device that takes it in.

use azlin_cluster_map::open::Anchors;
use azlin_wire::{
    claimed::Claimed,
    head::Header,
    ids::RequestId,
    limits::INBOX_MOST,
    values::InboxCount,
    verbs::{AfterDrop, Inbox, InboxFile, InboxList, InboxOf},
};
use bytes::Bytes;

use super::odd;
use crate::{
    client::{unwritable, Client, Unanswered},
    fault::{Lost, NotDone},
    nodes::Whom,
};

/// The most parts of the list that are read: a million files. Nobody has so many lie there, and a server that makes up files keeps
/// nobody busy for ever.
const PARTS_MOST: usize = 4_096;

impl Client {
    /// Which storage this client asks: the name of its root key, and its own name under that key. Whoever sets up a mail server gives it
    /// both, and the server goes by no other storage. The second one is missing until this device has seen the first map.
    #[must_use]
    pub fn storage(&self) -> Anchors {
        self.chart.by_what().0
    }

    /// All files that came into one request and that no device has taken yet, in the order of their ids.
    ///
    /// It is what one server says. The device compares each one with the member list and the signature of its sender
    /// (`azlin_requests::adopt`). It reads the bytes with [`Client::part`] and compares them with the hash that the sender has signed.
    ///
    /// # Errors
    ///
    /// The storage could not be asked for the whole list.
    pub async fn inbox(&self, request: RequestId) -> Result<Claimed<Vec<InboxFile>>, NotDone> {
        let most = InboxCount::new(u64::from(INBOX_MOST)).ok_or_else(unwritable)?;
        self.until_stopped(Box::pin(async {
            let mut all = Vec::new();
            let mut after = AfterDrop::Start;
            for _ in 0..PARTS_MOST {
                let ask = InboxList {
                    of: InboxOf::Request { request },
                    after,
                    most,
                };
                let make = |_| Ok(ask.clone());
                let answer = self
                    .ask(make, Bytes::new(), Inbox::MOST, Whom::Anybody)
                    .await;
                let answer = answer.map_err(Unanswered::into_not_done)?;
                let part = Claimed::<Inbox>::read(&answer.body).map_err(odd)?;
                let part = part.to_check();
                let next = answer.said.to_ask_next().next(&ask, &part).map_err(odd)?;
                all.extend(part.files.into_vec());
                match next {
                    Some(place) => after = place,
                    None => return Ok(Claimed::of(all)),
                }
            }
            Err(NotDone::NoAnswer(Lost::Odd))
        }))
        .await
    }
}
