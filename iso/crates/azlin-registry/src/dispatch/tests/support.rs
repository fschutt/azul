//! What the tests of the dispatcher share: checks of signatures that say no, and a refresh with a
//! key of the group.

use azlin_keys::UnixTime;
use azlin_regbase::{
    AccountId, AccountKind, AnchorSet, ClientVersion, CredentialNonce, KeyEpoch, LeaderTime,
    MetaGroupId, SignedBytes, SignerId, TokenHash,
};
use azlin_seams::{SigAlg, SignatureVerifier, VerifyError};
use azlin_teamlog::PasskeyParty;

use crate::account::{
    EntitlementError, EntitlementFacts, EntitlementVerifier, KeyRevocationFacts,
    KeyRevocationVerifier, OperatorError, OperatorFacts, OperatorVerifier, PolicyDefaults,
};
use crate::dispatch::spaces::NoMemory;
use crate::dispatch::team_log::RecentTeams;
use crate::dispatch::{Checks, Command, Entry, Refresh};
use crate::policy::AccountPolicy;
use crate::rows::{KeyEpochRow, KeyKind, KeyState};
use crate::session::{DeviceProof, RefreshCmd, RefreshSubject};
use crate::store::Change;
use crate::testkit::{filler_signer, Fixture, TestToken};

/// The first second of the day on which every fixture starts.
pub const TODAY: u64 = 1_799_971_200;

/// Refuses every signature.
pub struct SaysNo;

impl EntitlementVerifier for SaysNo {
    fn verify(
        &self,
        _signed: &SignedBytes,
        _account: &AccountId,
        _anchors: &AnchorSet,
        _now: LeaderTime,
    ) -> Result<EntitlementFacts, EntitlementError> {
        Err(EntitlementError::KeyRevoked)
    }
}

impl OperatorVerifier for SaysNo {
    fn verify(
        &self,
        _signed: &SignedBytes,
        _anchors: &AnchorSet,
        _now: LeaderTime,
    ) -> Result<OperatorFacts, OperatorError> {
        Err(OperatorError::KeyRevoked)
    }
}

impl KeyRevocationVerifier for SaysNo {
    fn verify(
        &self,
        _signed: &SignedBytes,
        _anchors: &AnchorSet,
        _now: LeaderTime,
    ) -> Result<KeyRevocationFacts, OperatorError> {
        Err(OperatorError::KeyRevoked)
    }
}

impl SignatureVerifier for SaysNo {
    fn verify(
        &self,
        _alg: SigAlg,
        _public_key: &[u8],
        _preimage: &[u8],
        _sig: &[u8],
    ) -> Result<(), VerifyError> {
        Err(VerifyError::BadKey)
    }
}

impl PolicyDefaults for SaysNo {
    fn policy_for(&self, kind: AccountKind) -> AccountPolicy {
        let fx = Fixture::new();
        fx.account_row(fx.account, kind).policy
    }
}

/// The checks of these tests.
pub static CHECKS: Checks<'static> = Checks {
    entitlement: &SaysNo,
    defaults: &SaysNo,
    operator: &SaysNo,
    key_revocation: &SaysNo,
    signatures: &SaysNo,
    passkeys: &NOBODY,
    teams: &TEAMS,
    spaces: &NoMemory,
};

/// A memory for one team.
static TEAMS: RecentTeams = RecentTeams::new(1);

/// No passkey is made for this one.
static NOBODY: PasskeyParty = PasskeyParty {
    name: String::new(),
    origins: Vec::new(),
};

/// An entry of the log, `secs` seconds after the fixture's day began.
pub fn entry(fx: &Fixture, secs: u64) -> Entry<'static> {
    Entry {
        ctx: fx.ctx(1, TODAY + secs),
        checks: &CHECKS,
    }
}

/// Gives the group a credential key in this state and returns its id.
pub fn credential_key(fx: &mut Fixture, number: u8, state: KeyState) -> SignerId {
    let public = filler_signer(number);
    let id = public.id();
    fx.reg.seed(&[Change::PutKeyEpoch(KeyEpochRow {
        group: MetaGroupId::FIRST,
        kind: KeyKind::Credential,
        epoch: KeyEpoch::new(u32::from(number)),
        public,
        cert: None,
        not_before: UnixTime::from_secs(TODAY),
        not_after: UnixTime::from_secs(TODAY + 90 * 86_400),
        state,
        failure: None,
        sealed: Vec::new(),
    })]);
    id
}

/// A refresh of the fixture's device with the token `presented`.
pub fn refresh(
    fx: &Fixture,
    presented: TokenHash,
    new: &TestToken,
    signs_with: SignerId,
) -> Command {
    Command::Refresh(Refresh {
        cmd: RefreshCmd {
            account: fx.account,
            subject: RefreshSubject::Device {
                device: fx.device,
                proof: DeviceProof::Token {
                    family: fx.family,
                    hash: presented,
                },
            },
            new_hash: Some(new.hash),
            new_family: None,
            nonce: CredentialNonce::from_bytes([1; 16]),
            client: ClientVersion::new(1, 0, 0),
            restores: azlin_seams::RestoreEpoch::ZERO,
            sso: None,
            attestation: None,
        },
        signs_with,
    })
}
