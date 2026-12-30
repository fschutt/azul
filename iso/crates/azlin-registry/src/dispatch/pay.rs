//! What the payments service sells. (being written: there is no order yet)

use azlin_regbase::AccountId;

use super::{AccountNeeds, Entry, Kind, Order, Reply};
use crate::apply::{Applied, Refusal};
use crate::error::ApplyError;
use crate::store::RegistryRead;

/// The orders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PayCmd {}

/// The answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PayReply {}

impl Order for PayCmd {
    type Reply = PayReply;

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
    ) -> Result<Applied<PayReply>, ApplyError> {
        match *self {}
    }
}

impl Reply for PayReply {
    fn refusal(&self) -> Option<&dyn Refusal> {
        match *self {}
    }
}
