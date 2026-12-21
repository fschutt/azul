//! What no rewrite changes: places where PHP 8 answers in another way than PHP 5 and 7, each with its file and line, for a person to
//! look at. The list is a hint, not a proof: it names what is likely to matter and leaves out what is surely the same.

use std::collections::BTreeMap;

use super::{
    htaccess::Rules,
    legacy::{is_call, Facts, SHIMS},
    outline::{before, ident, op, outline, var, word, Kind, Outline},
    phpscan::{lex_full, Tok, Token},
    values::{is_list, Value, Values},
};

/// One place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// The key in [`KINDS`].
    pub kind: &'static str,
    pub path: String,
    pub line: usize,
    /// What stands there: names and operators, never a text of the source.
    pub what: String,
}

/// Each kind, what changed, and what to do. The ones that stop the page come first.
pub static KINDS: [(&str, &str, &str); 18] = [
    ("signature", "a method does not fit the one of the class above; PHP 8 stops at the class", "give it the same parameters"),
    ("reserved-name", "the name is a word of PHP 8", "rename the class or the function"),
    ("removed-function", "PHP 8 has no such function, and azproxy brings no replacement", "use the extension or the function that replaced it"),
    ("static-call", "a method that needs its object is called without one; PHP 8 stops there", "call it on an object, or make it static"),
    ("eval-modifier", "preg_replace with the modifier e does nothing since PHP 7", "use preg_replace_callback"),
    ("text-as-list", "a variable that holds an empty text gets a list entry; PHP 7.1 and later stop there", "start it with array()"),
    ("arithmetic", "a calculation with a text that is no number stops with a TypeError", "start the variable with 0, or convert it with (int)"),
    ("count", "count() of something that is no list stops with a TypeError", "package with --lenient, or check the value first"),
    ("list-argument", "in_array(), array_key_exists() or implode() with something that is no list stops with a TypeError", "package with --lenient, or check the value first"),
    ("compare-zero", "0 == \"text\" is false since PHP 8, and was true", "compare with ===, or with '' for an empty text"),
    ("call-by-reference", "the call passed the variable by reference and the function does not ask for that: it no longer changes the variable", "write & at the parameter of the function"),
    ("resource", "is_resource() is false for what mysql_*, curl_* and image functions give now", "compare with false"),
    ("variable-order", "$$name['x'] and $object->$name['x'] read from left to right since PHP 7", "write ${$name['x']} or $object->{$name['x']} for the old reading"),
    ("constant-case", "a constant has one spelling since PHP 8", "write the constant as it is defined"),
    ("script-tag", "<script language=\"php\"> is no PHP since PHP 7: visitors would see the source", "write <?php"),
    ("register-globals", "the old server made variables from the address and the form", "read $_GET, $_POST and $_COOKIE"),
    ("pdo-errors", "PDO throws on an error since PHP 8; before, the call gave false", "set PDO::ATTR_ERRMODE to PDO::ERRMODE_SILENT for the old way"),
    ("not-read", "the file is too large to be read whole and was packaged as it is", "look at it by hand"),
];

/// Functions that are gone and have no replacement here: the start of the name.
static GONE: [&str; 26] = [
    "mcrypt_", "mssql_", "sybase_", "ibase_", "msql_", "sqlite_", "ming_", "session_register", "session_unregister", "session_is_registered", "import_request_variables", "call_user_method", "define_syslog_variables", "php_logo_guid", "zend_logo_guid",
    "convert_cyr_string", "hebrevc", "restore_include_path", "ezmlm_hash", "read_exif_data", "jpeg2wbmp", "png2wbmp", "image2wbmp", "ldap_sort", "imageps", "mb_ereg_replace_e",
];
/// Settings that are gone (`main.c` of PHP 8: a server with one of them on does not start), and the ones that only did nothing.
static GONE_SETTINGS: [&str; 22] = [
    "allow_call_time_pass_reference", "asp_tags", "define_syslog_variables", "highlight.bg", "magic_quotes_gpc", "magic_quotes_runtime", "magic_quotes_sybase", "register_globals", "register_long_arrays", "safe_mode", "safe_mode_gid",
    "safe_mode_include_dir", "safe_mode_exec_dir", "safe_mode_allowed_env_vars", "safe_mode_protected_env_vars", "zend.ze1_compatibility_mode", "track_errors", "y2k_compliance", "always_populate_raw_post_data", "sql.safe_mode", "mbstring.func_overload",
    "mbstring.script_encoding",
];
static RESERVED: [&str; 14] = ["string", "int", "float", "bool", "null", "true", "false", "object", "mixed", "iterable", "void", "never", "match", "self"];

