//! Who could write in a space at an earlier moment (planning/architecture.md section 5.9): the member list
//! and the log of the team are looked up at the two places that an entry of the space's log names.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use azlin_chain::{
    verify_record, ChainRefusal, Head, RestoreNotice, RestoreRecord, RestoreRefusal, RestoreRow,
    RestoreRows, RestoreTrust, Restores, VerifiedRestore,
};
use azlin_known::{Read, Why};
use azlin_policy::Policy;
use azlin_regbase::{CosignedBy, DocumentKey, StrongColumns};
use azlin_seams::{
    AccountId, AccountKind, ChainSeq, DeviceId, Entropy, EntropyError, Epoch, FakeScheme, Hash48,
    KeyId, MemberKind, RestoreEpoch, SigAlg, SignatureVerifier, UnixTime, VerifyError,
};
use azlin_space_log::{
    check, Author, Before, Body, EndOfList, EntryName, EntryNumber, EntryRef, FilesRoot, Fits,
    Home, Kind, Losses, MayWrite, Members, NotTaken, Place, Position, ReadSoFar, Refusal, Sealed,
    ShownHead, Space, Taken, Unknown, Waits, WhichList, WithTheKey, Writer,
};
use azlin_spaces::{
    access, admit, settle, Due, DueReason, GrantRole, GrantTo, Grantee, HistoryMode, Obligation,
    Payer, PersonSays, Principal, RekeyReason, RoleThen, SpaceKind, SpaceOp, SpaceRefusal,
    SpaceRole, SpaceState, TakenOut, ToAsk, Writers,
};
use azlin_teamlog::{
    entry_bytes, read_entry, DecodedEntry, DeviceState, EntryCodec, GroupKind, GroupRole,
    GroupState, InviteSecret, Op, PublicKeys, RawEntry, Role, SentEntry, Signer, TeamState,
    TrustedKeys, Which, Wipe,
};
use azul_crypto::registry::SUITE_STRONG_1024;
use common::*;

/// When the lists are read, unless a test says something else: after everything that stands in them.
const LATER: UnixTime = UnixTime::from_secs(10_000);

/// The number of the device of member `n` that signs the entries of a space's log. The first device, `n`, signs
/// the entries of the log of the team.
fn strong(n: u8) -> DeviceId {
    device(100 + n)
}

/// 2,624 bytes that stand for the public signing keys of the device `strong(n)`.
fn bundle(n: u8) -> Vec<u8> {
    vec![100 + n; SIGNING_KEYS]
}

/// How long the public keys of suite 3 are: those that check signatures, and those that things are sealed to.
const SIGNING_KEYS: usize = 2_624;
const SEALING_KEYS: usize = 1_665;

/// The keys of a device or a person whose signatures are checked with these bytes.
fn keys(sig_pub: Vec<u8>) -> PublicKeys {
    let columns = StrongColumns::new(SUITE_STRONG_1024, vec![0; SEALING_KEYS], sig_pub);
    PublicKeys::from_columns(columns.expect("the lengths of the suite"))
        .expect("a suite to sign with")
}

/// The signatures of the team log in these tests: the first 32 bytes of the public keys are the fake key.
struct FirstBytes;

impl SignatureVerifier for FirstBytes {
    fn verify(
        &self,
        alg: SigAlg,
        public_key: &[u8],
        preimage: &[u8],
        sig: &[u8],
    ) -> Result<(), VerifyError> {
        FakeSets.verify(alg, &public_key[..32], preimage, sig)
    }
}

/// The records of the restores in these tests are right. Their signature is checked in the tests of the crate
/// that has them.
struct EveryRecord;

impl RestoreTrust for EveryRecord {
    fn check(&self, _record: &RestoreRecord) -> Result<(), RestoreRefusal> {
        Ok(())
    }
}

/// The record of the restore `number`, from a copy in which one list ends with `head`. The copy was made after the
/// restore `before`.
fn from_a_copy(number: u64, head: Head, before: RestoreEpoch) -> VerifiedRestore {
    let rows = RestoreRows::new([RestoreRow::Chain { head, before }]).expect("one row");
    let number = RestoreEpoch::new(number);
    let notice = RestoreNotice {
        record: rows.record(number, at(1_000)).expect("a later restore"),
        rows: rows.show(|_| true).expect("one row"),
    };
    verify_record(&notice, &EveryRecord).expect("the row stands in the tree")
}

/// The log of a team, made of signed and checked entries.
struct Team {
    account: AccountId,
    state: TeamState,
    /// Every entry with the leader's stamp.
    entries: Vec<(RawEntry, UnixTime)>,
    /// The state after each entry.
    after: Vec<TeamState>,
    /// The restores of this log.
    restores: Restores,
}

impl Team {
    /// The team of the account `n`. Member 1 is the owner.
    fn new(n: u8) -> Team {
        let mut team = Team {
            account: account(n),
            state: TeamState::empty(account(n)),
            entries: Vec::new(),
            after: Vec::new(),
            restores: Restores::new(),
        };
        let genesis = Op::Genesis {
            owner: member(1),
            device: device(1),
            member_keys: keys(vec![201; SIGNING_KEYS]),
            device_keys: keys(vec![1; SIGNING_KEYS]),
            random: account_random(n),
            policy: Policy::defaults(AccountKind::Team),
            names_key: KeyId::from_bytes([0x4E; KeyId::LEN]),
        };
        team.adds(1, &[], genesis, 1_000);
        team
    }

    /// The next entry, signed by the first device of member `by`, stamped `now` by the leader.
    fn adds(&mut self, by: u8, cosigners: &[u8], op: Op, now: u64) {
        self.adds_signed_at(now, by, cosigners, op, now);
    }

    /// The same for an entry that was signed at another time than the one at which it reached the leader.
    fn adds_signed_at(&mut self, signed_at: u64, by: u8, cosigners: &[u8], op: Op, now: u64) {
        let (seq, prev) = match self.state.head() {
            Some(head) => (head.seq.next().expect("a short log"), head.hash),
            None => (ChainSeq::MIN, Hash48::ZERO),
        };
        let entry = entry_bytes(&DecodedEntry {
            account: self.account,
            seq,
            prev,
            at: at(signed_at),
            epoch: self.state.tip().epoch(),
            signer: Signer::Device(device(by)),
            op,
            names: None,
        });
        let entry = entry.expect("a short entry");
        let sign = |n: u8| FakeScheme::sign(&KeyId::from_bytes([n; 32]), &entry);
        let along = |n: &u8| {
            let who = CosignedBy::Device { device: device(*n) };
            (who, sign(*n))
        };
        let read = read_entry(SentEntry {
            signatures: sign(by),
            cosigners: cosigners.iter().map(along).collect(),
            passkeys: Vec::new(),
            names: None,
            entry: entry.clone(),
        });
        self.takes(read.expect("the bytes of an entry"), at(now));
    }

    /// The entry is checked and applied.
    fn takes(&mut self, entry: RawEntry, stamp: UnixTime) {
        self.state = azlin_teamlog::replay(
            self.state.clone(),
            std::slice::from_ref(&entry),
            &FirstBytes,
            &TrustedKeys::none(),
            &EntryCodec,
            &[stamp],
            stamp,
        )
        .expect("the entry is right");
        self.entries.push((entry, stamp));
        self.after.push(self.state.clone());
    }

    /// Member `n` joins with its first device.
    fn joins(&mut self, n: u8, now: u64) {
        let secret = InviteSecret([n; 32]);
        let invite = Op::MemberInvite {
            member: member(n),
            kind: MemberKind::Person,
            role: Role::Member,
            invite_hash: azlin_teamlog::invite_hash(&secret),
            groups: BTreeSet::new(),
            app: None,
        };
        self.adds(1, &[], invite, now);
        let join = Op::MemberJoin {
            member: member(n),
            device: device(n),
            member_keys: keys(vec![200 + n; SIGNING_KEYS]),
            device_keys: keys(vec![n; SIGNING_KEYS]),
            secret,
        };
        self.adds(n, &[1], join, now);
    }

    /// Member `n` gets a second device with this key. The member lets it in with its first device, or an
    /// administrator does; then the device has to wait.
    fn gets_a_device(&mut self, n: u8, by: u8, sig_pub: Vec<u8>, now: u64) {
        let second = Op::DeviceAdd {
            member: member(n),
            device: strong(n),
            keys: keys(sig_pub),
            note: None,
        };
        self.adds(by, &[], second, now);
    }

    fn lets_in_with(&mut self, n: u8, sig_pub: Vec<u8>, now: u64) {
        self.joins(n, now);
        self.gets_a_device(n, n, sig_pub, now);
    }

    fn lets_in(&mut self, n: u8, now: u64) {
        self.lets_in_with(n, bundle(n), now);
    }

    fn has_group(&mut self, n: u8, parent: Option<u8>, now: u64) {
        let op = Op::GroupCreate {
            group: group(n),
            parent: parent.map(group),
        };
        self.adds(1, &[], op, now);
    }

    fn puts(&mut self, n: u8, into: u8, present: bool, now: u64) {
        let op = Op::GroupMember {
            group: group(into),
            member: member(n),
            present,
        };
        self.adds(1, &[], op, now);
    }

    /// The servers are set back to a copy that ends with this entry of the log.
    fn is_set_back_to(&mut self, last: u64) {
        let kept = last as usize + 1;
        let mut state = self.after[last as usize].clone();
        let number = self.state.tip().epoch().get() + 1;
        let head = state.head().expect("a genesis");
        let restore = from_a_copy(number, head, state.tip().epoch());
        state.raise_floor(&restore).expect("a later restore");
        self.restores.add(restore).expect("the only one");
        self.entries.truncate(kept);
        self.after.truncate(kept);
        self.state = state;
    }

    /// The place of the newest entry.
    fn place(&self) -> u64 {
        self.state.head().expect("a genesis").seq.get()
    }
}

/// An order that takes out one device.
fn taken_out(device: DeviceId) -> Op {
    Op::DeviceRemove {
        which: Which::One { device },
        wipe: Wipe::Keep,
    }
}

/// Whoever signs the next entries of the member list has read the log of the team to its end.
fn has_read(w: &mut World, team: &Team) {
    w.account.log.newest = seq(team.place());
}

/// Member 9 joins. Then the servers are set back to a copy from before that.
fn loses_two_entries(w: &mut World, team: &mut Team) {
    let kept = team.place();
    team.joins(9, 1_000);
    team.is_set_back_to(kept);
    w.account.log.is_restored_to(kept);
    w.restore = RestoreEpoch::new(1);
}

