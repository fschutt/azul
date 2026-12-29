//! What `azproxy.json` says beyond the tables of the older `sdt.toml`: where the PHP of a page runs (`site.php.runs`, `pages[].runs`), how
//! often a page is rendered (`prerender`, `pages`), which functions run on the server (`server_functions`) and what a page may open
//! over the line (`line`).
//!
//! In the signed text of a package all of it is one table, `[site.web]`. That is on purpose: a proxy of before 0.3.0 looks at the names of
//! the top tables before it looks at `min_azproxy`, and at the names inside `[site]` after it. So such a proxy says "azproxy update" and
//! not "the key pages is not known".
//!
//! For the other parts of the proxy: [`Web`] is `SiteMeta::web`. [`PagePlans`] answers for a path what the entries of `pages` say, with the
//! defaults. Two questions, two rules:
//! - which entry shows an address, and so where its PHP runs: the matching of Azul's routes, the most literal pattern
//!   ([`PagePlans::route_of`], `pageroutes.rs`);
//! - how long its page is kept (`render`, `on_write`): the first entry of the file that covers it, so the order of the person decides
//!   ([`PagePlans::of`]).
//!
//! A deploy goes through all entries ([`Web::entries`]); [`Web::listed`] is every page they name, each once. [`not_public`] is the test for an address that the line and the functions never reach.

use std::{
    collections::HashSet,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
};

use crate::{
    error::Result,
    pageroutes::{best, RoutePattern},
    proxy::valid_host,
    rd::{problem, Known, Rd},
    sitemeta::{duration, rate, Kind, SiteMeta},
    sitemeta_run::{module_path_ok, parse_variables, secrets_of, Program, Rate},
    tomlite::Value,
};

/// The first azproxy that reads `[site.web]`.
pub static WEB_SINCE: &str = "0.3.0";
/// The most rules of `pages`.
pub const MAX_PAGES: usize = 256;
/// `prerender_max` when it is not written, and the most it may be.
pub const PRERENDER_USUAL: usize = 200;
pub const PRERENDER_MOST: usize = 2000;
/// The time a page is kept when no rule names one: one hour.
pub const RENDER_USUAL_SECONDS: u64 = 3600;
/// The most rows of `server_functions`.
pub const MAX_FUNCTIONS: usize = 256;
/// The most bytes of the program that a site brings for its functions. The server compiles it, and that takes time and memory for each byte.
pub const MODULE_MOST_BYTES: u64 = 16 * MB;
/// The variables under which software finds its database. The function of a site's own program that has none of them in its `env` gets no way to the
/// database either.
pub static DATABASE_NAMES: [&str; 8] = ["DB_HOST", "DB_PORT", "DB_NAME", "DB_DATABASE", "DB_USER", "DB_USERNAME", "DB_CONNECTION", "DATABASE_URL"];
/// The most fields of `input`, `bind` or `output` of one function.
pub const MAX_FIELDS: usize = 64;
/// The most rows of `line.tcp` and of `line.udp`, each.
pub const MAX_TARGETS: usize = 32;
/// The most addresses of `line.mail.to`.
pub const MAX_MAIL_TO: usize = 32;

/// Where the PHP of a page runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Runs {
    /// In the browser of the visitor, once the runtime is there.
    Browser,
    /// On the server, for each request that is not answered from memory.
    Server,
}

impl Runs {
    /// The word in the file.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Runs::Browser => "browser",
            Runs::Server => "server",
        }
    }
}

/// `site.php`: the site is a PHP site of the kind `php`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Php {
    /// Where pages run that no rule of `pages` names. `server` when it is not written.
    pub runs: Runs,
    /// The names of `run.env` that PHP in the browser gets as well, so every visitor can read them. A value that comes from a secret is another
    /// one in each browser.
    pub env: Vec<String>,
}

/// `prerender`: which pages a deploy renders before it goes live.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Prerender {
    /// The pages the file names, and the ones the renderer picks (the front page, what it links to, the sitemap, the newest posts).
    #[default]
    Auto,
    /// Only the pages the file names.
    Listed,
    /// None. A page is rendered when it is first asked for.
    Off,
}

impl Prerender {
    /// The word in the file.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Prerender::Auto => "auto",
            Prerender::Listed => "listed",
            Prerender::Off => "off",
        }
    }
}

/// `pages[].render`: how long a rendered page is good.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Render {
    /// It is made again when this many seconds are over (at least 1).
    Every(u64),
    /// Once for each version.
    Deploy,
    /// It is never kept.
    Never,
}

/// Which pages of a pattern a deploy renders. A rule without a star or a `:name` names its page itself and has none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    /// `paths`: these. The pattern takes each one.
    Paths(Vec<String>),
    /// `from = "sitemap"`: the pages of `/sitemap.xml` that match.
    Sitemap,
    /// `from = "links"`: the pages that the front page and its menu link to and that match.
    Links,
}

/// One row of `pages`, as it is written. [`PagePlans`] has the defaults filled in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageRule {
    pub pattern: String,
    pub render: Option<Render>,
    pub on_write: Option<bool>,
    pub runs: Option<Runs>,
    pub pick: Option<Pick>,
    /// The names of the query that make a page of their own (`/shop?page=2`). A query with another name is no page that is kept.
    pub query: Vec<String>,
}

/// Who may call a function or open a target. A list of these: one that holds is enough.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Who {
    /// `anon`: every visitor, signed in or not.
    Anyone,
    /// `user`: a visitor who is signed in.
    User,
    /// `group:NAME`: a signed-in visitor of this group (the claim `user.group` of the token).
    Group(String),
}

/// The type of a field of a server function.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldKind {
    /// `int`: a whole number of 64 bits.
    Int,
    /// `float`
    Float,
    /// `bool`
    Bool,
    /// `str(N)`: text of at most N bytes; `str` is `str(256)`.
    Str(u32),
    /// `enum(a,b)`: one of these words.
    Enum(Vec<String>),
    /// `url(https://host/path,https://host/*)`: one of these addresses; a star is the last character and stands behind the first `/` of the path.
    Url(Vec<String>),
}

/// A field of `input` or `output`: `"cart_id": "int"`, with a `?` at the end of the type when it may be missing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub kind: FieldKind,
    pub optional: bool,
}

/// What a server function runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Code {
    /// `Shop\Checkout::begin`: a static method, or a method of a class that is made without arguments.
    Method { class: String, method: String },
    /// `Shop\begin_checkout`
    Function(String),
    /// `files/server/pay.wasm::checkout_begin`: a function of a WebAssembly program that the site brings. No name of PHP has a `/` or a `.`, so the
    /// two are never mixed up.
    Module { file: String, function: String },
}

/// The program that has the code of a function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeProgram<'a> {
    /// The PHP of the site, which the server runs with a PHP of its own.
    Php,
    /// The program that the site brings, by its path (`files/server/pay.wasm`).
    Module(&'a str),
}

impl std::fmt::Display for CodeProgram<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(match self {
            CodeProgram::Php => "PHP",
            CodeProgram::Module(file) => file,
        })
    }
}

impl Code {
    /// Which program has this code.
    #[must_use]
    pub fn program(&self) -> CodeProgram<'_> {
        match self {
            Code::Method { .. } | Code::Function(_) => CodeProgram::Php,
            Code::Module { file, .. } => CodeProgram::Module(file),
        }
    }
}

/// How a function reaches a host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scheme {
    Https,
    Tcp,
}

/// A host that a function may reach: `https://api.stripe.com` or `tcp://db.example.org:3307`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reach {
    pub scheme: Scheme,
    pub host: String,
    pub port: u16,
}

/// The limits of one function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FunctionLimits {
    /// Calls of one visitor.
    pub rate: Rate,
    pub time_ms: u64,
    pub memory_bytes: u64,
    /// The most bytes of the arguments and of the answer.
    pub input_bytes: u64,
    pub output_bytes: u64,
}

impl Default for FunctionLimits {
    fn default() -> FunctionLimits {
        FunctionLimits { rate: Rate { count: 60, per_seconds: 60 }, time_ms: 5000, memory_bytes: 512 * MB, input_bytes: 16 * KB, output_bytes: 64 * KB }
    }
}

