//! PHP 4, 5 and 7 code as PHP 8.3 reads it (DESIGN 3C). Two passes over the PHP files of a site: [`Facts`] collects what the files
//! say of each other (classes, functions, constants), then [`rewrite`] changes what PHP 8 no longer parses or links, and nothing
//! else. A file without such code is not changed, byte for byte. No line moves: a finding in the build is on the line of the source.
//!
//! | Old | In the build |
//! |---|---|
//! | `$s{0}`, also in a string (`"{$s{0}}"`) | `$s[0]` |
//! | `$row[name]` (a word that is no constant) | `$row['name']` |
//! | `(real)` | `(float)` |
//! | `=& new X`, `f(&$x)` | `= new X`, `f($x)` |
//! | `implode($list, ',')` | `implode(',', $list)` |
//! | `class A { function A($x) {} }` | `__construct`, and `A` calls it |
//! | `$HTTP_SESSION_VARS` | `$_SESSION` |
//! | `function __autoload($c)` | registered with `spl_autoload_register` |
//! | `a ? b : c ? d : e` | `(a ? b : c) ? d : e`, as PHP 7 read it |
//! | `A::f()` with `function f()` that uses no `$this` | `static function f()` |
//! | `#[2005] a comment` | `# [2005] a comment`: PHP 8 has attributes there |
//! | `function f($a, $a)` | the first one gets another name: the last one counted |
//! | a method with fewer or stricter parameters than the one it replaces | the missing ones, with a default |
//!
//! With `--lenient`, `count`, `strlen`, `in_array`, `array_key_exists` and `implode` with an argument that is not surely of the right
//! type go to `\azl\lenient\...` (`compat/azl-compat.php`), which answers as PHP 7 did.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::{
    outline::{before, ident, op, outline, var, word, Function, Kind, Outline},
    phpscan::{lex_code, lex_full, Tok, Token},
    values::{is_list, Values},
};

/// What `compat/azl-compat.php` brings back.
pub static SHIMS: [&str; 78] = [
    "create_function", "each", "ereg", "ereg_replace", "eregi", "eregi_replace", "get_magic_quotes_gpc", "get_magic_quotes_runtime", "is_real", "magic_quotes_runtime", "money_format", "mysql",
    "mysql_affected_rows", "mysql_client_encoding", "mysql_close", "mysql_connect", "mysql_create_db", "mysql_data_seek", "mysql_db_name", "mysql_db_query", "mysql_dbname", "mysql_drop_db",
    "mysql_errno", "mysql_error", "mysql_escape_string", "mysql_fetch_array", "mysql_fetch_assoc", "mysql_fetch_field", "mysql_fetch_lengths", "mysql_fetch_object", "mysql_fetch_row",
    "mysql_field_flags", "mysql_field_len", "mysql_field_name", "mysql_field_seek", "mysql_field_table", "mysql_field_type", "mysql_fieldflags", "mysql_fieldlen", "mysql_fieldname",
    "mysql_fieldtable", "mysql_fieldtype", "mysql_free_result", "mysql_freeresult", "mysql_get_client_info", "mysql_get_host_info", "mysql_get_proto_info", "mysql_get_server_info", "mysql_info",
    "mysql_insert_id", "mysql_list_dbs", "mysql_list_fields", "mysql_list_processes", "mysql_list_tables", "mysql_listdbs", "mysql_listfields", "mysql_listtables", "mysql_num_fields",
    "mysql_num_rows", "mysql_numfields", "mysql_numrows", "mysql_pconnect", "mysql_ping", "mysql_query", "mysql_real_escape_string", "mysql_result", "mysql_select_db", "mysql_selectdb",
    "mysql_set_charset", "mysql_stat", "mysql_table_name", "mysql_tablename", "mysql_thread_id", "mysql_unbuffered_query", "set_magic_quotes_runtime", "split", "spliti", "sql_regcase",
];

/// The variables that PHP 5.4 removed, and what each is now. The one of the session is not here: `session_start` makes a new
/// `$_SESSION`, so its name is changed in the code.
pub static LONG_ARRAYS: [(&str, &str); 6] = [
    ("HTTP_GET_VARS", "_GET"),
    ("HTTP_POST_VARS", "_POST"),
    ("HTTP_COOKIE_VARS", "_COOKIE"),
    ("HTTP_SERVER_VARS", "_SERVER"),
    ("HTTP_ENV_VARS", "_ENV"),
    ("HTTP_POST_FILES", "_FILES"),
];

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

