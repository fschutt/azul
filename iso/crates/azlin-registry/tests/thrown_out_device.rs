//! A device that was thrown out stays out, also when the storage comes back from a copy that was made before (planning/architecture.md
//! section 2.17, section 7.5).
//!
//! *Example.* At noon somebody makes a copy of the storage. At one o'clock Anna's phone is stolen, and with her laptop she throws it out. At
//! three all servers burn down, and new ones begin with the copy of noon. In there the phone is one of her devices. The thief must not notice
//! any of this.
//!
//! What the servers are here, and at which doors a device asks them, stands in `cluster/mod.rs`.

mod cluster;

use azlin_chain::{
    reanchor, ChainId, Head, HeadPin, HeadVerifier, PinVerdict, Resend, ResendRange, Restores,
    SignedHead,
};
use azlin_escalate_e2::account::{add, remove_one, Account, Draft};
use azlin_escalate_e2::people::Device;
use azlin_escalate_e2::world::{next_key, team, AnnaIs, Has, People};
use azlin_escalate_e2::{check, Fault};
use azlin_regbase::{LeaderTime, Place};
use azlin_seams::{Hash48, RestoreEpoch, Span, VerifyError};
use azlin_teamlog::{Op, RawEntry};

use cluster::{Asks, Backup, Group, Restored};

/// The storage a moment after the fire, before any device has spoken to it.
struct Fire {
    account: Account,
    people: People,
    group: Group,
    copy: Backup,
    restored: Restored,
    phone: Asks,
    laptop: Asks,
    /// The newest entry of the team log before the fire.
    before: Place,
}

/// The laptop throws the phone out, and makes a new key for Anna: the phone knows the old one.
fn throws_the_phone_out(account: &mut Account, people: &People, key: Op) -> Result<(), Fault> {
    let laptop = &people.anna.device;
    let out = remove_one(people.phone()?.id);
    let out = Draft::new(laptop, out).seen_by(&people.anna.passkey);
    account.takes("the phone is thrown out", out)?;
    account.takes("Anna's next key", Draft::new(laptop, key))?;
    Ok(())
}

const fn place_of(entry: &RawEntry) -> Place {
    Place {
        seq: entry.seq,
        hash: entry.hash,
        restores: entry.epoch,
    }
}

impl Fire {
    /// The day of the example. `number` decides all random bytes.
    fn of(number: u64) -> Result<Fire, Fault> {
        let (mut account, people) = team(AnnaIs::Alone, Has::LaptopAndPhone, number)?;
        let mut group = Group::of(3, &account)?;
        let phone = Asks::of(account.number(), people.phone()?, account.dice())?;
        let laptop = Asks::of(account.number(), &people.anna.device, account.dice())?;
        group.everybody_opens("noon, the phone", &phone)?;
        group.everybody_opens("noon, the laptop", &laptop)?;
        let copy = group.backup()?;

        account.passes(Span::hours(1))?;
        group.passes(Span::hours(1));
        let key = next_key(&mut account, people.anna.id)?;
        throws_the_phone_out(&mut account, &people, key)?;
        group.hears(&account)?;
        group.is_out("one o'clock, the phone", &phone)?;
        group.everybody_opens("one o'clock, the laptop", &laptop)?;
        let (newest, _) = account
            .log()
            .last()
            .ok_or_else(|| Fault::new("a log without an entry"))?;
        let before = place_of(newest);

        account.passes(Span::hours(2))?;
        group.passes(Span::hours(2));
        let restored = group.comes_back(&copy)?;
        Ok(Fire {
            account,
            people,
            group,
            copy,
            restored,
            phone,
            laptop,
            before,
        })
    }
}

/// Everybody who goes on with this account has read the restore and the log of the copy. It returns the entries that burnt.
fn reads_the_restore(
    account: &mut Account,
    group: &mut Group,
    copy: &Backup,
    restored: &Restored,
) -> Result<Vec<RawEntry>, Fault> {
    let lost = account.is_set_back(copy.entries, |state| {
        let restore = restored
            .believed()
            .map_err(Fault::at("the record of the restore"))?;
        state
            .raise_floor(&restore)
            .map_err(Fault::at("a log goes on after the restore"))
    })?;
    group.goes_on_with(account);
    Ok(lost.into_iter().map(|(entry, _)| entry).collect())
}

/// What the servers signed is not what these tests are about.
struct SignedByTheServers;

impl HeadVerifier for SignedByTheServers {
    fn verify_head(&self, _: &SignedHead) -> Result<(), VerifyError> {
        Ok(())
    }
}

/// The new storage has to let the right ones in. Without this test the others would be green for a storage that says no to everybody.
#[test]
fn a_device_that_stayed_comes_in_after_the_fire() -> Result<(), Fault> {
    let fire = Fire::of(5_001)?;
    fire.group
        .everybody_opens("three o'clock, the laptop", &fire.laptop)
}

