//! What a drive does when a file comes from somebody whom the lists do not know.

use azlin_regbase::{Place, SignerId};
use azlin_seams::{AccountId, ChainSeq, DeviceId, Hash48, MemberId, RestoreEpoch};

use super::*;

/// Entry `number` of any list.
const fn entry(number: u64) -> Place {
    Place {
        seq: ChainSeq::new(number),
        hash: Hash48::ZERO,
        restores: RestoreEpoch::ZERO,
    }
}

/// Phone `n`, of Carol's company or of this one, and the place at which it signed.
fn writes(home: Home, n: u8) -> (Author, Position) {
    let author = Author {
        home,
        member: MemberId::from_bytes([3; 16]),
        device: DeviceId::from_bytes([n; 16]),
        signer: SignerId::from_bytes([n; 48]),
    };
    let at = Position {
        space_chain: entry(4),
        team_log: entry(9),
    };
    (author, at)
}

const OF_CAROL: Home = Home::Elsewhere {
    account: AccountId::from_bytes([2; 16]),
    log: entry(5),
};

impl Gaps {
    fn is_behind(&self) -> bool {
        self.behind.load(Ordering::Acquire)
    }
}

/// Each look finds the same two files of Carol. The servers are asked about her once, and again after five minutes.
#[test]
fn a_guest_is_asked_about_once_in_five_minutes() {
    let gaps = Gaps::default();
    let start = Instant::now();
    let (carol, at) = writes(OF_CAROL, 3);
    assert!(gaps.to_ask(start).is_empty());
    gaps.does_not_know(&carol, &at);
    assert!(gaps.is_behind(), "she may have been let in a minute ago");
    gaps.does_not_know(&carol, &at);
    assert_eq!(gaps.to_ask(start), [(carol, at)]);

    // Nobody has shown her. The lists are not read again and again because of that.
    gaps.behind.store(false, Ordering::Release);
    gaps.does_not_know(&carol, &at);
    assert!(!gaps.is_behind());
    let soon = start + ASKED_AGAIN / 2;
    assert!(gaps.to_ask(soon).is_empty());
    let later = start + ASKED_AGAIN;
    assert!(gaps.to_ask(later).is_empty(), "she is forgotten first");
    gaps.does_not_know(&carol, &at);
    assert!(gaps.is_behind());
    assert_eq!(gaps.to_ask(later), [(carol, at)]);
}

/// The laptop was without a network when it asked.
#[test]
fn a_question_that_nobody_answered_is_asked_at_the_next_look() {
    let gaps = Gaps::default();
    let now = Instant::now();
    let (carol, at) = writes(OF_CAROL, 3);
    gaps.does_not_know(&carol, &at);
    assert_eq!(gaps.to_ask(now), [(carol, at)]);
    gaps.had_no_answer();
    assert_eq!(gaps.to_ask(now), [(carol, at)]);
}

/// A colleague is in the lists that this computer reads itself, so nobody is asked about him.
#[test]
fn a_new_computer_of_a_colleague_only_makes_the_lists_old() {
    let gaps = Gaps::default();
    let (bob, at) = writes(Home::Here, 5);
    gaps.does_not_know(&bob, &at);
    assert!(gaps.is_behind());
    assert!(gaps.to_ask(Instant::now()).is_empty());
}

/// A server makes up files from more computers than anybody has.
#[test]
fn made_up_guests_do_not_fill_the_memory() {
    let gaps = Gaps::default();
    for n in 0..=u8::MAX {
        for home in [OF_CAROL, elsewhere(7)] {
            let (author, at) = writes(home, n);
            gaps.does_not_know(&author, &at);
        }
    }
    assert_eq!(gaps.to_ask(Instant::now()).len(), GUESTS_MOST);
}

const fn elsewhere(log: u64) -> Home {
    Home::Elsewhere {
        account: AccountId::from_bytes([2; 16]),
        log: entry(log),
    }
}