/// The items of a site, at most [`MAX_ITEMS`]; the rest are counted.
#[derive(Clone, Debug, Default)]
pub struct Review {
    pub items: Vec<Item>,
    pub counts: BTreeMap<&'static str, usize>,
}

pub const MAX_ITEMS: usize = 5_000;

impl Review {
    fn add(&mut self, kind: &'static str, path: &str, line: usize, what: impl Into<String>) {
        *self.counts.entry(kind).or_default() += 1;
        if self.items.len() < MAX_ITEMS {
            let what: String = what.into().chars().filter(|c| !c.is_control()).take(80).collect();
            self.items.push(Item { kind, path: path.to_string(), line, what });
        }
    }

    /// Reads one file as it is in the repository.
    pub fn file(&mut self, path: &str, source: &[u8], facts: &Facts, lenient: bool) {
        let lexed = lex_full(source, true);
        if lexed.capped {
            self.add("not-read", path, 1, "");
            return;
        }
        let tokens = &lexed.tokens;
        let shape = outline(tokens);
        let values = Values::new(tokens, &shape);
        self.declarations(path, tokens, &shape, facts);
        for (at, token) in tokens.iter().enumerate() {
            let line = token.line;
            match &token.tok {
                Tok::Ident(name) => {
                    let lower = name.to_ascii_lowercase();
                    if is_call(tokens, at) {
                        self.call(path, line, &lower, (tokens, &shape, &values), at, facts, lenient);
                    } else if op(tokens, at + 1, "::") && ident(tokens, at + 2).is_some() && op(tokens, at + 3, "(") {
                        self.static_call(path, line, &lower, (tokens, &shape), at, facts);
                    } else if lower == "pdo" && word(tokens, before(at, 1), "new") {
                        self.add("pdo-errors", path, line, "new PDO");
                    }
                }
                Tok::Op(operator @ ("==" | "!=" | "<>")) => {
                    if let Some(what) = compares_zero(tokens, &shape, &values, at) {
                        self.add("compare-zero", path, line, what.replace("==", operator));
                    }
                }
                Tok::Op(operator @ ("+=" | "-=" | "*=" | "/=" | "+" | "-" | "*" | "/" | "%")) => {
                    let name = var(tokens, before(at, 1)).filter(|_| !op(tokens, before(at, 2), "->"));
                    if let Some(name) = name.filter(|_| matches!(values.of((at - 1, at)), Value::Empty | Value::Text)) {
                        self.add("arithmetic", path, line, format!("${name} {operator} ..."));
                    }
                }
                Tok::Op("[") => {
                    let name = var(tokens, before(at, 1)).filter(|_| !op(tokens, before(at, 2), "->") && !op(tokens, before(at, 2), "::"));
                    let written = shape.pair[at].is_some_and(|close| op(tokens, close + 1, "="));
                    if let Some(name) = name.filter(|_| written && values.of((at - 1, at)) == Value::Empty) {
                        self.add("text-as-list", path, line, format!("${name}[] = ..."));
                    }
                    let twisted = var(tokens, before(at, 1)).is_some() && (op(tokens, before(at, 2), "$") || op(tokens, before(at, 2), "->"));
                    if twisted {
                        self.add("variable-order", path, line, format!("{}${}[...]", if op(tokens, before(at, 2), "$") { "$" } else { "->" }, var(tokens, before(at, 1)).unwrap_or("")));
                    }
                }
                Tok::Op("&") if (op(tokens, before(at, 1), "(") || op(tokens, before(at, 1), ",")) && var(tokens, at + 1).is_some() => self.reference(path, line, tokens, &shape, at, facts),
                _ => {}
            }
        }
        for (line, text) in source.split(|&byte| byte == b'\n').enumerate() {
            let lower = text[..text.len().min(4_096)].to_ascii_lowercase();
            if [&b"<script language=\"php\""[..], b"<script language='php'", b"<script language=php"].iter().any(|tag| lower.windows(tag.len()).any(|window| window == *tag)) {
                self.add("script-tag", path, line + 1, "");
            }
        }
    }

