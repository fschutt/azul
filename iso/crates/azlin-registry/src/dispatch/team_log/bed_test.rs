//! What the tests of the team log stand on: an account whose log is made of signed entries. The keys, the signatures and the sealed keys are
//! real.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use azlin_cluster_map::fixture::{even, grid, map_key, pay_at};
use azlin_cluster_map::map::{Rule, SignUp};
use azlin_escalate_e2::people::{party, Dice, Passkey};
use azlin_keys::strong::hierarchy::group_ctx;
use azlin_keys::strong::names::NamesKey;
use azlin_keys::strong::person::{PersonKey, WrapName};
use azlin_keys::strong::{sign_of, Ctx, KeyBundle, StrongKeys, Target, STRONG_SUITE};
use azlin_keys::{strong, Epoch, KeyId, Span, UnixTime};
use azlin_policy::Policy;
use azlin_regbase::{
    document_verifier, AccountId, AnchorSet, ClientVersion, CosignedBy, Cosigner, DayStart,
    DeviceId, DocumentKey, EntitlementState, Features, LeaderTime, MemberId, RegionSet, SealPublic,
    SignatureSet, SignedBytes, StrongColumns, UserGroupId, Way,
};
use azlin_seams::{
    AccountKind, ByteCount, ChainSeq, Hash48, MemberKind, RestoreEpoch, SetVerifier,
};
use azlin_teamlog::{
    account_number, canonical_of, entry_bytes, entry_hash, invite_hash, names_hash, AccountRandom,
    CarriedOrder, DecodedEntry, InviteSecret, NextMemberKeys, Op, OpName, PasskeyParty, PublicKeys,
    Role, Signer, TeamState, WayKeys, Which, Wipe, TEAM_LOG_DOMAIN,
};
use azlin_wire::ids::Voucher;
use azlin_wire::values::{Envelope, List, SealedNames, Setting, Signatures, TeamEntryBytes};
use azlin_wire::verbs::{
    CalledDamaged, KeyOf, KeysOf, MissingWrap, SpaceKeyGet, TeamChange, TeamEntry, WrapAdded,
    WrapKind, WrappedKey,
};
use azul_crypto::policy::Policy as SealingRules;

use super::door::{look_at, Stays};
use super::due::{settle_due, TeamsSettled};
use super::later;
use super::new_account::lies_under;
use super::state::{team_now, TeamStates};
use super::{AddsAs, Append, NotAdded, RecentTeams, TeamLogCmd, TeamLogReply};
use crate::account::{EntitlementError, EntitlementFacts, EntitlementVerifier};
use crate::apply::{Applied, ApplyCtx, Sure};
use crate::check::Who;
use crate::cluster_rows::{RevokedKeys, TakenMap};
use crate::dispatch::spaces::give::{given, Given, NotGiven};
use crate::dispatch::tests::support::{CHECKS, TODAY};
use crate::dispatch::tick::{tick, TickCmd, Ticked};
use crate::dispatch::{apply, Answer, Checks, Command, Entry};
use crate::entries::LogMark;
use crate::error::ApplyError;
use crate::rows::InvitationRow;
use crate::store::{Change, MemRegistry, PageLimit, RegistryRead};
use crate::team_rows::{TeamFact, TeamKeyOf, TeamRowKey, TeamRowOf};
use crate::testkit::{Fixture, SeededEntropy};

/// The owner. A key, a device and a person of the tests are named by a number: Alice has the numbers from 1 to 9.
pub const ALICE: u8 = 1;
pub const ALICES_LAPTOP: u8 = 2;
pub const ALICES_PHONE: u8 = 3;
pub const ALICES_PAPER: u8 = 4;
/// The key that she makes after her laptop was stolen.
pub const ALICES_NEXT_KEY: u8 = 5;
pub const ALICES_NEW_PAPER: u8 = 6;
pub const ALICES_TABLET: u8 = 7;

pub const BOB: u8 = 11;
pub const BOBS_LAPTOP: u8 = 12;
pub const BOBS_PAPER: u8 = 14;
pub const BOBS_NEXT_KEY: u8 = 15;

/// Nobody in the account has this one.
pub const MALLORY: u8 = 21;

/// The key with which the admins open the files of somebody who has left.
pub const COMPANY: u8 = 31;
/// The key of the group "sales".
pub const SALES: u8 = 41;
/// The key of the group "europe".
pub const EUROPE: u8 = 42;
/// The key of a program that signs for the account, when somebody has let it in with a `delegate` entry.
pub const A_PROGRAM: u8 = 51;

const RANDOM: AccountRandom = AccountRandom::from_bytes([0x5a; AccountRandom::LEN]);

pub fn member(number: u8) -> MemberId {
    MemberId::from_bytes([number; 16])
}

pub fn device(number: u8) -> DeviceId {
    DeviceId::from_bytes([number; 16])
}

pub fn group(number: u8) -> UserGroupId {
    UserGroupId::from_bytes([number; 16])
}

