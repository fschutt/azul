//! What an expression of old PHP code surely is (a list, a number, a text), from the way it is written and from the last value its
//! variable got in the same function. Used where PHP 8 answers in another way than PHP 7 for some types only; "unknown" is an answer.

use std::collections::HashMap;

use super::{
    skeleton::{ident, op, word, Outline},
    phpscan::{Tok, Token},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value {
    List,
    Number,
    /// A text that is no number.
    Text,
    /// A text that reads as a number.
    Digits,
    /// The empty text.
    Empty,
    Null,
    Flag,
    Unknown,
}

impl Value {
    /// Neither a list nor an object.
    #[must_use]
    pub fn is_plain(self) -> bool {
        !matches!(self, Value::List | Value::Unknown)
    }
}

#[must_use]
pub fn is_list(value: &Value) -> bool {
    *value == Value::List
}

static LISTS: [&str; 40] = [
    "array", "explode", "preg_split", "str_split", "file", "func_get_args", "get_object_vars", "get_class_methods", "array_merge", "array_merge_recursive", "array_keys", "array_values", "array_map", "array_filter", "array_slice",
    "array_splice", "array_unique", "array_reverse", "array_flip", "array_fill", "array_fill_keys", "array_combine", "array_chunk", "array_column", "array_diff", "array_diff_key", "array_intersect", "array_intersect_key", "array_pad", "array_replace",
    "range", "compact", "getdate", "localtime", "get_declared_classes", "get_loaded_extensions", "str_getcsv", "headers_list", "array_count_values", "array_change_key_case",
];
static NUMBERS: [&str; 40] = [
    "count", "sizeof", "strlen", "intval", "floatval", "time", "mktime", "abs", "ceil", "floor", "round", "rand", "mt_rand", "strcmp", "strcasecmp", "strncmp", "strncasecmp", "strnatcmp", "strnatcasecmp", "substr_count", "ord",
    "mb_strlen", "error_reporting", "func_num_args", "array_sum", "array_push", "array_unshift", "mysql_num_rows", "mysql_numrows", "mysql_affected_rows", "mysql_errno", "mysql_insert_id", "mysqli_num_rows", "mysqli_affected_rows",
    "mysqli_errno", "mysqli_insert_id", "similar_text", "levenshtein", "memory_get_usage", "microtime",
];
static TEXTS: [&str; 34] = [
    "trim", "ltrim", "rtrim", "chop", "strtolower", "strtoupper", "ucfirst", "ucwords", "htmlspecialchars", "htmlentities", "html_entity_decode", "strip_tags", "addslashes", "stripslashes", "nl2br", "sprintf", "number_format", "date", "gmdate",
    "md5", "sha1", "implode", "join", "str_repeat", "str_pad", "basename", "dirname", "urlencode", "rawurlencode", "urldecode", "base64_encode", "serialize", "bin2hex", "gettype",
];
/// More functions that leave their arguments as they are.
static KEEPS: [&str; 14] = ["in_array", "array_key_exists", "array_search", "str_replace", "str_ireplace", "strpos", "stripos", "strrpos", "substr", "print_r", "var_dump", "isset", "function_exists", "method_exists"];
static LIST_VARS: [&str; 9] = ["_GET", "_POST", "_COOKIE", "_SERVER", "_REQUEST", "_FILES", "_ENV", "GLOBALS", "argv"];
/// How many variables are followed for one answer.
const MAX_STEPS: usize = 4;
/// How many uses with an offset are passed over on the way back to where the variable got its value.
const MAX_OFFSETS: usize = 64;

/// The values of a file.
#[derive(Debug)]
pub struct Values<'a> {
    tokens: &'a [Token],
    shape: &'a Outline,
    /// The places where each variable gets a value, in order: the token of the variable.
    given: HashMap<&'a str, Vec<usize>>,
}

