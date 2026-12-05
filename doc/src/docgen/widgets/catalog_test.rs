use azul_core::dom::Dom;

use super::{
    catalog::{self, Catalog},
    def, eval, snippets,
};
use crate::api::{ApiData, VersionData};

fn api() -> ApiData {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("api.json");
    let text = std::fs::read_to_string(&path).expect("api.json");
    ApiData::from_str(&text).expect("api.json parses")
}

fn load(api: &ApiData) -> Catalog {
    let version = api
        .get_version(api.get_latest_version_str().expect("a version"))
        .expect("the latest version");
    let defs = def::load_defs(&def::defs_dir()).unwrap_or_else(|e| panic!("{e}"));
    catalog::build(version, &defs).unwrap_or_else(|e| panic!("{e}"))
}

/// The Dom of a widget as text: what a node is, its style, flags, accessibility and the events
/// its callbacks listen to, down the tree. Two Doms built separately are equal when this is.
/// `Dom` itself is not comparable that way: every callback carries its own `RefAny`, and two
/// of those are never equal.
fn shape(dom: &Dom) -> String {
    fn walk(dom: &Dom, out: &mut String) {
        let events: Vec<String> = dom
            .root
            .callbacks
            .as_ref()
            .iter()
            .map(|c| format!("{:?}", c.event))
            .collect();
        out.push_str(&format!(
            "[{:?} {:?} {:?} {:?} {events:?} {:?}",
            dom.root.node_type, dom.root.style, dom.root.flags, dom.root.accessibility, dom.css
        ));
        for child in dom.children.as_ref() {
            walk(child, out);
        }
        out.push(']');
    }
    let mut out = String::new();
    walk(dom, &mut out);
    // The addresses a `Debug` prints (an image, a function) differ from build to build.
    let mut masked = String::with_capacity(out.len());
    let mut rest = out.as_str();
    while let Some(at) = rest.find("0x") {
        masked.push_str(&rest[..at + 2]);
        rest = rest[at + 2..].trim_start_matches(|c: char| c.is_ascii_hexdigit());
    }
    masked.push_str(rest);
    masked
}

fn dom_of(catalog: &Catalog, w: &catalog::Widget, full: bool) -> String {
    let module = catalog
        .module(w, full)
        .unwrap_or_else(|e| panic!("{}: {e}", w.class));
    shape(&eval::eval_dom(&module).unwrap_or_else(|e| panic!("{}: {e}", w.class)))
}

#[test]
fn a_class_name_becomes_its_tag() {
    assert_eq!(catalog::kebab("Button"), "button");
    assert_eq!(catalog::kebab("ProgressBar"), "progress-bar");
    assert_eq!(catalog::kebab("ToDoBar"), "to-do-bar");
    assert_eq!(
        catalog::kebab("DateTimeLocalPicker"),
        "date-time-local-picker"
    );
    assert_eq!(catalog::file_stem("DropDown"), "drop_down");
}

#[test]
fn a_note_is_the_first_sentence_of_the_docs() {
    let lines = |s: &[&str]| s.iter().map(|l| (*l).to_string()).collect::<Vec<_>>();
    assert_eq!(
        catalog::first_sentence(&lines(&["Creates a button.", "More text."])),
        "Creates a button."
    );
    assert_eq!(
        catalog::first_sentence(&lines(&["Text of the", "label, e.g. `\"a. b\"`. Second."])),
        "Text of the label, e.g. `\"a. b\"`."
    );
    assert_eq!(
        catalog::first_sentence(&lines(&["No full stop"])),
        "No full stop"
    );
    assert_eq!(catalog::first_sentence(&lines(&[])), "");
}

