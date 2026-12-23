//! PHP 4, 5 and 7 code as PHP 8.3 reads it (DESIGN 3C). [`Facts`] says what the files of the site say of each other, then [`rewrite`] changes
//! what PHP 8 no longer parses or links, and nothing else. A file without such code is not changed, byte for byte. No line moves: a
//! finding in the build is on the line of the source. A place that needs a person is in the list of `review.rs`.
//!
//! | Old | In the build |
//! |---|---|
//! | `$s{0}`, `f(){0}`, also in a string (`"{$s{0}}"`) | `$s[0]` |
//! | `$row[name]` (a word that is no constant), `"${row[name]}"` | `$row['name']` |
//! | `(real)` | `(float)` |
//! | `=& new X`, `f(&$x)` | `= new X`, `f($x)` |
//! | `call_user_func('f', &$x)` | `call_user_func_array('f', array(&$x))` |
//! | `implode($list, ',')` | `implode(',', $list)` |
//! | `class A { function A($x) {} }` | `__construct`, and `A` calls it |
//! | `parent::A()`, `A::A()` in a class below `A` | `parent::__construct()`, `A::__construct()` |
//! | `$HTTP_SESSION_VARS`, where it is the global one | `$_SESSION` |
//! | `function __autoload($c)` | `azl_autoload`, registered with `spl_autoload_register` |
//! | `parse_str($text);` | its variables made with `extract` |
//! | `parse_str($text, $list)` in a site that counts on `magic_quotes_gpc` | `azl_parse_str`, which escapes as PHP 5 did |
//! | `a ? b : c ? d : e` | `(a ? b : c) ? d : e`, as PHP 7 read it |
//! | `A::f()` with a `function f()` that needs no object | `static function f()` |
//! | `#[2005] a comment` | `# [2005] a comment`: PHP 8 has attributes there |
//! | `function f($a, $a)` | the first one gets another name: the last one counted |
//! | a method with fewer or stricter parameters than the one it replaces | the missing ones, with a default |
//! | `if (...) { function split() ... }` | only when the build has none |
//!
//! With `--lenient`, `count`, `strlen`, `in_array`, `array_key_exists` and `implode` with an argument that is not surely of the right
//! type go to `\azl\lenient\...` (`compat/azl-compat.php`), which answers as PHP 7 did.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::{
    facts::{find, in_braces, is_call, Facts, Wanted, SHIMS},
    skeleton::{before, ident, op, outline, var, word, Function, Kind, Outline},
    phpscan::{lex_code, lex_full, Tok, Token},
    quotes::{Escaping, PARSERS},
    values::{is_list, Values},
};

/// The built-ins of `--lenient`, and the function that answers for each.
static LENIENT: [(&str, &str); 7] = [
    ("count", "count"),
    ("sizeof", "count"),
    ("strlen", "strlen"),
    ("in_array", "in_array"),
    ("array_key_exists", "array_key_exists"),
    ("implode", "implode"),
    ("join", "implode"),
];

/// The most passes over one file: a chain of ternaries or of nested old calls needs one for each level.
const MAX_PASSES: usize = 24;

/// What one run needs besides the file.
#[derive(Debug)]
pub struct Plan<'a> {
    pub facts: &'a Facts,
    /// From [`Facts::made_static`].
    pub made_static: &'a HashSet<(String, String)>,
    pub lenient: bool,
    /// Whether `parse_str` escapes, as it did on the old server.
    pub escaping: &'a Escaping,
}

/// How often each rewrite was made, by its name.
pub type Counts = BTreeMap<&'static str, usize>;

/// One place that changes, and the group it belongs to: a group is made whole or not at all.
struct Edit {
    from: usize,
    to: usize,
    /// Bytes, not text: old sites are often in ISO 8859-1, and what moves has to stay what it is.
    text: Vec<u8>,
    group: usize,
}

struct Edits<'a> {
    source: &'a [u8],
    list: Vec<Edit>,
    /// The name of each group.
    groups: Vec<&'static str>,
}

