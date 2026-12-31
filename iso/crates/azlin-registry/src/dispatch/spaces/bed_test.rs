//! What the tests of the member lists stand on: a registry with an account, the log of its team and its spaces.
//!
//! Every entry has its real bytes, and each order goes the way that it goes on a server: through [`crate::dispatch::apply`], which looks at the
//! account first. Only the signatures are not real ones: in their place there are hashes ([`Sets`]). A sealed key says on its outside what a real
//! one says, and nothing is inside ([`envelope`]). Real ones are in the tests of `sealed`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use azlin_guest_proof::testkit::Company;
use azlin_keys::strong::space::{NamedSpaceKey, WrapName};
use azlin_keys::strong::{Ctx, StrongEnvelope};
use azlin_policy::Policy;
use azlin_regbase::{
    bundle_lens, document_verifier, new_key_suite, AccountId, AccountKind, AccountRole, Again,
    CosignedBy, DocumentKey, LogName, MemberKind, Place, RequestId, SealPublic, SignatureSet,
    SignerPublic, StrongColumns,
};
use azlin_seams::{
    ChainSeq, DeviceId, Epoch, FakeScheme, GroupId, Hash48, KeyId, MemberId, RestoreEpoch, SigAlg,
    SignatureVerifier, SpaceId, Stamp, UnixTime, VerifyError,
};
use azlin_space_log::{Author, EntryNumber, Home, LogPoint, UpTo};
use azlin_spaces::{
    EntryText, GrantRole, GrantTo, Grantee, HistoryMode, Payer, RekeyReason, SpaceKind, SpaceOp,
    SpaceState,
};
use azlin_teamlog::{
    account_number, entry_bytes, AccountRandom, DecodedEntry, GroupRole, InviteSecret, NewestKey,
    NextGroupKey, Op, PublicKeys, Role, SealsTo, Signer, TeamState, TEAM_LOG_DOMAIN,
};
use azlin_wire::head::Header as _;
use azlin_wire::ids::Cosigner;
use azlin_wire::refuse::LogNames;
use azlin_wire::values::{Envelope, List, Setting, Signatures, SpaceEntryBytes, TeamEntryBytes};
use azlin_wire::verbs::{
    CalledDamaged, KeyOf, MissingWrap, NewWraps, Rest, SpaceChange, SpaceEntry, TeamEntry,
    WhyUnsound, WrapAdded, WrapAt, WrapKind, WrapPlace, WrappedKey, WrapsAdded,
};
use azul_crypto::header::{Header, Kind as HeaderKind};
use azul_crypto::kem::kem_keygen_from_seed;
use azul_crypto::policy::Policy as Strength;
use azul_crypto::sig::SigSet;
use azul_crypto::KeyId as SealedTo;

use super::fetch::{may_fetch, missing, who_should_have, Bringer, MayFetch, NoRight, Reader};
use super::keys::KeyRefused;
use super::lists::{list_now, NoMemory, RecentSpaces, SpaceStates};
use super::receivers::Receivers;
use super::sealed::Unsound;
use super::sent::NotAnEntry;
use super::waits::end_waits;
use super::{Added, ListSays, Message, NewKeys, Refused, Sent, SpacesCmd, SpacesReply};
use crate::apply::{Applied, ApplyCtx, Sure, TimeNotAgreed};
use crate::check::{AccountSays, Places, Who};
use crate::dispatch::guests::OtherAccounts;
use crate::dispatch::sync::refused::HeadIs;
use crate::dispatch::sync::shares::SpacesFull;
use crate::dispatch::team_log::{team_now, RecentTeams};
use crate::dispatch::tests::support::{CHECKS, TODAY};
use crate::dispatch::{Answer, Checks, Command, Entry};
use crate::entries::{EntryKey, EntryRow, LogMark, LogOf};
use crate::error::{ApplyError, StoreError};
use crate::rows::{DeviceState, MemberState};
use crate::space_rows::{KeyFor, Moved, SpaceFact, SpaceRowKey, SpaceRowOf};
use crate::store::{Change, MemRegistry, RegistryRead, RegistryStore};
use crate::testkit::{Fixture, SeededEntropy};

/// Owner of the account and manager of the space.
pub const ALICE: u8 = 1;
pub const BOB: u8 = 2;
pub const CAROL: u8 = 3;
/// A member with no right in the space.
pub const DAVE: u8 = 4;
/// The group of Bob and Carol.
pub const SALES: u8 = 9;
/// Works for another company, and is a guest in some of the tests.
pub const DORA: u8 = 7;
/// A colleague of hers with no right in the space.
pub const FRED: u8 = 8;

pub const SPACE: SpaceId = SpaceId::from_bytes([0x51; 16]);
pub const OTHER_SPACE: SpaceId = SpaceId::from_bytes([0x52; 16]);

/// So long an order waits that gives a lot and that no passkey signed.
pub const A_DAY: u64 = 24 * 3_600;

/// The memory for the teams of all tests. A team is found by the hash over its whole log, so no test meets the team of another one.
static TEAMS: RecentTeams = RecentTeams::new(1_000);

pub fn at(seconds: u64) -> Stamp {
    UnixTime::from_secs(seconds)
}

pub fn member(n: u8) -> MemberId {
    MemberId::from_bytes([n; 16])
}

/// The laptop of a member.
pub fn device(n: u8) -> DeviceId {
    DeviceId::from_bytes([n; 16])
}

pub fn group(n: u8) -> GroupId {
    GroupId::from_bytes([n; 16])
}

pub fn person(n: u8) -> Grantee {
    Grantee::Member(member(n))
}

