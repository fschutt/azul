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
