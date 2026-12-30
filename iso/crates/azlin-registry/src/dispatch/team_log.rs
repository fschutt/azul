//! The team log: members, devices, groups and rules of an account. (being written: there is no
//! order yet)

pub mod recent;
pub mod state;

use azlin_regbase::AccountId;

pub use recent::RecentTeams;
pub use state::{member_policy, policy_of, team_now, NoTeam, TeamStates};

use super::{AccountNeeds, Entry, Kind, Order, Reply};
use crate::apply::{Applied, Refusal};
use crate::error::ApplyError;
use crate::store::RegistryRead;

/// The orders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TeamLogCmd {}

/// The answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TeamLogReply {}

impl Order for TeamLogCmd {
    type Reply = TeamLogReply;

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
    ) -> Result<Applied<TeamLogReply>, ApplyError> {
        match *self {}
    }
}

impl Reply for TeamLogReply {
    fn refusal(&self) -> Option<&dyn Refusal> {
        match *self {}
    }
}
