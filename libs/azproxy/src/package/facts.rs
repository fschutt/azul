//! What the PHP files of a site say of each other, for the rewrites of old code (`legacy.rs`) and the review list (`review.rs`): the
//! classes with what each method needs, the functions, the constants, and who calls what. A rewrite that touches a class has to be sure of
//! the whole family: what is not known here is left as it is.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::{
    skeleton::{before, ident, op, outline, var, word, Function, Kind, Outline},
    phpscan::{lex_full, Tok, Token},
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

/// Built-ins that call a function by the name they are given.
static TAKE_NAMES: [&str; 16] = [
    "array_map", "array_walk", "array_walk_recursive", "array_filter", "array_reduce", "usort", "uasort", "uksort", "call_user_func", "call_user_func_array", "preg_replace_callback", "register_shutdown_function", "set_error_handler",
    "ob_start", "is_callable", "array_udiff",
];

/// Functions that PHP 8 brought: a call without a look whether they are there is code for PHP 8.
static OF_PHP_8: [&str; 6] = ["str_contains", "str_starts_with", "str_ends_with", "get_debug_type", "get_resource_id", "array_is_list"];

/// The most files, classes and constants that are kept in mind.
const MAX_NAMES: usize = 200_000;
/// The most classes of one name that are kept (copies of a file in several folders).
const MAX_SAME_NAME: usize = 16;
/// The most classes that are kept for one method name; with more, a name counts as taken everywhere.
const MAX_OWNERS: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Method {
    pub name: String,
    pub is_static: bool,
    pub is_private: bool,
    pub required: usize,
    pub total: usize,
    pub variadic: bool,
    pub by_ref: Vec<bool>,
    /// The type of each parameter as written, empty without one.
    pub kinds: Vec<String>,
    pub returns: bool,
    /// It says `public`, `protected` or `private`: code for PHP 5 or later.
    pub has_visibility: bool,
    /// Its body reads `$this`, or may (`include`, `eval`, a name put together at run time).
    pub reads_this: bool,
    /// The methods it calls by the name of a class (`self::f()`, `A::f()`): the class (`self` for its own) and the method.
    pub calls: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClassFact {
    pub parents: Vec<String>,
    pub is_class: bool,
    pub methods: Vec<Method>,
}

/// A call `A::f()`, or `array('A', 'f')`, and where it stands.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ClassCall {
    class: String,
    method: String,
    /// The class around it, and whether the method around it is static. A call from a method with its object keeps the object when the
    /// class is one above.
    from: Option<(String, bool)>,
}

/// What the files of a site say of each other. Names are in lower case. A class of a file with a `namespace`, and one without a name, has a
/// key that no code can write: it is there because it may override a method of a class above it.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub classes: HashMap<String, Vec<ClassFact>>,
    /// The classes that have a method of the name.
    owners: HashMap<String, Vec<String>>,
    /// The functions of the site and which parameters they take by reference.
    pub functions: HashMap<String, Vec<bool>>,
    /// As written: a constant has one spelling.
    pub constants: HashSet<String>,
    /// `define($name, ...)`: a constant may have any name.
    pub any_constant: bool,
    /// The shims that the site calls or names in a string.
    pub shims: BTreeSet<String>,
    /// Functions with the name of a shim that the site defines itself, at the top of a file and without a look whether it is there.
    pub own_shims: BTreeSet<String>,
    pub long_arrays: BTreeSet<String>,
    class_calls: HashSet<ClassCall>,
    /// The fewest arguments that `new Name(...)` gives somewhere.
    made_with: HashMap<String, usize>,
    /// Methods that are called on an object other than `$this`.
    called_on: HashSet<String>,
    /// The site calls mysqli itself.
    pub mysqli: bool,
    /// Its code knows the exceptions of mysqli.
    pub mysqli_throws: bool,
    /// The site's own code has something that only PHP 8 reads, so it ran there: a method with the name of its class is no constructor.
    pub is_php_8: bool,
    /// Counts the classes without a name of their own.
    nameless: usize,
}

/// What is known of the constructor with the name of its class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Old {
    /// There is none, or the method is an ordinary one.
    No,
    /// PHP 4 and 5 ran it at `new`.
    Yes,
    /// The same, but the site also calls it like any other method, or makes objects without its arguments.
    Doubtful,
    /// So doubtful, and written with `public`, that it stays an ordinary method.
    Left,
}

