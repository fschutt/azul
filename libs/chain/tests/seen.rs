//! A head that a device has seen, held against the entries that come later.

mod common;

use azlin_chain::{
    list_times, ChainEntry, ChainId, LastEntry, OtherTimes, SeenHead, SpaceHead, SpaceLog,
    StampedBeforeHead, TeamHead, Tip, LEADER_CHANGE,
};
use azlin_regbase::{Place, Written};
use azlin_seams::{AccountId, ChainSeq, Hash48, RestoreEpoch, SpaceId, Stamp};

use common::*;

const LAST_NIGHT: u64 = 100_000;

/// The head of last night: the list ends with entry `n`, after the restore `restores`.
fn last_night(n: u64, restores: u64) -> SeenHead {
    SeenHead {
        place: Place {
            seq: seq(n),
            hash: hash_of_fill(9),
            restores: epoch(restores),
        },
        times: Some(hash_of_fill(8)),
        signed: at(LAST_NIGHT),
    }
}

/// The laptop is taken out with entry 41, and the head of last night ends at entry 40.
#[test]
fn an_entry_that_a_head_does_not_cover_is_not_older_than_the_head() {
    let head = last_night(40, 0);
    let says = |stamp| head.check(seq(41), epoch(0), at(stamp));
    let a_month_ago = 5_000;
    assert_eq!(
        says(a_month_ago),
        Err(StampedBeforeHead {
            stamp: at(a_month_ago),
            head: at(LAST_NIGHT),
        })
    );
    assert_eq!(says(LAST_NIGHT + 1), Ok(()));
    // The clock of a new leader is a little behind.
    let a_minute = LEADER_CHANGE.as_secs();
    assert_eq!(says(LAST_NIGHT - a_minute), Ok(()));
    assert!(says(LAST_NIGHT - a_minute - 1).is_err());
    // Entries that the head covers are older than it.
    assert_eq!(head.check(seq(40), epoch(0), at(a_month_ago)), Ok(()));
}

/// The servers go back to a copy that ends at entry 30. The entry that comes next has a number that was used before.
#[test]
fn after_a_restore_a_small_number_can_be_a_new_entry() {
    let head = last_night(40, 0);
    assert!(head.check(seq(31), epoch(1), at(5_000)).is_err());
    assert_eq!(head.check(seq(31), epoch(1), at(LAST_NIGHT + 60)), Ok(()));
    assert_eq!(head.check(seq(30), epoch(0), at(5_000)), Ok(()));
    // A head from after the restore covers what the copy has.
    let after = last_night(30, 1);
    assert_eq!(after.check(seq(30), epoch(0), at(5_000)), Ok(()));
    assert!(after.check(seq(31), epoch(1), at(5_000)).is_err());
}

#[test]
fn a_device_keeps_the_head_that_goes_further() {
    let known = last_night(40, 0);
    let signed = |head: SeenHead, secs| SeenHead {
        signed: at(secs),
        ..head
    };
    assert_eq!(SeenHead::newer(None, known), known);
    let later = signed(known, LAST_NIGHT + 60);
    assert_eq!(SeenHead::newer(Some(known), later), later);
    assert_eq!(SeenHead::newer(Some(later), known), later);
    // A server that knows less has signed a head a moment ago.
    let shorter = signed(last_night(39, 0), LAST_NIGHT + 60);
    assert_eq!(SeenHead::newer(Some(known), shorter), known);
    let longer = signed(last_night(41, 0), LAST_NIGHT - 1);
    assert_eq!(SeenHead::newer(Some(known), longer), longer);
    let restored = signed(last_night(30, 1), LAST_NIGHT + 60);
    assert_eq!(SeenHead::newer(Some(known), restored), restored);
    // Of two that say something else about the times, the first one stays.
    let other = SeenHead {
        times: Some(hash_of_fill(7)),
        ..later
    };
    assert_eq!(SeenHead::newer(Some(known), other), known);
    let told = SeenHead {
        times: None,
        ..signed(known, 0)
    };
    assert_eq!(SeenHead::newer(Some(told), other), other);
    assert_eq!(SeenHead::newer(Some(known), told), known);
}