pub fn team_of(n: u8) -> Grantee {
    Grantee::Group(group(n))
}

pub fn epoch(n: u32) -> Epoch {
    Epoch::new(n).expect("a number from 1 on")
}

/// A file request, to which Dave may send files in some of the tests.
pub const INBOX: RequestId = RequestId::from_bytes([0x71; 16]);

/// The number that the account of Alice has: the hash over her first key.
pub fn account() -> AccountId {
    account_number(keys(ALICE).signer(), &RANDOM)
}

const RANDOM: AccountRandom = AccountRandom::from_bytes([7; 16]);

/// Public keys to which something can be sealed: the log of the team takes no others. Making them takes some milliseconds, and nearly every
/// test needs the same ones.
fn seals_with(seed: [u8; 32]) -> Vec<u8> {
    static MADE: Mutex<BTreeMap<[u8; 32], Vec<u8>>> = Mutex::new(BTreeMap::new());
    let mut made = MADE.lock().unwrap_or_else(PoisonError::into_inner);
    let public = made.entry(seed).or_insert_with(|| {
        let (public, _) = kem_keygen_from_seed(new_key_suite(), &seed).expect("a pair of keys");
        public.bytes
    });
    public.clone()
}

/// The public keys of the laptop of `n`. Those of the person are `keys(200 + n)`.
pub fn keys(n: u8) -> PublicKeys {
    let suite = new_key_suite();
    let (_, signs) = bundle_lens(suite).expect("the suite for new keys");
    let columns = StrongColumns::new(suite, seals_with([n; 32]), vec![n; signs]);
    PublicKeys::from_columns(columns.expect("the right lengths")).expect("keys of a device")
}

/// A public key to which something can be sealed, for whatever a test needs it.
pub fn seal_public(n: u8) -> SealPublic {
    let public = SealPublic::new(new_key_suite(), seals_with([0xE0 ^ n; 32]));
    public.expect("the right length")
}

/// The next key of a group.
fn group_key(n: u8, number: u32) -> NextGroupKey {
    let mut seed = [100 + n; 32];
    seed[1..5].copy_from_slice(&number.to_be_bytes());
    let public = SealPublic::new(new_key_suite(), seals_with(seed));
    NextGroupKey {
        epoch: epoch(number),
        public: public.expect("the right length"),
    }
}

fn sign(n: u8, preimage: &[u8]) -> Vec<u8> {
    FakeScheme::sign(&KeyId::from_bytes([n; 32]), preimage)
}

fn signatures(n: u8, preimage: &[u8]) -> Signatures {
    Signatures::new(sign(n, preimage)).expect("a short signature")
}

/// The signatures of somebody who signs along. They are real ones of a key that nobody has seen, because only a whole set has this type. It was looked at
/// before the entry came into the list, and nobody does so again.
pub fn signs_along(n: u8, text: &[u8]) -> SignatureSet {
    let entropy = &mut SeededEntropy::new(u64::from(n));
    let key = DocumentKey::generate(entropy).expect("a key");
    let set = key.sign(&TEAM_LOG_DOMAIN, text, entropy);
    set.expect("a signature")
}

/// The set of signatures of a device is here the hash that [`FakeScheme`] makes with the first 32 bytes of the public key. What the metadata group signs has
/// real signatures.
pub struct Sets;

impl SignatureVerifier for Sets {
    fn verify(
        &self,
        alg: SigAlg,
        public_key: &[u8],
        preimage: &[u8],
        sig: &[u8],
    ) -> Result<(), VerifyError> {
        match alg {
            SigAlg::Set(_) => {
                let key = public_key.get(..KeyId::LEN).ok_or(VerifyError::BadKey)?;
                let faked = FakeScheme.verify(SigAlg::Ed25519, key, preimage, sig);
                faked.or_else(|_| document_verifier().verify(alg, public_key, preimage, sig))
            }
            // Nobody here has a key of the old kind alone.
            SigAlg::Ed25519 | SigAlg::MlDsa65 | SigAlg::EcdsaP256 => {
                Err(VerifyError::Unsupported(alg))
            }
        }
    }
}

/// The id of key `number` of a space, as the entries of these tests name it.
pub fn id_of_key(number: u32) -> KeyId {
    let mut id = [1; KeyId::LEN];
    id[..4].copy_from_slice(&number.to_be_bytes());
    KeyId::from_bytes(id)
}

/// Key `number` of the space for whoever has this public key, sealed by the laptop of Alice.
pub fn wrapped(kind: WrapKind, recipient: KeyId, number: u32) -> WrappedKey {
    let named = NamedSpaceKey {
        space: SPACE,
        epoch: epoch(number),
        id: id_of_key(number),
    };
    let (epoch, to) = (named.epoch, recipient);
    let about = match kind {
        WrapKind::Older => named.ctx(&WrapName::Older { epoch, to }),
        WrapKind::SpaceKey
        | WrapKind::MemberKey
        | WrapKind::GroupKey
        | WrapKind::Escrow
        | WrapKind::Names
        | WrapKind::Recovery => named.ctx(&WrapName::Key { epoch, to }),
    };
    WrappedKey {
        kind,
        epoch,
        recipient,
        of: KeyOf::Space { space: SPACE },
        envelope: envelope(&about, ALICE, &recipient),
    }
}

