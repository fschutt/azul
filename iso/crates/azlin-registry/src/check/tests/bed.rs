//! What the tests of the rights stand on: a team made of signed entries, the rows beside its log,
//! and two spaces. In the place of real signatures there are hashes.

use std::collections::BTreeSet;
use std::sync::Arc;

use azlin_chain::{ChainId, Head};
use azlin_contract::native::Right;
use azlin_keys::{Epoch, UnixTime};
use azlin_regbase::{
    AccountId, AccountKind, AccountRole, CredentialNonce, DeviceId, GroupId, LeaderTime, MemberId,
    MemberKind, Place, PolicyEpoch, SpaceId,
};
use azlin_seams::{
    signing_input, ChainSeq, FakeScheme, Hash48, KeyId, RestoreEpoch, SigAlg, SignatureVerifier,
    VerifyError,
};
use azlin_spaces::{
    Deletes, Grant, GrantRole, GrantState, Grantee, HistoryMode, LockRule, Payer, Source,
    SpaceKind, SpaceRow,
};
use azlin_teamlog::{
    entry_hash, invite_hash, replay, DecodedEntry, FakeDecoder, InviteSecret, Op, PublicKeys,
    RawEntry, Role, Signer, TeamState, TrustedKeys, TEAM_LOG_DOMAIN,
};

use crate::check::{may, About, Asker, Known, May, Reach, Whether, Who};
use crate::dispatch::team_log::{RecentTeams, TeamStates};
use crate::entries::{EntryKey, EntryRow, LogOf};
use crate::rows::{DeviceState, MemberState};
use crate::share_rows::{ShareFact, ShareRowOf};
use crate::space_rows::{SpaceFact, SpaceRowOf};
use crate::store::{Change, RegistryRead};
use crate::testkit::Fixture;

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

pub const ACCOUNT: AccountId = AccountId::from_bytes([0xaa; 16]);
pub const ELSEWHERE: AccountId = AccountId::from_bytes([0xbb; 16]);
pub const SALES: GroupId = GroupId::from_bytes([9; 16]);
pub const PHOTOS: SpaceId = SpaceId::from_bytes([0x51; 16]);
/// Only Carl is in this one.
pub const DIARY: SpaceId = SpaceId::from_bytes([0x52; 16]);

const BEGAN: u64 = 1_800_000_000;

/// The time of the questions, in seconds after the first entry.
pub const NOW: u64 = 10_000;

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

fn keys(n: u8) -> PublicKeys {
    PublicKeys::of_strong([0; 32], vec![0; 1_665], vec![n; PublicKeys::STRONG_LEN])
        .expect("the bundle has the right length")
}

fn sign(n: u8, preimage: &[u8]) -> Vec<u8> {
    FakeScheme::sign(&KeyId::from_bytes([n; 32]), preimage)
}

/// A set of signatures is here a hash with the first bytes of the public key.
struct Sets;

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
                FakeScheme.verify(SigAlg::Ed25519, key, preimage, sig)
            }
            SigAlg::Ed25519 | SigAlg::MlDsa65 | SigAlg::EcdsaP256 => {
                Err(VerifyError::Unsupported(alg))
            }
        }
    }
}

/// The team log of one account.
struct Team {
    account: AccountId,
    state: TeamState,
    decoder: FakeDecoder,
}

/// The registry, and the teams that belong to its rows.
pub struct Bed {
    pub fx: Fixture,
    teams: Vec<Team>,
    memory: RecentTeams,
}

impl Bed {
    /// Two accounts, the group of Bob, the photos and the diary.
    pub fn new() -> Bed {
        let mut bed = Bed {
            fx: Fixture::new(),
            teams: Vec::new(),
            memory: RecentTeams::new(1_000),
        };
        bed.begins(ACCOUNT, ANNA);
        bed.begins(ELSEWHERE, GUEST);
        for n in [BOB, CARL, DORA] {
            bed.joins(n);
        }
        let sales = Op::GroupCreate {
            group: SALES,
            parent: None,
        };
        bed.adds(ACCOUNT, ANNA, &[], sales);
        bed.in_sales(BOB, true);
        bed.space(PHOTOS, None);
        bed.space(DIARY, None);
        bed.grant(PHOTOS, person(ANNA), GrantRole::Manager);
        bed.grant(PHOTOS, Grantee::Group(SALES), GrantRole::Editor);
        bed.grant(PHOTOS, person(CARL), GrantRole::Viewer);
        let guest = Grantee::External {
            account: ELSEWHERE,
            member: member(GUEST),
        };
        bed.grant(PHOTOS, guest, GrantRole::Viewer);
        bed.grant(DIARY, person(CARL), GrantRole::Manager);
        bed
    }

