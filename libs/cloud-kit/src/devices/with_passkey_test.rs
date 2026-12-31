//! Which orders ask for a passkey, what the window says beside the question, and what an answer that was not taken means. The team log is a real one,
//! signed with real keys.

use std::{collections::BTreeSet, time::Instant};

use azlin_client::{
    enroll::{
        delete_account, DeviceNote, NewAccount, NewDevice, NewPasskeyAnswer, NewPasskeyQuestion,
        Passkey, SeenCode,
    },
    new_keys::names::{EntryNames, Name},
};
use azlin_keys::strong::recovery::WayForm;
use azlin_regbase::PasskeyId;
use azlin_seams::AccountKind;
use azlin_teamlog::{PasskeyParty, TrustedKeys};
use azlin_wire::verbs::{TeamChange, TeamRow};
use azul_crypto::compat::{base64url_nopad, sha256, Es256Key};

use super::*;

const DAY: u64 = 86_400;
const A_PASSKEY: [u8; 2] = [0x70, 1];

fn at(second: u64) -> Stamp {
    Stamp::from_secs(1_800_000_000 + second)
}

/// What a sensor gives back that has made a passkey.
fn made(asked: &NewPasskeyQuestion) -> NewPasskeyAnswer {
    /// `SubjectPublicKeyInfo` of a P-256 key, up to the point (RFC 5480).
    const BEFORE_THE_POINT: [u8; 26] = [
        0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08,
        0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
    ];
    let key = Es256Key::from_secret(&[1; 32]).unwrap();
    let challenge = base64url_nopad(&asked.challenge);
    let client_data = format!(
        r#"{{"type":"webauthn.create","challenge":"{challenge}","origin":"https://azlin.io"}}"#
    );
    let mut auth_data = sha256(asked.party.as_bytes()).to_vec();
    // The person was there, and the sensor saw who it was.
    auth_data.push(0x05);
    auth_data.extend_from_slice(&0_u32.to_be_bytes());
    NewPasskeyAnswer {
        passkey: A_PASSKEY.to_vec(),
        key: [BEFORE_THE_POINT.as_slice(), key.public_sec1()].concat(),
        algorithm: -7,
        client_data: client_data.into_bytes(),
        auth_data,
    }
}

/// Anna's account on her phone.
struct Anna {
    new: NewAccount,
    log: TeamLog,
}

impl Anna {
    fn new() -> Anna {
        let names = EntryNames::Person {
            name: Name::new("Anna").unwrap(),
            mail: None,
            device: None,
        };
        let new = NewAccount::draw(AccountKind::Family, &names, at(0), &mut OsEntropy).unwrap();
        let trusted = TrustedKeys::none().with_passkeys_of(PasskeyParty::of_our_apps());
        let mut anna = Anna {
            log: TeamLog::new(new.account(), trusted),
            new,
        };
        let opens = anna.new.first_change(WayForm::ForTests, &mut OsEntropy);
        anna.takes(Some(&opens.unwrap()), at(0));
        anna
    }

    /// She has set up a passkey, and the day for which the first one waits is over.
    fn with_passkey() -> Anna {
        let mut anna = Anna::new();
        let change = anna.inside(at(10), |inside| {
            let new = NewPasskey::draw(inside, "anna@example.com", &mut OsEntropy).unwrap();
            let passkey = new.made(&made(new.question())).unwrap();
            let order = passkey.add(inside, &mut OsEntropy).unwrap();
            order.change(inside).unwrap()
        });
        anna.takes(Some(&change), at(10));
        anna.takes(None, at(2 * DAY));
        anna
    }

    /// The servers take a change, or say that there is no new one.
    fn takes(&mut self, change: Option<&TeamChange>, time: Stamp) {
        let mut seq = self.log.next();
        let entries = change.map_or(&[][..], |change| change.entries.as_slice());
        let rows = entries.iter().map(|entry| {
            let row = TeamRow {
                seq: seq.unwrap(),
                time,
                entry: entry.clone(),
            };
            seq = row.seq.next();
            row
        });
        self.log.take(&rows.collect::<Vec<_>>(), time).unwrap();
    }