/// An envelope that says this on its outside (`azlin_keys::strong::StrongEnvelope::to_bytes`). Its inside is empty and nobody signed it, because the
/// group looks at neither.
pub fn envelope(about: &Ctx, by: u8, to: &KeyId) -> Envelope {
    let suite = new_key_suite();
    let to = to.as_bytes().first_chunk().expect("32 bytes");
    let sealed = Header::new(HeaderKind::Envelope, 1, suite, SealedTo(*to)).to_bytes();
    let nobody = SigSet {
        suite,
        records: Vec::new(),
    };
    let nobody = nobody.to_bytes();
    let text = about.to_string();
    let length = |bytes: &[u8]| u32::try_from(bytes.len()).expect("short").to_be_bytes();
    let device = device(by);
    let bytes = [
        b"AZLS\x01".as_slice(),
        device.as_bytes(),
        &length(text.as_bytes())[2..],
        text.as_bytes(),
        &length(&sealed),
        &sealed,
        &length(&nobody),
        &nobody,
    ];
    Envelope::new(bytes.concat()).expect("a short envelope")
}

/// The same key, sealed by the laptop of somebody else.
pub fn sealed_by(n: u8, key: WrappedKey) -> WrappedKey {
    let sealed = StrongEnvelope::from_bytes(&Strength::strongest(), key.envelope.as_bytes());
    let sealed = sealed.expect("an envelope");
    WrappedKey {
        envelope: envelope(sealed.ctx(), n, &key.recipient),
        ..key
    }
}

/// Key `number`, wrapped to the next one.
pub fn link(number: u32) -> WrappedKey {
    wrapped(WrapKind::Older, KeyId::from_bytes([0x77; 32]), number)
}

pub fn create(history: HistoryMode) -> SpaceOp {
    create_a(SpaceKind::Shared, history)
}

pub fn create_a(kind: SpaceKind, history: HistoryMode) -> SpaceOp {
    SpaceOp::Create {
        kind,
        history,
        first_manager: member(ALICE),
        key_id: id_of_key(1),
    }
}

/// The company of Dora and Fred.
pub fn doras() -> Company {
    let mut company = Company::new(2);
    for n in [DORA, FRED] {
        company.lets_in(ALICE, n, Role::Member, &[]);
    }
    company
}

/// Alice's space, with Dora as an editor in it. She has no wrap yet.
pub fn with_dora(theirs: &Company) -> Bed {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.reads(theirs, &[DORA, FRED]);
    bed.lets_a_guest_in(theirs, DORA, GrantRole::Editor);
    bed
}

/// Somebody of another company, as the list names him.
pub fn guest(of: &Company, n: u8) -> Grantee {
    Grantee::External {
        account: of.account(),
        member: member(n),
    }
}

/// The order that lets a guest in. Whoever signs it has read the whole log of his company.
pub fn invites(of: &Company, n: u8, role: GrantRole) -> SpaceOp {
    SpaceOp::Grant {
        to: GrantTo::Guest {
            account: of.account(),
            member: member(n),
            first_entry: of.first_entry(),
            log: of.place(),
        },
        role,
        cap_bytes: None,
        payer: Payer::Owner,
    }
}

/// `grantee` as the entry names him. A guest is let in with [`invites`]: his entry names the log of his company.
pub fn grant(grantee: Grantee, role: GrantRole) -> SpaceOp {
    let to = match grantee {
        Grantee::Member(member) => GrantTo::Member(member),
        Grantee::Group(group) => GrantTo::Group(group),
        Grantee::Capability(hash) => GrantTo::Capability(hash),
        Grantee::External { account, member } => GrantTo::Guest {
            account,
            member,
            first_entry: Hash48::from_bytes([3; 48]),
            log: Place {
                seq: ChainSeq::MIN,
                hash: Hash48::from_bytes([3; 48]),
                restores: RestoreEpoch::ZERO,
            },
        },
    };
    SpaceOp::Grant {
        to,
        role,
        cap_bytes: None,
        payer: Payer::Owner,
    }
}

pub fn revoke(grantee: Grantee) -> SpaceOp {
    SpaceOp::Revoke { grantee }
}

pub fn rekey(number: u32, after: UpTo) -> SpaceOp {
    SpaceOp::Rekey {
        epoch: epoch(number),
        key_id: id_of_key(number),
        reason: RekeyReason::Manual,
        after,
        ends: None,
        guests: None,
    }
}

/// An entry of a space's log.
pub fn point(number: u64) -> LogPoint {
    LogPoint {
        number: EntryNumber::new(number).expect("a number from 1 on"),
        hash: Hash48::from_bytes([u8::try_from(number % 251).expect("below 251"); 48]),
    }
}

/// The message that carries such an entry.
pub const fn message(op: &SpaceOp) -> Message {
    match op {
        SpaceOp::Create { .. } => Message::SpaceCreate,
        SpaceOp::Grant { .. } => Message::GrantSet,
        SpaceOp::Revoke { .. } | SpaceOp::Stop { .. } => Message::GrantRevoke,
        SpaceOp::Rekey { .. } | SpaceOp::LogEndAdd { .. } => Message::SpaceKeyRotate,
        SpaceOp::History { .. } => Message::SpaceHistorySet,
        SpaceOp::Keep(_) => Message::RetentionSet,
        SpaceOp::RequestSet(_) => Message::RequestCreate,
        SpaceOp::RequestEnd { .. } => Message::RequestRevoke,
    }
}

pub const MESSAGES: [Message; 8] = [
    Message::SpaceCreate,
    Message::SpaceKeyRotate,
    Message::SpaceHistorySet,
    Message::GrantSet,
    Message::GrantRevoke,
    Message::RetentionSet,
    Message::RequestCreate,
    Message::RequestRevoke,
];

/// An entry with its keys, sent with its own message.
pub fn sent(op: &SpaceOp, entry: SpaceEntry, keys: Vec<WrappedKey>) -> Sent {
    Sent {
        message: message(op),
        account: account(),
        space: SPACE,
        change: change(entry, keys),
    }
}

