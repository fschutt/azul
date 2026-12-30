//! What a server needs to check the orders of the registry, besides the rows.
//!
//! Every server of the group checks an order again when it applies, so each check gives the same answer everywhere: it
//! goes by the paper, the rows and the time of the entry, and by nothing else.
//!
//! A check that is not there yet says no. So an order of the operator that nobody can check here changes nothing.

use azlin_regbase::{document_verifier, AnchorSet, LeaderTime, SignedBytes};
use azlin_registry::account::{
    KeyRevocationFacts, KeyRevocationVerifier, OperatorError, OperatorFacts, OperatorVerifier,
};
use azlin_registry::dispatch::spaces::{RecentSpaces, SpaceStates};
use azlin_registry::dispatch::team_log::{RecentTeams, TeamStates};
use azlin_registry::dispatch::Checks;
use azlin_seams::SetVerifier;
use azlin_teamlog::PasskeyParty;

use crate::s3d::native::pay::Entitlements;

/// How many members, devices and groups the teams in the memory have together. Each takes about 8 KB, so this is about
/// 80 MB. A team that is not in it is read from its log again.
const IN_MEMORY: usize = 10_000;

/// How many entries, rights and keys the member lists in the memory have together. Each takes about 400 bytes, so this is
/// about 80 MB. A list that is not in it is read from its log again.
const IN_MEMORY_SPACES: usize = 200_000;

/// The checks of one copy of the metadata. Whoever applies its entries and whoever reads its rows share it.
pub struct Checker {
    signatures: SetVerifier,
    passkeys: PasskeyParty,
    teams: RecentTeams,
    spaces: RecentSpaces,
}

impl Checker {
    #[must_use]
    pub fn new() -> Checker {
        Checker {
            signatures: document_verifier(),
            // The same on every server: a passkey that counts on one and not on the other would leave the two with
            // different rows.
            passkeys: PasskeyParty {
                name: "azlin.io".into(),
                origins: vec![
                    "https://workspace.azlin.io".into(),
                    "https://drive.azlin.io".into(),
                ],
            },
            teams: RecentTeams::new(IN_MEMORY),
            spaces: RecentSpaces::new(IN_MEMORY_SPACES),
        }
    }

    /// In the form in which an order takes them.
    #[must_use]
    pub fn checks(&self) -> Checks<'_> {
        Checks {
            entitlement: &Entitlements,
            defaults: &azlin_registry::policy::ByKind,
            operator: &NotYet,
            key_revocation: &NotYet,
            signatures: &self.signatures,
            passkeys: &self.passkeys,
            teams: &self.teams,
            spaces: &self.spaces,
        }
    }

    #[must_use]
    pub fn teams(&self) -> &dyn TeamStates {
        &self.teams
    }

    #[must_use]
    pub fn spaces(&self) -> &dyn SpaceStates {
        &self.spaces
    }
}

impl Default for Checker {
    fn default() -> Checker {
        Checker::new()
    }
}

/// Nobody can check this kind of paper here yet, so none of them counts.
struct NotYet;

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
