//! What a server can do that somebody has broken into, while an account is on its way back to its owner.
//!
//! It has every entry and no key of a person. So it can leave out, repeat, reorder, relabel and lie about the
//! time. A device that replays the log finds each of these, or it ends with another state than the one whose hash
//! the group of servers has signed.

use azlin_escalate_e2::account::{add, remove_one, verifier, Account, Draft};
use azlin_escalate_e2::order;
use azlin_escalate_e2::people::{party, Device};
use azlin_escalate_e2::world::{new_set, team, AnnaIs, Has};
use azlin_escalate_e2::{check, Fault};
use azlin_regbase::Place;
use azlin_seams::{Span, Stamp};
use azlin_teamlog::{
    entry_bytes, entry_hash, replay, DecodedEntry, EntryCodec, Op, OpName, RawEntry, Refusal,
    TeamState, TrustedKeys,
};

type Log = Vec<(RawEntry, Stamp)>;

/// Reads a whole log like a device that comes back from a long holiday.
fn read(account: &Account, log: &Log) -> Result<TeamState, (usize, Refusal)> {
    let (entries, stamps): (Vec<RawEntry>, Vec<Stamp>) = log.iter().cloned().unzip();
    replay(
        TeamState::empty(account.number()),
        &entries,
        &verifier(),
        &TrustedKeys::none().with_passkeys_of(party()),
        &EntryCodec,
        &stamps,
        account.now(),
    )
}

/// The same entry with other contents. The signatures stay as they were, because nobody here can make new ones.
fn rewritten(entry: &RawEntry, change: impl FnOnce(&mut DecodedEntry)) -> Result<RawEntry, Fault> {
    let mut decoded = DecodedEntry {
        account: entry.account,
        seq: entry.seq,
        prev: entry.prev,
        at: entry.at,
        epoch: entry.epoch,
        signer: entry.signer,
        op: entry.op.clone(),
        names: entry.names,
    };
    change(&mut decoded);
    let preimage = entry_bytes(&decoded).map_err(Fault::at("the bytes of an entry"))?;
    Ok(RawEntry {
        account: decoded.account,
        seq: decoded.seq,
        prev: decoded.prev,
        hash: entry_hash(&preimage),
        at: decoded.at,
        epoch: decoded.epoch,
        signer: decoded.signer,
        op: decoded.op,
        names: decoded.names,
        preimage,
        ..entry.clone()
    })
}

fn last(log: &Log) -> Result<(usize, &RawEntry), Fault> {
    let place = log
        .len()
        .checked_sub(1)
        .ok_or_else(|| Fault::new("an empty log"))?;
    let (entry, _) = log.last().ok_or_else(|| Fault::new("an empty log"))?;
    Ok((place, entry))
}

fn is_refused_at(
    what: &str,
    answer: Result<TeamState, (usize, Refusal)>,
    place: usize,
    because: impl Fn(&Refusal) -> bool,
) -> Result<(), Fault> {
    match answer {
        Err((found, why)) if found == place && because(&why) => Ok(()),
        Err((found, why)) => Err(Fault(format!(
            "{what}: refused at {found} and not at {place}, or for another reason: {why:?}"
        ))),
        Ok(_) => Err(Fault(format!("{what}: a device takes it"))),
    }
}

/// Bob stops the thief of the paper. The server answers "done" and leaves the entry out.
#[test]
fn a_stop_that_was_left_out() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::OneOfTwoOwners, Has::OnlyALaptop, 4001)?;
    let stolen = people.anna.paper.typed()?;
    let his = Device::draw(people.anna.id, account.dice())?;
    let sent = account.takes("the thief", Draft::new(&stolen, add(&his)))?;
    let bob = &people.other(0)?.device;
    let place = account.log().len();
    account.takes("Bob says stop", Draft::new(bob, sent.stop()))?;

    // Nothing came after it. The shorter log is a good one, and its state is another one, so Bob and Anna see it
    // as soon as they compare what the servers signed for them.
    let mut shorter = account.log().to_vec();
    shorter.truncate(place);
    let other = read(&account, &shorter).map_err(Fault::at("a log that ends earlier"))?;
    check(
        "two logs have two hashes",
        other.state_hash() != account.state().state_hash()
            && other.head() != account.state().head(),
    )?;

    // The next entry of anybody names the one before it.
    let set = new_set(&mut account, people.anna.id)?;
    account.takes("Anna goes on", Draft::new(&people.anna.device, set.order))?;
    let mut hole = account.log().to_vec();
    hole.remove(place);
    is_refused_at("the stop is gone", read(&account, &hole), place, |why| {
        matches!(why, Refusal::Chain(_))
    })
}