/// Member `n` of the team with its second device, as it stands in an entry that it signs.
fn author(n: u8) -> Author {
    let key = azlin_regbase::SignerPublic::new(azlin_regbase::new_key_suite(), &bundle(n));
    Author {
        home: Home::Here,
        member: member(n),
        device: strong(n),
        signer: key.expect("the right length").id(),
    }
}

/// A place of one of the lists, as somebody names it who knows no restore. Whether the hash is the right one is asked by whoever holds the
/// entries of the list ([`ReadSoFar`]), and not here.
fn named(number: u64) -> azlin_regbase::Place {
    azlin_regbase::Place {
        seq: seq(number),
        hash: hash_of_fill(0x5A),
        restores: RestoreEpoch::ZERO,
    }
}

fn places(space_chain: u64, team_log: u64) -> Position {
    Position {
        space_chain: named(space_chain),
        team_log: named(team_log),
    }
}

/// The answer of a device that finds every place in its lists.
struct FindsAll;

impl ReadSoFar for FindsAll {
    fn fits(&self, _: WhichList, _: &azlin_regbase::Place) -> Fits {
        Fits::Same
    }

    fn end(&self, _: WhichList) -> Option<EndOfList> {
        None
    }
}

/// What a device that has read both lists says about an author.
fn answer(space: &SpaceState, team: &Team, author: &Author, at: Position) -> Read<Writer> {
    Writers::new(space, &[&team.state], &team.restores, LATER).writer(author, &at)
}

fn may(space: &SpaceState, team: &Team, author: &Author, at: Position) -> bool {
    match answer(space, team, author, at) {
        Read::Known(Writer::May(key)) => {
            assert_eq!(key.id(), author.signer);
            true
        }
        Read::Known(Writer::MayNot) => false,
        Read::Known(Writer::NotYet { .. }) | Read::NotThere | Read::NotKnown(_) => {
            panic!("{author:?} at {at} is not known")
        }
    }
}

/// Bob (5) is in the group "sales" (2), which may write in the space. He leaves the group, and later takes
/// an old place for his entries. An honest entry from before that comes late is as good as ever.
#[test]
fn somebody_who_left_a_group_wrote_only_until_then() {
    let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
    let mut team = Team::new(1);
    team.has_group(1, None, 1_000);
    team.has_group(2, Some(1), 1_000);
    team.lets_in(5, 1_000);
    let before = team.place();
    team.puts(5, 2, true, 1_000);
    let joined = team.place();
    // The role is that of the group above.
    w.do_by(1, grant_op(g(1), SpaceRole::Editor));
    let bob = author(5);
    assert!(!may(&w.state, &team, &bob, places(1, before)));
    assert!(!may(&w.state, &team, &bob, places(0, joined)));
    assert!(may(&w.state, &team, &bob, places(1, joined)));
    team.puts(5, 2, false, 1_000);
    let left = team.place();
    assert!(!may(&w.state, &team, &bob, places(1, left)));
    assert!(may(&w.state, &team, &bob, places(1, joined)));
    // What the check of a new key asks: who was taken out since.
    let then = team.state.at_place(seq(left)).expect("it is read");
    let out: Vec<TakenOut> = then
        .taken_out_after(seq(joined))
        .map(|loss| TakenOut::new(loss, account(1), account(1)))
        .collect();
    assert_eq!(
        out,
        [TakenOut {
            at: seq(left),
            had: vec![g(1), g(2)],
        }]
    );
}

/// The membership of a project ends on its last day, and there is no entry then. A new key of the space
/// has a stamp from after that day, so at the place of the key nobody of the project counts any more.
#[test]
fn a_membership_with_an_end_is_over_at_the_next_entry_after_it() {
    let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
    let mut team = Team::new(1);
    team.has_group(2, None, 1_000);
    team.lets_in(5, 1_000);
    team.puts(5, 2, true, 1_000);
    let ends = Op::GroupRole {
        group: group(2),
        member: member(5),
        role: GroupRole::Member,
        ends: Some(at(5_000)),
    };
    team.adds(1, &[], ends, 1_000);
    let place = team.place();
    w.do_by(1, grant_op(g(2), SpaceRole::Editor));
    w.clock = 6_000;
    has_read(&mut w, &team);
    w.do_by(1, rekey_op(2, 2));
    let bob = author(5);
    assert!(may(&w.state, &team, &bob, places(1, place)));
    assert!(!may(&w.state, &team, &bob, places(2, place)));
}

#[test]
fn a_right_of_somebody_else_does_not_help() {
    let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
    let mut team = Team::new(1);
    for n in [5, 7, 8, 9] {
        team.lets_in(n, 1_000);
    }
    let all_here = team.place();
    w.do_by(1, grant_op(m(5), SpaceRole::Editor));
    w.do_by(1, grant_op(m(7), SpaceRole::Viewer));
    w.do_by(1, grant_op(m(8), SpaceRole::Uploader));
    let now = places(3, all_here);
    assert!(may(&w.state, &team, &author(5), now));
    // A role that only reads, one that only writes, and none.
    for n in [7, 8, 9] {
        assert!(!may(&w.state, &team, &author(n), now), "member {n}");
    }
    // Carol (7) signs with her own device and says that she is Bob (5).
    let as_bob = Author {
        member: member(5),
        ..author(7)
    };
    assert!(!may(&w.state, &team, &as_bob, now));
    // Somebody of another account who has the same member id as Bob, and somebody who says that he is a
    // guest from the very account of the space.
    for home in [2, 1] {
        let mut other = Team::new(home);
        other.lets_in(5, 1_000);
        let guest = Author {
            home: Home::Elsewhere {
                account: account(home),
                log: named(other.place()),
            },
            ..author(5)
        };
        let teams = [&team.state, &other.state];
        assert_eq!(
            Writers::new(&w.state, &teams, &team.restores, LATER).writer(&guest, &now),
            Read::Known(Writer::MayNot)
        );
    }
    // Bob's device was stolen and taken out. Whoever has it names a place from after that.
    team.adds(1, &[], taken_out(strong(5)), 1_000);
    assert!(!may(&w.state, &team, &author(5), places(3, team.place())));
    // A place at which the device did not belong to the team yet.
    assert!(!may(&w.state, &team, &author(5), places(3, 1)));
}

/// Somebody from account 2. The account of the space has the members 1 to 12, and a member of it is no guest.
const GUEST: u8 = 20;

/// A guest has his right in the member list of the space, and his device in the log of his own account.
#[test]
fn a_guest_is_looked_up_in_the_log_of_his_own_account() {
    let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
    let team = Team::new(1);
    let mut home = Team::new(2);
    home.lets_in(GUEST, 1_000);
    let with_device = home.place();
    let grantee = Grantee::External {
        account: account(2),
        member: member(GUEST),
    };
    w.do_by(1, grant_op(grantee, SpaceRole::Editor));
    let out = taken_out(strong(GUEST));
    home.adds(GUEST, &[], out, 1_000);
    let guest = |log: u64| Author {
        home: Home::Elsewhere {
            account: account(2),
            log: named(log),
        },
        ..author(GUEST)
    };
    let teams = [&team.state, &home.state];
    let writers = Writers::new(&w.state, &teams, &team.restores, LATER);
    let place = places(1, 0);
    assert!(matches!(
        writers.writer(&guest(with_device), &place),
        Read::Known(Writer::May(_))
    ));
    assert_eq!(
        writers.writer(&guest(home.place()), &place),
        Read::Known(Writer::MayNot)
    );
    // The log of the guest's account is not at hand, or not that far. Nobody can say then.
    let unread = Read::NotKnown(Why::NoAnswer);
    assert_eq!(writers.writer(&guest(home.place() + 1), &place), unread);
    assert_eq!(answer(&w.state, &team, &guest(with_device), place), unread);
    // He makes up a place in the log of the team. Everybody after him would have to name this one or a
    // later one, and nobody could write any more.
    let made_up = places(1, 1_000_000);
    assert_eq!(writers.writer(&guest(with_device), &made_up), unread);
}

/// Eve may write in the space. Her program signs an entry as somebody of an account that does not exist, and no server can show
/// that account. RED when a device waits for it: then nobody comes past her entry any more.
#[test]
fn somebody_whom_nobody_let_in_is_refused_without_his_log() {
    let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
    let team = Team::new(1);
    let of = |home: u8, n: u8| Author {
        home: Home::Elsewhere {
            account: account(home),
            log: named(1_000_000),
        },
        ..author(n)
    };
    let carol = of(2, GUEST);
    let lets_in = |role| {
        let grantee = Grantee::External {
            account: account(2),
            member: member(GUEST),
        };
        grant_op(grantee, role)
    };
    let (no, unread) = (Read::Known(Writer::MayNot), Read::NotKnown(Why::NoAnswer));
    assert_eq!(answer(&w.state, &team, &carol, places(0, 0)), no);

    // Without a passkey the order waits. It can still let her in, so her account has to be asked.
    w.account.person = PersonSays::No;
    w.do_by(1, lets_in(SpaceRole::Editor));
    assert_eq!(answer(&w.state, &team, &carol, places(1, 0)), unread);
    w.account.person = PersonSays::Yes;
    w.do_by(1, lets_in(SpaceRole::Editor));
    let teams = [&team.state];
    let lists = Writers::new(&w.state, &teams, &team.restores, w.now());
    let his_device = ToAsk::Device {
        account: account(2),
        device: carol.device,
    };
    let guest = Read::Known(RoleThen {
        role: None,
        rank: Role::Guest,
    });
    assert_eq!(lists.writer(&carol, &places(2, 0)), unread);
    assert_eq!(lists.to_ask(&carol, &places(2, 0)), [his_device]);
    // The first place is from before she was let in. The others belong to nobody: a colleague of hers, and an account
    // that nobody knows.
    for (who, list) in [(carol, 0), (of(2, GUEST + 1), 2), (of(3, GUEST), 2)] {
        let at = places(list, 0);
        assert_eq!(lists.writer(&who, &at), no, "{who:?}");
        assert_eq!(lists.to_ask(&who, &at), [], "{who:?}");
        assert_eq!(lists.standing(&who, &at), guest, "{who:?}");
    }
    let since = w.state.chain().entries()[0].at;
    let still = lists.still(&of(3, GUEST));
    assert_eq!(still, Read::Known(MayWrite::NoMore { since }));
    // How far the list goes has to be known first.
    let later = places(3, 0);
    assert_eq!(lists.writer(&of(3, GUEST), &later), unread);
}