/// An entry with its keys, as the message brings it.
pub fn change(entry: SpaceEntry, keys: Vec<WrappedKey>) -> SpaceChange {
    SpaceChange {
        entry,
        keys: List::new(keys).expect("not more than 1,000 keys"),
        ends: Setting::Unset,
        guests: Setting::Unset,
    }
}

/// What a server hands in with every order, with these teams and lists in its memory.
pub fn checks<'a>(teams: &'a RecentTeams, spaces: &'a dyn SpaceStates) -> Checks<'a> {
    Checks {
        signatures: &Sets,
        teams,
        spaces,
        ..CHECKS
    }
}

/// The key with this number did not come for somebody whose own key has this id.
pub fn no_key_for(to: &Grantee, recipient: KeyId, number: u32) -> KeyRefused {
    KeyRefused::NotThere {
        space: SPACE,
        to: KeyFor::Somebody(*to),
        place: WrapPlace {
            epoch: epoch(number),
            kind: WrapKind::SpaceKey,
            recipient,
        },
    }
}

/// Key `number` did not come, sealed to the newest one.
pub fn no_link(number: u32, newest: u32) -> KeyRefused {
    KeyRefused::NotThere {
        space: SPACE,
        to: KeyFor::LaterKey,
        place: WrapPlace {
            epoch: epoch(number),
            kind: WrapKind::Older,
            recipient: id_of_key(newest),
        },
    }
}

/// One refusal of each kind.
pub fn every_refusal() -> Vec<Refused> {
    let places = Places {
        team: Some(Place {
            seq: ChainSeq::new(4),
            hash: Hash48::from_bytes([4; 48]),
            restores: RestoreEpoch::new(1),
        }),
        space: None,
    };
    let keys = [
        no_key_for(&person(BOB), id_of_key(2), 2),
        no_link(1, 2),
        KeyRefused::NotNeeded { epoch: epoch(3) },
        KeyRefused::OfSomethingElse { epoch: epoch(4) },
        KeyRefused::NotAnyMore(person(DAVE)),
        KeyRefused::NobodyOpens { epoch: epoch(6) },
        KeyRefused::Envelope(Unsound {
            epoch: epoch(5),
            why: WhyUnsound::Signer,
        }),
    ];
    let lists = [
        ListSays::NoEntry,
        ListSays::Signature,
        ListSays::Role,
        ListSays::Quorum,
        ListSays::NoPasskey,
        ListSays::Policy,
        ListSays::NoSuchPerson,
        ListSays::LastManager,
        ListSays::Full,
        ListSays::Archived,
        ListSays::NotKnown,
    ];
    let own = [
        Refused::NotAnEntry(NotAnEntry::Text),
        Refused::NotAnEntry(NotAnEntry::SignedByAWayBack),
        Refused::OtherSpace,
        Refused::OtherMessage,
        Refused::NumberTaken,
        Refused::NoSpace,
        Refused::NotNewest {
            seq: ChainSeq::new(3),
            hash: Hash48::from_bytes([3; 48]),
        },
        Refused::ReadOn(places),
        Refused::OtherAccount,
        Refused::NotAFamily,
        Refused::SpacesFull(SpacesFull::OfOne),
        Refused::SpacesFull(SpacesFull::OfAll),
        Refused::NoTeam,
        Refused::Ends(LogNames {
            logs: List::new(vec![LogName::from_bytes([1; 16])]).expect("one log"),
        }),
        Refused::Account(AccountSays::Closed),
        Refused::NamesOldFiles(no_head()),
        Refused::WriterNotKnown,
        Refused::TimeNotAgreed(TimeNotAgreed),
    ];
    let own = own.into_iter();
    own.chain(keys.map(Refused::Key))
        .chain(lists.map(Refused::List))
        .collect()
}

/// What a refused key names in a space without files.
pub const fn no_head() -> HeadIs {
    HeadIs {
        restores: RestoreEpoch::ZERO,
        at: None,
        value: Vec::new(),
    }
}

/// A registry with the account of Alice.
pub struct Bed {
    pub reg: MemRegistry,
    /// The lists that this server has in its memory.
    pub memory: RecentSpaces,
    pub now: u64,
    /// Whether the servers agree on that time.
    pub sure: Sure,
    /// The teams that this server has in its memory. One that comes back from a copy starts with an empty one.
    pub teams: &'static RecentTeams,
    index: u64,
}

impl Bed {
    /// Alice has opened an account of this kind and is alone in it.
    pub fn alone(kind: AccountKind) -> Bed {
        let mut bed = Bed {
            reg: MemRegistry::new(),
            memory: RecentSpaces::new(10_000),
            now: TODAY,
            sure: Sure::Agreed,
            teams: &TEAMS,
            index: 1,
        };
        let row = Fixture::new().account_row(account(), kind);
        bed.reg.seed(&[Change::PutAccount(row)]);
        let genesis = Op::Genesis {
            owner: member(ALICE),
            device: device(ALICE),
            member_keys: keys(200 + ALICE),
            device_keys: keys(ALICE),
            random: RANDOM,
            policy: Policy::defaults(kind),
            names_key: KeyId::from_bytes([0x4E; KeyId::LEN]),
        };
        bed.team_adds(ALICE, &[], genesis);
        bed.person_has_the_row(ALICE, MemberState::Active);
        bed.has_the_row(ALICE, ALICE, DeviceState::Active);
        bed
    }

