//! What one person may use of the logs, and how fast he writes heads.
//!
//! Nobody writes a gigabyte in a test. [`Bed::has_written`] puts the numbers into the rows, and the tests write the message that is the last one, and
//! the first one too many.

use azlin_chain::Home;
use azlin_links::PublicLinkId;
use azlin_regbase::{AccountId, Again, DeviceId};
use azlin_seams::{ByteCount, Span};
use azlin_sync_node::{DeviceAuthor, RecordAuthor, RECORD_OVERHEAD};
use azlin_wire::head::Header;

use super::bed::{read_again, Bed, Who};
use super::records_test::{Packed, CHAT};
use super::refused::NoSync;
use super::shares::{author_of, used_by_all, HEADS_AT_ONCE, HEAD_EVERY, LOGS_OF_ALL};
use super::step::after;
use super::LogAppend;
use crate::store::RegistryRead;
use crate::sync_rows::{AccountUses, Person, PersonRow, SyncFact, SyncPart, SyncRowKey};
use crate::testkit::filler_signer;
use Who::{Anna, Bob};

/// What a message counts.
fn size(append: &LogAppend) -> ByteCount {
    let record = append.record.encode().expect("a short record");
    RECORD_OVERHEAD.saturating_add(ByteCount::of_len(record.len()))
}

fn less(one: ByteCount, other: ByteCount) -> ByteCount {
    one.checked_sub(other).expect("a smaller part of it")
}

fn a_link() -> PublicLinkId {
    PublicLinkId::from_bytes([1; 8]).expect("the first four bits are zero")
}

impl Bed {
    /// How somebody's laptop signs.
    fn author(&self, who: Who) -> RecordAuthor {
        let message = self.message(who, CHAT, b"hello");
        read_again(&message.record).text().author.clone()
    }

    fn person(&self, who: Who) -> Person {
        author_of(self.account.account, &self.author(who)).expect("a person")
    }

    fn row_about(&self, person: Person) -> PersonRow {
        let key = SyncRowKey::Person(person);
        let row = self.reg.sync_row(&self.account.account, &key);
        match row.expect("a registry that answers").map(|row| row.fact) {
            Some(SyncFact::Person(row)) => row,
            Some(other) => panic!("another row: {other:?}"),
            None => PersonRow {
                heads: self.now,
                ..PersonRow::new(person)
            },
        }
    }

    fn uses(&self) -> AccountUses {
        used_by_all(&self.reg, &self.account.account).expect("a row that can be read")
    }

    fn used(&self) -> ByteCount {
        self.uses().bytes
    }

    /// Somebody has written so many bytes more.
    fn has_written(&mut self, person: Person, bytes: ByteCount) {
        let row = self.row_about(person);
        let used = self.uses();
        let all = used.bytes.saturating_add(bytes);
        let logs = row.logs.saturating_add(bytes);
        let uses = AccountUses { bytes: all, ..used };
        self.has_fact(SyncFact::Account(uses));
        self.has_fact(SyncFact::Person(PersonRow { logs, ..row }));
    }
}

/// Anna is alone in the account and gets a half of the room. Bob comes after that and still finds a half of the rest. RED when one person alone stops
/// before 1 GiB, when he can fill the logs for everybody, or when he hears that the whole account is full.
#[test]
fn whoever_comes_later_still_finds_room_in_the_logs() {
    let mut bed = Bed::new();
    for (who, share) in [(Anna, ByteCount::gib(1)), (Bob, ByteCount::mib(512))] {
        let person = bed.person(who);
        let last = bed.message(who, CHAT, b"the last one");
        bed.has_written(person, less(share, size(&last)));
        let done = bed.appends(last).expect("exactly his share");
        assert_eq!(done.again, Again::Now);
        assert_eq!(bed.row_about(person).logs, share, "{who:?}");

        let more = bed.message(who, CHAT, b"one more");
        let refused = NoSync::LogsOfOne {
            used: share,
            most: share,
        };
        assert_eq!(bed.appends(more), Err(refused), "{who:?}");
    }
    assert_eq!(bed.used(), ByteCount::mib(1_024 + 512));
}

