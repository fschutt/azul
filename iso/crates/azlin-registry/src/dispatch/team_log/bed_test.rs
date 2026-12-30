//! What the tests of the team log stand on: an account whose log is made of signed entries. The keys, the signatures and the ids of the
//! keys are real. A wrapped key is only its outside here, because the registry never opens one.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use azlin_keys::strong::StrongKeys;
use azlin_keys::{Epoch, KeyId, Secret, UnixTime};
use azlin_policy::Policy;
use azlin_regbase::{
    document_verifier, AccountId, CosignedBy, Cosigner, DeviceId, DocumentKey, LeaderTime,
    MemberId, SealPublic, SignatureSet, StrongColumns, UserGroupId, Way,
};
use azlin_seams::{AccountKind, ChainSeq, Hash48, MemberKind, RestoreEpoch, SetVerifier};
use azlin_teamlog::{
    account_number, canonical_of, entry_bytes, entry_hash, invite_hash, AccountRandom,
    DecodedEntry, InviteSecret, NextMemberKeys, Op, PublicKeys, Role, Signer, WayKeys, Which, Wipe,
    TEAM_LOG_DOMAIN,
};
use azlin_wire::values::{Envelope, List, Setting, Signatures, TeamEntryBytes};
use azlin_wire::verbs::{KeyOf, TeamChange, TeamEntry, WrapKind, WrappedKey};

use super::due::{settle_due, TeamsSettled};
use super::state::TeamStates;
use super::{AddsAs, Append, NotAdded, RecentTeams, TeamLogCmd, TeamLogReply};
use crate::apply::Applied;
use crate::dispatch::tests::support::{CHECKS, TODAY};
use crate::dispatch::{apply, Answer, Checks, Command, Entry};
use crate::error::ApplyError;
use crate::store::{Change, PageLimit, RegistryRead};
use crate::testkit::{signing_key, Fixture, SeededEntropy};

/// The owner. A key, a device and a person of the tests are named by a number: Alice has the numbers from 1 to 9.
pub const ALICE: u8 = 1;
pub const ALICES_LAPTOP: u8 = 2;
pub const ALICES_PHONE: u8 = 3;
pub const ALICES_PAPER: u8 = 4;
/// The key that she makes after her laptop was stolen.
pub const ALICES_NEXT_KEY: u8 = 5;
pub const ALICES_NEW_PAPER: u8 = 6;

pub const BOB: u8 = 11;
pub const BOBS_LAPTOP: u8 = 12;
pub const BOBS_PAPER: u8 = 14;
pub const BOBS_NEXT_KEY: u8 = 15;

/// Nobody in the account has this one.
pub const MALLORY: u8 = 21;

/// The key with which the admins open the files of somebody who has left.
pub const COMPANY: u8 = 31;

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
    sign: DocumentKey,
    public: PublicKeys,
}

impl Keys {
    fn of(number: u8) -> Keys {
        let sign = signing_key(number);
        let seed = Secret::from_bytes([number; 32]);
        let strong = StrongKeys::from_seeds(&seed, &seed, Some(&Secret::from_bytes([number; 64])));
        let seal = strong
            .and_then(|keys| keys.public())
            .expect("keys of fixed seeds");
        let seal = StrongColumns::from_bytes(&seal.to_bytes()).expect("two bundles");
        let columns = StrongColumns::new(
            seal.suite(),
            seal.kem_pub().to_vec(),
            sign.public().keys().to_vec(),
        );
        let public = PublicKeys::from_columns(columns.expect("two bundles of one suite"));
        Keys {
            public: public.expect("a key that signs"),
            sign,
        }
    }
}

/// The id under which something is sealed to these keys.
pub fn id(keys: &PublicKeys) -> KeyId {
    KeyId::of_sealing(keys.columns().suite(), keys.columns().kem_pub())
}

/// An order, who signs it, and which devices sign along.
#[derive(Clone)]
pub struct Says {
    pub by: u8,
    pub along: Vec<u8>,
    pub op: Op,
}

pub fn says(by: u8, op: Op) -> Says {
    Says {
        by,
        along: Vec::new(),
        op,
    }
}

/// The newest entry of a log.
pub type End = Option<(ChainSeq, Hash48)>;

/// A memory that has forgotten everything whenever somebody asks.
pub struct Forgets;

impl TeamStates for Forgets {
    fn at(&self, _: &crate::entries::LogMark) -> Option<std::sync::Arc<azlin_teamlog::TeamState>> {
        None
    }

    fn keep(&self, _: &crate::entries::LogMark, _: std::sync::Arc<azlin_teamlog::TeamState>) {}
}

pub struct Bed {
    pub fx: Fixture,
    pub account: AccountId,
    pub end: End,
    teams: Box<dyn TeamStates>,
    keys: BTreeMap<u8, Keys>,
    signatures: SetVerifier,
    entropy: RefCell<SeededEntropy>,
}

