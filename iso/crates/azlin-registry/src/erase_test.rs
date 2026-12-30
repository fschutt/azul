//! A whole account goes, over the registry in memory. The order stands in a real team log.

use std::collections::BTreeMap;
use std::sync::Arc;

use azlin_cluster_map::keys::MapTrust;
use azlin_content::{PackId, PackName};
use azlin_erasure::Standing;
use azlin_policy::Policy;
use azlin_regbase::{
    AccountKind, AccountRole, DayStart, DeviceId, HardwareChip, Named, ObjectName, PasskeyDocument,
    PasskeyId, PasskeyProof, PasskeySignature, RecordPlace, SignedBytes, SmallText, UserGroupId,
};
use azlin_seams::ByteCount;
use azlin_spaces::{
    Deletes, Grant, GrantRole, GrantState, HistoryDays, HistoryMode, LockDays, LockRule, Payer,
    Source, SpaceKind, SpaceRow,
};
use azlin_sync_node::HoldOn;
use azlin_teamlog::{
    account_number, apply_stored, AccountRandom, Op, PasskeyKey, PublicKeys, RawEntry, Signer,
    TeamState,
};
use azlin_wire::values::{Envelope, SealedNote};
use azlin_wire::verbs::{Audience, KeyOf, LinkKind, WrappedKey};

use super::*;
use crate::account::{
    apply_operator, AccountOutcome, AccountRefusal, AccountWrite, OperatorAction, OperatorError,
    OperatorFacts, OperatorRowCmd, OperatorVerifier,
};
use crate::apply::refusal_defects;
use crate::columns::REGISTRY_COLUMNS;
use crate::damaged::Called;
use crate::digest::registry_digest;
use crate::entries::{EntryRow, LogMark};
use crate::erase_rows::{open_to, standing_of, OpenTo, Owner};
use crate::rows::{
    AccountState, DeviceState, GroupKind, GroupMemberRow, GroupPolicyRow, GroupRole, GroupRow,
    GroupState, LogAction, LogLine, MemberState, RevocationRow, RevokeReason,
};
use crate::share_rows::{example, LinkPart, ShareFact, ShareRowKey, ShareRowOf, SharedId};
use crate::space_rows::{KeyRow, SpaceFact};
use crate::store::{MemRegistry, RegistryStore};
use crate::sync_rows::{
    HoldEnds, HoldRow, Lock, Locks, ObjectFact, ObjectRow, SignedRow, SpaceSync,
};
use crate::team_rows::{TeamFact, TeamKey, TeamRowOf};
use crate::testkit::{keys_with, public_point, signing_key, FaultyRead, Fixture};
use crate::PolicyRest;

const PHOTOS: SpaceId = SpaceId::from_bytes([2; 16]);
const TAXES: SpaceId = SpaceId::from_bytes([3; 16]);
const OWNER: MemberId = MemberId::from_bytes([1; 16]);
const LAPTOP: DeviceId = DeviceId::from_bytes([2; 16]);
const RANDOM: AccountRandom = AccountRandom::from_bytes([0x5a; AccountRandom::LEN]);

/// The order comes on day 2, and it counts from day 16 on.
const COUNTS: u64 = 16;

fn at(day: u64) -> LeaderTime {
    LeaderTime::from_secs(1_800_057_600 + day * 86_400)
}

// ---- the team log ----

/// A memory that has one state, whatever the mark says.
struct Remembers(Arc<TeamState>);

impl TeamStates for Remembers {
    fn at(&self, _: &LogMark) -> Option<Arc<TeamState>> {
        Some(Arc::clone(&self.0))
    }

    fn keep(&self, _: &LogMark, _: Arc<TeamState>) {}
}

/// A public key as a browser gives it: which curve, and a point on it.
fn passkey_of_the_browser() -> PasskeyKey {
    const P256: [u8; 26] = [
        0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08,
        0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
    ];
    let point = public_point(HardwareChip::Tpm);
    PasskeyKey::new(&[P256.as_slice(), point.public()].concat()).unwrap()
}

fn passkey_id() -> PasskeyId {
    PasskeyId::new(vec![7; 16]).unwrap()
}