/// Built-ins that call a function by the name they are given.
static TAKE_NAMES: [&str; 16] = [
    "array_map", "array_walk", "array_walk_recursive", "array_filter", "array_reduce", "usort", "uasort", "uksort", "call_user_func", "call_user_func_array", "preg_replace_callback", "register_shutdown_function", "set_error_handler",
    "ob_start", "is_callable", "array_udiff",
];

/// The most files, classes and constants that are kept in mind.
const MAX_NAMES: usize = 200_000;
/// The most classes of one name that are kept (copies of a file in several folders).
const MAX_SAME_NAME: usize = 16;
/// The most passes over one file: a chain of ternaries or of nested old calls needs one for each level.
const MAX_PASSES: usize = 24;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Method {
    pub name: String,
    pub is_static: bool,
    pub is_private: bool,
    pub required: usize,
    pub total: usize,
    pub variadic: bool,
    pub by_ref: Vec<bool>,
    pub uses_this: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClassFact {
    pub parents: Vec<String>,
    pub is_class: bool,
    pub methods: Vec<Method>,
    /// The constructor is the method with the name of the class (PHP 4).
    pub old_constructor: bool,
}

/// What the files of a site say of each other. Names are in lower case. The classes of a file with a `namespace` are not in it: such
/// code is of PHP 5.3 or later, a name without its namespace says little, and nothing here changes its classes.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub classes: HashMap<String, Vec<ClassFact>>,
    /// Each method name, and the class that has it when only one does.
    method_in: HashMap<String, Option<String>>,
    /// The functions of the site and which parameters they take by reference.
    pub functions: HashMap<String, Vec<bool>>,
    /// As written: a constant has one spelling.
    pub constants: HashSet<String>,
    /// `define($name, ...)`: a constant may have any name.
    pub any_constant: bool,
    /// The shims that the site calls or names in a string.
    pub shims: BTreeSet<String>,
    /// Functions with the name of a shim that the site defines itself, without a look whether it is there.
    pub own_shims: BTreeSet<String>,
    pub long_arrays: BTreeSet<String>,
    /// Methods that are called as `Class::method` from outside the class.
    pub static_calls: HashSet<(String, String)>,
    /// `self::callee()` in a method: the class, the method, the callee.
    self_calls: HashSet<(String, String, String)>,
    /// The site calls mysqli itself, and names none of its exceptions.
    pub mysqli: bool,
    pub mysqli_throws: bool,
    /// The site has code that only PHP 8 reads, so it ran there: a method with the name of its class is no constructor.
    pub is_php_8: bool,
}

fn uses_this(source: &[u8], tokens: &[Token], inner: &[(usize, usize)], body: Option<(usize, usize)>) -> bool {
    let Some((from, to)) = body else { return true };
    let this = |at: usize| var(tokens, at) == Some("this") || word(tokens, at, "parent") || matches!(&tokens[at].tok, Tok::Str(None)) && find(&source[tokens[at].start..tokens[at].end], b"$this");
    let code = |name: &str| (from..to).any(|at| word(tokens, at, name) && is_call(tokens, at));
    // `compact('a', 'b')` reads the variables it names; one that is not written out may be `this`.
    let packs = |at: usize| {
        word(tokens, at, "compact") && is_call(tokens, at) && {
            let mut next = at + 2;
            while matches!(tokens.get(next).map(|token| &token.tok), Some(Tok::Str(Some(name))) if name != "this") && op(tokens, next + 1, ",") {
                next += 2;
            }
            !(matches!(tokens.get(next).map(|token| &token.tok), Some(Tok::Str(Some(name))) if name != "this") && op(tokens, next + 1, ")"))
        }
    };
    (from..to).any(|at| this(at) || packs(at)) || code("get_defined_vars") || code("eval") || inner.iter().any(|&(start, end)| start > tokens[from].start && end < tokens[to].end && find(&source[start..end], b"$this"))
}

fn find(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|window| window == needle)
}