pub(super) fn find(hay: &[u8], needle: &[u8]) -> bool {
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

/// For each token, how many before it read `$this` or may do so: the difference of two places says it of what is between them.
fn this_marks(source: &[u8], tokens: &[Token]) -> Vec<u32> {
    let mut out = Vec::with_capacity(tokens.len() + 1);
    let mut count = 0u32;
    out.push(0);
    for (at, token) in tokens.iter().enumerate() {
        let marks = match &token.tok {
            Tok::Var(name) => name == "this",
            Tok::Str(None) => find(&source[token.start..token.end], b"$this"),
            // `call_user_func('self::f')`, `compact('this')`.
            Tok::Str(Some(text)) => text == "this" || ["self::", "static::", "parent::"].iter().any(|start| text.to_ascii_lowercase().starts_with(start)),
            Tok::Ident(name) => {
                let lower = name.to_ascii_lowercase();
                match lower.as_str() {
                    "parent" => true,
                    // The file that is read sees `$this`.
                    "include" | "include_once" | "require" | "require_once" => !op(tokens, before(at, 1), "->") && !op(tokens, before(at, 1), "::"),
                    "get_defined_vars" | "eval" | "get_called_class" => op(tokens, at + 1, "("),
                    // `compact($names)`: one of the names may be `this`.
                    "compact" if is_call(tokens, at) => {
                        let mut next = at + 2;
                        while matches!(tokens.get(next).map(|token| &token.tok), Some(Tok::Str(Some(_)))) && op(tokens, next + 1, ",") {
                            next += 2;
                        }
                        !(matches!(tokens.get(next).map(|token| &token.tok), Some(Tok::Str(Some(_)))) && op(tokens, next + 1, ")"))
                    }
                    // `self::$name()`, `static::$name()`: any method.
                    _ => op(tokens, at + 1, "::") && var(tokens, at + 2).is_some() && op(tokens, at + 3, "("),
                }
            }
            _ => false,
        };
        count += u32::from(marks);
        out.push(count);
    }
    out
}

/// The class and the method around a token, over closures: the numbers in the outline.
fn method_around(shape: &Outline, at: usize) -> Option<&Function> {
    let mut function = shape.function_at(at)?;
    for _ in 0..64 {
        if function.class.is_some() || function.name.is_some() {
            return Some(function);
        }
        function = shape.function_at(function.word)?;
    }
    None
}

impl Facts {
    /// Reads one file. `own`: the site's own code, not that of a package (`vendor/`).
    pub fn add(&mut self, source: &[u8], own: bool) {
        let lexed = lex_full(source, true);
        let tokens = &lexed.tokens;
        let shape = outline(tokens);
        self.add_classes(source, tokens, &shape);
        self.is_php_8 |= own && has_php_8(source, tokens, &shape);
        let guarded: HashSet<String> = (0..tokens.len())
            .filter(|&at| word(tokens, at, "function_exists"))
            .filter_map(|at| if let Some(Tok::Str(Some(name))) = tokens.get(at + 2).map(|token| &token.tok) { Some(name.to_ascii_lowercase()) } else { None })
            .collect();
        let inner = in_braces(tokens, &shape);
        for function in shape.functions.iter().filter(|function| shape.class_at(function.word).is_none()) {
            let Some(name) = function.name.as_ref().map(|name| name.to_ascii_lowercase()) else { continue };
            // One inside a block is defined when the block runs, and the build asks first there (`legacy.rs`).
            if !shape.namespaced && SHIMS.contains(&name.as_str()) && !inner[function.word] {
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
                // `"id=$HTTP_GET_VARS[id]"`.
                Tok::Str(None) => {
                    for (old, _) in LONG_ARRAYS.iter().filter(|(old, _)| find(&source[token.start..token.end], format!("${old}").as_bytes())) {
                        self.long_arrays.insert((*old).to_string());
                    }
                }
                Tok::Str(Some(text)) => {
                    let lower = text.to_ascii_lowercase();
                    if SHIMS.contains(&lower.as_str()) {
                        // A function by its name: array_map('mysql_escape_string', $list).
                        let by_variable = op(tokens, before(at, 1), "=") && var(tokens, before(at, 2)).is_some_and(|name| called.contains(name));
                        if by_variable || calls.last().is_some_and(|(_, takes)| *takes) {
                            self.shims.insert(lower);
                        }
                    } else if LONG_ARRAYS.iter().any(|(old, _)| old == text) && var(tokens, before(at, 2)) == Some("GLOBALS") {
                        self.long_arrays.insert(text.clone());
                    } else if let Some((class, method)) = lower.split_once("::") {
                        self.add_class_call(tokens, &shape, at, class, method);
                    } else if op(tokens, at + 1, ",") && (op(tokens, before(at, 1), "[") || op(tokens, before(at, 1), "(") && word(tokens, before(at, 2), "array")) {
                        // `array('Util', 'clean')`, ended there.
                        if let (Some(Tok::Str(Some(method))), true) = (tokens.get(at + 2).map(|token| &token.tok), op(tokens, at + 3, "]") || op(tokens, at + 3, ")")) {
                            self.add_class_call(tokens, &shape, at, &lower, &method.to_ascii_lowercase());
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn add_classes(&mut self, source: &[u8], tokens: &[Token], shape: &Outline) {
        let marks = this_marks(source, tokens);
        // The calls by the name of a class, for the method around each.
        let mut calls: HashMap<usize, Vec<(String, String)>> = HashMap::new();
        for at in 0..tokens.len() {
            let (Some(class), Some(method)) = (ident(tokens, at), ident(tokens, at + 2)) else { continue };
            if !op(tokens, at + 1, "::") || !op(tokens, at + 3, "(") || class.eq_ignore_ascii_case("parent") {
                continue;
            }
            if let Some(function) = method_around(shape, at) {
                let class = if class.eq_ignore_ascii_case("static") { "self".to_string() } else { class.to_ascii_lowercase() };
                calls.entry(function.word).or_default().push((class, method.to_ascii_lowercase()));
            }
        }
        let mut own: Vec<Vec<&Function>> = vec![Vec::new(); shape.classes.len()];
        for function in &shape.functions {
            if let Some(class) = function.class {
                own[class].push(function);
            }
        }
        for (class, functions) in shape.classes.iter().zip(own) {
            if self.classes.len() >= MAX_NAMES {
                return;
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
                        kinds: function.params.iter().map(|param| param.kind.clone()).collect(),
                        returns: function.returns,
                        has_visibility: function.visibility.is_some(),
                        reads_this: function.body.map_or(true, |(from, to)| marks[to] != marks[from]),
                        calls: calls.remove(&function.word).unwrap_or_default(),
                    })
                })
                .collect();
            let name = if class.name.is_empty() || shape.namespaced {
                self.nameless += 1;
                format!("{}\\{}", self.nameless, class.name.to_ascii_lowercase())
            } else {
                class.name.to_ascii_lowercase()
            };
            for method in &methods {
                let owners = self.owners.entry(method.name.clone()).or_default();
                if owners.len() < MAX_OWNERS && owners.last() != Some(&name) {
                    owners.push(name.clone());
                }
            }
            let parents = class.extends.iter().chain(&class.implements).map(|parent| parent.to_ascii_lowercase()).collect();
            let known = self.classes.entry(name).or_default();
            if known.len() < MAX_SAME_NAME {
                known.push(ClassFact { parents, is_class: class.kind == Kind::Class, methods });
            }
        }
    }

    fn add_class_call(&mut self, tokens: &[Token], shape: &Outline, at: usize, class: &str, method: &str) {
        if self.class_calls.len() >= MAX_NAMES || shape.namespaced || ["self", "static", "parent"].contains(&class) || class.contains('\\') || (op(tokens, before(at, 1), "\\") && ident(tokens, before(at, 2)).is_some()) {
            return;
        }
        let around = shape.class_at(at);
        let from = around.map(|class| (class.name.to_ascii_lowercase(), method_around(shape, at).map_or(true, |function| function.is_static)));
        self.class_calls.insert(ClassCall { class: class.to_string(), method: method.to_string(), from });
    }

    fn add_word(&mut self, tokens: &[Token], shape: &Outline, at: usize, name: &str, guarded: &HashSet<String>) {
        let lower = name.to_ascii_lowercase();
        let last = before(at, 1);
        self.mysqli_throws |= lower == "mysqli_sql_exception" || lower == "mysqli_report";
        if op(tokens, last, "->") && op(tokens, at + 1, "(") {
            if var(tokens, before(at, 2)) != Some("this") && self.called_on.len() < MAX_NAMES {
                self.called_on.insert(lower);
            }
        } else if lower == "define" && is_call(tokens, at) {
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
        } else if lower == "const" && shape.class_at(at).is_none() {
            // A constant of a class has another name outside: `Col::ID`.
            let mut next = at + 1;
            while let Some(constant) = ident(tokens, next).filter(|_| self.constants.len() < MAX_NAMES) {
                if op(tokens, next + 1, "=") {
                    self.constants.insert(constant.to_string());
                }
                next += 1;
            }
        } else if op(tokens, at + 1, "::") && op(tokens, at + 3, "(") {
            if let Some(method) = ident(tokens, at + 2) {
                self.add_class_call(tokens, shape, at, &lower, &method.to_ascii_lowercase());
            }
        } else if word(tokens, last, "new") {
            if lower == "mysqli" {
                self.mysqli = true;
            }
            let given = if op(tokens, at + 1, "(") { shape.arguments(tokens, at + 1).len() } else { 0 };
            // `new A(...$list)` may give any number.
            let any = op(tokens, at + 2, "...");
            if !any && self.made_with.len() < MAX_NAMES {
                self.made_with.entry(lower).and_modify(|fewest| *fewest = (*fewest).min(given)).or_insert(given);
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

    /// Whether one of the two classes is above the other.
    #[must_use]
    pub fn are_family(&self, one: &str, two: &str) -> bool {
        one == two || self.above(one).iter().any(|above| above == two) || self.above(two).iter().any(|above| above == one)
    }

    /// Whether the class has a constructor by its own name, as PHP 4 had it.
    #[must_use]
    pub fn old_constructor(&self, class: &str) -> Old {
        let Some(method) = self.class(class).filter(|fact| fact.is_class && !fact.methods.iter().any(|method| method.name == "__construct")).flat_map(|fact| &fact.methods).find(|method| method.name == class && !method.is_static) else {
            return Old::No;
        };
        // PHP refuses a constructor with a return type, in every version that has them.
        if self.is_php_8 || method.returns || class.contains('\\') {
            return Old::No;
        }
        let too_few = self.made_with.get(class).is_some_and(|given| *given < method.required);
        match (self.called_on.contains(class) || too_few, method.has_visibility) {
            (false, _) => Old::Yes,
            (true, false) => Old::Doubtful,
            (true, true) => Old::Left,
        }
    }

    #[must_use]
    pub fn has_old_constructor(&self, class: &str) -> bool {
        matches!(self.old_constructor(class), Old::Yes | Old::Doubtful)
    }

    /// Whether the constructor can keep its old name beside the new one: no class of the family has a method of that name, whose parameters
    /// would have to fit.
    #[must_use]
    pub fn keeps_old_name(&self, class: &str) -> bool {
        self.owners.get(class).map_or(true, |owners| owners.len() < MAX_OWNERS && owners.iter().all(|other| other == class || !self.are_family(class, other)))
    }

    /// Whether a method of the site with this name takes the argument number `index` by reference.
    #[must_use]
    pub fn some_method_takes_reference(&self, name: &str, index: usize) -> Option<bool> {
        let owners = self.owners.get(name)?;
        Some(owners.iter().flat_map(|class| self.class(class)).flat_map(|fact| &fact.methods).any(|method| method.name == name && method.by_ref.get(index).or(method.by_ref.last().filter(|_| method.variadic)) == Some(&true)))
    }

    /// Whether the call `class::method` stands in a method that has an object of the class: then the object goes with it.
    fn has_object(&self, from: Option<&(String, bool)>, class: &str) -> bool {
        // A class without a name may be one below: it counts as one.
        from.is_some_and(|(around, is_static)| !is_static && (around.is_empty() || around == class || self.above(around).iter().any(|above| above == class)))
    }

    /// Whether a call of `class::method` from the class `around` (its name, and whether the method around it is static) has an object.
    #[must_use]
    pub fn call_has_object(&self, around: Option<(&str, bool)>, class: &str) -> bool {
        self.has_object(around.map(|(name, is_static)| (name.to_string(), is_static)).as_ref(), class)
    }

    /// The methods that need their object: their body reads `$this`, or they call one that does by the name of the class.
    fn need_object(&self) -> HashSet<(String, String)> {
        let mut callers: HashMap<(String, String), Vec<(&str, &str)>> = HashMap::new();
        let mut next: Vec<(String, String)> = Vec::new();
        for (class, facts) in &self.classes {
            for method in facts.iter().flat_map(|fact| &fact.methods) {
                let mut needs = method.reads_this;
                for (target, name) in &method.calls {
                    let target = if target == "self" { class.as_str() } else { target.as_str() };
                    // Only the family passes the object on.
                    if target != class && !self.above(class).iter().any(|above| above == target) {
                        continue;
                    }
                    match self.method(target, name) {
                        Some((owner, _)) => callers.entry((owner, name.clone())).or_default().push((class.as_str(), method.name.as_str())),
                        // From a trait, or by __call: not known.
                        None => needs = true,
                    }
                }
                if needs {
                    next.push((class.clone(), method.name.clone()));
                }
            }
        }
        let mut out: HashSet<(String, String)> = HashSet::new();
        while let Some(key) = next.pop() {
            let is_static = self.class(&key.0).flat_map(|fact| &fact.methods).any(|method| method.name == key.1 && method.is_static);
            if is_static || out.contains(&key) {
                continue;
            }
            for (class, name) in callers.get(&key).into_iter().flatten() {
                next.push(((*class).to_string(), (*name).to_string()));
            }
            out.insert(key);
        }
        out
    }

    /// The methods that become static: called without an object somewhere, needing none, and declared by one class of the family only.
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
        let need = self.need_object();
        let may = |owner: &str, name: &str| {
            let whole = self.class(owner).all(|fact| fact.is_class && fact.parents.iter().all(|parent| self.classes.contains_key(parent)));
            whole && !name.starts_with("__") && !need.contains(&(owner.to_string(), name.to_string())) && families.get(&(owner, name)) == Some(&1)
        };
        let mut next: Vec<(String, String)> = self.class_calls.iter().filter(|call| !self.has_object(call.from.as_ref(), &call.class)).map(|call| (call.class.clone(), call.method.clone())).collect();
        // The calls of a static method have no object either.
        for (class, facts) in &self.classes {
            for method in facts.iter().flat_map(|fact| &fact.methods).filter(|method| method.is_static) {
                next.extend(method.calls.iter().map(|(target, name)| (if target == "self" { class.clone() } else { target.clone() }, name.clone())));
            }
        }
        let mut out: HashSet<(String, String)> = HashSet::new();
        while let Some((class, name)) = next.pop() {
            let Some((owner, method)) = self.method(&class, &name) else { continue };
            if method.is_static || !may(&owner, &name) || !out.insert((owner.clone(), name.clone())) {
                continue;
            }
            next.extend(method.calls.iter().map(|(target, name)| (if target == "self" { owner.clone() } else { target.clone() }, name.clone())));
        }
        // One whose own calls would then stop, because the method they are for cannot become static, stays with its object.
        loop {
            let stuck: Vec<(String, String)> = out
                .iter()
                .filter(|(owner, name)| {
                    self.class(owner).flat_map(|fact| &fact.methods).filter(|method| method.name == *name).flat_map(|method| &method.calls).any(|(target, called)| {
                        let target = if target == "self" { owner } else { target };
                        self.method(target, called).is_some_and(|(above, method)| !method.is_static && !out.contains(&(above, called.clone())))
                    })
                })
                .cloned()
                .collect();
            if stuck.is_empty() {
                return out;
            }
            for key in &stuck {
                out.remove(key);
            }
        }
    }

    /// The signature that a method has to accept, from the classes above.
    #[must_use]
    pub fn wanted(&self, class: &str, method: &str, own: (usize, usize)) -> Option<Wanted> {
        let mut out: Option<Wanted> = None;
        for parent in self.above(class) {
            let known: Vec<&Method> = self.class(&parent).flat_map(|fact| &fact.methods).filter(|known| known.name == method && !known.is_private).collect();
            // Of several classes with the name of the parent, one is loaded: when the method fits one of them, that one is taken.
            if known.iter().any(|known| own.0 <= known.required && own.1 >= known.total) {
                continue;
            }
            for known in known {
                let wanted = out.get_or_insert_with(|| Wanted { required: usize::MAX, total: 0, by_ref: Vec::new() });
                wanted.required = wanted.required.min(known.required);
                wanted.total = wanted.total.max(known.total);
                if known.by_ref.len() > wanted.by_ref.len() {
                    wanted.by_ref.clone_from(&known.by_ref);
                }
            }
        }
        out
    }
}

/// The fewest required and the most parameters of the methods above, and which of them are references.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub required: usize,
    pub total: usize,
    pub by_ref: Vec<bool>,
}

/// For each token, whether a block of `if`, a loop or a function is around it (the braces of a class do not count).
pub(super) fn in_braces(tokens: &[Token], shape: &Outline) -> Vec<bool> {
    let classes: HashSet<usize> = shape.classes.iter().map(|class| class.open).collect();
    let mut out = Vec::with_capacity(tokens.len());
    let mut open: Vec<usize> = Vec::new();
    for at in 0..tokens.len() {
        while open.last().is_some_and(|&close| close <= at) {
            open.pop();
        }
        out.push(!open.is_empty());
        if op(tokens, at, "{") && !classes.contains(&at) {
            open.push(shape.pair[at].unwrap_or(tokens.len()));
        }
    }
    out
}

/// What a file has that does not load before PHP 8: `$a?->b`, `match (...) {`, `enum Name {`, types with `|`, `mixed`, `static` after the
/// parameters, `public` in the parameters, `readonly`, an attribute, `catch (E)`, or a function that PHP 8 brought.
fn has_php_8(source: &[u8], tokens: &[Token], shape: &Outline) -> bool {
    if shape.functions.iter().flat_map(|function| &function.params).any(|param| param.promoted || param.kind.contains('|') || param.kind == "mixed") {
        return true;
    }
    let asked: HashSet<String> = (0..tokens.len())
        .filter(|&at| word(tokens, at, "function_exists"))
        .filter_map(|at| if let Some(Tok::Str(Some(name))) = tokens.get(at + 2).map(|token| &token.tok) { Some(name.to_ascii_lowercase()) } else { None })
        .chain(shape.functions.iter().filter_map(|function| function.name.as_ref()).map(|name| name.to_ascii_lowercase()))
        .collect();
    (0..tokens.len()).any(|at| {
        if op(tokens, at, "->") {
            return source.get(tokens[at].start) == Some(&b'?');
        }
        let last = before(at, 1);
        if op(tokens, at, "#") {
            // Three attributes are in code for PHP 5 too: before PHP 8 they are comments.
            let name = (at + 2..at + 8).filter_map(|next| ident(tokens, next)).next().unwrap_or("");
            return !["ReturnTypeWillChange", "AllowDynamicProperties", "SensitiveParameter"].contains(&name);
        }
        let Some(name) = ident(tokens, at).filter(|_| !op(tokens, last, "->") && !op(tokens, last, "::")) else { return false };
        match name.to_ascii_lowercase().as_str() {
            "match" => op(tokens, at + 1, "(") && !word(tokens, last, "function") && shape.pair[at + 1].is_some_and(|close| op(tokens, close + 1, "{")),
            "enum" => ident(tokens, at + 1).is_some() && (op(tokens, at + 2, "{") || op(tokens, at + 2, ":")),
            "readonly" => ident(tokens, at + 1).is_some() || op(tokens, at + 1, "?"),
            "catch" => op(tokens, at + 1, "(") && shape.pair[at + 1].is_some_and(|close| (at + 2..close).all(|next| var(tokens, next).is_none())),
            "static" | "never" | "mixed" => op(tokens, last, ":") && op(tokens, before(at, 2), ")") && (op(tokens, at + 1, "{") || op(tokens, at + 1, ";")),
            lower if OF_PHP_8.contains(&lower) => is_call(tokens, at) && !asked.contains(lower),
            _ => false,
        }
    })
}

#[cfg(test)]
#[path = "facts_test.rs"]
mod tests;
