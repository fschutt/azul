use serde_json::json;

use super::*;

fn versions() -> Value {
    json!({"v": 1, "machines": [
        {"name": "desk", "azci": "0.2.0", "latest": "0.3.0", "state": "behind", "this_machine": true},
        {"name": "build-1", "azci": "0.2.0", "latest": "0.3.0", "state": "behind", "this_machine": false},
        {"name": "build-2", "azci": "0.3.0", "latest": "0.3.0", "state": "current", "this_machine": false},
        {"name": "build-3", "azci": null, "latest": null, "state": "offline", "why": "no route", "this_machine": false},
    ]})
}

#[test]
fn every_machine_is_a_part_and_the_ones_behind_can_be_updated() {
    let mut updates = Updates::default();
    updates.take(&Asked::Versions, &Ok(versions()));
    assert_eq!(updates.count(), 2);
    assert_eq!(button_words(&updates), "Updates (2)");
    assert_eq!(updates.parts[0].0.place, Where::ThisComputer);
    assert_eq!(updates.parts[3].0.offer, Offer::NoAnswer("no route".to_string()));
}

#[test]
fn how_it_ended_stays_when_the_versions_are_read_again() {
    let mut updates = Updates::default();
    updates.take(&Asked::Versions, &Ok(versions()));
    let ended = json!({"v": 1, "ok": false, "machines": [{"name": "build-1", "state": "old", "message": "the old azci runs again: no answer"}]});
    updates.take(&Asked::Change(vec!["azci@build-1".to_string()]), &Ok(ended));
    updates.take(&Asked::Versions, &Ok(versions()));
    assert_eq!(updates.parts[1].1, Progress::Ended { verdict: Verdict::WentBack, text: "the old azci runs again: no answer".to_string() });
    assert_eq!(updates.parts[0].1, Progress::Rests);
}

#[test]
fn the_end_on_this_machine_is_read_from_its_own_answer() {
    let done = json!({"v": 1, "end": "done", "tests": {"good": 5}});
    assert_eq!(end_of("azci@", &Ok(done)), Progress::Ended { verdict: Verdict::Good, text: "Updated: 5 tests passed".to_string() });
    let back = json!({"v": 1, "end": "went-back", "why": "the service: does not run"});
    assert!(matches!(end_of("azci@", &Ok(back)), Progress::Ended { verdict: Verdict::WentBack, .. }));
    assert_eq!(end_of("azci@", &Err("no network".to_string())), Progress::Ended { verdict: Verdict::Look, text: "no network".to_string() });
}
