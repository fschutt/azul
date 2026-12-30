use super::*;

#[test]
fn a_process_of_an_app_is_told_from_the_proxy() {
    let process = |user, number, filters| Process { user, number, filters };
    let own = process(990, 100, Some(1));
    for began in [Began::Service, Began::ByHand] {
        assert_eq!(Caller::told_from(own, process(991, 5, Some(9)), began), Caller::Another);
        assert_eq!(Caller::told_from(own, process(0, 5, None), began), Caller::Another);
        assert_eq!(Caller::told_from(own, own, began), Caller::Itself);
        assert_eq!(Caller::told_from(own, process(990, 101, Some(2)), began), Caller::OfAnApp);
        assert_eq!(Caller::told_from(own, process(990, 101, None), began), Caller::OfAnApp, "one that has ended by now");
    }
    let proxy = process(990, 101, Some(1));
    assert_eq!((Caller::told_from(own, proxy, Began::ByHand), Caller::told_from(own, proxy, Began::Service)), (Caller::ByHand, Caller::OfAnApp));
}

#[test]
fn who_cannot_be_told_gets_no_answer() {
    for caller in [Caller::Itself, Caller::Another, Caller::ByHand, Caller::OfAnApp, Caller::NotKnown] {
        assert_eq!(caller.may_ask(), !matches!(caller, Caller::OfAnApp | Caller::NotKnown), "{caller:?}");
    }
}

#[test]
fn a_process_that_the_runner_started_is_found_by_the_ones_above_it() {
    // 100 is the runner; 200 an app; 201 a program of the app; 300 a shell with the program 301 of a person; 400 has ended.
    let parent = |number: u32| match number {
        200 => Some(100),
        201 => Some(200),
        301 => Some(300),
        100 | 300 => Some(1),
        500 => Some(501),
        501 => Some(500),
        _ => None,
    };
    let of = |number| below(100, number, &parent);
    assert_eq!([200, 201, 301, 300].map(of), [Some(true), Some(true), Some(false), Some(false)]);
    assert_eq!([400, 500].map(of), [None, None], "one that has ended, and a way without an end");
}