/// The log of an account whose owner has a passkey, with the entries behind these two.
fn team(more: Vec<(u64, Op)>) -> (AccountId, Remembers) {
    let keys = |seed| PublicKeys::from_columns(keys_with(&signing_key(seed))).unwrap();
    let account = account_number(keys(2).signer(), &RANDOM);
    let mut entries = vec![
        (
            0,
            Op::Genesis {
                owner: OWNER,
                device: LAPTOP,
                member_keys: keys(1),
                device_keys: keys(2),
                random: RANDOM,
                policy: Policy::defaults(AccountKind::Personal),
                names_key: KeyId::from_bytes([0x4E; KeyId::LEN]),
            },
        ),
        (
            0,
            Op::PasskeysSet {
                member: OWNER,
                passkeys: BTreeMap::from([(passkey_id(), passkey_of_the_browser())]),
            },
        ),
    ];
    entries.extend(more);
    let mut state = TeamState::empty(account);
    let mut prev = Hash48::ZERO;
    let mut seq = ChainSeq::MIN;
    for (number, (day, op)) in (1_u8..).zip(entries) {
        let proof = PasskeyProof {
            passkey: passkey_id(),
            client_data: PasskeyDocument::new(vec![1]).unwrap(),
            authenticator_data: PasskeyDocument::new(vec![1]).unwrap(),
            signature: PasskeySignature::new(vec![1]).unwrap(),
        };
        let hash = Hash48::from_bytes([number; 48]);
        let entry = RawEntry {
            account,
            seq,
            prev,
            hash,
            at: at(day),
            epoch: RestoreEpoch::ZERO,
            signer: Signer::Device(LAPTOP),
            // The first two come from somebody who has no passkey yet.
            passkeys: if number > 2 { vec![proof] } else { Vec::new() },
            op,
            sig: vec![1],
            cosigs: Vec::new(),
            preimage: vec![1],
            names: None,
            sealed: None,
        };
        apply_stored(&mut state, &entry, at(day)).unwrap();
        prev = hash;
        seq = seq.next().unwrap();
    }
    (account, Remembers(Arc::new(state)))
}

/// Anna's team, whose order came on day 2.
fn wants_to_go() -> (AccountId, Remembers) {
    team(vec![(2, Op::AccountDelete)])
}

// ---- the tables ----

fn object(number: u8) -> ObjectName {
    ObjectName::Pack {
        id: PackId::from_bytes([number; 16]),
    }
}

fn object_row(number: u8, locks: Locks) -> ObjectRow {
    ObjectRow {
        locks,
        ..ObjectRow::new(Named {
            name: object(number),
            hash: PackName::from_bytes([number; 32]),
        })
    }
}

fn sync(account: AccountId, fact: SyncFact) -> Change {
    Change::PutSyncRow(SyncRow { account, fact })
}

fn space_row(account: AccountId, fact: SpaceFact) -> Change {
    Change::PutSpaceRow(SpaceRowOf { account, fact })
}

fn wrapped(of: KeyOf, kind: WrapKind, recipient: u8) -> WrappedKey {
    WrappedKey {
        kind,
        epoch: Epoch::FIRST,
        recipient: KeyId::from_bytes([recipient; 32]),
        of,
        envelope: Envelope::new(vec![0xe5; 200]).unwrap(),
    }
}

/// A space with a grant, keys, a member list, a head row and `files` objects. The first half of the objects is named by nobody.
fn space(account: AccountId, space: SpaceId, files: u8) -> Vec<Change> {
    let log = LogOf::Space(space);
    let entry = |seq: u64| EntryRow {
        account,
        key: EntryKey {
            log,
            seq: ChainSeq::new(seq),
        },
        time: at(1),
        hash: Hash48::from_bytes([seq as u8; 48]),
        entry: vec![1; 20],
    };
    let now = SpaceRow {
        space,
        account,
        kind: SpaceKind::Shared,
        key_epoch: Epoch::FIRST,
        history: HistoryMode::Full,
        chain_head: azlin_chain::Head {
            chain: azlin_chain::ChainId::space(space),
            seq: ChainSeq::new(3),
            hash: Hash48::from_bytes([7; 48]),
        },
        created_by: OWNER,
        archived_at: None,
        history_days: HistoryDays::new(90),
        new_objects: LockRule::Governance {
            days: LockDays::new(30).unwrap(),
        },
    };
    let grant = Grant {
        grantee: Grantee::Member(OWNER),
        role: GrantRole::Editor,
        cap_bytes: None,
        payer: Payer::Owner,
        deletes: Deletes::WithinTheLimits,
        source: Source::Chain(ChainSeq::new(2)),
        state: GrantState::Active,
        added_at: at(0),
        removed_at: None,
    };
    let mut changes = vec![
        space_row(account, SpaceFact::Now(now)),
        space_row(account, SpaceFact::Grant(space, grant)),
        sync(account, SyncFact::Now(space, SpaceSync::EMPTY)),
        Change::PutLogMark(LogMark::after(None, &entry(0), None)),
    ];
    changes.extend((0..40).map(|seq| Change::AddEntry(entry(seq))));
    for (to, kind) in [
        (KeyFor::Somebody(Grantee::Member(OWNER)), WrapKind::SpaceKey),
        (KeyFor::LaterKey, WrapKind::Older),
    ] {
        let key = KeyRow {
            to,
            newest: Epoch::FIRST,
            called: crate::damaged::Called::Never,
            key: wrapped(KeyOf::Space { space }, kind, 9),
        };
        changes.push(space_row(account, SpaceFact::Key(space, key)));
    }
    let row = |number| SyncFact::Object(space, object_row(number, Locks::NONE));
    changes.extend((files / 2..files).map(|number| sync(account, row(number))));
    changes
}

