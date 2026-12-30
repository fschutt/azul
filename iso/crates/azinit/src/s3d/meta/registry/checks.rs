//! The papers of the services that an order of the registry can carry, and who checks them.
//!
//! Every server of the group checks them again when the order applies, so each check gives the same answer everywhere: it
//! goes by the paper, the keys in the registry's rows and the time of the entry, and by nothing else.
//!
//! A check that is not there yet says no. So an order of the operator that nobody can check here changes nothing.

use azlin_regbase::{AnchorSet, LeaderTime, SignedBytes};
use azlin_registry::account::{
    EntitlementError, EntitlementFacts, EntitlementVerifier, KeyRevocationFacts,
    KeyRevocationVerifier, OperatorError, OperatorFacts, OperatorVerifier,
};
use azlin_registry::dispatch::Checks;

/// The checks of this server.
pub const CHECKS: Checks<'static> = Checks {
    entitlement: &NotYet,
    defaults: &azlin_registry::policy::ByKind,
    operator: &NotYet,
    key_revocation: &NotYet,
};

/// Nobody can check this kind of paper here yet, so none of them counts.
struct NotYet;

impl EntitlementVerifier for NotYet {
    fn verify(
        &self,
        _signed: &SignedBytes,
        _anchors: &AnchorSet,
        _now: LeaderTime,
    ) -> Result<EntitlementFacts, EntitlementError> {
        Err(EntitlementError::KeyRevoked)
    }
}

impl OperatorVerifier for NotYet {
    fn verify(
        &self,
        _signed: &SignedBytes,
        _anchors: &AnchorSet,
        _now: LeaderTime,
    ) -> Result<OperatorFacts, OperatorError> {
        Err(OperatorError::KeyRevoked)
    }
}

impl KeyRevocationVerifier for NotYet {
    fn verify(
        &self,
        _signed: &SignedBytes,
        _anchors: &AnchorSet,
        _now: LeaderTime,
    ) -> Result<KeyRevocationFacts, OperatorError> {
        Err(OperatorError::KeyRevoked)
    }
}
