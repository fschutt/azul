//! What a person hears after a round, and when the next one is.

use azlin_client::{
    signed_in::{BadList, List},
    Claimed, Lost, NoLink, Refusal,
};
use azlin_seams::{ChainSeq, EntropyError};
use azlin_session::Ended;
use azlin_wire::refuse::{Forbidden, WhyForbidden};

use super::*;

fn space(number: u8) -> SpaceId {
    SpaceId::from_bytes([number; 16])
}

fn round(account: Result<KeysNow, Fault>, spaces: &[Result<SpaceKeyNow, Fault>]) -> KeyRound {
    let numbered = (1..).map(space).zip(spaces.iter().cloned());
    KeyRound::of(account, numbered.collect())
}

fn offline() -> Fault {
    Fault::NoAnswer(NotDone::NoNode(NoLink::Silent))
}

/// The answer about a space that this person does not see any more.
fn refused() -> Fault {
    let why = WhyForbidden::Role;
    let refused = Refusal::Forbidden(Forbidden { why });
    Fault::NoAnswer(NotDone::Refused(Claimed::of(refused)))
}

/// A reason that no waiting ends.
fn stays() -> Fault {
    Fault::Computer(String::from("the disk is full"))
}

/// Example: Anna has taken a stolen laptop out, and the key of "Plans" could not be made. Her window shows "Letters". RED when she hears of it only
/// beside "Plans", which is open nowhere.
#[test]
fn a_key_that_could_not_be_made_is_said_beside_every_space() {
    let round = round(Ok(KeysNow::Good), &[Ok(SpaceKeyNow::Good), Err(stays())]);
    for number in [1, 2, 9] {
        assert_eq!(round.left(space(number)), KeysLeft::Failed(&stays()));
    }
}

#[test]
fn when_all_is_good_nobody_hears_anything() {
    let good = [Ok(SpaceKeyNow::Good), Ok(SpaceKeyNow::OfAnotherAccount)];
    assert_eq!(
        round(Ok(KeysNow::Good), &good).left(space(1)),
        KeysLeft::Nothing
    );
    assert_eq!(
        round(Ok(KeysNow::Good), &[]).left(space(1)),
        KeysLeft::Nothing
    );
}

/// A computer of a manager makes the key of the second space. In the first one nothing is wrong, and nobody hears otherwise.
#[test]
fn that_a_manager_is_needed_is_said_beside_his_space() {
    let round = round(
        Ok(KeysNow::Good),
        &[Ok(SpaceKeyNow::Good), Ok(SpaceKeyNow::OthersHaveIt)],
    );
    assert_eq!(round.left(space(1)), KeysLeft::Nothing);
    assert_eq!(round.left(space(2)), KeysLeft::AManager);
}

/// Each time something worse is added, she hears of that one.
#[test]
fn the_worst_comes_first() {
    let alarm = Fault::BadList {
        list: List::Team,
        why: BadList::TwoHistories { at: ChainSeq::MIN },
    };
    assert!(alarm.is_alarm());
    let mut spaces = vec![Ok(SpaceKeyNow::OthersHaveIt)];
    let says = |account: &Result<KeysNow, Fault>, spaces: &[Result<SpaceKeyNow, Fault>]| {
        format!("{:?}", round(account.clone(), spaces).left(space(1)))
    };
    let good = Ok(KeysNow::Good);
    assert_eq!(says(&good, &spaces), "AManager");
    spaces.push(Ok(SpaceKeyNow::NoSignedTime));
    assert_eq!(says(&good, &spaces), "NoSignedTime");
    spaces.push(Err(offline()));
    assert!(says(&good, &spaces).starts_with("NoAnswer"));
    spaces.push(Err(stays()));
    assert!(says(&good, &spaces).starts_with("Failed"));
    let hers = Ok(KeysNow::NobodyHasHerKey);
    assert_eq!(says(&hers, &spaces), "HerKey");
    spaces.push(Err(alarm));
    assert!(says(&hers, &spaces).starts_with("Alarm"));
}

/// A round with many spaces does not wait twenty times for a storage that is away, and one group that went wrong does not leave the spaces with
/// their old keys.
#[test]
fn a_round_goes_on_as_long_as_it_can_do_something() {
    for ends in [
        Ok(KeysNow::NoSignedTime),
        Ok(KeysNow::NobodyHasHerKey),
        Err(offline()),
        Err(Fault::NoAnswer(NotDone::NoAnswer(Lost::Late))),
        Err(Fault::SignedOut(Ended::TakenOut)),
    ] {
        assert!(goes_for_all(&ends), "{ends:?}");
    }
    for goes_on in [Ok(KeysNow::Good), Err(Fault::TooManyTries), Err(stays())] {
        assert!(!goes_for_all(&goes_on), "{goes_on:?}");
    }
}

