//! What a round asks the servers. A program asks with its [`Client`], and a test answers itself.
//!
//! What comes back is the word of one server. It may be hacked, so a round first does what the signed lists say, and only then
//! what a server says.

use std::future::Future;

use azlin_seams::{AccountId, Epoch, SpaceId};
use azlin_spaces::TableName;
use azlin_wire::verbs::{GuestPlaces, KeyOf, MissingWrap, NewWraps};

use super::{NextGroupKeys, NextSpaceKey};
use crate::{Client, NotDone, SpaceEnds};

pub(crate) trait Servers: Sync {
    /// Who should have this key and has no envelope with it.
    fn missing(
        &self,
        of: KeyOf,
        key: Epoch,
    ) -> impl Future<Output = Result<Vec<MissingWrap>, NotDone>> + Send;

    /// How far each log inside the space goes, signed by the metadata group.
    fn ends(
        &self,
        account: AccountId,
        space: SpaceId,
    ) -> impl Future<Output = Result<SpaceEnds, NotDone>> + Send;

    /// The table of the guests' places that the entry of this key names. `None`: no server shows it.
    fn guests_of_key(
        &self,
        space: SpaceId,
        key: Epoch,
        named: &TableName,
    ) -> impl Future<Output = Result<Option<GuestPlaces>, NotDone>> + Send;

    /// Leaves envelopes for others, and says which of the own ones are damaged.
    fn add(&self, wraps: &NewWraps) -> impl Future<Output = Result<(), NotDone>> + Send;

    fn change_space(&self, next: &NextSpaceKey)
        -> impl Future<Output = Result<(), NotDone>> + Send;

    fn change_team(&self, next: &NextGroupKeys)
        -> impl Future<Output = Result<(), NotDone>> + Send;
}

impl Servers for Client {
    async fn missing(&self, of: KeyOf, key: Epoch) -> Result<Vec<MissingWrap>, NotDone> {
        Ok(self.missing_keys(of, key).await?.to_check())
    }

    async fn ends(&self, account: AccountId, space: SpaceId) -> Result<SpaceEnds, NotDone> {
        self.log_ends(account, space).await
    }

    async fn guests_of_key(
        &self,
        space: SpaceId,
        key: Epoch,
        named: &TableName,
    ) -> Result<Option<GuestPlaces>, NotDone> {
        self.log_guests_of_key(space, key, named).await
    }

    async fn add(&self, wraps: &NewWraps) -> Result<(), NotDone> {
        self.add_keys(wraps).await.map(|_became| ())
    }

    async fn change_space(&self, next: &NextSpaceKey) -> Result<(), NotDone> {
        let added = Client::change_space(self, next.ask(), next.change());
        added.await.map(|_place| ())
    }

    async fn change_team(&self, next: &NextGroupKeys) -> Result<(), NotDone> {
        let added = self.add_to_team(next.ask(), next.change());
        added.await.map(|_place| ())
    }
}
