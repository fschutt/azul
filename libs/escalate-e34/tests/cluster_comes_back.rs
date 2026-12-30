//! A whole storage comes back to its owner, and to nobody else.
//!
//! The servers burnt down, and the operator's computer with them. It held the map key. What is left is a sheet of
//! paper with the root key, and a copy of the data in another place. The operator makes the next map key, the root key
//! vouches for it, and with it he signs that the storage was set back to the copy. Somebody has the old computer, and
//! with it the old map key. He tries the same.

use azlin_chain::{
    reanchor, ChainId, Head, HeadPin, HeadVerifier, PinVerdict, RestoreNotice, RestoreRefusal,
    SignedHead, StrictTrust,
};
use azlin_cluster_map::keys::{key_trust, KeyRow, MapKey, MapTrust, Uses};
use azlin_escalate_e34::operator::{head, restore, signed_by, ByTrust, Operator};
use azlin_escalate_e34::{check, Fault};
use azlin_seams::{AccountId, Hash48, RestoreEpoch, Stamp, VerifyError};

const DAY: u64 = 86_400;
const FIRE: u64 = 1_800_000_000;

struct SignedByTheServers;

impl HeadVerifier for SignedByTheServers {
    fn verify_head(&self, _: &SignedHead) -> Result<(), VerifyError> {
        Ok(())
    }
}

fn log() -> ChainId {
    ChainId::team_log(AccountId::from_bytes([5; 16]))
}

/// A device of somebody who stores here: what it has read, and the rows of the map keys that it keeps.
struct Reader {
    pin: HeadPin,
    rows: Vec<KeyRow>,
}

impl Reader {
    /// It has read its log up to entry 40, and it knows the first map key.
    fn before_the_fire(first: &KeyRow) -> Result<Reader, Fault> {
        let mut pin = HeadPin::new();
        let forty = SignedHead {
            head: head(log(), 40, "before"),
            epoch: RestoreEpoch::ZERO,
            signed_at: Stamp::from_secs(FIRE - 60),
            signer: Hash48::from_bytes([1; 48]),
            sig: vec![1],
        };
        check(
            "a new device takes the head",
            pin.offer(forty, &SignedByTheServers) == PinVerdict::Advanced,
        )?;
        Ok(Reader {
            pin,
            rows: vec![first.clone()],
        })
    }

    /// Reads the rows that a server shows. What it has read before stays in front.
    fn reads(&mut self, operator: &Operator, offered: &[KeyRow]) -> MapTrust {
        let trust = key_trust(Some(operator.issuer()), &self.rows, offered);
        self.rows = trust.rows().to_vec();
        trust
    }

    fn goes_back(
        &mut self,
        operator: &Operator,
        offered: &[KeyRow],
        notice: &RestoreNotice,
    ) -> Result<(), RestoreRefusal> {
        let trust = ByTrust(self.reads(operator, offered));
        reanchor(&mut self.pin, notice, &StrictTrust::new(&trust)).map(|_| ())
    }

    fn stands_at(&self) -> Option<Head> {
        self.pin.head(&log())
    }
}

/// The operator before and after the fire.
struct Story {
    operator: Operator,
    old_key: MapKey,
    old_row: KeyRow,
    new_key: MapKey,
    new_row: KeyRow,
}

fn story() -> Result<Story, Fault> {
    let operator = Operator::new(3, "eu1")?;
    let old_key = operator.map_key(1, 1)?;
    let old_row = operator.vouches(&old_key, Uses::ALL, 0, 1_700_000_000)?;
    // The sheet of paper has the root key, and the root key is all that it takes.
    let from_paper = Operator::new(3, "eu1")?;
    check(
        "the paper gives the same root key",
        from_paper.issuer() == operator.issuer(),
    )?;
    let new_key = from_paper.map_key(2, 1)?;
    let from = i64::try_from(FIRE + DAY).map_err(Fault::at("a time"))?;
    // The old key is somewhere, so the root's word ends it at once, without the day in which both count.
    let new_row = from_paper.vouches(&new_key, Uses::ALL, 2, from)?;
    Ok(Story {
        operator,
        old_key,
        old_row,
        new_key,
        new_row,
    })
}