pub fn at(secs: u64) -> LeaderTime {
    UnixTime::from_secs(TODAY + secs)
}

/// A day, in seconds.
pub const A_DAY: u64 = 86_400;

/// Somebody who signs and to whom something is sealed: a device, a person or a paper.
struct Keys {
    seeds: KeyBundle,
    strong: StrongKeys,
    sign: DocumentKey,
    public: PublicKeys,
}

impl Keys {
    fn of(number: u8) -> Keys {
        let seeds = KeyBundle::from_plaintext(&[number; 128]).expect("128 bytes");
        let strong = StrongKeys::from_bundle(&seeds).expect("keys of fixed seeds");
        let columns = strong.public().expect("keys of fixed seeds").to_bytes();
        let columns = StrongColumns::from_bytes(&columns).expect("two bundles");
        // The same key signs entries and wrapped keys.
        let signs = sign_of(&seeds.signer()).expect("keys of fixed seeds");
        let mut secret = STRONG_SUITE.0.to_be_bytes().to_vec();
        secret.extend_from_slice(&signs.to_bytes());
        Keys {
            public: PublicKeys::from_columns(columns).expect("a key that signs"),
            sign: DocumentKey::from_secret(&secret).expect("a key that signs"),
            strong,
            seeds,
        }
    }
}

/// The id under which something is sealed to these keys.
pub fn id(keys: &PublicKeys) -> KeyId {
    KeyId::of_sealing(keys.columns().suite(), keys.columns().kem_pub())
}

/// Whose finger lies on the passkey while an order is signed.
#[derive(Clone, Copy)]
pub enum Finger {
    /// A program could have sent the order.
    Nobodys,
    Alices,
}

/// An order, who signs it, and which devices sign along.
#[derive(Clone)]
pub struct Says {
    pub by: u8,
    pub along: Vec<u8>,
    pub finger: Finger,
    pub op: Op,
    /// The sealed name that goes along, for an order that gives somebody a name.
    pub called: Option<Vec<u8>>,
}

pub fn says(by: u8, op: Op) -> Says {
    Says {
        by,
        along: Vec::new(),
        finger: Finger::Nobodys,
        op,
        called: None,
    }
}

/// The same, and Alice puts her finger on her passkey.
pub fn alice_says(op: Op) -> Says {
    Says {
        finger: Finger::Alices,
        ..says(ALICES_LAPTOP, op)
    }
}

/// Who signs beside the signer: a device, or whoever has the paper in his hand.
fn beside(by: u8) -> CosignedBy {
    match signer(by) {
        Signer::Device(device) => CosignedBy::Device { device },
        Signer::Recovery { member, way } => CosignedBy::Recovery { member, way },
        other => panic!("nobody signs along like that: {other:?}"),
    }
}

/// Who signs with the key of this number: a printed paper, or a device.
fn signer(by: u8) -> Signer {
    let paper_of = |person| Signer::Recovery {
        member: member(person),
        way: Way::Code,
    };
    match by {
        ALICES_PAPER | ALICES_NEW_PAPER => paper_of(ALICE),
        BOBS_PAPER => paper_of(BOB),
        _ => Signer::Device(device(by)),
    }
}

/// The newest entry of a log.
pub type End = Option<(ChainSeq, Hash48)>;

/// A memory that has forgotten everything whenever somebody asks.
pub struct Forgets;

impl TeamStates for Forgets {
    fn at(&self, _: &LogMark) -> Option<Arc<TeamState>> {
        None
    }

    fn keep(&self, _: &LogMark, _: Arc<TeamState>) {}
}

/// The version of the program with which everybody works.
pub const PROGRAM: ClientVersion = ClientVersion::new(2, 1, 0);

/// The secret in the link that the operator has sent to somebody.
pub const LINK: Voucher = Voucher::from_bytes([0x4c; 32]);

/// The paper that the payments service has signed for whoever shows [`LINK`]: a team of five.
struct PaperForTheLink;

fn paper() -> SignedBytes {
    SignedBytes::from_slice(b"a team of five").expect("a short paper")
}

impl EntitlementVerifier for PaperForTheLink {
    fn verify(
        &self,
        _: &SignedBytes,
        _: &AccountId,
        _: &AnchorSet,
        _: LeaderTime,
    ) -> Result<EntitlementFacts, EntitlementError> {
        Err(EntitlementError::ForSomebodyElse)
    }

    fn invitation(
        &self,
        signed: &SignedBytes,
        secret_hash: &Hash48,
        _: &AnchorSet,
        _: LeaderTime,
    ) -> Result<EntitlementFacts, EntitlementError> {
        if *signed != paper() {
            return Err(EntitlementError::BadSignature);
        }
        if Some(*secret_hash) != lies_under(&LINK) {
            return Err(EntitlementError::ForSomebodyElse);
        }
        Ok(EntitlementFacts {
            kind: AccountKind::Team,
            seats: 5,
            quota: ByteCount::gib(100),
            retention: Span::days(30),
            features: Features::empty(),
            period_until: Some(last_day()),
            state: EntitlementState::Active,
            regions_allowed: RegionSet::empty(),
            issued_at: DayStart::of(at(0)),
            version: 1,
        })
    }
}

