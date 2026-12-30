//! Who may set a device back to an older state. One key may, and only for a restore that is news.
//!
//! A device has read the team log of its account up to entry 10. The servers show entry 6. Each test hands it a
//! record that excuses this, and only one of them is worth something.

use azlin_chain::{
    reanchor, ChainId, Head, HeadPin, HeadVerifier, PinVerdict, RestoreNotice, RestoreRefusal,
    RestoreSig, RestoreSigner, RowName, SignedHead, StrictTrust,
};
use azlin_cluster_map::keys::{KeyRow, MapKey, Use, Uses};
use azlin_escalate_e2::people::{Dice, HasKey as _, Service};
use azlin_escalate_e34::operator::{head, name_of, restore, signed_by, ByTrust, Operator};
use azlin_escalate_e34::{check, Fault};
use azlin_seams::{AccountId, Hash48, RestoreEpoch, Stamp, VerifyError};

/// The heads are not what these tests are about: each of them was signed by the servers.
struct SignedByTheServers;

impl HeadVerifier for SignedByTheServers {
    fn verify_head(&self, _: &SignedHead) -> Result<(), VerifyError> {
        Ok(())
    }
}

const FRIDAY: u64 = 1_800_000_000;
const EPOCH_ONE: i64 = 1_700_000_000;

fn log() -> ChainId {
    ChainId::team_log(AccountId::from_bytes([7; 16]))
}

fn from_the_servers(end: Head, restores: u64, at: u64) -> SignedHead {
    SignedHead {
        head: end,
        epoch: RestoreEpoch::new(restores),
        signed_at: Stamp::from_secs(at),
        signer: Hash48::from_bytes([1; 48]),
        sig: vec![1],
    }
}

/// A device that has read up to entry 10.
fn device() -> Result<HeadPin, Fault> {
    let mut pin = HeadPin::new();
    let ten = from_the_servers(head(log(), 10, "first"), 0, FRIDAY);
    match pin.offer(ten, &SignedByTheServers) {
        PinVerdict::Advanced => Ok(pin),
        other => Err(Fault(format!("a new device takes no head: {other:?}"))),
    }
}

/// The servers show entry 6, and the device says no to it.
fn refuses_the_old_state(pin: &mut HeadPin) -> Result<(), Fault> {
    let six = from_the_servers(head(log(), 6, "first"), 0, FRIDAY + 60);
    let verdict = pin.offer(six, &SignedByTheServers);
    check(
        "the device refuses the older state",
        matches!(verdict, PinVerdict::RefusedOlder { .. }),
    )
}

/// The restore number 1: back to entry 6.
fn back_to_six() -> Result<RestoreNotice, Fault> {
    let friday = Stamp::from_secs(FRIDAY + 3_600);
    restore(1, friday, 0, &[head(log(), 6, "first")])
}

/// Hands the device a notice and expects this refusal. Its memory stays as it was.
fn is_refused(
    what: &str,
    rows: &[KeyRow],
    operator: &Operator,
    notice: &RestoreNotice,
    because: RestoreRefusal,
) -> Result<(), Fault> {
    let mut pin = device()?;
    let trust = ByTrust(operator.trust(rows));
    match reanchor(&mut pin, notice, &StrictTrust::new(&trust)) {
        Err(why) if why == because => {}
        Err(why) => return Err(Fault(format!("{what}: refused for another reason: {why}"))),
        Ok(_) => return Err(Fault(format!("{what}: the device goes back"))),
    }
    check(what, pin.restore_epoch() == RestoreEpoch::ZERO)?;
    refuses_the_old_state(&mut pin)
}

