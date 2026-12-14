//! The dictionaries the script loads: `/i18n/<code>/<area>.json`.
//!
//! A message is a JSON string, or an array of parts when it has variables, a plural or markup:
//!
//! | part | meaning |
//! |---|---|
//! | `"text"` | literal |
//! | `{"v":"n"}` | the variable `n` |
//! | `{"s":"n","k":{"one":[...],"other":[...]},"d":"other"}` | a plural on the number `n`, `d` the default case |
//! | `{"e":"a","n":"docs","c":[...]}` | the anchor of the English page named `docs`, with new children |
//! | `{"e":"code","c":[...]}`, `em`, `strong` | an inline element |
//! | `{"e":"br"}` | a break |
//!
//! Terms are written out at build time, so a name is already text. The header `_` carries the language and its direction.

use serde_json::{json, Map, Value};

use super::{
    catalog::Catalog,
    langs::Language,
    message::{Part, Tag},
};

/// A message as JSON: a string when it is one text, else an array of parts.
pub fn parts_json(parts: &[Part]) -> Value {
    if let [Part::Text(text)] = parts {
        return Value::String(text.clone());
    }
    Value::Array(parts.iter().map(part_json).collect())
}

fn part_json(part: &Part) -> Value {
    match part {
        Part::Text(text) => Value::String(text.clone()),
        Part::Var(name) => json!({ "v": name }),
        Part::Select { var, cases, default } => {
            let mut keys = Map::new();
            for (key, case) in cases {
                keys.insert(key.clone(), Value::Array(case.iter().map(part_json).collect()));
            }
            json!({ "s": var, "k": Value::Object(keys), "d": default })
        }
        Part::Elem { tag, name, children } => {
            let mut map = Map::new();
            map.insert("e".to_string(), json!(tag.name()));
            if *tag == Tag::A {
                map.insert("n".to_string(), json!(name.clone().unwrap_or_default()));
            }
            map.insert("c".to_string(), Value::Array(children.iter().map(part_json).collect()));
            Value::Object(map)
        }
        Part::Br => json!({ "e": "br" }),
    }
}

/// The areas of a catalog, in order.
pub fn areas(catalog: &Catalog) -> Vec<String> {
    catalog.areas().into_iter().collect()
}

/// The dictionary of one area of a language, as the text of the file.
pub fn dictionary(catalog: &Catalog, language: &Language, area: &str) -> String {
    let mut map = Map::new();
    map.insert(
        "_".to_string(),
        json!({ "lang": language.code, "dir": language.dir }),
    );
    for (key, message) in &catalog.messages {
        if message.area == area {
            map.insert(key.clone(), parts_json(&message.parts));
        }
    }
    serde_json::to_string(&Value::Object(map)).unwrap_or_default()
}

/// The gzip size of a text: what a visitor downloads.
pub fn gzip_len(text: &str) -> usize {
    use std::io::Write;
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    let _ = encoder.write_all(text.as_bytes());
    encoder.finish().map(|v| v.len()).unwrap_or(0)
}

#[cfg(test)]
#[path = "json_test.rs"]
mod json_test;