#[test]
fn a_definition_file_names_its_class_fields_and_omissions() {
    let d = def::parse_def(
        "button.xml",
        r#"<widget class="Button" stage="320x80">
             <field name="label" value="Save"/>
             <field name="button_type"/>
             <omit name="theme" reason="The style toggle sets it."/>
           </widget>"#,
    )
    .expect("parses");
    assert_eq!(d.class, "Button");
    assert_eq!(d.constructor, "create");
    assert_eq!(d.stage, (320, 80));
    assert_eq!(d.fields.len(), 2);
    assert_eq!(d.fields[0].value.as_deref(), Some("Save"));
    assert_eq!(d.fields[1].value, None);
    assert_eq!(d.omits[0].name, "theme");
}

#[test]
fn a_broken_definition_file_says_what_is_wrong() {
    let err = |text: &str| def::parse_def("x.xml", text).expect_err("fails");
    assert!(err("<widget><field name=\"a\"/></widget>").contains("no class"));
    assert!(err("<widget class=\"A\"><field/></widget>").contains("no name"));
    assert!(
        err("<widget class=\"A\"><field name=\"a\"/><field name=\"a\"/></widget>")
            .contains("twice")
    );
    assert!(err("<widget class=\"A\"><omit name=\"a\"/></widget>").contains("no reason"));
    assert!(err("<widget class=\"A\"><what/></widget>").contains("unknown element"));
    assert!(err("<widget class=\"A\" stage=\"big\"/>").contains("stage"));
    assert!(err("<other/>").contains("no <widget>"));
}

#[test]
fn every_widget_of_api_json_has_one_definition_and_every_definition_a_widget() {
    let api = api();
    let _ = load(&api);
}

#[test]
fn the_widget_list_is_read_from_api_json() {
    let api = api();
    let version: &VersionData = api
        .get_version(api.get_latest_version_str().expect("a version"))
        .expect("version");
    let classes = catalog::widget_classes(version);
    assert!(classes.len() >= 100, "{} widgets", classes.len());
    assert!(classes.iter().any(|c| c == "Button"));
    // `NodeGraph` builds a `Dom` but has no constructor in api.json: no binding can make one.
    assert!(!classes.iter().any(|c| c == "NodeGraph"));
}