impl Edits<'_> {
    /// The first place of a new group.
    fn push(&mut self, what: &'static str, from: usize, to: usize, text: impl Into<Vec<u8>>) {
        self.groups.push(what);
        self.part(from, to, text);
    }

    /// One more place of the last group.
    fn part(&mut self, from: usize, to: usize, text: impl Into<Vec<u8>>) {
        let group = self.groups.len().saturating_sub(1);
        self.list.push(Edit { from, to, text: text.into(), group });
    }

    fn slice(&self, from: usize, to: usize) -> Vec<u8> {
        self.source[from..to].to_vec()
    }

    /// The source with the groups that have no place in common with an earlier one, how often each kind was made, and whether one was left out.
    fn apply(mut self) -> (Vec<u8>, Counts, bool) {
        self.list.sort_by_key(|edit| (edit.from, edit.to, edit.group));
        let mut out: HashSet<usize> = HashSet::new();
        loop {
            let (mut at, mut last, mut found) = (0, usize::MAX, None);
            for edit in self.list.iter().filter(|edit| !out.contains(&edit.group)) {
                if edit.from < at && edit.group != last {
                    found = Some(edit.group.max(last));
                    break;
                }
                if edit.to > at {
                    (at, last) = (edit.to, edit.group);
                }
            }
            match found {
                Some(group) => out.insert(group),
                None => break,
            };
        }
        let mut counts = Counts::new();
        for (group, what) in self.groups.iter().enumerate().filter(|(group, _)| !out.contains(group)) {
            let _ = group;
            *counts.entry(*what).or_default() += 1;
        }
        let mut text = Vec::with_capacity(self.source.len() + self.list.len() * 8);
        let mut at = 0;
        for edit in self.list.iter().filter(|edit| !out.contains(&edit.group)) {
            text.extend_from_slice(&self.source[at.min(edit.from)..edit.from]);
            text.extend_from_slice(&edit.text);
            at = edit.to.max(at);
        }
        text.extend_from_slice(&self.source[at..]);
        (text, counts, !out.is_empty())
    }
}

/// The file as PHP 8.3 reads it; `None` when nothing in it changes (or it is too large to be read whole).
#[must_use]
pub fn rewrite(source: &[u8], plan: &Plan<'_>, counts: &mut Counts) -> Option<Vec<u8>> {
    let mut now: Option<Vec<u8>> = None;
    let mut first = true;
    for _ in 0..MAX_PASSES {
        let bytes = now.as_deref().unwrap_or(source);
        let lexed = lex_full(bytes, true);
        if lexed.capped {
            return None;
        }
        let tokens = &lexed.tokens;
        let shape = outline(tokens);
        let mut edits = Edits { source: bytes, list: Vec::new(), groups: Vec::new() };
        if first {
            let session = session_scope(tokens, &shape);
            simple(tokens, &shape, 0, plan, &mut edits, &|at| session(at));
            // The token of the string that a place is in.
            let around = |place: usize| tokens.partition_point(|token| token.start <= place).saturating_sub(1);
            for &(from, to) in &lexed.inner {
                let code = lex_code(&bytes[from..to]);
                let is_global = session(around(from));
                simple(&code.tokens, &outline(&code.tokens), from, plan, &mut edits, &|_| is_global);
            }
            for &(from, to) in &lexed.names {
                // `${row[name]}`: the first word is the name of the variable.
                let code = lex_code(&bytes[from..to]).tokens;
                if let ([Token { tok: Tok::Ident(_), .. }, open, key, close], Some(name)) = (&code[..], ident(&code, 2)) {
                    if open.tok == Tok::Op("[") && close.tok == Tok::Op("]") {
                        if let Some(text) = quoted_key(name, &bytes[from + key.start..from + key.end], plan.facts) {
                            edits.push("a key without quotes", from + key.start, from + key.end, text);
                        }
                    }
                }
            }
            for &at in &lexed.old_comments {
                edits.push("#[ in a comment", at + 1, at + 1, " ");
            }
            in_plain_strings(tokens, &lexed.inner, &session, &mut edits);
            declarations(tokens, &shape, plan, &mut edits);
        }
        if !first || edits.list.is_empty() {
            ordered(tokens, &shape, plan, &mut edits);
        }
        if edits.list.is_empty() {
            break;
        }
        let (text, made, left_out) = edits.apply();
        for (what, count) in made {
            *counts.entry(what).or_default() += count;
        }
        // What had no place beside another change gets one in the next pass.
        first = first && left_out;
        now = Some(text);
    }
    now
}

/// Words in front of a `(` that is no call.
static NO_CALL: [&str; 34] = [
    "class", "array", "list", "function", "fn", "use", "if", "elseif", "while", "for", "foreach", "switch", "isset", "empty", "unset", "return", "echo", "print", "and", "or", "xor", "catch", "match", "declare", "exit", "die", "include",
    "include_once", "require", "require_once", "case", "else", "clone", "instanceof",
];

