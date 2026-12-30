//! Where a device is reached, and what it wants to hear. (being written: there is no order yet)

use azlin_regbase::AccountId;

use super::{AccountNeeds, Entry, Kind, Order, Reply};
use crate::apply::{Applied, Refusal};
use crate::error::ApplyError;
use crate::store::RegistryRead;

/// The orders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WatchCmd {}

/// The answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WatchReply {}

impl Order for WatchCmd {
    type Reply = WatchReply;

    fn kind(&self) -> Kind {
        match *self {}
    }

    fn account(&self) -> AccountId {
        match *self {}
    }

    fn needs(&self) -> AccountNeeds {
        match *self {}
    }

    fn apply(
        &self,
        _view: &impl RegistryRead,
        _entry: &Entry<'_>,
    ) -> Result<Applied<WatchReply>, ApplyError> {
        match *self {}
    }
}

impl Reply for WatchReply {
    fn refusal(&self) -> Option<&dyn Refusal> {
        match *self {}
    }
}
