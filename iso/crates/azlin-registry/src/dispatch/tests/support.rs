//! What the tests of the dispatcher share: checks of signatures that say no, a refresh with a key of the
//! group, the keys of people and their devices, and a registry that fails.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use azlin_cluster_map::keys::MapTrust;
use azlin_contract::native::Right;
use azlin_keys::UnixTime;
use azlin_regbase::{
    bundle_lens, new_key_suite, AccountId, AccountKind, AnchorSet, AsksFrom, ClientVersion,
    CredentialNonce, DayStart, DeviceId, DocumentKey, KeyEpoch, LeaderTime, MemberId, MetaGroupId,
    SignedBytes, SignerId, StrongColumns, UserGroupId,
};
use azlin_seams::{ByteCount, RestoreEpoch, SigAlg, SignatureVerifier, VerifyError};
use azlin_teamlog::{PasskeyParty, PublicKeys, TeamState};
use azul_crypto::kem::kem_keygen_from_seed;

use crate::account::{
    EntitlementError, EntitlementFacts, EntitlementVerifier, KeyRevocationFacts,
    KeyRevocationVerifier, OperatorError, OperatorFacts, OperatorVerifier, PolicyDefaults,
};
use crate::check::{About, Asker, Places, Whether, Yes};
use crate::dispatch::spaces::NoMemory;
use crate::dispatch::team_log::TeamStates;
use crate::dispatch::{Checks, Command, Entry, Refresh};
use crate::entries::{EntriesLimit, EntryKey, EntryRow, LogMark, LogOf};
use crate::error::StoreError;
use crate::policy::AccountPolicy;
use crate::rows::{
    AccountRow, DeviceRow, DeviceState, GroupMemberRow, GroupPolicyRow, GroupRow, KeyEpochRow,
    KeyKind, KeyState, MemberRow, RevocationRow, RevocationSubject, VoterSet,
};
use crate::session::{RefreshCmd, RefreshSubject};
use crate::store::{
    Change, GroupMemberKey, KeyEpochKey, LogSeq, LoggedLine, MemRegistry, PageLimit, RegistryRead,
    RegistryStore,
};
use crate::testkit::{filler_signer, key_proof, keys_with, signing_key, Fixture};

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
        _trust: &MapTrust,
        _now: LeaderTime,
    ) -> Result<OperatorFacts, OperatorError> {
        Err(OperatorError::KeyRevoked)
    }
}

impl KeyRevocationVerifier for SaysNo {
    fn verify(
        &self,
        _signed: &SignedBytes,
        _trust: &MapTrust,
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
pub const CHECKS: Checks<'static> = Checks {
    entitlement: &SaysNo,
    defaults: &SaysNo,
    operator: &SaysNo,
    key_revocation: &SaysNo,
    signatures: &SaysNo,
    passkeys: &NOBODY,
    teams: &NoTeamKept,
    spaces: &NoMemory,
};

/// A server that keeps no team in its memory.
struct NoTeamKept;

impl TeamStates for NoTeamKept {
    fn at(&self, _: &LogMark) -> Option<Arc<TeamState>> {
        None
    }

    fn keep(&self, _: &LogMark, _: Arc<TeamState>) {}
}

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

/// The public keys of a device or a person. Something can be sealed to them, because the log of a team takes
/// no others. Making such a key takes some milliseconds, and nearly every test needs the same ones.
pub fn keys(n: u8) -> PublicKeys {
    static MADE: Mutex<BTreeMap<u8, Vec<u8>>> = Mutex::new(BTreeMap::new());
    let suite = new_key_suite();
    let seals = {
        let mut made = MADE.lock().unwrap_or_else(PoisonError::into_inner);
        let made = made.entry(n).or_insert_with(|| {
            let (public, _) = kem_keygen_from_seed(suite, &[n; 32]).expect("a pair of keys");
            public.bytes
        });
        made.clone()
    };
    let (_, signs) = bundle_lens(suite).expect("the suite for new keys");
    let columns = StrongColumns::new(suite, seals, vec![n; signs]).expect("the right lengths");
    PublicKeys::from_columns(columns).expect("keys of a device")
}

/// The fixture's device gets a key with which it can sign.
pub fn gets_a_key(fx: &mut Fixture) -> DocumentKey {
    let key = signing_key(9);
    let row = fx.device_row(fx.account, fx.owner, fx.device, DeviceState::Active);
    fx.reg.seed(&[Change::PutDevice(DeviceRow {
        keys: keys_with(&key),
        ..row
    })]);
    key
}

/// A credential of these tests.
pub fn nonce(n: u8) -> CredentialNonce {
    CredentialNonce::from_bytes([n; 16])
}

/// The fixture's device asks with its key. It says that it got the credential `last`, and it gets `gives`.
pub fn refresh(
    fx: &Fixture,
    key: &DocumentKey,
    last: Option<u8>,
    gives: u8,
    signs_with: SignerId,
) -> Command {
    let last = last.map(nonce);
    let attempt = 1;
    let from = AsksFrom::Device {
        device: fx.device,
        last,
        attempt,
    };
    let proof = key_proof(&from, &fx.account, gives, key);
    Command::Refresh(Refresh {
        cmd: RefreshCmd {
            account: fx.account,
            subject: RefreshSubject::Device {
                device: fx.device,
                proof,
                last,
                attempt,
            },
            nonce: nonce(gives),
            client: ClientVersion::new(1, 0, 0),
            restores: RestoreEpoch::ZERO,
            sso: None,
            attestation: None,
        },
        signs_with,
    })
}

/// Somebody without a credential asks for something that everybody may ask for, and the yes to that.
pub fn anybody() -> (Whether, Yes) {
    let whether = Whether {
        asker: Asker::Stranger,
        right: Right::Anybody,
        about: About::Account,
    };
    let yes = Yes {
        owner: None,
        space: None,
        places: Places::default(),
    };
    (whether, yes)
}

/// A registry that fails with `why`.
pub struct Failing {
    pub reg: MemRegistry,
    pub why: StoreError,
    /// So many commits go well, and none behind them. `None`: all do.
    pub commits: Option<usize>,
    /// So many reads go well, then one fails, and the others go well again. `None`: all do.
    pub reads: Cell<Option<usize>>,
}

impl Failing {
    fn reads(&self) -> Result<(), StoreError> {
        let left = self.reads.get();
        self.reads.set(left.and_then(|left| left.checked_sub(1)));
        match left {
            Some(0) => Err(self.why),
            Some(_) | None => Ok(()),
        }
    }
}

macro_rules! read_from_the_registry {
    ($($(#[$meta:meta])* fn $name:ident(&self $(, $arg:ident : $ty:ty)*) -> $ret:ty;)*) => {
        impl RegistryRead for Failing {
            $(
                fn $name(&self $(, $arg: $ty)*) -> Result<$ret, StoreError> {
                    self.reads()?;
                    self.reg.$name($($arg),*)
                }
            )*
        }
    };
}

// it writes out every read method here, so this file names the types of all of them
registry_read_methods!(read_from_the_registry);

impl RegistryStore for Failing {
    fn commit(&mut self, changes: &[Change]) -> Result<(), StoreError> {
        if let Some(left) = &mut self.commits {
            *left = left.checked_sub(1).ok_or(self.why)?;
        }
        self.reg.commit(changes)
    }
}
