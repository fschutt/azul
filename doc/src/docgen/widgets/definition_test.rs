use azul_core::xml::XmlNodeChild;
use serde_json::Value;

use super::definition;
use crate::docgen::test_support::{api, load};

/// The tree of an XML node as text: `tag[attribute=value,..](children)`, a text as `"text"`.
fn xml_tree(child: &XmlNodeChild, out: &mut String) {
    match child {
        XmlNodeChild::Text(t) => {
            let t = t.as_str().trim();
            if !t.is_empty() {
                out.push_str(&format!("{t:?}"));
            }
        }
        XmlNodeChild::Element(e) => {
            out.push_str(e.node_type.as_str());
            let mut attrs: Vec<(String, String)> = e
                .attributes
                .as_slice()
                .iter()
                .map(|p| (p.key.as_str().to_string(), p.value.as_str().to_string()))
                .collect();
            attrs.sort();
            out.push('[');
            for (k, v) in &attrs {
                out.push_str(&format!("{k}={v:?},"));
            }
            out.push_str("](");
            for c in e.children.as_ref() {
                // The white space between two elements is not a node of the tree.
                if matches!(c, XmlNodeChild::Text(t) if t.as_str().trim().is_empty()) {
                    continue;
                }
                xml_tree(c, out);
                out.push(' ');
            }
            out.push(')');
        }
    }
}

/// The tree of a JSON node in the same text.
fn json_tree(v: &Value, out: &mut String) {
    let kind = v["kind"].as_str().expect("every node has a kind");
    if kind == "text" {
        out.push_str(&format!("{:?}", v["text"].as_str().expect("a text")));
        return;
    }
    let tag = v["tag"].as_str().expect("a tag");
    match kind {
        "component" => out.push_str(&format!(
            "{}:{tag}",
            v["library"].as_str().expect("a library")
        )),
        "element" => out.push_str(tag),
        other => panic!("unknown node kind {other}"),
    }
    out.push('[');
    for (k, val) in v["attrs"].as_object().expect("attrs") {
        out.push_str(&format!("{k}={:?},", val.as_str().expect("a text value")));
    }
    out.push_str("](");
    for c in v["children"].as_array().expect("children") {
        json_tree(c, out);
        out.push(' ');
    }
    out.push(')');
}

#[test]
fn the_json_is_the_tree_of_the_xml() {
    let api = api();
    let catalog = load(&api);
    for w in catalog.widgets.iter().filter(|w| w.gap.is_none()) {
        let mut xml = String::new();
        for n in w.nodes(true).expect("the instance parses").iter() {
            xml_tree(n, &mut xml);
        }
        let text = definition::json_of(w).unwrap_or_else(|e| panic!("{e}"));
        let json: Value = serde_json::from_str(&text).expect("the JSON parses");
        let mut tree = String::new();
        json_tree(&json, &mut tree);
        assert_eq!(xml.trim(), tree, "{}: the JSON and the XML differ", w.class);
    }
}

#[test]
fn the_json_notes_every_field_of_the_widget() {
    let api = api();
    let catalog = load(&api);
    for w in catalog.widgets.iter().filter(|w| w.gap.is_none()) {
        let json: Value =
            serde_json::from_str(&definition::json_of(w).expect("prints")).expect("parses");
        let notes = json["notes"].as_object().expect("notes");
        for f in &w.fields {
            assert!(
                notes.contains_key(&f.xml_name()),
                "{}: no note for the field {}",
                w.class,
                f.name
            );
        }
    }
}

#[test]
fn the_xml_a_reader_copies_lowers_to_the_ir_of_the_snippets() {
    // The definition on the clipboard, with its comments, goes through the XML loader the
    // snippets are lowered from and gives the same IR.
    let api = api();
    let catalog = load(&api);
    for w in catalog.widgets.iter().filter(|w| w.gap.is_none()) {
        let parsed: Vec<XmlNodeChild> = azul_layout::xml::parse_xml_string(&w.documented_xml())
            .unwrap_or_else(|e| panic!("{}: the XML does not parse: {e}", w.class));
        let from_copy = catalog.lower(w, &parsed);
        let from_snippet = catalog.module(w, true).expect("lowers");
        assert_eq!(
            format!("{from_copy:?}"),
            format!("{from_snippet:?}"),
            "{}: the copied XML and the snippets lower differently",
            w.class
        );
    }
}

#[test]
fn the_tab_bar_gets_the_two_formats_after_the_languages() {
    let languages = definition::languages();
    let ids: Vec<&str> = languages.iter().map(|l| l.id.as_str()).collect();
    assert_eq!(ids, ["xml", "json"]);
    assert!(languages.iter().all(|l| l.dom));
}

#[test]
fn the_waveform_sample_has_a_thin_bar_for_every_few_pixels_of_its_stage() {
    // The bars share the width of the waveform equally, so a sample of five peaks is five blocks
    // as wide as a card; a recording's peaks are as many as the bars its picture fits.
    let xml = include_str!("../../../widgets/waveform.xml");
    let peaks = xml
        .split("name=\"peaks\" value=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("the waveform sample has a peaks field");
    let bars = peaks.split('|').count();
    assert!(bars >= 40, "the sample has {bars} peaks, so its bars are wider than a thumb");
}