    /// Alice, Bob, Carol and Dave, the group of Bob and Carol, and no space yet.
    pub fn before() -> Bed {
        let mut bed = Bed::alone(AccountKind::Team);
        for n in [BOB, CAROL, DAVE] {
            bed.joins(n);
        }
        let sales = Op::GroupCreate {
            group: group(SALES),
            parent: None,
        };
        bed.team_adds(ALICE, &[], sales);
        for n in [BOB, CAROL] {
            bed.puts(n, SALES, true);
        }
        bed.gives_a_group_its_key(SALES, 1);
        bed
    }

    /// Alice has made the space.
    pub fn new(history: HistoryMode) -> Bed {
        let mut bed = Bed::before();
        let first = bed.key_for(&person(ALICE), 1);
        bed.does(ALICE, create(history), vec![first]);
        bed
    }

    // ---- the team ----

    /// The next entry of the team log, signed by the laptop of `by`.
    pub fn team_adds(&mut self, by: u8, cosigners: &[u8], op: Op) {
        let account = account();
        let before = self.reg.log_mark(&account, &LogOf::Team);
        let before = before.expect("a registry that answers");
        let head = before.as_ref().map(|_| self.team_place());
        let entry = DecodedEntry {
            account,
            seq: head.map_or(ChainSeq::MIN, |head| head.seq.next().expect("a short log")),
            prev: head.map_or(Hash48::ZERO, |head| head.hash),
            at: at(self.now),
            epoch: head.map_or(RestoreEpoch::ZERO, |head| head.restores),
            signer: Signer::Device(device(by)),
            op,
            names: None,
        };
        let bytes = entry_bytes(&entry).expect("a short entry");
        let along = cosigners.iter().map(|n| Cosigner {
            by: CosignedBy::Device { device: device(*n) },
            signatures: signs_along(*n, &bytes),
        });
        let whole = TeamEntry {
            entry: TeamEntryBytes::new(bytes.clone()).expect("a short entry"),
            signatures: signatures(by, &bytes),
            cosigners: List::new(along.collect()).expect("a few people"),
            passkeys: List::new(Vec::new()).expect("nobody"),
            names: Setting::Unset,
        };
        let row = EntryRow {
            account,
            key: EntryKey {
                log: LogOf::Team,
                seq: entry.seq,
            },
            time: at(self.now),
            hash: azlin_teamlog::entry_hash(&bytes),
            entry: whole.encode().expect("a message with small fields"),
        };
        let mark = LogMark::after(before.as_ref(), &row, None);
        self.commits(&[Change::AddEntry(row), Change::PutLogMark(mark)]);
        self.now += 10;
    }

    pub fn joins(&mut self, n: u8) {
        self.joins_by(ALICE, n);
    }

    /// `by` invites him.
    pub fn joins_by(&mut self, by: u8, n: u8) {
        let secret = InviteSecret([n; 32]);
        let invite = Op::MemberInvite {
            member: member(n),
            kind: MemberKind::Person,
            role: Role::Member,
            invite_hash: azlin_teamlog::invite_hash(&secret),
            groups: std::collections::BTreeSet::new(),
            app: None,
        };
        self.team_adds(by, &[], invite);
        let join = Op::MemberJoin {
            member: member(n),
            device: device(n),
            member_keys: keys(200 + n),
            device_keys: keys(n),
            secret,
        };
        self.team_adds(n, &[by], join);
        self.person_has_the_row(n, MemberState::Active);
        self.has_the_row(n, n, DeviceState::Active);
    }

    /// What the row of a person says.
    pub fn person_has_the_row(&mut self, n: u8, state: MemberState) {
        let role = match n {
            ALICE => AccountRole::Owner,
            _ => AccountRole::Member,
        };
        let row = Fixture::new().member_row(account(), member(n), role, state);
        self.commits(&[Change::PutMember(row)]);
    }

    /// What the row of a device says. An order that touches the team log writes it, and here a test does.
    pub fn has_the_row(&mut self, n: u8, of: u8, state: DeviceState) {
        let row = Fixture::new().device_row(account(), member(of), device(n), state);
        self.commits(&[Change::PutDevice(row)]);
    }

    pub fn puts(&mut self, n: u8, into: u8, present: bool) {
        let op = Op::GroupMember {
            group: group(into),
            member: member(n),
            present,
        };
        self.team_adds(ALICE, &[], op);
    }

    /// He stays in the group until this time.
    pub fn ends_in_group(&mut self, n: u8, of: u8, ends: u64) {
        let op = Op::GroupRole {
            group: group(of),
            member: member(n),
            role: GroupRole::Member,
            ends: Some(at(ends)),
        };
        self.team_adds(ALICE, &[], op);
    }

    /// This server reads the log of another company up to now. `there` have an account and a laptop in it by the rows beside the log.
    pub fn reads(&mut self, company: &Company, there: &[u8]) {
        let account = company.account();
        let fixture = Fixture::new();
        let row = fixture.account_row(account, AccountKind::Team);
        let mut changes = vec![Change::PutAccount(row)];
        let mut mark = None;
        for (sent, entry) in company.log() {
            let row = EntryRow {
                account,
                key: EntryKey {
                    log: LogOf::Team,
                    seq: entry.seq,
                },
                time: entry.at,
                hash: entry.hash,
                entry: sent.encode().expect("a short entry"),
            };
            mark = Some(LogMark::after(mark.as_ref(), &row, None));
            changes.push(Change::AddEntry(row));
        }
        changes.push(Change::PutLogMark(LogMark {
            settled: company.now(),
            ..mark.expect("a first entry")
        }));
        for n in there {
            let (id, laptop) = (member(*n), device(*n));
            let person = fixture.member_row(account, id, AccountRole::Member, MemberState::Active);
            let laptop = fixture.device_row(account, id, laptop, DeviceState::Active);
            changes.extend([Change::PutMember(person), Change::PutDevice(laptop)]);
        }
        self.reg.seed(&changes);
    }