/// One row of `server_functions`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerFunction {
    pub name: String,
    pub code: Code,
    /// `[user]` when it is not written: `anon` has to be named.
    pub who: Vec<Who>,
    pub input: Vec<Field>,
    /// Fields that the server sets from the token: the field and the claim (`sub`, `user.email`). What a visitor sends for one is dropped.
    pub bind: Vec<(String, String)>,
    pub output: Vec<Field>,
    pub reach: Vec<Reach>,
    /// A webhook: the names of the request headers that the function gets besides the raw body. It is called by another server and not by a
    /// page, so it has no token, no `input`, no `bind` and no `output`, and checks the signature itself.
    pub hook: Option<Vec<String>>,
    /// Why `azproxy package` proposes this entry. A person has not confirmed it yet, so a site with one is not packaged: whoever has read
    /// the entry removes the key.
    pub proposed: Option<String>,
    /// The variables of this function alone, written as in `run.env`; a secret is `${secret:NAME}`. Only a function of the site's own program has
    /// them: the function that reads a webhook need not hold the key that the one beside it signs with. PHP functions share `run.env`.
    pub env: Vec<(String, String)>,
    pub limits: FunctionLimits,
}

impl ServerFunction {
    /// The names of the secrets in its own variables, each once.
    #[must_use]
    pub fn secrets(&self) -> Vec<String> {
        secrets_of(&self.env)
    }

    /// Whether the function gets the way to the database of the site: one of PHP always does, one of the site's own program when its `env` has a name of
    /// [`DATABASE_NAMES`].
    #[must_use]
    pub fn uses_database(&self) -> bool {
        match self.code.program() {
            CodeProgram::Php => true,
            CodeProgram::Module(_) => names_a_database(&self.env),
        }
    }

    /// Whether a call of this function gets a connection to any place. One that gets none cannot talk to a database, whatever its program tries; one that
    /// may reach a host may find a database there.
    #[must_use]
    pub fn has_a_way_out(&self) -> bool {
        self.uses_database() || !self.reach.is_empty()
    }
}

/// Whether the variables of a function of the site's own program open the way to the database of the site: one of them has a name of
/// [`DATABASE_NAMES`]. The runner asks this of the variables it was told when it answers a sandbox (`doors.rs` of azrun), and the packager, the approval
/// and the proxy ask the same.
#[must_use]
pub fn names_a_database(env: &[(String, String)]) -> bool {
    env.iter().any(|(name, _)| DATABASE_NAMES.contains(&name.as_str()))
}

/// A row of `line.tcp` or `line.udp`: the page asks for the name, and the server connects to this host and port.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub name: String,
    /// A host name, or a public address.
    pub host: String,
    pub port: u16,
    /// `[user]` when it is not written.
    pub who: Vec<Who>,
}

/// A receiver of `line.mail`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MailTo {
    /// `self`: the address of the signed-in visitor, from the token.
    Visitor,
    /// An address, in lower case.
    Address(String),
}

/// `line.mail`: what `mail()` in the browser may send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mail {
    pub to: Vec<MailTo>,
    pub per_visitor: Rate,
    pub per_site: Rate,
}

/// `line`: closed when it is empty.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    pub tcp: Vec<Target>,
    pub udp: Vec<Target>,
    pub mail: Option<Mail>,
}

impl Line {
    /// The target of a name.
    #[must_use]
    pub fn tcp_of(&self, name: &str) -> Option<&Target> {
        self.tcp.iter().find(|target| target.name == name)
    }

    /// The target of a name.
    #[must_use]
    pub fn udp_of(&self, name: &str) -> Option<&Target> {
        self.udp.iter().find(|target| target.name == name)
    }
}

/// A kind of database that a server can give to a site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DatabaseKind {
    /// MySQL, and MariaDB, which speaks the same.
    MySql,
    /// libSQL, the database of Turso.
    LibSql,
}

impl DatabaseKind {
    pub const ALL: [DatabaseKind; 2] = [DatabaseKind::MySql, DatabaseKind::LibSql];

    /// The word in the file, and of `azproxy relay bind --engine`.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            DatabaseKind::MySql => "mysql",
            DatabaseKind::LibSql => "libsql",
        }
    }

    #[must_use]
    pub fn of_word(word: &str) -> Option<DatabaseKind> {
        DatabaseKind::ALL.into_iter().find(|kind| kind.word() == word)
    }
}

/// Everything of this file: `SiteMeta::web`. The default is a site that says nothing of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Web {
    /// An app that runs in the browser (kind `app`): its pages are rendered when it is packed.
    pub app: bool,
    /// `None`: no PHP site in the sense of these keys; nothing is rendered that no rule names.
    pub php: Option<Php>,
    /// The title of the start page, when it is another one than the name of the site.
    pub title: Option<String>,
    /// The path of the icon among the files of the site.
    pub icon: Option<String>,
    /// The languages of the site (`en`, `de-AT`), the first one is the one to start with.
    pub languages: Vec<String>,
    /// The kinds of database that the site can use, as the file says it; none when it does not. [`SiteMeta::databases`] answers for both.
    pub databases: Vec<DatabaseKind>,
    /// How many controls of a packed desktop app do nothing in the browser yet.
    pub idle_controls: u64,
    pub prerender: Prerender,
    /// The most pages a deploy renders.
    pub prerender_max: usize,
    /// In the order of the file. Ask [`PagePlans`] which one takes a path.
    pub pages: Vec<PageRule>,
    pub functions: Vec<ServerFunction>,
    pub line: Line,
}

impl Default for Web {
    fn default() -> Web {
        Web { app: false, php: None, title: None, icon: None, languages: Vec::new(), databases: Vec::new(), idle_controls: 0, prerender: Prerender::default(), prerender_max: PRERENDER_USUAL, pages: Vec::new(), functions: Vec::new(), line: Line::default() }
    }
}

impl Web {
    /// The function of a name.
    #[must_use]
    pub fn function(&self, name: &str) -> Option<&ServerFunction> {
        self.functions.iter().find(|function| function.name == name)
    }

    /// The program of the functions, which is one for all of them; `None` for a site without functions.
    #[must_use]
    pub fn program(&self) -> Option<CodeProgram<'_>> {
        self.functions.first().map(|function| function.code.program())
    }

    /// The names of the secrets that functions have in variables of their own, each once.
    #[must_use]
    pub fn secrets(&self) -> Vec<String> {
        let mut names: Vec<String> = self.functions.iter().flat_map(ServerFunction::secrets).collect();
        names.sort();
        names.dedup();
        names
    }

    /// Whether the browser makes at least one page of a PHP site: then the package holds the PHP runtime for it.
    #[must_use]
    pub fn php_in_browser(&self) -> bool {
        self.php.as_ref().is_some_and(|php| php.runs == Runs::Browser || self.pages.iter().any(|page| page.runs == Some(Runs::Browser)))
    }

    /// Every entry of `pages` with what a deploy renders for it, in the order of the file. None is left out because a closer one stands
    /// beside it.
    #[must_use]
    pub fn entries(&self) -> Vec<Entry<'_>> {
        self.pages
            .iter()
            .enumerate()
            .map(|(at, rule)| {
                let pages = match &rule.pick {
                    Some(Pick::Paths(paths)) => paths.iter().map(String::as_str).collect(),
                    None if names_one(&rule.pattern) => vec![rule.pattern.as_str()],
                    _ => Vec::new(),
                };
                Entry { at, pattern: &rule.pattern, pages, pick: rule.pick.as_ref() }
            })
            .collect()
    }

    /// The pages that the entries name, each once, with the entry that shows it and the settings it is kept by. A page whose settings
    /// say `never` is not among them, and none is with `prerender = "off"`.
    #[must_use]
    pub fn listed(&self) -> Vec<(&str, PagePlan)> {
        if self.prerender == Prerender::Off {
            return Vec::new();
        }
        let plans = PagePlans::new(self);
        let mut seen: HashSet<&str> = HashSet::new();
        self.entries().into_iter().flat_map(|entry| entry.pages).filter(|path| seen.insert(*path)).map(|path| (path, plans.of(path))).filter(|(_, plan)| plan.render != Render::Never).collect()
    }

    /// The entries whose `render` and `on_write` never count, because an entry before them covers every page they take and says something
    /// else: one sentence each.
    #[must_use]
    pub fn warnings(&self) -> Vec<String> {
        let plans = PagePlans::new(self);
        let mut out = Vec::new();
        for (at, pattern) in plans.patterns.iter().enumerate() {
            let Some(first) = plans.patterns[..at].iter().position(|before| before.covers(pattern)) else { continue };
            let (have, own) = (&plans.plans[first], &plans.plans[at]);
            if (have.render, have.on_write) != (own.render, own.on_write) {
                out.push(format!("pages[{at}] ({:?}) never says how long its pages are kept: pages[{first}] ({:?}) stands before it and covers them all. Put the closer one first", pattern.text(), plans.patterns[first].text()));
            }
        }
        out
    }
}

