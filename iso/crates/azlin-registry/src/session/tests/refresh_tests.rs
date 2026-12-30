//! The refresh of a device, through the function that the dispatcher calls (`apply_refresh`), on a registry
//! to which the changes are committed. The checks that run over every path of the apply run over
//! `support::scenarios()`.

use std::collections::BTreeSet;

use azlin_contract::{DriveAccess, ReadOnlyWhy};
use azlin_creds::{OwnDevice, MAX_OWN};
use azlin_keys::Span;
use azlin_regbase::{
    AccountKind, AccountRole, ClientVersion, DayStart, DeviceId, DocumentKey, Place, PolicyEpoch,
};
use azlin_seams::{ChainSeq, RestoreEpoch};

use crate::apply::Refusal;
use crate::columns::{ColumnKind, TimeKind, REGISTRY_COLUMNS};
use crate::digest::registry_digest;
use crate::error::{ApplyError, StoreError};
use crate::rows::{
    AccountDoor, AccountState, DeviceRow, DeviceState, Holds, LastGiven, LostCredential,
    MemberState,
};
use crate::session::{
    apply_refresh, Grant, GrantFacts, Match, Reaches, RefreshCmd, RefreshOutcome, RefreshRefusal,
    RefreshSubject, SsoFacts,
};
use crate::store::{Change, Overlay, RegistryRead, RegistryStore};
use crate::testkit::{first_entry, CountingRead, FaultyRead, Fixture, SeededRng};

use super::support::{
    ask, at, being_erased, changes_nothing, commit, day, day_of, device_cmd, device_proof,
    device_row, edit_account, edit_device, edit_member, erase, give_device_key, grant_of, key_of,
    memory, nonce, proof_cmd, question, refusal_of, run, scenarios, second_account, stamp, text,
    with_key, DAY, SCENARIO_NOW, TODAY,
};

/// The time of most questions.
const NOW: u64 = SCENARIO_NOW;

/// The key of the fixture's device in most checks.
const SEED: u8 = 0x31;

fn holds(whys: &[ReadOnlyWhy]) -> Holds {
    let mut set = Holds::empty();
    for why in whys {
        set = set.with(*why).unwrap();
    }
    set
}

/// What the fixture's device gets for its first question at `NOW`, after `edit` has changed the rows.
fn first_answer(edit: impl FnOnce(&mut Fixture)) -> crate::apply::Applied<RefreshOutcome> {
    let (mut fx, key) = with_key(SEED);
    edit(&mut fx);
    let cmd = device_cmd(&fx, &key, None, 1);
    run(&fx.reg, &fx, NOW, &cmd)
}

// ---- the grant ---------------------------------------------------------------------------------------

/// S9B-01: the facts of the credential come from the entry and from the rows, and one row changes: the one
/// of the device.
#[test]
fn s9b_01_a_signed_question_gets_a_credential_and_changes_one_row() {
    let (mut fx, key) = with_key(SEED);
    let now = at(3, 5 * 3_600);
    let mut cmd = device_cmd(&fx, &key, None, 1);
    cmd.restores = RestoreEpoch::new(4);
    let before = device_row(&fx, fx.device);
    let applied = run(&fx.reg, &fx, now, &cmd);

    let expected = DeviceRow {
        last_given: Some(LastGiven {
            named: None,
            attempt: 1,
            gave: nonce(1),
            restores: RestoreEpoch::new(4),
            lost: Vec::new(),
        }),
        last_seen: day(3),
        ..before
    };
    assert_eq!(applied.changes, vec![Change::PutDevice(expected.clone())]);
    assert!(applied.events.is_empty() && applied.effects.is_empty());
    assert_eq!(
        *grant_of(&applied),
        Grant {
            facts: GrantFacts {
                account: fx.account,
                member: fx.owner,
                device: Some(fx.device),
                policy_epoch: PolicyEpoch::new(1),
                issued_at: stamp(now),
                expires_at: stamp(now + 12 * 3_600),
                nonce: nonce(1),
                reaches: Reaches::AllOfThePerson,
                sso: None,
                holder: key.public().id(),
                hardware: None,
                place: Place {
                    seq: ChainSeq::MIN,
                    hash: first_entry(fx.account).hash,
                    restores: RestoreEpoch::new(4),
                },
            },
            own: vec![OwnDevice {
                device: fx.device,
                last_seen: day(3),
                twice_on: None,
            }],
            access: DriveAccess::Writable,
        }
    );
    commit(&mut fx, &applied);
    assert_eq!(device_row(&fx, fx.device), expected);
}

/// S9B-01: the credential lives 12 hours for a personal, family and team account and an hour for a
/// business account, from the account's policy; the policy's value is clamped to 12 hours at most
/// and one minute at least.
#[test]
fn s9b_01_the_credential_lifetime_follows_the_account_policy() {
    let hours = 3_600;
    for (kind, lives) in [
        (AccountKind::Personal, 12 * hours),
        (AccountKind::Family, 12 * hours),
        (AccountKind::Team, 12 * hours),
        (AccountKind::Business, hours),
    ] {
        let applied = first_answer(|fx| {
            let policy = fx.account_row(fx.account, kind).policy;
            edit_account(fx, |row| {
                row.kind = kind;
                row.policy = policy;
            });
        });
        let ends = grant_of(&applied).facts.expires_at;
        assert_eq!(ends, stamp(NOW + lives), "{kind:?}");
    }
    for (asked, lives) in [
        (Span::days(2), 12 * hours),
        (Span::hours(12), 12 * hours),
        (Span::minutes(30), 30 * 60),
        (Span::secs(60), 60),
        (Span::secs(10), 60),
        (Span::ZERO, 60),
    ] {
        let applied =
            first_answer(|fx| edit_account(fx, |row| row.policy.core.credential_ttl = asked));
        let ends = grant_of(&applied).facts.expires_at;
        assert_eq!(ends, stamp(NOW + lives), "policy asks {asked:?}");
    }
}

/// Every device of a business signs with its own key, also for its very first credential and also when it
/// was let in one minute ago. The signature of any other device does not do.
#[test]
fn every_device_signs_when_it_refreshes() {
    let mut fx = Fixture::business(1, 2);
    let mut devices = Vec::new();
    for person in [fx.owner].iter().chain(&fx.admins).chain(&fx.members) {
        devices.extend(fx.reg.devices_of_member(&fx.account, person).unwrap());
    }
    assert!(devices.len() >= 6, "{} devices", devices.len());
    let mut keys: Vec<(DeviceId, DocumentKey)> = Vec::new();
    for (row, seed) in devices.iter().zip(0x60..) {
        let key = key_of(seed);
        give_device_key(&mut fx, row.device, &key);
        keys.push((row.device, key));
    }
    for (asks, _) in &keys {
        for (signs, key) in &keys {
            let proof = device_proof(&fx, *asks, key, 7);
            let cmd = proof_cmd(&fx, *asks, proof, 1);
            let applied = run(&fx.reg, &fx, NOW, &cmd);
            if asks == signs {
                let facts = &grant_of(&applied).facts;
                assert_eq!(facts.device, Some(*asks));
                assert_eq!(facts.holder, key.public().id(), "good with this key only");
            } else {
                assert_eq!(refusal_of(&applied), RefreshRefusal::Unauthorized);
                assert!(changes_nothing(&applied));
            }
        }
    }
}

