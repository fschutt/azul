use std::collections::BTreeSet;

use indexmap::IndexMap;

use super::{load, path, repeats_name, resolve, signature, File, Method, CLASS};
use crate::{
    api::{ApiData, FunctionData, VersionData},
    docgen::widgets::{catalog::first_sentence, events::event_names},
};

fn api() -> ApiData {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("api.json");
    ApiData::from_str(&std::fs::read_to_string(path).expect("api.json")).expect("parses")
}

fn with_version<T>(f: impl FnOnce(&VersionData) -> T) -> T {
    let api = api();
    let version = api
        .get_version(api.get_latest_version_str().expect("a version"))
        .expect("version");
    f(version)
}

fn file(related: &[(&str, &[&str])], none: &[&str]) -> File {
    File {
        related: related
            .iter()
            .map(|(e, names)| {
                (
                    (*e).to_string(),
                    names.iter().map(|n| (*n).to_string()).collect(),
                )
            })
            .collect::<IndexMap<_, _>>(),
        none: none.iter().map(|n| (*n).to_string()).collect(),
    }
}

fn events(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|n| (*n).to_string()).collect()
}

fn the_file() -> File {
    load(&path()).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn every_event_of_api_json_has_a_list_or_an_explicit_none() {
    with_version(|version| {
        let all = event_names(version);
        let file = the_file();
        let related = resolve(version, &file, &all).unwrap_or_else(|e| panic!("{e}"));
        let stats = related.stats();
        // the file names every event once: a list, or `none`
        assert_eq!(stats.events, all.len(), "{stats:?}");
        assert_eq!(stats.with_methods + stats.without, all.len());
        assert_eq!(stats.with_methods, file.related.len());
        assert_eq!(stats.without, file.none.len());
        for event in &all {
            let listed = file.related.contains_key(event);
            let none = file.none.contains(event);
            assert!(listed != none, "{event}: in a list and in `none`, or in neither");
        }
        // the families of the brief are all there
        for event in [
            "PenDown", "MouseDown", "TouchStart", "Scroll", "VirtualKeyDown", "FocusReceived",
            "Resized", "DroppedFile", "HoveredFile", "Click",
        ] {
            assert!(!related.of(event).is_empty(), "{event} has no methods");
        }
        assert!(stats.methods >= 100, "{stats:?}");
        // the numbers of the report: `cargo test ... -- --nocapture`
        println!(
            "related: {} events, {} with methods, {} with none, {} different methods, {} listed, {} without a doc in api.json",
            stats.events, stats.with_methods, stats.without, stats.methods, stats.entries, stats.no_doc
        );
        for m in related.without_doc() {
            println!("no doc: {}{}", m.name, m.signature);
        }
        assert_eq!(related.without_doc().len(), stats.no_doc);
    });
}

#[test]
fn a_name_that_is_no_method_of_callback_info_fails() {
    with_version(|version| {
        let error = resolve(
            version,
            &file(&[("PenDown", &["get_pen_pressure", "get_pen_pressur"])], &["Click"]),
            &events(&["PenDown", "Click"]),
        )
        .expect_err("a misspelt name");
        assert!(
            error.contains("`get_pen_pressur` under PenDown is no method of CallbackInfo"),
            "{error}"
        );
        // a name of another class does not count
        let error = resolve(
            version,
            &file(&[("PenDown", &["create"])], &["Click"]),
            &events(&["PenDown", "Click"]),
        )
        .expect_err("not a method of CallbackInfo");
        assert!(error.contains("`create` under PenDown"), "{error}");
    });
}

#[test]
fn an_event_with_no_list_and_no_none_fails() {
    with_version(|version| {
        let error = resolve(
            version,
            &file(&[("PenDown", &["get_pen_pressure"])], &[]),
            &events(&["PenDown", "Click"]),
        )
        .expect_err("Click has no entry");
        assert!(error.contains("the event Click has no entry"), "{error}");
    });
}

#[test]
fn an_empty_list_a_list_and_none_together_and_an_unknown_event_fail() {
    with_version(|version| {
        let all = events(&["PenDown", "Click"]);
        let error = resolve(version, &file(&[("PenDown", &[]), ("Click", &["get_hit_node"])], &[]), &all)
            .expect_err("an empty list");
        assert!(error.contains("PenDown has an empty list"), "{error}");
        let error = resolve(
            version,
            &file(&[("PenDown", &["get_pen_state"]), ("Click", &["get_hit_node"])], &["Click"]),
            &all,
        )
        .expect_err("a list and none");
        assert!(error.contains("Click is in a list and in `none`"), "{error}");
        let error = resolve(
            version,
            &file(&[("PenDown", &["get_pen_state"]), ("NoSuchEvent", &["get_hit_node"])], &["Click"]),
            &all,
        )
        .expect_err("an unknown event");
        assert!(error.contains("`NoSuchEvent`"), "{error}");
        let error = resolve(
            version,
            &file(&[("PenDown", &["get_pen_state"])], &["Click", "Click", "Nope"]),
            &all,
        )
        .expect_err("none twice");
        assert!(error.contains("Click is twice in `none`") && error.contains("`Nope` of `none`"), "{error}");
    });
}

#[test]
fn the_same_method_twice_under_one_event_fails() {
    with_version(|version| {
        let error = resolve(
            version,
            &file(&[("PenDown", &["get_pen_state", "get_pen_pressure", "get_pen_state"])], &["Click"]),
            &events(&["PenDown", "Click"]),
        )
        .expect_err("a name twice");
        assert!(error.contains("get_pen_state is twice under PenDown"), "{error}");
    });
}

#[test]
fn the_file_of_the_repository_names_no_method_twice_and_holds_names_only() {
    let file = the_file();
    for (event, names) in &file.related {
        let set: BTreeSet<&String> = names.iter().collect();
        assert_eq!(set.len(), names.len(), "{event} names a method twice");
        for name in names {
            assert!(
                name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
                "`{name}` under {event} is no method name"
            );
        }
        assert!(names.len() <= 8, "{event} lists {} methods: keep to the few a reader needs", names.len());
    }
    // the file has no key but `related` and `none`, and the loader refuses a text field of its own
    let with_text = "[related]\nPenDown = [\"get_pen_pressure\"]\n[text]\nget_pen_pressure = \"Pressure.\"\n";
    assert!(toml::from_str::<File>(with_text).is_err(), "the loader takes names only");
}

#[test]
fn the_doc_of_a_method_is_the_first_sentence_of_api_json_and_nothing_typed_here() {
    with_version(|version| {
        let related = resolve(version, &the_file(), &event_names(version))
            .unwrap_or_else(|e| panic!("{e}"));
        let (_, _, class) = version.find_class(CLASS).expect("CallbackInfo");
        let functions = class.functions.as_ref().expect("methods");
        let mut seen = 0;
        for event in event_names(version) {
            for m in related.of(&event) {
                let f = &functions[&m.name];
                let expected = f.doc.as_deref().map(first_sentence).unwrap_or_default();
                assert!(
                    m.doc == expected || (m.doc.is_empty() && repeats_name(&m.name, &expected)),
                    "{}: `{}` is not the first sentence of api.json: `{expected}`",
                    m.name,
                    m.doc
                );
                assert_eq!(m.signature, signature(f), "{}", m.name);
                seen += 1;
            }
        }
        assert!(seen > 300, "{seen} entries");
    });
}

#[test]
fn no_doc_text_of_api_json_is_typed_in_the_generator_the_page_or_the_data() {
    // The text of a method lives only in api.json: the sentence of every method of CallbackInfo
    // is in none of the files that build the page.
    let sources = [
        ("related.rs", include_str!("related.rs")),
        ("events.rs", include_str!("events.rs")),
        ("page.rs", include_str!("page.rs")),
        ("mod.rs", include_str!("mod.rs")),
        ("docs-widgets.js", include_str!("../../../templates/docs-widgets.js")),
        ("docs-widgets.css", include_str!("../../../templates/docs-widgets.css")),
        ("related.toml", include_str!("../../../widgets/related.toml")),
        ("events.toml", include_str!("../../../widgets/events.toml")),
    ];
    with_version(|version| {
        let (_, _, class) = version.find_class(CLASS).expect("CallbackInfo");
        let mut checked = 0;
        for (name, f) in class.functions.as_ref().expect("methods") {
            let sentence = f.doc.as_deref().map(first_sentence).unwrap_or_default();
            if sentence.chars().count() < 30 {
                continue;
            }
            checked += 1;
            for (file, text) in sources {
                assert!(
                    !text.contains(&sentence),
                    "the doc of {name} is typed in {file}: `{sentence}`"
                );
            }
        }
        assert!(checked > 300, "{checked} docs checked");
    });
}

#[test]
fn a_doc_that_only_repeats_the_name_is_no_doc() {
    for (name, doc) in [
        ("get_current_mouse_state", "Get current mouse state"),
        ("get_previous_window_flags", "Get previous window flags."),
        ("clear_focus_for_seat", "Clear focus for the seat."),
        ("get_dropped_file", ""),
    ] {
        assert!(repeats_name(name, doc), "{name}: `{doc}`");
    }
    for (name, doc) in [
        ("get_pen_pressure", "Get current pen pressure (0.0 to 1.0)"),
        ("get_hit_node", "Get the DOM node that was hit by the event that triggered this callback"),
        ("get_timer", "Get a reference to a timer"),
    ] {
        assert!(!repeats_name(name, doc), "{name}: `{doc}`");
    }
}

#[test]
fn the_signature_comes_from_the_arguments_and_the_return_type_of_api_json() {
    with_version(|version| {
        let (_, _, class) = version.find_class(CLASS).expect("CallbackInfo");
        let functions = class.functions.as_ref().expect("methods");
        assert_eq!(signature(&functions["get_pen_pressure"]), "(&self) -> OptionF32");
        assert_eq!(
            signature(&functions["set_drag_data"]),
            "(&mut self, mime_type: String, data: U8Vec)"
        );
        assert_eq!(
            signature(&functions["get_scroll_delta"]),
            "(&self, dom_id: DomId, node_id: NodeId) -> OptionLogicalPosition"
        );
    });
    assert_eq!(signature(&FunctionData::default()), "()");
}

#[test]
fn a_method_without_a_doc_says_so() {
    let m = Method {
        name: "get_current_mouse_state".to_string(),
        doc: String::new(),
        signature: "(&self) -> MouseState".to_string(),
    };
    assert!(m.has_no_doc());
}