#[test]
fn a_place_that_was_not_read_is_not_a_no() {
    let empty = SpaceState::new(space(1), account(1));
    let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
    let mut team = Team::new(1);
    team.lets_in(5, 1_000);
    w.do_by(1, grant_op(m(5), SpaceRole::Editor));
    let place = team.place();
    let unread = Read::NotKnown(Why::NoAnswer);
    for at in [places(2, place), places(1, place + 1)] {
        assert_eq!(answer(&w.state, &team, &author(5), at), unread, "{at}");
    }
    assert_eq!(answer(&empty, &team, &author(5), places(0, place)), unread);
    // Without the member list nobody can say that the space never had a new key.
    let keys = |space: &SpaceState| {
        let writers = Writers::new(space, &[], &team.restores, LATER);
        writers.key_changes().map(<[_]>::len)
    };
    assert_eq!(keys(&empty), Read::NotKnown(Why::NoAnswer));
    assert_eq!(keys(&w.state), Read::Known(0));
    // A device that no list has ever had.
    assert_eq!(
        answer(&w.state, &team, &author(9), places(1, place)),
        Read::NotThere
    );
}

/// Bob (5) and Carol (7) are in "sales" (2). Bob leaves it. Later "sales" becomes editor of a space that he can
/// read. He names this entry of the member list, and from the log of the team the place at which he was in
/// "sales". Every single thing that he says is true.
#[test]
fn who_left_the_group_before_it_got_the_role_does_not_write_with_it() {
    for is_set_back in [false, true] {
        let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
        let mut team = Team::new(1);
        team.has_group(2, None, 1_000);
        for n in [5, 7] {
            team.lets_in(n, 1_000);
            team.puts(n, 2, true, 1_000);
        }
        let in_sales = team.place();
        if is_set_back {
            loses_two_entries(&mut w, &mut team);
        }
        team.puts(5, 2, false, 2_000);
        has_read(&mut w, &team);
        w.do_by(1, grant_op(g(2), SpaceRole::Editor));
        assert!(!may(&w.state, &team, &author(5), places(1, in_sales)));
        // The laptop of Carol had not read on either, and she was never out.
        assert!(may(&w.state, &team, &author(7), places(1, in_sales)));
        assert!(may(&w.state, &team, &author(7), places(1, team.place())));
    }
}

/// After that a manager whose phone was off for a week takes Eve (8) out. His entry names the place that the
/// phone had read, and it is a lower one. The place that counts for Bob does not go back with it.
#[test]
fn a_late_removal_with_an_old_place_lifts_nobody_below_an_earlier_grant() {
    for is_set_back in [false, true] {
        let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
        let mut team = Team::new(1);
        team.has_group(2, None, 1_000);
        for n in [5, 7, 8] {
            team.lets_in(n, 1_000);
            team.puts(n, 2, true, 1_000);
        }
        let in_sales = team.place();
        w.do_by(1, grant_op(m(8), SpaceRole::Editor));
        if is_set_back {
            loses_two_entries(&mut w, &mut team);
        }
        team.puts(5, 2, false, 2_000);
        has_read(&mut w, &team);
        w.do_by(1, grant_op(g(2), SpaceRole::Editor));
        w.names(in_sales);
        w.do_by(1, revoke_op(m(8)));
        for entry in [2, 3] {
            let at = places(entry, in_sales);
            assert!(!may(&w.state, &team, &author(5), at), "entry {entry}");
            assert!(may(&w.state, &team, &author(7), at), "entry {entry}");
        }
    }
}

/// Eve (5) leaves the team. What she made before that counts, also when it comes late. From the next entry of
/// the member list on whose author knew that she is out, an old place helps her no more.
#[test]
fn an_old_place_in_the_team_log_gives_no_right_of_today() {
    for is_set_back in [false, true] {
        let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
        let mut team = Team::new(1);
        for n in [5, 7] {
            team.lets_in(n, 1_000);
        }
        let was_there = team.place();
        w.do_by(1, grant_op(m(5), SpaceRole::Editor));
        if is_set_back {
            loses_two_entries(&mut w, &mut team);
        }
        team.adds(1, &[], Op::MemberRemove { member: member(5) }, 2_000);
        w.account.leaves(5, team.place());
        w.do_by(1, grant_op(m(7), SpaceRole::Editor));
        assert!(may(&w.state, &team, &author(5), places(1, was_there)));
        assert!(!may(&w.state, &team, &author(5), places(2, was_there)));
        assert!(may(&w.state, &team, &author(7), places(2, was_there)));
    }
}

/// The author of a grant had read two entries of the team log that the servers lost afterwards. The log is
/// shorter now than the place that he names, and everybody goes on writing all the same.
#[test]
fn a_place_that_went_with_a_restore_is_forgotten() {
    let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
    let mut team = Team::new(1);
    team.lets_in(5, 1_000);
    let kept = team.place();
    w.account.log.newest = seq(kept + 2);
    w.do_by(1, grant_op(m(5), SpaceRole::Editor));
    loses_two_entries(&mut w, &mut team);
    assert!(may(&w.state, &team, &author(5), places(1, kept)));
    // Whoever has not read the record of the restore cannot know what was lost.
    let teams = [&team.state];
    let no_record = Restores::new();
    let writers = Writers::new(&w.state, &teams, &no_record, LATER);
    assert_eq!(
        writers.writer(&author(5), &places(1, kept)),
        Read::NotKnown(Why::NoAnswer)
    );
}

/// The laptop of a guest is stolen, and he takes it out in the log of his own account. After that he gets a
/// role here. Whoever has the laptop names the place at which it still belonged to him.
#[test]
fn a_guest_is_looked_up_no_earlier_than_at_the_place_of_his_grant() {
    for is_set_back in [false, true] {
        let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
        let team = Team::new(1);
        let mut home = Team::new(2);
        home.lets_in(GUEST, 1_000);
        let with_laptop = home.place();
        let mut log = FakeLog::first();
        if is_set_back {
            home.joins(9, 1_000);
            home.is_set_back_to(with_laptop);
            log.is_restored_to(with_laptop);
        }
        let stolen = taken_out(strong(GUEST));
        home.adds(GUEST, &[], stolen, 1_000);
        log.newest = seq(home.place());
        w.account.guests = Read::Known(log.clone());
        let grant = SpaceOp::Grant {
            to: GrantTo::Guest {
                account: account(2),
                member: member(GUEST),
                first_entry: log.hash_at(seq(0)),
                log: log.newest_place(),
            },
            role: GrantRole::Editor,
            cap_bytes: None,
            payer: Payer::Owner,
        };
        w.do_by(1, grant);
        let guest = Author {
            home: Home::Elsewhere {
                account: account(2),
                log: named(with_laptop),
            },
            ..author(GUEST)
        };
        let teams = [&team.state, &home.state];
        let writers = Writers::new(&w.state, &teams, &home.restores, LATER);
        assert_eq!(
            writers.writer(&guest, &places(1, 0)),
            Read::Known(Writer::MayNot)
        );
    }
}

/// The answer for an earlier moment is the one that the node gave then (`access`).
#[test]
fn at_every_place_the_answer_is_the_one_of_that_moment() {
    let mut rng = azlin_seams::sim::Rng::new(7);
    let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
    let mut team = Team::new(1);
    team.has_group(1, None, 1_000);
    team.has_group(2, Some(1), 1_000);
    team.has_group(3, None, 1_000);
    for n in [5, 7, 8] {
        team.lets_in(n, 1_000);
    }
    let first = team.after.len() - 1;
    let mut spaces = vec![w.state.clone()];
    let grantees = [m(5), m(7), m(8), g(1), g(2), g(3)];
    let roles = SpaceRole::ALL;
    while spaces.len() < 40 {
        let mut upto = |n: usize| rng.below(n as u64).unwrap_or(0) as usize;
        let who = [5u8, 7, 8][upto(3)];
        let into = upto(3) as u8 + 1;
        let present = upto(2) == 0;
        team.puts(who, into, present, 1_000);
        let grantee = grantees[upto(6)];
        let op = if upto(3) == 0 {
            revoke_op(grantee)
        } else {
            grant_op(grantee, roles[upto(roles.len())])
        };
        if w.submit_by(1, op).is_ok() {
            spaces.push(w.state.clone());
        }
    }
    let mut answers = BTreeMap::from([(false, 0usize), (true, 0)]);
    for (chain_place, space) in spaces.iter().enumerate() {
        for (log_place, then) in team.after.iter().enumerate().skip(first) {
            for n in [5, 7, 8] {
                let principal = Principal::Member {
                    member: member(n),
                    groups: then.effective_groups(&member(n), at(1_000)),
                };
                let caps = access(space, &principal, at(1_000));
                let expected = caps.can_read() && caps.can_write();
                let at = places(chain_place as u64, log_place as u64);
                assert_eq!(
                    may(&w.state, &team, &author(n), at),
                    expected,
                    "{n} at {at}"
                );
                *answers.entry(expected).or_default() += 1;
            }
        }
    }
    assert!(answers.values().all(|count| *count > 100), "{answers:?}");
}

/// Numbers for keys that are the same in each run.
struct Dice(azlin_seams::sim::Rng);

impl Entropy for Dice {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        self.0.fill_bytes(out);
        Ok(())
    }
}

/// The second device of member 5, with real keys.
struct Laptop {
    key: DocumentKey,
    dice: Dice,
}

/// The sealed bytes of an entry, opened, and what a head says about it.
struct Shown {
    bytes: Vec<u8>,
    entry: EntryRef,
}

impl Laptop {
    fn new() -> Laptop {
        let mut dice = Dice(azlin_seams::sim::Rng::new(3));
        let key = DocumentKey::generate(&mut dice).expect("a key");
        Laptop { key, dice }
    }

    fn public(&self) -> Vec<u8> {
        self.key.public().keys().to_vec()
    }