/// One entry of `pages` as a deploy goes through it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry<'a> {
    /// The place in [`Web::pages`].
    pub at: usize,
    pub pattern: &'a str,
    /// The pages it names: its own path when it is one page, or its `paths`. Empty for a pattern whose pages are found or are not known.
    pub pages: Vec<&'a str>,
    /// Where the other pages are found.
    pub pick: Option<&'a Pick>,
}

/// The folders whose files are a framework and no part of the site: the PHP runtime, and what a packed Azul app has from its library. Their files
/// are named by their content, and a browser keeps them when a new version comes.
pub static FRAMEWORK_DIRS: [&str; 2] = ["/_azl/rt/", "/az/fw/"];

/// Whether the file at `path` is a framework file.
#[must_use]
pub fn is_framework(path: &str) -> bool {
    FRAMEWORK_DIRS.iter().any(|dir| path.starts_with(dir))
}

/// Whether a pattern is one page (no star, no `:name`).
#[must_use]
pub fn names_one(pattern: &str) -> bool {
    RoutePattern::parse(pattern).is_ok_and(|pattern| pattern.is_one_page())
}

/// What the entries say for one path, with every default filled in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PagePlan {
    pub render: Render,
    /// The page is made again when an approved statement wrote to a table that it reads.
    pub on_write: bool,
    pub runs: Runs,
    /// The first entry that covers the path: `render` and `on_write` are its. `None` when no entry does.
    pub first: Option<usize>,
    /// The entry that shows the path ([`PagePlans::route_of`]): `runs` is its.
    pub route: Option<usize>,
}

/// The entries of `pages` with their patterns read, to ask for every request.
#[derive(Clone, Debug)]
pub struct PagePlans {
    /// The two lists have the length and the order of [`Web::pages`]: the patterns were read when the file was.
    patterns: Vec<RoutePattern>,
    plans: Vec<PagePlan>,
    rest: PagePlan,
}

impl PagePlans {
    /// Reads the patterns once.
    ///
    /// The defaults: a public page of a PHP site is good for one hour and is made again on a write. An entry that says `runs = "server"` and
    /// no `render` is never kept (an admin area, a page behind a sign-in). An entry that names a `render` is made again on a write only
    /// when it says so. The pages of an app are made when it is packed. A site that is none of both keeps only what an entry names.
    #[must_use]
    pub fn new(web: &Web) -> PagePlans {
        let runs = if web.app { Runs::Browser } else { web.php.as_ref().map_or(Runs::Server, |php| php.runs) };
        let rest = if web.php.is_some() { (Render::Every(RENDER_USUAL_SECONDS), true) } else { (Render::Never, false) };
        let named = if web.app { (Render::Deploy, false) } else { rest };
        let mut patterns = Vec::with_capacity(web.pages.len());
        let mut plans = Vec::with_capacity(web.pages.len());
        for (at, rule) in web.pages.iter().enumerate() {
            let Ok(pattern) = RoutePattern::parse(&rule.pattern) else { continue };
            let (render, on_write) = match (rule.render, rule.runs) {
                (Some(render), _) => (render, false),
                (None, Some(Runs::Server)) => (Render::Never, false),
                (None, _) => named,
            };
            patterns.push(pattern);
            plans.push(PagePlan { render, on_write: rule.on_write.unwrap_or(on_write) && render != Render::Never, runs: rule.runs.unwrap_or(runs), first: Some(at), route: Some(at) });
        }
        PagePlans { patterns, plans, rest: PagePlan { render: rest.0, on_write: rest.1, runs, first: None, route: None } }
    }

    /// Where the PHP of the entry at `at` of [`Web::pages`] runs.
    #[must_use]
    pub fn runs_of(&self, at: usize) -> Runs {
        self.plans.get(at).map_or(self.rest.runs, |plan| plan.runs)
    }

    /// The entry that shows `path`: the most literal pattern, as Azul's routes do it. It allocates nothing.
    #[must_use]
    pub fn route_of(&self, path: &str) -> Option<usize> {
        best(&self.patterns, path)
    }

    /// The plan of a path (without its query, as the proxy decoded it). It allocates nothing.
    #[must_use]
    pub fn of(&self, path: &str) -> PagePlan {
        let Some(first) = self.patterns.iter().position(|pattern| pattern.takes(path)) else { return self.rest };
        let route = self.route_of(path).unwrap_or(first);
        PagePlan { runs: self.plans[route].runs, route: Some(route), ..self.plans[first] }
    }
}

const KB: u64 = 1024;
const MB: u64 = 1024 * 1024;

pub(crate) static WEB_KEYS: [(&str, &str); 11] = [
    ("php", "php = { runs = \"browser\" }"),
    ("title", "title = \"Example\""),
    ("icon", "icon = \"/icon.png\""),
    ("languages", "languages = [\"en\", \"de\"]"),
    ("databases", "databases = [\"mysql\"]"),
    ("idle_controls", "idle_controls = 12"),
    ("prerender", "prerender = \"auto\""),
    ("prerender_max", "prerender_max = 200"),
    ("pages", "pages = [{ match = \"/blog/*\", render = \"1h\", on_write = true }]"),
    ("server_functions", "server_functions = [{ name = \"checkout.begin\", code = \"Shop\\\\Checkout::begin\" }]"),
    ("line", "line = { mail = { to = [\"self\"] } }"),
];
static PHP_KEYS: [(&str, &str); 2] = [("runs", "runs = \"browser\""), ("env", "env = [\"WP_HOME\"]")];
static PAGE_KEYS: [(&str, &str); 7] = [
    ("match", "match = \"/blog/*\""),
    ("render", "render = \"1h\""),
    ("on_write", "on_write = true"),
    ("runs", "runs = \"server\""),
    ("paths", "paths = [\"/blog/first\"]"),
    ("from", "from = \"sitemap\""),
    ("query", "query = [\"page\"]"),
];
static FUNCTION_KEYS: [(&str, &str); 11] = [
    ("name", "name = \"checkout.begin\""),
    ("code", "code = \"Shop\\\\Checkout::begin\""),
    ("who", "who = [\"user\"]"),
    ("input", "input = { cart_id = \"int\" }"),
    ("bind", "bind = { user_id = \"token.sub\" }"),
    ("output", "output = { redirect = \"url(https://checkout.stripe.com/*)\" }"),
    ("reach", "reach = [\"https://api.stripe.com\"]"),
    ("hook", "hook = [\"Stripe-Signature\"]"),
    ("env", "env = { STRIPE_KEY = \"${secret:STRIPE_KEY}\" }"),
    ("proposed", "proposed = \"why azproxy package proposes it\""),
    ("limits", "limits = { rate = \"10/min\", time = \"5s\", memory = \"128MB\" }"),
];
static FUNCTION_LIMITS_KEYS: [(&str, &str); 5] = [("rate", "rate = \"10/min\""), ("time", "time = \"5s\""), ("memory", "memory = \"128MB\""), ("input", "input = \"16KB\""), ("output", "output = \"64KB\"")];
static LINE_KEYS: [(&str, &str); 3] = [("tcp", "tcp = [{ name = \"whois\", to = \"whois.denic.de:43\" }]"), ("udp", "udp = [{ name = \"time\", to = \"ntp.example.org:123\" }]"), ("mail", "mail = { to = [\"self\"] }")];
static TARGET_KEYS: [(&str, &str); 3] = [("name", "name = \"whois\""), ("to", "to = \"whois.denic.de:43\""), ("who", "who = [\"user\"]")];
static MAIL_KEYS: [(&str, &str); 3] = [("to", "to = [\"self\", \"office@example.org\"]"), ("per_visitor", "per_visitor = \"3/h\""), ("per_site", "per_site = \"200/day\"")];

/// Words that a field of `input` must not have: the server knows or computes them, and a visitor would choose them (design 3B.5). It is a
/// reminder for whoever writes the function and no protection: `itemprice` passes. The function never trusts what a visitor sends.
static SERVER_WORDS: [&str; 10] = ["price", "total", "amount", "sum", "discount", "paid", "role", "admin", "balance", "credit"];