/// The wait is counted from the time that the servers write beside the entry. A server that writes an earlier one
/// would make the wait shorter. The device that signed wrote its own time into the signed bytes.
#[test]
fn a_time_that_was_put_back() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::Alone, Has::OnlyALaptop, 4002)?;
    let paper = people.anna.paper.typed()?;
    let new = Device::draw(people.anna.id, account.dice())?;
    let begun = account.now();
    account.takes("the paper", Draft::new(&paper, add(&new)))?;
    let (place, _) = last(&account.log().to_vec())?;
    for earlier in [order::PAPER, Span::hours(1), Span::minutes(11)] {
        let stamp = begun
            .as_secs()
            .checked_sub(earlier.as_secs())
            .map(Stamp::from_secs)
            .ok_or_else(|| Fault::new("before 1970"))?;
        let mut log = account.log().to_vec();
        if let Some((_, at)) = log.last_mut() {
            *at = stamp;
        }
        is_refused_at("an earlier time", read(&account, &log), place, |why| {
            matches!(why, Refusal::SignedAhead { .. })
        })?;
    }

    // A thief with the paper is no better off: with a clock that runs behind he signs an earlier time, and it is
    // the one of the servers that counts.
    let his = Device::draw(people.anna.id, account.dice())?;
    let last_week = begun
        .as_secs()
        .checked_sub(Span::days(7).as_secs())
        .map(Stamp::from_secs)
        .ok_or_else(|| Fault::new("before 1970"))?;
    let draft = Draft::new(&paper, add(&his)).signed_at(last_week);
    match account.send("signed last week", draft)? {
        Err(_) => {}
        Ok(sent) => {
            account.waits_until(&sent, OpName::DeviceAdd, order::PAPER)?;
        }
    }
    check("he is not in", !account.works(&his)?)
}

/// And the other way round. Two contacts work against Anna, and their laptop waits 14 days. A server that helps them
/// writes a day in two weeks beside the next entry, whoever has signed it, and the wait would be over. Whoever reads
/// the log knows the time, and does not take the entry.
#[test]
fn a_time_that_was_put_ahead() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::Alone, Has::OnlyALaptop, 4010)?;
    let anna = &people.anna;
    let contacts = anna.two_cards()?;
    let theirs = Device::draw(anna.id, account.dice())?;
    let sent = account.takes("their laptop", Draft::new(&contacts, add(&theirs)))?;
    account.waits_until(&sent, OpName::DeviceAdd, order::CONTACTS)?;
    account.passes(Span::days(1))?;
    let phone = Device::draw(anna.id, account.dice())?;
    let draft = Draft::new(&anna.device, add(&phone)).seen_by(&anna.passkey);
    account.takes("something else that Anna does", draft)?;

    let now = account.now();
    let (place, _) = last(&account.log().to_vec())?;
    let with_the_time = |ahead: Span| -> Result<Log, Fault> {
        let mut log = account.log().to_vec();
        let stamp = now
            .checked_add(ahead)
            .ok_or_else(|| Fault::new("the end of time"))?;
        if let Some((_, at)) = log.last_mut() {
            *at = stamp;
        }
        Ok(log)
    };
    for ahead in [order::CONTACTS, Span::days(400), Span::secs(601)] {
        let log = with_the_time(ahead)?;
        is_refused_at("a day in two weeks", read(&account, &log), place, |why| {
            matches!(why, Refusal::StampedAhead { .. })
        })?;
    }
    // Two honest clocks are never quite the same.
    let state = read(&account, &with_the_time(Span::minutes(10))?)
        .map_err(Fault::at("ten minutes are no lie"))?;
    let waits = state.waiting().any(|row| row.place == sent.place);
    check("their laptop still waits", waits)
}