impl<'a> Values<'a> {
    #[must_use]
    pub fn new(tokens: &'a [Token], shape: &'a Outline) -> Values<'a> {
        let mut given: HashMap<&'a str, Vec<usize>> = HashMap::new();
        // The open round brackets, and whether each is of a call that may change what it is given.
        let mut calls: Vec<(usize, bool)> = Vec::new();
        for (at, token) in tokens.iter().enumerate() {
            while calls.last().is_some_and(|(close, _)| *close <= at) {
                calls.pop();
            }
            if op(tokens, at, "(") {
                let keeps = at > 0 && ident(tokens, at - 1).is_some_and(|name| [&LISTS[..], &NUMBERS, &TEXTS, &KEEPS].iter().any(|known| known.iter().any(|known| name.eq_ignore_ascii_case(known))));
                calls.push((shape.pair[at].unwrap_or(tokens.len()), !keeps));
            }
            let Tok::Var(name) = &token.tok else { continue };
            let assigned = matches!(tokens.get(at + 1).map(|token| &token.tok), Some(Tok::Op("=" | ".=" | "+=" | "-=" | "*=" | "/=" | "++" | "--" | "[" | "{")));
            let by_other_ways = at > 0 && (op(tokens, at - 1, "&") || word(tokens, at - 1, "as") || word(tokens, at - 1, "global") || op(tokens, at - 1, "=>") || op(tokens, at - 1, "++") || op(tokens, at - 1, "--") || op(tokens, at - 1, ",") && calls.last().map_or(true, |(_, changes)| *changes));
            if assigned || by_other_ways {
                given.entry(name).or_default().push(at);
            }
        }
        Values { tokens, shape, given }
    }

    /// What the expression of the tokens `from..to` is.
    #[must_use]
    pub fn of(&self, span: (usize, usize)) -> Value {
        self.look(span, MAX_STEPS)
    }

    /// The last place before `at`, in the same function, where the variable got a value that this module reads: the token of the
    /// variable. `None` when it may have got one in another way (a reference, `foreach`, `global`).
    #[must_use]
    pub fn last_given(&self, name: &str, at: usize) -> Option<usize> {
        let places = self.given.get(name)?;
        let place = *places[..places.partition_point(|&place| place < at)].last()?;
        let same = |one: Option<&super::skeleton::Function>, two: Option<&super::skeleton::Function>| one.map(|function| function.word) == two.map(|function| function.word);
        same(self.shape.function_at(place), self.shape.function_at(at)).then_some(place)
    }

    fn look(&self, (from, to): (usize, usize), steps: usize) -> Value {
        let tokens = self.tokens;
        if steps == 0 || from >= to || to > tokens.len() {
            return Value::Unknown;
        }
        let whole = |open: usize| self.shape.pair[open] == Some(to - 1);
        if to == from + 1 {
            return match &tokens[from].tok {
                Tok::Num => Value::Number,
                Tok::Str(Some(text)) if text.is_empty() => Value::Empty,
                Tok::Str(Some(text)) => {
                    if text.trim().parse::<f64>().is_ok() {
                        Value::Digits
                    } else {
                        Value::Text
                    }
                }
                Tok::Str(None) => Value::Unknown,
                Tok::Ident(name) if name.eq_ignore_ascii_case("null") => Value::Null,
                Tok::Ident(name) if name.eq_ignore_ascii_case("true") || name.eq_ignore_ascii_case("false") => Value::Flag,
                Tok::Var(name) if LIST_VARS.contains(&name.as_str()) => Value::List,
                Tok::Var(name) => self.given_to(name, from, steps),
                _ => Value::Unknown,
            };
        }
        if op(tokens, from, "[") && whole(from) {
            return Value::List;
        }
        if op(tokens, from, "(") && whole(from) {
            return self.look((from + 1, to - 1), steps - 1);
        }
        // The operators outside brackets decide before the first word does: `count($a) . 'x'` is a text.
        let (mut number, mut text, mut added) = (false, false, false);
        let mut at = from;
        while at < to {
            match tokens[at].tok {
                Tok::Op("(" | "[" | "{") => at = self.shape.pair[at].unwrap_or(at),
                Tok::Op("?" | "??" | "=" | "&&" | "||" | "<" | ">" | "<=" | ">=" | "==" | "!=" | "===" | "!==" | "<>") => return Value::Unknown,
                Tok::Op(".") => text = true,
                Tok::Op("*" | "/" | "%" | "-" | "<<" | ">>") => number = true,
                // `+` of two lists is a list.
                Tok::Op("+") if !added => {
                    added = true;
                    number |= self.look((from, at), steps - 1).is_plain();
                }
                _ => {}
            }
            at += 1;
        }
        if text {
            return Value::Text;
        }
        if number {
            return Value::Number;
        }
        if op(tokens, from, "(") && op(tokens, from + 2, ")") {
            return match ident(tokens, from + 1).map(str::to_ascii_lowercase).as_deref() {
                Some("int" | "integer" | "float" | "double" | "real") => Value::Number,
                Some("array") => Value::List,
                Some("bool" | "boolean") => Value::Flag,
                _ => Value::Unknown,
            };
        }
        if let (Some(name), true) = (ident(tokens, from), op(tokens, from + 1, "(") && whole(from + 1)) {
            let name = name.to_ascii_lowercase();
            if LISTS.contains(&name.as_str()) {
                return Value::List;
            }
            if NUMBERS.contains(&name.as_str()) {
                return Value::Number;
            }
            if TEXTS.contains(&name.as_str()) {
                return Value::Text;
            }
        }
        Value::Unknown
    }

    fn given_to(&self, name: &str, at: usize, steps: usize) -> Value {
        let tokens = self.tokens;
        let Some(mut place) = self.last_given(name, at) else { return Value::Unknown };
        // `$x['a']`, read or written, leaves a list a list; what `$x` was before that counts.
        let mut offsets = 0;
        let mut next = at;
        while op(tokens, place + 1, "[") {
            offsets += 1;
            match self.last_given(name, place).filter(|_| offsets <= MAX_OFFSETS) {
                Some(before) => (next, place) = (place, before),
                None => return Value::Unknown,
            }
        }
        if offsets > 0 {
            let is_list = op(tokens, place + 1, "=") && self.given_to(name, next, steps) == Value::List;
            return if is_list { Value::List } else { Value::Unknown };
        }
        if !op(tokens, place + 1, "=") || op(tokens, place + 2, "&") {
            return match tokens.get(place + 1).map(|token| &token.tok) {
                Some(Tok::Op("++" | "--" | "+=" | "-=" | "*=" | "/=")) => match self.given_before(name, place, steps) {
                    Value::Number => Value::Number,
                    _ => Value::Unknown,
                },
                _ => Value::Unknown,
            };
        }
        let mut end = place + 2;
        while end < tokens.len() && end < place + 4_000 {
            match tokens[end].tok {
                Tok::Op("(" | "[" | "{") => end = self.shape.pair[end].unwrap_or(end),
                Tok::Op(";" | ")" | "," | "]" | "}") | Tok::Close => break,
                _ => {}
            }
            end += 1;
        }
        // The value that is being given does not know itself: `$x = f($x)`.
        if end > at {
            return Value::Unknown;
        }
        self.look((place + 2, end), steps - 1)
    }

    fn given_before(&self, name: &str, place: usize, steps: usize) -> Value {
        if steps <= 1 {
            return Value::Unknown;
        }
        self.given_to(name, place, steps - 1)
    }
}

#[cfg(test)]
#[path = "values_test.rs"]
mod tests;