/// The ports of services that ask for a password, or that send mail: a page in a browser never gets one. The number and the way out.
static CLOSED_PORTS: [(u16, &str); 13] = [
    (22, "a login needs a server function"),
    (25, "mail goes through line.mail"),
    (110, "a mailbox needs a password: use a server function"),
    (143, "a mailbox needs a password: use a server function"),
    (465, "mail goes through line.mail"),
    (587, "mail goes through line.mail"),
    (993, "a mailbox needs a password: use a server function"),
    (995, "a mailbox needs a password: use a server function"),
    (1433, "a database goes through the relay"),
    (3306, "a database goes through the relay"),
    (5432, "a database goes through the relay"),
    (6379, "a database needs a server function"),
    (27017, "a database needs a server function"),
];

/// Why an address is none that the line or a function may reach for a page: this computer, a private network, the metadata service of a
/// cloud, a group address. `None` for a public one. Ask it for the address that a name resolved to, and connect to that address.
#[must_use]
pub fn not_public(address: IpAddr) -> Option<&'static str> {
    match address {
        IpAddr::V4(v4) => not_public_v4(v4),
        IpAddr::V6(v6) => not_public_v6(v6),
    }
}

fn not_public_v4(address: Ipv4Addr) -> Option<&'static str> {
    let [a, b, c, _] = address.octets();
    match (a, b, c) {
        (0, ..) => Some("no address of a host"),
        (127, ..) => Some("an address of this computer"),
        (10, ..) | (192, 168, _) => Some("an address of a private network"),
        (172, 16..=31, _) => Some("an address of a private network"),
        (100, 64..=127, _) => Some("an address inside the network of a provider"),
        (169, 254, _) => Some("a link-local address (the metadata service of a cloud)"),
        (192, 0, 0 | 2) | (198, 51, 100) | (203, 0, 113) | (198, 18..=19, _) => Some("an address for documents and tests"),
        (192, 88, 99) => Some("an address of an old relay"),
        (168, 63, 129) => Some("an address inside the network of a provider"),
        (224..=239, ..) => Some("a group address"),
        (240..=255, ..) => Some("a reserved address"),
        _ => None,
    }
}

fn not_public_v6(address: Ipv6Addr) -> Option<&'static str> {
    if address.is_unspecified() {
        return Some("no address of a host");
    }
    if address.is_loopback() {
        return Some("an address of this computer");
    }
    let part = address.segments();
    let low = Ipv4Addr::new((part[6] >> 8) as u8, (part[6] & 0xff) as u8, (part[7] >> 8) as u8, (part[7] & 0xff) as u8);
    // Public is 2000::/3 without the parts below, and an IPv4 address behind the prefix of a provider's translator. Everything else is not: that
    // is the safe way round, because an address can be written in more dresses than a list has.
    match part {
        [0x0064, 0xff9b, 0, 0, 0, 0, ..] => not_public_v4(low),
        [0, 0, 0, 0, ..] => Some("an IPv4 address written as an IPv6 one"),
        [0xfc00..=0xfdff | 0xfec0..=0xfeff, ..] => Some("an address of a private network"),
        [0xfe80..=0xfebf, ..] => Some("a link-local address"),
        [0xff00..=0xffff, ..] => Some("a group address"),
        [0x2001, 0x0db8, ..] | [0x3fff, 0..=0x0fff, ..] => Some("an address for documents and tests"),
        [0x2001, 0..=0x01ff, ..] | [0x2002, ..] => Some("an address of an old tunnel"),
        [0x2000..=0x3fff, ..] => None,
        _ => Some("a reserved address"),
    }
}

/// `3/h`, `10/min`, `5/s` or `200/day`, with a count from 1 to 100,000.
#[must_use]
pub fn rate_of(text: &str) -> Option<Rate> {
    if let Some(count) = text.strip_suffix("/day") {
        return rate(&format!("{count}/s")).map(|rate| Rate { count: rate.count, per_seconds: 86_400 });
    }
    rate(text)
}

/// `16KB`, `128MB`, in bytes (a KB is 1024 bytes).
#[must_use]
pub fn size_of(text: &str) -> Option<u64> {
    let (digits, unit) = text.strip_suffix("KB").map(|digits| (digits, KB)).or_else(|| text.strip_suffix("MB").map(|digits| (digits, MB)))?;
    if digits.is_empty() || digits.len() > 6 || digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u64>().ok()?.checked_mul(unit)
}

/// `500ms`, `5s`, `1m`, in milliseconds.
fn millis_of(text: &str) -> Option<u64> {
    if let Some(digits) = text.strip_suffix("ms") {
        return duration(&format!("{digits}s")).filter(|number| *number > 0);
    }
    duration(text).filter(|seconds| *seconds > 0)?.checked_mul(1000)
}

fn plain_name(text: &str, max: usize) -> bool {
    !text.is_empty() && text.len() <= max && text.starts_with(|c: char| c.is_ascii_lowercase()) && text.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

/// A name of PHP: letters, digits and `_`, no digit first.
fn php_name(text: &str) -> bool {
    !text.is_empty() && !text.starts_with(|c: char| c.is_ascii_digit()) && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// A name of PHP with its namespace: `Shop\Checkout`.
fn php_path(text: &str) -> bool {
    text.len() <= 255 && text.split('\\').all(php_name)
}

/// The words of a field name: `unitPrice`, `unit_price` and `UNIT-PRICE` are `unit` and `price`.
fn words_of(name: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let mut small_before = false;
    for c in name.chars() {
        if !c.is_ascii_alphanumeric() {
            words.push(String::new());
            small_before = false;
            continue;
        }
        if words.is_empty() || (c.is_ascii_uppercase() && small_before) {
            words.push(String::new());
        }
        small_before = !c.is_ascii_uppercase();
        if let Some(word) = words.last_mut() {
            word.push(c.to_ascii_lowercase());
        }
    }
    words
}

impl FieldKind {
    /// Reads a type (`int`, `str(32)`, `enum(a,b)`, `url(https://host/*)`), and whether a `?` at its end makes the field optional.
    ///
    /// # Errors
    ///
    /// One sentence that says which types there are, or what is wrong with this one.
    pub fn parse(text: &str) -> std::result::Result<(FieldKind, bool), String> {
        let (body, optional) = text.strip_suffix('?').map_or((text, false), |body| (body, true));
        let inside = |word: &str| body.strip_prefix(word).and_then(|rest| rest.strip_prefix('(')).and_then(|rest| rest.strip_suffix(')'));
        let kind = match body {
            "int" => FieldKind::Int,
            "float" => FieldKind::Float,
            "bool" => FieldKind::Bool,
            "str" => FieldKind::Str(256),
            _ => {
                if let Some(number) = inside("str") {
                    let most = if number.len() <= 5 && !number.starts_with('0') && number.bytes().all(|b| b.is_ascii_digit()) { number.parse::<u32>().ok() } else { None };
                    FieldKind::Str(most.filter(|most| (1..=65_536).contains(most)).ok_or_else(|| format!("{text:?} is text of 1 to 65536 bytes (example: \"str(32)\")"))?)
                } else if let Some(list) = inside("enum") {
                    let words: Vec<String> = list.split(',').map(|word| word.trim().to_string()).collect();
                    if words.len() > 64 || words.iter().any(|word| word.is_empty() || word.len() > 64 || !word.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))) {
                        return Err(format!("{text:?} is a list of 1 to 64 words of letters, digits, _, - and . (example: \"enum(card,paypal)\")"));
                    }
                    FieldKind::Enum(words)
                } else if let Some(list) = inside("url") {
                    let mut urls = Vec::new();
                    for url in list.split(',').map(str::trim) {
                        web_address(url).map_err(|why| format!("{url:?} {why}"))?;
                        urls.push(url.to_string());
                    }
                    if urls.len() > 32 {
                        return Err(format!("{} addresses are written and the most is 32", urls.len()));
                    }
                    FieldKind::Url(urls)
                } else {
                    return Err(format!("{text:?} is no type: the types are int, float, bool, str(32), enum(a,b) and url(https://host/*), with ? at the end for a field that may be missing"));
                }
            }
        };
        Ok((kind, optional))
    }
}