#[test]
fn what_was_seen_is_read_back_from_the_disk() {
    let head = last_night(40, 2);
    assert_eq!(SeenHead::from_value(&head.to_value()), Ok(head));
    let told = SeenHead {
        times: None,
        ..head
    };
    assert_eq!(SeenHead::from_value(&told.to_value()), Ok(told));
}

// ---- the times of the entries ----

/// An entry of a list with the time that a server gives it. As in a real list, its hash does not cover the time.
#[derive(Clone)]
struct Given {
    entry: TestEntry,
    at: Stamp,
}

impl ChainEntry for Given {
    fn chain(&self) -> ChainId {
        self.entry.chain
    }
    fn seq(&self) -> ChainSeq {
        self.entry.seq
    }
    fn prev(&self) -> Hash48 {
        self.entry.prev
    }
    fn hash(&self) -> Hash48 {
        self.entry.hash
    }
    fn at(&self) -> Stamp {
        self.at
    }
    fn epoch(&self) -> RestoreEpoch {
        self.entry.epoch
    }
    fn is_intact(&self) -> bool {
        self.entry.is_intact()
    }
}

/// A list of six entries. A month lies between the third one, which let a laptop in, and the fourth, which took it out.
fn a_list(chain: ChainId) -> Vec<Given> {
    let times = [100, 200, 300, 2_600_000, 2_700_000, 2_800_000];
    let entries = plain_chain(chain, times.len()).into_iter().zip(times);
    entries
        .map(|(entry, time)| Given {
            entry,
            at: at(time),
        })
        .collect()
}

/// The list as somebody has read it who begins at its first entry.
fn read(entries: &[Given]) -> Tip {
    let mut tip = Tip::new(entries[0].chain());
    for entry in entries {
        assert!(tip.advance(entry).expect("the next one").is_new());
    }
    tip
}

fn place_of(tip: &Tip) -> Place {
    let head = tip.head().expect("an entry");
    Place {
        seq: head.seq,
        hash: head.hash,
        restores: tip.epoch(),
    }
}

/// What honest servers sign when the list of Anna's team, or the one of a space, has come so far. Every device has checked
/// the signature before it remembers a head.
fn signed(tip: &Tip) -> SeenHead {
    let times = tip.times().expect("read from the first entry");
    let (account, place) = (AccountId::from_bytes([1; 16]), place_of(tip));
    let signed = at(LAST_NIGHT + 3_000_000);
    if tip.chain() == ChainId::team_log(account) {
        SeenHead::from(&TeamHead {
            account,
            place,
            state: hash_of_fill(7),
            times,
            signed,
        })
    } else {
        SeenHead::from(&SpaceHead {
            account,
            space: SpaceId::from_bytes([3; 16]),
            place,
            times,
            log: SpaceLog::At {
                entry: LastEntry {
                    number: std::num::NonZeroU64::MIN,
                    hash: hash_of_fill(5),
                },
                restores: epoch(0),
            },
            signed,
        })
    }
}

/// Asks the head at the newest entry of a list.
fn asks(head: &SeenHead, read: &Tip) -> Result<(), OtherTimes> {
    let newest = read.head().expect("an entry");
    head.check_times(newest.seq, &newest.hash, read.times())
}

/// The head is asked after every entry.
fn first_refused(head: &SeenHead, entries: &[Given]) -> Option<OtherTimes> {
    (1..=entries.len()).find_map(|end| asks(head, &read(&entries[..end])).err())
}

