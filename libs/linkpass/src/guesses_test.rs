use super::*;

fn visitor(n: u32) -> Visitor {
    let mut bytes = [0; 16];
    bytes[..4].copy_from_slice(&n.to_be_bytes());
    Visitor::from_bytes(bytes)
}

fn key(n: u32) -> DoorKey {
    let mut bytes = [0; 16];
    bytes[..4].copy_from_slice(&n.to_be_bytes());
    DoorKey::from_bytes(bytes)
}

fn door(n: u32) -> Door {
    Door::Link(key(n))
}

/// Types a wrong password: the try is taken and not given back.
fn wrong(table: &mut Guesses, who: u32, at: u32, now: u64) -> Result<(), TooMany> {
    table.take(visitor(who), door(at), now).map(drop)
}

/// A stranger types wrong passwords at the link of an offer until he is stopped. Then the customer comes,
/// types his own one wrong once, and gets in.
#[test]
fn five_wrong_passwords_of_a_stranger_do_not_shut_the_customer_out() {
    let mut table = Guesses::default();
    for left in (0..GUESSES_OF_ONE).rev() {
        assert_eq!(wrong(&mut table, 1, 1, 10_000), Ok(()));
        assert_eq!(table.left(visitor(1), door(1), 10_000), left);
    }
    let stopped = TooMany {
        whose: Whose::Yours,
        until: 13_600,
    };
    assert_eq!(wrong(&mut table, 1, 1, 10_600), Err(stopped));
    assert_eq!(
        wrong(&mut table, 1, 1, 13_599),
        Err(stopped),
        "asking again makes it no longer"
    );
    assert_eq!(wrong(&mut table, 2, 1, 10_600), Ok(()));
    let right = table.take(visitor(2), door(1), 10_601).unwrap();
    table.right(right);
    assert_eq!(table.left(visitor(2), door(1), 10_602), GUESSES_OF_ONE - 1);
    // and the stranger may go on after his hour, and at once at another link
    assert_eq!(wrong(&mut table, 1, 2, 10_600), Ok(()));
    assert_eq!(wrong(&mut table, 1, 1, 13_600), Ok(()));
}

/// A thousand computers guess at one link.
#[test]
fn many_visitors_together_have_200_tries_an_hour() {
    let mut table = Guesses::default();
    let taken = (0..1_000)
        .filter(|who| wrong(&mut table, *who, 1, 10_000).is_ok())
        .count();
    assert_eq!(taken as u32, GUESSES_OF_ALL);
    let shut = TooMany {
        whose: Whose::Everybodys,
        until: 13_600,
    };
    assert_eq!(wrong(&mut table, 5_000, 1, 11_000), Err(shut));
    assert_eq!(
        wrong(&mut table, 5_000, 2, 11_000),
        Ok(()),
        "another link is open"
    );
    assert_eq!(wrong(&mut table, 5_000, 1, 13_600), Ok(()));
}

/// Ten questions at the same moment, before the first answer.
#[test]
fn a_try_counts_before_the_password_is_looked_at() {
    let mut table = Guesses::default();
    let begun: Vec<_> = (0..10)
        .map(|_| table.take(visitor(1), door(1), 10_000))
        .collect();
    assert_eq!(
        begun.iter().filter(|taken| taken.is_ok()).count() as u32,
        GUESSES_OF_ONE
    );
}

/// The wrong tries before it stay.
#[test]
fn a_right_password_gives_back_its_own_try_only() {
    let mut table = Guesses::default();
    for _ in 0..3 {
        wrong(&mut table, 1, 1, 10_000).unwrap();
    }
    let right = table.take(visitor(1), door(1), 10_001).unwrap();
    table.right(right);
    assert_eq!(table.left(visitor(1), door(1), 10_002), GUESSES_OF_ONE - 3);
}

/// A try from ten minutes before the end of the hour, whose password turns out right in the next hour.
#[test]
fn a_try_of_the_last_hour_gives_nothing_back_in_this_one() {
    let mut table = Guesses::default();
    let old = table.take(visitor(1), door(1), 10_000).unwrap();
    wrong(&mut table, 1, 1, 13_600).unwrap();
    table.right(old);
    assert_eq!(table.left(visitor(1), door(1), 13_601), GUESSES_OF_ONE - 1);
}

/// The clock of the server was set back by a day. Nobody waits a day for that.
#[test]
fn a_clock_that_goes_back_locks_nobody_out() {
    let mut table = Guesses::default();
    for _ in 0..GUESSES_OF_ONE {
        wrong(&mut table, 1, 1, 200_000).unwrap();
    }
    assert_eq!(wrong(&mut table, 1, 1, 113_600), Ok(()));
}

/// Somebody guesses at a real link and then asks for many links that he made up, to make the server
/// forget his tries at the real one.
#[test]
fn links_that_somebody_makes_up_do_not_wipe_the_tries_at_a_real_one() {
    let mut table = Guesses::new(100);
    for _ in 0..GUESSES_OF_ONE {
        wrong(&mut table, 1, 1, 10_000).unwrap();
    }
    for made_up in 0..5_000 {
        for _ in 0..GUESSES_OF_ONE {
            let taken = table.take(visitor(made_up), Door::Nowhere(key(made_up)), 10_001);
            assert!(taken.is_ok(), "address {made_up}");
        }
    }
    let stopped = TooMany {
        whose: Whose::Yours,
        until: 13_600,
    };
    assert_eq!(wrong(&mut table, 1, 1, 10_002), Err(stopped));
    // an address without a link is counted like a link
    let last = Door::Nowhere(key(4_999));
    assert_eq!(
        table.take(visitor(4_999), last, 10_002).map(drop),
        Err(TooMany {
            until: 13_601,
            ..stopped
        })
    );
}

/// Five thousand visitors type a wrong password at five thousand links. The one at whose link 200 tries were
/// taken stays shut.
#[test]
fn a_full_table_forgets_the_fewest_tries_first() {
    let mut table = Guesses::new(100);
    for who in 0..40 {
        for _ in 0..GUESSES_OF_ONE {
            wrong(&mut table, who, 1, 10_000).unwrap();
        }
    }
    for other in 2..5_000 {
        wrong(&mut table, other, other, 10_001).unwrap();
    }
    let Table { of_one, of_all } = &table.links;
    assert!(of_one.hours.len() <= 100 && of_all.hours.len() <= 100);
    assert_eq!(of_one.hours.len(), of_one.order.len());
    assert_eq!(of_all.hours.len(), of_all.order.len());
    let shut = TooMany {
        whose: Whose::Everybodys,
        until: 13_600,
    };
    assert_eq!(wrong(&mut table, 77, 1, 10_002), Err(shut));
}