impl Bed {
    /// An account that has a row and no entry yet.
    pub fn empty() -> Bed {
        Bed::with(Box::new(RecentTeams::new(8)))
    }

    pub fn with(teams: Box<dyn TeamStates>) -> Bed {
        let all = [
            ALICE,
            ALICES_LAPTOP,
            ALICES_PHONE,
            ALICES_PAPER,
            ALICES_NEXT_KEY,
            ALICES_NEW_PAPER,
            BOB,
            BOBS_LAPTOP,
            BOBS_PAPER,
            BOBS_NEXT_KEY,
            MALLORY,
            COMPANY,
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
            teams,
            keys,
            signatures: document_verifier(),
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

    fn known(&self, number: u8) -> &Keys {
        self.keys.get(&number).expect("a key of the tests")
    }

    pub fn public(&self, number: u8) -> PublicKeys {
        self.known(number).public.clone()
    }

    pub fn id_of(&self, number: u8) -> KeyId {
        id(&self.known(number).public)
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
            policy: Policy::defaults(AccountKind::Team),
        }
    }

    /// The first change of this account, signed by this device.
    pub fn first_change_of(&self, first: u8, now: u64) -> TeamChange {
        self.change(
            vec![
                says(first, self.genesis_of(first)),
                says(first, self.ways(ALICE, ALICES_PAPER)),
            ],
            vec![
                self.wrap(ALICE, WrapKind::MemberKey, 1, first),
                self.wrap(ALICE, WrapKind::Recovery, 1, ALICES_PAPER),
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

    /// A key of a person, wrapped to somebody.
    pub fn wrap(&self, of: u8, kind: WrapKind, epoch: u32, to: u8) -> WrappedKey {
        self.wrap_of(KeyOf::Member { member: member(of) }, kind, epoch, to)
    }

    pub fn wrap_of(&self, of: KeyOf, kind: WrapKind, epoch: u32, to: u8) -> WrappedKey {
        WrappedKey {
            kind,
            epoch: Epoch::new(epoch).expect("a number from 1 on"),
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
                self.wrap(BOB, WrapKind::MemberKey, 1, BOBS_LAPTOP),
                self.wrap(BOB, WrapKind::Recovery, 1, BOBS_PAPER),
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
            vec![self.wrap(ALICE, WrapKind::MemberKey, 1, ALICES_PHONE)],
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
                self.wrap(ALICE, WrapKind::MemberKey, 2, stays),
                self.wrap(ALICE, WrapKind::Recovery, 2, ALICES_PAPER),
                self.wrap(ALICE, WrapKind::Older, 1, ALICES_NEXT_KEY),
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
            epoch: RestoreEpoch::ZERO,
            signer: Signer::Device(device(says.by)),
            op: says.op.clone(),
        });
        let bytes = bytes.expect("a short entry");
        let text = canonical_of(&bytes).expect("the name of the format is in front");
        let sign = |by: u8| -> SignatureSet {
            let entropy = &mut *self.entropy.borrow_mut();
            let set = self.known(by).sign.sign(&TEAM_LOG_DOMAIN, text, entropy);
            set.expect("a signature")
        };
        let along = says.along.iter().map(|by| Cosigner {
            by: CosignedBy::Device {
                device: device(*by),
            },
            signatures: sign(*by),
        });
        let signatures = sign(says.by).as_bytes().to_vec();
        let entry = TeamEntry {
            cosigners: List::new(along.collect()).expect("a few signers"),
            signatures: Signatures::new(signatures).expect("one set of signatures"),
            passkeys: List::new(Vec::new()).expect("no passkey"),
            names: Setting::Unset,
            entry: TeamEntryBytes::new(bytes.clone()).expect("a short entry"),
        };
        (entry, seq, entry_hash(&bytes))
    }

    // ---- what the registry does ----

    pub fn order(&self, by: AddsAs, change: TeamChange) -> Command {
        Command::TeamLog(TeamLogCmd::Append(self.sent(by, change)))
    }

    /// The same change in the message `device_remove`.
    pub fn removal(&self, by: AddsAs, change: TeamChange) -> Command {
        Command::TeamLog(TeamLogCmd::DeviceRemove(self.sent(by, change)))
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

    fn at<T>(&self, now: u64, does: impl FnOnce(&Entry<'_>) -> T) -> T {
        let checks = Checks {
            signatures: &self.signatures,
            teams: &*self.teams,
            ..CHECKS
        };
        does(&Entry {
            ctx: self.fx.ctx(1, TODAY + now),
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

pub fn new_group(number: u8) -> Op {
    Op::GroupCreate {
        group: group(number),
        parent: None,
    }
}
