//! What the tests of the rights stand on: two teams, the rows beside their logs, and two spaces.
//!
//! The entries of the team logs have their real bytes, and the team is read out of them as on a server.
//! Their signatures are a few bytes that say nothing: an entry that stands in the log was checked before
//! it came there, and nobody looks at its signatures again.

use std::collections::BTreeSet;
use std::sync::{Arc, OnceLock};

use azlin_chain::{ChainId, Head};
use azlin_contract::native::Right;
use azlin_keys::{Epoch, KeyId, UnixTime};
use azlin_policy::Policy;
use azlin_regbase::{
    AccountId, AccountKind, AccountRole, CosignedBy, CredentialNonce, DeviceId, GroupId,
    LeaderTime, MemberId, MemberKind, Place, PolicyEpoch, SignatureSet, SpaceId,
};
use azlin_seams::{ChainSeq, Hash48, RestoreEpoch};
use azlin_spaces::{
    Deletes, Grant, GrantRole, GrantState, Grantee, HistoryMode, LockRule, Payer, Source,
    SpaceKind, SpaceRow,
};
use azlin_teamlog::{
    account_number, entry_bytes, entry_hash, invite_hash, AccountRandom, DecodedEntry,
    InviteSecret, Op, Role, Signer, TeamState, Which, Wipe, TEAM_LOG_DOMAIN,
};
use azlin_wire::head::Header as _;
use azlin_wire::ids::Cosigner;
use azlin_wire::values::{List, Setting, Signatures, TeamEntryBytes};
use azlin_wire::verbs::TeamEntry;

use crate::check::{may, About, Asker, Known, May, Reach, Whether, Who};
use crate::dispatch::team_log::{team_now, RecentTeams};
use crate::dispatch::tests::support::keys;
use crate::entries::{EntryKey, EntryRow, LogMark, LogOf};
use crate::rows::{AccountDoor, AccountRow, DeviceState, MemberState};
use crate::share_rows::{ShareFact, ShareRowOf};
use crate::space_rows::{SpaceFact, SpaceRowOf};
use crate::store::{Change, RegistryRead};
use crate::testkit::{signing_key, Fixture, SeededEntropy, FIRST_KEY};

/// Owns the account and manages the photos.
pub const ANNA: u8 = 1;
/// Writes into the photos, through the group.
pub const BOB: u8 = 2;
/// Reads the photos.
pub const CARL: u8 = 3;
/// Is in the team and in no space.
pub const DORA: u8 = 4;
/// Belongs to another account and reads the photos.
pub const GUEST: u8 = 5;
/// Is invited and has not come yet.
pub const EMIL: u8 = 6;

pub const SALES: GroupId = GroupId::from_bytes([9; 16]);
pub const PHOTOS: SpaceId = SpaceId::from_bytes([0x51; 16]);
/// Only Carl is in this one.
pub const DIARY: SpaceId = SpaceId::from_bytes([0x52; 16]);

const BEGAN: u64 = 1_800_000_000;

/// The time of the questions, in seconds after the first entry.
pub const NOW: u64 = 10_000;

const RANDOM: AccountRandom = AccountRandom::from_bytes([7; 16]);

/// The account of Anna. Its number is the hash over the key of her laptop.
pub fn account() -> AccountId {
    account_number(keys(ANNA).signer(), &RANDOM)
}

/// The account of the guest.
pub fn elsewhere() -> AccountId {
    account_number(keys(GUEST).signer(), &RANDOM)
}

pub fn at(secs: u64) -> LeaderTime {
    UnixTime::from_secs(BEGAN + secs)
}

pub fn member(n: u8) -> MemberId {
    MemberId::from_bytes([n; 16])
}

/// The laptop of a member.
pub fn device(n: u8) -> DeviceId {
    DeviceId::from_bytes([n; 16])
}

pub fn person(n: u8) -> Grantee {
    Grantee::Member(member(n))
}

fn signatures() -> Signatures {
    Signatures::new(vec![1; 40]).expect("a few bytes")
}