/// Starts of the constants of PHP and its extensions: a word like that is no key without quotes.
static CONSTANT_STARTS: [&str; 36] = [
    "PHP_", "E_", "M_", "T_", "PATHINFO_", "CURLOPT_", "CURLINFO_", "CURLE_", "PREG_", "MYSQL_", "MYSQLI_", "PDO", "LC_", "ENT_", "SORT_", "COUNT_", "JSON_", "LOG_", "DIRECTORY_", "FILTER_", "IMAGETYPE_", "IMG_", "UPLOAD_", "SEEK_", "LOCK_",
    "FILE_", "EXTR_", "CREDITS_", "INFO_", "STR_PAD", "LIBXML_", "XML_", "SQLITE", "STREAM_", "SOCK", "DATE_",
];

/// The text for a key without quotes; `None` when it is a constant (or may be one of PHP).
fn quoted_key(name: &str, raw: &[u8], facts: &Facts) -> Option<Vec<u8>> {
    let lower = name.to_ascii_lowercase();
    if ["true", "false", "null"].contains(&lower.as_str()) || name.starts_with("__") || facts.constants.contains(name) || CONSTANT_STARTS.iter().any(|start| name.starts_with(start)) {
        return None;
    }
    let small = name.bytes().any(|byte| byte.is_ascii_lowercase());
    let quoted = [b"'", raw, b"'"].concat();
    Some(if small && !facts.any_constant { quoted } else { [&b"(defined("[..], &quoted, b") ? constant(", &quoted, b") : ", &quoted, b")"].concat() })
}

/// Whether `$HTTP_SESSION_VARS` at a token is the global one: outside of functions, or in one that says `global $HTTP_SESSION_VARS`.
/// Anywhere else it is a variable like others.
fn session_scope<'a>(tokens: &'a [Token], shape: &'a Outline) -> impl Fn(usize) -> bool + 'a {
    let mut named: HashSet<usize> = HashSet::new();
    for at in (0..tokens.len()).filter(|&at| word(tokens, at, "global")) {
        let mut next = at + 1;
        while let Some(name) = var(tokens, next) {
            if let (true, Some(function)) = (name == "HTTP_SESSION_VARS", shape.function_at(at)) {
                named.insert(function.word);
            }
            next += if op(tokens, next + 1, ",") { 2 } else { break };
        }
    }
    move |at| shape.function_at(at).map_or(true, |function| named.contains(&function.word))
}