#[test]
fn the_map_key_sets_a_device_back() -> Result<(), Fault> {
    let operator = Operator::new(1, "eu1")?;
    let key = operator.map_key(1, 1)?;
    let row = operator.vouches(&key, Uses::ALL, 0, EPOCH_ONE)?;
    let mut pin = device()?;
    refuses_the_old_state(&mut pin)?;
    let trust = ByTrust(operator.trust(&[row]));
    let notice = signed_by(back_to_six()?, &key)?;
    reanchor(&mut pin, &notice, &StrictTrust::new(&trust))
        .map_err(Fault::at("a restore with the right signature"))?;
    check(
        "it stands at 6",
        pin.head(&log()) == Some(head(log(), 6, "first")),
    )?;
    check(
        "and knows the restore",
        pin.restore_epoch() == RestoreEpoch::new(1),
    )?;

    // What the servers had signed before the fire brings nobody forward again.
    let eleven = from_the_servers(head(log(), 11, "first"), 0, FRIDAY + 30);
    check(
        "a head from before the restore is refused",
        matches!(
            pin.offer(eleven, &SignedByTheServers),
            PinVerdict::Refused(_)
        ),
    )
}

/// The servers have a key of their own, and whoever has broken into them has it too.
#[test]
fn the_servers_alone_set_nobody_back() -> Result<(), Fault> {
    let operator = Operator::new(1, "eu1")?;
    let key = operator.map_key(1, 1)?;
    let rows = [operator.vouches(&key, Uses::ALL, 0, EPOCH_ONE)?];
    let mut dice = Dice::new(41);
    let group = Service::draw(&mut dice)?;
    let notice = back_to_six()?;
    let bytes = notice.record.signed_bytes();
    let sig = group.sign(&bytes, &mut dice)?;
    let own_name = Hash48::from_bytes(*group.public.id().as_bytes());

    let with = |signatures: Vec<RestoreSig>| {
        let mut notice = notice.clone();
        notice.record.signatures = signatures;
        notice
    };
    let as_group = RestoreSig {
        by: RestoreSigner::Group,
        key: own_name,
        sig: sig.clone(),
    };
    let as_map_key = RestoreSig {
        by: RestoreSigner::MapKey,
        key: own_name,
        sig: sig.clone(),
    };
    let under_its_name = RestoreSig {
        by: RestoreSigner::MapKey,
        key: name_of(&key),
        sig,
    };
    let no_map_key = RestoreRefusal::MapKeySignatureMissing;
    let bad_key = RestoreRefusal::BadSignature(VerifyError::BadKey);
    let bad_signature = RestoreRefusal::BadSignature(VerifyError::BadSignature);
    let cases = [
        ("nobody signed", with(Vec::new()), RestoreRefusal::Unsigned),
        (
            "the servers signed",
            with(vec![as_group.clone()]),
            no_map_key,
        ),
        ("twice", with(vec![as_group.clone(), as_group]), no_map_key),
        (
            "they call themselves the map key",
            with(vec![as_map_key]),
            bad_key,
        ),
        (
            "and take its name",
            with(vec![under_its_name]),
            bad_signature,
        ),
    ];
    for (what, notice, because) in cases {
        is_refused(what, &rows, &operator, &notice, because)?;
    }
    Ok(())
}