/// The day from which on nobody can use the invitation.
pub fn last_day() -> DayStart {
    DayStart::of(at(30 * A_DAY))
}

pub struct Bed {
    pub fx: Fixture,
    pub account: AccountId,
    pub end: End,
    /// The newest restore of the storage that the devices know, and that their entries name.
    pub restores: RestoreEpoch,
    /// Whether the servers agree how late it is.
    sure: Sure,
    /// The app draws an account of this kind.
    pub draws: AccountKind,
    teams: Box<dyn TeamStates>,
    keys: BTreeMap<u8, Keys>,
    signatures: SetVerifier,
    /// Alice has it, and it counts when it stands in the log ([`Bed::alice_gets_a_passkey`]).
    passkey: Passkey,
    /// For whom this passkey is made.
    apps: PasskeyParty,
    entropy: RefCell<SeededEntropy>,
}

impl Bed {
    /// An account that has a row and no entry yet.
    pub fn empty() -> Bed {
        Bed::with(Box::new(RecentTeams::new(8)))
    }

    /// Nobody has paid for the account of Alice, and the storage does not know its number.
    pub fn without_a_row() -> Bed {
        let mut bed = Bed::empty();
        bed.fx.reg = MemRegistry::new();
        bed
    }

    pub fn with(teams: Box<dyn TeamStates>) -> Bed {
        let all = [
            ALICE,
            ALICES_LAPTOP,
            ALICES_PHONE,
            ALICES_PAPER,
            ALICES_NEXT_KEY,
            ALICES_NEW_PAPER,
            ALICES_TABLET,
            BOB,
            BOBS_LAPTOP,
            BOBS_PAPER,
            BOBS_NEXT_KEY,
            MALLORY,
            COMPANY,
            SALES,
            EUROPE,
            A_PROGRAM,
        ];
        let keys: BTreeMap<u8, Keys> = all.map(|number| (number, Keys::of(number))).into();
        let mut fx = Fixture::new();
        let laptop = keys.get(&ALICES_LAPTOP).expect("it was made");
        let account = account_number(laptop.public.signer(), &RANDOM);
        let row = fx.account_row(account, AccountKind::Team);
        fx.reg.seed(&[Change::PutAccount(row)]);
        Bed {
            fx,
            account,
            end: None,
            restores: RestoreEpoch::ZERO,
            sure: Sure::Agreed,
            draws: AccountKind::Team,
            teams,
            keys,
            signatures: document_verifier(),
            passkey: Passkey::draw(&mut Dice::new(0x7061_7373)).expect("a key of fixed bytes"),
            apps: party(),
            entropy: RefCell::new(SeededEntropy::new(0x7465_616d)),
        }
    }

    /// Alice has opened the account with her laptop, one hour ago.
    pub fn open() -> Bed {
        Bed::empty().opened()
    }

    pub fn opened(mut self) -> Bed {
        let change = self.first_change(0);
        self.must(self.first(), change, 0);
        self
    }

    /// Bob is in too, as a member.
    pub fn with_bob() -> Bed {
        let mut bed = Bed::open();
        bed.joins(10);
        bed
    }

    /// Bob is invited, and joins one second later.
    pub fn joins(&mut self, now: u64) {
        let invites = self.change(vec![says(ALICES_LAPTOP, invitation())], Vec::new(), now);
        self.must(AddsAs::Member, invites, now);
        let join = self.join(now + 1);
        self.must(self.invited(), join, now + 1);
    }

    /// Alice puts a passkey into her list. No finger stands behind this order yet, so it counts a day later.
    pub fn alice_gets_a_passkey(&mut self, now: u64) {
        let order = Op::PasskeysSet {
            member: member(ALICE),
            passkeys: BTreeMap::from([self.passkey.listed().expect("a key of a passkey")]),
        };
        let change = self.change(vec![says(ALICES_LAPTOP, order)], Vec::new(), now);
        self.must(AddsAs::Member, change, now);
    }

    fn known(&self, number: u8) -> &Keys {
        self.keys.get(&number).expect("a key of the tests")
    }

    pub fn public(&self, number: u8) -> PublicKeys {
        self.known(number).public.clone()
    }

    pub fn id_of(&self, number: u8) -> KeyId {
        id(&self.known(number).public)
    }

    /// The operator has invited somebody to open an account, and the paper for it lies there.
    pub fn invite_for_an_account(&mut self) -> InvitationRow {
        let row = InvitationRow {
            secret_hash: lies_under(&LINK).expect("the hash of a secret"),
            signed: paper(),
            used_by: None,
            over_from: last_day(),
        };
        self.fx.reg.seed(&[Change::PutInvitation(row.clone())]);
        row
    }