/// Bob wrote before all others and holds three quarters of the room, and the visitors of a link have filled the rest. RED when the word that his old
/// messages are in a pack is refused, or when there is no room again as soon as it stands there.
#[test]
fn tidying_up_goes_through_also_for_somebody_above_his_share() {
    let mut bed = Bed::new();
    let bob = bed.person(Bob);
    for n in 0..4 {
        let message = bed.message(Bob, CHAT, &[n; 1_000]);
        bed.appends(message).expect("a message that fits");
    }
    let four = bed.used();
    let pack = Packed::of(&bed.logged(CHAT));
    bed.has_written(bob, ByteCount::mib(1_024 + 512));
    let rest = less(LOGS_OF_ALL, bed.used());
    bed.has_written(Person::Visitors { link: a_link() }, rest);
    assert_eq!(bed.used(), LOGS_OF_ALL);

    let own = bed.row_about(bob).logs;
    let more = bed.message(Bob, CHAT, b"one more");
    let refused = NoSync::LogsOfOne {
        used: own,
        most: ByteCount::new(own.get() / 2),
    };
    assert_eq!(bed.appends(more), Err(refused));
    let hello = bed.message(Anna, CHAT, b"hello");
    let refused = NoSync::LogsFull {
        used: LOGS_OF_ALL,
        most: LOGS_OF_ALL,
    };
    assert_eq!(bed.appends(hello), Err(refused));

    let word = bed.puts_away(&pack, None).expect("a pack that has them");
    assert_eq!(word.again, Again::Now);
    let now = bed.row_about(bob).logs;
    assert!(now < own, "his four messages count as before");
    assert!(now > less(own, four), "the word itself does not count");
    assert_eq!(less(LOGS_OF_ALL, bed.used()), less(own, now));
    bed.says(Anna, CHAT, b"hello");
}

/// A program on Bob's laptop writes one head after the other. RED when it is not held up, when Anna is held up too, or when a head is left out: somebody
/// who has overwritten everything could hide the good state that way.
#[test]
fn heads_come_at_a_pace_and_none_is_left_out() {
    let mut bed = Bed::new();
    let person = bed.person(Bob);
    let all_but_one = HEAD_EVERY.as_secs() * u64::from(HEADS_AT_ONCE - 1);
    let row = PersonRow {
        heads: after(bed.now, Span::secs(all_but_one)),
        ..bed.row_about(person)
    };
    bed.has_fact(SyncFact::Person(row));

    bed.changes(Bob, &[], &[]);
    let (entry, object) = bed.writes_entry(2);
    let too_many = bed.head_set(Bob, bed.expected(), &entry, &[object], &[]);
    let wait = HEAD_EVERY;
    assert_eq!(bed.sets_head(too_many), Err(NoSync::TooManyHeads { wait }));
    bed.changes(Anna, &[], &[]);
    bed.later(HEAD_EVERY);
    let newest = bed.changes(Bob, &[], &[]);

    assert_eq!(newest.number.get(), 3);
    let mut number = azlin_wire::ids::HeadNumber::FIRST;
    for _ in 1..=3 {
        assert!(bed.row(SyncPart::Head(number)).is_some(), "{number:?}");
        number = number.next().expect("a small number");
    }
}

#[test]
fn a_second_laptop_brings_no_second_share() {
    let bed = Bed::new();
    let here = bed.account.account;
    let RecordAuthor::Device(laptop) = bed.author(Bob) else {
        panic!("Bob writes with a laptop");
    };
    let of = |author: DeviceAuthor| author_of(here, &RecordAuthor::Device(author));
    let phone = DeviceAuthor {
        device: DeviceId::from_bytes([77; 16]),
        signer: azlin_regbase::SignerId::from_bytes([77; 48]),
        ..laptop
    };
    assert_eq!(of(phone), of(laptop));
    // Somebody with the same number in another account is another person.
    let guest = DeviceAuthor {
        home: Home::Elsewhere {
            account: AccountId::from_bytes([8; 16]),
            log: laptop.position.team_log,
        },
        ..laptop
    };
    assert_ne!(of(guest), of(laptop));

    let browser = |n| RecordAuthor::Visitor {
        link: a_link(),
        signer: filler_signer(n),
    };
    let link = a_link();
    for n in [1, 2] {
        let visitor = author_of(here, &browser(n));
        assert_eq!(visitor, Ok(Person::Visitors { link }));
    }
}
