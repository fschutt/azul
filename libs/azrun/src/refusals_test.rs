use super::*;

#[test]
fn each_kind_is_counted_and_a_flood_of_kinds_ends_in_the_sum() {
    let refusals = Refusals::default();
    assert_eq!(refusals.view(), json!({ "all": 0, "kinds": [] }));
    assert_eq!([Refused::Socket(38), Refused::Socket(38), Refused::Namespace].map(|one| refusals.heard(one)), [Heard::First, Heard::Again, Heard::First]);
    assert_eq!(refusals.view(), json!({ "all": 3, "kinds": [{ "kind": "socket", "number": 38, "name": null, "times": 2 }, { "kind": "namespace", "number": null, "name": null, "times": 1 }] }));
    for number in 0..1000 {
        let _ = refusals.heard(Refused::Call(number));
    }
    assert_eq!((refusals.view()["all"].as_u64(), refusals.view()["kinds"].as_array().map(Vec::len)), (Some(1003), Some(MOST_KINDS)));
}
