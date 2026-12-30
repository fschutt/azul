//! What a server needs to check the orders of the registry, besides the rows.
//!
//! Every server of the group checks an order again when it applies, so each check gives the same answer everywhere: it
//! goes by the paper, the rows and the time of the entry, and by nothing else.
//!
//! A check that is not there yet says no. So an order of the operator that nobody can check here changes nothing.

use std::sync::{Arc, OnceLock};

use azlin_proto::placement::sign::Issuer;
use azlin_regbase::{document_verifier, AnchorSet, LeaderTime, SignedBytes};
use azlin_registry::account::{
    KeyRevocationFacts, KeyRevocationVerifier, OperatorError, OperatorFacts, OperatorVerifier,
};
use azlin_registry::dispatch::spaces::{RecentSpaces, SpaceStates};
use azlin_registry::dispatch::team_log::{RecentTeams, TeamStates};
use azlin_registry::dispatch::Checks;
use azlin_registry::{RegistryRead, StoreError};
use azlin_seams::SetVerifier;
use azlin_teamlog::PasskeyParty;

use crate::s3d::map::MapState;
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
    /// It knows the root key that this server was set up with. A tool that only reads a copy has none.
    maps: OnceLock<Arc<MapState>>,
}

/// Whose signed maps the registry takes, compared with this server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Follows {
    /// The root key that this server was set up with.
    Ours,
    /// One of the two is not there yet: the registry has taken no map, or nobody has named a root key to this server.
    NobodyYet,
    /// Another one. Then no row is believed.
    Another { theirs: Issuer, ours: Issuer },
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
            maps: OnceLock::new(),
        }
    }

    /// From now on the rows are compared with the root key that this server starts from ([`Checker::follows`]).
    pub fn compare_with(&self, maps: Arc<MapState>) {
        // there is one `MapState` for each server, so a second call has the same one
        let _ = self.maps.set(maps);
    }

    /// Whether the registry takes the maps of the same root key as this server.
    ///
    /// The first leader of a new group writes the root key down, and no order changes it later. The other servers cannot
    /// check it while they apply that entry: a server that said no would have other rows than the rest. Example: the first
    /// leader belongs to a thief, who gives the group a root key of his own. From then on his signatures are the right
    /// ones. So each server compares the row with the key that it was set up with, whenever it reads the registry. It needs
    /// no map for that: a new server that the thief keeps away from the database of the maps is just the one that would
    /// believe him.
    ///
    /// # Errors
    /// The database did not answer, or is damaged.
    pub fn follows(&self, rows: &dyn RegistryRead) -> Result<Follows, StoreError> {
        let ours = self.maps.get().and_then(|maps| maps.starts_from());
        Ok(match (rows.issuer()?, ours) {
            (Some(theirs), Some(ours)) if theirs != ours => Follows::Another { theirs, ours },
            (Some(_), Some(_)) => Follows::Ours,
            (None, _) | (_, None) => Follows::NobodyYet,
        })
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