#[test]
fn the_operator_brings_the_storage_back_with_his_paper() -> Result<(), Fault> {
    let Story {
        operator,
        old_row,
        new_key,
        new_row,
        ..
    } = story()?;
    let mut anna = Reader::before_the_fire(&old_row)?;
    let copy = [head(log(), 31, "before")];
    let notice = restore(1, Stamp::from_secs(FIRE + DAY), 0, &copy)?;
    let notice = signed_by(notice, &new_key)?;

    // She has not read the row of the new key yet, so she says no, and her program asks for the newest rows.
    let first_try = anna.goes_back(&operator, &[], &notice);
    check(
        "a key that she does not know",
        matches!(
            first_try,
            Err(RestoreRefusal::BadSignature(VerifyError::BadKey))
        ),
    )?;
    check(
        "she stays",
        anna.stands_at() == Some(head(log(), 40, "before")),
    )?;
    anna.goes_back(&operator, &[new_row], &notice)
        .map_err(Fault::at("the operator's restore"))?;
    check(
        "she goes back",
        anna.stands_at() == Some(head(log(), 31, "before")),
    )
}

/// He has the old map key and all of the new servers. Three weeks after the fire he would like everybody to forget what
/// was written since, for example that somebody was taken out of the account.
#[test]
fn the_thief_of_the_old_key_brings_nothing_back() -> Result<(), Fault> {
    let Story {
        operator,
        old_key,
        old_row,
        new_key,
        new_row,
    } = story()?;
    let mut anna = Reader::before_the_fire(&old_row)?;
    let fire = Stamp::from_secs(FIRE + DAY);
    let after_the_fire = signed_by(restore(1, fire, 0, &[head(log(), 31, "before")])?, &new_key)?;
    anna.goes_back(&operator, &[new_row.clone()], &after_the_fire)
        .map_err(Fault::at("the operator's restore"))?;

    let later = Stamp::from_secs(FIRE + 21 * DAY);
    let his = restore(2, later, 1, &[head(log(), 20, "before")])?;
    let his = signed_by(his, &old_key)?;
    // He shows both rows, or only the old one, or none. What she has read before stays.
    let shown: [&[KeyRow]; 3] = [
        &[old_row.clone(), new_row.clone()],
        std::slice::from_ref(&old_row),
        &[],
    ];
    for rows in shown {
        let answer = anna.goes_back(&operator, rows, &his);
        check(
            "the old key sets nobody back",
            matches!(
                answer,
                Err(RestoreRefusal::BadSignature(VerifyError::BadKey))
            ),
        )?;
        check(
            "she stays where the operator put her",
            anna.stands_at() == Some(head(log(), 31, "before")),
        )?;
    }

    // He makes a key of his own with the number 2, or with the number 3, and the old key signs for it. Only the
    // root key can vouch.
    let thief = Operator::new(9, "eu1")?;
    for gen in [2, 3] {
        let key = thief.map_key(gen, 1)?;
        let row = thief.vouches(&key, Uses::ALL, gen, 1_700_000_000)?;
        let notice = restore(2, later, 1, &[head(log(), 20, "before")])?;
        let notice = signed_by(notice, &key)?;
        let answer = anna.goes_back(&operator, &[row], &notice);
        check(
            "a key that the root never named",
            matches!(
                answer,
                Err(RestoreRefusal::BadSignature(VerifyError::BadKey))
            ),
        )?;
    }
    check(
        "she keeps the two rows of the operator and no others",
        anna.rows == [old_row, new_row],
    )
}

/// The operator is not above the rules either: his own old record does not come back, and he cannot give a number
/// twice.
#[test]
fn the_operator_uses_a_number_once() -> Result<(), Fault> {
    let Story {
        operator,
        old_row,
        new_key,
        new_row,
        ..
    } = story()?;
    let mut anna = Reader::before_the_fire(&old_row)?;
    let day = |days: u64| Stamp::from_secs(FIRE + days * DAY);
    let first = signed_by(
        restore(1, day(1), 0, &[head(log(), 31, "before")])?,
        &new_key,
    )?;
    let better = signed_by(
        restore(2, day(2), 0, &[head(log(), 38, "before")])?,
        &new_key,
    )?;
    let same_number = signed_by(
        restore(2, day(3), 0, &[head(log(), 39, "before")])?,
        &new_key,
    )?;
    anna.goes_back(&operator, &[new_row], &first)
        .map_err(Fault::at("the first copy"))?;
    // A better copy was found. It ends later, and it comes with a number of its own.
    anna.goes_back(&operator, &[], &better)
        .map_err(Fault::at("the better copy"))?;
    check(
        "she has the better one",
        anna.stands_at() == Some(head(log(), 38, "before")),
    )?;
    check(
        "two records with one number",
        anna.goes_back(&operator, &[], &same_number)
            == Err(RestoreRefusal::AnotherOne(RestoreEpoch::new(2))),
    )?;
    check(
        "the first one again",
        matches!(
            anna.goes_back(&operator, &[], &first),
            Err(RestoreRefusal::Replayed { .. })
        ),
    )?;
    check(
        "she stays",
        anna.stands_at() == Some(head(log(), 38, "before")),
    )
}
