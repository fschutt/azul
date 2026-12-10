//! The definition of a widget as the page offers it to copy, in the two entries of the language
//! bar that are no programming language: XML and JSON.
//!
//! Both come from the complete instance of the catalog (`Widget::instance_xml(true)`), the tree
//! the snippets are lowered from, so neither can drift from the code. The XML is
//! `Widget::documented_xml`: a comment per field with its type, default and note, then the
//! instance with every field at its sample or default. The JSON is the same tree in the node
//! format of the AzBuilder project files (`BuilderNode::from_json`, `layout/src/e2e/builder.rs`):
//! `kind` (`component`, `element` or `text`), `library`, `tag`, `attrs` and `children`. That is
//! the one JSON document format azul reads; the `notes` of the root are the comments of the XML,
//! which JSON has no place for.

use std::collections::BTreeMap;

use azul_core::xml::XmlNodeChild;
use serde_json::{Map, Value};

use super::{catalog::Widget, snippets::Language};

/// The two entries of the language bar that print the definition.
#[must_use]
pub fn languages() -> Vec<Language> {
    [("xml", "XML", "markup"), ("json", "JSON", "json")]
        .into_iter()
        .map(|(id, name, highlight)| Language {
            id: id.to_string(),
            name: name.to_string(),
            highlight: highlight.to_string(),
            dom: true,
            format: true,
            note: String::new(),
        })
        .collect()
}

/// The JSON node of `child`; `None` for the white space between elements.
fn node(child: &XmlNodeChild) -> Option<Value> {
    match child {
        XmlNodeChild::Text(text) => {
            let text = text.as_str().trim();
            (!text.is_empty()).then(|| {
                let mut m = Map::new();
                m.insert("kind".to_string(), Value::String("text".to_string()));
                m.insert("text".to_string(), Value::String(text.to_string()));
                Value::Object(m)
            })
        }
        XmlNodeChild::Element(e) => {
            let name = e.node_type.as_str();
            let mut m = Map::new();
            match name.split_once(':') {
                Some((library, tag)) => {
                    m.insert("kind".to_string(), Value::String("component".to_string()));
                    m.insert("library".to_string(), Value::String(library.to_string()));
                    m.insert("tag".to_string(), Value::String(tag.to_string()));
                }
                None => {
                    m.insert("kind".to_string(), Value::String("element".to_string()));
                    m.insert("tag".to_string(), Value::String(name.to_string()));
                }
            }
            let attrs: BTreeMap<String, Value> = e
                .attributes
                .as_slice()
                .iter()
                .map(|pair| {
                    (
                        pair.key.as_str().to_string(),
                        Value::String(pair.value.as_str().to_string()),
                    )
                })
                .collect();
            m.insert(
                "attrs".to_string(),
                Value::Object(attrs.into_iter().collect()),
            );
            m.insert(
                "children".to_string(),
                Value::Array(e.children.as_ref().iter().filter_map(node).collect()),
            );
            Some(Value::Object(m))
        }
    }
}

/// The JSON of the complete instance of `widget`.
///
/// # Errors
/// The instance is no XML, or has not exactly one root.
pub fn json_of(widget: &Widget) -> Result<String, String> {
    let nodes = widget.nodes(true)?;
    let mut roots: Vec<Value> = nodes.iter().filter_map(node).collect();
    let (Some(Value::Object(mut root)), true) = (roots.pop(), roots.is_empty()) else {
        return Err(format!(
            "{}: the instance has no single root element",
            widget.class
        ));
    };
    let notes: Map<String, Value> = widget
        .field_notes()
        .into_iter()
        .map(|(name, head, note)| (name, Value::String(format!("{head}. {note}"))))
        .collect();
    root.insert("notes".to_string(), Value::Object(notes));
    serde_json::to_string_pretty(&Value::Object(root)).map_err(|e| format!("json: {e}"))
}
