//! What no rewrite changes: places where PHP 8 answers in another way than PHP 5 and 7, each with its file and line, for a person to
//! look at. The list is a hint, not a proof: it names what is likely to matter and leaves out what is surely the same.

use std::collections::{BTreeMap, HashSet};

use azlin_sdt::text::visible_lines;

use super::{
    facts::{find, is_call, Facts, Old, LONG_ARRAYS, SHIMS},
    htaccess::Rules,
    skeleton::{before, ident, op, outline, var, word, Kind, Outline},
    phpscan::{lex_full, looks_like_sql, Tok, Token},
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
pub static KINDS: [(&str, &str, &str); 29] = [
    ("magic-quotes", "the old server put a \\ before every quote of a visitor's text (magic_quotes_gpc), and PHP has no such setting; the build does the same in $_GET, $_POST, $_COOKIE, $_REQUEST, $_FILES and parse_str(), in every folder of the site", "escape where the SQL is made, then take the line out"),
    ("not-escaped", "the old server escaped this as well (magic_quotes_gpc), and here the build may not", "call parse_str() by its name in the code, or escape the values where the SQL is made"),
    ("magic-quotes-other", "the old server escaped in another way (magic_quotes_sybase wrote '' for a quote, magic_quotes_runtime escaped what came from files and the database), and the build does not", "escape where the SQL is made, then take the line out"),
    ("old-settings", "a settings file of the old host says this, and the build does not have it", "write it as php_value into the .htaccess of the site, or set it in the code"),
    ("visitor-in-sql", "a visitor's text goes into SQL as it comes; servers before PHP 5.4 may have escaped it (magic_quotes_gpc)", "use mysql_real_escape_string(), a number with (int), or a prepared statement"),
    ("not-parsed", "PHP 8 does not read this, and azproxy did not change it", "write it in another way"),
    ("signature", "a method does not fit the one of the class above; PHP 8 stops at the class", "give it the same parameters"),
    ("constructor", "a method has the name of its class, which made it the constructor up to PHP 7; the site also calls it like a method, or makes objects without its arguments", "name the constructor __construct, and the method as it is meant"),
    ("constructor-name", "a constructor has its new name only: another class of its family has a method with the old one", "call it as __construct"),
    ("own-function", "the site has a function with the name of one that PHP took away, so the build brings none; where its file is not read, the function is missing", "read the file everywhere, or take the function out"),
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
    ("operator-order", "in 'a' . $b + $c PHP 8 adds first; before, it went from left to right", "write brackets"),
    ("charset", "files of the site are not in UTF-8, and others are: PHP 8 says UTF-8 for all of them", "set default_charset in .htaccess, or save the files in one way"),
    ("resource", "is_resource() is false for what mysql_*, curl_* and image functions give now", "compare with false"),
    ("variable-order", "$$name['x'] and $object->$name['x'] read from left to right since PHP 7", "write ${$name['x']} or $object->{$name['x']} for the old reading"),
    ("constant-case", "a constant has one spelling since PHP 8", "write the constant as it is defined"),
    ("script-tag", "<script language=\"php\"> and <% (asp_tags) are no PHP since PHP 7: visitors would see the source", "write <?php"),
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

/// Whether PHP no longer has the setting.
pub(super) fn is_gone(key: &str) -> bool {
    GONE_SETTINGS.iter().any(|gone| key.eq_ignore_ascii_case(gone))
}

static RESERVED: [&str; 14] = ["string", "int", "float", "bool", "null", "true", "false", "object", "mixed", "iterable", "void", "never", "match", "self"];

/// The items of a site, at most [`MAX_ITEMS`]; the rest are counted.
#[derive(Clone, Debug, Default)]
pub struct Review {
    pub items: Vec<Item>,
    pub counts: BTreeMap<&'static str, usize>,
}

pub const MAX_ITEMS: usize = 5_000;

impl Review {
    pub(super) fn add(&mut self, kind: &'static str, path: &str, line: usize, what: impl Into<String>) {
        *self.counts.entry(kind).or_default() += 1;
        if self.items.len() < MAX_ITEMS {
            let what: String = what.into().chars().filter(|c| !c.is_control()).take(80).collect();
            self.items.push(Item { kind, path: path.to_string(), line, what });
        }
    }

    /// Reads one file as it is in the repository.
    /// `made_static`: from [`Facts::made_static`].
    pub fn file(&mut self, path: &str, source: &[u8], facts: &Facts, made_static: &HashSet<(String, String)>, lenient: bool) {
        let lexed = lex_full(source, true);
        if lexed.capped {
            self.add("not-read", path, 1, "");
            return;
        }
        let tokens = &lexed.tokens;
        let shape = outline(tokens);
        let values = Values::new(tokens, &shape);
        self.sql(path, source, tokens, &shape);
        self.operators(path, tokens);
        self.jumps(path, source, tokens, &shape);
        self.declarations(path, tokens, &shape, facts);
        for (at, token) in tokens.iter().enumerate() {
            let line = token.line;
            match &token.tok {
                Tok::Ident(name) => {
                    let lower = name.to_ascii_lowercase();
                    if lower == "switch" {
                        self.switch(path, tokens, &shape, &values, at);
                    } else if is_call(tokens, at) {
                        self.call(path, line, &lower, (tokens, &shape, &values), at, facts, lenient);
                    } else if op(tokens, at + 1, "::") && op(tokens, at + 3, "(") {
                        if let Some(method) = ident(tokens, at + 2) {
                            self.static_call(path, line, (&lower, method), (tokens, &shape), at, facts, made_static);
                        }
                    } else if (lower == "global" || lower == "static") && var(tokens, at + 1) == Some("this") {
                        self.add("not-parsed", path, line, format!("{lower} $this"));
                    } else if lower == "pdo" && word(tokens, before(at, 1), "new") {
                        self.add("pdo-errors", path, line, "new PDO");
                    }
                }
                // `(unset) $a`.
                Tok::Op("(") if word(tokens, at + 1, "unset") && op(tokens, at + 2, ")") => self.add("not-parsed", path, line, "(unset)"),
                // `array('Util', 'clean')`, `'Util::clean'`: a function by its name.
                Tok::Str(Some(text)) => {
                    if let Some((class, method)) = text.split_once("::") {
                        self.static_call(path, line, (&class.to_ascii_lowercase(), method), (tokens, &shape), at, facts, made_static);
                    } else if op(tokens, at + 1, ",") && (op(tokens, before(at, 1), "[") || (op(tokens, before(at, 1), "(") && word(tokens, before(at, 2), "array"))) && (op(tokens, at + 3, "]") || op(tokens, at + 3, ")")) {
                        if let Some(Tok::Str(Some(method))) = tokens.get(at + 2).map(|token| &token.tok) {
                            self.static_call(path, line, (&text.to_ascii_lowercase(), method), (tokens, &shape), at, facts, made_static);
                        }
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
                Tok::Op("&") if (op(tokens, before(at, 1), "(") || op(tokens, before(at, 1), ",")) && (var(tokens, at + 1).is_some() || op(tokens, at + 2, "::")) => self.reference(path, line, tokens, &shape, at, facts),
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
            let gone = is_gone(key);
            if gone {
                self.gone(".htaccess", 1, key, value);
            }
            !gone
        });
    }

    /// A setting that PHP no longer has ([`is_gone`]).
    pub(super) fn gone(&mut self, path: &str, line: usize, key: &str, value: &str) {
        let is_on = ["on", "1", "yes", "true"].contains(&value.to_ascii_lowercase().as_str());
        for (setting, kind) in [("register_globals", "register-globals"), ("asp_tags", "script-tag")] {
            if is_on && key.eq_ignore_ascii_case(setting) {
                self.add(kind, path, line, setting);
            }
        }
    }

    fn declarations(&mut self, path: &str, tokens: &[Token], shape: &Outline, facts: &Facts) {
        for class in &shape.classes {
            if RESERVED.contains(&class.name.to_ascii_lowercase().as_str()) {
                self.add("reserved-name", path, class.line, format!("class {}", class.name));
            }
        }
        for function in &shape.functions {
            let line = tokens[function.at].line;
            if function.params.iter().any(|param| param.name == "this") {
                self.add("not-parsed", path, line, "a parameter $this");
            }
            let Some(name) = &function.name else { continue };
            let lower = name.to_ascii_lowercase();
            let Some(class) = function.class.map(|class| &shape.classes[class]) else {
                if ["match", "fn"].contains(&lower.as_str()) {
                    self.add("reserved-name", path, line, format!("function {name}"));
                }
                if !shape.namespaced && facts.own_shims.contains(&lower) {
                    self.add("own-function", path, line, format!("{name}()"));
                }
                continue;
            };
            let owner = class.name.to_ascii_lowercase();
            if lower == owner && !shape.namespaced && class.kind == Kind::Class {
                match facts.old_constructor(&owner) {
                    Old::Doubtful => self.add("constructor", path, line, format!("{name}() became the constructor")),
                    Old::Left => self.add("constructor", path, line, format!("{name}() stayed a method")),
                    Old::Yes | Old::No => {}
                }
                if facts.has_old_constructor(&owner) && !facts.keeps_old_name(&owner) {
                    self.add("constructor-name", path, line, format!("{name}()"));
                }
            }
            if class.name.is_empty() || shape.namespaced || lower.starts_with("__") || function.is_private || class.kind == Kind::Trait {
                continue;
            }
            for parent in facts.above(&class.name.to_ascii_lowercase()) {
                let known = facts.classes.get(&parent).into_iter().flatten().flat_map(|fact| &fact.methods).find(|method| method.name == lower && !method.is_private);
                let Some(known) = known else { continue };
                // What the rewrite cannot make fit: a reference, `static`, or `...`.
                let references = function.params.iter().zip(&known.by_ref).any(|(param, by_ref)| param.by_ref != *by_ref);
                let rest = known.variadic && !function.params.iter().any(|param| param.variadic);
                // A type that the method above does not have, or has otherwise: PHP 5 and 7 gave a warning.
                let types = function.params.iter().zip(&known.kinds).any(|(param, kind)| !param.kind.is_empty() && param.kind != *kind);
                if references || rest || types || known.is_static != function.is_static {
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

    #[allow(clippy::too_many_arguments)]
    fn static_call(&mut self, path: &str, line: usize, (class, name): (&str, &str), (tokens, shape): (&[Token], &Outline), at: usize, facts: &Facts, made_static: &HashSet<(String, String)>) {
        if shape.namespaced || ["self", "static", "parent"].contains(&class) || (op(tokens, before(at, 1), "\\") && ident(tokens, before(at, 2)).is_some()) {
            return;
        }
        let lower = name.to_ascii_lowercase();
        let Some((owner, method)) = facts.method(class, &lower) else { return };
        if method.is_static || made_static.contains(&(owner.clone(), lower)) {
            return;
        }
        // A method of the class itself or of one above it is called on the object at hand.
        let around = shape.class_at(at).map(|class| class.name.to_ascii_lowercase());
        let is_static = shape.function_at(at).map_or(true, |function| function.is_static);
        if !facts.call_has_object(around.as_deref().map(|name| (name, is_static)), class) {
            self.add("static-call", path, line, format!("{owner}::{name}()"));
        }
    }

    /// `switch ($text) { case 0: ... case 'a': }`: with a text, the 0 was the first that fits.
    fn switch(&mut self, path: &str, tokens: &[Token], shape: &Outline, values: &Values<'_>, at: usize) {
        let Some(close) = shape.pair.get(at + 1).copied().flatten().filter(|_| op(tokens, at + 1, "(")) else { return };
        let Some(end) = shape.pair.get(close + 1).copied().flatten().filter(|_| op(tokens, close + 1, "{")) else { return };
        if values.of((at + 2, close)) == Value::Number {
            return;
        }
        let (mut number, mut text) = (None, false);
        let mut next = close + 2;
        while next < end {
            if word(tokens, next, "case") {
                match tokens.get(next + 1).map(|token| &token.tok) {
                    Some(Tok::Num) if number.is_none() => number = Some(tokens[next + 1].line),
                    Some(Tok::Str(Some(value))) => text |= value.trim().parse::<f64>().is_err(),
                    _ => {}
                }
            }
            next = shape.pair[next].filter(|&partner| partner > next).unwrap_or(next) + 1;
        }
        if let (Some(line), true) = (number, text) {
            self.add("compare-zero", path, line, "case number");
        }
    }

    /// `continue 2` with one loop around it, `break` with none, `break $n`: PHP 7 and later do not load the file.
    fn jumps(&mut self, path: &str, source: &[u8], tokens: &[Token], shape: &Outline) {
        let place = |at: usize| shape.function_at(at).map(|function| function.word);
        // The ends of the blocks and of the loops around the token, the innermost last.
        let mut blocks: Vec<usize> = Vec::new();
        let mut loops: Vec<(usize, Option<usize>)> = Vec::new();
        for (at, token) in tokens.iter().enumerate() {
            while blocks.last().is_some_and(|&end| end <= at) {
                blocks.pop();
            }
            while loops.last().is_some_and(|&(end, _)| end <= at) {
                loops.pop();
            }
            let name = match &token.tok {
                Tok::Op("{") => {
                    blocks.extend(shape.pair.get(at).copied().flatten());
                    continue;
                }
                Tok::Ident(name) if !op(tokens, before(at, 1), "->") && !op(tokens, before(at, 1), "::") && !word(tokens, before(at, 1), "function") && !word(tokens, before(at, 1), "const") => name.to_ascii_lowercase(),
                _ => continue,
            };
            let body = match name.as_str() {
                "for" | "foreach" | "while" | "switch" if op(tokens, at + 1, "(") => shape.pair.get(at + 1).copied().flatten().map(|close| close + 1),
                "do" => Some(at + 1),
                "break" | "continue" if !op(tokens, at + 1, "(") => {
                    let count = match tokens.get(at + 1) {
                        Some(Token { tok: Tok::Num, start, end, .. }) => std::str::from_utf8(&source[*start..*end]).ok().and_then(|text| text.parse::<usize>().ok()).unwrap_or(1).max(1),
                        Some(Token { tok: Tok::Var(_), .. }) => usize::MAX,
                        _ => 1,
                    };
                    if loops.iter().rev().take(256).filter(|(_, function)| *function == place(at)).count() < count {
                        self.add("not-parsed", path, token.line, if count == usize::MAX { format!("{name} $") } else { format!("{name} {count}") });
                    }
                    continue;
                }
                _ => continue,
            };
            // The `;` after `do {} while ($a)` is no body.
            let Some(body) = body.filter(|&body| !op(tokens, body, ";")) else { continue };
            // A body without braces, or up to `endwhile`: at most to the end of the block around it.
            let end = if op(tokens, body, "{") { shape.pair.get(body).copied().flatten() } else { None };
            loops.push((end.or_else(|| blocks.last().copied()).unwrap_or(tokens.len()), place(at)));
        }
    }

    /// `"Sum: " . $a + $b`.
    fn operators(&mut self, path: &str, tokens: &[Token]) {
        let mut dots = vec![false];
        for (at, token) in tokens.iter().enumerate() {
            let deep = dots.len() > 1;
            let Some(dot) = dots.last_mut() else { return };
            match token.tok {
                Tok::Op("(" | "[" | "{") => dots.push(false),
                Tok::Op(")" | "]" | "}") if deep => {
                    dots.pop();
                }
                Tok::Op(".") => *dot = true,
                Tok::Op(sign @ ("+" | "-")) => {
                    // Between two values: a sign after an operator is the sign of a number.
                    let two = matches!(tokens.get(before(at, 1)).map(|token| &token.tok), Some(Tok::Var(_) | Tok::Num | Tok::Str(_) | Tok::Op(")" | "]" | "}")));
                    if *dot && two {
                        self.add("operator-order", path, token.line, format!(". {sign}"));
                        *dot = false;
                    }
                }
                Tok::Op("*" | "/" | "%" | "->" | "::" | "\\" | "!" | "@" | "++" | "--" | "~" | "$" | "**") | Tok::Var(_) | Tok::Num | Tok::Str(_) => {}
                Tok::Ident(ref name) if !["return", "echo", "print", "and", "or", "xor", "case"].iter().any(|word| name.eq_ignore_ascii_case(word)) => {}
                _ => *dot = false,
            }
        }
    }

    /// A text that starts like SQL and has `$_GET` in it, or beside it without a call around it.
    fn sql(&mut self, path: &str, source: &[u8], tokens: &[Token], shape: &Outline) {
        let sent = |name: &str| ["_GET", "_POST", "_COOKIE", "_REQUEST"].contains(&name) || LONG_ARRAYS.iter().take(3).any(|(old, _)| *old == name);
        let mut free = 0;
        for (at, token) in tokens.iter().enumerate() {
            let Tok::Str(value) = &token.tok else { continue };
            let raw = &source[token.start..token.end];
            let text = value.clone().unwrap_or_else(|| String::from_utf8_lossy(&raw[1.min(raw.len())..raw.len().min(200)]).into_owned());
            if at < free || !looks_like_sql(&text) {
                continue;
            }
            // To the end of the statement: the parts that are put together, over the brackets of calls.
            let mut next = at;
            while next < tokens.len() && next < at + 2_000 && !matches!(tokens[next].tok, Tok::Op(";") | Tok::Close) {
                let found = match &tokens[next].tok {
                    Tok::Str(None) => ["_GET", "_POST", "_COOKIE", "_REQUEST", "HTTP_GET_VARS", "HTTP_POST_VARS", "HTTP_COOKIE_VARS"].iter().any(|name| find(&source[tokens[next].start..tokens[next].end], format!("${name}").as_bytes())),
                    Tok::Var(name) => sent(name) && !(op(tokens, before(next, 1), ")") && op(tokens, before(next, 3), "(")),
                    _ => false,
                };
                if found {
                    self.add("visitor-in-sql", path, tokens[next].line, "");
                    break;
                }
                let is_function = op(tokens, next, "(") && ident(tokens, before(next, 1)).is_some();
                next = if is_function { shape.pair[next].filter(|&partner| partner > next).unwrap_or(next) } else { next } + 1;
            }
            free = next;
        }
    }

    /// The files of the site are in more than one way of writing letters.
    pub fn mixed_charsets(&mut self, path: &str) {
        self.add("charset", path, 1, "");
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
        if !op(tokens, open, "(") {
            return;
        }
        let shown = var(tokens, at + 1).unwrap_or("...");
        let Some(name) = ident(tokens, name_at) else {
            // `$f(&$x)`: what it calls is not known.
            if var(tokens, name_at).is_some() || op(tokens, name_at, "]") {
                self.add("call-by-reference", path, line, format!("$f(&${shown})"));
            }
            return;
        };
        let lower = name.to_ascii_lowercase();
        if op(tokens, before(name_at, 1), "->") || op(tokens, before(name_at, 1), "::") {
            if facts.some_method_takes_reference(&lower, index) != Some(true) {
                self.add("call-by-reference", path, line, format!("{name}(&${shown})"));
            }
        } else if is_call(tokens, name_at) && facts.functions.get(&lower).is_some_and(|by_ref| by_ref.get(index).is_some_and(|by_ref| !by_ref)) {
            self.add("call-by-reference", path, line, format!("{name}(&${shown})"));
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
    visible_lines(&out)
}

fn upper(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

#[cfg(test)]
#[path = "review_test.rs"]
mod tests;