/// An `https://` address whose star, if any, is its last character and stands behind the first `/` of the path: a star right after the
/// host would take `https://host.evil.example`.
fn web_address(url: &str) -> std::result::Result<(), &'static str> {
    let rest = url.strip_prefix("https://").ok_or("starts with https://")?;
    let (host, path) = rest.split_once('/').ok_or("needs a / after the host (example: \"url(https://checkout.example.com/*)\")")?;
    let (host, port) = host.split_once(':').map_or((host, None), |(host, port)| (host, Some(port)));
    if !valid_host(host) || port.is_some_and(|port| port_of(port).is_none()) {
        return Err("has no host name in lower case");
    }
    if url.len() > 2048 || path.bytes().any(|b| !b.is_ascii_graphic() || matches!(b, b'"' | b'\\' | b'<' | b'>')) {
        return Err("holds a character that an address does not have");
    }
    if path.trim_end_matches('*').contains('*') || path.ends_with("**") {
        return Err("has a star that is not its last character");
    }
    Ok(())
}

fn port_of(text: &str) -> Option<u16> {
    if text.is_empty() || text.len() > 5 || text.starts_with('0') || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<u16>().ok()
}

/// `whois.denic.de:43`, `192.0.33.8:53` or `[2001:db8::1]:53` as the host and the port, refused when it is no public one by its name.
fn host_port(text: &str) -> std::result::Result<(String, u16), String> {
    let wrong = || format!("{text:?} is a host and a port (example: \"whois.denic.de:43\")");
    let (host, port) = if let Some(rest) = text.strip_prefix('[') { rest.split_once("]:").ok_or_else(wrong)? } else { text.rsplit_once(':').ok_or_else(wrong)? };
    let port = port_of(port).ok_or_else(wrong)?;
    if let Ok(address) = host.parse::<IpAddr>() {
        if address.is_ipv6() != text.starts_with('[') {
            return Err(wrong());
        }
        if let Some(what) = not_public(address) {
            return Err(format!("{host} is {what}: a page reaches public addresses only"));
        }
        return Ok((address.to_string(), port));
    }
    // A name whose last part is a number is an IPv4 address in an odd spelling (127.1, 0x7f.1): the system would read it as one.
    let last = host.rsplit('.').next().unwrap_or("");
    if !valid_host(host) || last.bytes().all(|b| b.is_ascii_digit()) || last.starts_with("0x") {
        return Err(wrong());
    }
    if ["localhost", "local", "internal", "lan", "home", "intranet"].contains(&last) {
        return Err(format!("{host} is a name of a private network: a page reaches public hosts only"));
    }
    Ok((host.to_string(), port))
}

fn who_of(rd: &Rd<'_>) -> Result<Vec<Who>> {
    let Some(words) = rd.strs_opt("who", 16, 80)? else { return Ok(vec![Who::User]) };
    if words.is_empty() {
        return Err(rd.fail("sdt-toml-value", "who", "who is empty, so nobody may use it: write who = [\"user\"] for a signed-in visitor or who = [\"anon\"] for every visitor"));
    }
    let mut out = Vec::with_capacity(words.len());
    for word in &words {
        out.push(match word.as_str() {
            "anon" => Who::Anyone,
            "user" => Who::User,
            other => match other.strip_prefix("group:") {
                Some(group) if !group.trim().is_empty() && !group.contains(',') => Who::Group(group.to_string()),
                _ => return Err(rd.fail("sdt-toml-value", "who", format!("{word:?} in who is anon (every visitor), user (signed in) or group:NAME"))),
            },
        });
    }
    Ok(out)
}

fn rate_key(rd: &Rd<'_>, key: &str, usual: Rate) -> Result<Rate> {
    match rd.str_opt(key)? {
        None => Ok(usual),
        Some(text) => rate_of(text).ok_or_else(|| rd.fail("sdt-toml-value", key, format!("{key} = {text:?} is a rate N/s, N/min, N/h or N/day with N from 1 to 100000 (example: {key} = \"3/h\")"))),
    }
}

fn runs_key(rd: &Rd<'_>) -> Result<Option<Runs>> {
    match rd.str_opt("runs")? {
        None => Ok(None),
        Some("browser") => Ok(Some(Runs::Browser)),
        Some("server") => Ok(Some(Runs::Server)),
        Some(other) => Err(rd.fail("sdt-toml-value", "runs", format!("runs = {other:?} is browser or server"))),
    }
}

fn parse_page(rd: &Rd<'_>) -> Result<PageRule> {
    let text = rd.str_req("match", "match = \"/blog/*\"")?;
    let pattern = RoutePattern::parse(text).map_err(|why| rd.fail("sdt-toml-value", "match", why))?;
    let render = match rd.str_opt("render")? {
        None => None,
        Some("deploy") => Some(Render::Deploy),
        Some("never") => Some(Render::Never),
        Some(time) => {
            let seconds = duration(time).filter(|seconds| *seconds >= 1).ok_or_else(|| rd.fail("sdt-toml-value", "render", format!("render = {time:?} is a time of at least 1s (30s, 10m, 1h, 1d), deploy (once for each version) or never")))?;
            Some(Render::Every(seconds))
        }
    };
    let on_write = rd.bool_opt("on_write")?;
    let runs = runs_key(rd)?;
    let paths = rd.strs_opt("paths", PRERENDER_MOST, 2048)?;
    let from = rd.str_opt("from")?;
    let one = pattern.is_one_page();
    for (key, there) in [("paths", paths.is_some()), ("from", from.is_some())] {
        if there && one {
            return Err(rd.fail("sdt-toml-value", key, format!("{key} is for a pattern with a star or a :name: {text:?} names its one page itself")));
        }
        if there && render == Some(Render::Never) {
            return Err(rd.fail("sdt-toml-value", key, format!("{key} names pages that a deploy renders, and render = \"never\" keeps none: remove one of the two")));
        }
    }
    let pick = match (paths, from) {
        (None, None) => None,
        (Some(_), Some(_)) => return Err(rd.fail("sdt-toml-value", "from", "paths and from are both written: name the pages (paths) or say where they are found (from)")),
        (Some(paths), None) => {
            for path in &paths {
                if !path.starts_with('/') || path.contains(['#', '?', ' ', '\\', '*']) {
                    return Err(rd.fail("sdt-toml-value", "paths", format!("{path:?} in paths is the path of one page: it starts with / and has no ?, # or star")));
                }
                if !pattern.takes(path) {
                    return Err(rd.fail("sdt-toml-value", "paths", format!("{path:?} in paths is no page of {text:?}, the pattern beside it")));
                }
            }
            Some(Pick::Paths(paths))
        }
        (None, Some("sitemap")) => Some(Pick::Sitemap),
        (None, Some("links")) => Some(Pick::Links),
        (None, Some(other)) => return Err(rd.fail("sdt-toml-value", "from", format!("from = {other:?} is sitemap (the pages of /sitemap.xml) or links (what the front page links to)"))),
    };
    if render == Some(Render::Never) && on_write == Some(true) {
        return Err(rd.fail("sdt-toml-value", "on_write", "on_write makes a kept page again, and render = \"never\" keeps none: remove one of the two"));
    }
    let query = rd.strs_opt("query", 16, 64)?.unwrap_or_default();
    if render.is_none() && runs == Some(Runs::Server) {
        // Such pages are not kept, so what says how they are kept would be lost without a word.
        if let Some(key) = [("paths", rd.has("paths")), ("from", rd.has("from")), ("query", !query.is_empty()), ("on_write", on_write == Some(true))].into_iter().find(|(_, there)| *there).map(|(key, _)| key) {
            return Err(rd.fail("sdt-toml-value", key, format!("{key} is for pages that are kept, and pages with runs = \"server\" are kept only when render says how long: write render as well (example: render = \"1h\")")));
        }
    }
    for (at, name) in query.iter().enumerate() {
        if !name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'[' | b']')) {
            return Err(rd.fail("sdt-toml-value", "query", format!("{name:?} in query is the name of a part of the query: letters, digits, _, -, . and [] (example: query = [\"page\"])")));
        }
        if query[..at].contains(name) {
            return Err(rd.fail("sdt-toml-value", "query", format!("{name} is written twice in query")));
        }
    }
    if !query.is_empty() && render == Some(Render::Never) {
        return Err(rd.fail("sdt-toml-value", "query", "query says which addresses are pages of their own, and render = \"never\" keeps none: remove one of the two"));
    }
    Ok(PageRule { pattern: text.to_string(), render, on_write, runs, pick, query })
}