    /// Alice lets a guest in. No passkey signed it, so it counts a day later, and he has no wrap yet.
    pub fn lets_a_guest_in(&mut self, of: &Company, n: u8, role: GrantRole) {
        self.does(ALICE, invites(of, n, role), Vec::new());
        self.now += A_DAY;
        self.does_the_regular_work();
    }

    pub fn leaves(&mut self, n: u8) {
        self.team_adds(ALICE, &[], Op::MemberRemove { member: member(n) });
    }

    pub fn gives_a_group_its_key(&mut self, n: u8, number: u32) {
        let op = Op::GroupRekey {
            group: group(n),
            keys: group_key(n, number),
        };
        self.team_adds(ALICE, &[], op);
    }

    pub fn team(&self) -> Arc<TeamState> {
        let team = team_now(&self.reg, self.teams, &account(), at(self.now));
        team.expect("a team log that can be read")
    }

    /// The newest place of the team log.
    pub fn team_place(&self) -> Place {
        let team = self.team();
        let head = team.head().expect("a first entry");
        Place {
            seq: head.seq,
            hash: head.hash,
            restores: team.tip().epoch(),
        }
    }

    // ---- the space ----

    pub fn commits(&mut self, changes: &[Change]) {
        self.reg.commit(changes).expect("rows that fit");
        self.index += 1;
    }

    /// The list as a server without a memory works it out.
    pub fn list_of(&self, space: SpaceId) -> Option<Arc<SpaceState>> {
        let list = list_now(&self.reg, &NoMemory, &account(), &space);
        list.expect("a list that can be read")
    }

    pub fn list(&self) -> Arc<SpaceState> {
        self.list_of(SPACE).expect("a space")
    }

    /// How far the two lists go.
    pub fn places(&self) -> Places {
        let list = self.list_of(SPACE);
        let head = list.as_ref().and_then(|list| list.chain_head());
        Places {
            team: Some(self.team_place()),
            space: head.map(|head| Place {
                seq: head.seq,
                hash: head.hash,
                restores: self.team().tip().epoch(),
            }),
        }
    }

    /// What this member gets of the keys.
    pub fn may_fetch(&self, n: u8) -> Result<MayFetch, NoRight> {
        let reader = Reader {
            account: account(),
            member: member(n),
        };
        may_fetch(&reader, &self.list(), &self.team(), at(self.now))
    }

    /// Who should have the newest key and misses it. `None`: whoever asks has no device.
    pub(super) fn who_misses(
        &self,
        asks: Option<&Bringer<'_>>,
        after: Option<&MissingWrap>,
        most: usize,
    ) -> Result<(Vec<MissingWrap>, Rest), StoreError> {
        let (list, team, now) = (self.list(), self.team(), at(self.now));
        let newest = list.key_epoch().expect("a first key");
        let whom = who_should_have(&list, newest).map(|grant| grant.grantee);
        let guests = OtherAccounts::new(&self.reg, self.teams, account(), now);
        let receivers = Receivers::of(whom, &team, &guests, now)?;
        missing(&self.reg, &list, &receivers, asks, after, most)
    }

    /// The next entry of the list, signed by the laptop of `by`, which has read the whole team log.
    pub fn entry(&self, by: u8, op: SpaceOp) -> SpaceEntry {
        self.entry_in(SPACE, by, op, self.team_place())
    }

    pub fn entry_in(&self, space: SpaceId, by: u8, op: SpaceOp, team: Place) -> SpaceEntry {
        self.entry_after(self.team().tip().epoch(), space, by, op, team)
    }

    /// An entry that says it was written after this restore of the storage.
    pub fn entry_after(
        &self,
        epoch: RestoreEpoch,
        space: SpaceId,
        by: u8,
        op: SpaceOp,
        team: Place,
    ) -> SpaceEntry {
        let head = self.list_of(space).and_then(|list| list.chain_head());
        let text = EntryText {
            space,
            seq: head.map_or(ChainSeq::MIN, |head| head.seq.next().expect("a short list")),
            prev: head.map_or(Hash48::ZERO, |head| head.hash),
            epoch,
            signer: device(by),
            team,
            op,
        };
        let bytes = text.preimage().expect("a short entry");
        SpaceEntry {
            signatures: signatures(by, &bytes),
            entry: SpaceEntryBytes::new(bytes).expect("a short entry"),
            cosigners: List::new(Vec::new()).expect("nobody"),
            passkeys: List::new(Vec::new()).expect("nobody"),
        }
    }

    /// The order comes to a server with this memory. Nothing is written yet.
    pub fn applies(
        &self,
        rows: &impl RegistryRead,
        spaces: &dyn SpaceStates,
        cmd: &SpacesCmd,
    ) -> Result<Applied<Answer>, ApplyError> {
        let entry = Entry {
            ctx: self.ctx(),
            checks: &checks(self.teams, spaces),
        };
        crate::dispatch::apply(rows, &entry, &Command::Spaces(cmd.clone()))
    }

    fn ctx(&self) -> ApplyCtx {
        ApplyCtx {
            sure: self.sure,
            ..Fixture::new().ctx(self.index, self.now)
        }
    }

