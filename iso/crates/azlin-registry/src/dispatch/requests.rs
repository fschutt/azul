//! File requests. (being written: there is no order yet)

use azlin_regbase::AccountId;

use super::{AccountNeeds, Entry, Kind, Order, Reply};
use crate::apply::{Applied, Refusal};
use crate::error::ApplyError;
use crate::store::RegistryRead;

/// The orders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RequestsCmd {}

/// The answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RequestsReply {}

impl Order for RequestsCmd {
    type Reply = RequestsReply;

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
    ) -> Result<Applied<RequestsReply>, ApplyError> {
        match *self {}
    }
}

impl Reply for RequestsReply {
    fn refusal(&self) -> Option<&dyn Refusal> {
        match *self {}
    }
}