/// Anna's paper signs for her laptop, and the server writes another laptop into the entry. Or it writes another
/// order: every one that the paper could have signed.
#[test]
fn an_entry_with_other_contents() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::OneOfTwoOwners, Has::OnlyALaptop, 4003)?;
    let paper = people.anna.paper.typed()?;
    let hers = Device::draw(people.anna.id, account.dice())?;
    let his = Device::draw(people.anna.id, account.dice())?;
    account.takes("the paper", Draft::new(&paper, add(&hers)))?;
    let log = account.log().to_vec();
    let (place, true_one) = last(&log)?;

    // The copy says one thing and the signed bytes another.
    let mut label = true_one.clone();
    label.op = add(&his);
    // Both say the same, and the signature is about something else.
    let later = true_one
        .at
        .checked_add(Span::secs(1))
        .ok_or_else(|| Fault::new("the end of time"))?;
    let forged = [
        ("another label", label),
        (
            "another laptop",
            rewritten(true_one, |entry| entry.op = add(&his))?,
        ),
        (
            "another time",
            rewritten(true_one, |entry| entry.at = later)?,
        ),
        (
            "another order",
            rewritten(true_one, |entry| {
                entry.op = Op::Stop {
                    entry: Place {
                        seq: true_one.seq,
                        hash: true_one.hash,
                        restores: true_one.epoch,
                    },
                };
            })?,
        ),
    ];
    for (what, entry) in forged {
        let mut copy = log.clone();
        if let Some((slot, _)) = copy.last_mut() {
            *slot = entry;
        }
        is_refused_at(what, read(&account, &copy), place, |why| {
            *why == Refusal::BadSignature
        })?;
    }
    read(&account, &log).map_err(Fault::at("the true log"))?;
    Ok(())
}

/// An old entry a second time. *Example:* Bob let a phone of Anna's in last year. She has thrown it out since,
/// and the server sends Bob's entry again.
#[test]
fn an_old_entry_sent_again() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::OneOfTwoOwners, Has::OnlyALaptop, 4004)?;
    let bob = people.other(0)?;
    let phone = Device::draw(people.anna.id, account.dice())?;
    let draft = Draft::new(&bob.device, add(&phone)).seen_by(&bob.passkey);
    account.takes("Bob lets a phone in", draft)?;
    let old = last(&account.log().to_vec())?.1.clone();
    let out = remove_one(phone.id);
    account.takes("Anna throws it out", Draft::new(&people.anna.device, out))?;

    let answer = account.offer("the same entry", old.clone())?;
    check(
        "it has its place already",
        matches!(answer, Err(Refusal::Chain(_))),
    )?;
    let head = account
        .state()
        .head()
        .ok_or_else(|| Fault::new("a log without a head"))?;
    let next = account
        .state()
        .tip()
        .next_seq()
        .ok_or_else(|| Fault::new("the log is full"))?;
    let moved = rewritten(&old, |entry| {
        entry.seq = next;
        entry.prev = head.hash;
    })?;
    let answer = account.offer("the same entry at a new place", moved)?;
    check(
        "Bob never signed it for this place",
        matches!(answer, Err(Refusal::BadSignature)),
    )?;
    check("the phone is out", !account.works(&phone)?)
}

/// Bob signs beside Anna's laptop, and the server puts his signature under the entry of the thief.
#[test]
fn the_signature_of_a_helper_under_another_entry() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::OneOfTwoOwners, Has::LaptopAndPhone, 4005)?;
    let bob = people.other(0)?;
    let hers = new_set(&mut account, people.anna.id)?;
    let his = new_set(&mut account, people.anna.id)?;
    let draft = Draft::new(&people.anna.device, hers.order)
        .with(&bob.device)
        .seen_by(&bob.passkey);
    let helped = account.signed(&draft)?;
    let mut thief = account.signed(&Draft::new(people.phone()?, his.order))?;
    thief.cosigs = helped.cosigs;
    let answer = account.offer("his set with Bob's signature", thief.clone())?;
    check(
        "Bob signed something else",
        matches!(answer, Err(Refusal::BadSignature)),
    )?;
    thief.cosigs = Vec::new();
    thief.passkeys = helped.passkeys;
    let answer = account.offer("his set with Bob's finger", thief)?;
    check("Bob's finger was for something else", answer.is_err())
}