/// The objects of a space in the tables of the objects. Every third one is hidden.
fn put_objects(registry: &mut MemRegistry, account: AccountId, space: SpaceId, files: u8) {
    for number in 0..files {
        let place = ObjectAt {
            account,
            space,
            name: object(number),
        };
        let fact = ObjectFact {
            hash: PackName::from_bytes([number; 32]),
            length: ByteCount::new(100),
            created: at(0),
            seen: if number % 3 == 0 {
                ObjectSeen::Hidden { since: at(1) }
            } else {
                ObjectSeen::There
            },
        };
        registry.put_object(place, fact);
    }
}

/// What the operator signed when the team log of the account was set back.
fn set_back(account: AccountId) -> Change {
    let row = SignedRow {
        number: RestoreEpoch::new(1),
        document: b"signed".to_vec(),
    };
    sync(account, SyncFact::OfTeam(row))
}

/// An account with rows in every table: photos and taxes, a phone that was taken out, a group, a link.
fn tables(account: AccountId, state: AccountState, spaces: [SpaceId; 2]) -> Vec<Change> {
    let fixture = Fixture::new();
    let [photos, taxes] = spaces;
    // The ids of members and devices are drawn, so two accounts never have the same ones.
    let own = |number: u8| {
        let mut id = *account.as_bytes();
        id[0] ^= number;
        id
    };
    let (owner, guest) = (MemberId::from_bytes(own(1)), MemberId::from_bytes(own(2)));
    let (laptop, phone) = (DeviceId::from_bytes(own(3)), DeviceId::from_bytes(own(4)));
    let group = UserGroupId::from_bytes([1; 16]);
    let mut account_row = fixture.account_row(account, AccountKind::Business);
    account_row.state = state;
    account_row.entitlement_version = 7;
    if state == AccountState::Deleting {
        account_row.step_due = Some(DayStart::of(at(COUNTS)));
    }
    let member = |id, role| fixture.member_row(account, id, role, MemberState::Active);
    let device = |id, state| fixture.device_row(account, owner, id, state);
    let note = |subject| {
        Change::PutRevocation(RevocationRow {
            subject,
            at: DayStart::of(at(1)),
            reason: RevokeReason::DeviceRemoved,
            prune_after: None,
        })
    };
    let team_key = |of: TeamKeyOf, key_of, kind| {
        Change::PutTeamRow(TeamRowOf {
            account,
            fact: TeamFact::Key(TeamKey {
                of,
                place: wrapped(key_of, kind, 9).place(),
                envelope: Envelope::new(vec![0xe5; 200]).unwrap(),
                called: Called::Never,
            }),
        })
    };
    let line = || {
        Change::AppendLog(LogLine {
            account,
            at: DayStart::of(at(1)),
            action: LogAction::DeviceRemove,
            by: None,
            detail: SmallText::empty(),
        })
    };
    let first = EntryRow {
        account,
        key: EntryKey::first_of(LogOf::Team),
        time: at(0),
        hash: Hash48::from_bytes([1; 48]),
        entry: vec![1; 20],
    };
    let link = example::link(
        example::none_set(Audience::Anyone),
        LinkKind::File,
        example::parts(Vec::new()),
    );
    let mut changes = vec![
        Change::PutAccount(account_row),
        Change::PutMember(member(owner, AccountRole::Owner)),
        Change::PutMember(member(guest, AccountRole::Member)),
        Change::PutDevice(device(laptop, DeviceState::Active)),
        Change::PutDevice(device(phone, DeviceState::Revoked)),
        note(RevocationSubject::Device(phone)),
        note(RevocationSubject::Member(account, guest)),
        line(),
        line(),
        Change::PutGroup(GroupRow {
            account,
            group,
            parent: None,
            kind: GroupKind::Department,
            state: GroupState::Active,
            ends_at: None,
            name_sealed: None,
            key_epoch: Epoch::FIRST,
            key: None,
            log_seq: 1,
        }),
        Change::PutGroupMember(GroupMemberRow {
            account,
            group,
            member: owner,
            role: GroupRole::Member,
            added_by: owner,
            added_at: DayStart::of(at(1)),
            expires_at: None,
            log_seq: 2,
        }),
        Change::PutGroupPolicy(GroupPolicyRow {
            account,
            group,
            patch: PolicyRest::new(vec![1, 2]).unwrap(),
            log_seq: 3,
        }),
        Change::PutLogMark(LogMark::after(None, &first, Some(at(COUNTS)))),
        Change::AddEntry(first),
        team_key(TeamKeyOf::Names, KeyOf::Names, WrapKind::Names),
        team_key(
            TeamKeyOf::Member(owner),
            KeyOf::Member { member: owner },
            WrapKind::MemberKey,
        ),
        Change::PutTeamRow(TeamRowOf {
            account,
            fact: TeamFact::Note(laptop, SealedNote::new(vec![1; 50]).unwrap()),
        }),
        sync(
            account,
            SyncFact::Account(crate::sync_rows::AccountUses {
                bytes: ByteCount::new(77),
                spaces: 1,
            }),
        ),
        set_back(account),
    ];
    changes.extend(space(account, photos, 9));
    changes.extend(space(account, taxes, 4));
    changes.push(space_row(account, SpaceFact::Root(photos)));
    if state == AccountState::Deleting {
        changes.push(Change::PutShareRow(ShareRowOf {
            account,
            fact: ShareFact::Link(link),
        }));
    }
    changes
}

