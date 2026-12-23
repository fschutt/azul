//! The JSON Schema of `azproxy.json` (draft 7, the one that editors read), made of the table of keys in `sitekeys.rs`: an editor completes the
//! names, shows what each key means and marks a value of the wrong kind. It is help while typing and no second set of rules: what a file may say
//! is checked by the reader. `libs/sdt/azproxy.schema.json` is this text, and `azproxy template schema` prints it.

use crate::{
    jsontree::{self, Member, Node, Spot},
    sitekeys::{Key, Shape, ROOT},
};

/// A time: `30s`, `500ms`, `0`.
pub const TIME_PATTERN: &str = "^(0|[1-9][0-9]{0,8}(ms|s|m|h|d|y))$";
/// `5/min`
pub const RATE_PATTERN: &str = "^[0-9]{1,6}/(s|min|h|day)$";
/// `128MB`
pub const SIZE_PATTERN: &str = "^[1-9][0-9]{0,5}(KB|MB)$";

fn spot(node: Node) -> Spot {
    Spot { at: 0, node }
}

fn text(text: &str) -> Node {
    Node::Str(text.to_string())
}

fn object(members: Vec<(&str, Node)>) -> Node {
    Node::Obj(members.into_iter().map(|(key, node)| Member { key: key.to_string(), at: 0, value: spot(node) }).collect())
}

fn list(items: impl IntoIterator<Item = Node>) -> Node {
    Node::Arr(items.into_iter().map(spot).collect())
}

fn number(number: u64) -> Node {
    Node::Int(i64::try_from(number).unwrap_or(i64::MAX))
}

fn members(shape: &Shape) -> Vec<(&'static str, Node)> {
    let words = |words: &[&str]| list(words.iter().map(|word| text(word)));
    let pattern = |pattern: &str, example: &str| vec![("type", text("string")), ("pattern", text(pattern)), ("examples", list([text(example)]))];
    let range = |least: u64, most: u64| vec![("type", text("integer")), ("minimum", number(least)), ("maximum", number(most))];
    match shape {
        Shape::Text(example) => vec![("type", text("string")), ("examples", list([text(example)]))],
        Shape::Word(all) => vec![("enum", words(all))],
        Shape::Time(example) => pattern(TIME_PATTERN, example),
        Shape::TimeOr(all, example) => vec![("anyOf", list([object(vec![("enum", words(all))]), object(pattern(TIME_PATTERN, example))]))],
        Shape::Rate(example) => pattern(RATE_PATTERN, example),
        Shape::Size(example) => pattern(SIZE_PATTERN, example),
        Shape::Int(least, most, _) => range(*least, *most),
        Shape::Flag(_) => vec![("type", text("boolean"))],
        Shape::Off => vec![("enum", list([Node::Bool(false)]))],
        Shape::Texts(example) => vec![("type", text("array")), ("items", object(vec![("type", text("string")), ("examples", list([text(example)]))]))],
        Shape::Words(all) => vec![("type", text("array")), ("items", object(vec![("enum", words(all))]))],
        Shape::Ints(least, most, _) => vec![("type", text("array")), ("items", object(range(*least, *most)))],
        Shape::Table(keys) => table(keys),
        Shape::Rows(keys) => vec![("type", text("array")), ("items", object(table(keys)))],
        Shape::Map(..) => vec![("type", text("object")), ("additionalProperties", object(vec![("type", text("string"))]))],
        Shape::OneOf(shapes) => vec![("anyOf", list(shapes.iter().map(|shape| object(members(shape)))))],
    }
}

fn table(keys: &[Key]) -> Vec<(&'static str, Node)> {
    let properties = keys
        .iter()
        .map(|key| {
            let mut all = vec![("description", text(key.about))];
            all.extend(members(&key.shape));
            Member { key: key.name.to_string(), at: 0, value: spot(object(all)) }
        })
        .collect();
    let mut out = vec![("type", text("object")), ("properties", Node::Obj(properties))];
    let needed: Vec<Node> = keys.iter().filter(|key| key.needed).map(|key| text(key.name)).collect();
    if !needed.is_empty() {
        out.push(("required", list(needed)));
    }
    out.push(("additionalProperties", Node::Bool(false)));
    out
}

/// The text of the schema.
#[must_use]
pub fn text_of_schema() -> String {
    let mut all = vec![("$schema", text("http://json-schema.org/draft-07/schema#")), ("title", text("azproxy.json")), ("description", text("The file of a site that azproxy serves."))];
    all.extend(table(&ROOT));
    jsontree::pretty(&object(all))
}

#[cfg(test)]
#[path = "siteschema_test.rs"]
mod tests;
