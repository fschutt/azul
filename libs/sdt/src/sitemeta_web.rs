//! What `azproxy.json` says beyond the tables of the older `sdt.toml`: where the PHP of a page runs (`site.php.runs`, `pages[].runs`), how
//! often a page is rendered (`prerender`, `pages`), which functions run on the server (`server_functions`) and what a page may open
//! over the line (`line`).
//!
//! In the signed text of a package all of it is one table, `[site.web]`. That is on purpose: a proxy of before 0.3.0 looks at the names of
//! the top tables before it looks at `min_azproxy`, and at the names inside `[site]` after it. So such a proxy says "azproxy update" and
//! not "the key pages is not known".
//!
//! For the other parts of the proxy: [`Web`] is `SiteMeta::web`. [`PagePlans`] answers for a path what the rules say, with the defaults.
//! [`Web::listed`] is what a deploy renders by name. [`not_public`] is the test for an address that the line and the functions never reach.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use crate::{
    error::Result,
    pattern::Pattern,
    proxy::valid_host,
    rd::{Known, Rd},
    sitemeta::{duration, rate, Kind, SiteMeta},
    sitemeta_run::{Program, Rate},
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Php {
    /// Where pages run that no rule of `pages` names. `server` when it is not written.
    pub runs: Runs,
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
    /// `paths`: these. Each one matches the rule, and no rule before it takes it.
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
    pub limits: FunctionLimits,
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

/// Everything of this file: `SiteMeta::web`. The default is a site that says nothing of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Web {
    /// `None`: no PHP site in the sense of these keys; nothing is rendered that no rule names.
    pub php: Option<Php>,
    pub prerender: Prerender,
    /// The most pages a deploy renders.
    pub prerender_max: usize,
    /// In the order of the file: the first one that matches counts.
    pub pages: Vec<PageRule>,
    pub functions: Vec<ServerFunction>,
    pub line: Line,
}

impl Default for Web {
    fn default() -> Web {
        Web { php: None, prerender: Prerender::default(), prerender_max: PRERENDER_USUAL, pages: Vec::new(), functions: Vec::new(), line: Line::default() }
    }
}

impl Web {
    /// The function of a name.
    #[must_use]
    pub fn function(&self, name: &str) -> Option<&ServerFunction> {
        self.functions.iter().find(|function| function.name == name)
    }

    /// The pages that the file names one by one and that a deploy renders, each once, in the order of the file: the rules that name one
    /// page, and `paths`. Empty with `prerender = "off"`.
    #[must_use]
    pub fn listed(&self) -> Vec<&str> {
        if self.prerender == Prerender::Off {
            return Vec::new();
        }
        let plans = PagePlans::new(self);
        let mut out: Vec<&str> = Vec::new();
        let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
        for (at, rule) in self.pages.iter().enumerate() {
            let paths: &[String] = match &rule.pick {
                Some(Pick::Paths(paths)) => paths,
                None if names_one(&rule.pattern) => std::slice::from_ref(&rule.pattern),
                _ => &[],
            };
            for path in paths {
                let plan = plans.of(path);
                if plan.rule == Some(at) && plan.render != Render::Never && seen.insert(path) {
                    out.push(path);
                }
            }
        }
        out
    }
}

/// Whether a pattern is one path (no star, no `:name`).
#[must_use]
pub fn names_one(pattern: &str) -> bool {
    Pattern::parse(pattern).is_ok_and(|pattern| !pattern.has_star() && pattern.param_names().is_empty())
}

/// What the rules say for one path, with every default filled in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PagePlan {
    pub render: Render,
    /// The page is made again when an approved statement wrote to a table that it reads.
    pub on_write: bool,
    pub runs: Runs,
    /// The place in [`Web::pages`]; `None` when no rule matches.
    pub rule: Option<usize>,
}

/// The rules of `pages` with their patterns read, to ask for every request.
#[derive(Clone, Debug)]
pub struct PagePlans {
    rules: Vec<(Pattern, PagePlan)>,
    rest: PagePlan,
}