    /// The newest map says this about new accounts, with the signature of the operator.
    pub fn map_says(&mut self, sign_up: SignUp) {
        let mut map = grid(1, 1, 1, Rule::ONE_SERVER, even);
        map.sign_up = sign_up;
        map.pay_at = pay_at();
        let row = map_key(1).sign(&map).expect("a signature");
        let taken = TakenMap::of(&row, &map, RevokedKeys::default());
        self.fx.reg.seed(&[Change::PutTakenMap(taken)]);
    }

    /// From now on the servers cannot agree how late it is. The last time on which they agreed is this one.
    pub fn loses_the_time(&mut self, last: u64) {
        self.sure = Sure::NotAgreed;
        self.fx.reg.agree_until(at(last));
    }

    /// They agree on every time again.
    pub fn knows_the_time(&mut self) {
        self.sure = Sure::Agreed;
        self.fx.reg.agree_until(at(1_000 * A_DAY));
    }

    // ---- what somebody sends ----

    /// Whoever opens the account, which is paid for already.
    pub fn first(&self) -> AddsAs {
        AddsAs::First { invitation: None }
    }

    pub fn invited(&self) -> AddsAs {
        AddsAs::Invited {
            member: member(BOB),
        }
    }

    pub fn genesis(&self) -> Op {
        self.genesis_of(ALICES_LAPTOP)
    }

    /// Alice opens the account with this device.
    fn genesis_of(&self, first: u8) -> Op {
        Op::Genesis {
            owner: member(ALICE),
            device: device(first),
            member_keys: self.public(ALICE),
            device_keys: self.public(first),
            random: RANDOM,
            names_key: self.names_key().id(),
            policy: Policy::defaults(self.draws),
        }
    }

    /// The key of the names in the log of this account. Each call gives the same one.
    pub fn names_key(&self) -> NamesKey {
        self.a_names_key(0x6e61_6d65)
    }

    /// A key of the names that the log does not know. Somebody has drawn it for himself.
    pub fn wrong_names_key(&self) -> NamesKey {
        self.a_names_key(0x6261_6465)
    }

    fn a_names_key(&self, seed: u64) -> NamesKey {
        let mut numbers = SeededEntropy::new(seed);
        NamesKey::generate(&self.account, &mut numbers).expect("random numbers of the tests")
    }

    /// The first change of this account, signed by this device.
    pub fn first_change_of(&self, first: u8, now: u64) -> TeamChange {
        self.change(
            vec![
                says(first, self.genesis_of(first)),
                says(first, self.ways(ALICE, ALICES_PAPER)),
            ],
            vec![
                self.wrap(first, ALICE, WrapKind::MemberKey, 1, first),
                self.wrap(first, ALICE, WrapKind::Recovery, 1, ALICES_PAPER),
                self.wrap_of_names(first, &self.names_key(), ALICE),
            ],
            now,
        )
    }

    /// An account whose number comes out of the key of this device, and its first change. Everything about it is right.
    pub fn account_of(&mut self, first: u8) -> (AccountId, TeamChange) {
        let number = account_number(self.public(first).signer(), &RANDOM);
        let before = std::mem::replace(&mut self.account, number);
        let change = self.first_change_of(first, 0);
        self.account = before;
        (number, change)
    }

    /// The first set of ways back: a paper.
    pub fn ways(&self, of: u8, paper: u8) -> Op {
        self.ways_numbered(1, of, paper)
    }

    pub fn ways_numbered(&self, number: u32, of: u8, paper: u8) -> Op {
        let keys = WayKeys {
            sign: self.public(paper).signer().clone(),
            seal: self.seal_public(paper),
        };
        Op::RecoverySet {
            member: member(of),
            number: Epoch::new(number).expect("a number from 1 on"),
            ways: BTreeMap::from([(Way::Code, keys)]),
        }
    }

    /// The half of a key to which something is sealed.
    pub fn seal_public(&self, number: u8) -> SealPublic {
        let public = self.public(number);
        let columns = public.columns();
        let seal = SealPublic::new(columns.suite(), columns.kem_pub().to_vec());
        seal.expect("a key to seal to")
    }

    /// Key `epoch` of a person, sealed by the device `by` to somebody.
    pub fn wrap(&self, by: u8, of: u8, kind: WrapKind, epoch: u32, to: u8) -> WrappedKey {
        self.wrap_signed(by, by, of, kind, epoch, to)
    }

    /// The same, signed with the keys of somebody else.
    pub fn wrap_signed(
        &self,
        by: u8,
        signs: u8,
        of: u8,
        kind: WrapKind,
        epoch: u32,
        to: u8,
    ) -> WrappedKey {
        let key = self.known(match (of, epoch) {
            (ALICE | BOB, 1) => of,
            (ALICE, 2) => ALICES_NEXT_KEY,
            (BOB, 2) => BOBS_NEXT_KEY,
            other => panic!("nobody has this key: {other:?}"),
        });
        let epoch = Epoch::new(epoch).expect("a number from 1 on");
        let named = PersonKey {
            epoch,
            keys: key.strong.public().expect("keys of fixed seeds"),
        };
        let recipient = self.id_of(to);
        let name = match kind {
            WrapKind::Older => WrapName::Older {
                epoch,
                to: recipient,
            },
            _ => WrapName::Key {
                epoch,
                to: recipient,
            },
        };
        let inside = key.seeds.to_plaintext();
        WrappedKey {
            kind,
            epoch,
            recipient,
            of: KeyOf::Member { member: member(of) },
            envelope: self.sealed(
                by,
                signs,
                &named.ctx(&member(of), &name),
                inside.expose(),
                to,
            ),
        }
    }