/// Anna presses "Remove" on a train. The storage does not answer, so she hears that keys are due, and she hears it until a round went through. On the
/// next day the train is as slow, and nobody was taken out: she hears nothing.
#[test]
fn no_answer_is_news_only_after_a_take_out() {
    let silent = || round(Ok(KeysNow::Good), &[Ok(SpaceKeyNow::Good), Err(offline())]);
    let good = || {
        round(
            Ok(KeysNow::Good),
            &[Ok(SpaceKeyNow::Good), Ok(SpaceKeyNow::Good)],
        )
    };
    let says = |round: &KeyRound| round.left(space(1)) != KeysLeft::Nothing;

    assert!(!says(&silent().since(None, WhyNow::Clock)));
    assert!(!says(&silent().since(Some(good()), WhyNow::Clock)));
    let after = silent().since(Some(good()), WhyNow::TookOut);
    assert!(says(&after));
    let later = silent().since(Some(after), WhyNow::Clock);
    assert!(says(&later), "she would think that the keys are new");
    assert!(!says(&good().since(Some(later), WhyNow::Clock)));
    // Something else is wrong as well, and that is said at any time.
    let stuck = round(Ok(KeysNow::Good), &[Err(offline()), Err(stays())]);
    assert!(says(&stuck.since(Some(good()), WhyNow::Clock)));
}

/// RED when a round that did not go through waits as long as a good one, or when a take-out waits for the clock.
#[test]
fn the_next_round_comes_sooner_after_a_fault_and_at_once_after_a_take_out() {
    let now = Instant::now();
    let mut clock = KeyClock::new(now, &mut Always(0));
    assert_eq!(clock.wait(now), Duration::ZERO);
    clock.went(
        &round(Ok(KeysNow::Good), &[Ok(SpaceKeyNow::OthersHaveIt)]),
        now,
    );
    assert_eq!(clock.wait(now), BETWEEN);
    // A space that the servers refuse her is no reason to ask three times as often, today and next year.
    clock.went(&round(Ok(KeysNow::Good), &[Err(refused())]), now);
    assert_eq!(clock.wait(now), BETWEEN);
    for not_done in [
        round(Ok(KeysNow::Good), &[Err(offline())]),
        round(Ok(KeysNow::Good), &[Ok(SpaceKeyNow::NoSignedTime)]),
        round(Err(stays()), &[]),
        round(Ok(KeysNow::NoSignedTime), &[]),
    ] {
        clock.went(&not_done, now);
        assert_eq!(clock.wait(now), BETWEEN / 3, "{not_done:?}");
    }
    clock.at_once(now);
    assert_eq!(clock.wait(now + Duration::from_secs(1)), Duration::ZERO);
}

struct Always(u8);

impl Entropy for Always {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        out.fill(self.0);
        Ok(())
    }
}

/// Forty computers that start in the same second do not make the same key in the same second, neither the first time nor an hour later. RED when only
/// the first round is drawn: then all forty stay together all day.
#[test]
fn the_rounds_of_two_computers_do_not_stay_together() {
    let now = Instant::now();
    let rounds = |byte| {
        let mut clock = KeyClock::new(now, &mut Always(byte));
        let first = clock.wait(now);
        clock.went(&round(Ok(KeysNow::Good), &[]), now);
        (first, clock.wait(now))
    };
    assert_eq!(rounds(0xff), (Duration::from_secs(60), BETWEEN * 2));
    let (one, other) = (rounds(1), rounds(2));
    assert!(one.0 < other.0 && one.1 < other.1);
}

/// Anna has taken a stolen laptop out, and a server refuses her "Plans". Nothing signed says that she is out of it, so the laptop still has the key.
/// RED when her window says that all is well, in this round or in a later one.
#[test]
fn a_space_that_a_server_refuses_after_a_take_out_is_not_passed_over() {
    let refuses = || {
        let spaces = [Ok(SpaceKeyNow::Good), Err(refused())];
        round(Ok(KeysNow::Good), &spaces)
    };
    let left = |round: &KeyRound| matches!(round.left(space(1)), KeysLeft::Failed(_));
    let after = refuses().since(None, WhyNow::TookOut);
    assert!(left(&after));
    let later = refuses().since(Some(after), WhyNow::Clock);
    assert!(left(&later));
    // The first round got no answer at all, and nobody could say then which spaces wait for a key.
    let silent = round(Err(offline()), &[]).since(None, WhyNow::TookOut);
    let then_refuses = refuses().since(Some(silent), WhyNow::Clock);
    assert!(left(&then_refuses));
    // When "Plans" had its key once after the take-out, a refusal is no news of a key any more.
    let made = round(Ok(KeysNow::Good), &[Err(offline()), Ok(SpaceKeyNow::Good)]);
    let made = made.since(Some(then_refuses), WhyNow::Clock);
    let refused_later = refuses().since(Some(made), WhyNow::Clock);
    assert_eq!(refused_later.left(space(1)), KeysLeft::Nothing);
    // The next day the program starts anew. Whoever left "Plans" last week does not hear of its key for the rest of the year.
    let next_day = refuses().since(None, WhyNow::Clock);
    assert_eq!(next_day.left(space(1)), KeysLeft::Nothing);
}