/// The signatures of whoever signs along. A list of them is only read when each set is whole, so these
/// are real ones, of nobody and under another text.
fn signatures_along() -> SignatureSet {
    static MADE: OnceLock<SignatureSet> = OnceLock::new();
    let sign = || {
        let set = signing_key(1).sign(&TEAM_LOG_DOMAIN, b"nobody", &mut SeededEntropy::new(1));
        set.expect("a signature")
    };
    MADE.get_or_init(sign).clone()
}

/// The registry, and the teams that this server has in its memory.
pub struct Bed {
    pub fx: Fixture,
    memory: RecentTeams,
}

impl Bed {
    /// Two accounts, the group of Bob, the photos and the diary.
    pub fn new() -> Bed {
        let mut bed = Bed {
            fx: Fixture::new(),
            memory: RecentTeams::new(1_000),
        };
        bed.begins(account(), ANNA);
        bed.begins(elsewhere(), GUEST);
        for n in [BOB, CARL, DORA] {
            bed.joins(n);
        }
        let sales = Op::GroupCreate {
            group: SALES,
            parent: None,
        };
        bed.adds(account(), ANNA, &[], sales);
        bed.in_sales(BOB, true);
        bed.space(PHOTOS, None);
        bed.space(DIARY, None);
        bed.grant(PHOTOS, person(ANNA), GrantRole::Manager);
        bed.grant(PHOTOS, Grantee::Group(SALES), GrantRole::Editor);
        bed.grant(PHOTOS, person(CARL), GrantRole::Viewer);
        let guest = Grantee::External {
            account: elsewhere(),
            member: member(GUEST),
        };
        bed.grant(PHOTOS, guest, GrantRole::Viewer);
        bed.grant(DIARY, person(CARL), GrantRole::Manager);
        bed
    }

    fn begins(&mut self, account: AccountId, owner: u8) {
        let row = self.fx.account_row(account, AccountKind::Team);
        self.fx.reg.seed(&[Change::PutAccount(row)]);
        self.rows_of(account, owner, AccountRole::Owner);
        let genesis = Op::Genesis {
            owner: member(owner),
            device: device(owner),
            member_keys: keys(200 + owner),
            device_keys: keys(owner),
            random: RANDOM,
            policy: Policy::defaults(AccountKind::Team),
            names_key: KeyId::from_bytes([0x4E; KeyId::LEN]),
        };
        self.adds(account, owner, &[], genesis);
    }

    fn rows_of(&mut self, account: AccountId, n: u8, role: AccountRole) {
        let person = self
            .fx
            .member_row(account, member(n), role, MemberState::Active);
        let laptop = self
            .fx
            .device_row(account, member(n), device(n), DeviceState::Active);
        self.fx
            .reg
            .seed(&[Change::PutMember(person), Change::PutDevice(laptop)]);
    }

    fn joins(&mut self, n: u8) {
        self.invites(n);
        let join = Op::MemberJoin {
            member: member(n),
            device: device(n),
            member_keys: keys(200 + n),
            device_keys: keys(n),
            secret: InviteSecret([n; 32]),
        };
        self.adds(account(), n, &[ANNA], join);
        self.rows_of(account(), n, AccountRole::Member);
    }

    /// Anna invites somebody. He has no device yet.
    pub fn invites(&mut self, n: u8) {
        let invite = Op::MemberInvite {
            member: member(n),
            kind: MemberKind::Person,
            role: Role::Member,
            invite_hash: invite_hash(&InviteSecret([n; 32])),
            groups: BTreeSet::new(),
            app: None,
        };
        self.adds(account(), ANNA, &[], invite);
        self.member_is(n, MemberState::Invited);
    }

    /// The row of a member says this now, whatever the log says.
    pub fn member_is(&mut self, n: u8, state: MemberState) {
        let row = self
            .fx
            .member_row(account(), member(n), AccountRole::Member, state);
        self.fx.reg.seed(&[Change::PutMember(row)]);
    }