/// The laptop was taken out a month after it came in. One server says that it was a second after, so that nothing which
/// Anna wrote in the month counts. All entries are real, and the times do not run backwards.
#[test]
fn one_server_changes_no_time_of_an_entry() {
    let lists = [
        ChainId::team_log(AccountId::from_bytes([1; 16])),
        ChainId::space(SpaceId::from_bytes([3; 16])),
    ];
    for list in lists {
        let honest = a_list(list);
        let mut changed = honest.clone();
        changed[3].at = at(301);
        let refused = |head: &SeenHead, at| {
            Some(OtherTimes {
                at: seq(at),
                head: head.signed,
            })
        };
        // A new device has only the head that comes with the list.
        let of_now = signed(&read(&honest));
        assert_eq!(first_refused(&of_now, &honest), None);
        assert_eq!(first_refused(&of_now, &changed), refused(&of_now, 5));
        // A device that knew the entry last night finds it there already, also when somebody signs the false list.
        let of_last_night = signed(&read(&honest[..5]));
        assert_eq!(first_refused(&of_last_night, &honest), None);
        assert_eq!(first_refused(&signed(&read(&changed)), &changed), None);
        assert_eq!(
            first_refused(&of_last_night, &changed),
            refused(&of_last_night, 4)
        );
    }
}

/// The storage went back to entry 3, and other people have written since. The head from before names an entry that is not
/// there any more. The next head goes on from the value up to entry 3.
#[test]
fn after_a_restore_the_times_go_on_from_the_last_entry_that_is_left() {
    let list = ChainId::team_log(AccountId::from_bytes([1; 16]));
    let before = a_list(list);
    let mut after = before[..4].to_vec();
    for time in [3_000_000, 3_000_050] {
        let last = &after.last().expect("an entry").entry;
        let entry = last.after_in(at(time), epoch(1), b"after the restore");
        after.push(Given {
            entry,
            at: at(time),
        });
    }
    let of_last_night = signed(&read(&before));
    assert_eq!(first_refused(&of_last_night, &after), None);
    let of_now = signed(&read(&after));
    assert_eq!(first_refused(&of_now, &after), None);
    after[1].at = at(201);
    assert!(first_refused(&of_now, &after).is_some());
}

/// Bob's telephone knows from his invitation at which entry he came in. Nobody told it the times.
#[test]
fn a_place_without_times_refuses_nothing() {
    let honest = read(&a_list(ChainId::team_log(AccountId::from_bytes([1; 16]))));
    let told = SeenHead {
        times: None,
        ..signed(&honest)
    };
    assert_eq!(asks(&told, &honest), Ok(()));
}

/// Whoever takes up a list at a head without the times does not know them at the next entry either.
#[test]
fn a_list_without_its_beginning_has_no_times() {
    let list = a_list(ChainId::team_log(AccountId::from_bytes([1; 16])));
    let (start, whole) = (read(&list[..3]), read(&list[..4]));
    let head = start.head().expect("an entry");
    let last_at = start.last_at().expect("an entry");
    let goes_on = |mut tip: Tip| {
        assert!(tip.advance(&list[3]).expect("the next one").is_new());
        tip
    };
    let without = goes_on(Tip::resume(head, last_at, epoch(0)));
    assert_eq!(without.times(), None);
    assert!(asks(&signed(&whole), &without).is_err());
    let times = start.times().expect("read from the first entry");
    let with = goes_on(Tip::resume(head, last_at, epoch(0)).with_times(times));
    assert_eq!(with, whole);
}

/// The value is SHA-384 over the parts, each behind its length, as another program has worked it out: nothing before the
/// first entry, the number and the time with eight bytes each, the highest one first.
#[test]
fn the_times_of_a_list_are_this_hash() {
    let first = list_times(None, seq(0), &hash_of_fill(0x22), at(1_800_000_000));
    assert_eq!(
        first.to_string(),
        "a87fb82a935ed7e5ca74f629dca7bf59a4fbb9c932f6b3f4479c79177d32b21607e414d096d5755b1e0f2d3c3bb314e6"
    );
    let second = list_times(Some(&first), seq(1), &hash_of_fill(0x55), at(1_800_000_060));
    assert_eq!(
        second.to_string(),
        "ea5dece347357564cb4841cf58dd7dbceb1172686b352f856c880beb753dac731d041fcc9e137a5991481840217ec72d"
    );
}