/// Whether the word at `at` is called as a function: no method, no definition, no `new`.
pub(super) fn is_call(tokens: &[Token], at: usize) -> bool {
    let last = before(at, 1);
    let named = op(tokens, last, "->") || op(tokens, last, "::") || word(tokens, last, "function") || word(tokens, last, "new") || (op(tokens, last, "&") && word(tokens, before(at, 2), "function"));
    // `\split(...)` is the function, `Name\split(...)` is not.
    let foreign = op(tokens, last, "\\") && ident(tokens, before(at, 2)).is_some_and(|name| !["return", "echo", "print", "and", "or", "xor", "case", "else", "new"].contains(&name.to_ascii_lowercase().as_str()));
    op(tokens, at + 1, "(") && !named && !foreign
}

impl Facts {
    /// Reads one file.
    pub fn add(&mut self, source: &[u8]) {
        let lexed = lex_full(source, true);
        let tokens = &lexed.tokens;
        let shape = outline(tokens);
        let mut own: Vec<Vec<&Function>> = vec![Vec::new(); shape.classes.len()];
        for function in &shape.functions {
            if let Some(class) = function.class {
                own[class].push(function);
            }
        }
        for (class, functions) in shape.classes.iter().zip(own) {
            if class.name.is_empty() || shape.namespaced || self.classes.len() >= MAX_NAMES {
                continue;
            }
            let methods: Vec<Method> = functions
                .into_iter()
                .filter_map(|function| {
                    Some(Method {
                        name: function.name.as_ref()?.to_ascii_lowercase(),
                        is_static: function.is_static,
                        is_private: function.is_private,
                        required: function.required(),
                        total: function.params.iter().filter(|param| !param.variadic).count(),
                        variadic: function.params.iter().any(|param| param.variadic),
                        by_ref: function.params.iter().map(|param| param.by_ref).collect(),
                        uses_this: uses_this(source, tokens, &lexed.inner, function.body),
                    })
                })
                .collect();
            let name = class.name.to_ascii_lowercase();
            let old_constructor = class.kind == Kind::Class && has_old_constructor(&name, &methods);
            let parents = class.extends.iter().chain(&class.implements).map(|parent| parent.to_ascii_lowercase()).collect();
            for method in &methods {
                match self.method_in.get_mut(&method.name) {
                    Some(class) if class.as_ref() != Some(&name) => *class = None,
                    Some(_) => {}
                    None => {
                        self.method_in.insert(method.name.clone(), Some(name.clone()));
                    }
                }
            }
            let known = self.classes.entry(name).or_default();
            if known.len() < MAX_SAME_NAME {
                known.push(ClassFact { parents, is_class: class.kind == Kind::Class, methods, old_constructor });
            }
        }
        self.is_php_8 |= has_php_8(source, tokens, &shape);
        let guarded: HashSet<String> = (0..tokens.len())
            .filter(|&at| word(tokens, at, "function_exists"))
            .filter_map(|at| if let Some(Tok::Str(Some(name))) = tokens.get(at + 2).map(|token| &token.tok) { Some(name.to_ascii_lowercase()) } else { None })
            .collect();
        for function in shape.functions.iter().filter(|function| shape.class_at(function.word).is_none()) {
            let Some(name) = function.name.as_ref().map(|name| name.to_ascii_lowercase()) else { continue };
            if !shape.namespaced && SHIMS.contains(&name.as_str()) && !guarded.contains(&name) {
                self.own_shims.insert(name.clone());
            }
            if self.functions.len() < MAX_NAMES {
                self.functions.insert(name, function.params.iter().map(|param| param.by_ref).collect());
            }
        }
        // The variables that are called: `$f = 'split'; $f(...)`.
        let called: HashSet<&str> = (0..tokens.len()).filter(|&at| op(tokens, at + 1, "(")).filter_map(|at| var(tokens, at)).collect();
        // The open round brackets, and whether each is of a function that takes the name of another one.
        let mut calls: Vec<(usize, bool)> = Vec::new();
        for (at, token) in tokens.iter().enumerate() {
            while calls.last().is_some_and(|(close, _)| *close <= at) {
                calls.pop();
            }
            match &token.tok {
                Tok::Op("(") => calls.push((shape.pair[at].unwrap_or(tokens.len()), ident(tokens, before(at, 1)).is_some_and(|name| TAKE_NAMES.iter().any(|known| name.eq_ignore_ascii_case(known))))),
                // `[$this, 'split']` is a method.
                Tok::Op("[") => calls.push((shape.pair[at].unwrap_or(tokens.len()), false)),
                Tok::Ident(name) => self.add_word(tokens, &shape, at, name, &guarded),
                Tok::Var(name) if LONG_ARRAYS.iter().any(|(old, _)| old == name) => {
                    self.long_arrays.insert(name.clone());
                }
                // A function by its name: array_map('mysql_escape_string', $list).
                Tok::Str(Some(text)) if SHIMS.contains(&text.to_ascii_lowercase().as_str()) => {
                    let by_variable = op(tokens, before(at, 1), "=") && var(tokens, before(at, 2)).is_some_and(|name| called.contains(name));
                    if by_variable || calls.last().is_some_and(|(_, takes)| *takes) {
                        self.shims.insert(text.to_ascii_lowercase());
                    }
                }
                _ => {}
            }
        }
    }