    /// Key 1 of a group, which is made from the seed `key`, sealed by the device `by` to somebody.
    pub fn wrap_of_group(&self, by: u8, of: UserGroupId, key: u8, to: u8) -> WrappedKey {
        let key = self.known(key);
        let public = key.strong.public().expect("keys of fixed seeds").kem;
        let context = group_ctx(&of, Epoch::FIRST, &public);
        let inside = key.seeds.to_plaintext();
        WrappedKey {
            kind: WrapKind::GroupKey,
            epoch: Epoch::FIRST,
            recipient: self.id_of(to),
            of: KeyOf::Group { group: of },
            envelope: self.sealed(by, by, &context, inside.expose(), to),
        }
    }

    /// A key of the names in the log, sealed by the device `by` to a person.
    pub fn wrap_of_names(&self, by: u8, key: &NamesKey, to: u8) -> WrappedKey {
        WrappedKey {
            kind: WrapKind::Names,
            epoch: Epoch::FIRST,
            recipient: self.id_of(to),
            of: KeyOf::Names,
            envelope: self.sealed(by, by, &key.ctx(), key.secret().expose(), to),
        }
    }

    fn sealed(&self, by: u8, signs: u8, context: &Ctx, inside: &[u8], to: u8) -> Envelope {
        let to = self.known(to).strong.public().expect("keys of fixed seeds");
        let sealed = strong::wrap(
            &SealingRules::strongest(),
            &Target {
                to: &to.kem,
                ctx: context,
            },
            inside,
            &strong::Signer {
                device: &device(by),
                keys: &self.known(signs).strong,
            },
            &mut *self.entropy.borrow_mut(),
        );
        Envelope::new(sealed.expect("a sealed key").to_bytes()).expect("a short envelope")
    }

    /// Something that says it is a key and has no envelope of one inside.
    pub fn no_envelope(&self, of: KeyOf, kind: WrapKind, to: u8) -> WrappedKey {
        WrappedKey {
            kind,
            epoch: Epoch::FIRST,
            recipient: self.id_of(to),
            of,
            envelope: Envelope::new(vec![to; 40]).expect("a short envelope"),
        }
    }

    /// Alice's first change: the account, a paper, and her key for both of them.
    pub fn first_change(&self, now: u64) -> TeamChange {
        self.first_change_of(ALICES_LAPTOP, now)
    }

    /// Bob's first change. Alice has compared his key and signs along.
    pub fn join(&self, now: u64) -> TeamChange {
        self.change(
            self.join_orders(),
            vec![
                self.wrap(BOBS_LAPTOP, BOB, WrapKind::MemberKey, 1, BOBS_LAPTOP),
                self.wrap(BOBS_LAPTOP, BOB, WrapKind::Recovery, 1, BOBS_PAPER),
            ],
            now,
        )
    }

    pub fn join_orders(&self) -> Vec<Says> {
        let joins = Op::MemberJoin {
            member: member(BOB),
            device: device(BOBS_LAPTOP),
            member_keys: self.public(BOB),
            device_keys: self.public(BOBS_LAPTOP),
            secret: InviteSecret([BOB; 32]),
        };
        vec![
            Says {
                along: vec![ALICES_LAPTOP],
                ..says(BOBS_LAPTOP, joins)
            },
            says(BOBS_LAPTOP, self.ways(BOB, BOBS_PAPER)),
        ]
    }

    /// Alice lets her phone in from her laptop, and gives it her key.
    pub fn phone_comes(&self, now: u64) -> TeamChange {
        self.change(
            vec![self.phone_order()],
            vec![self.wrap(ALICES_LAPTOP, ALICE, WrapKind::MemberKey, 1, ALICES_PHONE)],
            now,
        )
    }

    pub fn phone_order(&self) -> Says {
        let phone = Op::DeviceAdd {
            member: member(ALICE),
            device: device(ALICES_PHONE),
            keys: self.public(ALICES_PHONE),
            note: None,
        };
        says(ALICES_LAPTOP, phone)
    }

    /// Her laptop is gone. She lets her phone in with her paper, and it counts after two days. On that day a device gets the key, so none
    /// comes with this change.
    pub fn phone_comes_with_the_paper(&self, now: u64) -> TeamChange {
        let order = Says {
            by: ALICES_PAPER,
            ..self.phone_order()
        };
        self.change(vec![order], Vec::new(), now)
    }

    /// Her laptop was stolen. The phone takes it out and makes a new key, for itself and for the paper.
    pub fn laptop_goes(&self, now: u64) -> TeamChange {
        self.goes(ALICES_LAPTOP, ALICES_PHONE, now)
    }