impl PagePlans {
    /// Reads the patterns once.
    ///
    /// The defaults: a public page of a PHP site is good for one hour and is made again on a write. A rule that says `runs = "server"` and no
    /// `render` is never kept (an admin area, a page behind a sign-in). A rule that names a `render` is made again on a write only when it
    /// says so. A site that is no PHP site keeps only what a rule names.
    #[must_use]
    pub fn new(web: &Web) -> PagePlans {
        let runs = web.php.map_or(Runs::Server, |php| php.runs);
        let usual = if web.php.is_some() { (Render::Every(RENDER_USUAL_SECONDS), true) } else { (Render::Never, false) };
        let rest = PagePlan { render: usual.0, on_write: usual.1, runs, rule: None };
        let rules = web
            .pages
            .iter()
            .enumerate()
            .filter_map(|(at, rule)| {
                let (render, on_write) = match (rule.render, rule.runs) {
                    (Some(render), _) => (render, false),
                    (None, Some(Runs::Server)) => (Render::Never, false),
                    (None, _) => usual,
                };
                let plan = PagePlan { render, on_write: rule.on_write.unwrap_or(on_write) && render != Render::Never, runs: rule.runs.unwrap_or(runs), rule: Some(at) };
                Pattern::parse(&rule.pattern).ok().map(|pattern| (pattern, plan))
            })
            .collect();
        PagePlans { rules, rest }
    }

    /// The plan of a path (without its query).
    #[must_use]
    pub fn of(&self, path: &str) -> PagePlan {
        self.rules.iter().find(|(pattern, _)| pattern.matches(path).is_some()).map_or(self.rest, |(_, plan)| *plan)
    }
}

const KB: u64 = 1024;
const MB: u64 = 1024 * 1024;

pub(crate) static WEB_KEYS: [(&str, &str); 6] = [
    ("php", "php = { runs = \"browser\" }"),
    ("prerender", "prerender = \"auto\""),
    ("prerender_max", "prerender_max = 200"),
    ("pages", "pages = [{ match = \"/blog/*\", render = \"1h\", on_write = true }]"),
    ("server_functions", "server_functions = [{ name = \"checkout.begin\", code = \"Shop\\\\Checkout::begin\" }]"),
    ("line", "line = { mail = { to = [\"self\"] } }"),
];
static PHP_KEYS: [(&str, &str); 1] = [("runs", "runs = \"browser\"")];
static PAGE_KEYS: [(&str, &str); 6] = [
    ("match", "match = \"/blog/*\""),
    ("render", "render = \"1h\""),
    ("on_write", "on_write = true"),
    ("runs", "runs = \"server\""),
    ("paths", "paths = [\"/blog/first\"]"),
    ("from", "from = \"sitemap\""),
];
static FUNCTION_KEYS: [(&str, &str); 8] = [
    ("name", "name = \"checkout.begin\""),
    ("code", "code = \"Shop\\\\Checkout::begin\""),
    ("who", "who = [\"user\"]"),
    ("input", "input = { cart_id = \"int\" }"),
    ("bind", "bind = { user_id = \"token.sub\" }"),
    ("output", "output = { redirect = \"url(https://checkout.stripe.com/*)\" }"),
    ("reach", "reach = [\"https://api.stripe.com\"]"),
    ("limits", "limits = { rate = \"10/min\", time = \"5s\", memory = \"128MB\" }"),
];
static FUNCTION_LIMITS_KEYS: [(&str, &str); 5] = [("rate", "rate = \"10/min\""), ("time", "time = \"5s\""), ("memory", "memory = \"128MB\""), ("input", "input = \"16KB\""), ("output", "output = \"64KB\"")];
static LINE_KEYS: [(&str, &str); 3] = [("tcp", "tcp = [{ name = \"whois\", to = \"whois.denic.de:43\" }]"), ("udp", "udp = [{ name = \"time\", to = \"ntp.example.org:123\" }]"), ("mail", "mail = { to = [\"self\"] }")];
static TARGET_KEYS: [(&str, &str); 3] = [("name", "name = \"whois\""), ("to", "to = \"whois.denic.de:43\""), ("who", "who = [\"user\"]")];
static MAIL_KEYS: [(&str, &str); 3] = [("to", "to = [\"self\", \"office@example.org\"]"), ("per_visitor", "per_visitor = \"3/h\""), ("per_site", "per_site = \"200/day\"")];

