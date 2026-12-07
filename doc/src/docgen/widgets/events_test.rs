use super::{load, path, sections, EventGroup};
use crate::api::ApiData;

fn api() -> ApiData {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("api.json");
    ApiData::from_str(&std::fs::read_to_string(path).expect("api.json")).expect("parses")
}

fn group(title: &str, events: &[&str]) -> EventGroup {
    EventGroup {
        title: title.to_string(),
        events: events.iter().map(|e| (*e).to_string()).collect(),
    }
}

#[test]
fn every_event_of_api_json_is_in_exactly_one_group() {
    let api = api();
    let version = api
        .get_version(api.get_latest_version_str().expect("a version"))
        .expect("version");
    let groups = load(&path()).unwrap_or_else(|e| panic!("{e}"));
    let sections = sections(version, &groups).unwrap_or_else(|e| panic!("{e}"));
    let rows: usize = sections.iter().map(|s| s.rows.len()).sum();
    assert!(rows >= 100, "{rows} events");
    // The basic events come first.
    let first = sections
        .iter()
        .find(|s| s.rows.iter().any(|r| r.name == "Click"))
        .expect("Click is in a group");
    assert!(first.rows.iter().any(|r| r.name == "MouseOver"));
    // `MouseDown` is a hover, a focus and a window event: one row, three scopes.
    let mouse_down = sections
        .iter()
        .flat_map(|s| s.rows.iter())
        .find(|r| r.name == "MouseDown")
        .expect("MouseDown");
    assert!(mouse_down.scopes.len() >= 3);
    assert!(mouse_down
        .scopes
        .iter()
        .any(|s| s.class == "HoverEventFilter"));
}

#[test]
fn an_event_in_no_group_or_in_two_fails() {
    let api = api();
    let version = api
        .get_version(api.get_latest_version_str().expect("a version"))
        .expect("version");
    let mut groups = load(&path()).unwrap_or_else(|e| panic!("{e}"));
    // Without the group that holds `Click`, the event is in no group.
    let without: Vec<EventGroup> = groups
        .iter()
        .map(|g| EventGroup {
            title: g.title.clone(),
            events: g.events.iter().filter(|e| *e != "Click").cloned().collect(),
        })
        .collect();
    let error = sections(version, &without).expect_err("Click is in no group");
    assert!(error.contains("the event Click is in no group"), "{error}");
    groups.push(group("Again", &["Click"]));
    let error = sections(version, &groups).expect_err("Click is in two groups");
    assert!(
        error.contains("the event Click is in several groups"),
        "{error}"
    );
    groups.pop();
    groups.push(group("Nothing", &["NoSuchEvent"]));
    let error = sections(version, &groups).expect_err("NoSuchEvent is no variant");
    assert!(error.contains("`NoSuchEvent`"), "{error}");
}