/// The registry has a row for every device, and no row and no column for a secret that a device could send.
#[test]
fn no_row_of_a_token_is_left() {
    let tables: BTreeSet<&str> = REGISTRY_COLUMNS.iter().map(|column| column.table).collect();
    assert!(tables.contains("reg_device") && !tables.contains("reg_family"));
    for column in REGISTRY_COLUMNS {
        for word in ["token", "secret", "family"] {
            assert!(
                !column.name.contains(word),
                "{}.{}",
                column.table,
                column.name
            );
        }
    }
    // a refresh writes the row of the device and no other one
    for scenario in scenarios() {
        let applied = run(&scenario.fx.reg, &scenario.fx, scenario.unix, &scenario.cmd);
        for change in &applied.changes {
            assert!(
                matches!(change, Change::PutDevice(_)),
                "{}: {change:?}",
                scenario.name
            );
        }
        assert!(applied.events.is_empty() && applied.effects.is_empty());
    }
}

// ---- the refusals ------------------------------------------------------------------------------------

/// What stands in the way of a device, and what it hears.
type Hurdle = (&'static str, fn(&mut Fixture), RefreshRefusal);

/// Everything that the rows can have against a device whose signature is good.
fn hurdles() -> Vec<Hurdle> {
    let min = ClientVersion::new(2, 0, 0);
    vec![
        (
            "a device that was taken out",
            |fx| {
                let id = fx.device;
                edit_device(fx, id, |row| row.state = DeviceState::Revoked);
            },
            RefreshRefusal::Unauthorized,
        ),
        (
            "a device in its hold",
            |fx| {
                let id = fx.device;
                edit_device(fx, id, |row| {
                    row.state = DeviceState::Pending;
                    row.hold_until = Some(stamp(NOW + 3_600));
                });
            },
            RefreshRefusal::DevicePending {
                hold_until: Some(stamp(NOW + 3_600)),
            },
        ),
        (
            "a device that nobody has let in yet",
            |fx| {
                let id = fx.device;
                edit_device(fx, id, |row| row.state = DeviceState::Pending);
            },
            RefreshRefusal::DevicePending { hold_until: None },
        ),
        (
            "a person who was taken out",
            |fx| person_is(fx, MemberState::Removed),
            RefreshRefusal::CredentialsRevoked,
        ),
        (
            "a person who is suspended",
            |fx| person_is(fx, MemberState::Suspended),
            RefreshRefusal::CredentialsRevoked,
        ),
        (
            "a person who has not come yet",
            |fx| person_is(fx, MemberState::Invited),
            RefreshRefusal::CredentialsRevoked,
        ),
        (
            "a person whose entry still waits",
            |fx| person_is(fx, MemberState::Pending),
            RefreshRefusal::CredentialsRevoked,
        ),
        (
            "a locked account",
            |fx| {
                role_is(fx, AccountRole::Member);
                edit_account(fx, |row| row.state = AccountState::Locked);
            },
            RefreshRefusal::AccountLocked,
        ),
        (
            "an archived account",
            |fx| {
                role_is(fx, AccountRole::Member);
                edit_account(fx, |row| row.state = AccountState::Archived);
            },
            RefreshRefusal::AccountLocked,
        ),
        (
            "a hold that locks the account",
            |fx| {
                role_is(fx, AccountRole::Member);
                edit_account(fx, |row| {
                    row.state = AccountState::ReadOnly;
                    row.holds = holds(&[ReadOnlyWhy::Archived]);
                });
            },
            RefreshRefusal::AccountLocked,
        ),
        (
            "an account that is being erased",
            |fx| {
                let [line, under_way, _] = being_erased(fx.account);
                erase(fx, &[line, under_way]);
            },
            RefreshRefusal::AccountLocked,
        ),
        (
            "an account that the operator has closed",
            |fx| edit_account(fx, |row| row.door = AccountDoor::Closed),
            RefreshRefusal::AccountLocked,
        ),
        (
            "a ban whose grace is over",
            |fx| {
                role_is(fx, AccountRole::Member);
                edit_account(fx, |row| row.ban_until = Some(day(2)));
            },
            RefreshRefusal::AccountBanned { until: day(2) },
        ),
        (
            "a client that is too old",
            |fx| {
                role_is(fx, AccountRole::Member);
                let min = ClientVersion::new(2, 0, 0);
                edit_account(fx, |row| row.min_client = Some(min));
            },
            RefreshRefusal::ClientTooOld { min },
        ),
        (
            "no sign-in at the company",
            |fx| {
                role_is(fx, AccountRole::Member);
                edit_account(fx, |row| row.policy.core.sso_required = true);
            },
            RefreshRefusal::SsoRequired,
        ),
    ]
}

fn person_is(fx: &mut Fixture, state: MemberState) {
    let id = fx.owner;
    edit_member(fx, id, |row| row.state = state);
}

fn role_is(fx: &mut Fixture, role: AccountRole) {
    let id = fx.owner;
    edit_member(fx, id, |row| row.role = role);
}

/// S9B-02: a refusal changes no row, and it uses nothing up: when the cause is gone, the same question is
/// answered.
#[test]
fn s9b_02_a_refusal_changes_nothing_and_uses_nothing_up() {
    for (what, edit, expected) in hurdles() {
        let (mut fx, key) = with_key(SEED);
        let cmd = device_cmd(&fx, &key, None, 1);
        let good = fx.reg.clone();
        edit(&mut fx);
        let applied = run(&fx.reg, &fx, NOW, &cmd);
        assert_eq!(refusal_of(&applied), expected, "{what}");
        assert!(changes_nothing(&applied), "{what}: {applied:?}");
        assert!(expected.spent_nothing(), "{what}");
        assert_eq!(run(&fx.reg, &fx, NOW, &cmd), applied, "{what}, once more");
        assert!(
            matches!(run(&good, &fx, NOW, &cmd).reply, RefreshOutcome::Granted(_)),
            "{what}, when it is gone"
        );
    }
}

/// S9B-02: whoever cannot sign hears one word, whatever the registry knows. So nobody finds out which
/// devices there are, which ones wait and which accounts are locked.
#[test]
fn s9b_02_a_stranger_hears_the_same_for_everything() {
    for (what, edit, _) in hurdles() {
        let (mut fx, _) = with_key(SEED);
        edit(&mut fx);
        let cmd = device_cmd(&fx, &key_of(0x32), None, 1);
        let applied = run(&fx.reg, &fx, NOW, &cmd);
        assert_eq!(refusal_of(&applied), RefreshRefusal::Unauthorized, "{what}");
    }
    // a device that is not there
    let (fx, key) = with_key(SEED);
    let nobody = DeviceId::from_bytes([0x99; 16]);
    let cmd = proof_cmd(&fx, nobody, device_proof(&fx, nobody, &key, 1), 1);
    let applied = run(&fx.reg, &fx, NOW, &cmd);
    assert_eq!(refusal_of(&applied), RefreshRefusal::Unauthorized);
    // a device of another account, whose own key has signed
    let (mut fx, _) = with_key(SEED);
    let key = key_of(0x32);
    let (_, foreign) = second_account(&mut fx, &key);
    let cmd = proof_cmd(&fx, foreign, device_proof(&fx, foreign, &key, 1), 1);
    let applied = run(&fx.reg, &fx, NOW, &cmd);
    assert_eq!(refusal_of(&applied), RefreshRefusal::Unauthorized);
}

/// How somebody loses the right to a new credential, by the rows that say so.
fn ends_of_a_device(fx: &Fixture) -> Vec<(&'static str, Change)> {
    let (account, member) = (fx.account, fx.owner);
    let mut out = device_row(fx, fx.device);
    out.state = DeviceState::Revoked;
    out.removed_seq = Some(9);
    // the lockdown writes the same row, for each device of the person but the one that asked for it
    let mut ends = vec![("the device is taken out", Change::PutDevice(out))];
    for state in [MemberState::Removed, MemberState::Suspended] {
        let mut row = fx.reg.member(&account, &member).unwrap().unwrap();
        row.state = state;
        ends.push(("the person is taken out", Change::PutMember(row)));
    }
    for state in [AccountState::Locked, AccountState::Archived] {
        let mut row = fx.reg.account(&account).unwrap().unwrap();
        row.state = state;
        ends.push(("the account is closed", Change::PutAccount(row)));
    }
    ends
}

/// Anna's laptop has a credential that is good for hours, and its connection is open. Then the laptop is
/// taken out, or Anna is, or the account is closed. The laptop still has its key and signs with it, over the
/// same connection. It gets no new credential.
///
/// A row that cannot be read is an error here, whichever row it is. It is never a yes.
#[test]
fn a_removed_device_with_its_key_gets_no_new_credential() {
    let (mut fx, key) = with_key(SEED);
    // an owner still comes into a closed account
    role_is(&mut fx, AccountRole::Member);
    let first = ask(&mut fx, &key, None, 1, NOW - 60);
    let ends_at = grant_of(&first).facts.expires_at;
    assert!(ends_at > stamp(NOW), "the old credential is good");

    // the same connection as before: the proof is over the same exporter
    let again = question(&fx, &key, (Some(1), 1), 1, 2);
    let granted = run(&fx.reg, &fx, NOW, &again);
    assert!(matches!(granted.reply, RefreshOutcome::Granted(_)));

    let before = fx.reg.clone();
    for (what, change) in ends_of_a_device(&fx) {
        fx.reg = before.clone();
        fx.reg.commit(&[change]).unwrap();
        let ctx = fx.ctx(9, NOW);
        let counted = CountingRead::new(&fx.reg);
        let applied = apply_refresh(&counted, &memory(), &ctx, &again).unwrap();
        assert!(
            matches!(applied.reply, RefreshOutcome::Refused(_)),
            "{what}: {applied:?}"
        );
        assert!(changes_nothing(&applied), "{what}");
        for nth in 1..=counted.total() {
            let broken = FaultyRead::new(&fx.reg, nth);
            assert_eq!(
                apply_refresh(&broken, &memory(), &ctx, &again),
                Err(ApplyError::Store(StoreError::Unavailable)),
                "{what}, read {nth}"
            );
        }
    }
}

/// An account that will be deleted is not closed before its 14 days are over: its people still read, and
/// take their files along.
#[test]
fn an_account_in_its_fourteen_days_still_reads() {
    let applied = first_answer(|fx| {
        edit_account(fx, |row| {
            row.state = AccountState::Deleting;
            row.step_due = Some(day(14));
        });
    });
    assert_eq!(
        grant_of(&applied).access,
        DriveAccess::ReadOnly(ReadOnlyWhy::Closing)
    );
}

/// After the 14 days the account is erased, and nobody gets a credential for it any more. When a court wants
/// some of its spaces to stay, whoever could read them still reads them, and nobody writes.
#[test]
fn an_account_that_is_erased_gets_no_new_credential() {
    let (mut fx, key) = with_key(SEED);
    let [line, under_way, stays] = being_erased(fx.account);
    let cmd = device_cmd(&fx, &key, None, 1);
    let whole = fx.reg.clone();
    for gone in [vec![line.clone()], vec![line, under_way]] {
        erase(&mut fx, &gone);
        let applied = run(&fx.reg, &fx, NOW, &cmd);
        assert_eq!(refusal_of(&applied), RefreshRefusal::AccountLocked);
        assert!(changes_nothing(&applied));
    }
    erase(&mut fx, &[stays]);
    let applied = run(&fx.reg, &fx, NOW, &cmd);
    let read_only = DriveAccess::ReadOnly(ReadOnlyWhy::Closing);
    assert_eq!(grant_of(&applied).access, read_only);
    assert_eq!(
        grant_of(&run(&whole, &fx, NOW, &cmd)).access,
        DriveAccess::Writable
    );
}

/// S9B-09: a device in its hold hears when the hold ends. The same question is answered afterwards.
#[test]
fn s9b_09_a_device_in_its_hold_asks_again_after_it() {
    let (mut fx, key) = with_key(SEED);
    let device = fx.device;
    let hold = stamp(at(2, 7_200));
    edit_device(&mut fx, device, |row| {
        row.state = DeviceState::Pending;
        row.hold_until = Some(hold);
    });
    let cmd = device_cmd(&fx, &key, None, 1);
    let refused = run(&fx.reg, &fx, NOW, &cmd);
    assert_eq!(
        refusal_of(&refused),
        RefreshRefusal::DevicePending {
            hold_until: Some(hold)
        }
    );
    assert!(changes_nothing(&refused));
    // the end of the hold does not let the device in by itself: the entry that makes it active does
    let waits = run(&fx.reg, &fx, hold.as_secs() + 1, &cmd);
    assert_eq!(refusal_of(&waits), refusal_of(&refused));
    edit_device(&mut fx, device, |row| {
        row.state = DeviceState::Active;
        row.hold_until = None;
    });
    let granted = run(&fx.reg, &fx, hold.as_secs() + 1, &cmd);
    assert!(matches!(granted.reply, RefreshOutcome::Granted(_)));
}

// ---- the standing of the account ---------------------------------------------------------------------

/// S9B-10: a writable account is granted `Writable`; a read-only one (unpaid, the operator's hold, ...) is
/// granted `ReadOnly(why)` for its strictest hold; a deleting account reads but does not write.
#[test]
fn s9b_10_account_state_and_credentials() {
    use ReadOnlyWhy::{Closing, LockdownPending, Moving, Operator, Unknown, Unpaid};
    let cases: [(AccountState, &[ReadOnlyWhy], DriveAccess); 11] = [
        (AccountState::Writable, &[], DriveAccess::Writable),
        (
            AccountState::ReadOnly,
            &[Unpaid],
            DriveAccess::ReadOnly(Unpaid),
        ),
        (
            AccountState::ReadOnly,
            &[Operator],
            DriveAccess::ReadOnly(Operator),
        ),
        (
            AccountState::ReadOnly,
            &[Moving],
            DriveAccess::ReadOnly(Moving),
        ),
        (
            AccountState::ReadOnly,
            &[LockdownPending],
            DriveAccess::ReadOnly(LockdownPending),
        ),
        // two holds: the stricter one
        (
            AccountState::ReadOnly,
            &[Unpaid, Operator],
            DriveAccess::ReadOnly(Operator),
        ),
        (
            AccountState::ReadOnly,
            &[Unpaid, LockdownPending],
            DriveAccess::ReadOnly(LockdownPending),
        ),
        (AccountState::ReadOnly, &[], DriveAccess::ReadOnly(Unknown)),
        (AccountState::Deleting, &[], DriveAccess::ReadOnly(Closing)),
        (
            AccountState::Deleting,
            &[Unpaid],
            DriveAccess::ReadOnly(Closing),
        ),
        // the hold wins over the state
        (
            AccountState::Writable,
            &[Operator],
            DriveAccess::ReadOnly(Operator),
        ),
    ];
    for (state, held, access) in cases {
        let applied = first_answer(|fx| {
            edit_account(fx, |row| {
                row.state = state;
                row.holds = holds(held);
            });
        });
        let grant = grant_of(&applied);
        assert_eq!(grant.access, access, "{state:?} {held:?}");
        assert_eq!(grant.facts.expires_at, stamp(NOW + 12 * 3_600));
        assert_eq!(applied.changes.len(), 1, "{state:?} {held:?}");
    }
}

/// S9B-11: within the grace of a ban the credential reads only and ends with the first of its lifetime, an
/// hour and the grace; once the grace is over there is none.
#[test]
fn s9b_11_a_banned_account_reads_until_its_grace_ends() {
    let end = day(2).start().as_secs();
    // (now, the policy's lifetime, the end)
    let cases = [
        (at(1, 3_600), Span::hours(12), at(1, 3_600) + 3_600), // the hour
        (at(1, 3_600), Span::minutes(30), at(1, 3_600) + 1_800), // the policy's own, shorter
        (at(1, 86_400 - 600), Span::hours(12), end),           // ten minutes of grace left
        (at(1, 86_400 - 1), Span::hours(12), end),             // the last second
    ];
    for (now, ttl, expires) in cases {
        let (mut fx, key) = with_key(SEED);
        edit_account(&mut fx, |row| {
            row.ban_until = Some(day(2));
            row.policy.core.credential_ttl = ttl;
            // a hold of the operator beside the ban: the ban is the word
            row.state = AccountState::ReadOnly;
            row.holds = holds(&[ReadOnlyWhy::Operator]);
        });
        let cmd = device_cmd(&fx, &key, None, 1);
        let applied = run(&fx.reg, &fx, now, &cmd);
        let grant = grant_of(&applied);
        assert_eq!(grant.access, DriveAccess::Banned, "now {now}");
        assert_eq!(grant.facts.expires_at, stamp(expires), "now {now}");
        assert_eq!(applied.changes.len(), 1);
    }
    // the first second after the grace, and later
    for now in [end, end + 1, end + 5 * DAY] {
        let (mut fx, key) = with_key(SEED);
        role_is(&mut fx, AccountRole::Member);
        edit_account(&mut fx, |row| row.ban_until = Some(day(2)));
        let cmd = device_cmd(&fx, &key, None, 1);
        let applied = run(&fx.reg, &fx, now, &cmd);
        assert_eq!(
            refusal_of(&applied),
            RefreshRefusal::AccountBanned { until: day(2) },
            "now {now}"
        );
        assert!(changes_nothing(&applied));
    }
}

/// Emil has not paid for years, and the operator has marked his account as archived. His device still gets a credential, for an hour: with it
/// he deletes the account, or stops that. Nobody else gets one, also nobody who leads only a group. The same holds when a ban is over.
#[test]
fn a_closed_account_lets_those_in_who_may_end_it() {
    type Closed = (&'static str, fn(&mut Fixture), RefreshRefusal);
    let closed: [Closed; 3] = [
        (
            "archived",
            |fx| edit_account(fx, |row| row.state = AccountState::Archived),
            RefreshRefusal::AccountLocked,
        ),
        (
            "archived and being deleted",
            |fx| {
                edit_account(fx, |row| {
                    row.state = AccountState::Deleting;
                    row.holds = holds(&[ReadOnlyWhy::Archived]);
                });
            },
            RefreshRefusal::AccountLocked,
        ),
        (
            "the ban is over",
            |fx| edit_account(fx, |row| row.ban_until = Some(day(2))),
            RefreshRefusal::AccountBanned { until: day(2) },
        ),
    ];
    for (what, closes, refusal) in closed {
        for role in [AccountRole::Owner, AccountRole::Admin] {
            let applied = first_answer(|fx| {
                role_is(fx, role);
                closes(fx);
            });
            let grant = grant_of(&applied);
            assert_eq!(grant.access, DriveAccess::Closed, "{what}, {role:?}");
            let in_an_hour = stamp(NOW + 3_600);
            assert_eq!(grant.facts.expires_at, in_an_hour, "{what}, {role:?}");
        }
        for role in [
            AccountRole::GroupAdmin,
            AccountRole::Helpdesk,
            AccountRole::Member,
            AccountRole::Guest,
        ] {
            let applied = first_answer(|fx| {
                role_is(fx, role);
                closes(fx);
            });
            assert_eq!(refusal_of(&applied), refusal, "{what}, {role:?}");
        }
    }
}

/// S9B-12: a program below the least version of the account hears that version; an account without one takes any.
#[test]
fn s9b_12_client_too_old() {
    let min = ClientVersion::new(2, 0, 0);
    let (mut fx, key) = with_key(SEED);
    role_is(&mut fx, AccountRole::Member);
    edit_account(&mut fx, |row| row.min_client = Some(min));
    let mut cmd = device_cmd(&fx, &key, None, 1);
    for client in [
        ClientVersion::new(1, 9, 9),
        ClientVersion::new(1, 65_535, 65_535),
        ClientVersion::new(0, 0, 0),
    ] {
        cmd.client = client;
        let applied = run(&fx.reg, &fx, NOW, &cmd);
        assert_eq!(refusal_of(&applied), RefreshRefusal::ClientTooOld { min });
        assert!(changes_nothing(&applied));
    }
    for client in [
        min,
        ClientVersion::new(2, 0, 1),
        ClientVersion::new(3, 0, 0),
    ] {
        cmd.client = client;
        let applied = run(&fx.reg, &fx, NOW, &cmd);
        assert!(
            matches!(applied.reply, RefreshOutcome::Granted(_)),
            "{client}"
        );
    }
    edit_account(&mut fx, |row| row.min_client = None);
    cmd.client = ClientVersion::new(0, 0, 1);
    let applied = run(&fx.reg, &fx, NOW, &cmd);
    assert!(matches!(applied.reply, RefreshOutcome::Granted(_)));
}

/// Somebody who was an admin for a minute has asked for a program that nobody has. An owner gets in with the one
/// that he has, and takes the rule back. Everybody else waits for that.
#[test]
fn an_owner_gets_in_with_an_old_program() {
    let (mut fx, key) = with_key(SEED);
    let min = ClientVersion::new(65_535, 0, 0);
    edit_account(&mut fx, |row| row.min_client = Some(min));
    let cmd = device_cmd(&fx, &key, None, 1);
    let applied = run(&fx.reg, &fx, NOW, &cmd);
    assert!(matches!(applied.reply, RefreshOutcome::Granted(_)));
    for role in [
        AccountRole::Admin,
        AccountRole::GroupAdmin,
        AccountRole::Helpdesk,
        AccountRole::Member,
        AccountRole::Guest,
    ] {
        role_is(&mut fx, role);
        let applied = run(&fx.reg, &fx, NOW, &cmd);
        let expected = RefreshRefusal::ClientTooOld { min };
        assert_eq!(refusal_of(&applied), expected, "{role:?}");
    }
}

// ---- the sign-in at the company ----------------------------------------------------------------------

/// The person signed in at the company at `at`.
fn signed_in(at: u64) -> Option<SsoFacts> {
    Some(SsoFacts {
        provider: text("acme"),
        auth_time: stamp(at),
    })
}

/// What somebody with this role gets when the account asks for a sign-in of at most `max_age`.
fn with_sso(
    role: AccountRole,
    max_age: Option<Span>,
    sso: Option<SsoFacts>,
) -> crate::apply::Applied<RefreshOutcome> {
    let (mut fx, key) = with_key(SEED);
    role_is(&mut fx, role);
    edit_account(&mut fx, |row| {
        row.policy.core.sso_required = true;
        row.policy.core.sso_max_age = max_age;
    });
    let mut cmd = device_cmd(&fx, &key, None, 1);
    cmd.sso = sso;
    run(&fx.reg, &fx, NOW, &cmd)
}

/// S9B-13 (section 5.11 "With `sso_required`, a refresh needs one younger than `sso_max_age_s`"): none is
/// `SsoRequired`, an older one `SsoStale`, and so is one from the future; a fresh one goes into the
/// credential. Without a longest age any sign-in will do.
#[test]
fn s9b_13_a_sign_in_at_the_company_has_to_be_fresh() {
    let eight = Some(Span::hours(8));
    for (sso, max_age, refused) in [
        (signed_in(NOW), eight, None),
        (signed_in(NOW - 8 * 3_600), eight, None),
        (
            signed_in(NOW - 8 * 3_600 - 1),
            eight,
            Some(RefreshRefusal::SsoStale),
        ),
        (signed_in(NOW + 10), eight, Some(RefreshRefusal::SsoStale)),
        (None, eight, Some(RefreshRefusal::SsoRequired)),
        (None, None, Some(RefreshRefusal::SsoRequired)),
        (signed_in(NOW - 400 * DAY), None, None),
    ] {
        let applied = with_sso(AccountRole::Member, max_age, sso.clone());
        match refused {
            None => assert_eq!(grant_of(&applied).facts.sso, sso),
            Some(refusal) => {
                assert_eq!(refusal_of(&applied), refusal, "{sso:?}");
                assert!(changes_nothing(&applied));
            }
        }
    }
    // an account that asks for no such sign-in neither checks nor keeps it
    let (fx, key) = with_key(SEED);
    let mut cmd = device_cmd(&fx, &key, None, 1);
    cmd.sso = signed_in(NOW);
    assert_eq!(grant_of(&run(&fx.reg, &fx, NOW, &cmd)).facts.sso, None);
}

/// The sign-in service of the company is down. An owner still gets in, so somebody can switch the rule off.
/// Nobody else does. The credential of the owner says that there was no sign-in.
#[test]
fn an_owner_signs_in_when_the_sign_in_of_the_company_is_down() {
    let eight = Some(Span::hours(8));
    for old in [None, signed_in(NOW - 30 * DAY)] {
        let applied = with_sso(AccountRole::Owner, eight, old.clone());
        assert_eq!(grant_of(&applied).facts.sso, None);
        for role in [
            AccountRole::Admin,
            AccountRole::GroupAdmin,
            AccountRole::Helpdesk,
            AccountRole::Member,
            AccountRole::Guest,
        ] {
            let applied = with_sso(role, eight, old.clone());
            assert!(
                matches!(applied.reply, RefreshOutcome::Refused(_)),
                "{role:?}"
            );
        }
    }
    // when it works, the owner's credential names it like anybody's
    let applied = with_sso(AccountRole::Owner, eight, signed_in(NOW));
    assert_eq!(grant_of(&applied).facts.sso, signed_in(NOW));
}

// ---- one key, two computers --------------------------------------------------------------------------

/// Somebody has copied the key of Anna's laptop. Both computers get their credentials. From the second
/// question of the laptop on, the list of her devices says on which day it happened.
#[test]
fn a_copied_key_is_a_line_for_the_person_and_no_lock() {
    let (mut fx, key) = with_key(SEED);
    ask(&mut fx, &key, None, 1, at(0, 60));
    // the laptop, then the copy, which has the same credential 1
    ask(&mut fx, &key, Some(1), 2, at(1, 60));
    let copy = ask(&mut fx, &key, Some(1), 3, at(1, 120));
    assert_eq!(grant_of(&copy).own[0].twice_on, None);
    let laptop = ask(&mut fx, &key, Some(2), 4, at(2, 60));
    assert_eq!(grant_of(&laptop).own[0].twice_on, Some(day(2)));

    // both go on, and nobody is locked out
    let copy = ask(&mut fx, &key, Some(3), 5, at(5, 60));
    assert_eq!(grant_of(&copy).facts.nonce, nonce(5));
    let laptop = ask(&mut fx, &key, Some(4), 6, at(6, 60));
    assert_eq!(grant_of(&laptop).facts.nonce, nonce(6));
    let row = device_row(&fx, fx.device);
    assert_eq!(
        (row.state, row.twice_on),
        (DeviceState::Active, Some(day(6)))
    );
    // the person takes the device out, and that is the end for both of them
    let device = fx.device;
    edit_device(&mut fx, device, |row| row.state = DeviceState::Revoked);
    for last in [5, 6] {
        let cmd = device_cmd(&fx, &key, Some(last), 7);
        let applied = run(&fx.reg, &fx, at(7, 0), &cmd);
        assert_eq!(refusal_of(&applied), RefreshRefusal::Unauthorized);
    }
}

/// The answer to a question was lost, several times in a row. The laptop asks again with the credential it
/// has, and there is no line about it.
#[test]
fn a_lost_answer_is_no_copied_key() {
    let (mut fx, key) = with_key(SEED);
    // the very first answer is lost twice: the laptop still has none
    for gives in 1..4 {
        ask(&mut fx, &key, None, gives, NOW);
    }
    // the third one came, and then two are lost
    for gives in 4..7 {
        let applied = ask(&mut fx, &key, Some(3), gives, NOW + DAY);
        assert_eq!(grant_of(&applied).facts.nonce, nonce(gives));
    }
    let applied = ask(&mut fx, &key, Some(6), 7, NOW + 2 * DAY);
    assert_eq!(grant_of(&applied).own[0].twice_on, None);
    assert_eq!(device_row(&fx, fx.device).twice_on, None);
}

/// The laptop has its key in the keychain, but its folder is gone or came back from an old backup. It names
/// no credential, or one from last month. It gets a new one, and the person sees a line, because the
/// registry cannot tell this from a copy.
#[test]
fn a_device_that_lost_its_record_but_not_its_key_goes_on() {
    for named in [None, Some(1)] {
        let (mut fx, key) = with_key(SEED);
        ask(&mut fx, &key, None, 1, at(0, 60));
        ask(&mut fx, &key, Some(1), 2, at(1, 60));
        ask(&mut fx, &key, Some(2), 3, at(2, 60));
        let applied = ask(&mut fx, &key, named, 4, at(9, 60));
        let grant = grant_of(&applied);
        assert_eq!(grant.facts.nonce, nonce(4));
        assert_eq!(grant.own[0].twice_on, Some(day(9)));
        // from here on all is as before, and the line keeps its day
        let next = ask(&mut fx, &key, Some(4), 5, at(10, 60));
        assert_eq!(grant_of(&next).own[0].twice_on, Some(day(9)));
    }
}

/// A copy of the laptop asks once and lives quietly on that credential. When the laptop has asked too, it opens
/// nothing any more. So the copy has to ask once more, and that the person sees, also when both computers stand
/// in one network.
#[test]
fn a_copy_that_asked_once_has_to_ask_again() {
    let (mut fx, key) = with_key(SEED);
    ask(&mut fx, &key, None, 4, at(0, 60));
    // Monday: the copy is first
    ask(&mut fx, &key, Some(4), 5, at(1, 60));
    // Tuesday: the laptop knows nothing of that. It counts from 1, hears where the registry is, and asks again
    let first = run(
        &fx.reg,
        &fx,
        at(2, 60),
        &question(&fx, &key, (Some(4), 1), 6, 6),
    );
    assert_eq!(first.reply, RefreshOutcome::NotTheNewest { attempt: 1 });
    let second = run(
        &fx.reg,
        &fx,
        at(2, 61),
        &question(&fx, &key, (Some(4), 2), 7, 6),
    );
    assert_eq!(grant_of(&second).own[0].twice_on, None, "a lost answer");
    commit(&mut fx, &second);

    let row = device_row(&fx, fx.device);
    assert!(row.is_lost(&nonce(5)), "the copy cannot use it any more");
    assert!(!row.is_lost(&nonce(6)) && !row.is_lost(&nonce(4)));
    let copy = ask(&mut fx, &key, Some(5), 7, at(2, 120));
    assert_eq!(grant_of(&copy).facts.nonce, nonce(7), "it is no lock");
    assert_eq!(grant_of(&copy).own[0].twice_on, Some(day(2)));
    assert!(
        !device_row(&fx, fx.device).is_lost(&nonce(6)),
        "nor for the laptop"
    );
}

/// The laptop asks one server, gives up, and asks another one. The first server gets to its question later. It
/// is an old one, so nothing happens: there is no line, and the credential of the laptop stays good.
#[test]
fn a_question_that_comes_late_is_no_copied_key() {
    let (mut fx, key) = with_key(SEED);
    ask(&mut fx, &key, None, 4, NOW - 3_600);
    let slow = question(&fx, &key, (Some(4), 1), 1, 5);
    let second = question(&fx, &key, (Some(4), 2), 2, 6);
    let applied = run(&fx.reg, &fx, NOW, &second);
    commit(&mut fx, &applied);
    let row = device_row(&fx, fx.device);

    let late = run(&fx.reg, &fx, NOW + 30, &slow);
    assert_eq!(late.reply, RefreshOutcome::NotTheNewest { attempt: 2 });
    assert!(changes_nothing(&late));
    assert_eq!((row.is_lost(&nonce(6)), row.twice_on), (false, None));
    // the laptop goes on with what it has
    let next = ask(&mut fx, &key, Some(6), 7, NOW + 3_600);
    assert_eq!(grant_of(&next).own[0].twice_on, None);

    // the same for a device that has no credential yet
    let (mut fx, key) = with_key(SEED);
    let slow = question(&fx, &key, (None, 1), 1, 5);
    let second = question(&fx, &key, (None, 2), 2, 6);
    let applied = run(&fx.reg, &fx, NOW, &second);
    commit(&mut fx, &applied);
    let late = run(&fx.reg, &fx, NOW + 30, &slow);
    assert_eq!(late.reply, RefreshOutcome::NotTheNewest { attempt: 2 });
    assert!(changes_nothing(&late));
}

/// Somebody has taken over a server. It keeps a question of the laptop and sends it to the group again and
/// again. The number is signed, so it cannot make a new question out of it.
#[test]
fn a_question_that_is_sent_again_ends_no_credential() {
    let (mut fx, key) = with_key(SEED);
    ask(&mut fx, &key, None, 4, NOW - 3_600);
    let kept = question(&fx, &key, (Some(4), 1), 1, 5);
    let applied = run(&fx.reg, &fx, NOW, &kept);
    commit(&mut fx, &applied);
    for gives in 6..9 {
        let again = RefreshCmd {
            nonce: nonce(gives),
            ..kept.clone()
        };
        let applied = run(&fx.reg, &fx, NOW + 60, &again);
        assert_eq!(applied.reply, RefreshOutcome::NotTheNewest { attempt: 1 });
        assert!(changes_nothing(&applied));
    }
    // with a higher number, or about another credential, the signature is wrong
    for (named, number) in [(Some(4), 2), (Some(5), 1), (None, 1)] {
        let mut other = kept.clone();
        let RefreshSubject::Device { last, attempt, .. } = &mut other.subject else {
            panic!("the question of a device");
        };
        (*last, *attempt) = (named.map(nonce), number);
        let applied = run(&fx.reg, &fx, NOW + 60, &other);
        assert_eq!(refusal_of(&applied), RefreshRefusal::Unauthorized);
        assert!(changes_nothing(&applied));
    }
    // The laptop has a newer one now. The old question makes a false line then, and that is all: the credential
    // of the laptop is good, and the one that the server gets is worth nothing without the key.
    ask(&mut fx, &key, Some(5), 9, NOW + 120);
    let again = RefreshCmd {
        nonce: nonce(10),
        ..kept
    };
    let applied = run(&fx.reg, &fx, NOW + 180, &again);
    assert_eq!(grant_of(&applied).facts.holder, key.public().id());
    commit(&mut fx, &applied);
    let row = device_row(&fx, fx.device);
    assert!(!row.is_lost(&nonce(9)));
    assert_eq!(row.twice_on, Some(day(2)));
}

/// A server that somebody has taken over tells the laptop that the highest number there is has been used. The
/// laptop believes it, because nobody signs that word. From then on each question gets a credential, so the
/// laptop is not shut out. And whoever sends its question again and again does not end the one that it holds. The
/// person sees a line, because no laptop counts that far by itself.
#[test]
fn the_highest_attempt_shuts_nobody_out_and_ends_no_credential() {
    let (mut fx, key) = with_key(SEED);
    ask(&mut fx, &key, None, 4, NOW - 3_600);
    let highest = question(&fx, &key, (Some(4), u32::MAX), 1, 5);
    let applied = run(&fx.reg, &fx, NOW, &highest);
    assert_eq!(grant_of(&applied).facts.nonce, nonce(5));
    commit(&mut fx, &applied);
    for gives in 6..30 {
        let again = RefreshCmd {
            nonce: nonce(gives),
            ..highest.clone()
        };
        let applied = run(&fx.reg, &fx, NOW + 60, &again);
        assert_eq!(grant_of(&applied).facts.nonce, nonce(gives));
        commit(&mut fx, &applied);
        let row = device_row(&fx, fx.device);
        for good in 4..=gives {
            assert!(!row.is_lost(&nonce(good)), "{good} after {gives}");
        }
    }
    // the program was started again and counts from 1
    let applied = run(
        &fx.reg,
        &fx,
        NOW + 90,
        &question(&fx, &key, (Some(4), 1), 2, 30),
    );
    commit(&mut fx, &applied);
    // with the next credential the count is as usual, and the line keeps its day
    let next = ask(&mut fx, &key, Some(30), 31, NOW + 120);
    assert_eq!(grant_of(&next).own[0].twice_on, Some(day(2)));
    assert_eq!(device_row(&fx, fx.device).last_given.unwrap().attempt, 1);
    let late = run(
        &fx.reg,
        &fx,
        NOW + 150,
        &question(&fx, &key, (Some(30), 1), 3, 32),
    );
    assert_eq!(late.reply, RefreshOutcome::NotTheNewest { attempt: 1 });
}

/// Whether a question is a late one is asked last. So somebody whose device was taken out hears that, and not
/// that he should ask again.
#[test]
fn a_late_question_of_a_device_that_was_taken_out_is_refused() {
    let (mut fx, key) = with_key(SEED);
    let late = question(&fx, &key, (None, 1), 1, 5);
    let applied = run(&fx.reg, &fx, NOW, &late);
    commit(&mut fx, &applied);
    let device = fx.device;
    edit_device(&mut fx, device, |row| row.state = DeviceState::Revoked);
    let applied = run(&fx.reg, &fx, NOW, &late);
    assert_eq!(refusal_of(&applied), RefreshRefusal::Unauthorized);
}

/// The devices that a person sees: her own ones that count now. The ones with a line stand first.
#[test]
fn a_person_sees_her_own_devices_and_the_one_with_a_line_first() {
    let mut fx = Fixture::business(0, 1);
    let key = key_of(SEED);
    let (account, owner, asks) = (fx.account, fx.owner, fx.device);
    give_device_key(&mut fx, asks, &key);
    // the owner has two devices so far; two more that count, and two that do not
    let old = fx.add_device(account, owner, DeviceState::Active);
    let twice = fx.add_device(account, owner, DeviceState::Active);
    fx.add_device(account, owner, DeviceState::Pending);
    fx.add_device(account, owner, DeviceState::Revoked);
    edit_device(&mut fx, old, |row| row.last_seen = day(-40));
    edit_device(&mut fx, twice, |row| {
        row.last_seen = day(-50);
        row.twice_on = Some(day(-60));
    });
    let cmd = device_cmd(&fx, &key, None, 1);
    let applied = run(&fx.reg, &fx, NOW, &cmd);
    let own = &grant_of(&applied).own;
    let second = fx
        .reg
        .devices_of_member(&account, &owner)
        .unwrap()
        .into_iter()
        .find(|row| ![asks, old, twice].contains(&row.device) && row.state == DeviceState::Active)
        .unwrap();
    let ids: Vec<DeviceId> = own.iter().map(|device| device.device).collect();
    assert_eq!(ids, [twice, asks, second.device, old]);
    assert_eq!(own[0].twice_on, Some(day(-60)));
    // the one that asks is seen today, although its row is written only with this entry
    assert_eq!(own[1].last_seen, day_of(NOW));
}

/// Somebody has more devices than the answer has places. The one with a line is in it, however long ago it
/// was seen.
#[test]
fn the_list_of_devices_has_an_end_and_keeps_the_ones_with_a_line() {
    let (mut fx, key) = with_key(SEED);
    let (account, owner) = (fx.account, fx.owner);
    for _ in 0..MAX_OWN + 10 {
        fx.add_device(account, owner, DeviceState::Active);
    }
    let twice = fx.add_device(account, owner, DeviceState::Active);
    edit_device(&mut fx, twice, |row| {
        row.last_seen = day(-900);
        row.twice_on = Some(day(-900));
    });
    let cmd = device_cmd(&fx, &key, None, 1);
    let applied = run(&fx.reg, &fx, NOW, &cmd);
    let own = &grant_of(&applied).own;
    assert_eq!(own.len(), MAX_OWN);
    assert_eq!(own[0].device, twice);
    assert_eq!(own[1].device, fx.device, "the one that asks was seen last");
}

/// S9B-18: a device has asked two servers, and both questions are in one batch. The second one sees what the
/// first one has written, and counts as the question after a lost answer. When they stand there the other way
/// round, the earlier one changes nothing. The stored rows change with the commit only.
#[test]
fn s9b_18_two_questions_in_one_batch() {
    let (mut fx, key) = with_key(SEED);
    ask(&mut fx, &key, None, 1, NOW - 60);
    let base = fx.reg.clone();
    let mut batch = Overlay::new(&base);
    let [first, second] = [(1, 2), (2, 3)]
        .map(|(attempt, gives)| question(&fx, &key, (Some(1), attempt), gives, gives));
    for cmd in [&first, &second] {
        let applied = apply_refresh(&batch, &memory(), &fx.ctx(7, NOW), cmd).unwrap();
        assert_eq!(grant_of(&applied).facts.nonce, cmd.nonce);
        batch.push(&applied.changes);
    }
    let row = batch.device(&fx.device).unwrap().unwrap();
    assert!(row.is_lost(&nonce(2)));
    assert_eq!(row.twice_on, None);
    let last = row.last_given.unwrap();
    assert_eq!((last.named, last.gave), (Some(nonce(1)), nonce(3)));

    let mut other_way = Overlay::new(&base);
    let applied = apply_refresh(&other_way, &memory(), &fx.ctx(7, NOW), &second).unwrap();
    other_way.push(&applied.changes);
    let late = apply_refresh(&other_way, &memory(), &fx.ctx(7, NOW), &first).unwrap();
    assert_eq!(late.reply, RefreshOutcome::NotTheNewest { attempt: 2 });
    assert!(changes_nothing(&late));
    let stored = base.device(&fx.device).unwrap().unwrap();
    assert_eq!(stored.last_given.unwrap().gave, nonce(1));
}

// ---- every path of the apply -------------------------------------------------------------------------

/// S9B-21: the same registry, entry and command give the same result on two copies, and the same registry
/// after the commit. Applying changes nothing in the registry that it reads.
#[test]
fn s9b_21_apply_is_deterministic_and_pure() {
    for scenario in scenarios() {
        let name = scenario.name;
        let before = registry_digest(&scenario.fx.reg).unwrap();
        let mut left_reg = scenario.fx.reg.clone();
        let mut right_reg = scenario.fx.reg.clone();
        let left = run(&left_reg, &scenario.fx, scenario.unix, &scenario.cmd);
        let right = run(&right_reg, &scenario.fx, scenario.unix, &scenario.cmd);
        assert_eq!(left, right, "{name}");
        assert_eq!(registry_digest(&left_reg).unwrap(), before, "{name}");
        left_reg.commit(&left.changes).unwrap();
        right_reg.commit(&right.changes).unwrap();
        let after = registry_digest(&left_reg).unwrap();
        assert_eq!(after, registry_digest(&right_reg).unwrap(), "{name}");
        assert_eq!(after == before, left.changes.is_empty(), "{name}");
    }
}

/// S9B-22 (QUALITY rule 4): each read of `apply_refresh` fails in turn, on every path. The result is an
/// error every time, never a refusal and never a grant. When no read fails, the answer is the usual one.
#[test]
fn s9b_22_a_store_failure_is_an_error_not_a_refusal() {
    for scenario in scenarios() {
        let name = scenario.name;
        let ctx = scenario.fx.ctx(7, scenario.unix);
        let counting = CountingRead::new(&scenario.fx.reg);
        let baseline = apply_refresh(&counting, &memory(), &ctx, &scenario.cmd).unwrap();
        let reads = counting.total();
        assert!(reads >= 1, "{name}: the apply read nothing");
        for nth in 1..=reads {
            let faulty = FaultyRead::new(&scenario.fx.reg, nth);
            assert_eq!(
                apply_refresh(&faulty, &memory(), &ctx, &scenario.cmd),
                Err(ApplyError::Store(StoreError::Unavailable)),
                "{name}: read {nth} of {reads}"
            );
        }
        let faulty = FaultyRead::new(&scenario.fx.reg, reads + 1);
        let same = apply_refresh(&faulty, &memory(), &ctx, &scenario.cmd).unwrap();
        assert_eq!(same, baseline, "{name}");
    }
}

/// S9B-23: the number of the credential is the command's.
#[test]
fn s9b_23_credential_nonces_are_the_commands() {
    for scenario in scenarios() {
        let applied = run(&scenario.fx.reg, &scenario.fx, scenario.unix, &scenario.cmd);
        if let RefreshOutcome::Granted(grant) = &applied.reply {
            assert_eq!(grant.facts.nonce, scenario.cmd.nonce, "{}", scenario.name);
        }
    }
}

/// S9B-25 (R3): the row that a refresh writes knows the day on which the device was seen, and no hour. An
/// hour would tell the operator when somebody sits down at the computer.
#[test]
fn s9b_25_no_time_column_is_exact() {
    for name in ["last_seen", "twice_on"] {
        let column = REGISTRY_COLUMNS
            .iter()
            .find(|column| column.table == "reg_device" && column.name == name)
            .unwrap();
        assert_eq!(column.holds, ColumnKind::Time, "{name}");
        assert_eq!(column.time, TimeKind::DayStart, "{name}");
    }
    assert_ne!(NOW % DAY, 0, "the question came at some hour of the day");
    let mut rows = 0;
    for scenario in scenarios() {
        let applied = run(&scenario.fx.reg, &scenario.fx, scenario.unix, &scenario.cmd);
        for change in &applied.changes {
            let Change::PutDevice(row) = change else {
                panic!("{}: a refresh writes no {change:?}", scenario.name);
            };
            rows += 1;
            for written in [Some(row.last_seen), row.twice_on].into_iter().flatten() {
                assert_eq!(written.start().as_secs() % DAY, 0, "{}", scenario.name);
            }
        }
    }
    assert!(rows >= 6, "{rows} rows were checked");
    assert_eq!(TODAY % DAY, 0);
}

// ---- a model -----------------------------------------------------------------------------------------

/// The rule about the last credential, written once more without `session::last`: every question that got a
/// credential, the newest at the end.
#[derive(Default)]
struct History {
    /// Which one it named, its number, and which one it got.
    given: Vec<(Option<u8>, u32, u8)>,
    /// The lost ones, each with the day.
    lost: Vec<(u8, DayStart)>,
}

impl History {
    fn says(&self, named: Option<u8>, attempt: u32) -> Match {
        match self.given.last() {
            None => Match::First,
            Some((_, _, gave)) if named == Some(*gave) => Match::Current,
            Some((before, number, _)) if named == *before => {
                if attempt > *number {
                    Match::LostAnswer
                } else {
                    Match::NotTheNewest { attempt: *number }
                }
            }
            Some(_) => Match::Reused,
        }
    }

    /// The last four that were lost yesterday or today.
    fn lost_on(&self, today: DayStart) -> Vec<LostCredential> {
        let yesterday = today.minus_days(Span::days(1)).unwrap();
        let newest = self.lost.iter().rev().take(4).rev();
        newest
            .filter(|(_, on)| [yesterday, today].contains(on))
            .map(|(credential, on)| LostCredential {
                credential: nonce(*credential),
                on: *on,
            })
            .collect()
    }
}

/// One of the computers with the key.
#[derive(Clone, Copy, Default)]
struct Computer {
    holds: Option<u8>,
    asked: u32,
}

/// One key on up to three computers, for two weeks. Answers get lost, and slow servers bring old questions once
/// more. Every other question is granted, and the row always says what the model says.
#[test]
fn random_questions_agree_with_a_model() {
    let (mut lines, mut late, mut lost) = (0, 0, 0);
    for seed in 0..8u64 {
        let mut rng = SeededRng::new(0x9b00 + seed);
        let (mut fx, key) = with_key(SEED);
        let mut computers = [Computer::default(); 3];
        let mut sent: Vec<(Option<u8>, u32)> = Vec::new();
        let mut history = History::default();
        let mut twice_on = None;
        for step in 1..=60u8 {
            let unix = at(u64::from(step / 4), u64::from(step));
            // a new question of one of them, or an old one of any of them
            let old = usize::try_from(rng.below(4 * 60)).unwrap();
            let (asks, (named, attempt)) = match sent.get(old) {
                Some(before) => (None, *before),
                None => {
                    let who = usize::try_from(rng.below(3)).unwrap();
                    computers[who].asked += 1;
                    (Some(who), (computers[who].holds, computers[who].asked))
                }
            };
            sent.push((named, attempt));
            let says = history.says(named, attempt);
            let cmd = question(&fx, &key, (named, attempt), step, step);
            let applied = run(&fx.reg, &fx, unix, &cmd);
            if let Match::NotTheNewest { attempt } = says {
                late += 1;
                assert_eq!(applied.reply, RefreshOutcome::NotTheNewest { attempt });
                assert!(changes_nothing(&applied), "seed {seed} step {step}");
                if let Some(who) = asks {
                    computers[who].asked = attempt;
                }
                continue;
            }
            let today = day_of(unix);
            if says == Match::Reused {
                twice_on = Some(today);
                lines += 1;
            }
            if says == Match::LostAnswer {
                let (_, _, gave) = *history.given.last().unwrap();
                history.lost.push((gave, today));
                lost += 1;
            }
            history.given.push((named, attempt, step));
            assert_eq!(grant_of(&applied).own[0].twice_on, twice_on, "seed {seed}");
            commit(&mut fx, &applied);
            let row = device_row(&fx, fx.device);
            assert_eq!(row.twice_on, twice_on, "seed {seed} step {step}");
            assert_eq!(row.last_seen, today, "seed {seed} step {step}");
            let given = row.last_given.unwrap();
            assert_eq!(
                given.lost,
                history.lost_on(today),
                "seed {seed} step {step}"
            );
            if let Some(who) = asks.filter(|_| rng.below(4) > 0) {
                computers[who] = Computer {
                    holds: Some(step),
                    asked: 0,
                };
            }
        }
    }
    assert!(
        lines > 40 && late > 20 && lost > 10,
        "{lines} looked like a copy, {late} came late, {lost} answers were lost"
    );
}