    /// Makes an entry with the first key of the space, looked up at this position.
    fn writes(&mut self, number: u64, before: Before, position: Position) -> Shown {
        let body = Body {
            space: space(1),
            number: EntryNumber::new(number).expect("not 0"),
            before,
            root: FilesRoot::from_bytes([number as u8; 32]),
            added: Vec::new(),
            replaced: Vec::new(),
            author: Author {
                home: Home::Here,
                member: member(5),
                device: strong(5),
                signer: self.key.public().id(),
            },
            position,
            key_epoch: Epoch::FIRST,
            restore_epoch: RestoreEpoch::ZERO,
            made_at: UnixTime::from_secs(2_000),
            kind: Kind::Change {
                rows: Sealed::of(b"a sealed list"),
                losses: Losses::none(0),
            },
        };
        let written = body.sign(&self.key, &mut self.dice).expect("it is signed");
        Shown {
            bytes: written.bytes().to_vec(),
            entry: written.at(EntryName::from_bytes([number as u8; EntryName::LEN])),
        }
    }
}

/// What a device says at `now` when the head points to this entry.
fn look(w: &World, team: &Team, now: UnixTime, shown: &Shown) -> Result<Taken, NotTaken> {
    let teams = [&team.state];
    let writers = Writers::new(&w.state, &teams, &team.restores, now);
    let space = Space {
        id: space(1),
        place: Place::OneAfterTheOther,
        members: &writers,
        lists: &FindsAll,
        restores: &[],
        waits: &Waits::new(),
    };
    let entry = &shown.entry;
    let head = ShownHead::from_server(entry.number(), RestoreEpoch::ZERO, &entry.to_head_value())
        .expect("the value of a head");
    check(Read::Known(&shown.bytes), &space, &head)
}

/// From the two signed lists to the entry, with real keys: Bob's entry counts until he is taken out. The
/// one that he makes with the old key and an old place after that does not, once the space has a new key.
#[test]
fn an_entry_is_checked_against_the_two_signed_lists() {
    let mut laptop = Laptop::new();
    let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
    let mut team = Team::new(1);
    team.lets_in_with(5, laptop.public(), 1_000);
    w.do_by(1, grant_op(m(5), SpaceRole::Editor));
    let position = places(1, team.place());
    let first = laptop.writes(1, Before::First, position);
    let second = laptop.writes(2, Before::After(first.entry), position);
    assert!(matches!(
        look(&w, &team, LATER, &first),
        Ok(Taken::Newest(_))
    ));

    team.adds(1, &[], Op::MemberRemove { member: member(5) }, 1_000);
    w.account.leaves(5, team.place());
    let after = azlin_spaces::UpTo::Entry(first.entry.point);
    has_read(&mut w, &team);
    w.do_by(1, rekey_after(2, 2, after));
    assert!(matches!(
        look(&w, &team, LATER, &first),
        Ok(Taken::Newest(_))
    ));
    assert!(matches!(
        look(&w, &team, LATER, &second),
        Err(NotTaken::Refused(Refusal::NoRightAtTheNewKey { .. }))
    ));
}

/// Bob (5) made two entries at this place of the two lists. The new key names the first one.
struct TwoEntries {
    first: Shown,
    second: Shown,
}

impl TwoEntries {
    fn of(laptop: &mut Laptop, position: Position) -> TwoEntries {
        let first = laptop.writes(1, Before::First, position);
        let second = laptop.writes(2, Before::After(first.entry), position);
        TwoEntries { first, second }
    }

    /// Until now both count. From the new key on the second one does not, although it names the old place.
    fn end_with_a_new_key(&self, w: &mut World, team: &Team) {
        for shown in [&self.first, &self.second] {
            let taken = look(w, team, LATER, shown);
            assert!(matches!(taken, Ok(Taken::Newest(_))), "{taken:?}");
        }
        has_read(w, team);
        let after = azlin_spaces::UpTo::Entry(self.first.entry.point);
        w.do_by(1, rekey_after(2, 2, after));
        assert!(matches!(
            look(w, team, LATER, &self.first),
            Ok(Taken::Newest(_))
        ));
        assert!(matches!(
            look(w, team, LATER, &self.second),
            Err(NotTaken::Refused(Refusal::NoRightAtTheNewKey { .. }))
        ));
    }
}

/// Bob (5) may only read from now on. Only a new key ends his right to write, so one is due.
#[test]
fn an_editor_who_becomes_a_viewer_makes_a_new_key_due() {
    let mut laptop = Laptop::new();
    let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
    let mut team = Team::new(1);
    team.lets_in_with(5, laptop.public(), 1_000);
    w.do_by(1, grant_op(m(5), SpaceRole::Editor));
    let entries = TwoEntries::of(&mut laptop, places(1, team.place()));
    let effects = w.do_by(1, grant_op(m(5), SpaceRole::Viewer));
    assert_eq!(
        effects.obligations,
        [Obligation::RekeyDue {
            space: space(1),
            reason: RekeyReason::Removal,
        }]
    );
    // He goes on reading, so he keeps the keys that he has.
    assert!(effects.stop_serving.is_empty());
    entries.end_with_a_new_key(&mut w, &team);
}

/// What a manager's computer that has read these lists says at `now` about the next key.
fn due(w: &World, teams: &[&Team], now: UnixTime) -> Read<Vec<Due>> {
    let none = Restores::new();
    let restores = teams.first().map_or(&none, |team| &team.restores);
    let teams: Vec<&TeamState> = teams.iter().map(|team| &team.state).collect();
    Writers::new(&w.state, &teams, restores, now).key_is_due()
}

/// Member `n` of the account `home` has lost a right.
fn lost_since(since: UnixTime, home: u8, n: u8) -> Due {
    Due {
        since,
        reason: DueReason::Member {
            account: account(home),
            member: member(n),
        },
    }
}

/// When the memberships of these tests end.
const FRIDAY: UnixTime = UnixTime::from_secs(5_000);

/// Members 5 and 7 are in the group "fair" (2) until Friday, and "fair" may write in the space. Member 7 may
/// write by himself as well.
fn a_group_until_friday(laptop: &Laptop) -> (World, Team) {
    let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
    let mut team = Team::new(1);
    team.has_group(2, None, 1_000);
    team.lets_in_with(5, laptop.public(), 1_000);
    team.lets_in(7, 1_000);
    for n in [5, 7] {
        team.puts(n, 2, true, 1_000);
        let ends = Op::GroupRole {
            group: group(2),
            member: member(n),
            role: GroupRole::Member,
            ends: Some(FRIDAY),
        };
        team.adds(1, &[], ends, 1_000);
    }
    w.do_by(1, grant_op(g(2), SpaceRole::Editor));
    w.do_by(1, grant_op(m(7), SpaceRole::Editor));
    (w, team)
}

/// On Friday no entry comes that says so. A manager's computer that reads the lists finds it.
#[test]
fn a_membership_that_ended_on_its_day_makes_a_new_key_due() {
    let mut laptop = Laptop::new();
    let (mut w, team) = a_group_until_friday(&laptop);
    let entries = TwoEntries::of(&mut laptop, places(2, team.place()));
    assert_eq!(
        due(&w, &[&team], a_second_before(FRIDAY)),
        Read::Known(Vec::new())
    );
    // Member 7 goes on as before, so he is not among them.
    let bob = lost_since(FRIDAY, 1, 5);
    for now in [FRIDAY, LATER] {
        assert_eq!(due(&w, &[&team], now), Read::Known(vec![bob]), "{now:?}");
    }
    // Without the log of the team nobody can say that nobody left.
    assert_eq!(due(&w, &[], LATER), Read::NotKnown(Why::NoAnswer));
    w.clock = FRIDAY.as_secs() + 1_000;
    entries.end_with_a_new_key(&mut w, &team);
    assert_eq!(due(&w, &[&team], LATER), Read::Known(Vec::new()));
}

/// A key that the leader stamps with the very second of an end was made for the people of the second before.
#[test]
fn a_key_of_the_second_in_which_a_membership_ends_does_not_know_it() {
    let (mut w, team) = a_group_until_friday(&Laptop::new());
    let bob = Read::Known(vec![lost_since(FRIDAY, 1, 5)]);
    for (stamp, number) in [(a_second_before(FRIDAY), 2), (FRIDAY, 3)] {
        w.clock = stamp.as_secs() - 10;
        gets_a_key(&mut w, &team, number);
        assert_eq!(due(&w, &[&team], LATER), bob, "{stamp:?}");
    }
    w.clock = FRIDAY.as_secs() - 9;
    gets_a_key(&mut w, &team, 4);
    assert_eq!(due(&w, &[&team], LATER), Read::Known(Vec::new()));
}

/// The project "fair" (2) may write in the space, and it is over on Friday. Bob (5) is in it, and member 7
/// owns it.
fn a_project_until_friday(laptop: &Laptop) -> (World, Team) {
    let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
    let mut team = Team::new(1);
    team.has_group(2, None, 1_000);
    team.lets_in_with(5, laptop.public(), 1_000);
    team.lets_in(7, 1_000);
    let is_a_project = Op::GroupKind {
        group: group(2),
        kind: GroupKind::Project,
    };
    team.adds(1, &[], is_a_project, 1_000);
    team.puts(5, 2, true, 1_000);
    team.puts(7, 2, true, 1_000);
    let owns_it = Op::GroupRole {
        group: group(2),
        member: member(7),
        role: GroupRole::Owner,
        ends: None,
    };
    team.adds(1, &[], owns_it, 1_000);
    let is_over = Op::GroupState {
        group: group(2),
        state: GroupState::Active,
        ends: Some(FRIDAY),
    };
    team.adds(1, &[], is_over, 1_000);
    w.do_by(1, grant_op(g(2), SpaceRole::Editor));
    (w, team)
}

/// The memberships of a project have no end of their own. All the same everybody but its owner is out on
/// its day.
#[test]
fn the_end_day_of_a_project_makes_a_new_key_due() {
    let mut laptop = Laptop::new();
    let (mut w, team) = a_project_until_friday(&laptop);
    let entries = TwoEntries::of(&mut laptop, places(1, team.place()));
    assert_eq!(
        due(&w, &[&team], a_second_before(FRIDAY)),
        Read::Known(Vec::new())
    );
    let bob = lost_since(FRIDAY, 1, 5);
    assert_eq!(due(&w, &[&team], FRIDAY), Read::Known(vec![bob]));
    w.clock = FRIDAY.as_secs() + 1_000;
    entries.end_with_a_new_key(&mut w, &team);
    assert_eq!(due(&w, &[&team], LATER), Read::Known(Vec::new()));
}