    fn add_word(&mut self, tokens: &[Token], shape: &Outline, at: usize, name: &str, guarded: &HashSet<String>) {
        let lower = name.to_ascii_lowercase();
        self.mysqli_throws |= lower == "mysqli_sql_exception" || lower == "mysqli_report";
        if lower == "define" && is_call(tokens, at) {
            match tokens.get(at + 2).map(|token| &token.tok) {
                Some(Tok::Str(Some(constant))) if op(tokens, at + 3, ",") && self.constants.len() < MAX_NAMES => {
                    self.constants.insert(constant.trim_start_matches('\\').rsplit('\\').next().unwrap_or("").to_string());
                }
                _ => self.any_constant = true,
            }
        } else if lower == "defined" && is_call(tokens, at) {
            // Code that asks for the constant reads it as one.
            if let Some(Tok::Str(Some(constant))) = tokens.get(at + 2).map(|token| &token.tok).filter(|_| self.constants.len() < MAX_NAMES) {
                self.constants.insert(constant.clone());
            }
        } else if lower == "const" {
            let mut next = at + 1;
            while let Some(constant) = ident(tokens, next).filter(|_| self.constants.len() < MAX_NAMES) {
                if op(tokens, next + 1, "=") {
                    self.constants.insert(constant.to_string());
                }
                next += 1;
            }
        } else if op(tokens, at + 1, "::") && ident(tokens, at + 2).is_some() && op(tokens, at + 3, "(") {
            let method = ident(tokens, at + 2).unwrap_or("").to_ascii_lowercase();
            if lower == "self" || lower == "static" {
                let here = shape.class_at(at).filter(|class| !class.name.is_empty() && !shape.namespaced && self.self_calls.len() < MAX_NAMES);
                if let (Some(class), Some(caller)) = (here, shape.function_at(at).and_then(|function| function.name.as_ref())) {
                    self.self_calls.insert((class.name.to_ascii_lowercase(), caller.to_ascii_lowercase(), method));
                }
            } else if lower != "parent" && !(op(tokens, before(at, 1), "\\") && ident(tokens, before(at, 2)).is_some()) && !shape.namespaced && shape.class_at(at).map_or(true, |class| !class.name.eq_ignore_ascii_case(name) || shape.function_at(at).is_some_and(|function| function.is_static)) && self.static_calls.len() < MAX_NAMES {
                self.static_calls.insert((lower, method));
            }
        } else if is_call(tokens, at) {
            if SHIMS.contains(&lower.as_str()) {
                // Code that asks whether the function is there runs without it; but without mysql_* it says that the server is wrong.
                if !guarded.contains(&lower) || lower.starts_with("mysql") {
                    self.shims.insert(lower);
                }
            } else if lower.starts_with("mysqli_") {
                self.mysqli = true;
            }
        } else if lower == "mysqli" && word(tokens, before(at, 1), "new") {
            self.mysqli = true;
        }
    }

    fn class(&self, name: &str) -> impl Iterator<Item = &ClassFact> {
        self.classes.get(name).into_iter().flatten()
    }

    /// The names of all classes above `name`, at most 64.
    #[must_use]
    pub fn above(&self, name: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut next = vec![name.to_string()];
        while let Some(name) = next.pop() {
            for parent in self.class(&name).flat_map(|class| &class.parents) {
                if out.len() < 64 && !out.contains(parent) {
                    out.push(parent.clone());
                    next.push(parent.clone());
                }
            }
        }
        out
    }

