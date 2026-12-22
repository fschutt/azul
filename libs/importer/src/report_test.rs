use super::*;
use crate::{
    model::Why,
    run,
    testing::{borrowed, takeout, Bed},
};
use azul_appkit::job::Token;

#[test]
fn the_report_names_what_is_missing_first_and_adds_up_equal_lines() {
    let left = vec![Left::one("b", Why::LinksKept), Left::one("a", Why::Trashed), Left::many("a", Why::Trashed, 2), Left::one("a", Why::Link)];
    let merged = merged(&left);
    assert_eq!(merged, vec![Left::one("a", Why::Link), Left::many("a", Why::Trashed, 3), Left::one("b", Why::LinksKept)]);
    assert_eq!(numbers(&left), (4, 1));
}

#[test]
fn every_line_of_the_plan_and_the_run_is_in_the_text() {
    let bed = Bed::new("report");
    let zip = bed.zip("t.zip", &borrowed(&takeout()));
    let (mut bundle, mut plan) = bed.plan(&[zip], &[Kind::Notes]);
    plan.left.push(Left::one("lonely.txt", Why::UnsafeName));
    let mut outcome = run::apply(&plan, &mut bundle, &bed.places, "test", false, &Token::free()).unwrap();
    outcome.left.push(Left::one("Late", Why::NotReached));
    let said = text(&plan, Some(&outcome), &|t| t.to_string());
    for needle in ["Google Keep", "azimport-kind-notes(count=2)", "lonely.txt: azimport-why-unsafe-name", "Late: azimport-why-not-reached", "AzTasks: azimport-kind-tasks(count=3)"] {
        assert!(said.contains(needle), "{needle} not in\n{said}");
    }
}