/// Keys that are map keys, and not the one that counts here and now.
#[test]
fn every_other_key_of_an_operator_is_refused() -> Result<(), Fault> {
    let operator = Operator::new(1, "eu1")?;
    let (first, second) = (operator.map_key(1, 1)?, operator.map_key(2, 1)?);
    let prices = operator.map_key(2, 9)?;
    let never_named = operator.map_key(2, 8)?;
    let other_cluster = Operator::new(1, "us1")?;
    let other_operator = Operator::new(2, "eu1")?;
    let foreign = [
        ("the key of his other cluster", &other_cluster),
        ("the key of another operator", &other_operator),
    ];
    let first_row = operator.vouches(&first, Uses::ALL, 0, EPOCH_ONE)?;
    // Generation 2 ends generation 1, a week later.
    let second_row = operator.vouches(&second, Uses::ALL, 2, EPOCH_ONE + 604_800)?;
    // And here it does not say so. Then the first one ends a day later by itself.
    let mild_row = operator.vouches(&second, Uses::ALL, 0, EPOCH_ONE + 604_800)?;
    let price_row = operator.vouches(&prices, Uses::of(&[Use::Prices]), 0, EPOCH_ONE)?;

    let notice = back_to_six()?;
    let bad_key = RestoreRefusal::BadSignature(VerifyError::BadKey);
    let by = |key: &MapKey| signed_by(notice.clone(), key);
    for (what, rows, key) in [
        (
            "a key that was replaced",
            vec![first_row.clone(), second_row.clone()],
            &first,
        ),
        (
            "a key with a successor",
            vec![first_row.clone(), mild_row],
            &first,
        ),
        ("a key for prices", vec![price_row], &prices),
        (
            "a key that the root never named",
            vec![first_row.clone()],
            &never_named,
        ),
    ] {
        is_refused(what, &rows, &operator, &by(key)?, bad_key)?;
    }
    for (what, elsewhere) in foreign {
        let key = elsewhere.map_key(1, 1)?;
        let row = elsewhere.vouches(&key, Uses::ALL, 0, EPOCH_ONE)?;
        let rows = [first_row.clone(), row];
        is_refused(what, &rows, &operator, &by(&key)?, bad_key)?;
    }
    // The good one, for something else: the word that the servers pass over an entry.
    let bytes = notice.record.signed_bytes();
    let mut other_word = by(&first)?;
    for sig in &mut other_word.record.signatures {
        sig.sig = first
            .sign_skip(&bytes)
            .map_err(Fault::at("a signature for something else"))?;
    }
    let bad_signature = RestoreRefusal::BadSignature(VerifyError::BadSignature);
    let what = "the right key for something else";
    is_refused(what, &[first_row], &operator, &other_word, bad_signature)
}

/// Every field of the record is signed. A server that changes one of them has the signature of another record.
#[test]
fn a_changed_record_is_refused() -> Result<(), Fault> {
    let operator = Operator::new(1, "eu1")?;
    let key = operator.map_key(1, 1)?;
    let rows = [operator.vouches(&key, Uses::ALL, 0, EPOCH_ONE)?];
    let good = signed_by(back_to_six()?, &key)?;
    let to_three = signed_by(
        restore(
            1,
            Stamp::from_secs(FRIDAY + 3_600),
            0,
            &[head(log(), 3, "first")],
        )?,
        &key,
    )?;
    let bad_signature = RestoreRefusal::BadSignature(VerifyError::BadSignature);

    let mut number = good.clone();
    number.record.epoch = RestoreEpoch::new(2);
    let mut time = good.clone();
    time.record.at = Stamp::from_secs(FRIDAY + 7_200);
    let mut root = good.clone();
    root.record.root = to_three.record.root;
    for (what, notice) in [
        ("the number", number),
        ("the time", time),
        ("the root", root),
    ] {
        is_refused(what, &rows, &operator, &notice, bad_signature)?;
    }
    // The signed record is the true one, and the row beside it is another one: back to 3 and not to 6.
    let mut row = good;
    row.rows = to_three.rows;
    let not_there = RestoreRefusal::NotInTheRecord(RowName::Chain(log()));
    is_refused("the row", &rows, &operator, &row, not_there)
}

