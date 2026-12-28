use super::*;

#[test]
fn a_fault_costs_the_work_and_names_its_place() {
    let wall = Wall::new();
    let mut after = 0;
    hold("test", &wall, "one work", || panic!("as planned"));
    hold("test", &wall, "one work", || after += 1);
    assert_eq!(after, 1, "the thread and its wall go on");
    let fault = wall.hold(|| panic!("as planned")).expect_err("a panic");
    assert!(place(&fault).starts_with("fault_test.rs:"), "{}", place(&fault));
}

#[test]
fn a_work_for_everybody_begins_anew_after_a_fault_and_ends_when_it_returns_or_is_over() {
    let mut rounds = 0;
    again("test", "one work", &|| false, &mut || {
        rounds += 1;
        assert!(rounds > 1, "as planned");
    });
    assert_eq!(rounds, 2);
    let over = std::cell::Cell::new(false);
    let mut rounds = 0;
    again("test", "one work", &|| over.get(), &mut || {
        rounds += 1;
        over.set(true);
        panic!("as planned");
    });
    assert_eq!(rounds, 1, "nobody needs it any more");
}

#[test]
fn a_fault_that_repeats_is_said_a_few_times_and_then_counted() {
    let (limit, start) = (Limit::new(), Instant::now());
    let said = (0..1000).filter(|_| limit.next("a.rs:1", start).is_some()).count();
    assert_eq!(said, MOST_SAID as usize);
    assert_eq!(limit.next("b.rs:1", start), Some(0), "another place has lines of its own");
    assert_eq!(limit.next("a.rs:1", start + SPAN), Some(1000 - u64::from(MOST_SAID)));
    assert_eq!(limit.next("a.rs:1", start + SPAN), Some(0));
    // The names of places are not kept without a limit either.
    for number in 0..2 * MOST_PLACES {
        let _ = limit.next(&format!("c.rs:{number}"), start);
    }
    assert!(limit.0.lock().unwrap().len() <= MOST_PLACES + 1);
}