/// `input` and `output`: the fields in the order they are written.
fn parse_fields(rd: &Rd<'_>, key: &str) -> Result<Vec<Field>> {
    let mut out = Vec::new();
    for (name, text) in texts_of(rd, key)? {
        let (kind, optional) = FieldKind::parse(text).map_err(|why| rd.fail("sdt-toml-value", key, format!("the type of {name} in {key}: {why}")))?;
        out.push(Field { name: name.to_string(), kind, optional });
    }
    Ok(out)
}

/// A table of field names and texts.
fn texts_of<'a>(rd: &Rd<'a>, key: &str) -> Result<Vec<(&'a str, &'a str)>> {
    let Some(value) = rd.table.get(key) else { return Ok(Vec::new()) };
    let Value::Table(table) = value else { return Err(rd.fail("sdt-toml-type", key, format!("{key} is {} and must be a table of fields and their types", value.kind()))) };
    if table.entries.len() > MAX_FIELDS {
        return Err(rd.fail("sdt-toml-value", key, format!("{key} has {} fields and the most is {MAX_FIELDS}", table.entries.len())));
    }
    let mut out = Vec::with_capacity(table.entries.len());
    for entry in &table.entries {
        if entry.key.len() > 64 || !php_name(&entry.key) {
            return Err(rd.fail("sdt-toml-value", key, format!("the field {:?} in {key} is 1 to 64 letters, digits and _, no digit first", entry.key)));
        }
        let Value::Str(text) = &entry.value else { return Err(rd.fail("sdt-toml-type", key, format!("{} in {key} is {} and must be text in quotes", entry.key, entry.value.kind()))) };
        out.push((entry.key.as_str(), text.as_str()));
    }
    Ok(out)
}

fn parse_code(rd: &Rd<'_>) -> Result<Code> {
    let text = rd.str_req("code", "code = \"Shop\\\\Checkout::begin\"")?;
    let body = text.strip_prefix('\\').unwrap_or(text);
    let read = match body.split_once("::") {
        Some((class, method)) if php_path(class) && method.len() <= 255 && php_name(method) => Some(Code::Method { class: class.to_string(), method: method.to_string() }),
        Some(_) => module_code(text),
        None if php_path(body) => Some(Code::Function(body.to_string())),
        None => None,
    };
    read.ok_or_else(|| {
        rd.fail(
            "sdt-toml-value",
            "code",
            format!("code = {text:?} is a method (Shop\\Checkout::begin) or a function (begin_checkout) of the site's PHP, or a function of a program that the site brings (files/server/pay.wasm::checkout_begin)"),
        )
    })
}

/// `files/server/pay.wasm::checkout_begin`. The name of the function is one that every language can write: letters, digits and `_`.
fn module_code(text: &str) -> Option<Code> {
    let (file, function) = text.rsplit_once("::")?;
    let ok = module_path_ok(file) && file.ends_with(".wasm") && !file.contains("::") && !file.chars().any(char::is_control) && function.len() <= 64 && php_name(function);
    ok.then(|| Code::Module { file: file.to_string(), function: function.to_string() })
}

/// `env` of a function. The server of a site has a port and a function has none.
fn parse_function_env(rd: &Rd<'_>, code: &Code) -> Result<Vec<(String, String)>> {
    match code.program() {
        CodeProgram::Php if rd.has("env") => Err(rd.fail("sdt-toml-value", "env", "env is for a function of a program that the site brings (code = \"files/server/pay.wasm::checkout_begin\"): the functions of PHP have the variables of [run.env]")),
        CodeProgram::Php => Ok(Vec::new()),
        CodeProgram::Module(_) => {
            let env = parse_variables(rd)?.env;
            match env.iter().find(|(_, value)| value.contains("${PORT}")) {
                Some((name, _)) => Err(rd.fail("sdt-toml-value", "env", format!("{name} holds ${{PORT}}, and a function has no port: it is started for one call and listens nowhere"))),
                None => Ok(env),
            }
        }
    }
}

/// The list `reach`: of a server function, and of `[run]`.
pub(crate) fn parse_reach(rd: &Rd<'_>) -> Result<Vec<Reach>> {
    let mut out = Vec::new();
    for text in rd.strs_opt("reach", 32, 300)?.unwrap_or_default() {
        let wrong = |why: &str| rd.fail("sdt-toml-value", "reach", format!("{text:?} in reach {why} (example: reach = [\"https://api.stripe.com\"])"));
        let (scheme, rest) = if let Some(rest) = text.strip_prefix("https://") {
            (Scheme::Https, rest.to_string())
        } else if let Some(rest) = text.strip_prefix("tcp://") {
            (Scheme::Tcp, rest.to_string())
        } else {
            return Err(wrong("starts with https:// or tcp://"));
        };
        if rest.contains('/') {
            return Err(wrong("is a host without a path"));
        }
        let with_port = if scheme == Scheme::Https && valid_host(&rest) { format!("{rest}:443") } else { rest };
        let (host, port) = host_port(&with_port).map_err(|why| rd.fail("sdt-toml-value", "reach", why))?;
        out.push(Reach { scheme, host, port });
    }
    Ok(out)
}

fn parse_function_limits(rd: &Rd<'_>) -> Result<FunctionLimits> {
    let usual = FunctionLimits::default();
    let Some(limits) = rd.table_opt("limits", &FUNCTION_LIMITS_KEYS)? else { return Ok(usual) };
    let size = |key: &str, least: u64, most: u64, usual: u64, example: &str| -> Result<u64> {
        match limits.str_opt(key)? {
            None => Ok(usual),
            Some(text) => size_of(text).filter(|bytes| (least..=most).contains(bytes)).ok_or_else(|| limits.fail("sdt-toml-value", key, format!("{key} = {text:?} is a size from {} to {} (example: {key} = \"{example}\")", size_text(least), size_text(most)))),
        }
    };
    let time_ms = match limits.str_opt("time")? {
        None => usual.time_ms,
        Some(text) => millis_of(text).filter(|ms| (100..=60_000).contains(ms)).ok_or_else(|| limits.fail("sdt-toml-value", "time", format!("time = {text:?} is a time from 100ms to 60s (example: time = \"5s\")")))?,
    };
    Ok(FunctionLimits {
        rate: rate_key(&limits, "rate", usual.rate)?,
        time_ms,
        memory_bytes: size("memory", 16 * MB, 4096 * MB, usual.memory_bytes, "128MB")?,
        input_bytes: size("input", KB, MB, usual.input_bytes, "16KB")?,
        output_bytes: size("output", KB, 8 * MB, usual.output_bytes, "64KB")?,
    })
}

fn size_text(bytes: u64) -> String {
    if bytes % MB == 0 {
        format!("{}MB", bytes / MB)
    } else {
        format!("{}KB", bytes / KB)
    }
}

fn parse_function(rd: &Rd<'_>) -> Result<ServerFunction> {
    let name = rd.str_req("name", "name = \"checkout.begin\"")?;
    if name.len() > 64 || !name.split('.').all(|part| plain_name(part, 64)) {
        return Err(rd.fail("sdt-toml-value", "name", format!("name = {name:?} is 1 to 64 characters a-z, 0-9, _, - and dots between words (example: name = \"checkout.begin\")")));
    }
    let bind: Vec<(String, String)> = texts_of(rd, "bind")?
        .into_iter()
        .map(|(field, from)| match from.strip_prefix("token.") {
            Some(claim) if !claim.is_empty() && claim.len() <= 64 && claim.split('.').all(|part| plain_name(part, 64)) => Ok((field.to_string(), claim.to_string())),
            _ => Err(rd.fail("sdt-toml-value", "bind", format!("{field} = {from:?} in bind is a claim of the token (example: bind = {{ user_id = \"token.sub\" }})"))),
        })
        .collect::<Result<_>>()?;
    let input = parse_fields(rd, "input")?;
    for field in &input {
        if bind.iter().any(|(bound, _)| *bound == field.name) {
            return Err(rd.fail("sdt-toml-value", "input", format!("{} is in input and in bind: the server sets it from the token, so it is no input", field.name)));
        }
        let words = words_of(&field.name);
        let known = words.iter().map(|word| word.trim_end_matches(|c: char| c.is_ascii_digit())).find(|word| SERVER_WORDS.contains(word)).or((words == ["user", "id"] || words == ["userid"]).then_some("user_id"));
        if let Some(word) = known {
            return Err(rd.fail("sdt-toml-value", "input", format!("{} in input: a visitor could send any value for {word}; compute it in the function, or set it from the token with bind", field.name)));
        }
    }
    let hook = parse_hook(rd)?;
    let limits = parse_function_limits(rd)?;
    if hook.is_none() && limits.output_bytes > MB {
        return Err(rd.fail("sdt-toml-value", "limits", "the answer of a function has at most 1MB (output in limits); only a webhook may answer with up to 8MB"));
    }
    let who = if hook.is_some() { vec![Who::Anyone] } else { who_of(rd)? };
    let code = parse_code(rd)?;
    let env = parse_function_env(rd, &code)?;
    Ok(ServerFunction { name: name.to_string(), code, who, input, bind, output: parse_fields(rd, "output")?, reach: parse_reach(rd)?, hook, proposed: rd.str_opt("proposed")?.map(str::to_string), env, limits })
}