    /// Takes the settings of `.htaccess` that PHP no longer has out of `rules`: one that is on stops PHP at its start.
    pub fn settings(&mut self, rules: &mut Rules) {
        rules.ini.retain(|(key, value)| {
            let lower = key.to_ascii_lowercase();
            let gone = GONE_SETTINGS.contains(&lower.as_str());
            if gone && lower == "register_globals" && ["on", "1", "yes", "true"].contains(&value.to_ascii_lowercase().as_str()) {
                self.add("register-globals", ".htaccess", 1, "register_globals");
            }
            !gone
        });
    }

    fn declarations(&mut self, path: &str, tokens: &[Token], shape: &Outline, facts: &Facts) {
        for class in &shape.classes {
            if RESERVED.contains(&class.name.to_ascii_lowercase().as_str()) {
                self.add("reserved-name", path, class.line, format!("class {}", class.name));
            }
        }
        for function in &shape.functions {
            let Some(name) = &function.name else { continue };
            let line = tokens[function.at].line;
            let lower = name.to_ascii_lowercase();
            let Some(class) = function.class.map(|class| &shape.classes[class]) else {
                if ["match", "fn"].contains(&lower.as_str()) {
                    self.add("reserved-name", path, line, format!("function {name}"));
                }
                continue;
            };
            if class.name.is_empty() || shape.namespaced || lower.starts_with("__") || function.is_private || class.kind == Kind::Trait {
                continue;
            }
            for parent in facts.above(&class.name.to_ascii_lowercase()) {
                let known = facts.classes.get(&parent).into_iter().flatten().flat_map(|fact| &fact.methods).find(|method| method.name == lower && !method.is_private);
                let Some(known) = known else { continue };
                // What the rewrite cannot make fit: a reference, `static`, or `...`.
                let references = function.params.iter().zip(&known.by_ref).any(|(param, by_ref)| param.by_ref != *by_ref);
                let rest = known.variadic && !function.params.iter().any(|param| param.variadic);
                if references || rest || known.is_static != function.is_static {
                    self.add("signature", path, line, format!("{}::{name}() and {parent}::{name}()", class.name));
                    break;
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn call(&mut self, path: &str, line: usize, name: &str, (tokens, shape, values): (&[Token], &Outline, &Values<'_>), at: usize, facts: &Facts, lenient: bool) {
        if facts.functions.contains_key(name) {
            return;
        }
        let arguments = shape.arguments(tokens, at + 1);
        let unsure = |index: usize| arguments.get(index).is_some_and(|&span| !is_list(&values.of(span)));
        match name {
            "count" | "sizeof" if !lenient && unsure(0) => self.add("count", path, line, shown(tokens, arguments[0], name)),
            "in_array" | "array_key_exists" if !lenient && unsure(1) => self.add("list-argument", path, line, shown(tokens, arguments[1], name)),
            "implode" | "join" if !lenient && arguments.len() == 2 && unsure(1) && unsure(0) && !matches!(tokens[arguments[1].0].tok, Tok::Str(_)) => self.add("list-argument", path, line, shown(tokens, arguments[1], name)),
            "preg_replace" => {
                if let Some(Tok::Str(Some(pattern))) = arguments.first().filter(|(from, to)| *to == from + 1).map(|(from, _)| &tokens[*from].tok) {
                    let end = pattern.chars().next().map(|open| match open {
                        '(' => ')',
                        '{' => '}',
                        '[' => ']',
                        '<' => '>',
                        other => other,
                    });
                    if end.and_then(|end| pattern.rsplit_once(end)).is_some_and(|(body, flags)| !body.is_empty() && flags.contains('e') && flags.chars().all(|c| c.is_ascii_alphabetic())) {
                        self.add("eval-modifier", path, line, "preg_replace");
                    }
                }
            }
            "is_resource" => self.add("resource", path, line, "is_resource"),
            "define" if arguments.len() == 3 && word(tokens, arguments[2].0, "true") => self.add("constant-case", path, line, "define(..., true)"),
            _ if GONE.iter().any(|start| name.starts_with(start)) && !SHIMS.contains(&name) => self.add("removed-function", path, line, format!("{name}()")),
            _ => {}
        }
    }

    fn static_call(&mut self, path: &str, line: usize, class: &str, (tokens, shape): (&[Token], &Outline), at: usize, facts: &Facts) {
        let Some(name) = ident(tokens, at + 2).filter(|_| !shape.namespaced) else { return };
        let lower = name.to_ascii_lowercase();
        let Some((owner, method)) = facts.method(class, &lower) else { return };
        // A method of the class itself or of one above it is called on the object at hand.
        let own = shape.class_at(at).is_some_and(|here| {
            let here = here.name.to_ascii_lowercase();
            (here == class || facts.above(&here).iter().any(|above| above == class)) && shape.function_at(at).is_some_and(|function| !function.is_static)
        });
        if !method.is_static && method.uses_this && !own {
            self.add("static-call", path, line, format!("{owner}::{name}()"));
        }
    }

    fn reference(&mut self, path: &str, line: usize, tokens: &[Token], shape: &Outline, at: usize, facts: &Facts) {
        // The bracket around it: the nearest opening one whose partner comes after.
        let mut open = at;
        let mut index = 0;
        for _ in 0..512 {
            open = before(open, 1);
            match tokens.get(open).map(|token| &token.tok) {
                Some(Tok::Op(")" | "]" | "}")) => open = shape.pair[open].unwrap_or(open),
                Some(Tok::Op("(")) => break,
                Some(Tok::Op(",")) => index += 1,
                Some(Tok::Op(";" | "[" | "{")) | None => return,
                _ => {}
            }
        }
        let name_at = before(open, 1);
        let Some(name) = ident(tokens, name_at).filter(|_| op(tokens, open, "(") && is_call(tokens, name_at)) else { return };
        if facts.functions.get(&name.to_ascii_lowercase()).is_some_and(|by_ref| by_ref.get(index).is_some_and(|by_ref| !by_ref)) {
            self.add("call-by-reference", path, line, format!("{name}(&${})", var(tokens, at + 1).unwrap_or("")));
        }
    }
}

/// `count($x)`: the call with its argument when that is one variable.
fn shown(tokens: &[Token], (from, to): (usize, usize), name: &str) -> String {
    match var(tokens, from) {
        Some(var) if to == from + 1 => format!("{name}(${var})"),
        Some(var) => format!("{name}(${var}...)"),
        None => format!("{name}(...)"),
    }
}

/// Words and operators that end an operand of a comparison.
fn ends(tokens: &[Token], at: usize) -> bool {
    match tokens.get(at).map(|token| &token.tok) {
        None | Some(Tok::Open | Tok::Close) => true,
        Some(Tok::Op(text)) => ["(", ")", "[", "]", "{", "}", ",", ";", "&&", "||", "?", ":", "=", "=>", "!"].contains(text),
        Some(Tok::Ident(name)) => ["and", "or", "xor", "return", "echo", "print", "case"].iter().any(|word| name.eq_ignore_ascii_case(word)),
        _ => false,
    }
}

/// The first token of the operand that ends before `at`: a variable with its offsets and members, or a call.
fn operand_start(tokens: &[Token], shape: &Outline, at: usize) -> usize {
    let mut start = at;
    for _ in 0..64 {
        let last = before(start, 1);
        match tokens.get(last).map(|token| &token.tok) {
            Some(Tok::Op(")" | "]" | "}")) => match shape.pair[last] {
                Some(open) => start = open,
                None => return start,
            },
            Some(Tok::Var(_) | Tok::Num | Tok::Str(_) | Tok::Op("->" | "::")) => start = last,
            Some(Tok::Ident(_)) if !ends(tokens, last) => start = last,
            _ => return start,
        }
    }
    start
}

/// `$x == 0` (or `0 == $x`) where `$x` may be a text; and `$n == 'text'` where `$n` is a number.
fn compares_zero(tokens: &[Token], shape: &Outline, values: &Values<'_>, at: usize) -> Option<String> {
    let left = (operand_start(tokens, shape, at), at);
    let mut right = (at + 1, at + 1);
    while right.1 < tokens.len() && right.1 < at + 64 && !(ends(tokens, right.1) && !(matches!(tokens[right.1].tok, Tok::Op("(" | "[")) && right.1 > right.0)) {
        right.1 = match tokens[right.1].tok {
            Tok::Op("(" | "[") => shape.pair[right.1].unwrap_or(right.1),
            _ => right.1,
        } + 1;
    }
    if left.0 == left.1 || right.0 == right.1 || !ends(tokens, before(left.0, 1)) {
        return None;
    }
    let is_number = |(from, to): (usize, usize)| to == from + 1 && tokens[from].tok == Tok::Num;
    let (one, two) = (values.of(left), values.of(right));
    let name = |(from, to): (usize, usize)| match (&tokens[from].tok, to - from) {
        (Tok::Var(name), 1) => format!("${name}"),
        (Tok::Var(name), _) => format!("${name}..."),
        (Tok::Ident(name), _) => format!("{name}..."),
        _ => "...".to_string(),
    };
    let doubtful = |value: Value| matches!(value, Value::Unknown | Value::Text | Value::Empty);
    if is_number(right) && doubtful(one) {
        return Some(format!("{} == number", name(left)));
    }
    if is_number(left) && doubtful(two) {
        return Some(format!("number == {}", name(right)));
    }
    if one == Value::Number && matches!(two, Value::Text | Value::Empty) {
        return Some(format!("{} == text", name(left)));
    }
    if two == Value::Number && matches!(one, Value::Text | Value::Empty) {
        return Some(format!("text == {}", name(right)));
    }
    None
}

/// `php-review.md`: every item by kind.
#[must_use]
pub fn text(review: &Review) -> String {
    let mut out = String::from("# Old PHP: places to look at\n\nWritten by azproxy package. The build runs on PHP 8.3; at these places PHP 8 answers in another way than PHP 5 and 7, and azproxy\nchanged nothing. A place in the list may be right as it is.\n");
    for (kind, changed, fix) in &KINDS {
        let Some(count) = review.counts.get(kind) else { continue };
        out.push_str(&format!("\n## {kind} ({count})\n\n{}. {}.\n\n", upper(changed), upper(fix)));
        let mut listed = 0;
        for item in review.items.iter().filter(|item| item.kind == *kind) {
            out.push_str(&format!("- {}:{}{}\n", item.path, item.line, if item.what.is_empty() { String::new() } else { format!(" `{}`", item.what) }));
            listed += 1;
        }
        if listed < *count {
            out.push_str(&format!("- and {} more\n", count - listed));
        }
    }
    out
}

fn upper(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

#[cfg(test)]
#[path = "review_test.rs"]
mod tests;
