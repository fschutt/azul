//! What a person hears after a round, and when the next one is.

use azlin_client::{
    signed_in::{BadList, List},
    Lost, NoLink,
};
use azlin_seams::{ChainSeq, EntropyError};
use azlin_session::Ended;

use super::*;

fn space(number: u8) -> SpaceId {
    SpaceId::from_bytes([number; 16])
}

fn round(account: Result<KeysNow, Fault>, spaces: &[Result<SpaceKeyNow, Fault>]) -> KeyRound {
    let numbered = (1..).map(space).zip(spaces.iter().cloned());
    KeyRound {
        account,
        spaces: numbered.collect(),
    }
}

fn offline() -> Fault {
    Fault::NoAnswer(NotDone::NoNode(NoLink::Silent))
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
    for not_done in [
        round(Ok(KeysNow::Good), &[Err(offline())]),
        round(Ok(KeysNow::Good), &[Ok(SpaceKeyNow::NoSignedTime)]),
        round(Err(stays()), &[]),
        round(Ok(KeysNow::NoSignedTime), &[]),
    ] {
        clock.went(&not_done, now);
        assert_eq!(clock.wait(now), AGAIN, "{not_done:?}");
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

/// Forty computers that start in the same second do not make the same key in the same second, and none waits for longer than a minute.
#[test]
fn the_first_round_is_drawn_within_a_minute() {
    let now = Instant::now();
    let first = |byte| KeyClock::new(now, &mut Always(byte)).wait(now);
    assert_eq!(first(0xff), Duration::from_secs(60));
    assert!(first(1) < first(2));
}