    /// `by` lets a phone of `n` in. When it is not his own, it waits for a day. Its row says that the wait
    /// is over: a server whose clock runs ahead has written it.
    pub fn gets_a_phone(&mut self, by: u8, n: u8) -> DeviceId {
        let phone = DeviceId::from_bytes([100 + n; 16]);
        let add = Op::DeviceAdd {
            member: member(n),
            device: phone,
            keys: keys(100 + n),
            note: None,
        };
        self.adds(account(), by, &[], add);
        self.device_is(n, phone, DeviceState::Active);
        phone
    }

    /// The row of a device says this now, whatever the log says.
    pub fn device_is(&mut self, n: u8, device: DeviceId, state: DeviceState) {
        let row = self.fx.device_row(account(), member(n), device, state);
        self.fx.reg.seed(&[Change::PutDevice(row)]);
    }

    /// The operator closes the account, or opens it again.
    pub fn the_operator_makes_it(&mut self, door: AccountDoor) {
        self.the_door_is(account(), door);
    }

    /// The same for one of the two accounts.
    pub fn the_door_is(&mut self, account: AccountId, door: AccountDoor) {
        let row = self.fx.reg.account(&account).expect("a good disk");
        let row = row.expect("an account of this bed");
        self.fx
            .reg
            .seed(&[Change::PutAccount(AccountRow { door, ..row })]);
    }

    pub fn in_sales(&mut self, n: u8, present: bool) {
        let op = Op::GroupMember {
            group: SALES,
            member: member(n),
            present,
        };
        self.adds(account(), ANNA, &[], op);
    }

    /// Anna takes somebody out. The rows beside the log are not written yet.
    pub fn leaves(&mut self, n: u8) {
        self.adds(account(), ANNA, &[], Op::MemberRemove { member: member(n) });
    }

    /// Somebody presses "lock everything but this device" on his laptop, `secs` seconds after the first entry. The rows beside the log are not
    /// written yet.
    pub fn locks_the_others(&mut self, n: u8, secs: u64) {
        let op = Op::DeviceRemove {
            which: Which::AllBut {
                member: member(n),
                device: device(n),
            },
            wipe: Wipe::Keep,
        };
        self.adds_at(secs, account(), n, &[], op);
    }

    fn adds(&mut self, account: AccountId, by: u8, cosigners: &[u8], op: Op) {
        self.adds_at(0, account, by, cosigners, op);
    }

    /// The next entry, signed by the laptop of `by`, and the row of the entry.
    fn adds_at(&mut self, secs: u64, account: AccountId, by: u8, cosigners: &[u8], op: Op) {
        let before = self.fx.reg.log_mark(&account, &LogOf::Team);
        let before = before.expect("the store answers");
        let (seq, prev) = match before {
            Some(_) => {
                let place = self.place(account);
                (place.seq.next().expect("a short log"), place.hash)
            }
            None => (ChainSeq::MIN, Hash48::ZERO),
        };
        let bytes = entry_bytes(&DecodedEntry {
            account,
            seq,
            prev,
            at: at(secs),
            epoch: RestoreEpoch::ZERO,
            signer: Signer::Device(device(by)),
            op,
            names: None,
        });
        let bytes = bytes.expect("a short entry");
        let along = cosigners.iter().map(|n| Cosigner {
            by: CosignedBy::Device { device: device(*n) },
            signatures: signatures_along(),
        });
        let whole = TeamEntry {
            entry: TeamEntryBytes::new(bytes.clone()).expect("a short entry"),
            signatures: signatures(),
            cosigners: List::new(along.collect()).expect("a few people"),
            passkeys: List::new(Vec::new()).expect("nobody"),
            names: Setting::Unset,
        };
        let row = EntryRow {
            account,
            key: EntryKey {
                log: LogOf::Team,
                seq,
            },
            time: at(secs),
            hash: entry_hash(&bytes),
            entry: whole.encode().expect("a message with small fields"),
        };
        let mark = LogMark::after(before.as_ref(), &row, None);
        self.fx
            .reg
            .seed(&[Change::AddEntry(row), Change::PutLogMark(mark)]);
        self.team(account);
    }