    /// The same the other way round.
    pub fn phone_goes(&self, now: u64) -> TeamChange {
        self.goes(ALICES_PHONE, ALICES_LAPTOP, now)
    }

    /// The two orders with which one device of Alice takes another one out and makes her next key.
    pub fn one_goes(&self, goes: u8, stays: u8) -> Vec<Says> {
        let out = Op::DeviceRemove {
            which: Which::One {
                device: device(goes),
            },
            wipe: Wipe::Keep,
        };
        vec![
            says(stays, out),
            says(stays, self.next_key(ALICE, ALICES_NEXT_KEY)),
        ]
    }

    /// The second key of a person.
    pub fn next_key(&self, of: u8, key: u8) -> Op {
        Op::MemberRekey {
            member: member(of),
            keys: NextMemberKeys {
                epoch: Epoch::new(2).expect("a number from 1 on"),
                keys: self.public(key),
            },
        }
    }

    fn goes(&self, goes: u8, stays: u8, now: u64) -> TeamChange {
        self.change(
            self.one_goes(goes, stays),
            vec![
                self.wrap(stays, ALICE, WrapKind::MemberKey, 2, stays),
                self.wrap(stays, ALICE, WrapKind::Recovery, 2, ALICES_PAPER),
                self.wrap(stays, ALICE, WrapKind::Older, 1, ALICES_NEXT_KEY),
            ],
            now,
        )
    }

    /// The next entries of the log, signed at `signed`.
    pub fn change(&self, says: Vec<Says>, keys: Vec<WrappedKey>, signed: u64) -> TeamChange {
        self.change_after(self.end, says, keys, signed)
    }

    /// The same behind another newest entry, for somebody who has not read the last ones or who writes in the wrong log.
    pub fn change_after(
        &self,
        end: End,
        says: Vec<Says>,
        keys: Vec<WrappedKey>,
        signed: u64,
    ) -> TeamChange {
        let mut end = end;
        let mut entries = Vec::new();
        for one in &says {
            let (entry, seq, hash) = self.entry(end, self.account, one, signed);
            end = Some((seq, hash));
            entries.push(entry);
        }
        TeamChange {
            entries: List::new(entries).expect("one entry to four"),
            keys: List::new(keys).expect("a few wraps"),
            note: Setting::Unset,
        }
    }

    /// The device `by` puts an order of one entry behind the newest one, byte for byte as it was signed. `said` is what was signed there. Whoever
    /// signed it stands beside the new entry, the first signer too.
    pub fn carries(&self, by: u8, said: &Says, order: &TeamChange, now: u64) -> TeamChange {
        let [signed] = order.entries.as_slice() else {
            panic!("one entry carries one order");
        };
        let inside = CarriedOrder::read(signed.entry.as_bytes()).expect("one that can be carried");
        let first = Cosigner {
            by: beside(said.by),
            signatures: self.signs(said.by, inside.as_bytes()),
        };
        let all = signed.cosigners.as_slice().iter().cloned().chain([first]);
        let new = Says {
            called: said.called.clone(),
            ..says(by, Op::OrderCarry { order: inside })
        };
        let (entry, _, _) = self.entry(self.end, self.account, &new, now);
        let entry = TeamEntry {
            cosigners: List::new(all.collect()).expect("a few signers"),
            passkeys: signed.passkeys.clone(),
            ..entry
        };
        TeamChange {
            entries: List::new(vec![entry]).expect("one entry"),
            ..order.clone()
        }
    }

    /// The signature of a device or a paper under the bytes of an entry.
    fn signs(&self, by: u8, bytes: &[u8]) -> SignatureSet {
        let text = canonical_of(bytes).expect("the name of the format is in front");
        let entropy = &mut *self.entropy.borrow_mut();
        let set = self.known(by).sign.sign(&TEAM_LOG_DOMAIN, text, entropy);
        set.expect("a signature")
    }

    fn signs_as(&self, by: u8) -> Signer {
        match by {
            A_PROGRAM => Signer::DelegateKey(self.public(by).signer().id()),
            _ => signer(by),
        }
    }

    /// A program may give these orders for the account. Without one it may do nothing any more.
    pub fn program_may(&self, ops: &[OpName]) -> Op {
        Op::Delegate {
            key: self.public(A_PROGRAM).signer().clone(),
            ops: ops.iter().copied().collect(),
            expires: None,
        }
    }

    /// A second paper for Alice, with her key for it. She signs with her laptop.
    pub fn alice_prints_another_paper(&self, along: &[u8], now: u64) -> TeamChange {
        let order = Says {
            along: along.to_vec(),
            ..says(
                ALICES_LAPTOP,
                self.ways_numbered(2, ALICE, ALICES_NEW_PAPER),
            )
        };
        let for_it = self.wrap(
            ALICES_LAPTOP,
            ALICE,
            WrapKind::Recovery,
            1,
            ALICES_NEW_PAPER,
        );
        self.change(vec![order], vec![for_it], now)
    }