#[test]
fn the_defaults_the_xml_shows_are_the_defaults_of_the_widget() {
    // The complete instance sets every field to its shown default; the minimal one sets none.
    // If a shown default were wrong, the two Doms would differ.
    let api = api();
    let catalog = load(&api);
    let mut wrong = Vec::new();
    for w in catalog.widgets.iter().filter(|w| w.gap.is_none()) {
        let mut bare = w.clone();
        for f in bare.fields.iter_mut().filter(|f| !f.ctor_arg) {
            f.value = None;
        }
        let nothing = dom_of(&catalog, &bare, false);
        // One field at a time: the instance with only this field set to its shown default.
        for (i, f) in bare.fields.iter().enumerate() {
            if f.ctor_arg || f.ty.is_child() || f.default.is_none() {
                continue;
            }
            let mut one = bare.clone();
            for (j, g) in one.fields.iter_mut().enumerate() {
                if g.ctor_arg || g.ty.is_child() {
                    continue;
                }
                if j != i {
                    g.default = None;
                }
            }
            if dom_of(&catalog, &one, true) != nothing {
                wrong.push(format!(
                    "{}.{} (shown default {:?})",
                    w.class,
                    f.name,
                    f.default.as_deref().unwrap_or_default()
                ));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "the shown default differs from the widget's for {} fields:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

#[test]
fn every_widget_prints_in_every_language_that_prints_a_dom() {
    let api = api();
    let catalog = load(&api);
    let languages = snippets::languages();
    assert!(languages.iter().filter(|l| l.dom).count() >= 20);
    assert!(languages.iter().any(|l| !l.dom && !l.note.is_empty()));
    let mut limited: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    let mut failures: Vec<String> = Vec::new();
    for w in catalog.widgets.iter().filter(|w| w.gap.is_none()) {
        let module = catalog.module(w, false).expect("lowers");
        let printed = snippets::print_all(&module);
        assert_eq!(printed.len(), languages.len());
        for ((id, snippet), lang) in printed.iter().zip(&languages) {
            assert_eq!(id, &lang.id);
            match snippet {
                snippets::Snippet::Code(code) => {
                    assert!(lang.dom, "{id} printed code without a DOM");
                    let plain = |s: &str| {
                        s.chars()
                            .filter(|c| c.is_ascii_alphanumeric())
                            .collect::<String>()
                            .to_lowercase()
                    };
                    if !plain(code).contains(&plain(&w.class)) {
                        failures.push(format!(
                            "the {id} snippet of {} does not name the widget:\n{code}",
                            w.class
                        ));
                    }
                }
                snippets::Snippet::NoDom => assert!(!lang.dom),
                snippets::Snippet::Limited(reason) => {
                    assert!(lang.dom, "{id} has no DOM printer and limits");
                    assert!(!reason.is_empty());
                    *limited.entry(id.clone()).or_insert(0usize) += 1;
                }
            }
        }
    }
    for (id, n) in &limited {
        println!("[snippets] the {id} printer cannot print {n} widgets");
    }
    assert!(
        failures.is_empty(),
        "{} failures, the first ones:\n{}",
        failures.len(),
        failures
            .iter()
            .take(5)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n---\n")
    );
}

#[test]
fn every_card_links_to_an_entry_of_the_api_page() {
    let api = api();
    let latest = api.get_latest_version_str().expect("a version").to_string();
    let page = crate::docgen::apidocs::generate_api_html(&api, &latest);
    let catalog = load(&api);
    let missing: Vec<&str> = catalog
        .widgets
        .iter()
        .filter(|w| !page.contains(&format!("id=\"st.{}\"", w.class)))
        .map(|w| w.class.as_str())
        .collect();
    assert!(
        missing.is_empty(),
        "the API page has no entry for {missing:?}"
    );
}

#[test]
fn the_xml_a_reader_copies_is_xml_and_says_every_field() {
    let api = api();
    let catalog = load(&api);
    for w in catalog.widgets.iter().filter(|w| w.gap.is_none()) {
        let text = w.documented_xml();
        let nodes = azul_layout::xml::parse_xml_string(&text)
            .unwrap_or_else(|e| panic!("the XML of {} does not parse: {e}\n{text}", w.class));
        let roots = nodes.iter().filter(|n| n.as_element().is_some()).count();
        assert_eq!(roots, 1, "{}: one root element", w.class);
        for f in &w.fields {
            assert!(
                text.contains(&format!("<!-- {} (", f.xml_name())),
                "{}: no note for the field {}",
                w.class,
                f.name
            );
        }
    }
}

#[test]
fn no_widget_is_left_without_code() {
    // A widget the page cannot build needs a constructor in api.json for the types it takes,
    // not a note on its card.
    let api = api();
    let catalog = load(&api);
    let gaps: Vec<&str> = catalog
        .widgets
        .iter()
        .filter(|w| w.gap.is_some())
        .map(|w| w.class.as_str())
        .collect();
    assert!(gaps.is_empty(), "widgets without code: {}", gaps.join(", "));
}

#[test]
fn a_live_widget_has_code_and_a_reason_for_having_no_picture() {
    let api = api();
    let catalog = load(&api);
    let live: Vec<&str> = catalog
        .widgets
        .iter()
        .filter(|w| w.live.is_some())
        .map(|w| w.class.as_str())
        .collect();
    for class in [
        "CameraWidget",
        "MicrophoneWidget",
        "ScreenCaptureWidget",
        "VideoWidget",
        "MapWidget",
    ] {
        assert!(
            live.contains(&class),
            "{class} reads live input: mark it <live>"
        );
    }
    for w in catalog.widgets.iter().filter(|w| w.live.is_some()) {
        assert!(
            catalog.module(w, false).is_ok(),
            "{} has no code to print",
            w.class
        );
    }
}