    fn begins(&mut self, account: AccountId, owner: u8) {
        self.teams.push(Team {
            account,
            state: TeamState::empty(account, AccountKind::Team),
            decoder: FakeDecoder::new(),
        });
        let row = self.fx.account_row(account, AccountKind::Team);
        self.fx.reg.seed(&[Change::PutAccount(row)]);
        self.rows_of(account, owner, AccountRole::Owner);
        let genesis = Op::Genesis {
            owner: member(owner),
            device: device(owner),
            member_keys: keys(200 + owner),
            device_keys: keys(owner),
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
        let secret = InviteSecret([n; 32]);
        let invite = Op::MemberInvite {
            member: member(n),
            kind: MemberKind::Person,
            role: Role::Member,
            invite_hash: invite_hash(&secret),
            groups: BTreeSet::new(),
            app: None,
        };
        self.adds(ACCOUNT, ANNA, &[], invite);
        let join = Op::MemberJoin {
            member: member(n),
            device: device(n),
            member_keys: keys(200 + n),
            device_keys: keys(n),
            secret,
        };
        self.adds(ACCOUNT, n, &[ANNA], join);
        self.rows_of(ACCOUNT, n, AccountRole::Member);
    }

    pub fn in_sales(&mut self, n: u8, present: bool) {
        let op = Op::GroupMember {
            group: SALES,
            member: member(n),
            present,
        };
        self.adds(ACCOUNT, ANNA, &[], op);
    }

    /// Anna takes somebody out. The rows beside the log are not written yet.
    pub fn leaves(&mut self, n: u8) {
        self.adds(ACCOUNT, ANNA, &[], Op::MemberRemove { member: member(n) });
    }

    /// The next entry, signed by the laptop of `by`, and the row of the entry.
    fn adds(&mut self, account: AccountId, by: u8, cosigners: &[u8], op: Op) {
        let team = self
            .teams
            .iter_mut()
            .find(|team| team.account == account)
            .expect("the account has begun");
        let (seq, prev) = match team.state.head() {
            Some(head) => (head.seq.next().expect("a short log"), head.hash),
            None => (ChainSeq::MIN, Hash48::ZERO),
        };
        let signed = DecodedEntry {
            account,
            seq,
            prev,
            at: at(0),
            epoch: RestoreEpoch::ZERO,
            signer: Signer::Device(device(by)),
            op,
        };
        let text = format!("{signed:?}").into_bytes();
        team.decoder.register(text.clone(), signed.clone());
        let preimage = signing_input(&TEAM_LOG_DOMAIN, &text);
        let cosigs = cosigners.iter().map(|n| (device(*n), sign(*n, &preimage)));
        let entry = RawEntry {
            account,
            seq,
            prev,
            hash: entry_hash(&preimage),
            at: signed.at,
            epoch: signed.epoch,
            signer: signed.signer,
            op: signed.op,
            sig: sign(by, &preimage),
            cosigs: cosigs.collect(),
            assertions: Vec::new(),
            preimage,
            sealed: None,
        };
        let row = EntryRow {
            account,
            key: EntryKey {
                log: LogOf::Team,
                seq,
            },
            time: at(0),
            hash: entry.hash,
            entry: vec![1; 20],
        };
        let trusted = TrustedKeys::new(Vec::new());
        let before = team.state.clone();
        let after = replay(before, &[entry], &Sets, &trusted, &team.decoder, &[at(0)], at(0));
        team.state = after.expect("the entry of the team log is right");
        self.fx.reg.seed(&[Change::AddEntry(row)]);
        let mark = self.fx.reg.log_mark(&account, &LogOf::Team);
        let mark = mark.expect("the store answers").expect("there is an entry");
        self.memory.keep(&mark, Arc::new(team.state.clone()));
    }

    /// A space, archived `archived` seconds after the first entry.
    pub fn space(&mut self, space: SpaceId, archived: Option<u64>) {
        let row = SpaceRow {
            space,
            account: ACCOUNT,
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
            account: ACCOUNT,
            fact,
        };
        self.fx.reg.seed(&[Change::PutShareRow(row)]);
    }

    fn fact(&mut self, fact: SpaceFact) {
        let row = SpaceRowOf {
            account: ACCOUNT,
            fact,
        };
        self.fx.reg.seed(&[Change::PutSpaceRow(row)]);
    }

    /// The newest place of the team log.
    pub fn place(&self, account: AccountId) -> Place {
        let team = self.teams.iter().find(|team| team.account == account);
        let head = team.and_then(|team| team.state.head());
        let head = head.expect("the account has begun");
        Place {
            seq: head.seq,
            hash: head.hash,
            restores: RestoreEpoch::ZERO,
        }
    }

    /// The credential of somebody's laptop, given out a moment ago.
    pub fn known(&self, n: u8) -> Known {
        let account = if n == GUEST { ELSEWHERE } else { ACCOUNT };
        Known {
            who: Who {
                account,
                member: member(n),
                device: Some(device(n)),
            },
            family: None,
            nonce: CredentialNonce::from_bytes([n; 16]),
            rules: PolicyEpoch::new(1),
            place: self.place(account),
            reach: Reach::AllOfThePerson,
            since: at(NOW - 100),
            until: at(NOW + 3_500),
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