    /// One entry behind `end`, with its number and its hash.
    pub fn entry(
        &self,
        end: End,
        account: AccountId,
        says: &Says,
        signed: u64,
    ) -> (TeamEntry, ChainSeq, Hash48) {
        let (seq, prev) = match end {
            Some((seq, hash)) => (seq.next().expect("a short log"), hash),
            None => (ChainSeq::MIN, Hash48::ZERO),
        };
        let bytes = entry_bytes(&DecodedEntry {
            account,
            seq,
            prev,
            at: at(signed),
            epoch: self.restores,
            signer: self.signs_as(says.by),
            op: says.op.clone(),
            names: says.called.as_deref().map(names_hash),
        });
        let bytes = bytes.expect("a short entry");
        let along = says.along.iter().map(|by| Cosigner {
            by: beside(*by),
            signatures: self.signs(*by, &bytes),
        });
        let signatures = self.signs(says.by, &bytes).as_bytes().to_vec();
        let hash = entry_hash(&bytes);
        let passkeys = match says.finger {
            Finger::Nobodys => Vec::new(),
            Finger::Alices => vec![self.passkey.yes(&hash).expect("the answer of a passkey")],
        };
        let entry = TeamEntry {
            cosigners: List::new(along.collect()).expect("a few signers"),
            signatures: Signatures::new(signatures).expect("one set of signatures"),
            passkeys: List::new(passkeys).expect("one passkey at most"),
            names: match &says.called {
                Some(name) => Setting::Is(SealedNames::new(name.clone()).expect("a short name")),
                None => Setting::Unset,
            },
            entry: TeamEntryBytes::new(bytes.clone()).expect("a short entry"),
        };
        (entry, seq, hash)
    }

    // ---- what the registry does ----

    pub fn order(&self, by: AddsAs, change: TeamChange) -> Command {
        Command::TeamLog(TeamLogCmd::Append(self.sent(by, change)))
    }

    /// The same change in the message `device_remove`.
    pub fn removal(&self, by: AddsAs, change: TeamChange) -> Command {
        Command::TeamLog(TeamLogCmd::DeviceRemove(self.sent(by, change)))
    }

    /// What the server says to which somebody sends this change, before the group hears of it.
    pub fn at_the_door(&self, by: AddsAs, change: TeamChange, now: u64) -> Result<(), Stays> {
        let sent = self.sent(by, change);
        let looked = self.at(now, |entry| {
            look_at(&self.fx.reg, entry.checks, &sent, PROGRAM, entry.ctx.now)
        });
        let signatures = looked.expect("the store answers")?;
        signatures.hold(&sent).map_err(Stays::Unsound)
    }

    /// The team as this server knows it.
    pub fn team(&self, now: u64) -> Arc<TeamState> {
        let team = team_now(&self.fx.reg, &*self.teams, &self.account, at(now));
        team.expect("a team with an entry")
    }

    /// What becomes of a wrapped key that a device brings without an entry. A new one is written.
    pub fn brings_later(&mut self, by: u8, wrap: &WrappedKey, now: u64) -> WrapAdded {
        let team = self.team(now);
        let became = later::one(
            &self.fx.reg,
            &team,
            &self.account,
            &device(by),
            wrap,
            at(now),
        );
        let (says, row) = became.expect("the store answers");
        assert_eq!(says == WrapAdded::Stored, row.is_some());
        let account = self.account;
        let row = row.map(|key| {
            Change::PutTeamRow(TeamRowOf {
                account,
                fact: TeamFact::Key(key),
            })
        });
        self.fx.reg.seed(row.as_slice());
        says
    }

    /// What becomes of the word of a device that the wrap at this place does not open. When it is to be noted, it is.
    pub fn calls_damaged(&mut self, by: u8, wrap: &WrappedKey, now: u64) -> CalledDamaged {
        let team = self.team(now);
        let became = later::damaged(
            &self.fx.reg,
            &team,
            &self.account,
            &device(by),
            &wrap.at(),
            at(now),
        );
        let (says, row) = became.expect("the store answers");
        let account = self.account;
        let row = row.map(|key| {
            Change::PutTeamRow(TeamRowOf {
                account,
                fact: TeamFact::Key(key),
            })
        });
        self.fx.reg.seed(row.as_slice());
        says
    }

    /// What lies at the place of this wrap.
    pub fn envelope_at(&self, wrap: &WrappedKey) -> Option<Envelope> {
        let key = TeamRowKey::Key {
            of: TeamKeyOf::try_from(wrap.of).expect("a key of the team"),
            place: wrap.place(),
        };
        let row = self.fx.reg.team_row(&self.account, &key);
        match row.expect("the store answers").map(|row| row.fact) {
            Some(TeamFact::Key(there)) => Some(there.envelope),
            Some(other) => panic!("another row lies there: {other:?}"),
            None => None,
        }
    }