    /// The method `name` of the class or of one above it.
    #[must_use]
    pub fn method(&self, class: &str, name: &str) -> Option<(String, &Method)> {
        std::iter::once(class.to_string()).chain(self.above(class)).find_map(|class| self.class(&class).flat_map(|fact| &fact.methods).find(|method| method.name == name).map(|method| (class.clone(), method)))
    }

    fn has_old_constructor(&self, class: &str) -> bool {
        !self.is_php_8 && self.class(class).any(|class| class.old_constructor)
    }

    /// The methods with the names that a class above has too, for each class: built once, for the methods that become static.
    #[must_use]
    pub fn made_static(&self) -> HashSet<(String, String)> {
        // A method that another class of the same family declares too stays as it is: static and not static do not mix.
        let mut families: BTreeMap<(&str, &str), usize> = BTreeMap::new();
        for (name, facts) in &self.classes {
            let above = self.above(name);
            for method in facts.iter().flat_map(|fact| &fact.methods) {
                *families.entry((name.as_str(), method.name.as_str())).or_default() += 1;
                for parent in &above {
                    if let Some((parent, _)) = self.classes.get_key_value(parent) {
                        *families.entry((parent.as_str(), method.name.as_str())).or_default() += 1;
                        *families.entry((name.as_str(), method.name.as_str())).or_default() += usize::from(self.class(parent).any(|class| class.methods.iter().any(|other| other.name == method.name)));
                    }
                }
            }
        }
        // From a method without an object, `self::f()` has none either: the calls of a method follow it.
        let mut follow: HashMap<(&str, &str), Vec<&str>> = HashMap::new();
        let mut next: Vec<(String, String)> = self.static_calls.iter().cloned().collect();
        for (class, caller, callee) in &self.self_calls {
            follow.entry((class.as_str(), caller.as_str())).or_default().push(callee.as_str());
            if self.class(class).flat_map(|fact| &fact.methods).any(|method| method.name == *caller && method.is_static) {
                next.push((class.clone(), callee.clone()));
            }
        }
        let mut out = HashSet::new();
        while let Some((class, name)) = next.pop() {
            let Some((owner, method)) = self.method(&class, &name) else { continue };
            let whole = self.class(&owner).all(|fact| fact.is_class && fact.parents.iter().all(|parent| self.classes.contains_key(parent)));
            if !method.is_static && !method.uses_this && whole && families.get(&(owner.as_str(), name.as_str())) == Some(&1) && out.insert((owner.clone(), name.clone())) {
                next.extend(follow.get(&(owner.as_str(), name.as_str())).into_iter().flatten().map(|callee| (owner.clone(), (*callee).to_string())));
            }
        }
        out
    }

    /// The signature that a method has to accept, from the classes above: the fewest required and the most parameters.
    fn wanted(&self, class: &str, method: &str, own: (usize, usize)) -> Option<(usize, usize)> {
        let mut out: Option<(usize, usize)> = None;
        for parent in self.above(class) {
            let known: Vec<&Method> = self.class(&parent).flat_map(|fact| &fact.methods).filter(|known| known.name == method && !known.is_private).collect();
            // Of several classes with the name of the parent, one is loaded: when the method fits one of them, that one is taken.
            if known.iter().any(|known| own.0 <= known.required && own.1 >= known.total) {
                continue;
            }
            for known in known {
                let (required, total) = out.unwrap_or((usize::MAX, 0));
                out = Some((required.min(known.required), total.max(known.total)));
            }
        }
        out
    }
}

/// `$a?->b`, `match (...) {` and `enum Name {`: a file with one of them does not load before PHP 8.
fn has_php_8(source: &[u8], tokens: &[Token], shape: &Outline) -> bool {
    (0..tokens.len()).any(|at| {
        if op(tokens, at, "->") {
            return source.get(tokens[at].start) == Some(&b'?');
        }
        let last = before(at, 1);
        if word(tokens, at, "match") && op(tokens, at + 1, "(") && !op(tokens, last, "->") && !op(tokens, last, "::") && !word(tokens, last, "function") {
            return shape.pair[at + 1].is_some_and(|close| op(tokens, close + 1, "{"));
        }
        word(tokens, at, "enum") && ident(tokens, at + 1).is_some() && (op(tokens, at + 2, "{") || op(tokens, at + 2, ":")) && !op(tokens, last, "->")
    })
}