/// The signatures of helpers and the answers of passkeys are not in the signed bytes: they sign those bytes. So a
/// server can leave one away, and the entry still has its hash. It gains no time by it: the order waits longer
/// or is refused. And the state is another one, so the hash that the servers signed says it.
#[test]
fn a_helper_who_was_left_away() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::OneOfTwoOwners, Has::OnlyALaptop, 4006)?;
    let bob = people.other(0)?;
    let set = new_set(&mut account, people.anna.id)?;
    let draft = Draft::new(&people.anna.device, set.order)
        .seen_by(&people.anna.passkey)
        .with(&bob.device)
        .seen_by(&bob.passkey);
    account.takes("a new paper with Bob's help", draft)?;
    let log = account.log().to_vec();
    let (place, _) = last(&log)?;
    let without: [(&str, fn(&mut RawEntry)); 3] = [
        ("Bob", |entry| entry.cosigs.clear()),
        ("the fingers", |entry| entry.passkeys.clear()),
        ("both", |entry| {
            entry.cosigs.clear();
            entry.passkeys.clear();
        }),
    ];
    for (what, take_away) in without {
        let mut copy = log.clone();
        if let Some((entry, _)) = copy.last_mut() {
            take_away(entry);
        }
        match read(&account, &copy) {
            Err((found, _)) => check(what, found == place)?,
            Ok(state) => {
                check(what, state.state_hash() != account.state().state_hash())?;
                let counts = state
                    .member(&people.anna.id)
                    .and_then(|row| row.recovery.as_ref())
                    .map(|ways| ways.number);
                check(
                    "a set without its helper does not count at once",
                    counts != account.set_that_counts(&people.anna.id),
                )?;
            }
        }
    }
    Ok(())
}

/// The server opens a second account under the number of the first one, with itself as the owner. Whoever has
/// lost all devices asks for the log by the number that is on the paper.
#[test]
fn another_first_entry_under_the_same_number() -> Result<(), Fault> {
    let (account, _) = team(AnnaIs::Alone, Has::OnlyALaptop, 4007)?;
    let (stranger, _) = team(AnnaIs::Alone, Has::OnlyALaptop, 4008)?;
    let foreign = stranger.log().to_vec();
    is_refused_at(
        "the log of another account",
        read(&account, &foreign),
        0,
        |_| true,
    )?;
    let renamed = foreign
        .iter()
        .map(|(entry, at)| {
            let number = account.number();
            Ok((rewritten(entry, |entry| entry.account = number)?, *at))
        })
        .collect::<Result<Log, Fault>>()?;
    is_refused_at(
        "with the number of this one",
        read(&account, &renamed),
        0,
        |_| true,
    )
}

/// After a restore the entries carry a higher number. A server cannot say by itself that there was one.
#[test]
fn a_restore_that_nobody_announced() -> Result<(), Fault> {
    let (mut account, people) = team(AnnaIs::Alone, Has::OnlyALaptop, 4009)?;
    let paper = people.anna.paper.typed()?;
    let new = Device::draw(people.anna.id, account.dice())?;
    let true_one = account.signed(&Draft::new(&paper, add(&new)))?;
    let later = account
        .state()
        .tip()
        .epoch()
        .next()
        .ok_or_else(|| Fault::new("the last number"))?;
    let decoded = DecodedEntry {
        account: true_one.account,
        seq: true_one.seq,
        prev: true_one.prev,
        at: true_one.at,
        epoch: later,
        signer: true_one.signer,
        op: true_one.op.clone(),
        names: true_one.names,
    };
    let entry = account.sign_as(&decoded, &Draft::new(&paper, add(&new)))?;
    let answer = account.offer("an entry of another epoch", entry)?;
    check(
        "no restore was announced",
        matches!(answer, Err(Refusal::EpochNotAnnounced { .. })),
    )
}