const BOB: AccountId = AccountId::from_bytes([0xb0; 16]);
const BOBS: [SpaceId; 2] = [
    SpaceId::from_bytes([0xb1; 16]),
    SpaceId::from_bytes([0xb2; 16]),
];

/// Bob's account as it stands alone in a registry.
fn only_bob() -> MemRegistry {
    let mut registry = MemRegistry::new();
    registry
        .commit(&tables(BOB, AccountState::Writable, BOBS))
        .unwrap();
    put_objects(&mut registry, BOB, BOBS[0], 9);
    registry
}

/// The registry with Anna, who wants to go, and Bob, who stays.
fn anna_and_bob() -> (MemRegistry, AccountId, Remembers) {
    let (anna, team) = wants_to_go();
    let mut registry = only_bob();
    registry
        .commit(&tables(anna, AccountState::Deleting, [PHOTOS, TAXES]))
        .unwrap();
    put_objects(&mut registry, anna, PHOTOS, 9);
    put_objects(&mut registry, anna, TAXES, 4);
    (registry, anna, team)
}

fn ctx(now: LeaderTime) -> ApplyCtx {
    let mut ctx = Fixture::new().ctx(1, 0);
    ctx.now = now;
    ctx
}

fn one_order(
    registry: &mut MemRegistry,
    team: &Remembers,
    now: LeaderTime,
    order: &EraseCmd,
) -> EraseReply {
    let done = apply(registry, team, &ctx(now), order).unwrap();
    // The dry run of the leader sees what the registry says afterwards.
    let mut dry = Overlay::new(&*registry);
    dry.push(&done.changes);
    let foreseen = registry_digest(&dry).unwrap();
    drop(dry);
    registry.commit(&done.changes).unwrap();
    assert_eq!(registry_digest(registry).unwrap(), foreseen);
    done.reply
}

/// What the leader does at `now`, until no step is due. The clocks are asked elsewhere.
fn regular_work(registry: &mut MemRegistry, team: &Remembers, now: LeaderTime) -> Vec<EraseReply> {
    let mut replies = Vec::new();
    for _ in 0..200 {
        let found = due(registry, team, now, PageLimit::MAX).unwrap();
        assert_eq!(found.damaged, []);
        if found.steps.is_empty() {
            return replies;
        }
        for step in found.steps {
            let order = match &step {
                Due::Begin(order) => EraseCmd::Begin {
                    account: order.account(),
                    order: order.order(),
                },
                Due::GoOn(erasing) => EraseCmd::GoOn {
                    account: erasing.account,
                },
            };
            replies.push(one_order(registry, team, now, &order));
        }
    }
    panic!("it does not end");
}