/// Words that a field of `input` must not have: the server knows or computes them, and a visitor would choose them (design 3B.5).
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
    match part {
        // An IPv4 address in the clothes of an IPv6 one: mapped, compatible, NAT64, 6to4.
        [0, 0, 0, 0, 0, 0xffff | 0, ..] => return not_public_v4(low).or(Some("an IPv4 address written as an IPv6 one")),
        [0x0064, 0xff9b, 0, 0, 0, 0, ..] => return not_public_v4(low),
        [0x0064, 0xff9b, 1, ..] => return Some("an address of a private network"),
        [0x2002, high, next, ..] => return not_public_v4(Ipv4Addr::new((high >> 8) as u8, (high & 0xff) as u8, (next >> 8) as u8, (next & 0xff) as u8)),
        [0x2001, 0, ..] => return Some("an address of an old tunnel"),
        [0x2001, 0x0db8, ..] | [0x0100, 0, 0, 0, ..] => return Some("an address for documents and tests"),
        _ => {}
    }
    match part[0] {
        0xfc00..=0xfdff => Some("an address of a private network"),
        0xfe80..=0xfebf => Some("a link-local address"),
        0xfec0..=0xfeff => Some("an address of a private network"),
        0xff00..=0xffff => Some("a group address"),
        _ => None,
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
    let pattern = Pattern::parse(text).map_err(|why| rd.fail("sdt-toml-value", "match", why))?;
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
    let one = !pattern.has_star() && pattern.param_names().is_empty();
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
                if pattern.matches(path).is_none() {
                    return Err(rd.fail("sdt-toml-value", "paths", format!("{path:?} in paths does not match {text:?} of the same rule")));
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
    Ok(PageRule { pattern: text.to_string(), render, on_write, runs, pick })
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
        None if php_path(body) => Some(Code::Function(body.to_string())),
        _ => None,
    };
    read.ok_or_else(|| rd.fail("sdt-toml-value", "code", format!("code = {text:?} is a method (Shop\\Checkout::begin) or a function (begin_checkout) of the site's PHP")))
}

fn parse_reach(rd: &Rd<'_>) -> Result<Vec<Reach>> {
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
        let known = words.iter().find(|word| SERVER_WORDS.contains(&word.as_str())).map(String::as_str).or((words == ["user", "id"]).then_some("user_id"));
        if let Some(word) = known {
            return Err(rd.fail("sdt-toml-value", "input", format!("{} in input: a visitor could send any value for {word}; compute it in the function, or set it from the token with bind", field.name)));
        }
    }
    Ok(ServerFunction { name: name.to_string(), code: parse_code(rd)?, who: who_of(rd)?, input, bind, output: parse_fields(rd, "output")?, reach: parse_reach(rd)?, limits: parse_function_limits(rd)? })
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
    let local_ok = !local.is_empty() && local.len() <= 64 && !local.starts_with('.') && !local.ends_with('.') && !local.contains("..") && local.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$&'*+-/=?^_`{|}~.".contains(&b));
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

