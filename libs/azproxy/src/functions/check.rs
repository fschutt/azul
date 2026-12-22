//! The fields of a call: what a visitor sends is read as the types that `azproxy.json` names, and what a function returns is held to them
//! too. A field that the file does not name is dropped on both ways. A field in `bind` is set here from the token of the visitor, whatever
//! was sent under its name.

use azlin_sdt::sitemeta_web::{Field, FieldKind, ServerFunction, Who};
use serde_json::{Map, Value};

use crate::{relay::VisitorClaims, sqlgate::normalize::Value as Claim};

/// The claim that holds the groups of a visitor, separated by commas.
static GROUPS: &str = "user.group";

/// What is wrong with a field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wrong {
    pub field: String,
    /// What it has to be. Never the value that came.
    pub why: String,
}

impl Wrong {
    #[must_use]
    pub fn text(&self) -> String {
        if self.field.is_empty() { self.why.clone() } else { format!("{} {}", self.field, self.why) }
    }
}

/// A claim of the token as JSON.
#[must_use]
pub fn claim_json(claim: &Claim) -> Value {
    match claim {
        Claim::Int(number) => Value::from(*number),
        Claim::Number(text) => serde_json::from_str(text).unwrap_or_else(|_| Value::from(text.as_str())),
        Claim::Bytes(bytes) => Value::from(String::from_utf8_lossy(bytes)),
    }
}

/// The claim that names the person, in every way to sign in ([`crate::visitor`]). `azproxy.json` calls it `token.sub`.
static PERSON: &str = "user.id";

/// A claim of a visitor who is signed in, under the name of `azproxy.json`; `None` for one that he has not, and for everybody else.
#[must_use]
pub fn claim_of(visitor: &VisitorClaims, name: &str) -> Option<Value> {
    let name = if name == "sub" { PERSON } else { name };
    visitor.claims.get(name).filter(|_| visitor.signed_in).map(claim_json)
}

/// Who asks, for the function: the verified claims with `sub`, and nothing for a visitor who is not signed in.
#[must_use]
pub fn identity(visitor: &VisitorClaims) -> Value {
    if !visitor.signed_in {
        return Value::Object(Map::new());
    }
    let sub = claim_of(visitor, "sub").map(|sub| ("sub".to_string(), sub));
    Value::Object(visitor.claims.iter().filter(|(name, _)| *name != "sub").map(|(name, claim)| (name.clone(), claim_json(claim))).chain(sub).collect())
}

/// Whether one of the entries of `who` holds for this visitor.
#[must_use]
pub fn may_call(who: &[Who], visitor: &VisitorClaims) -> bool {
    who.iter().any(|who| match who {
        Who::Anyone => true,
        Who::User => visitor.signed_in,
        Who::Group(name) => visitor.signed_in && matches!(visitor.claims.get(GROUPS), Some(Claim::Bytes(groups)) if String::from_utf8_lossy(groups).split(',').any(|group| group.trim() == name)),
    })
}

/// Whether an address is one of the list: letter by letter, or below a `*`, which stands behind the first slash of a path.
fn url_ok(text: &str, list: &[String]) -> bool {
    let plain = !text.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\\');
    plain && text.len() <= 8192 && list.iter().any(|allowed| allowed.strip_suffix('*').map_or(text == allowed, |start| text.starts_with(start)))
}

/// A number that was sent as text, as the fields of a form are: `7` and `-12`, not `07`, `+7` or `7.0`.
fn whole(text: &str) -> Option<i64> {
    text.parse::<i64>().ok().filter(|number| number.to_string() == text)
}

/// The value as the type of its field wants it.
fn typed(kind: &FieldKind, value: &Value) -> Result<Value, String> {
    let wrong = |what: String| Err(what);
    match (kind, value) {
        (FieldKind::Int, Value::Number(number)) if number.is_i64() => Ok(value.clone()),
        (FieldKind::Int, Value::String(text)) => whole(text).map(Value::from).ok_or_else(|| "is a whole number".to_string()),
        (FieldKind::Int, _) => wrong("is a whole number".to_string()),
        (FieldKind::Float, Value::Number(_)) => Ok(value.clone()),
        (FieldKind::Float, Value::String(text)) => {
            let plain = !text.is_empty() && text.len() <= 64 && text.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'e' | b'E' | b'+'));
            text.parse::<f64>().ok().filter(|number| plain && number.is_finite()).map(Value::from).ok_or_else(|| "is a number".to_string())
        }
        (FieldKind::Float, _) => wrong("is a number".to_string()),
        (FieldKind::Bool, Value::Bool(_)) => Ok(value.clone()),
        (FieldKind::Bool, _) => wrong("is true or false".to_string()),
        (FieldKind::Str(most), Value::String(text)) if text.len() <= *most as usize && !text.contains('\0') => Ok(value.clone()),
        (FieldKind::Str(most), _) => wrong(format!("is text of at most {most} bytes")),
        (FieldKind::Enum(words), Value::String(text)) if words.contains(text) => Ok(value.clone()),
        (FieldKind::Enum(words), _) => wrong(format!("is one of {}", words.join(", "))),
        (FieldKind::Url(list), Value::String(text)) if url_ok(text, list) => Ok(value.clone()),
        (FieldKind::Url(_), _) => wrong("is no address that the site allows here".to_string()),
    }
}

/// The named fields of an object, typed; any other field is dropped.
fn fields(list: &[Field], found: &Map<String, Value>) -> Result<Map<String, Value>, Wrong> {
    let mut out = Map::new();
    for field in list {
        match found.get(&field.name) {
            None | Some(Value::Null) if field.optional => {}
            None | Some(Value::Null) => return Err(Wrong { field: field.name.clone(), why: "is missing".to_string() }),
            Some(value) => {
                out.insert(field.name.clone(), typed(&field.kind, value).map_err(|why| Wrong { field: field.name.clone(), why })?);
            }
        }
    }
    Ok(out)
}

/// The input of a call, as the function gets it.
///
/// # Errors
///
/// [`Wrong`] for the first field that is not as the file says.
pub fn input(function: &ServerFunction, bytes: &[u8], visitor: &VisitorClaims) -> Result<Value, Wrong> {
    let whole = |why: &str| Wrong { field: String::new(), why: why.to_string() };
    let found = match bytes.iter().all(u8::is_ascii_whitespace) {
        true => Map::new(),
        false => match serde_json::from_slice(bytes) {
            Ok(Value::Object(found)) => found,
            // PHP writes a list without entries where it means an object without fields.
            Ok(Value::Array(found)) if found.is_empty() => Map::new(),
            Ok(_) => return Err(whole("the input is an object with the fields of the function")),
            Err(_) => return Err(whole("the input is no JSON")),
        },
    };
    let mut out = fields(&function.input, &found)?;
    for (field, claim) in &function.bind {
        // A visitor who is not signed in has none of the claims; the function then sees null.
        out.insert(field.clone(), claim_of(visitor, claim).unwrap_or(Value::Null));
    }
    Ok(Value::Object(out))
}

/// The answer of a function, as the visitor gets it.
///
/// # Errors
///
/// [`Wrong`] for the first field that is not as the file says; it is for the log.
pub fn output(function: &ServerFunction, answer: &Value) -> Result<Value, Wrong> {
    let Value::Object(found) = answer else { return Err(Wrong { field: String::new(), why: "the answer is no object".to_string() }) };
    fields(&function.output, found).map(Value::Object)
}

#[cfg(test)]
#[path = "check_test.rs"]
pub(crate) mod tests;