// ---- the tests ----

/// The account goes with all its rows. The journal, the team log and the numbers stay, and Bob has all he had.
#[test]
fn an_account_goes_and_the_one_beside_it_stays() {
    let (mut registry, anna, team) = anna_and_bob();
    assert_eq!(regular_work(&mut registry, &team, at(COUNTS - 1)), []);
    let replies = regular_work(&mut registry, &team, at(COUNTS));
    assert_eq!(replies.first(), Some(&EraseReply::Begun));
    assert_eq!(replies.last(), Some(&EraseReply::Went(Went::Gone)));
    assert_eq!(registry.object(&at_of(anna, PHOTOS, 1)), Ok(None));

    // Bob, and what is left of Anna: the same as if she had never been there.
    let mut expected = only_bob();
    let first = registry.log_entry(&anna, &EntryKey::first_of(LogOf::Team));
    let mark = registry.log_mark(&anna, &LogOf::Team);
    let line = Erased {
        account: anna,
        paper: EntitlementVersion(7),
        day: DayStart::of(at(COUNTS)),
    };
    expected
        .commit(&[
            Change::AddEntry(first.unwrap().unwrap()),
            Change::PutLogMark(mark.unwrap().unwrap()),
            set_back(anna),
            Change::PutEraseRow(EraseRow::Line(line)),
        ])
        .unwrap();
    assert_eq!(registry_digest(&registry), registry_digest(&expected));
    let link = SharedId::Link(example::link_id(8));
    assert_eq!(registry.share_owner(&link), Ok(Some(Owner::Nobody)));
    for space in [PHOTOS, TAXES] {
        assert_eq!(registry.space_owner(&space), Ok(Some(Owner::Nobody)));
    }
    let revoked = registry.revocations_page(None, PageLimit::MAX).unwrap();
    assert_eq!(revoked.len(), 2, "only Bob's");
    let again = EraseCmd::GoOn { account: anna };
    let reply = one_order(&mut registry, &team, at(COUNTS), &again);
    assert_eq!(reply, EraseReply::Went(Went::NotUnderWay));
}

fn at_of(account: AccountId, space: SpaceId, number: u8) -> ObjectAt {
    ObjectAt {
        account,
        space,
        name: object(number),
    }
}

/// The leader is not believed. Each server reads the order in the team log itself.
#[test]
fn a_leader_alone_erases_no_account() {
    let begins = |registry: &mut MemRegistry, team: &Remembers, day, account, order| {
        let order = EraseCmd::Begin { account, order };
        let before = registry_digest(registry);
        let reply = one_order(registry, team, at(day), &order);
        assert_eq!(registry_digest(registry), before);
        let EraseReply::Refused(why) = reply else {
            panic!("it begins: {reply:?}");
        };
        assert_eq!(refusal_defects(&why), Vec::<&str>::new());
        why
    };
    let place = |number: u8| Place {
        seq: ChainSeq::new(u64::from(number) - 1),
        hash: Hash48::from_bytes([number; 48]),
        restores: RestoreEpoch::ZERO,
    };
    let (mut registry, anna, wants) = anna_and_bob();
    let mut why = |team: &Remembers, day, order| begins(&mut registry, team, day, anna, order);
    assert_eq!(why(&wants, COUNTS - 1, place(3)), EraseRefused::TooEarly);
    assert_eq!(why(&wants, COUNTS, place(2)), EraseRefused::OtherOrder);
    let (_, never) = team(Vec::new());
    assert_eq!(why(&never, COUNTS, place(3)), EraseRefused::NoOrder);
    let entry = place(3);
    let (_, stopped) = team(vec![(2, Op::AccountDelete), (5, Op::Stop { entry })]);
    assert_eq!(why(&stopped, COUNTS, place(3)), EraseRefused::NoOrder);

    let no_log = AccountId::from_bytes([9; 16]);
    let (_, wants) = wants_to_go();
    let reply = begins(&mut registry, &wants, COUNTS, no_log, place(3));
    assert_eq!(reply, EraseRefused::NoTeamLog);
    for (state, ban, expected) in [
        (AccountState::Writable, None, EraseRefused::InUse),
        (AccountState::Deleting, Some(at(99)), EraseRefused::Banned),
    ] {
        let mut row = registry.account(&anna).unwrap().unwrap();
        row.state = state;
        row.ban_until = ban.map(DayStart::of);
        registry.commit(&[Change::PutAccount(row)]).unwrap();
        let reply = begins(&mut registry, &wants, COUNTS, anna, place(3));
        assert_eq!(reply, expected);
    }
}