fn has_old_constructor(class: &str, methods: &[Method]) -> bool {
    !methods.iter().any(|method| method.name == "__construct") && methods.iter().any(|method| method.name == class && !method.is_static)
}

/// What one run needs besides the file.
#[derive(Debug)]
pub struct Plan<'a> {
    pub facts: &'a Facts,
    /// From [`Facts::made_static`].
    pub made_static: &'a HashSet<(String, String)>,
    pub lenient: bool,
}

/// How often each rewrite was made, by its name.
pub type Counts = BTreeMap<&'static str, usize>;

struct Edits<'a> {
    source: &'a [u8],
    /// Bytes, not text: old sites are often in ISO 8859-1, and what moves has to stay what it is.
    list: Vec<(usize, usize, Vec<u8>)>,
    counts: Counts,
}

impl Edits<'_> {
    fn push(&mut self, what: &'static str, from: usize, to: usize, text: impl Into<Vec<u8>>) {
        self.list.push((from, to, text.into()));
        *self.counts.entry(what).or_default() += 1;
    }

    fn part(&mut self, from: usize, to: usize, text: impl Into<Vec<u8>>) {
        self.list.push((from, to, text.into()));
    }

    fn slice(&self, from: usize, to: usize) -> Vec<u8> {
        self.source[from..to].to_vec()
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
        let shape = outline(&lexed.tokens);
        let mut edits = Edits { source: bytes, list: Vec::new(), counts: Counts::new() };
        if first {
            simple(&lexed.tokens, &shape, 0, plan, &mut edits, false);
            for &(from, to) in &lexed.inner {
                let code = lex_code(&bytes[from..to]);
                simple(&code.tokens, &outline(&code.tokens), from, plan, &mut edits, true);
            }
            for &at in &lexed.old_comments {
                edits.push("#[ in a comment", at + 1, at + 1, " ");
            }
            methods(&lexed.tokens, &shape, plan, &mut edits);
        }
        if !first || edits.list.is_empty() {
            ordered(&lexed.tokens, &shape, plan, &mut edits);
        }
        first = false;
        if edits.list.is_empty() {
            break;
        }
        for (what, count) in std::mem::take(&mut edits.counts) {
            *counts.entry(what).or_default() += count;
        }
        let list = edits.list;
        now = Some(apply(bytes, list));
    }
    now
}

/// The source with the edits made; of two that overlap, the first one counts.
fn apply(source: &[u8], mut list: Vec<(usize, usize, Vec<u8>)>) -> Vec<u8> {
    list.sort_by_key(|(from, to, _)| (*from, *to));
    let mut out = Vec::with_capacity(source.len() + list.len() * 8);
    let mut at = 0;
    for (from, to, text) in list {
        if from < at {
            continue;
        }
        out.extend_from_slice(&source[at..from]);
        out.extend_from_slice(&text);
        at = to;
    }
    out.extend_from_slice(&source[at..]);
    out
}

