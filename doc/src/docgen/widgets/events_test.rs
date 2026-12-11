use super::{bullets, load, path, sections, Bullet, EventGroup, Filter};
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

/// The names of a bullet as the page prints them.
fn names_of(bullet: &Bullet) -> Vec<String> {
    bullet.names().into_iter().map(|(_, text)| text).collect()
}

fn filter(class: &str, variant: &str, doc: &str) -> Filter {
    Filter {
        class: class.to_string(),
        variant: variant.to_string(),
        doc: doc.to_string(),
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
    let filters: Vec<&Filter> = sections
        .iter()
        .flat_map(|s| s.bullets.iter())
        .flat_map(|b| b.filters.iter())
        .collect();
    assert!(filters.len() >= 100, "{} filters", filters.len());
    // The basic events come first.
    let first = sections
        .iter()
        .find(|s| {
            s.bullets
                .iter()
                .flat_map(|b| b.filters.iter())
                .any(|f| f.variant == "Click")
        })
        .expect("Click is in a group");
    assert!(first
        .bullets
        .iter()
        .flat_map(|b| b.filters.iter())
        .any(|f| f.variant == "MouseOver"));
    // `MouseDown` is a hover, a focus and a window event: three filters, each with its own
    // description, so each in a bullet of its own.
    let mouse_down: Vec<&&Filter> = filters
        .iter()
        .filter(|f| f.variant == "MouseDown")
        .collect();
    assert!(mouse_down.len() >= 3);
    assert!(mouse_down.iter().any(|f| f.class == "HoverEventFilter"));
    assert!(mouse_down.iter().all(|f| !f.doc.is_empty()));
}

#[test]
fn every_filter_of_a_group_is_in_exactly_one_bullet_and_no_bullet_is_empty() {
    let api = api();
    let version = api
        .get_version(api.get_latest_version_str().expect("a version"))
        .expect("version");
    let groups = load(&path()).unwrap_or_else(|e| panic!("{e}"));
    let sections = sections(version, &groups).unwrap_or_else(|e| panic!("{e}"));
    for s in &sections {
        let mut seen = std::collections::BTreeSet::new();
        for b in &s.bullets {
            assert!(!b.filters.is_empty(), "an empty bullet in {}", s.title);
            for f in &b.filters {
                assert_eq!(
                    f.doc, b.doc,
                    "{}::{} is under a description that is not its own",
                    f.class, f.variant
                );
                assert!(
                    seen.insert((&f.class, &f.variant)),
                    "{}::{} twice in {}",
                    f.class,
                    f.variant,
                    s.title
                );
            }
        }
    }
    // The group of the enums holds the six variants of `EventFilter`, one description each.
    let enums = sections
        .iter()
        .find(|s| s.title == "Where it fires")
        .expect("the group of the enums");
    assert_eq!(names_of(&enums.bullets[0]), vec!["EventFilter::Hover"]);
}

#[test]
fn filters_with_one_description_are_one_bullet_in_the_order_of_the_first() {
    let out = bullets(vec![
        filter("EventFilter", "Hover", "Fires over the element."),
        filter("EventFilter", "Focus", "Fires on the focused element."),
        filter("EventFilter", "Window", "Fires over the element."),
        filter("EventFilter", "Component", "Fires over the element."),
        filter("EventFilter", "External", "Fires on external sources."),
    ]);
    // The bullet of the first filter stays first, its other members join it, and the filter with
    // its own description keeps its place after it.
    assert_eq!(out.len(), 3);
    assert_eq!(out[0].doc, "Fires over the element.");
    assert_eq!(
        names_of(&out[0]),
        vec!["EventFilter::Hover", "::Window", "::Component"]
    );
    assert_eq!(names_of(&out[1]), vec!["EventFilter::Focus"]);
    assert_eq!(names_of(&out[2]), vec!["EventFilter::External"]);
}

#[test]
fn a_filter_with_its_own_description_is_one_bullet_with_its_full_name() {
    let out = bullets(vec![filter(
        "HoverEventFilter",
        "MouseOver",
        "Mouse moved over the element.",
    )]);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].filters.len(), 1);
    assert_eq!(names_of(&out[0]), vec!["HoverEventFilter::MouseOver"]);
    assert_eq!(out[0].names()[0].0, "HoverEventFilter");
}

#[test]
fn the_name_is_short_only_while_the_enum_stays_the_same() {
    let out = bullets(vec![
        filter("HoverEventFilter", "Play", "Media playback started."),
        filter("HoverEventFilter", "Pause", "Media playback started."),
        filter("WindowEventFilter", "Play", "Media playback started."),
        filter("WindowEventFilter", "Pause", "Media playback started."),
    ]);
    assert_eq!(out.len(), 1);
    assert_eq!(
        names_of(&out[0]),
        vec![
            "HoverEventFilter::Play",
            "::Pause",
            "WindowEventFilter::Play",
            "::Pause"
        ]
    );
}

#[test]
fn filters_without_a_description_are_not_taken_for_one_description() {
    let out = bullets(vec![
        filter("EventFilter", "Hover", ""),
        filter("EventFilter", "Focus", ""),
    ]);
    assert_eq!(out.len(), 2);
    assert_eq!(names_of(&out[0]), vec!["EventFilter::Hover"]);
    assert_eq!(names_of(&out[1]), vec!["EventFilter::Focus"]);
}

#[test]
fn no_filters_are_no_bullets() {
    assert!(bullets(Vec::new()).is_empty());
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