/// The check of the operator's signature, which says that he has signed this.
struct HeSigned(OperatorFacts);

impl OperatorVerifier for HeSigned {
    fn verify(
        &self,
        _: &SignedBytes,
        _: &MapTrust,
        _: LeaderTime,
    ) -> Result<OperatorFacts, OperatorError> {
        Ok(self.0)
    }
}

/// The operator signs that `account` goes once more, with the day of its line.
fn goes_once_more(registry: &mut MemRegistry, account: AccountId, day: DayStart) -> AccountOutcome {
    let row = registry.account(&account).unwrap().unwrap();
    let he_signed = HeSigned(OperatorFacts {
        account,
        action: OperatorAction::EraseAgain { day },
        seq: row.operator_seq + 1,
        signed_at: day,
    });
    let order = OperatorRowCmd {
        signed: SignedBytes::from_slice(b"an order").unwrap(),
    };
    let done = apply_operator(&*registry, &he_signed, &ctx(at(COUNTS + 3)), &order).unwrap();
    registry.commit(&done.changes).unwrap();
    let now = registry.account(&account).unwrap().unwrap();
    assert_eq!(now.operator_seq, row.operator_seq + 1);
    done.reply
}

/// All servers burn, and the copy is older than Anna's order: her account is in use there, and its team log has no order. The journal has
/// her line.
fn after_the_fire(anna: AccountId, day: DayStart) -> MemRegistry {
    let mut copy = only_bob();
    copy.commit(&tables(anna, AccountState::Writable, [PHOTOS, TAXES]))
        .unwrap();
    put_objects(&mut copy, anna, PHOTOS, 9);
    put_objects(&mut copy, anna, TAXES, 4);
    let line = Erased {
        account: anna,
        paper: EntitlementVersion(7),
        day,
    };
    copy.commit(&[Change::PutEraseRow(EraseRow::Line(line))])
        .unwrap();
    copy
}

#[test]
fn an_erased_account_is_closed_after_a_restore_and_goes_with_the_operators_word() {
    let (mut registry, anna, team_with_order) = anna_and_bob();
    regular_work(&mut registry, &team_with_order, at(COUNTS));
    let day = DayStart::of(at(COUNTS));

    let mut copy = after_the_fire(anna, day);
    let (_, no_order) = team(Vec::new());
    assert_eq!(open_to(&copy, anna), Ok(OpenTo::Nobody));
    assert_eq!(regular_work(&mut copy, &no_order, at(COUNTS + 3)), []);
    assert_eq!(standing_of(&copy, anna), Ok(Standing::SetAside));

    let reply = goes_once_more(&mut copy, anna, day);
    assert!(matches!(reply, AccountOutcome::Done(done) if done.write == AccountWrite::Updated));
    assert_eq!(standing_of(&copy, anna), Ok(Standing::Erasing));
    // Two servers of the operator send the same order. The second one changes only the number.
    let reply = goes_once_more(&mut copy, anna, day);
    assert!(matches!(reply, AccountOutcome::Done(done) if done.write == AccountWrite::Unchanged));
    let replies = regular_work(&mut copy, &no_order, at(COUNTS + 3));
    assert_eq!(replies.last(), Some(&EraseReply::Went(Went::Gone)));
    // The same rows as after the first deletion. Bob has all he had.
    assert_eq!(registry_digest(&copy), registry_digest(&registry));
}

/// The operator's key alone erases nobody. RED when Bob, who never asked for it, can go this way.
#[test]
fn erase_again_erases_nobody_without_a_line() {
    let day = DayStart::of(at(COUNTS));
    let (anna, _) = wants_to_go();
    let mut copy = after_the_fire(anna, day);
    let refused = AccountOutcome::Refused(AccountRefusal::NotErased);
    let spaces = |registry: &MemRegistry, of: AccountId| {
        registry.space_rows_page(&of, &SpaceRowKey::Root, EntriesLimit::MAX)
    };
    let bobs = spaces(&copy, BOB);
    assert_eq!(goes_once_more(&mut copy, BOB, day), refused);
    assert_eq!(standing_of(&copy, BOB), Ok(Standing::NotErased));
    assert_eq!(spaces(&copy, BOB), bobs);
    // The line has another day.
    let before = DayStart::of(at(COUNTS - 1));
    assert_eq!(goes_once_more(&mut copy, anna, before), refused);
    assert_eq!(standing_of(&copy, anna), Ok(Standing::SetAside));
    // An operator had closed the account when the copy was made.
    let mut row = copy.account(&anna).unwrap().unwrap();
    row.ban_until = Some(DayStart::of(at(90)));
    copy.commit(&[Change::PutAccount(row)]).unwrap();
    let banned = AccountOutcome::Refused(AccountRefusal::AccountBanned);
    assert_eq!(goes_once_more(&mut copy, anna, day), banned);
    assert_eq!(standing_of(&copy, anna), Ok(Standing::SetAside));
}