/// Reads `[site.web]` of the file whose root is `root`.
///
/// # Errors
///
/// `sdt-toml-*` for the first value that is wrong.
pub(crate) fn parse(root: &Rd<'_>) -> Result<Web> {
    let Some(Value::Table(site)) = root.table.get("site") else { return Ok(Web::default()) };
    let site = Rd { table: site, label: "[site]".to_string() };
    let known: &Known = &WEB_KEYS;
    let Some(rd) = site.table_opt("web", known)? else { return Ok(Web::default()) };
    let php = match rd.table_opt("php", &PHP_KEYS)? {
        None => None,
        Some(php) => Some(Php { runs: runs_key(&php)?.unwrap_or(Runs::Server) }),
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
        return Err(rd.fail("sdt-toml-value", "pages", format!("{} rules are written in pages and the most is {MAX_PAGES}", rows.len())));
    }
    let mut pages: Vec<PageRule> = Vec::with_capacity(rows.len());
    let mut patterns: Vec<Pattern> = Vec::with_capacity(rows.len());
    let mut listed = 0usize;
    for (at, row) in rows.iter().enumerate() {
        let rule = parse_page(row)?;
        if let Some(first) = pages.iter().position(|before| before.pattern == rule.pattern) {
            return Err(row.fail("sdt-toml-value", "match", format!("{:?} is written twice (rule {} is the same): the first rule that matches counts, so this one is never read", rule.pattern, first + 1)));
        }
        if let Some(Pick::Paths(paths)) = &rule.pick {
            listed += paths.len();
            if listed > prerender_max {
                return Err(row.fail("sdt-toml-value", "paths", format!("{listed} pages are listed and prerender_max is {prerender_max}: raise prerender_max (at most {PRERENDER_MOST})")));
            }
            for path in paths {
                if let Some(first) = patterns.iter().position(|pattern| pattern.matches(path).is_some()) {
                    return Err(row.fail("sdt-toml-value", "paths", format!("{path:?} in paths belongs to rule {} ({:?}) already, and the first rule that matches counts: move rule {} up", first + 1, pages[first].pattern, at + 1)));
                }
            }
        }
        patterns.push(Pattern::parse(&rule.pattern).map_err(|why| row.fail("sdt-toml-value", "match", why))?);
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
        functions.push(function);
    }
    let line = match rd.table_opt("line", &LINE_KEYS)? {
        None => Line::default(),
        Some(line) => Line { tcp: parse_targets(&line, "tcp")?, udp: parse_targets(&line, "udp")?, mail: line.table_opt("mail", &MAIL_KEYS)?.map(|mail| parse_mail(&mail)).transpose()? },
    };
    Ok(Web { php, prerender, prerender_max, pages, functions, line })
}

/// What the keys of this file ask of the rest: rendered pages need an app, and PHP keys need a PHP site.
///
/// # Errors
///
/// `sdt-toml-kind` for the first key that does not go with the kind.
pub(crate) fn check(meta: &SiteMeta, root: &Rd<'_>) -> Result<()> {
    let web = &meta.web;
    let Some(Value::Table(site)) = root.table.get("site") else { return Ok(()) };
    let Some(Value::Table(table)) = site.get("web") else { return Ok(()) };
    let rd = Rd { table, label: "[site.web]".to_string() };
    let word = meta.site.kind.word();
    if meta.site.kind != Kind::Wasix {
        for key in ["php", "prerender", "prerender_max", "pages", "server_functions"] {
            if rd.has(key) {
                return Err(rd.fail("sdt-toml-kind", key, format!("{key} is for a site with an app on the server, and this one is {word}: remove it, or set kind = \"php\"")));
            }
        }
        return Ok(());
    }
    if web.php.is_some() {
        let tool = meta.run.as_ref().and_then(|run| if let Program::Package { tool, .. } = &run.program { Some(tool.as_str()) } else { None });
        if tool != Some("php") {
            return Err(rd.fail("sdt-toml-kind", "php", "kind = \"php\" runs PHP: run.runtime names the tool php (example: azproxy template init php)"));
        }
        return Ok(());
    }
    if let Some(at) = web.pages.iter().position(|rule| rule.runs.is_some()) {
        return Err(rd.fail("sdt-toml-kind", "pages", format!("rule {} of pages says where PHP runs, and this site is no PHP site: remove runs, or set kind = \"php\"", at + 1)));
    }
    if !web.functions.is_empty() {
        return Err(rd.fail("sdt-toml-kind", "server_functions", "server functions are PHP: set kind = \"php\""));
    }
    Ok(())
}

#[cfg(test)]
#[path = "sitemeta_web_test.rs"]
mod tests;