/// `"Hello $HTTP_SESSION_VARS[user]"`: the name inside a string, outside of the code that is read on its own.
fn in_plain_strings(tokens: &[Token], inner: &[(usize, usize)], session: &dyn Fn(usize) -> bool, edits: &mut Edits<'_>) {
    let name = b"$HTTP_SESSION_VARS";
    for (at, token) in tokens.iter().enumerate().filter(|(_, token)| token.tok == Tok::Str(None)) {
        let text = &edits.source[token.start..token.end];
        if !find(text, name) || !session(at) {
            continue;
        }
        let places: Vec<usize> = text.windows(name.len()).enumerate().filter(|(place, window)| window == name && !text[..*place].ends_with(b"\\") && !text.get(place + name.len()).is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')).map(|(place, _)| token.start + place).collect();
        for place in places {
            if !inner.iter().any(|&(from, to)| from <= place && place < to) {
                edits.push("$HTTP_SESSION_VARS", place, place + name.len(), "$_SESSION");
            }
        }
    }
}

/// An open bracket on the way through the tokens.
struct Frame {
    close: usize,
    /// The word before the bracket, in lower case.
    name: Option<String>,
    /// The bracket is of a call (of a function, a method, a variable or `new`).
    called: bool,
    /// The bracket is of the parameters of a declaration.
    defines: bool,
    /// The references in it stay.
    keeps: bool,
}

/// The rewrites that need no order: each touches tokens of its own. `is_global`: see [`session_scope`].
fn simple(tokens: &[Token], shape: &Outline, base: usize, plan: &Plan<'_>, edits: &mut Edits<'_>, is_global: &dyn Fn(usize) -> bool) {
    // The closing brackets that an old offset may follow: of offsets (`$a{0}{1}`), of calls (`f(){0}`), of names (`$o->{'s'}{0}`).
    let mut holders: HashSet<usize> = HashSet::new();
    let mut frames: Vec<Frame> = Vec::new();
    for (at, token) in tokens.iter().enumerate() {
        while frames.last().is_some_and(|frame| frame.close <= at) {
            frames.pop();
        }
        let (start, end) = (base + token.start, base + token.end);
        let last = before(at, 1);
        let far = tokens.len();
        let holds = |holders: &HashSet<usize>| var(tokens, last).is_some() || op(tokens, last, "]") || holders.contains(&last) || (ident(tokens, last).is_some() && op(tokens, before(at, 2), "->"));
        match &token.tok {
            Tok::Op("(") => {
                let name = ident(tokens, last).map(str::to_ascii_lowercase);
                let defines = word(tokens, before(at, 2), "function") || (op(tokens, before(at, 2), "&") && word(tokens, before(at, 3), "function")) || name.as_deref().is_some_and(|name| name == "function" || name == "fn");
                let member = op(tokens, before(at, 2), "->") || op(tokens, before(at, 2), "::");
                let made = word(tokens, before(at, 2), "new");
                let called = match &name {
                    Some(name) => !defines && (!NO_CALL.contains(&name.as_str()) || member),
                    None => var(tokens, last).is_some() || op(tokens, last, "]") || op(tokens, last, "}") || op(tokens, last, ")") && holders.contains(&last),
                };
                let mut keeps = false;
                if name.as_deref() == Some("call_user_func") && called && !member {
                    // The reference reaches the function only in a list.
                    let given = shape.arguments(tokens, at);
                    if given.iter().skip(1).any(|&(from, _)| op(tokens, from, "&")) {
                        keeps = true;
                        edits.push("call_user_func('f', &$x)", base + tokens[last].start, base + tokens[last].end, "call_user_func_array");
                        edits.part(base + tokens[given[1].0].start, base + tokens[given[1].0].start, "array(");
                        let end = base + tokens[given[given.len() - 1].1 - 1].end;
                        edits.part(end, end, ")");
                    }
                }
                if name.as_deref() == Some("create_function") && called && !member {
                    for (from, _) in shape.arguments(tokens, at).into_iter().filter(|&(from, to)| to == from + 1) {
                        if let Tok::Str(Some(text)) = &tokens[from].tok {
                            if let Some(code) = fragment(text, plan) {
                                edits.push("code in a text for create_function", base + tokens[from].start, base + tokens[from].end, code);
                            }
                        }
                    }
                }
                if let Some(parser) = name.as_deref().filter(|name| PARSERS.contains(name) && called && !member) {
                    let ours = format!("azl_{parser}");
                    let escapes = plan.escaping.is_needed() && is_call(tokens, last);
                    let alone = matches!(tokens.get(before(at, 2)).map(|token| &token.tok), None | Some(Tok::Op(";" | "{" | "}") | Tok::Open));
                    let whole = shape.arguments(tokens, at).len() == 1 && alone;
                    if let Some(close) = shape.pair[at].filter(|&close| whole && op(tokens, close + 1, ";")) {
                        edits.push("parse_str($text)", base + tokens[close].start, base + tokens[close].start, ", $azParsed); extract($azParsed");
                        if escapes {
                            edits.part(base + tokens[last].start, base + tokens[last].end, ours);
                        }
                    } else if escapes {
                        edits.push("parse_str() that escapes", base + tokens[last].start, base + tokens[last].end, ours);
                    }
                }
                if called && !made {
                    holders.extend(shape.pair[at]);
                }
                frames.push(Frame { close: shape.pair[at].unwrap_or(far), name, called, defines, keeps });
                let only_spaces = |from: usize, to: usize| edits.source[from..to].iter().all(|byte| matches!(byte, b' ' | b'\t'));
                if word(tokens, at + 1, "real") && op(tokens, at + 2, ")") && only_spaces(end, base + tokens[at + 1].start) && only_spaces(base + tokens[at + 1].end, base + tokens[at + 2].start) {
                    edits.push("(real)", base + tokens[at + 1].start, base + tokens[at + 1].end, "float");
                }
            }
            Tok::Op("[") => {
                frames.push(Frame { close: shape.pair[at].unwrap_or(far), name: None, called: false, defines: false, keeps: false });
                if let (true, Some(name), true) = (holds(&holders), ident(tokens, at + 1), op(tokens, at + 2, "]")) {
                    let (from, to) = (base + tokens[at + 1].start, base + tokens[at + 1].end);
                    if let Some(text) = quoted_key(name, &edits.source[from..to], plan.facts) {
                        edits.push("a key without quotes", from, to, text);
                    }
                }
            }
            Tok::Op("{") => {
                frames.push(Frame { close: shape.pair[at].unwrap_or(far), name: None, called: false, defines: false, keeps: false });
                if op(tokens, last, "->") || op(tokens, last, "$") {
                    // `$o->{'name'}`, `${'name'}`: an offset may follow.
                    holders.extend(shape.pair[at]);
                    continue;
                }
                let holder = holds(&holders) || matches!(tokens.get(last).map(|token| &token.tok), Some(Tok::Str(_)));
                let Some(close) = shape.pair[at].filter(|&close| holder && close > at + 1) else { continue };
                // An offset is one expression; the hooks of a property (`$x { get; }`) are not.
                let mut index = at + 1;
                while index < close && !(op(tokens, index, ";") || op(tokens, index, "=>") || tokens[index].tok == Tok::Close) {
                    index = shape.pair[index].filter(|&partner| partner > index).unwrap_or(index) + 1;
                }
                if index < close {
                    continue;
                }
                edits.push("an offset in braces", start, end, "[");
                edits.part(base + tokens[close].start, base + tokens[close].end, "]");
                holders.insert(close);
            }
            Tok::Var(name) if name == "HTTP_SESSION_VARS" => {
                // `global $_SESSION` is an error, and the old line does nothing. As a parameter, or unset, it is a variable like others.
                let mut first = at;
                while op(tokens, before(first, 1), ",") && var(tokens, before(first, 2)).is_some() && at - first < 128 {
                    first -= 2;
                }
                let whole = op(tokens, at + 1, ")") || op(tokens, at + 1, ",");
                let its_own = frames.last().is_some_and(|frame| frame.defines || (frame.name.as_deref() == Some("unset") && whole));
                if !word(tokens, before(first, 1), "global") && !its_own && is_global(at) {
                    edits.push("$HTTP_SESSION_VARS", start, end, "$_SESSION");
                }
            }
            Tok::Str(Some(name)) if name == "HTTP_SESSION_VARS" && op(tokens, last, "[") && var(tokens, before(at, 2)) == Some("GLOBALS") => {
                edits.push("$HTTP_SESSION_VARS", start, end, "'_SESSION'");
            }
            Tok::Op("&") if word(tokens, at + 1, "new") => edits.push("=& new", start, end, ""),
            Tok::Op("&") if (op(tokens, last, "(") || op(tokens, last, ",")) && (var(tokens, at + 1).is_some() || op(tokens, at + 1, "$") || (ident(tokens, at + 1).is_some() && op(tokens, at + 2, "::"))) => {
                if frames.last().is_some_and(|frame| frame.called && !frame.keeps) {
                    edits.push("f(&$x)", start, end, "");
                }
            }
            Tok::Str(Some(name)) if name.eq_ignore_ascii_case("__autoload") => {
                let asks = ["spl_autoload_register", "spl_autoload_unregister", "function_exists", "is_callable", "call_user_func"];
                if frames.last().and_then(|frame| frame.name.as_deref()).is_some_and(|name| asks.contains(&name)) {
                    edits.push("__autoload", start, end, "'azl_autoload'");
                }
            }
            Tok::Ident(name) if name.eq_ignore_ascii_case("__autoload") && op(tokens, at + 1, "(") && !op(tokens, last, "->") && !op(tokens, last, "::") => {
                if !word(tokens, last, "function") {
                    edits.push("__autoload", start, end, "azl_autoload");
                    continue;
                }
                let Some(function) = shape.functions.iter().find(|function| function.at == at && shape.class_at(at).is_none()) else { continue };
                let Some((_, close)) = function.body else { continue };
                edits.push("__autoload", start, end, "azl_autoload");
                // PHP 5 knew a function at the top of a file from its first line on.
                let opened = matches!(tokens.first(), Some(token) if token.tok == Tok::Open) && !edits.source[base + tokens[0].start..base + tokens[0].end].ends_with(b"=") && !word(tokens, 1, "namespace") && !word(tokens, 1, "declare");
                let place = if frames.is_empty() && opened { base + tokens[0].end } else { base + tokens[close].end };
                edits.part(place, place, " spl_autoload_register('azl_autoload');");
            }
            // `parent::Name(...)`, `Name::Name(...)`: the constructor of a class above, which has its new name.
            Tok::Ident(name) if op(tokens, last, "::") && op(tokens, at + 1, "(") && !shape.namespaced => {
                let lower = name.to_ascii_lowercase();
                let Some(class) = shape.class_at(at).filter(|class| !class.name.is_empty() && plan.facts.has_old_constructor(&lower)) else { continue };
                let qualifier = ident(tokens, before(at, 2)).unwrap_or("").to_ascii_lowercase();
                let here = class.name.to_ascii_lowercase();
                let from = if qualifier == "parent" { class.extends.first().map(|parent| parent.to_ascii_lowercase()) } else { Some(qualifier.clone()) };
                // The method that the name means there has to be that constructor, and not one of a class between.
                let meant = from.filter(|from| plan.facts.above(&here).contains(from)).and_then(|from| plan.facts.method(&from, &lower)).is_some_and(|(owner, _)| owner == lower);
                if !meant || (qualifier != "parent" && qualifier != lower) {
                    continue;
                }
                if qualifier == lower || class.extends.first().is_some_and(|parent| parent.eq_ignore_ascii_case(name)) {
                    edits.push("parent::Name()", start, end, "__construct");
                } else {
                    // Over the head of the class right above.
                    edits.push("parent::Name()", base + tokens[before(at, 2)].start, end, format!("{name}::__construct"));
                }
            }
            _ => {}
        }
    }
}

/// The code of a text for `create_function`, rewritten, as a text in single quotes; `None` when it stays.
fn fragment(text: &str, plan: &Plan<'_>) -> Option<Vec<u8>> {
    let source = text.as_bytes();
    let lexed = lex_code(source);
    if lexed.capped || !text.is_ascii() {
        return None;
    }
    let mut edits = Edits { source, list: Vec::new(), groups: Vec::new() };
    simple(&lexed.tokens, &outline(&lexed.tokens), 0, plan, &mut edits, &|_| false);
    if edits.list.is_empty() {
        return None;
    }
    let (code, _, _) = edits.apply();
    let mut out = vec![b'\''];
    for byte in code {
        if byte == b'\'' || byte == b'\\' {
            out.push(b'\\');
        }
        out.push(byte);
    }
    out.push(b'\'');
    Some(out)
}

/// The rewrites of declarations: old constructors, methods that are called without an object, signatures that do not fit.
fn declarations(tokens: &[Token], shape: &Outline, plan: &Plan<'_>, edits: &mut Edits<'_>) {
    let inner = in_braces(tokens, shape);
    for function in &shape.functions {
        let mut last: HashMap<&str, usize> = HashMap::new();
        for (index, param) in function.params.iter().enumerate() {
            last.insert(param.name.as_str(), index);
        }
        for (index, param) in function.params.iter().enumerate().filter(|(index, param)| last.get(param.name.as_str()) != Some(index)) {
            edits.push("function f($a, $a)", tokens[param.at].start, tokens[param.at].end, format!("$azSame{index}"));
        }
        // `if (version_compare(...)) { function split() {...} }`: the build has it already when the block runs.
        let name = function.name.as_deref().unwrap_or("").to_ascii_lowercase();
        // `if (!function_exists('split')) { function split`: says so itself.
        let asked = before(function.word, 1).checked_sub(6).is_some_and(|from| {
            let guard = &tokens[from..function.word];
            word(guard, 1, "function_exists") && op(guard, 0, "!") && op(guard, 2, "(") && matches!(&guard[3].tok, Tok::Str(Some(text)) if text.eq_ignore_ascii_case(&name)) && op(guard, 4, ")") && op(guard, 5, ")") && op(guard, 6, "{")
        });
        if let (true, Some((_, close))) = (inner[function.word] && !asked && function.class.is_none() && !shape.namespaced && SHIMS.contains(&name.as_str()), function.body) {
            edits.push("if (...) { function split() }", tokens[function.word].start, tokens[function.word].start, format!("if (!function_exists('{name}')) {{ "));
            edits.part(tokens[close].end, tokens[close].end, " }");
        }
    }
    if shape.namespaced {
        return;
    }
    for function in &shape.functions {
        let (Some(name), Some(class)) = (&function.name, function.class.map(|class| &shape.classes[class])) else { continue };
        if class.name.is_empty() {
            continue;
        }
        let (lower, owner) = (name.to_ascii_lowercase(), class.name.to_ascii_lowercase());
        if class.kind == Kind::Class && lower == owner && !function.is_static && plan.facts.has_old_constructor(&owner) {
            edits.push("a PHP 4 constructor", tokens[function.at].start, tokens[function.at].end, "__construct");
            if let Some(alias) = alias_of(tokens, function, name, plan.facts, edits) {
                let end = function.body.map_or(tokens[function.close].end, |(_, close)| tokens[close].end);
                edits.part(end, end, alias);
            }
            continue;
        }
        if plan.made_static.contains(&(owner.clone(), lower.clone())) && !function.is_static {
            edits.push("A::f() without an object", tokens[function.word].start, tokens[function.word].start, "static ");
        }
        if lower.starts_with("__") || function.is_private {
            continue;
        }
        if let Some(wanted) = plan.facts.wanted(&owner, &lower, (function.required(), function.params.len())) {
            fit(tokens, function, &wanted, edits);
        }
    }
}

/// The method with the old name, which calls the constructor of its own class. `None` when a class of the family has a method of that name
/// (two signatures would have to fit; the list names the place), or a comment stands between the parameters.
fn alias_of(tokens: &[Token], function: &Function, name: &str, facts: &Facts, edits: &Edits<'_>) -> Option<Vec<u8>> {
    let (from, to) = function.body?;
    if !facts.keeps_old_name(&name.to_ascii_lowercase()) {
        return None;
    }
    let params = edits.slice(tokens[function.open].end, tokens[function.close].start);
    if find(&params, b"//") || find(&params, b"#") || find(&params, b"/*") || !name.is_ascii() || function.params.iter().any(|param| !param.name.is_ascii()) {
        return None;
    }
    let params: Vec<u8> = params.into_iter().map(|byte| if matches!(byte, b'\r' | b'\n') { b' ' } else { byte }).collect();
    // A constructor that counts what it was given gets just that; a reference reaches it by its name only.
    let counts = (from..to).any(|at| ["func_get_args", "func_num_args", "func_get_arg"].iter().any(|known| word(tokens, at, known)));
    let given = if counts && !function.params.iter().any(|param| param.by_ref) {
        "...func_get_args()".to_string()
    } else {
        function.params.iter().map(|param| format!("{}${}", if param.variadic { "..." } else { "" }, param.name)).collect::<Vec<_>>().join(", ")
    };
    let head = format!(" {} function {name}(", function.visibility.as_deref().unwrap_or("public"));
    Some([head.as_bytes(), &params, format!(") {{ self::__construct({given}); }}").as_bytes()].concat())
}

/// Makes the parameters of a method accept what the one above accepts.
fn fit(tokens: &[Token], function: &Function, wanted: &Wanted, edits: &mut Edits<'_>) {
    if function.params.iter().any(|param| param.variadic) {
        return;
    }
    let own = function.required();
    for param in function.params.iter().skip(wanted.required).take(own.saturating_sub(wanted.required)).filter(|param| !param.optional) {
        edits.push("a parameter that the class above does not ask for", tokens[param.last].end, tokens[param.last].end, " = null");
    }
    let have = function.params.len();
    let missing = wanted.total.saturating_sub(have);
    if missing > 0 && missing <= 64 {
        // The names are free: a parameter of the source has no such name.
        let list: Vec<String> = (0..missing).map(|at| format!("{}$azMore{at} = null", if wanted.by_ref.get(have + at) == Some(&true) { "&" } else { "" })).collect();
        let text = format!("{}{}", if function.params.is_empty() { "" } else { ", " }, list.join(", "));
        let at = function.params.last().map_or(tokens[function.open].end, |param| tokens[param.last].end);
        edits.push("a parameter that the class above has", at, at, text);
    }
}

/// The rewrites that move text: one level for each pass, on the result of the pass before.
fn ordered(tokens: &[Token], shape: &Outline, plan: &Plan<'_>, edits: &mut Edits<'_>) {
    ternaries(tokens, shape, edits);
    if !edits.list.is_empty() {
        // The brackets first; what stands in them moves in the next pass.
        return;
    }
    let values = Values::new(tokens, shape);
    let mut free = 0;
    for at in 0..tokens.len() {
        let Some(name) = ident(tokens, at).map(str::to_ascii_lowercase) else { continue };
        if at < free || !is_call(tokens, at) || plan.facts.functions.contains_key(&name) {
            continue;
        }
        let arguments = shape.arguments(tokens, at + 1);
        if name == "implode" || name == "join" {
            if let [one, two] = arguments[..] {
                if is_glue(tokens, two) && !is_glue(tokens, one) {
                    let spans = |(from, to): (usize, usize)| (tokens[from].start, tokens[to - 1].end);
                    let (one, two) = (spans(one), spans(two));
                    let (left, right) = (edits.slice(one.0, one.1), edits.slice(two.0, two.1));
                    edits.push("implode($list, ',')", one.0, one.1, right);
                    edits.part(two.0, two.1, left);
                    // What is inside waits for the next pass.
                    free = shape.pair[at + 1].unwrap_or(at);
                    continue;
                }
            }
        }
        if !plan.lenient {
            continue;
        }
        let Some((_, gentle)) = LENIENT.iter().find(|(known, _)| *known == name) else { continue };
        if !is_certain(tokens, &values, gentle, &arguments) {
            let from = if op(tokens, before(at, 1), "\\") { tokens[at - 1].start } else { tokens[at].start };
            edits.push("--lenient", from, tokens[at].end, format!("\\azl\\lenient\\{gentle}"));
        }
    }
}

/// A text that is written out, or `PHP_EOL`: the glue of `implode`, never its list.
fn is_glue(tokens: &[Token], (from, to): (usize, usize)) -> bool {
    to == from + 1 && (matches!(tokens[from].tok, Tok::Str(_)) || matches!(ident(tokens, from), Some("PHP_EOL" | "DIRECTORY_SEPARATOR")))
}

/// Whether the call answers in PHP 8 as it did in PHP 7, whatever the values are.
fn is_certain(tokens: &[Token], values: &Values<'_>, name: &str, arguments: &[(usize, usize)]) -> bool {
    let list = |index: usize| arguments.get(index).is_some_and(|&span| is_list(&values.of(span)));
    match name {
        "count" => list(0),
        // Only a list is refused, and a text, a number or null is not.
        "strlen" => arguments.first().is_some_and(|&span| values.of(span).is_plain()),
        "in_array" => list(1) && arguments.get(2).is_some_and(|&(from, to)| to == from + 1 && word(tokens, from, "true")),
        "array_key_exists" => list(1) && arguments.first().is_some_and(|&span| values.of(span).is_plain()),
        _ => arguments.len() == 2 && list(1) || arguments.len() == 1 && list(0),
    }
}

/// `a ? b : c ? d : e`: brackets around the first one, which is how PHP 7 read it.
fn ternaries(tokens: &[Token], shape: &Outline, edits: &mut Edits<'_>) {
    /// The ternaries of one level: where the expression starts, and what was seen of the current one.
    #[derive(Clone, Copy)]
    struct Level {
        start: usize,
        asked: usize,
        whole: bool,
        short: bool,
    }
    let fresh = |start: usize| Level { start, asked: 0, whole: false, short: false };
    let mut levels = vec![fresh(0)];
    for (at, token) in tokens.iter().enumerate() {
        let Some(level) = levels.last_mut() else { break };
        match &token.tok {
            Tok::Op("(" | "[" | "{") => levels.push(fresh(at + 1)),
            Tok::Op(")" | "]" | "}") => {
                if levels.len() > 1 {
                    levels.pop();
                }
                if token.tok == Tok::Op("}") && !op(tokens, at + 1, "->") && !op(tokens, at + 1, "[") {
                    if let (Some(level), Some(open)) = (levels.last_mut(), shape.pair[at]) {
                        // The end of a block starts a statement; the end of `$a->{'x'}` does not.
                        if !op(tokens, before(open, 1), "->") && !op(tokens, before(open, 1), "$") {
                            *level = fresh(at + 1);
                        }
                    }
                }
            }
            Tok::Op(";" | "," | "=>" | "=" | "+=" | "-=" | "*=" | "/=" | ".=" | "%=" | "&=" | "|=" | "^=" | "<<=" | ">>=" | "**=" | "??=") | Tok::Open | Tok::Close => *level = fresh(at + 1),
            Tok::Ident(name) if ["return", "echo", "print", "and", "or", "xor", "case", "yield", "throw", "else", "do", "include", "include_once", "require", "require_once"].iter().any(|word| name.eq_ignore_ascii_case(word)) && !op(tokens, before(at, 1), "->") && !op(tokens, before(at, 1), "::") => {
                *level = fresh(at + 1);
            }
            Tok::Op("?") => {
                let short = op(tokens, at + 1, ":");
                if level.whole && level.asked == 0 && !(level.short && short) {
                    edits.push("a ? b : c ? d : e", tokens[level.start].start, tokens[level.start].start, "(");
                    edits.part(tokens[at - 1].end, tokens[at - 1].end, ")");
                    // One level of the chain for each pass.
                    *level = fresh(at + 1);
                    continue;
                }
                level.asked += 1;
                level.short = short;
            }
            Tok::Op(":") => {
                if level.asked > 0 {
                    level.asked -= 1;
                    level.whole = level.asked == 0;
                } else {
                    // The end of a label, of a return type or of the name of an argument.
                    *level = fresh(at + 1);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
#[path = "legacy_test.rs"]
mod tests;