/// The space of a team in which Bob (5) and member 7 are in "sales" (2), which is a part of "office" (1).
/// Member 8 is in "office" alone.
fn an_office(granted: &[(Grantee, SpaceRole)]) -> (World, Team) {
    let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
    let mut team = Team::new(1);
    team.has_group(1, None, 1_000);
    team.has_group(2, Some(1), 1_000);
    team.has_group(3, None, 1_000);
    for (n, into) in [(5, 2), (7, 2), (8, 1)] {
        team.lets_in(n, 1_000);
        team.puts(n, into, true, 1_000);
    }
    for (grantee, role) in granted {
        w.do_by(1, grant_op(*grantee, *role));
    }
    (w, team)
}

/// A new key whose author has read both lists to their end.
fn gets_a_key(w: &mut World, team: &Team, number: u8) {
    has_read(w, team);
    w.do_by(1, rekey_op(number.into(), number));
}

/// Nobody writes into the member list of a space that somebody has left the team. The space needs a new key
/// all the same, and one that he could not open does not.
#[test]
fn somebody_who_left_the_team_makes_a_new_key_due_in_each_space_that_he_could_open() {
    let nothing = Read::Known(Vec::new());
    let is_out = || Op::MemberRemove { member: member(5) };
    let is_suspended = || Op::MemberSuspend { member: member(5) };
    let out_of_sales = || Op::GroupMember {
        group: group(2),
        member: member(5),
        present: false,
    };
    // Whose grant the space has, and whether a removal and the end of his time in "sales" matter to it.
    for (granted, by_a_removal, by_the_group) in [
        ((m(5), SpaceRole::Viewer), true, false),
        ((g(1), SpaceRole::Editor), true, true),
        ((g(3), SpaceRole::Editor), false, false),
        ((m(7), SpaceRole::Editor), false, false),
        // An uploader never had the key.
        ((m(5), SpaceRole::Uploader), false, false),
    ] {
        for (op, matters) in [
            (is_out(), by_a_removal),
            (is_suspended(), by_a_removal),
            (out_of_sales(), by_the_group),
        ] {
            let (mut w, mut team) = an_office(&[granted]);
            assert_eq!(due(&w, &[&team], LATER), nothing);
            let name = op.name();
            team.adds(1, &[], op, 2_000);
            let bob = matters.then(|| lost_since(at(2_000), 1, 5));
            let expected = Read::Known(bob.into_iter().collect());
            assert_eq!(due(&w, &[&team], LATER), expected, "{name}, {granted:?}");
            w.clock = 3_000;
            gets_a_key(&mut w, &team, 2);
            assert_eq!(due(&w, &[&team], LATER), nothing, "{name}, {granted:?}");
        }
    }
}

/// Bob (5) is out of the group for a while. An entry that he makes later and that names a place from that
/// time is one that nobody can tell from an honest one without a new key.
#[test]
fn somebody_who_is_in_again_makes_a_new_key_due() {
    let (mut w, mut team) = an_office(&[(g(2), SpaceRole::Editor)]);
    team.puts(5, 2, false, 2_000);
    team.puts(5, 2, true, 3_000);
    let bob = lost_since(at(2_000), 1, 5);
    assert_eq!(due(&w, &[&team], LATER), Read::Known(vec![bob]));
    w.clock = 4_000;
    gets_a_key(&mut w, &team, 2);
    assert_eq!(due(&w, &[&team], LATER), Read::Known(Vec::new()));
}

/// The phone of member 7 is lost. The member goes on with the other device, and whoever has the phone has
/// the key.
#[test]
fn a_lost_device_makes_a_new_key_due() {
    let is_lost = || taken_out(strong(7));
    let (mut w, mut team) = an_office(&[(m(7), SpaceRole::Viewer)]);
    team.adds(1, &[], is_lost(), 2_000);
    let phone = Due {
        since: at(2_000),
        reason: DueReason::Device {
            account: account(1),
            member: member(7),
            device: strong(7),
        },
    };
    assert_eq!(due(&w, &[&team], LATER), Read::Known(vec![phone]));
    w.clock = 3_000;
    gets_a_key(&mut w, &team, 2);
    assert_eq!(due(&w, &[&team], LATER), Read::Known(Vec::new()));
    // Member 7 never had the key of this space.
    let (w, mut team) = an_office(&[(m(5), SpaceRole::Editor)]);
    team.adds(1, &[], is_lost(), 2_000);
    assert_eq!(due(&w, &[&team], LATER), Read::Known(Vec::new()));
}

/// "Sales" (2) is no part of "office" (1) any more. Everybody in it loses what "office" had, but the one who
/// has a grant of his own.
#[test]
fn a_group_that_moves_away_makes_a_new_key_due_for_everybody_in_it() {
    let granted = [(g(1), SpaceRole::Editor), (m(7), SpaceRole::Manager)];
    for (granted, who) in [(&granted[..1], vec![5, 7]), (&granted[..], vec![5])] {
        let (w, mut team) = an_office(granted);
        let moves = Op::GroupMove {
            group: group(2),
            new_parent: group(3),
        };
        team.adds(1, &[], moves, 2_000);
        let lost = who.into_iter().map(|n| lost_since(at(2_000), 1, n));
        assert_eq!(due(&w, &[&team], LATER), Read::Known(lost.collect()));
    }
}

/// Anna makes a new key and names place 11 of the team log. Then the servers are set back to a copy that ends
/// with entry 9, and Bob (5) is out with the new entry 10. She did not know that, although 10 is less than 11.
#[test]
fn a_key_from_before_a_restore_does_not_know_what_came_after_it() {
    let (mut w, mut team) = an_office(&[(g(2), SpaceRole::Editor)]);
    let kept = team.place();
    team.joins(9, 1_000);
    let named = team.place();
    w.clock = 2_000;
    gets_a_key(&mut w, &team, 2);
    team.is_set_back_to(kept);
    w.account.log.is_restored_to(kept);
    w.restore = RestoreEpoch::new(1);
    assert_eq!(due(&w, &[&team], LATER), Read::Known(Vec::new()));
    team.puts(5, 2, false, 3_000);
    assert!(kept < team.place() && team.place() < named);
    let bob = lost_since(at(3_000), 1, 5);
    assert_eq!(due(&w, &[&team], LATER), Read::Known(vec![bob]));
    // Without the record of the restore nobody can say what she had read.
    let records = std::mem::replace(&mut team.restores, Restores::new());
    assert_eq!(due(&w, &[&team], LATER), Read::NotKnown(Why::NoAnswer));
    team.restores = records;
    w.clock = 4_000;
    gets_a_key(&mut w, &team, 3);
    assert_eq!(due(&w, &[&team], LATER), Read::Known(Vec::new()));
}

/// Anna makes a new key and names place 11 of the team log. Then the servers are set back to a copy that ends with entry 9. Every author is
/// looked up at the place of the key once more, and nobody waits until the log has an entry 11 again.
#[test]
fn a_key_from_before_a_restore_stops_nobody() {
    let (mut w, mut team) = an_office(&[(g(2), SpaceRole::Editor)]);
    let kept = team.place();
    team.joins(9, 1_000);
    w.clock = 2_000;
    gets_a_key(&mut w, &team, 2);
    team.is_set_back_to(kept);
    let key = w.state.key_changes().last().expect("the new key").at;
    assert!(kept < key.team_log.seq.get());
    for n in [5, 7] {
        assert!(may(&w.state, &team, &author(n), key), "member {n}");
    }
    let records = std::mem::replace(&mut team.restores, Restores::new());
    let unread = Read::NotKnown(Why::NoAnswer);
    assert_eq!(answer(&w.state, &team, &author(5), key), unread);
    team.restores = records;
}

/// The key names no place in the log of a guest's own account, so there the time says whether it knew.
#[test]
fn a_guest_who_left_his_own_team_makes_a_new_key_due() {
    let guest = Grantee::External {
        account: account(2),
        member: member(GUEST),
    };
    let (mut w, team) = an_office(&[(guest, SpaceRole::Editor)]);
    let mut home = Team::new(2);
    home.lets_in(GUEST, 1_000);
    let out = Op::MemberRemove {
        member: member(GUEST),
    };
    home.adds(1, &[], out, 2_000);
    let expected = Read::Known(vec![lost_since(at(2_000), 2, GUEST)]);
    assert_eq!(due(&w, &[&team, &home], LATER), expected);
    // Without the log of the other team nothing is said about him.
    assert_eq!(due(&w, &[&team], LATER), Read::Known(Vec::new()));
    w.clock = 3_000;
    gets_a_key(&mut w, &team, 2);
    assert_eq!(due(&w, &[&team, &home], LATER), Read::Known(Vec::new()));
}

/// Anna's computer had not read that Bob (5) was out when it made the new key. So Bob counts at the place
/// that this key names, and the space needs one more.
#[test]
fn a_key_whose_author_missed_the_loss_is_followed_by_another_one() {
    let ends_at = |time| Op::GroupRole {
        group: group(2),
        member: member(5),
        role: GroupRole::Member,
        ends: Some(at(time)),
    };
    for op in [Op::MemberRemove { member: member(5) }, ends_at(2_500)] {
        let (mut w, mut team) = an_office(&[(g(2), SpaceRole::Editor)]);
        let read_so_far = team.place();
        team.adds(1, &[], op, 2_000);
        w.clock = 3_000;
        has_read(&mut w, &team);
        w.names(read_so_far);
        let stamp = w.now();
        w.do_by(1, rekey_op(2, 2));
        w.named = None;
        let bob = lost_since(stamp, 1, 5);
        assert_eq!(due(&w, &[&team], LATER), Read::Known(vec![bob]));
        gets_a_key(&mut w, &team, 3);
        assert_eq!(due(&w, &[&team], LATER), Read::Known(Vec::new()));
    }
}