    /// Whom somebody hears of who asks from his device who has no wrap of the first key of this kind.
    pub fn hears_who_misses(
        &self,
        by: u8,
        from: u8,
        of: KeyOf,
        now: u64,
    ) -> Result<Vec<MissingWrap>, NotGiven> {
        let ask = SpaceKeyGet {
            of: KeysOf::Missing { of },
            from: Epoch::FIRST,
            after: Setting::Unset,
        };
        let by = Who {
            account: self.account,
            member: member(by),
            device: Some(device(from)),
        };
        let given = self.at(now, |entry| {
            let (rows, now) = (&self.fx.reg, entry.ctx.now);
            given(rows, entry.checks, &by, &self.account, &ask, now)
        });
        match given.expect("the store answers") {
            Given::Missing { wraps, .. } => Ok(wraps),
            Given::Not(why) => Err(why),
            other => panic!("an answer to another question: {other:?}"),
        }
    }

    fn sent(&self, by: AddsAs, change: TeamChange) -> Append {
        Append {
            account: self.account,
            by,
            change,
        }
    }

    /// Applies an order to the tables of `view` and writes nothing.
    pub fn applied(
        &self,
        view: &impl RegistryRead,
        order: &Command,
        now: u64,
    ) -> Result<Applied<Answer>, ApplyError> {
        self.at(now, |entry| apply(view, entry, order))
    }

    /// The part of the regular work that belongs to the lists. It writes nothing.
    pub fn due(&self, now: u64) -> Applied<TeamsSettled> {
        let done = self.at(now, |entry| settle_due(&self.fx.reg, entry, PageLimit::MAX));
        done.expect("the store answers")
    }

    /// One run of the regular work, with all its parts. At most `limit` lists. What it says is written.
    pub fn tick(&mut self, now: u64, limit: PageLimit) -> Ticked {
        let done = self.at(now, |entry| tick(&self.fx.reg, entry, &TickCmd { limit }));
        let done = done.expect("the store answers");
        self.fx.commit(&done).expect("the store takes it");
        done.reply
    }

    fn at<T>(&self, now: u64, does: impl FnOnce(&Entry<'_>) -> T) -> T {
        let checks = Checks {
            entitlement: &PaperForTheLink,
            signatures: &self.signatures,
            passkeys: &self.apps,
            teams: &*self.teams,
            ..CHECKS
        };
        does(&Entry {
            ctx: ApplyCtx {
                sure: self.sure,
                ..self.fx.ctx(1, TODAY + now)
            },
            checks: &checks,
        })
    }

    /// Applies a change and writes what follows from it.
    pub fn send(&mut self, by: AddsAs, change: TeamChange, now: u64) -> TeamLogReply {
        let order = self.order(by, change);
        self.give(&order, now)
    }

    /// Applies an order and writes what follows from it.
    pub fn give(&mut self, order: &Command, now: u64) -> TeamLogReply {
        let applied = self
            .applied(&self.fx.reg, order, now)
            .expect("the store answers");
        let reply = match &applied.reply {
            Answer::TeamLog(reply) => reply.clone(),
            other => panic!("no answer of the team log: {other:?}"),
        };
        match &reply {
            TeamLogReply::Added(added) => {
                if Some(added.seq) > self.end.map(|(seq, _)| seq) {
                    self.end = Some((added.seq, added.hash));
                }
            }
            TeamLogReply::Refused(why) => {
                assert!(
                    applied.changes.is_empty()
                        && applied.events.is_empty()
                        && applied.effects.is_empty(),
                    "refused ({why:?}), and something is written"
                );
            }
        }
        self.fx.commit(&applied).expect("the store takes it");
        reply
    }

    /// The change stands in the log.
    pub fn must(&mut self, by: AddsAs, change: TeamChange, now: u64) {
        match self.send(by, change, now) {
            TeamLogReply::Added(_) => {}
            TeamLogReply::Refused(why) => panic!("refused: {why:?}"),
        }
    }

    /// Why the change does not stand in the log.
    pub fn refused(&mut self, by: AddsAs, change: TeamChange, now: u64) -> NotAdded {
        match self.send(by, change, now) {
            TeamLogReply::Refused(why) => why,
            TeamLogReply::Added(added) => panic!("it stands there: {added:?}"),
        }
    }
}

pub fn invitation() -> Op {
    Op::MemberInvite {
        member: member(BOB),
        kind: MemberKind::Person,
        role: Role::Member,
        invite_hash: invite_hash(&InviteSecret([BOB; 32])),
        groups: BTreeSet::new(),
        app: None,
    }
}

/// Bob becomes an admin. Without a passkey it waits for a day, because a program on Alice's computer could have sent it.
pub fn bob_is_admin() -> Op {
    Op::MemberRole {
        member: member(BOB),
        role: Role::Admin,
        admin_scope: None,
    }
}

pub fn into_group(number: u8, who: u8) -> Op {
    Op::GroupMember {
        group: group(number),
        member: member(who),
        present: true,
    }
}

pub fn new_group(number: u8) -> Op {
    Op::GroupCreate {
        group: group(number),
        parent: None,
    }
}