    /// The regular work comes to this list. Nothing is written yet.
    pub fn ends_waits(
        &self,
        rows: &impl RegistryRead,
        spaces: &dyn SpaceStates,
    ) -> Result<Applied<()>, ApplyError> {
        let entry = Entry {
            ctx: self.ctx(),
            checks: &checks(self.teams, spaces),
        };
        end_waits(rows, &entry, &account(), &SPACE)
    }

    /// The regular work of the group, for this list.
    pub fn does_the_regular_work(&mut self) {
        let applied = self.ends_waits(&self.reg, &self.memory);
        self.commits(&applied.expect("a registry that answers").changes);
        self.now += 10;
    }

    /// Somebody gets the right to manage. No passkey signed it, so it counts a day later.
    pub fn makes_a_manager(&mut self, n: u8) {
        self.does(ALICE, grant(person(n), GrantRole::Manager), Vec::new());
        self.now += A_DAY;
        self.does_the_regular_work();
    }

    /// The order comes, and its rows are written.
    pub fn gives(&mut self, sent: &Sent) -> Result<Added, Refused> {
        let cmd = SpacesCmd::Change(sent.clone());
        let applied = self
            .applies(&self.reg, &self.memory, &cmd)
            .expect("a registry that answers");
        self.commits(&applied.changes);
        self.now += 10;
        match applied.reply {
            Answer::Spaces(SpacesReply::Added(added)) => {
                // This server goes on with the list that it has worked out. Another one reads it from the rows, and it is the same.
                let space = sent.space;
                let kept = list_now(&self.reg, &self.memory, &account(), &space);
                let kept = kept.expect("a list that can be read").expect("a space");
                let read = self.list_of(space).expect("a space");
                assert_eq!(kept.state_hash(), read.state_hash(), "{sent:?}");
                Ok(added)
            }
            Answer::Spaces(SpacesReply::Refused(why)) => {
                assert!(applied.changes.is_empty(), "{why}, and it wrote something");
                assert!(applied.events.is_empty(), "{why}, and somebody hears of it");
                Err(why)
            }
            other => panic!("no answer of a list: {other:?}"),
        }
    }

    /// Keys come without an entry. The answer says for each one what became of it.
    pub fn brings(&mut self, by: u8, keys: Vec<WrappedKey>) -> Vec<WrapAdded> {
        let said = self.says_of_keys(by, by, keys, Vec::new());
        said.outcomes.into_vec()
    }

    /// Somebody makes a space with this number, for himself alone.
    pub fn begins_a_space(&mut self, by: u8, space: SpaceId) -> Result<Added, Refused> {
        let op = SpaceOp::Create {
            kind: SpaceKind::Shared,
            history: HistoryMode::Full,
            first_manager: member(by),
            key_id: id_of_key(1),
        };
        let recipient = self.key_of(&person(by)).expect("a key of his own");
        let (epoch, to) = (epoch(1), recipient);
        let named = NamedSpaceKey {
            space,
            epoch,
            id: id_of_key(1),
        };
        let about = named.ctx(&WrapName::Key { epoch, to });
        let key = WrappedKey {
            kind: WrapKind::SpaceKey,
            epoch,
            recipient,
            of: KeyOf::Space { space },
            envelope: envelope(&about, by, &recipient),
        };
        let entry = self.entry_in(space, by, op.clone(), self.team_place());
        let first = sent(&op, entry, vec![key]);
        self.gives(&Sent { space, ..first })
    }

    /// The laptop of `by` says that the wrap at this place does not open.
    pub fn calls_damaged(&mut self, by: u8, at: WrapAt) -> CalledDamaged {
        let said = self.says_of_keys(by, by, Vec::new(), vec![at]);
        match said.damaged.as_slice() {
            [one] => *one,
            other => panic!("an answer for one place: {other:?}"),
        }
    }

    /// One message with new keys and with places of keys that do not open. It comes from this device of the person.
    pub fn says_of_keys(
        &mut self,
        by: u8,
        with: u8,
        keys: Vec<WrappedKey>,
        damaged: Vec<WrapAt>,
    ) -> WrapsAdded {
        let who = Who {
            account: account(),
            member: member(by),
            device: Some(device(with)),
        };
        self.says(&who, keys, damaged)
    }

    /// The same from somebody of any account.
    pub fn says(&mut self, who: &Who, keys: Vec<WrappedKey>, damaged: Vec<WrapAt>) -> WrapsAdded {
        let new = NewKeys {
            account: who.account,
            member: who.member,
            device: who.device.expect("somebody with a device"),
            keys: NewWraps {
                keys: List::new(keys).expect("a few keys"),
                damaged: List::new(damaged).expect("a few places"),
            },
        };
        let applied = self
            .applies(&self.reg, &self.memory, &SpacesCmd::KeysAdd(new))
            .expect("a registry that answers");
        self.commits(&applied.changes);
        self.now += 10;
        match applied.reply {
            Answer::Spaces(SpacesReply::Keys(said)) => said,
            other => panic!("no answer about keys: {other:?}"),
        }
    }

    /// An entry comes with its own message.
    pub fn sends(
        &mut self,
        op: &SpaceOp,
        entry: SpaceEntry,
        keys: Vec<WrappedKey>,
    ) -> Result<Added, Refused> {
        self.gives(&sent(op, entry, keys))
    }

    pub fn tries(&mut self, by: u8, op: SpaceOp, keys: Vec<WrappedKey>) -> Result<Added, Refused> {
        let entry = self.entry(by, op.clone());
        self.sends(&op, entry, keys)
    }