/// A lawyer has put a hold on the photos, and a file of the taxes is locked for ten more days.
#[test]
fn a_space_that_has_to_stay_can_be_read_until_its_time_is_over() {
    let (mut registry, anna, team) = anna_and_bob();
    let hold = HoldRow {
        place: RecordPlace {
            number: RecordNumber::new(4).unwrap(),
            running: Hash48::from_bytes([4; 48]),
        },
        since: at(1),
        on: HoldOn::Objects {
            names: vec![Named {
                name: object(5),
                hash: PackName::from_bytes([5; 32]),
            }],
        },
        ends: HoldEnds::Open,
    };
    let locks = Locks::NONE
        .and(Lock {
            kind: LockKind::Compliance,
            until: at(COUNTS + 10),
        })
        .and(Lock {
            kind: LockKind::Governance,
            until: at(COUNTS + 900),
        });
    let locked = object_row(3, locks);
    registry
        .commit(&[
            sync(anna, SyncFact::Hold(PHOTOS, hold)),
            sync(anna, SyncFact::Object(TAXES, locked)),
        ])
        .unwrap();
    let waits = |day| Some(EraseReply::Went(Went::Waits { until: at(day) }));

    let replies = regular_work(&mut registry, &team, at(COUNTS));
    assert_eq!(replies.last().copied(), waits(COUNTS + 1));
    assert!(kept(&registry, anna, PHOTOS).unwrap().is_some());
    assert!(kept(&registry, anna, TAXES).unwrap().is_some());
    let page = |registry: &MemRegistry| registry.members_page(&anna, None, PageLimit::MAX);
    assert_eq!(page(&registry).unwrap().len(), 2, "somebody has to read it");
    assert!(registry.object(&at_of(anna, PHOTOS, 5)).unwrap().is_some());
    // The names and the links are gone at once.
    let names = registry.team_rows_page(&anna, &TeamRowKey::FIRST, EntriesLimit::MAX);
    assert_eq!(names.unwrap().len(), 2);
    let link = ShareRowKey::Link(example::link_id(8), LinkPart::Now);
    assert_eq!(registry.share_row(&anna, &link), Ok(None));

    // The strict lock is over. The other one, that a manager may end, keeps no space.
    regular_work(&mut registry, &team, at(COUNTS + 10));
    assert_eq!(kept(&registry, anna, TAXES), Ok(None));
    assert_eq!(registry.object(&at_of(anna, TAXES, 3)), Ok(None));
    let drop_hold = Change::DropSyncRow {
        account: anna,
        key: SyncRowKey::Of(PHOTOS, SyncPart::Hold(RecordNumber::new(4).unwrap())),
    };
    registry.commit(&[drop_hold]).unwrap();
    let replies = regular_work(&mut registry, &team, at(COUNTS + 11));
    assert_eq!(replies.last(), Some(&EraseReply::Went(Went::Gone)));
    assert_eq!(page(&registry), Ok(Vec::new()));
}

/// While a deletion waits for the end of a hold, the regular work of the others goes on: the account is not at the head of its list.
#[test]
fn a_deletion_under_way_is_in_no_other_work_list() {
    let (mut registry, anna, team) = anna_and_bob();
    let listed = |registry: &MemRegistry| {
        let page = registry.accounts_step_due(at(COUNTS), PageLimit::MAX);
        page.unwrap()
    };
    assert_eq!(listed(&registry), [anna]);
    let found = due(&registry, &team, at(COUNTS), PageLimit::MAX).unwrap();
    let [Due::Begin(order)] = found.steps.as_slice() else {
        panic!("one deletion begins");
    };
    let begin = EraseCmd::Begin {
        account: anna,
        order: order.order(),
    };
    let reply = one_order(&mut registry, &team, at(COUNTS), &begin);
    assert_eq!(reply, EraseReply::Begun);
    assert_eq!(listed(&registry), []);
    let reply = one_order(&mut registry, &team, at(COUNTS), &begin);
    assert_eq!(reply, EraseReply::Refused(EraseRefused::UnderWay));

    // An operator closes the account. No step is due as long as that holds.
    let mut row = registry.account(&anna).unwrap().unwrap();
    row.ban_until = Some(DayStart::of(at(99)));
    registry.commit(&[Change::PutAccount(row)]).unwrap();
    assert_eq!(regular_work(&mut registry, &team, at(COUNTS + 3)), []);
    let on = EraseCmd::GoOn { account: anna };
    let reply = one_order(&mut registry, &team, at(COUNTS), &on);
    assert_eq!(reply, EraseReply::Went(Went::Banned));
}