/// Words in front of a `(` that is no call.
static NO_CALL: [&str; 33] = [
    "array", "list", "function", "fn", "use", "if", "elseif", "while", "for", "foreach", "switch", "isset", "empty", "unset", "return", "echo", "print", "and", "or", "xor", "catch", "match", "declare", "exit", "die", "include",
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

/// The rewrites that need no order: each touches tokens of its own.
fn simple(tokens: &[Token], shape: &Outline, base: usize, plan: &Plan<'_>, edits: &mut Edits<'_>, in_string: bool) {
    // The closing braces of old offsets: `$a{0}{1}`.
    let mut offsets: HashSet<usize> = HashSet::new();
    // The open round brackets: whether each is a call, its name, and the argument that is read.
    let mut calls: Vec<(usize, Option<String>, bool, usize)> = Vec::new();
    for (at, token) in tokens.iter().enumerate() {
        while calls.last().is_some_and(|(close, ..)| *close <= at) {
            calls.pop();
        }
        let (start, end) = (base + token.start, base + token.end);
        let last = before(at, 1);
        match &token.tok {
            Tok::Op("(") => {
                let name = ident(tokens, last).map(str::to_ascii_lowercase);
                let defines = word(tokens, before(at, 2), "function") || op(tokens, before(at, 2), "&") && word(tokens, before(at, 3), "function");
                let called = match &name {
                    Some(name) => !defines && (!NO_CALL.contains(&name.as_str()) || op(tokens, before(at, 2), "->") || op(tokens, before(at, 2), "::")),
                    None => var(tokens, last).is_some() || op(tokens, last, "]") || op(tokens, last, "}"),
                };
                let plain = called && !op(tokens, before(at, 2), "->") && !op(tokens, before(at, 2), "::") && !word(tokens, before(at, 2), "new");
                calls.push((shape.pair[at].unwrap_or(tokens.len()), name.filter(|_| plain), called, 0));
                if word(tokens, at + 1, "real") && op(tokens, at + 2, ")") && edits.source[base + tokens[at].end..base + tokens[at + 1].start].iter().chain(&edits.source[base + tokens[at + 1].end..base + tokens[at + 2].start]).all(|byte| matches!(byte, b' ' | b'\t')) {
                    edits.push("(real)", base + tokens[at + 1].start, base + tokens[at + 1].end, "float");
                }
            }
            Tok::Op("[") => {
                calls.push((shape.pair[at].unwrap_or(tokens.len()), None, false, 0));
                let holder = var(tokens, last).is_some() || op(tokens, last, "]") || offsets.contains(&last) || ident(tokens, last).is_some() && op(tokens, before(at, 2), "->");
                if let (true, Some(name), true) = (holder, ident(tokens, at + 1), op(tokens, at + 2, "]")) {
                    let (from, to) = (base + tokens[at + 1].start, base + tokens[at + 1].end);
                    if let Some(text) = quoted_key(name, &edits.source[from..to], plan.facts) {
                        edits.push("a key without quotes", from, to, text);
                    }
                }
            }
            Tok::Op("{") => {
                calls.push((shape.pair[at].unwrap_or(tokens.len()), None, false, 0));
                let holder = var(tokens, last).is_some() || op(tokens, last, "]") || offsets.contains(&last) || ident(tokens, last).is_some() && op(tokens, before(at, 2), "->");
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
                offsets.insert(close);
            }
            Tok::Op(",") => {
                if let Some((_, _, _, index)) = calls.last_mut() {
                    *index += 1;
                }
            }
            Tok::Var(name) if name == "HTTP_SESSION_VARS" => {
                // `global $_SESSION` is an error, and the old line does nothing.
                let mut first = at;
                while op(tokens, before(first, 1), ",") && var(tokens, before(first, 2)).is_some() && at - first < 128 {
                    first -= 2;
                }
                if !word(tokens, before(first, 1), "global") {
                    edits.push("$HTTP_SESSION_VARS", start, end, "$_SESSION");
                }
            }
            Tok::Op("&") if word(tokens, at + 1, "new") => edits.push("=& new", start, end, ""),
            Tok::Op("&") if (op(tokens, last, "(") || op(tokens, last, ",")) && (var(tokens, at + 1).is_some() || op(tokens, at + 1, "$")) => {
                if calls.last().is_some_and(|(_, _, called, _)| *called) {
                    edits.push("f(&$x)", start, end, "");
                }
            }
            Tok::Ident(name) if name.eq_ignore_ascii_case("__autoload") && op(tokens, at + 1, "(") && !op(tokens, last, "->") && !op(tokens, last, "::") && !in_string => {
                if word(tokens, last, "function") {
                    if shape.class_at(at).is_some() {
                        continue;
                    }
                    edits.push("__autoload", base + tokens[last].start, base + tokens[last].start, "spl_autoload_register(static function ($azName) { azl_autoload($azName); }); ");
                }
                edits.part(start, end, "azl_autoload");
            }
            // `parent::Name(...)`: the constructor of the class above, which has its new name.
            Tok::Ident(name) if op(tokens, last, "::") && op(tokens, at + 1, "(") && plan.facts.has_old_constructor(&name.to_ascii_lowercase()) => {
                let by_parent = word(tokens, before(at, 2), "parent");
                let by_name = word(tokens, before(at, 2), name) && shape.class_at(at).is_some_and(|class| plan.facts.above(&class.name.to_ascii_lowercase()).iter().any(|above| name.eq_ignore_ascii_case(above)));
                if by_parent || by_name {
                    edits.push("parent::Name()", start, end, "__construct");
                }
            }
            _ => {}
        }
    }
}

/// The rewrites of declarations: old constructors, methods that are called without an object, signatures that do not fit.
fn methods(tokens: &[Token], shape: &Outline, plan: &Plan<'_>, edits: &mut Edits<'_>) {
    for function in &shape.functions {
        let mut last: HashMap<&str, usize> = HashMap::new();
        for (index, param) in function.params.iter().enumerate() {
            last.insert(param.name.as_str(), index);
        }
        for (index, param) in function.params.iter().enumerate().filter(|(index, param)| last.get(param.name.as_str()) != Some(index)) {
            edits.push("function f($a, $a)", tokens[param.at].start, tokens[param.at].end, format!("$azSame{index}"));
        }
    }
    if shape.namespaced {
        return;
    }
    let named: HashSet<usize> = shape.functions.iter().filter(|function| function.name.as_deref().is_some_and(|name| name.eq_ignore_ascii_case("__construct"))).filter_map(|function| function.class).collect();
    for function in &shape.functions {
        let (Some(name), Some(class)) = (&function.name, function.class.map(|class| &shape.classes[class])) else { continue };
        if class.name.is_empty() {
            continue;
        }
        let (lower, owner) = (name.to_ascii_lowercase(), class.name.to_ascii_lowercase());
        let old = !plan.facts.is_php_8 && class.kind == Kind::Class && lower == owner && !function.is_static && !function.class.is_some_and(|class| named.contains(&class));
        if old {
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
        if let Some((required, total)) = plan.facts.wanted(&owner, &lower, (function.required(), function.params.len())) {
            fit(tokens, function, required, total, edits);
        }
    }
}

/// The method with the old name, which calls the constructor of its own class. `None` when a class below or above has a method of that
/// name (two signatures would have to fit), or a comment stands between the parameters.
fn alias_of(tokens: &[Token], function: &Function, name: &str, facts: &Facts, edits: &Edits<'_>) -> Option<Vec<u8>> {
    let lower = name.to_ascii_lowercase();
    function.body?;
    if facts.method_in.get(&lower).is_some_and(|class| class.as_deref() != Some(&lower)) {
        return None;
    }
    let params = edits.slice(tokens[function.open].end, tokens[function.close].start);
    if find(&params, b"//") || find(&params, b"#") || find(&params, b"/*") || !name.is_ascii() || function.params.iter().any(|param| !param.name.is_ascii()) {
        return None;
    }
    let params: Vec<u8> = params.into_iter().map(|byte| if matches!(byte, b'\r' | b'\n') { b' ' } else { byte }).collect();
    let given: Vec<String> = function.params.iter().map(|param| format!("{}${}", if param.variadic { "..." } else { "" }, param.name)).collect();
    let head = format!(" {} function {name}(", function.visibility.as_deref().unwrap_or("public"));
    Some([head.as_bytes(), &params, format!(") {{ self::__construct({}); }}", given.join(", ")).as_bytes()].concat())
}

/// Makes the parameters of a method accept what the one above accepts.
fn fit(tokens: &[Token], function: &Function, required: usize, total: usize, edits: &mut Edits<'_>) {
    if function.params.iter().any(|param| param.variadic) {
        return;
    }
    let own = function.required();
    for param in function.params.iter().skip(required).take(own.saturating_sub(required)).filter(|param| !param.optional) {
        edits.push("a parameter that the class above does not ask for", tokens[param.last].end, tokens[param.last].end, " = null");
    }
    let missing = total.saturating_sub(function.params.len());
    if missing > 0 && missing <= 64 {
        // The names are free: a parameter of the source has no such name.
        let list: Vec<String> = (0..missing).map(|at| format!("$azMore{at} = null")).collect();
        let text = format!("{}{}", if function.params.is_empty() { "" } else { ", " }, list.join(", "));
        let at = function.params.last().map_or(tokens[function.open].end, |param| tokens[param.last].end);
        edits.push("a parameter that the class above has", at, at, text);
    }
}

/// The rewrites that move text: one level for each pass, on the result of the pass before.
fn ordered(tokens: &[Token], shape: &Outline, plan: &Plan<'_>, edits: &mut Edits<'_>) {
    ternaries(tokens, shape, edits);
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