    fn inside<T>(&self, now: Stamp, does: impl FnOnce(&WithKey<'_>) -> T) -> T {
        let nothing = BTreeSet::new();
        let phone = self.new.first_device();
        does(&WithKey::of(&self.log, phone, self.new.person(), &nothing, now).unwrap())
    }

    /// The question about the end of the account.
    fn deletes_the_account(&self, now: Stamp) -> Option<Confirming> {
        self.inside(now, |inside| {
            let order = delete_account(inside, &mut OsEntropy).unwrap();
            asks(&AccountOrder::DeleteAccount, order, inside).unwrap()
        })
    }
}

/// The end of the account is not taken without a passkey, so the window has no "without a passkey" for it. Whoever has none is not asked, and
/// hears what is missing instead.
#[test]
fn an_order_that_needs_a_passkey_asks_for_hers_and_cannot_wait() {
    let now = at(2 * DAY + 60);
    let asked = Anna::with_passkey().deletes_the_account(now).unwrap();
    assert_eq!(asked.about(), &About::DeletesAccount);
    assert_eq!(asked.waits_until(), None);
    assert_eq!(asked.question().may_answer, [A_PASSKEY.to_vec()]);
    let Signed::Account { order, .. } = &asked.signed else {
        panic!("{asked:?}");
    };
    assert_eq!(asked.question().challenge, order.hash().as_bytes());

    assert!(Anna::new().deletes_the_account(at(60)).is_none());
}

/// An order that waits is found by its own entry. Example: Anna has made Carol an admin without a passkey, and that waits until tomorrow. Now she does
/// it with her passkey, and it counts at once. The older order still waits, and she must not hear "from tomorrow on".
#[test]
fn an_order_that_counts_is_not_taken_for_an_older_one_that_waits() {
    let mut anna = Anna::new();
    let now = at(10);
    let (hash, change) = anna.inside(now, |inside| {
        let new = NewPasskey::draw(inside, "anna@example.com", &mut OsEntropy).unwrap();
        let passkey = new.made(&made(new.question())).unwrap();
        let order = passkey.add(inside, &mut OsEntropy).unwrap();
        (order.hash(), order.change(inside).unwrap())
    });
    anna.takes(Some(&change), now);
    let until = at(10 + DAY);
    let stands = |hash: &Hash48, now| became_of(&anna.log, hash, now);
    assert_eq!(stands(&hash, now), Some(Decided::Waits { until }));
    // The first entry of the account counts, while the other one waits. One that is not in the log is not "done".
    let opened = anna.log.at(now).genesis_hash().unwrap();
    assert_eq!(stands(&opened, now), Some(Decided::Counts));
    assert_eq!(stands(&Hash48::from_bytes([3; 48]), now), None);
}

/// A new computer gets another sealed note with each try, so no two orders for it are the same. The one that went out is found all the same, and Anna
/// hears that the laptop is not in before tomorrow.
#[test]
fn a_new_computer_that_waits_is_not_shown_as_in() {
    let mut anna = Anna::new();
    let now = at(10);
    let laptop = NewDevice::draw(None, Instant::now(), &mut OsEntropy).unwrap();
    let code = SeenCode::new(laptop.code(Instant::now()).unwrap()).same_words();
    let wants = AccountOrder::LetIn(code.clone());
    let signs = |anna: &Anna| {
        anna.inside(now, |inside| {
            let note = DeviceNote {
                team: anna.log.place().unwrap(),
                spaces: Vec::new(),
            };
            let order = code.order(inside, &note, &mut OsEntropy).unwrap();
            let change = wants.change(&order, inside).unwrap().unwrap();
            (order, change)
        })
    };
    let (looked_at, _) = signs(&anna);
    let (sent, change) = signs(&anna);
    assert_ne!(looked_at.order(), sent.order());
    anna.takes(Some(&change), now);
    assert_eq!(became_of(&anna.log, &looked_at.hash(), now), None);
    let until = at(10 + DAY);
    let stands = became_of(&anna.log, &sent.hash(), now);
    assert_eq!(stands, Some(Decided::Waits { until }));
}

/// Anna takes a passkey out because her key ring was stolen. That counts at once, and nobody asks her for the passkey that she does not have.
#[test]
fn nobody_is_asked_when_a_passkey_changes_nothing() {
    let anna = Anna::with_passkey();
    anna.inside(at(2 * DAY + 60), |inside| {
        let id = PasskeyId::new(A_PASSKEY.to_vec()).unwrap();
        let order = Passkey::take_out(&id, inside, &mut OsEntropy).unwrap();
        let of = anna.new.member();
        assert_eq!(
            About::of(order.order()),
            Some(About::Passkeys { of, after: 0 })
        );
        let wants = AccountOrder::TakePasskeyOut(id);
        assert!(asks(&wants, order, inside).unwrap().is_none());
    });
}

/// She is asked again only when that helps. Everything else is a fault, and the window shows it as one.
#[test]
fn an_answer_that_was_not_taken_says_whether_to_ask_again() {
    let heard = |why: NoEntry| answered_wrong(Fault::NotOpened(why));
    assert_eq!(
        heard(NoEntry::LogOld),
        Ok(Answered::AskAgain(AskAgain::TooLate))
    );
    let not_hers = Refusal::Passkey(PasskeyRefusal::NotListed);
    assert_eq!(heard(not_hers.into()), Ok(Answered::AnotherPasskey));
    assert_eq!(heard(NoEntry::NotIn), Err(Fault::NotOpened(NoEntry::NotIn)));
    let offline = Fault::NoAnswer(NotDone::NoMapYet);
    assert_eq!(answered_wrong(offline.clone()), Err(offline));
}