    /// The change is taken.
    pub fn does(&mut self, by: u8, op: SpaceOp, keys: Vec<WrappedKey>) {
        let what = format!("{op:?}");
        match self.tries(by, op, keys) {
            Ok(added) => assert_eq!(added.again, Again::Now, "{what}"),
            Err(why) => panic!("{by} cannot do {what}: {why}"),
        }
    }

    pub fn is_refused(&mut self, by: u8, op: SpaceOp, keys: Vec<WrappedKey>) -> Refused {
        let what = format!("{op:?}");
        match self.tries(by, op, keys) {
            Err(why) => why,
            Ok(added) => panic!("{by} may do {what}: {added:?}"),
        }
    }

    /// The public key to which something for somebody is wrapped now. `None`: he has no good one.
    pub fn key_of(&self, to: &Grantee) -> Option<KeyId> {
        let whom = match to {
            Grantee::Member(member) => SealsTo::Member(*member),
            Grantee::Group(group) => SealsTo::Group(*group),
            Grantee::External { .. } | Grantee::Capability(_) => return None,
        };
        let team = self.team();
        let keys = team.keys_now(at(self.now)).expect("the whole log");
        match keys.of(whom) {
            NewestKey::Good { id } => Some(id),
            NewestKey::Due | NewestKey::NoneYet | NewestKey::Nobody => None,
        }
    }

    pub fn key_for(&self, to: &Grantee, number: u32) -> WrappedKey {
        let recipient = self.key_of(to).expect("somebody with a key");
        wrapped(WrapKind::SpaceKey, recipient, number)
    }

    /// Alice lets somebody in and gives him the newest key. In a space without a look back he waits for the next one.
    pub fn lets_in(&mut self, to: Grantee, role: GrantRole) {
        let list = self.list();
        let newest = list.key_epoch().expect("a first key").get();
        let keys = match list.history().expect("a space") {
            HistoryMode::Full => vec![self.key_for(&to, newest)],
            HistoryMode::Forward => Vec::new(),
        };
        self.does(ALICE, grant(to, role), keys);
    }

    /// The keys that have to come with key `number`: one for everybody who reads and can get one, and the key before it.
    pub fn keys_of(&self, number: u32) -> Vec<WrappedKey> {
        let list = self.list();
        let readers = list.active_grants().filter(|grant| grant.reads());
        let wraps = readers.filter_map(|grant| self.key_of(&grant.grantee));
        let mut keys: Vec<WrappedKey> = wraps
            .map(|id| wrapped(WrapKind::SpaceKey, id, number))
            .collect();
        match list.history() {
            Some(HistoryMode::Full) => keys.push(link(number - 1)),
            Some(HistoryMode::Forward) | None => {}
        }
        keys
    }

    /// Alice gives the space its next key, after this entry of its files.
    pub fn gets_a_key(&mut self, after: UpTo) {
        let number = self.list().key_epoch().expect("a first key").get() + 1;
        let keys = self.keys_of(number);
        self.does(ALICE, rekey(number, after), keys);
    }

    /// Somebody's laptop moved the head of the space to this entry.
    pub fn moves_the_head(&mut self, by: u8, number: u64) {
        let suite = new_key_suite();
        let (_, length) = bundle_lens(suite).expect("the suite for new keys");
        let signer = SignerPublic::new(suite, &vec![by; length]).expect("the right length");
        self.head_goes_to(
            number,
            Author {
                home: Home::Here,
                member: member(by),
                device: device(by),
                signer: signer.id(),
            },
        );
    }

    /// The laptop of a guest moved it. He had read the log of his company up to now.
    pub fn a_guest_moves_the_head(&mut self, of: &Company, by: u8, number: u64) {
        self.head_goes_to(
            number,
            Author {
                home: Home::Elsewhere {
                    account: of.account(),
                    log: of.place().seq,
                },
                member: member(by),
                device: device(by),
                signer: of.signer(&device(by)).id(),
            },
        );
    }

    fn head_goes_to(&mut self, number: u64, author: Author) {
        let entry = point(number);
        let moved = Moved { entry, author };
        let changes = super::heads::moved(&self.reg, account(), SPACE, moved);
        self.commits(&changes.expect("a registry that answers"));
    }

    // ---- the rows ----

    pub fn row(&self, key: SpaceRowKey) -> Option<SpaceFact> {
        let row = self.reg.space_row(&account(), &key);
        row.expect("a registry that answers").map(|row| row.fact)
    }

    /// Every row of the space.
    pub fn rows(&self) -> Vec<SpaceRowOf> {
        let mut rows = Vec::new();
        let read =
            crate::space_rows::each_space_row(&self.reg, &account(), SpaceRowKey::Root, |row| {
                rows.push(row);
                Ok::<_, crate::error::StoreError>(crate::space_rows::Further::Yes)
            });
        read.expect("a registry that answers");
        rows
    }

    /// The places of the keys that lie there for somebody.
    pub fn keys_that_lie_there(&self, to: &Grantee) -> Vec<WrapPlace> {
        let mine = crate::space_rows::KeyFor::Somebody(*to);
        let rows = self.rows().into_iter();
        rows.filter_map(|row| match row.fact {
            SpaceFact::Key(_, row) if row.to == mine => Some(row.key.place()),
            SpaceFact::Root(_)
            | SpaceFact::Now(_)
            | SpaceFact::Grant(..)
            | SpaceFact::Key(..)
            | SpaceFact::Took(..)
            | SpaceFact::Moved(..) => None,
        })
        .collect()
    }

    /// The numbers of the keys that lie there for somebody.
    pub fn numbers_for(&self, to: &Grantee) -> Vec<u32> {
        let places = self.keys_that_lie_there(to).into_iter();
        places.map(|place| place.epoch.get()).collect()
    }
}