/// `hook`: the headers of a webhook.
fn parse_hook(rd: &Rd<'_>) -> Result<Option<Vec<String>>> {
    let Some(names) = rd.strs_opt("hook", 8, 64)? else { return Ok(None) };
    if let Some(name) = names.iter().find(|name| !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')) {
        return Err(rd.fail("sdt-toml-value", "hook", format!("{name:?} in hook is no name of a header (example: hook = [\"Stripe-Signature\"])")));
    }
    for key in ["input", "bind", "output"] {
        if rd.has(key) {
            return Err(rd.fail("sdt-toml-value", key, format!("a webhook gets the raw body and answers what its code says: remove {key}, or remove hook")));
        }
    }
    if rd.has("who") && rd.strs_opt("who", 16, 80)?.is_none_or(|who| who != ["anon"]) {
        return Err(rd.fail("sdt-toml-value", "who", "a webhook is called by another server, which has no sign-in here: remove who, and check the signature in the function"));
    }
    Ok(Some(names))
}

fn parse_targets(line: &Rd<'_>, key: &str) -> Result<Vec<Target>> {
    let rows = line.rows(key, &TARGET_KEYS)?;
    if rows.len() > MAX_TARGETS {
        return Err(line.fail("sdt-toml-value", key, format!("{key} has {} targets and the most is {MAX_TARGETS}", rows.len())));
    }
    let mut out: Vec<Target> = Vec::with_capacity(rows.len());
    for rd in &rows {
        let name = rd.str_req("name", "name = \"whois\"")?;
        if !plain_name(name, 32) {
            return Err(rd.fail("sdt-toml-value", "name", format!("name = {name:?} is 1 to 32 characters a-z, 0-9, _ or -, starting with a letter")));
        }
        if out.iter().any(|target| target.name == name) {
            return Err(rd.fail("sdt-toml-value", "name", format!("the target {name} is written twice in {key}")));
        }
        let to = rd.str_req("to", "to = \"whois.denic.de:43\"")?;
        let (host, port) = host_port(to).map_err(|why| rd.fail("sdt-toml-value", "to", why))?;
        if let Some((_, why)) = CLOSED_PORTS.iter().find(|(closed, _)| *closed == port) {
            return Err(rd.fail("sdt-toml-value", "to", format!("to = {to:?}: port {port} is not opened from a browser, {why}")));
        }
        out.push(Target { name: name.to_string(), host, port, who: who_of(rd)? });
    }
    Ok(out)
}

/// An address for `line.mail`, in lower case: `name@host`, without a character that could start a second header or a second receiver.
fn mail_address(text: &str) -> Option<String> {
    let (local, host) = text.rsplit_once('@')?;
    let host = host.to_ascii_lowercase();
    let local_ok = !local.is_empty() && local.len() <= 64 && !local.starts_with('.') && !local.ends_with('.') && !local.contains("..") && local.bytes().all(|b| b.is_ascii_alphanumeric() || b"._%+-'".contains(&b));
    (local_ok && text.len() <= 254 && host.contains('.') && valid_host(&host)).then(|| format!("{}@{host}", local.to_ascii_lowercase()))
}

fn parse_mail(rd: &Rd<'_>) -> Result<Mail> {
    let words = rd.strs_opt("to", MAX_MAIL_TO, 254)?.unwrap_or_default();
    if words.is_empty() {
        return Err(rd.fail("sdt-toml-missing", "to", "mail needs its receivers (example: to = [\"self\", \"office@example.org\"])"));
    }
    let mut to = Vec::with_capacity(words.len());
    for word in &words {
        let one = if word == "self" { MailTo::Visitor } else { MailTo::Address(mail_address(word).ok_or_else(|| rd.fail("sdt-toml-value", "to", format!("{word:?} in to is an address, or self for the signed-in visitor")))?) };
        if to.contains(&one) {
            return Err(rd.fail("sdt-toml-value", "to", format!("{word} is written twice in to")));
        }
        to.push(one);
    }
    Ok(Mail { to, per_visitor: rate_key(rd, "per_visitor", Rate { count: 3, per_seconds: 3600 })?, per_site: rate_key(rd, "per_site", Rate { count: 200, per_seconds: 86_400 })? })
}

/// `en`, `de-AT`, `zh-Hant-TW`: parts of 1 to 8 letters and digits, the first one 2 or 3 letters.
fn language_tag(text: &str) -> bool {
    let mut parts = text.split('-');
    parts.next().is_some_and(|first| (2..=3).contains(&first.len()) && first.bytes().all(|b| b.is_ascii_alphabetic())) && parts.all(|part| (1..=8).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_alphanumeric()))
}

fn parse_databases(rd: &Rd<'_>) -> Result<Vec<DatabaseKind>> {
    let Some(words) = rd.strs_opt("databases", DatabaseKind::ALL.len(), 16)? else { return Ok(Vec::new()) };
    if words.is_empty() {
        return Err(rd.fail("sdt-toml-value", "databases", "databases names at least one kind of database (example: databases = [\"mysql\"]); a site without a database leaves it out"));
    }
    let mut kinds = Vec::with_capacity(words.len());
    for word in &words {
        let kind = DatabaseKind::of_word(word).ok_or_else(|| rd.fail("sdt-toml-value", "databases", format!("{word:?} in databases is mysql (also MariaDB) or libsql (Turso)")))?;
        if kinds.contains(&kind) {
            return Err(rd.fail("sdt-toml-value", "databases", format!("{word} is written twice in databases")));
        }
        kinds.push(kind);
    }
    Ok(kinds)
}

impl SiteMeta {
    /// The kinds of database that the site can use. A file that does not say it: an app and a server function that uses one get their database as
    /// MySQL, the pages of a site with `relay` send their statements to either kind, and any other site uses none.
    #[must_use]
    pub fn databases(&self) -> Vec<DatabaseKind> {
        if !self.web.databases.is_empty() {
            self.web.databases.clone()
        } else if self.run.is_some() || self.web.functions.iter().any(ServerFunction::uses_database) {
            vec![DatabaseKind::MySql]
        } else if self.relay.is_some() {
            DatabaseKind::ALL.to_vec()
        } else {
            Vec::new()
        }
    }
}