/// Eve (5) managed the space through the group "leads" (2) and is an editor in her own name. She leaves the
/// group, and the member list says nothing about it. A hacked server takes a grant from her and gives it a time
/// at which she was in the group. The new key ends that: no entry after it can have such a time.
#[test]
fn who_was_a_manager_through_a_group_puts_nothing_into_the_list_afterwards() {
    for is_set_back in [false, true] {
        let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
        let mut team = Team::new(1);
        team.has_group(2, None, 1_000);
        team.lets_in(5, 1_000);
        team.puts(5, 2, true, 1_000);
        w.do_by(1, grant_op(g(2), SpaceRole::Manager));
        w.do_by(1, grant_op(m(5), SpaceRole::Editor));
        if is_set_back {
            loses_two_entries(&mut w, &mut team);
        }
        assert_eq!(due(&w, &[&team], LATER), Read::Known(Vec::new()));
        team.puts(5, 2, false, 2_000);
        let eve = lost_since(at(2_000), 1, 5);
        assert_eq!(due(&w, &[&team], LATER), Read::Known(vec![eve]));
        w.clock = 3_000;
        gets_a_key(&mut w, &team, 2);
        assert_eq!(due(&w, &[&team], LATER), Read::Known(Vec::new()));

        let hers = w.build(device(5), grant_op(m(7), SpaceRole::Manager), &[]);
        let proposal = w.verify(&hers).expect("she signed it");
        let mut admitted_at = |now, groups: &[u8]| {
            w.account.put_in_groups(5, groups);
            admit(&w.state, &proposal, &w.facts(device(5)), &w.account, now)
        };
        assert!(matches!(
            refusal_of(admitted_at(at(1_900), &[2])),
            SpaceRefusal::Chain(ChainRefusal::StampBackwards)
        ));
        assert!(matches!(
            refusal_of(admitted_at(LATER, &[])),
            SpaceRefusal::NotAManager { .. }
        ));
    }
}

/// The member list of the space says by itself that a key is due. That is one of the reasons, and an
/// archived space has none.
#[test]
fn the_reasons_of_the_member_list_are_among_them() {
    let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Forward);
    let team = Team::new(1);
    let mut expected = Vec::new();
    for (role, reason) in [
        // Whoever comes into a space that shows newcomers nothing older.
        (SpaceRole::Editor, RekeyReason::Joiner),
        (SpaceRole::Viewer, RekeyReason::Removal),
    ] {
        let grantee = m(5);
        expected.push(Due {
            since: w.now(),
            reason: DueReason::Grant { grantee, reason },
        });
        w.do_by(1, grant_op(grantee, role));
        assert_eq!(due(&w, &[&team], LATER), Read::Known(expected.clone()));
        assert_eq!(w.state.rekey_due(), Some(reason));
    }
    let mut old = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Forward);
    old.do_by(1, grant_op(m(5), SpaceRole::Editor));
    old.state.archive(at(5_000));
    assert_eq!(due(&old, &[&team], LATER), Read::Known(Vec::new()));
    gets_a_key(&mut w, &team, 2);
    assert_eq!(due(&w, &[&team], LATER), Read::Known(Vec::new()));
    // Without the member list nobody can say that the space needs none.
    w.state = SpaceState::new(space(1), account(1));
    assert_eq!(due(&w, &[&team], LATER), Read::NotKnown(Why::NoAnswer));
}

/// Anything can happen in the two lists, and days come on which something ends. Whoever could read, make entries
/// or manage a moment before and no longer can is there, with the right second, and nobody else is.
#[test]
fn a_new_key_is_due_exactly_since_somebody_lost_a_right() {
    const PEOPLE: [u8; 3] = [5, 7, 8];
    let grantees = [m(5), m(7), m(8), g(1), g(2), g(3)];
    let had = |w: &World, team: &Team, n: u8, now: UnixTime| {
        let who = Principal::Member {
            member: member(n),
            groups: team.state.effective_groups(&member(n), now),
        };
        let caps = access(&w.state, &who, now);
        let makes_entries = caps.can_read() && caps.can_write();
        [caps.can_read(), makes_entries, caps.can_manage()]
    };
    let lost = |before: &[bool], after: &[bool]| {
        let mut rights = before.iter().zip(after);
        rights.any(|(before, after)| *before && !*after)
    };
    let mut rng = azlin_seams::sim::Rng::new(11);
    let mut by_the_list = 0;
    let mut by_the_team = 0;
    // Most of the time somebody still has another way to the same right.
    for _ in 0..120 {
        let (mut w, mut team) = an_office(&[]);
        let mut expected = BTreeSet::new();
        for _ in 0..40 {
            let mut upto = |n: usize| rng.below(n as u64).unwrap_or(0) as usize;
            let now = w.now();
            // Entries come at 1,020, 1,030 and so on, and something can end at 1,025.
            let day = at(now.as_secs() - 5);
            for n in PEOPLE {
                let before = had(&w, &team, n, a_second_before(day));
                if lost(&before, &had(&w, &team, n, day)) {
                    expected.insert(lost_since(day, 1, n));
                }
            }
            let before = PEOPLE.map(|n| had(&w, &team, n, now));
            let who = PEOPLE[upto(3)];
            let into = upto(3) as u8 + 1;
            let his_groups = team.state.groups().groups_of(&member(who));
            let is_in_it = his_groups.is_some_and(|all| all.contains(&group(into)));
            let is_of_the_list = upto(3) == 0;
            if is_of_the_list {
                let grantee = grantees[upto(6)];
                let op = match upto(3) {
                    0 => revoke_op(grantee),
                    _ => grant_op(grantee, SpaceRole::ALL[upto(SpaceRole::ALL.len())]),
                };
                if w.submit_by(1, op).is_err() {
                    continue;
                }
            } else {
                if is_in_it && upto(2) == 0 {
                    let has_an_end = Op::GroupRole {
                        group: group(into),
                        member: member(who),
                        role: GroupRole::Member,
                        ends: Some(at(now.as_secs() + 5 + 10 * upto(8) as u64)),
                    };
                    team.adds(1, &[], has_an_end, now.as_secs());
                } else {
                    team.puts(who, into, upto(3) != 0, now.as_secs());
                }
                w.clock += 10;
            }
            let Read::Known(due) = due(&w, &[&team], now) else {
                panic!("both lists are at hand");
            };
            for (n, before) in PEOPLE.into_iter().zip(before) {
                let after = had(&w, &team, n, now);
                // An entry of the member list that ends the right to manage and no other one is the last word
                // about it by itself: a grant of hers that comes later stands after it.
                let rights = if is_of_the_list { 2 } else { 3 };
                if !lost(&before[..rights], &after[..rights]) {
                    continue;
                }
                if is_of_the_list {
                    by_the_list += 1;
                    assert!(due.iter().any(|due| {
                        due.since == now && matches!(due.reason, DueReason::Grant { .. })
                    }));
                } else {
                    by_the_team += 1;
                    expected.insert(lost_since(now, 1, n));
                }
            }
            let is_a_member = |due: &Due| matches!(due.reason, DueReason::Member { .. });
            let members: BTreeSet<Due> = due.into_iter().filter(is_a_member).collect();
            assert_eq!(members, expected);
        }
    }
    let seen = (by_the_list, by_the_team);
    assert!(seen.0 > 20 && seen.1 > 20, "{seen:?} rights were lost");
}

/// Whoever makes the new key wants to know which entries of somebody who left are from after that. So the
/// time counts at which he lost the right, and not the one of the last thing that happened to him.
#[test]
fn since_when_somebody_may_not_write_is_known() {
    let laptop = Laptop::new();
    let still = |w: &World, team: &Team, now, author: &Author| {
        Writers::new(&w.state, &[&team.state], &team.restores, now).still(author)
    };
    let since = |time: u64| Read::Known(MayWrite::NoMore { since: at(time) });
    let may = Read::Known(MayWrite::Still);
    let bob = author(5);

    // His membership ends on its day.
    let (w, team) = a_group_until_friday(&laptop);
    assert_eq!(still(&w, &team, a_second_before(FRIDAY), &bob), may);
    assert_eq!(still(&w, &team, LATER, &bob), since(5_000));
    assert_eq!(still(&w, &team, LATER, &author(7)), may);

    // The group may only read from this entry on. What happens later changes nothing about that.
    let (mut w, mut team) = a_group_until_friday(&laptop);
    w.clock = 3_000;
    let stamp = w.now();
    w.do_by(1, grant_op(g(2), SpaceRole::Viewer));
    team.adds(1, &[], Op::MemberRemove { member: member(5) }, 4_000);
    assert_eq!(still(&w, &team, LATER, &bob), since(stamp.as_secs()));

    // He is removed from the team, or only his laptop is taken out.
    for op in [Op::MemberRemove { member: member(5) }, taken_out(strong(5))] {
        let (w, mut team) = a_group_until_friday(&laptop);
        team.adds(1, &[], op, 2_000);
        assert_eq!(still(&w, &team, LATER, &bob), since(2_000));
    }

    // Nobody knows this device, and the log of the team is not at hand.
    assert_eq!(still(&w, &team, LATER, &author(9)), Read::NotThere);
    assert_eq!(
        Writers::new(&w.state, &[], &team.restores, LATER).still(&bob),
        Read::NotKnown(Why::NoAnswer)
    );
}

/// Bob (5) is out of the group from 2,000 to 3,000, and Carol (7) is suspended from then on until a day after an
/// administrator has taken it back. Their entries that name a place from before they came back can be from the time in
/// between, so the managers get to see them.
#[test]
fn an_entry_from_before_somebody_came_back_is_not_beyond_doubt() {
    const A_DAY: u64 = 86_400;
    let laptop = Laptop::new();
    let still_at = |w: &World, team: &Team, now: u64, n: u8, named: Position| {
        let teams = [&team.state];
        let writers = Writers::new(&w.state, &teams, &team.restores, at(now));
        writers.still_at(&author(n), &named)
    };
    let was_out = Read::Known(MayWrite::WasOut { since: at(2_000) });
    let still = Read::Known(MayWrite::Still);

    let (mut w, mut team) = a_group_until_friday(&laptop);
    let before = team.place();
    assert_eq!(still_at(&w, &team, 1_500, 5, places(2, before)), still);
    team.puts(5, 2, false, 2_000);
    let out = team.place();
    let gone = still_at(&w, &team, 2_500, 5, places(2, before));
    assert_eq!(gone, Read::Known(MayWrite::NoMore { since: at(2_000) }));
    team.puts(5, 2, true, 3_000);
    let again = team.place();
    let bobs = |w: &World, place: u64| still_at(w, &team, 4_000, 5, places(2, place));
    assert_eq!(bobs(&w, before), was_out);
    assert_eq!(bobs(&w, out), was_out);
    assert_eq!(bobs(&w, again), still);
    assert_eq!(bobs(&w, again + 1), Read::NotKnown(Why::NoAnswer));
    let carols = still_at(&w, &team, 4_000, 7, places(2, before));
    assert_eq!(carols, still, "she was never out");

    // Somebody has made a new key before Bob came back, and had read that he was out. By this key each entry of his that
    // names an older place is refused, so nobody has to look at one.
    w.account.log.newest = seq(out);
    w.clock = 2_500;
    w.do_by(1, rekey_op(2, 2));
    assert_eq!(bobs(&w, before), still);

    // No entry of the log comes on the day on which Carol is back.
    let (w, mut team) = a_group_until_friday(&laptop);
    let before = team.place();
    team.adds(1, &[], Op::MemberSuspend { member: member(7) }, 2_000);
    team.adds(1, &[], Op::MemberResume { member: member(7) }, 3_000);
    let taken_back = team.place();
    team.joins(8, 3_000 + A_DAY + 60);
    let after = team.place();
    let now = 3_000 + 2 * A_DAY;
    let carols = |place| still_at(&w, &team, now, 7, places(2, place));
    assert_eq!(carols(before), was_out);
    assert_eq!(carols(taken_back), was_out);
    assert_eq!(carols(after), still);
}

