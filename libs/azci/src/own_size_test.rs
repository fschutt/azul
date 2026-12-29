use super::*;
use crate::{
    job::{State, Status},
    own_limits::Limits,
};

fn two() -> Size {
    Size::of(vec![Less { what: What::Cpus, asked: 6, got: 3 }, Less { what: What::Memory, asked: 7168, got: 2000 }])
}

#[test]
fn what_a_job_got_less_of_is_the_same_after_a_file_and_after_a_report() {
    for size in [Size::AsAsked, two()] {
        assert_eq!(Size::of_tag(&size.tag()), size);
        assert_eq!(Size::of_json(&size.to_json()), size);
    }
    for wrong in ["", "cpus", "cpus 6", "cpus 6 3 1", "ram 6 3", "cpus x 3"] {
        assert_eq!(Size::of_tag(wrong), Size::AsAsked, "{wrong}");
    }
    for wrong in [json!(null), json!({"cpus": 3}), json!([{"what": "ram", "asked": 6, "got": 3}]), json!([{"what": "cpus", "asked": "6", "got": 3}])] {
        assert_eq!(Size::of_json(&wrong), Size::AsAsked, "{wrong}");
    }
}

#[test]
fn the_names_are_those_of_a_setting_in_the_order_of_the_limits() {
    let text = What::ALL.map(What::name).iter().enumerate().map(|(at, name)| format!("{name}={}", at + 1)).collect::<Vec<_>>().join(" ");
    assert_eq!(Limits::small().with(&text).unwrap().text(), text);
}

#[test]
fn a_job_that_failed_says_that_it_ran_with_less_and_one_that_passed_does_not() {
    let of = |status, size| State::parse(&State { size, exit: Some(1), started_ms: 1000, ended_ms: 3500, ..State::new(status) }.to_text()).unwrap();
    let failed = of(Status::Failed, two());
    assert_eq!(failed.size, two());
    assert_eq!(failed.describe(), "failed (exit 1), 2.5 s, ran with less than asked for: cpus 3 instead of 6, memory 2000 instead of 7168 MB");
    assert_eq!(of(Status::Failed, Size::AsAsked).describe(), "failed (exit 1), 2.5 s");
    assert_eq!(of(Status::Passed, two()).describe(), "passed, 2.5 s");
}