/// Whatever read fails, the step fails. It never takes a lock or a hold that it could not read for none.
#[test]
fn a_failed_read_erases_no_row() {
    let (mut registry, anna, team) = anna_and_bob();
    let first = regular_work(&mut registry.clone(), &team, at(COUNTS));
    assert!(first.len() > 1);
    let found = due(&registry, &team, at(COUNTS), PageLimit::MAX).unwrap();
    let [Due::Begin(order)] = found.steps.as_slice() else {
        panic!("one deletion begins");
    };
    let order = order.order();
    for order in [
        EraseCmd::Begin {
            account: anna,
            order,
        },
        EraseCmd::GoOn { account: anna },
    ] {
        let counting = FaultyRead::new(&registry, usize::MAX);
        let calm = apply(&counting, &team, &ctx(at(COUNTS)), &order).unwrap();
        for fail_at in 1..=counting.calls() {
            let broken = FaultyRead::new(&registry, fail_at);
            let done = apply(&broken, &team, &ctx(at(COUNTS)), &order);
            let fault = ApplyError::Store(StoreError::Unavailable);
            assert_eq!(done, Err(fault), "read {fail_at}");
        }
        registry.commit(&calm.changes).unwrap();
    }
}

/// Somebody adds a table to the registry. Here he hears that he has to say what an erased account leaves in it.
#[test]
fn every_table_with_rows_of_accounts_has_its_line() {
    use azlin_erasure::Table;
    // Not about single accounts: the keys and voters of the group. And the journal, which stays.
    let others = ["reg_key_epoch", "reg_anchor", "reg_voter", "reg_erase_row"];
    let lists = [
        REGISTRY_COLUMNS,
        crate::entries::ENTRY_COLUMNS,
        crate::entries::MARK_COLUMNS,
        crate::space_rows::SPACE_ROW_COLUMNS,
        crate::share_rows::SHARE_ROW_COLUMNS,
        crate::team_rows::TEAM_ROW_COLUMNS,
        crate::sync_rows::SYNC_ROW_COLUMNS,
        crate::erase_rows::ERASE_ROW_COLUMNS,
    ];
    let tables = lists.concat();
    let known: Vec<&str> = Table::ALL.iter().map(|table| table.name()).collect();
    for column in &tables {
        let has_its_line = known.contains(&column.table) != others.contains(&column.table);
        assert!(has_its_line, "{}", column.table);
    }
}

#[test]
fn an_order_and_its_answer_come_back_from_their_bytes() {
    let account = AccountId::from_bytes([1; 16]);
    let order = Place {
        seq: ChainSeq::new(3),
        hash: Hash48::from_bytes([4; 48]),
        restores: RestoreEpoch::new(5),
    };
    for order in [
        EraseCmd::Begin { account, order },
        EraseCmd::GoOn { account },
    ] {
        assert_eq!(from_slice::<EraseCmd>(&to_vec(&order)), Ok(order));
        assert_eq!(order.account(), account);
    }
    let mut replies = vec![
        EraseReply::Begun,
        EraseReply::Went(Went::More),
        EraseReply::Went(Went::Waits { until: at(3) }),
        EraseReply::Went(Went::Banned),
        EraseReply::Went(Went::Gone),
        EraseReply::Went(Went::NotUnderWay),
    ];
    replies.extend(EraseRefused::VARIANTS.map(EraseReply::Refused));
    for reply in &replies {
        assert_eq!(from_slice::<EraseReply>(&to_vec(reply)).as_ref(), Ok(reply));
    }
    let mut words: Vec<&str> = EraseRefused::VARIANTS.map(|why| why.reason()).to_vec();
    words.sort_unstable();
    words.dedup();
    assert_eq!(words.len(), EraseRefused::VARIANTS.len());
}