/// Both devices still have the credential that they got in the morning. Its time is not over, and the place that it names is in the copy. But
/// it was given out before the restore, so it says nothing about who is in the team now. The laptop gets a new one, the phone does not.
#[test]
fn a_credential_from_before_the_fire_counts_no_more() -> Result<(), Fault> {
    let fire = Fire::of(5_002)?;
    let (first, _) = fire
        .account
        .log()
        .first()
        .ok_or_else(|| Fault::new("a log without an entry"))?;
    let given_out_at = [
        ("the last entry before the fire", fire.before),
        ("the last entry of the copy", fire.copy.end),
        ("the first entry of all", place_of(first)),
    ];
    for (what, place) in given_out_at {
        fire.group.nobody_takes(what, &fire.phone, place)?;
        fire.group.nobody_takes(what, &fire.laptop, place)?;
    }
    Ok(())
}

/// The copy says that the phone is one of Anna's devices, and only her laptop knows better. It may be asleep until Monday. Until then the
/// phone gets no new credential, and without one it reads and writes nothing in her name.
///
/// So the new storage knows from somewhere else than from the copy who was thrown out since: from a list beside the copies, which it reads
/// before it answers anybody. An account that was erased after the copy stands in the same list.
#[test]
fn the_phone_stays_out_while_the_laptop_sleeps() -> Result<(), Fault> {
    let mut fire = Fire::of(5_003)?;
    fire.group
        .doors_are_shut("three o'clock, the phone asks first", &fire.phone)?;
    fire.group.regular_work()?;
    fire.group.passes(Span::days(3));
    fire.group.regular_work()?;
    fire.group
        .doors_are_shut("Monday, and the laptop still sleeps", &fire.phone)
}

/// The laptop wakes up. It sees that the storage was set back, checks that the operator signed it, and finds out which of its entries burnt.
#[test]
fn the_laptop_hears_that_its_order_is_gone() -> Result<(), Fault> {
    let fire = Fire::of(5_004)?;
    let chain = ChainId::team_log(fire.account.number());
    let mut pin = HeadPin::new();
    let newest = SignedHead {
        head: Head {
            chain,
            seq: fire.before.seq,
            hash: fire.before.hash,
        },
        epoch: RestoreEpoch::ZERO,
        signed_at: fire.account.now(),
        signer: Hash48::from_bytes([1; 48]),
        sig: vec![1],
    };
    check(
        "the laptop had read the log up to its own order",
        matches!(pin.offer(newest, &SignedByTheServers), PinVerdict::Advanced),
    )?;

    let (restore, set_back) = reanchor(&mut pin, &fire.restored.notice, &fire.restored.trust())
        .map_err(Fault::at("the laptop follows the restore"))?;
    let mut known = Restores::new();
    known
        .add(restore)
        .map_err(Fault::at("the laptop keeps the restore"))?;
    let from = fire
        .copy
        .end
        .seq
        .next()
        .ok_or_else(|| Fault::new("the log is full"))?;
    let burnt = Resend::Range(ResendRange {
        chain,
        from,
        through: fire.before.seq,
    });
    let sends_again = set_back.resend(&known);
    if sends_again == [burnt] {
        Ok(())
    } else {
        Err(Fault(format!(
            "the laptop has to send {burnt:?} again, and it believes {sends_again:?}"
        )))
    }
}

/// It signs the two orders again, for the history after the restore, and the servers take them.
#[test]
fn the_laptop_throws_the_phone_out_again() -> Result<(), Fault> {
    let mut fire = Fire::of(5_005)?;
    let burnt = reads_the_restore(
        &mut fire.account,
        &mut fire.group,
        &fire.copy,
        &fire.restored,
    )?;
    let [_, key] = burnt.as_slice() else {
        return Err(Fault(format!("{} entries burnt, and not 2", burnt.len())));
    };
    // The same key as before the fire. What the laptop has written since one o'clock is locked with it.
    throws_the_phone_out(&mut fire.account, &fire.people, key.op.clone())?;
    fire.group.hears(&fire.account)?;
    fire.group.is_out("the phone", &fire.phone)?;
    fire.group.everybody_opens("the laptop", &fire.laptop)?;

    fire.group.starts_again(1)?;
    fire.group.starts_again(2)?;
    fire.group.starts_again(3)?;
    fire.group.regular_work()?;
    fire.group
        .is_out("the phone, after a start of all servers", &fire.phone)?;
    fire.group
        .nobody_takes("the last entry of the copy", &fire.phone, fire.copy.end)
}

// ---- a device that had not come in yet ----