/// Reads `[site.web]` of the file whose root is `root`.
///
/// # Errors
///
/// `sdt-toml-*` for the first value that is wrong.
pub(crate) fn parse(root: &Rd<'_>) -> Result<Web> {
    let Some(Value::Table(site)) = root.table.get("site") else { return Ok(Web::default()) };
    let site = Rd { table: site, label: "[site]".to_string() };
    let known: &Known = &WEB_KEYS;
    let app = matches!(site.str_opt("kind")?, Some("client-run"));
    let Some(rd) = site.table_opt("web", known)? else { return Ok(Web { app, ..Web::default() }) };
    let php = match rd.table_opt("php", &PHP_KEYS)? {
        None => None,
        Some(php) => Some(Php { runs: runs_key(&php)?.unwrap_or(Runs::Server), env: php.strs_opt("env", 64, 256)?.unwrap_or_default() }),
    };
    let prerender = match rd.str_opt("prerender")? {
        None | Some("auto") => Prerender::Auto,
        Some("listed") => Prerender::Listed,
        Some("off") => Prerender::Off,
        Some(other) => return Err(rd.fail("sdt-toml-value", "prerender", format!("prerender = {other:?} is auto (the pages of the file and the ones the renderer picks), listed (only the pages of the file) or off"))),
    };
    let prerender_max = rd.int_opt("prerender_max", 1, PRERENDER_MOST as u64)?.and_then(|most| usize::try_from(most).ok()).unwrap_or(PRERENDER_USUAL);
    let rows = rd.rows("pages", &PAGE_KEYS)?;
    if rows.len() > MAX_PAGES {
        return Err(rd.fail("sdt-toml-value", "pages", format!("{} entries are written in pages and the most is {MAX_PAGES}", rows.len())));
    }
    let mut pages: Vec<PageRule> = Vec::with_capacity(rows.len());
    let mut listed = 0usize;
    for row in &rows {
        let rule = parse_page(row)?;
        if let Some(first) = pages.iter().position(|before| before.pattern == rule.pattern) {
            return Err(row.fail("sdt-toml-value", "match", format!("{:?} is written twice (pages[{first}] is the same): remove one", rule.pattern)));
        }
        if let Some(Pick::Paths(paths)) = &rule.pick {
            listed += paths.len();
            if listed > prerender_max {
                return Err(row.fail("sdt-toml-value", "paths", format!("{listed} pages are listed and prerender_max is {prerender_max}: raise prerender_max (at most {PRERENDER_MOST})")));
            }
        }
        pages.push(rule);
    }
    let rows = rd.rows("server_functions", &FUNCTION_KEYS)?;
    if rows.len() > MAX_FUNCTIONS {
        return Err(rd.fail("sdt-toml-value", "server_functions", format!("{} functions are written and the most is {MAX_FUNCTIONS}", rows.len())));
    }
    let mut functions: Vec<ServerFunction> = Vec::with_capacity(rows.len());
    for row in &rows {
        let function = parse_function(row)?;
        if functions.iter().any(|before| before.name == function.name) {
            return Err(row.fail("sdt-toml-value", "name", format!("the function {} is written twice", function.name)));
        }
        // One program for all functions of a version: the server starts one, and what a person approves has one owner.
        if let Some(first) = functions.first().filter(|first| first.code.program() != function.code.program()) {
            return Err(row.fail(
                "sdt-toml-value",
                "code",
                format!("the functions of a site have one program, and {} is in {} while {} is in {}: put them into one program", function.name, function.code.program(), first.name, first.code.program()),
            ));
        }
        functions.push(function);
    }
    let line = match rd.table_opt("line", &LINE_KEYS)? {
        None => Line::default(),
        Some(line) => Line { tcp: parse_targets(&line, "tcp")?, udp: parse_targets(&line, "udp")?, mail: line.table_opt("mail", &MAIL_KEYS)?.map(|mail| parse_mail(&mail)).transpose()? },
    };
    let title = rd.str_opt("title")?.map(str::to_string);
    if title.as_ref().is_some_and(|title| title.is_empty() || title.len() > 256 || title.chars().any(char::is_control)) {
        return Err(rd.fail("sdt-toml-value", "title", "title is 1 to 256 bytes of text without control characters"));
    }
    let icon = rd.str_opt("icon")?.map(str::to_string);
    if let Some(icon) = icon.as_ref().filter(|icon| !icon.starts_with('/') || icon.ends_with('/') || icon.len() > 2048 || icon.contains(['?', '#', '\\', '*']) || icon.chars().any(char::is_control)) {
        return Err(rd.fail("sdt-toml-value", "icon", format!("icon = {icon:?} is the path of a file of the site (example: icon = \"/icon.png\")")));
    }
    let languages = rd.strs_opt("languages", 64, 35)?.unwrap_or_default();
    for (at, language) in languages.iter().enumerate() {
        if !language_tag(language) {
            return Err(rd.fail("sdt-toml-value", "languages", format!("{language:?} in languages is no language tag (example: languages = [\"en\", \"de-AT\"])")));
        }
        if languages[..at].contains(language) {
            return Err(rd.fail("sdt-toml-value", "languages", format!("{language} is written twice in languages")));
        }
    }
    let databases = parse_databases(&rd)?;
    let idle_controls = rd.int_opt("idle_controls", 0, 1_000_000)?.unwrap_or(0);
    Ok(Web { app, php, title, icon, languages, databases, idle_controls, prerender, prerender_max, pages, functions, line })
}

/// What the keys of this file ask of the rest: rendered pages need a program, and PHP keys need a PHP site.
///
/// # Errors
///
/// `sdt-toml-kind` for the first key that does not go with the kind.
pub(crate) fn check(meta: &SiteMeta, root: &Rd<'_>) -> Result<()> {
    let web = &meta.web;
    let Some(Value::Table(site)) = root.table.get("site") else { return Ok(()) };
    let Some(Value::Table(table)) = site.get("web") else { return Ok(()) };
    let rd = Rd { table, label: "[site.web]".to_string() };
    let kind = meta.site.kind;
    if kind != Kind::Wasix {
        let keys: &[&str] = if kind == Kind::ClientRun { &["php"] } else { &["php", "prerender", "prerender_max", "pages"] };
        let word = if kind == Kind::ClientRun { "an app that runs in the browser" } else { "files only" };
        if let Some(key) = keys.iter().find(|key| rd.has(key)) {
            return Err(rd.fail("sdt-toml-kind", key, format!("{key} is for a site with a program on the server, and this one is {word}: remove it, or set kind = \"php\"")));
        }
        if web.program() == Some(CodeProgram::Php) {
            return Err(rd.fail(
                "sdt-toml-kind",
                "server_functions",
                format!("functions in PHP are for a site with a program on the server, and this one is {word}: set kind = \"php\", or bring a program for the functions (code = \"files/server/pay.wasm::checkout_begin\")"),
            ));
        }
        for (at, rule) in web.pages.iter().enumerate() {
            let here = |key: &str, why: &str| {
                let row = match table.get("pages") {
                    Some(Value::Arr(rows)) => rows.get(at),
                    _ => None,
                };
                let line = match row {
                    Some(Value::Table(row)) => row.entry(key).map_or(row.line, |entry| entry.line),
                    _ => 0,
                };
                problem("sdt-toml-kind", &format!("[[site.web.pages]] {}", at + 1), line, why)
            };
            if matches!(rule.render, Some(Render::Every(_))) {
                return Err(here("render", "the pages of an app are rendered when it is packed: write render = \"deploy\", or leave render out. A time needs the program on the server"));
            }
            if rule.on_write.is_some() {
                return Err(here("on_write", "the pages of an app are rendered when it is packed, so on_write has no meaning here: remove it"));
            }
            if rule.runs.is_some() {
                return Err(here("runs", "an app runs in the browser: runs is for a PHP site, remove it"));
            }
            if matches!(rule.pick, Some(Pick::Sitemap | Pick::Links)) {
                return Err(here("from", "the pages of an app are rendered when it is packed: name them (example: paths = [\"/user/1\"])"));
            }
        }
        return Ok(());
    }
    if let Some(php) = &web.php {
        if let Some(name) = php.env.iter().find(|name| !meta.run.as_ref().is_some_and(|run| run.env.iter().any(|(known, _)| known == *name))) {
            return Err(rd.fail("sdt-toml-value", "php", format!("env names {name:?}, and run.env has no such name")));
        }
        let tool = meta.run.as_ref().and_then(|run| if let Program::Package { tool, .. } = &run.program { Some(tool.as_str()) } else { None });
        if tool != Some("php") {
            return Err(rd.fail("sdt-toml-kind", "php", "kind = \"php\" runs PHP: run.runtime names the tool php (example: azproxy template init php)"));
        }
        return Ok(());
    }
    if let Some(at) = web.pages.iter().position(|rule| rule.runs.is_some()) {
        return Err(rd.fail("sdt-toml-kind", "pages", format!("pages[{at}] says where PHP runs, and this site is no PHP site: remove runs, or set kind = \"php\"")));
    }
    if web.program() == Some(CodeProgram::Php) {
        return Err(rd.fail("sdt-toml-kind", "server_functions", "these server functions are PHP, and this site is no PHP site: set kind = \"php\", or bring a program for the functions (code = \"files/server/pay.wasm::checkout_begin\")"));
    }
    Ok(())
}

#[cfg(test)]
#[path = "sitemeta_web_test.rs"]
mod tests;