/// An old record is a true one, and it is no news. *Example:* the storage was set back twice, in March and in June.
/// In August somebody shows the record of March again, so that everybody forgets June.
#[test]
fn an_old_record_sets_nobody_back_a_second_time() -> Result<(), Fault> {
    let operator = Operator::new(1, "eu1")?;
    let key = operator.map_key(1, 1)?;
    let trust = ByTrust(operator.trust(&[operator.vouches(&key, Uses::ALL, 0, EPOCH_ONE)?]));
    let trust = StrictTrust::new(&trust);
    let march = signed_by(back_to_six()?, &key)?;
    let june = Stamp::from_secs(FRIDAY + 90 * 86_400);
    let june = signed_by(restore(2, june, 1, &[head(log(), 8, "second")])?, &key)?;

    let mut pin = device()?;
    reanchor(&mut pin, &march, &trust).map_err(Fault::at("the restore of March"))?;
    let nine = from_the_servers(head(log(), 9, "second"), 1, FRIDAY + 86_400);
    check(
        "the device goes on after March",
        pin.offer(nine, &SignedByTheServers) == PinVerdict::Advanced,
    )?;
    let again = reanchor(&mut pin, &march, &trust);
    check(
        "March a second time is no news",
        matches!(again, Err(RestoreRefusal::Replayed { .. })),
    )?;
    check(
        "it stays at 9",
        pin.head(&log()) == Some(head(log(), 9, "second")),
    )?;

    reanchor(&mut pin, &june, &trust).map_err(Fault::at("the restore of June"))?;
    for (what, old) in [("March after June", &march), ("June a second time", &june)] {
        let answer = reanchor(&mut pin, old, &trust);
        check(what, matches!(answer, Err(RestoreRefusal::Replayed { .. })))?;
        check(what, pin.head(&log()) == Some(head(log(), 8, "second")))?;
    }

    // Another record with the number of June, and the right signature. Two of them are one too many: somebody
    // has the key, or the operator has made a mistake. The device believes the one that it knows.
    let twin = Stamp::from_secs(FRIDAY + 91 * 86_400);
    let twin = signed_by(restore(2, twin, 1, &[head(log(), 7, "second")])?, &key)?;
    check(
        "a second June",
        reanchor(&mut pin, &twin, &trust).err()
            == Some(RestoreRefusal::AnotherOne(RestoreEpoch::new(2))),
    )
}

/// A record that comes late does not take back what the device has read since. *Example:* the servers have sent
/// the heads of the new history first, and the record of the restore an hour later.
#[test]
fn a_record_older_than_the_newest_head_of_the_device() -> Result<(), Fault> {
    let operator = Operator::new(1, "eu1")?;
    let key = operator.map_key(1, 1)?;
    let trust = ByTrust(operator.trust(&[operator.vouches(&key, Uses::ALL, 0, EPOCH_ONE)?]));
    let mut pin = device()?;
    let later = from_the_servers(head(log(), 12, "second"), 1, FRIDAY + 86_400);
    check(
        "a head of the new history",
        pin.offer(later, &SignedByTheServers) == PinVerdict::Advanced,
    )?;
    let notice = signed_by(back_to_six()?, &key)?;
    let (_, set) = reanchor(&mut pin, &notice, &StrictTrust::new(&trust))
        .map_err(Fault::at("a late record"))?;
    check(
        "it moves back no list",
        set.moved.is_empty() && set.kept.len() == 1,
    )?;
    check(
        "it stays at 12",
        pin.head(&log()) == Some(head(log(), 12, "second")),
    )
}

/// A record covers the lists that it names. A server that leaves a row out wins nothing by it.
#[test]
fn a_list_without_a_row_goes_nowhere() -> Result<(), Fault> {
    let operator = Operator::new(1, "eu1")?;
    let key = operator.map_key(1, 1)?;
    let trust = ByTrust(operator.trust(&[operator.vouches(&key, Uses::ALL, 0, EPOCH_ONE)?]));
    let other = ChainId::team_log(AccountId::from_bytes([8; 16]));
    let friday = Stamp::from_secs(FRIDAY + 3_600);
    let both = [head(log(), 6, "first"), head(other, 2, "first")];
    let mut notice = signed_by(restore(1, friday, 0, &both)?, &key)?;
    notice
        .rows
        .retain(|shown| shown.row.name() == RowName::Chain(other));

    let mut pin = device()?;
    reanchor(&mut pin, &notice, &StrictTrust::new(&trust))
        .map_err(Fault::at("a record with one row less"))?;
    check(
        "the log stays at 10",
        pin.head(&log()) == Some(head(log(), 10, "first")),
    )
}