    fn team(&self, account: AccountId) -> Arc<TeamState> {
        let team = team_now(&self.fx.reg, &self.memory, &account, at(NOW));
        team.expect("the entries of the team log are right")
    }

    /// A space, archived `archived` seconds after the first entry.
    pub fn space(&mut self, space: SpaceId, archived: Option<u64>) {
        let row = SpaceRow {
            space,
            account: account(),
            kind: SpaceKind::Shared,
            key_epoch: Epoch::FIRST,
            history: HistoryMode::Full,
            chain_head: Head {
                chain: ChainId::space(space),
                seq: ChainSeq::new(3),
                hash: Hash48::from_bytes([7; 48]),
            },
            created_by: member(ANNA),
            archived_at: archived.map(at),
            history_days: None,
            new_objects: LockRule::None,
        };
        self.fact(SpaceFact::Now(row));
    }

    pub fn grant(&mut self, space: SpaceId, to: Grantee, role: GrantRole) {
        self.grant_is(space, to, role, GrantState::Active);
    }

    pub fn grant_is(&mut self, space: SpaceId, to: Grantee, role: GrantRole, state: GrantState) {
        let grant = Grant {
            grantee: to,
            role,
            cap_bytes: None,
            payer: Payer::Owner,
            deletes: Deletes::WithinTheLimits,
            source: Source::Chain(ChainSeq::new(2)),
            state,
            added_at: at(0),
            removed_at: match state {
                GrantState::Active => None,
                GrantState::Revoked => Some(at(1)),
            },
        };
        self.fact(SpaceFact::Grant(space, grant));
    }

    /// A row about a link or a file request.
    pub fn share(&mut self, fact: ShareFact) {
        let row = ShareRowOf {
            account: account(),
            fact,
        };
        self.fx.reg.seed(&[Change::PutShareRow(row)]);
    }

    fn fact(&mut self, fact: SpaceFact) {
        let row = SpaceRowOf {
            account: account(),
            fact,
        };
        self.fx.reg.seed(&[Change::PutSpaceRow(row)]);
    }

    /// The newest place of the team log.
    pub fn place(&self, account: AccountId) -> Place {
        let team = self.team(account);
        let head = team.head().expect("the account has begun");
        Place {
            seq: head.seq,
            hash: head.hash,
            restores: RestoreEpoch::ZERO,
        }
    }

    /// The teams, for the checks of an order.
    pub fn teams(&self) -> &RecentTeams {
        &self.memory
    }

    /// The credential of somebody's laptop, given out a moment ago.
    pub fn known(&self, n: u8) -> Known {
        let account = if n == GUEST { elsewhere() } else { account() };
        Known {
            who: Who {
                account,
                member: member(n),
                device: Some(device(n)),
            },
            nonce: CredentialNonce::from_bytes([n; 16]),
            signed_with: FIRST_KEY,
            rules: PolicyEpoch::new(1),
            place: self.place(account),
            reach: Reach::AllOfThePerson,
            since: at(NOW - 100),
            until: at(NOW + 3_500),
            signed_in: None,
        }
    }

    pub fn may_as(&self, asker: Asker, right: Right, about: About) -> May {
        self.answer(&self.fx.reg, asker, right, about)
            .expect("the store answers")
    }

    pub fn answer(
        &self,
        view: &impl RegistryRead,
        asker: Asker,
        right: Right,
        about: About,
    ) -> Result<May, crate::StoreError> {
        let whether = Whether {
            asker,
            right,
            about,
        };
        may(view, &self.memory, &whether, at(NOW))
    }

    /// What the laptop of `n` hears.
    pub fn hears(&self, n: u8, right: Right, about: About) -> May {
        self.with(self.known(n), right, about)
    }

    /// What somebody hears with this credential.
    pub fn with(&self, known: Known, right: Right, about: About) -> May {
        self.may_as(Asker::Known(Box::new(known)), right, about)
    }
}

pub fn is_yes(may: &May) -> bool {
    matches!(may, May::Yes(_))
}