/// Anna's laptop is broken, and at ten the paper with her code lets a new one in. The copy is of noon, and at three all servers burn down. The
/// new laptop has waited for five hours by then. It gets its key when the 48 hours are over: not earlier, and not later either.
#[test]
fn a_restore_changes_no_wait() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::OneOfTwoOwners, Has::OnlyALaptop, 5_010)?;
    let mut group = Group::of(3, &account)?;
    let laptop = Device::draw(people.anna.id, account.dice())?;
    let paper = people.anna.paper.typed()?;
    account.takes("the paper", Draft::new(&paper, add(&laptop)))?;
    group.hears(&account)?;
    let laptop = Asks::of(account.number(), &laptop, account.dice())?;
    let ends = group.waits_until(&laptop)?;
    group.passes(Span::hours(2));
    let copy = group.backup()?;
    group.passes(Span::hours(3));
    group.comes_back(&copy)?;

    check(
        "it waits as long as before",
        group.waits_until(&laptop)? == ends,
    )?;
    group.nobody_opens("three o'clock", &laptop)?;
    group.regular_work()?;
    group.nobody_opens("the first regular work", &laptop)?;
    let left = ends
        .elapsed_since(group.now())
        .and_then(|left| left.checked_sub(Span::secs(1)))
        .ok_or_else(|| Fault::new("the wait is over already"))?;
    group.passes(left);
    group.regular_work()?;
    group.nobody_opens("one second is left", &laptop)?;
    group.passes(Span::secs(1));
    group.regular_work()?;
    group.everybody_opens("the wait is over", &laptop)
}

/// A thief has the paper with Anna's code. At ten his laptop begins to wait, and at one Bob stops it. The copy is of noon.
struct Stopped {
    account: Account,
    people: People,
    group: Group,
    copy: Backup,
    restored: Restored,
    thief: Asks,
    /// When the laptop would have come in.
    ends: LeaderTime,
    /// What Bob signed at one o'clock.
    stop: Op,
}

impl Stopped {
    fn of(number: u64) -> Result<Stopped, Fault> {
        let (mut account, people) = team(AnnaIs::OneOfTwoOwners, Has::OnlyALaptop, number)?;
        let mut group = Group::of(3, &account)?;
        let laptop = Device::draw(people.anna.id, account.dice())?;
        let paper = people.anna.paper.typed()?;
        let waits = account.takes("the paper", Draft::new(&paper, add(&laptop)))?;
        group.hears(&account)?;
        let thief = Asks::of(account.number(), &laptop, account.dice())?;
        let ends = group.waits_until(&thief)?;

        account.passes(Span::hours(2))?;
        group.passes(Span::hours(2));
        let copy = group.backup()?;

        account.passes(Span::hours(1))?;
        group.passes(Span::hours(1));
        let bob = people.other(0)?;
        let no = Draft::new(&bob.device, waits.stop()).seen_by(&bob.passkey);
        account.takes("Bob says no", no)?;
        group.hears(&account)?;
        group.is_out("one o'clock", &thief)?;

        account.passes(Span::hours(2))?;
        group.passes(Span::hours(2));
        let restored = group.comes_back(&copy)?;
        Ok(Stopped {
            stop: waits.stop(),
            account,
            people,
            group,
            copy,
            restored,
            thief,
            ends,
        })
    }
}

/// The word of Bob burnt, and in the copy the laptop still waits. Bob is on a journey and sends nothing again. The laptop stays out all the
/// same, also when the 48 hours are over.
#[test]
fn a_laptop_that_was_stopped_waits_no_second_time() -> Result<(), Fault> {
    let mut story = Stopped::of(5_011)?;
    story.group.is_out("three o'clock", &story.thief)?;
    story.group.regular_work()?;
    story.group.is_out("the first regular work", &story.thief)?;
    let left = story
        .ends
        .elapsed_since(story.group.now())
        .ok_or_else(|| Fault::new("the wait is over already"))?;
    story.group.passes(left);
    story.group.regular_work()?;
    story.group.is_out("48 hours", &story.thief)?;
    story.group.passes(Span::days(3));
    story.group.regular_work()?;
    story.group.is_out("three days later", &story.thief)
}

/// Bob's laptop finds out that his order burnt, and signs it again. He does not have to remember it.
#[test]
fn a_no_counts_again_when_it_is_sent_again() -> Result<(), Fault> {
    let mut story = Stopped::of(5_012)?;
    let burnt = reads_the_restore(
        &mut story.account,
        &mut story.group,
        &story.copy,
        &story.restored,
    )?;
    check(
        "it is the only entry that burnt",
        burnt.len() == 1 && burnt.iter().all(|entry| entry.op == story.stop),
    )?;
    let bob = story.people.other(0)?;
    let no = Draft::new(&bob.device, story.stop.clone()).seen_by(&bob.passkey);
    story.account.takes("Bob says no again", no)?;
    story.group.hears(&story.account)?;
    story.group.is_out("Bob said no again", &story.thief)?;
    story.group.passes(Span::days(3));
    story.group.regular_work()?;
    story.group.is_out("three days later", &story.thief)
}