/// Bob wrote on Friday and named places that burned with the servers. The record of the restore says with which entries the
/// lists end now, so his entry is looked up there, and no new key waits for a place that never comes back.
#[test]
fn an_entry_that_names_a_lost_place_holds_up_no_new_key() {
    let laptop = Laptop::new();
    let bob = |w: &World, team: &Team, restores: &Restores, named: Position| {
        let teams = [&team.state];
        let writers = Writers::new(&w.state, &teams, restores, at(4_000));
        writers.still_at(&author(5), &named)
    };
    let still = Read::Known(MayWrite::Still);
    let was_out = Read::Known(MayWrite::WasOut { since: at(2_000) });
    let unread = Read::NotKnown(Why::NoAnswer);

    // The end of the team log is gone.
    let (w, mut team) = a_group_until_friday(&laptop);
    team.puts(5, 2, false, 2_000);
    team.puts(5, 2, true, 3_000);
    let again = team.place();
    team.joins(9, 3_500);
    let on_friday = places(2, team.place());
    team.is_set_back_to(again);
    assert_eq!(bob(&w, &team, &team.restores, on_friday), still);
    assert_eq!(bob(&w, &team, &Restores::new(), on_friday), unread);

    // The end of the member list is gone, and nobody has written an entry there since.
    let (w, mut team) = a_group_until_friday(&laptop);
    let before = team.place();
    team.puts(5, 2, false, 2_000);
    team.puts(5, 2, true, 3_000);
    let end = w.state.chain_head().expect("a first entry");
    let gone = |team_log| places(end.seq.get() + 3, team_log);
    let mut restores = Restores::new();
    assert_eq!(bob(&w, &team, &restores, gone(before)), unread);
    let copy = from_a_copy(1, end, RestoreEpoch::ZERO);
    restores.add(copy).expect("the only one");
    assert_eq!(bob(&w, &team, &restores, gone(before)), was_out);
    assert_eq!(bob(&w, &team, &restores, gone(team.place())), still);
}

/// Bob (5) leaves the group and comes back. A manager reads the team log from a server that is behind, and
/// his new key names a place in between. With it Bob's entry from before would fall on every device, although
/// he may write now. So the node asks for the place that the key names.
#[test]
fn a_new_key_is_judged_at_the_place_that_it_names() {
    let mut laptop = Laptop::new();
    let (mut w, mut team) = a_group_until_friday(&laptop);
    let before = team.place();
    let entry = laptop.writes(1, Before::First, places(2, before));
    team.puts(5, 2, false, 2_000);
    let out = team.place();
    team.puts(5, 2, true, 3_000);
    let again = team.place();
    let with_a_key = |w: &World, place, now| {
        let place = w.account.log.place(place);
        let teams = [&team.state];
        let writers = Writers::new(&w.state, &teams, &team.restores, now);
        writers.with_a_new_key(&author(5), &place)
    };
    let (counts, falls) = (
        Read::Known(WithTheKey::Counts),
        Read::Known(WithTheKey::Falls),
    );
    assert_eq!(with_a_key(&w, before, LATER), falls, "his day was Friday");
    assert_eq!(with_a_key(&w, before, at(4_000)), counts);
    assert_eq!(with_a_key(&w, out, at(4_000)), falls);
    assert_eq!(with_a_key(&w, again, at(4_000)), counts);
    assert_eq!(
        with_a_key(&w, again + 1, at(4_000)),
        Read::NotKnown(Why::NoAnswer)
    );
    // The devices say the same about a key that names the place in between.
    w.clock = 4_000;
    has_read(&mut w, &team);
    w.names(out);
    w.do_by(1, rekey_op(2, 2));
    assert!(matches!(
        look(&w, &team, LATER, &entry),
        Err(NotTaken::Refused(Refusal::NoRightAtTheNewKey { .. }))
    ));
}

/// An administrator lets in a second laptop for Bob (5), so it has to wait for a day. Whoever has it
/// makes an entry at once, and a hacked server shows it to everybody.
struct InItsHold {
    w: World,
    team: Team,
    laptop: Laptop,
    shown: Shown,
    until: UnixTime,
}

fn entry_from_a_hold() -> InItsHold {
    let mut laptop = Laptop::new();
    let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
    let mut team = Team::new(1);
    team.joins(5, 1_000);
    team.gets_a_device(5, 1, laptop.public(), 1_000);
    w.do_by(1, grant_op(m(5), SpaceRole::Editor));
    let state = team.state.device(&strong(5)).expect("it was let in").state;
    let DeviceState::Pending { hold_until: until } = state else {
        panic!("a device that an administrator lets in waits, and this one is {state:?}");
    };
    let shown = laptop.writes(1, Before::First, places(1, team.place()));
    InItsHold {
        w,
        team,
        laptop,
        shown,
        until,
    }
}

fn a_second_before(time: UnixTime) -> UnixTime {
    UnixTime::from_secs(time.as_secs() - 1)
}

#[test]
fn an_entry_of_a_device_in_its_hold_does_not_count() {
    let it = entry_from_a_hold();
    assert_eq!(
        look(&it.w, &it.team, a_second_before(it.until), &it.shown),
        Err(NotTaken::NotKnown(Unknown::Waiting {
            member: member(5),
            device: strong(5),
            until: it.until,
        }))
    );
}

#[test]
fn after_the_hold_it_counts() {
    let mut it = entry_from_a_hold();
    assert!(matches!(
        look(&it.w, &it.team, it.until, &it.shown),
        Ok(Taken::Newest(_))
    ));
    // A year later the laptop is sold. What it did after its hold stays right.
    let a_year_later = it.until.as_secs() + 365 * 86_400;
    let sold = taken_out(strong(5));
    it.team.adds(1, &[], sold, a_year_later);
    assert!(matches!(
        look(&it.w, &it.team, at(a_year_later), &it.shown),
        Ok(Taken::Newest(_))
    ));
}

/// Bob sees the notice, says "that is not mine", and the laptop is taken out in time.
#[test]
fn an_entry_from_a_hold_that_was_cancelled_never_counts() {
    let mut it = entry_from_a_hold();
    let cancelled = a_second_before(it.until);
    let not_mine = taken_out(strong(5));
    it.team.adds(5, &[], not_mine, cancelled.as_secs());
    for now in [cancelled, it.until, at(it.until.as_secs() + 86_400)] {
        assert!(matches!(
            look(&it.w, &it.team, now, &it.shown),
            Err(NotTaken::Refused(Refusal::NoRight { .. }))
        ));
    }
}

/// Bob says "that is not mine" on his phone in a plane, and the phone gets a network only an hour after the
/// end of the hold. By then the node has taken what the laptop wrote, and others have gone on from it. Were
/// it refused now, nobody could read past it, and nobody could write in the space or give it a new key. So
/// the leader's stamp counts. The right of the laptop ends with the new key.
#[test]
fn a_removal_that_arrives_after_the_hold_takes_nothing_out_of_the_log() {
    let mut it = entry_from_a_hold();
    let position = places(1, it.team.place());
    let later = it.laptop.writes(2, Before::After(it.shown.entry), position);
    let in_the_plane = a_second_before(it.until).as_secs();
    let arrives = it.until.as_secs() + 3_600;
    let not_mine = taken_out(strong(5));
    it.team
        .adds_signed_at(in_the_plane, 5, &[], not_mine, arrives);
    assert!(matches!(
        look(&it.w, &it.team, at(arrives), &it.shown),
        Ok(Taken::Newest(_))
    ));
    // Whoever makes the new key finds that this device may not write any more, for the list of the managers.
    let teams = [&it.team.state];
    let writers = Writers::new(&it.w.state, &teams, &it.team.restores, at(arrives));
    assert_eq!(
        writers.still(&author(5)),
        Read::Known(MayWrite::NoMore { since: at(arrives) })
    );
    has_read(&mut it.w, &it.team);
    let after = azlin_spaces::UpTo::Entry(it.shown.entry.point);
    it.w.do_by(1, rekey_after(2, 2, after));
    assert!(matches!(
        look(&it.w, &it.team, at(arrives), &it.shown),
        Ok(Taken::Newest(_))
    ));
    assert!(matches!(
        look(&it.w, &it.team, at(arrives), &later),
        Err(NotTaken::Refused(Refusal::NoRightAtTheNewKey { .. }))
    ));
}

// ---------------------------------------------------------------------------------------------
// Grants that wait
// ---------------------------------------------------------------------------------------------

/// When the grant of [`sales_wait_for_a_day`] counts: 24 hours after 3,000.
const NEXT_DAY: UnixTime = UnixTime::from_secs(3_000 + 86_400);

/// Bob (5) is in "sales" (2), and member 7 is not. "Sales" shall manage the space. No passkey signed that, so
/// the entry waits for a day.
fn sales_wait_for_a_day() -> (World, Team) {
    let (mut w, team) = an_office(&[]);
    has_read(&mut w, &team);
    w.account.person = PersonSays::No;
    w.clock = 2_990;
    w.do_by(1, grant_op(g(2), SpaceRole::Manager));
    assert_eq!(w.state.waiting().count(), 1);
    (w, team)
}

fn asked_at(w: &World, team: &Team, author: &Author, at: Position, now: UnixTime) -> Read<Writer> {
    let teams = [&team.state];
    Writers::new(&w.state, &teams, &team.restores, now).writer(author, &at)
}

fn is_yes(answer: &Read<Writer>) -> bool {
    matches!(answer, Read::Known(Writer::May(_)))
}

#[test]
fn a_role_that_waits_lets_nobody_write_yet() {
    let (mut w, team) = sales_wait_for_a_day();
    let (bob, carol) = (author(5), author(8));
    let now = places(1, team.place());
    let not_yet = Read::Known(Writer::NotYet { until: NEXT_DAY });
    let no = Read::Known(Writer::MayNot);
    for time in [at(3_000), a_second_before(NEXT_DAY)] {
        assert_eq!(asked_at(&w, &team, &bob, now, time), not_yet);
        assert_eq!(asked_at(&w, &team, &carol, now, time), no);
        assert_eq!(due(&w, &[&team], time), Read::Known(Vec::new()));
    }
    // The time has come, and this device has not looked at the waits yet.
    let not_known = Read::NotKnown(Why::NoAnswer);
    assert_eq!(asked_at(&w, &team, &bob, now, NEXT_DAY), not_known);
    assert_eq!(due(&w, &[&team], NEXT_DAY), Read::NotKnown(Why::NoAnswer));

    settle(&mut w.state, &w.account, NEXT_DAY).expect("the log of the team is at hand");
    // The member list has no later place yet, so the old one is good.
    assert!(is_yes(&asked_at(&w, &team, &bob, now, NEXT_DAY)));
    assert_eq!(asked_at(&w, &team, &carol, now, NEXT_DAY), no);
    let before_it = places(0, team.place());
    assert_eq!(asked_at(&w, &team, &bob, before_it, NEXT_DAY), no);
    assert_eq!(due(&w, &[&team], NEXT_DAY), Read::Known(Vec::new()));
    let teams = [&team.state];
    let writers = Writers::new(&w.state, &teams, &team.restores, NEXT_DAY);
    assert_eq!(writers.still(&bob), Read::Known(MayWrite::Still));

    w.clock = NEXT_DAY.as_secs();
    w.do_by(1, grant_op(m(8), SpaceRole::Editor));
    for place in [1, 2] {
        let there = places(place, team.place());
        assert!(
            is_yes(&asked_at(&w, &team, &bob, there, LATER_THAN_THAT)),
            "{place}"
        );
        let hers = asked_at(&w, &team, &carol, there, LATER_THAN_THAT);
        assert_eq!(is_yes(&hers), place == 2);
    }
}

const LATER_THAN_THAT: UnixTime = UnixTime::from_secs(3_000 + 2 * 86_400);

#[test]
fn a_role_that_was_stopped_never_counts() {
    let (mut w, team) = sales_wait_for_a_day();
    let entry = w.state.waiting().next().expect("it waits").place;
    w.do_by(1, SpaceOp::Stop { entry });
    for place in [1, 2] {
        let there = places(place, team.place());
        for now in [at(3_100), NEXT_DAY, LATER_THAN_THAT] {
            let answer = asked_at(&w, &team, &author(5), there, now);
            assert_eq!(answer, Read::Known(Writer::MayNot));
        }
    }
}

/// Bob (5) is an editor, and the grant that makes him a manager waits. In that time he goes on as before.
#[test]
fn a_role_that_waits_takes_nothing_from_the_one_before_it() {
    let (mut w, team) = an_office(&[(m(5), SpaceRole::Editor)]);
    has_read(&mut w, &team);
    w.account.person = PersonSays::No;
    w.clock = 2_990;
    w.do_by(1, grant_op(m(5), SpaceRole::Manager));
    let bob = author(5);
    for place in [1, 2] {
        let there = places(place, team.place());
        assert!(is_yes(&asked_at(&w, &team, &bob, there, at(3_000))));
    }
    settle(&mut w.state, &w.account, NEXT_DAY).expect("the log of the team is at hand");
    w.clock = NEXT_DAY.as_secs();
    w.do_by(1, grant_op(m(5), SpaceRole::Viewer));
    // From entry 3 on he only reads. For the older places a new key is due, as after every such order.
    let answer = |place| {
        asked_at(
            &w,
            &team,
            &bob,
            places(place, team.place()),
            LATER_THAN_THAT,
        )
    };
    assert!(is_yes(&answer(1)) && is_yes(&answer(2)));
    assert_eq!(answer(3), Read::Known(Writer::MayNot));
}

// ---------------------------------------------------------------------------------------------
// What an author was
// ---------------------------------------------------------------------------------------------

fn standing(w: &World, team: &Team, who: &Author, at: Position, now: UnixTime) -> Read<RoleThen> {
    let teams = [&team.state];
    Writers::new(&w.state, &teams, &team.restores, now).standing(who, &at)
}

fn was(role: Option<SpaceRole>, rank: Role) -> Read<RoleThen> {
    Read::Known(RoleThen { role, rank })
}

/// Bob (5) is a viewer, and "sales" (2) manages the space. Then he leaves the group, and later the team.
#[test]
fn an_author_is_what_he_was_at_the_places_that_he_names() {
    let (w, mut team) = an_office(&[(m(5), SpaceRole::Viewer), (g(2), SpaceRole::Manager)]);
    let in_sales = team.place();
    team.puts(5, 2, false, 2_000);
    let out_of_sales = team.place();
    let leaves = Op::MemberRemove { member: member(5) };
    team.adds(1, &[], leaves, 3_000);
    let gone = team.place();
    let bob = |list, log| standing(&w, &team, &author(5), places(list, log), LATER);
    assert_eq!(
        bob(2, in_sales),
        was(Some(SpaceRole::Manager), Role::Member)
    );
    assert_eq!(bob(1, in_sales), was(Some(SpaceRole::Viewer), Role::Member));
    assert_eq!(bob(0, in_sales), was(None, Role::Member));
    assert_eq!(
        bob(2, out_of_sales),
        was(Some(SpaceRole::Viewer), Role::Member)
    );
    assert_eq!(bob(2, gone), Read::NotThere);
    // Before he came, and at places that nobody has read.
    assert_eq!(bob(2, 0), Read::NotThere);
    let unread = Read::NotKnown(Why::NoAnswer);
    assert_eq!(bob(2, gone + 1), unread);
    assert_eq!(bob(3, in_sales), unread);

    // Anna opened the account and the space, and she signs with her first device.
    let anna = Author {
        device: device(1),
        ..author(1)
    };
    let of = |who: &Author| standing(&w, &team, who, places(2, gone), LATER);
    assert_eq!(of(&anna), was(Some(SpaceRole::Manager), Role::Owner));
    // Carol (8) is in no group with a role. She says that she is Anna, and signs with her own device.
    assert_eq!(of(&author(8)), was(None, Role::Member));
    let as_anna = Author {
        member: member(1),
        ..author(8)
    };
    assert_eq!(of(&as_anna), Read::NotThere);
}

/// The owner of another account is a guest here.
#[test]
fn a_guest_has_the_role_of_his_grant_and_no_rank() {
    let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
    let team = Team::new(1);
    let mut home = Team::new(2);
    home.lets_in(GUEST, 1_000);
    let grantee = Grantee::External {
        account: account(2),
        member: member(GUEST),
    };
    w.do_by(1, grant_op(grantee, SpaceRole::Editor));
    let guest = |home_account: u8, log: u64| Author {
        home: Home::Elsewhere {
            account: account(home_account),
            log: named(log),
        },
        ..author(GUEST)
    };
    let teams = [&team.state, &home.state];
    let writers = Writers::new(&w.state, &teams, &team.restores, LATER);
    let editor = was(Some(SpaceRole::Editor), Role::Guest);
    let place = places(1, 0);
    assert_eq!(writers.standing(&guest(2, home.place()), &place), editor);
    // Nobody of the team is a guest, and nobody has let in somebody of account 3.
    assert_eq!(writers.standing(&guest(1, 0), &place), Read::NotThere);
    let nobody = was(None, Role::Guest);
    assert_eq!(writers.standing(&guest(3, 0), &place), nobody);
    // Without the log of his account nobody can say whether the device was his.
    let teams = [&team.state];
    let writers = Writers::new(&w.state, &teams, &team.restores, LATER);
    let unread = Read::NotKnown(Why::NoAnswer);
    assert_eq!(writers.standing(&guest(2, 0), &place), unread);
}

/// The answer rises once, at the end of the wait.
#[test]
fn a_role_that_waits_is_no_role_yet() {
    let (mut w, team) = sales_wait_for_a_day();
    let bob = |w: &World, now| standing(w, &team, &author(5), places(1, team.place()), now);
    let none = was(None, Role::Member);
    assert_eq!(bob(&w, a_second_before(NEXT_DAY)), none);
    assert_eq!(bob(&w, NEXT_DAY), Read::NotKnown(Why::NoAnswer));
    settle(&mut w.state, &w.account, NEXT_DAY).expect("the log of the team is at hand");
    assert_eq!(
        bob(&w, NEXT_DAY),
        was(Some(SpaceRole::Manager), Role::Member)
    );
}

/// The grant for a guest waits, and he leaves his own account in that time. The member list does not say it,
/// because not everybody who reads it has the log of his account.
#[test]
fn a_guest_who_left_during_the_wait_writes_nothing() {
    let guest = Grantee::External {
        account: account(2),
        member: member(GUEST),
    };
    for (leaves, may) in [
        (None, true),
        (Some(a_second_before(NEXT_DAY)), false),
        // Afterwards the new key takes the right from him, as from everybody.
        (Some(a_second_after(NEXT_DAY)), true),
    ] {
        let (mut w, team) = an_office(&[]);
        let mut home = Team::new(2);
        home.lets_in(GUEST, 1_000);
        let from = home.place();
        has_read(&mut w, &team);
        w.account.person = PersonSays::No;
        w.clock = 2_990;
        w.do_by(1, grant_op(guest, SpaceRole::Editor));
        if let Some(time) = leaves {
            let out = Op::MemberRemove {
                member: member(GUEST),
            };
            home.adds(1, &[], out, time.as_secs());
        }
        settle(&mut w.state, &w.account, NEXT_DAY).expect("the log of the team is at hand");
        let teams = [&team.state, &home.state];
        let writers = Writers::new(&w.state, &teams, &team.restores, LATER_THAN_THAT);
        let author = Author {
            home: Home::Elsewhere {
                account: account(2),
                log: named(from),
            },
            ..author(GUEST)
        };
        let answer = writers.writer(&author, &places(1, team.place()));
        assert_eq!(is_yes(&answer), may, "{leaves:?}: {answer:?}");
    }
}

fn a_second_after(time: UnixTime) -> UnixTime {
    at(time.as_secs() + 1)
}
