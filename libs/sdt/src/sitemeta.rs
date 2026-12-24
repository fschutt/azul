//! `sdt.toml` as a model (design 2.3 and section 3, checks 3 to 8, 13 to 20 in their text-only parts). [`parse`] reads the text of the
//! file, refuses what is wrong with one sentence that names the table, the line and the fix, and returns [`SiteMeta`]. What needs the
//! files of the folder (the root holds an index, a target exists, a cache rule hits a file) is checked by the packager with this model.
//!
//! The author writes the part above the marker line. The packager adds [`MARKER`] and the tables `[build]`, `[sign]` and `[files]`
//! below it, and `sdt.sig` signs the whole text. [`Mode::Author`] refuses those three tables, [`Mode::Built`] needs them.

use crate::{
    access::{self, Access, ACCESS_KEYS},
    app::{self, Declared},
    error::{Result, SdtError},
    json::Json,
    limits::Limits,
    pattern::{expand, Pattern},
    proxy::valid_host,
    rd::{problem, Known, Rd},
    sitemeta_run::{self as run, AppCache, Health, LimitRule, Relay, Run, APP_CACHE_KEYS, HEALTH_KEYS, LIMIT_KEYS, RELAY_KEYS, RUN_KEYS},
    sitemeta_web::{self as web, Web},
    tomlite::{self, Table, Value},
    zip::Variant,
};

/// The line between what the author wrote and what the packager added.
pub const MARKER: &str = "# ---- written by azproxy package; sdt.sig signs this whole file ----";
/// The format number of the zip form.
pub const FORMAT: u64 = 2;
/// The most rules of `[[redirect]]` and `[[rewrite]]` together.
pub const MAX_RULES: usize = 1024;
/// The longest chain of redirects.
pub const MAX_REDIRECT_CHAIN: usize = 8;
/// One year in seconds: the longest `ttl`.
pub const YEAR_SECONDS: u64 = 365 * 86_400;

/// The headers `[[header]]` may set (design 2.3). Everything else is refused: the proxy computes it or the app sets it.
pub static HEADER_ALLOW: [&str; 17] = [
    "Cache-Control",
    "Content-Security-Policy",
    "Content-Security-Policy-Report-Only",
    "Permissions-Policy",
    "Referrer-Policy",
    "Cross-Origin-Opener-Policy",
    "Cross-Origin-Embedder-Policy",
    "Cross-Origin-Resource-Policy",
    "X-Robots-Tag",
    "X-Content-Type-Options",
    "X-Frame-Options",
    "Link",
    "Timing-Allow-Origin",
    "Access-Control-Allow-Origin",
    "Access-Control-Allow-Methods",
    "Access-Control-Allow-Headers",
    "Access-Control-Expose-Headers",
];

/// Whether the text is read as the author's file or as a built one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// The folder's `sdt.toml`: `[build]`, `[sign]` and `[files]` are refused.
    Author,
    /// The `sdt.toml` of a `.sdt` file: they are there.
    Built,
}

/// What a site is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Files only.
    Static,
    /// An app that the app runner executes under WASIX.
    Wasix,
    /// An app that runs in the visitor's browser.
    ClientRun,
}

impl Kind {
    /// The word in the file.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Kind::Static => "static",
            Kind::Wasix => "wasix",
            Kind::ClientRun => "client-run",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site {
    pub name: String,
    pub hosts: Vec<String>,
    pub kind: Kind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    /// The folder inside FOLDER that holds the site, without a leading or trailing slash; `.` for FOLDER itself.
    pub root: String,
    pub exclude: Vec<String>,
    /// The paths that look like secrets and go in on purpose.
    pub allow: Vec<String>,
    /// The browser check goes into the pages (`browser_check`, on unless it is `false`). Read from the folder's `sdt.toml` only: the packager
    /// takes the key out of the `.sdt`, where it is refused like any unknown key.
    pub browser_check: bool,
    /// The features of the check (`browser_baseline`, names of [`crate::browser_check::FEATURES`]); `None` is
    /// [`crate::browser_check::server_baseline`].
    pub browser_baseline: Option<Vec<String>>,
    /// The busy banner of the relay's queue goes into the pages (`busy_banner`, on unless it is `false`). Folder only, like
    /// `browser_check`.
    pub busy_banner: bool,
}

/// Where a static route reads its files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// The files of the version: the prefix is the beginning of their path.
    Tree,
    /// The files of this folder of the version stand below the prefix. What is not there is for the app.
    Folder(String),
    /// The files of a folder that stays across versions.
    Mount(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaticRoute {
    pub prefix: String,
    pub from: Source,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Routes {
    pub index: Vec<String>,
    pub not_found: String,
    pub error_403: Option<String>,
    pub error_500: Option<String>,
    pub error_503: Option<String>,
    pub deny: Vec<String>,
    /// Paths that only a visitor with a preview link reaches (the installer of an app before its first version is live); every other
    /// visitor gets 403, as for `deny`.
    pub preview_only: Vec<String>,
    pub statics: Vec<StaticRoute>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Redirect {
    pub from: String,
    pub to: String,
    pub status: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rewrite {
    pub from: String,
    pub to: String,
    pub only_if_missing: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeaderRule {
    pub pattern: String,
    pub set: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CacheRule {
    pub pattern: String,
    /// Seconds.
    pub ttl: u64,
    pub immutable: bool,
    pub revalidate: bool,
    pub stale_while_revalidate: Option<u64>,
    pub stale_if_error: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hashed {
    Detect,
    Off,
    Patterns(Vec<String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Optimize {
    pub variants: Vec<Variant>,
    pub hashed_names: Hashed,
    /// Pictures get smaller forms (`pictures`, on unless it is `false`). Read by the packager and not written into the text it signs.
    pub pictures: bool,
    /// Styles, scripts and SVG pictures lose comments and spaces (`texts`), as `pictures`.
    pub texts: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum First {
    Live,
    Staged,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deploy {
    pub percent: Option<u8>,
    pub preview: bool,
    pub first: First,
    pub go_back: GoBack,
}

/// When the proxy takes a new version back by itself, while a share of the visitors gets it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GoBack {
    pub on: bool,
    /// The requests that the new version must have answered before it is judged.
    pub requests: u64,
    /// For how many of 100 visitors more than the old version it may fail.
    pub percent: u8,
}

impl Default for GoBack {
    fn default() -> GoBack {
        GoBack { on: true, requests: 50, percent: 2 }
    }
}

/// The tables the packager writes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Generated {
    pub version: u64,
    pub built_at: u64,
    /// The end of the build, in seconds since 1970: the signed text says the file is not to be taken after it, and a version that
    /// is live shows as expired after it. `None` for a build that names no end.
    pub valid_until: Option<u64>,
    pub generator: String,
    /// 32 lower-case hexadecimal digits.
    pub site_id: String,
    pub suite: u8,
    /// 64 lower-case hexadecimal digits.
    pub publisher: String,
    /// Zip entry name and digest (`sha256-HEX`), in the order of the file.
    pub files: Vec<(String, String)>,
}

/// `sdt.toml`.
#[derive(Clone, Debug, PartialEq)]
pub struct SiteMeta {
    pub min_azproxy: Option<String>,
    pub site: Site,
    pub package: Package,
    /// The paths that only a visitor who has signed in gets; `None`: everybody sees the site.
    pub access: Option<Access>,
    pub routes: Routes,
    pub redirects: Vec<Redirect>,
    pub rewrites: Vec<Rewrite>,
    pub headers: Vec<HeaderRule>,
    pub caches: Vec<CacheRule>,
    pub limits: Vec<LimitRule>,
    pub optimize: Optimize,
    /// Extension (without the dot, lower case) and media type.
    pub types: Vec<(String, String)>,
    pub run: Option<Run>,
    pub health: Option<Health>,
    pub app_cache: Option<AppCache>,
    pub relay: Option<Relay>,
    pub deploy: Deploy,
    pub client: Option<Declared>,
    /// Where PHP runs, what is rendered, the server functions and the line (`[site.web]`).
    pub web: Web,
    pub generated: Option<Generated>,
}

/// What `parse` needs to know besides the text.
#[derive(Clone, Debug)]
pub struct Options {
    pub mode: Mode,
    /// The version of this program (`0.2.0`), for `min_azproxy`.
    pub program_version: String,
}

static ROOT_KEYS: [(&str, &str); 21] = [
    ("format", "format = 2"),
    ("min_azproxy", "min_azproxy = \"0.2.0\""),
    ("site", "[site]"),
    ("package", "[package]"),
    ("access", "[access]"),
    ("routes", "[routes]"),
    ("redirect", "[[redirect]]"),
    ("rewrite", "[[rewrite]]"),
    ("header", "[[header]]"),
    ("cache", "[[cache]]"),
    ("limit", "[[limit]]"),
    ("optimize", "[optimize]"),
    ("types", "[types]"),
    ("run", "[run]"),
    ("health", "[health]"),
    ("app_cache", "[app_cache]"),
    ("relay", "[relay]"),
    ("deploy", "[deploy]"),
    ("client", "[client.app]"),
    ("build", "[build] (written by azproxy package)"),
    ("sign", "[sign] (written by azproxy package)"),
];
static FILES_KEY: (&str, &str) = ("files", "[files] (written by azproxy package)");
static SITE_KEYS: [(&str, &str); 4] = [("name", "name = \"Example Docs\""), ("hosts", "hosts = [\"docs.example.org\"]"), ("kind", "kind = \"static\""), ("web", "[site.web] (written by azproxy package)")];
static PACKAGE_KEYS: [(&str, &str); 3] = [("root", "root = \"dist\""), ("exclude", "exclude = [\"*.map\"]"), ("allow", "allow = [\"/.env.example\"]")];
/// The keys of `[package]` in the folder's `sdt.toml`: [`PACKAGE_KEYS`] and the two of the browser check.
static PACKAGE_AUTHOR_KEYS: [(&str, &str); 6] = [
    ("root", "root = \"dist\""),
    ("exclude", "exclude = [\"*.map\"]"),
    ("allow", "allow = [\"/.env.example\"]"),
    ("browser_check", "browser_check = false"),
    ("browser_baseline", "browser_baseline = [\"es2020\", \"wasm\"]"),
    ("busy_banner", "busy_banner = false"),
];
static ROUTES_KEYS: [(&str, &str); 8] = [
    ("index", "index = [\"index.html\"]"),
    ("not_found", "not_found = \"/404.html\""),
    ("error_403", "error_403 = \"/403.html\""),
    ("error_500", "error_500 = \"/500.html\""),
    ("error_503", "error_503 = \"/503.html\""),
    ("deny", "deny = [\"/.git*\"]"),
    ("preview_only", "preview_only = [\"/wp-admin/install.php\"]"),
    ("static", "static = [{ prefix = \"/assets/\", from = \"tree\" }]"),
];
static STATIC_KEYS: [(&str, &str); 2] = [("prefix", "prefix = \"/assets/\""), ("from", "from = \"mount:uploads\"")];
static REDIRECT_KEYS: [(&str, &str); 3] = [("from", "from = \"/old/*\""), ("to", "to = \"/new/*\""), ("status", "status = 301")];
static REWRITE_KEYS: [(&str, &str); 3] = [("from", "from = \"/*\""), ("to", "to = \"/index.html\""), ("only_if_missing", "only_if_missing = true")];
static HEADER_KEYS: [(&str, &str); 2] = [("match", "match = \"/*\""), ("set", "set = { Referrer-Policy = \"same-origin\" }")];
static CACHE_KEYS: [(&str, &str); 6] = [
    ("match", "match = \"/assets/*\""),
    ("ttl", "ttl = \"1h\""),
    ("immutable", "immutable = true"),
    ("revalidate", "revalidate = true"),
    ("stale_while_revalidate", "stale_while_revalidate = \"1d\""),
    ("stale_if_error", "stale_if_error = \"1d\""),
];
static OPTIMIZE_KEYS: [(&str, &str); 4] = [("pictures", "pictures = false"), ("texts", "texts = false"), ("variants", "variants = [\"br\", \"gzip\"]"), ("hashed_names", "hashed_names = \"detect\"")];
/// The first azproxy that reads the keys `go_back...`.
const GO_BACK_SINCE: (u32, u32, u32) = (0, 3, 0);
static DEPLOY_KEYS: [(&str, &str); 6] = [("percent", "percent = 100"), ("preview", "preview = false"), ("first", "first = \"staged\""), ("go_back", "go_back = true"), ("go_back_requests", "go_back_requests = 50"), ("go_back_percent", "go_back_percent = 2")];
static CLIENT_KEYS: [(&str, &str); 3] = [("app", "[client.app]"), ("runtimes", "[[client.runtimes]]"), ("requires", "requires = [\"opfs\"]")];
static CLIENT_APP_KEYS: [(&str, &str); 4] = [("shell", "shell = \"/index.html\""), ("state", "state = { persist = \"opfs\", quota_mb = 100 }"), ("network", "network = \"none\""), ("kind", "kind = \"client-run\"")];
static CLIENT_STATE_KEYS: [(&str, &str); 2] = [("persist", "persist = \"opfs\""), ("quota_mb", "quota_mb = 100")];
static CLIENT_RUNTIME_KEYS: [(&str, &str); 4] = [("id", "id = \"engine\""), ("src", "src = \"/az/engine.wasm\""), ("load", "load = \"eager\""), ("requires", "requires = [\"wasm\"]")];
static BUILD_KEYS: [(&str, &str); 5] = [("version", "version = 3"), ("built_at", "built_at = 1797400000"), ("until", "until = 1799992000"), ("generator", "generator = \"azproxy 0.2.0\""), ("site_id", "site_id = \"<32 hex digits>\"")];
static SIGN_KEYS: [(&str, &str); 3] = [("file", "file = \"sdt.sig\""), ("suite", "suite = 3"), ("publisher", "publisher = \"<64 hex digits>\"")];

/// `30s`, `10m`, `1h`, `1d`, `1y` or `0`, in seconds.
#[must_use]
pub fn duration(text: &str) -> Option<u64> {
    if text == "0" {
        return Some(0);
    }
    let unit = text.chars().last()?;
    let factor = match unit {
        's' => 1,
        'm' => 60,
        'h' => 3600,
        'd' => 86_400,
        'y' => YEAR_SECONDS,
        _ => return None,
    };
    let digits = &text[..text.len() - 1];
    if digits.is_empty() || digits.len() > 9 || !digits.bytes().all(|b| b.is_ascii_digit()) || (digits.len() > 1 && digits.starts_with('0')) {
        return None;
    }
    digits.parse::<u64>().ok()?.checked_mul(factor).filter(|seconds| *seconds <= YEAR_SECONDS)
}

/// `5/s`, `60/min`, `600/h` with a count from 1 to 100,000.
#[must_use]
pub fn rate(text: &str) -> Option<run::Rate> {
    let (count, unit) = text.split_once('/')?;
    let per_seconds = match unit {
        "s" => 1,
        "min" => 60,
        "h" => 3600,
        _ => return None,
    };
    if count.is_empty() || count.len() > 6 || !count.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    count.parse::<u64>().ok().filter(|count| (1..=100_000).contains(count)).map(|count| run::Rate { count, per_seconds })
}

/// `0.2.0` as three numbers.
pub(crate) fn version_of(text: &str) -> Option<(u32, u32, u32)> {
    let mut parts = text.split('.').map(|part| if part.is_empty() || part.len() > 4 || !part.bytes().all(|b| b.is_ascii_digit()) { None } else { part.parse::<u32>().ok() });
    let (a, b, c) = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some((a, b, c))
}

fn path_text<'a>(rd: &Rd<'_>, key: &str, value: &'a str) -> Result<&'a str> {
    if !value.starts_with('/') || value.len() > 2048 || value.chars().any(|c| c.is_control()) {
        return Err(rd.fail("sdt-toml-value", key, format!("{key} = {value:?} is a path that starts with / (example: {key} = \"/404.html\")")));
    }
    Ok(value)
}

fn pattern_of(rd: &Rd<'_>, key: &str, text: &str) -> Result<Pattern> {
    Pattern::parse(text).map_err(|why| rd.fail("sdt-toml-value", key, why))
}

fn to_json(value: &Value) -> Json {
    match value {
        Value::Str(text) => Json::Str(text.clone()),
        Value::Int(number) => Json::Int(u64::try_from(*number).unwrap_or(0)),
        Value::Bool(flag) => Json::Bool(*flag),
        Value::Arr(items) => Json::Arr(items.iter().map(to_json).collect()),
        Value::Table(table) => Json::Obj(table.entries.iter().map(|entry| (entry.key.clone(), to_json(&entry.value))).collect()),
    }
}

fn parse_site(root: &Rd<'_>) -> Result<Site> {
    let rd = root.table_opt("site", &SITE_KEYS)?.ok_or_else(|| problem("sdt-toml-missing", "", 0, "the table [site] is missing (example: [site] with name, hosts and kind)"))?;
    let name = rd.str_req("name", "name = \"Example Docs\"")?;
    if name.is_empty() || name.len() > 256 || name.chars().any(char::is_control) {
        return Err(rd.fail("sdt-toml-value", "name", "name is 1 to 256 bytes of text without control characters"));
    }
    let hosts = rd.strs_opt("hosts", 8, 253)?.ok_or_else(|| rd.fail("sdt-toml-missing", "hosts", "hosts is missing (example: hosts = [\"docs.example.org\"])"))?;
    if hosts.is_empty() {
        return Err(rd.fail("sdt-toml-missing", "hosts", "hosts holds 1 to 8 host names (example: hosts = [\"docs.example.org\"])"));
    }
    for (at, host) in hosts.iter().enumerate() {
        if !valid_host(host) {
            let lower = host.to_ascii_lowercase();
            let hint = if valid_host(&lower) { format!("{host:?} is written {lower} (lower case)") } else { format!("{host:?} is no host name (lower-case letters, digits, - and . only; no scheme, port or path)") };
            return Err(rd.fail("sdt-toml-value", "hosts", hint));
        }
        if hosts[..at].contains(host) {
            return Err(rd.fail("sdt-toml-value", "hosts", format!("the host {host} is written twice")));
        }
    }
    let kind = match rd.str_req("kind", "kind = \"static\"")? {
        "static" => Kind::Static,
        "wasix" => Kind::Wasix,
        "client-run" => Kind::ClientRun,
        "handler" => return Err(rd.fail("sdt-toml-value", "kind", "kind = \"handler\" (one program per request) is reserved and not read yet: the kinds are static, wasix and client-run")),
        other => return Err(rd.fail("sdt-toml-value", "kind", format!("kind = {other:?} is none of static, wasix and client-run"))),
    };
    Ok(Site { name: name.to_string(), hosts, kind })
}

/// A folder written from another one, without the slash at its end: `dist/browser`, or `.` for that folder itself. `None` for a text that leads out of
/// it or is no folder.
fn folder_inside(text: &str) -> Option<&str> {
    let clean = text.trim_end_matches('/');
    let bad = clean.is_empty() || text.starts_with('/') || text.contains(['\\', '\0']) || clean.split('/').any(|part| part.is_empty() || part == ".." || (part == "." && clean != ".")) || text.chars().any(char::is_control);
    (!bad).then_some(clean)
}

fn parse_package(root: &Rd<'_>, mode: Mode) -> Result<Package> {
    let known: &Known = match mode {
        Mode::Author => &PACKAGE_AUTHOR_KEYS,
        Mode::Built => &PACKAGE_KEYS,
    };
    let Some(rd) = root.table_opt("package", known)? else {
        return Ok(Package { root: ".".to_string(), exclude: Vec::new(), allow: Vec::new(), browser_check: true, browser_baseline: None, busy_banner: true });
    };
    let folder = rd.str_opt("root")?.unwrap_or(".");
    let clean = folder_inside(folder).ok_or_else(|| rd.fail("sdt-toml-value", "root", format!("root = {folder:?} is a folder inside FOLDER, written without a leading / and without .. (example: root = \"dist\")")))?;
    let exclude = rd.strs_opt("exclude", 1024, 2048)?.unwrap_or_default();
    let allow = rd.strs_opt("allow", 256, 2048)?.unwrap_or_default();
    if let Some(path) = allow.iter().find(|path| !path.starts_with('/')) {
        return Err(rd.fail("sdt-toml-value", "allow", format!("{path:?} in allow is a path that starts with / (example: allow = [\"/.env.example\"])")));
    }
    let browser_check = rd.bool_opt("browser_check")?.unwrap_or(true);
    let browser_baseline = rd.strs_opt("browser_baseline", crate::browser_check::FEATURES.len(), 64)?;
    if let Some(name) = browser_baseline.iter().flatten().find(|name| crate::browser_check::feature(name).is_none()) {
        let names: Vec<&str> = crate::browser_check::FEATURES.iter().map(|feature| feature.name).collect();
        return Err(rd.fail("sdt-toml-value", "browser_baseline", format!("{name:?} in browser_baseline is none of {}", names.join(", "))));
    }
    let busy_banner = rd.bool_opt("busy_banner")?.unwrap_or(true);
    Ok(Package { root: clean.to_string(), exclude, allow, browser_check, browser_baseline, busy_banner })
}

/// Whether the folder `one` is `other` or lies in it.
fn is_inside(one: &str, other: &str) -> bool {
    one == other || one.strip_prefix(other).is_some_and(|rest| rest.starts_with('/'))
}

/// `folder:NAME` (a folder of the package) or `mount:NAME`.
fn source_of(text: &str) -> Option<Source> {
    if let Some(folder) = text.strip_prefix("folder:") {
        return folder_inside(folder).filter(|folder| *folder != "." && folder.len() <= 2048).map(|folder| Source::Folder(folder.to_string()));
    }
    text.strip_prefix("mount:").filter(|name| !name.is_empty() && name.len() <= 32).map(|name| Source::Mount(name.to_string()))
}

fn parse_routes(root: &Rd<'_>) -> Result<Routes> {
    let defaults = Routes { index: vec!["index.html".to_string()], not_found: "/404.html".to_string(), error_403: None, error_500: None, error_503: None, deny: Vec::new(), preview_only: Vec::new(), statics: Vec::new() };
    let Some(rd) = root.table_opt("routes", &ROUTES_KEYS)? else { return Ok(defaults) };
    let index = match rd.strs_opt("index", 8, 255)? {
        None => defaults.index,
        Some(names) => {
            if let Some(name) = names.iter().find(|name| name.contains(['/', '\\']) || *name == "." || *name == "..") {
                return Err(rd.fail("sdt-toml-value", "index", format!("the index name {name:?} is a plain file name (example: index = [\"index.html\"])")));
            }
            names
        }
    };
    let page = |key: &str| -> Result<Option<String>> {
        match rd.str_opt(key)? {
            None => Ok(None),
            Some(path) => path_text(&rd, key, path).map(|path| Some(path.to_string())),
        }
    };
    let not_found = page("not_found")?.unwrap_or(defaults.not_found);
    let deny = rd.strs_opt("deny", 256, 2048)?.unwrap_or_default();
    for pattern in &deny {
        pattern_of(&rd, "deny", pattern)?;
    }
    let preview_only = rd.strs_opt("preview_only", 64, 2048)?.unwrap_or_default();
    for pattern in &preview_only {
        pattern_of(&rd, "preview_only", pattern)?;
    }
    let mut statics = Vec::new();
    if let Some(value) = rd.table.get("static") {
        let Value::Arr(items) = value else { return Err(rd.fail("sdt-toml-type", "static", format!("static is {} and must be a list of prefixes", value.kind()))) };
        if items.len() > 64 {
            return Err(rd.fail("sdt-toml-value", "static", format!("static has {} entries and the most is 64", items.len())));
        }
        for (at, item) in items.iter().enumerate() {
            match item {
                Value::Str(text) => {
                    let pattern = pattern_of(&rd, "static", text)?;
                    let prefix = text.strip_suffix('*').filter(|_| pattern.has_star()).ok_or_else(|| rd.fail("sdt-toml-value", "static", format!("{text:?} in static is a prefix that ends in * (example: \"/assets/*\")")))?;
                    statics.push(StaticRoute { prefix: prefix.to_string(), from: Source::Tree });
                }
                Value::Table(table) => {
                    let row = Rd::new(table, format!("[routes] static {}", at + 1), &STATIC_KEYS)?;
                    let prefix = row.str_req("prefix", "prefix = \"/assets/\"")?;
                    if !prefix.starts_with('/') || !prefix.ends_with('/') || prefix.len() > 2048 || prefix.chars().any(char::is_control) {
                        return Err(row.fail("sdt-toml-value", "prefix", format!("prefix {prefix:?} starts and ends with / (example: prefix = \"/assets/\")")));
                    }
                    let from = match row.str_opt("from")? {
                        None | Some("tree") => Source::Tree,
                        Some(other) => source_of(other)
                            .ok_or_else(|| row.fail("sdt-toml-value", "from", format!("from = {other:?} is \"tree\", \"folder:NAME\" or \"mount:NAME\" (example: from = \"folder:public\")")))?,
                    };
                    statics.push(StaticRoute { prefix: prefix.to_string(), from });
                }
                other => return Err(rd.fail("sdt-toml-type", "static", format!("item {} of static is {} and must be a prefix or a table", at + 1, other.kind()))),
            }
        }
    }
    // A file has one address: a rule that closes it by the one would leave it open by the other.
    let folders: Vec<&str> = statics.iter().filter_map(|route| if let Source::Folder(folder) = &route.from { Some(folder.as_str()) } else { None }).collect();
    for (at, folder) in folders.iter().enumerate() {
        if let Some(other) = folders.iter().skip(at + 1).find(|other| is_inside(folder, other) || is_inside(other, folder)) {
            return Err(rd.fail("sdt-toml-value", "static", format!("folder:{folder} and folder:{other} in static share files, and a file has one address: name folders that lie beside each other")));
        }
    }
    Ok(Routes { index, not_found, error_403: page("error_403")?, error_500: page("error_500")?, error_503: page("error_503")?, deny, preview_only, statics })
}

fn parse_redirects(root: &Rd<'_>) -> Result<Vec<Redirect>> {
    let mut out = Vec::new();
    for rd in root.rows("redirect", &REDIRECT_KEYS)? {
        let from = rd.str_req("from", "from = \"/old/*\"")?;
        let to = rd.str_req("to", "to = \"/new/*\"")?;
        let pattern = pattern_of(&rd, "from", from)?;
        target_ok(&rd, &pattern, to, true)?;
        let status = match rd.int_opt("status", 300, 399)? {
            None => 301,
            Some(status) if [301, 302, 303, 307, 308].contains(&status) => u16::try_from(status).unwrap_or(301),
            Some(status) => return Err(rd.fail("sdt-toml-value", "status", format!("status = {status} is one of 301, 302, 303, 307, 308"))),
        };
        out.push(Redirect { from: from.to_string(), to: to.to_string(), status });
    }
    Ok(out)
}

/// The target of a rule: a path, or for a redirect a web address; a star or a `:name` in it needs the same in `from`.
fn target_ok(rd: &Rd<'_>, from: &Pattern, to: &str, web_ok: bool) -> Result<()> {
    let web = web_ok && (to.starts_with("https://") || to.starts_with("http://"));
    if to.is_empty() || to.len() > 2048 || to.chars().any(|c| c.is_control() || c == ' ') || (!web && !to.starts_with('/')) {
        return Err(rd.fail("sdt-toml-value", "to", format!("to = {to:?} is a path that starts with /{} (example: to = \"/new/*\")", if web_ok { " or a web address that starts with https://" } else { "" })));
    }
    if to.contains('*') && !from.has_star() {
        return Err(rd.fail("sdt-toml-value", "to", format!("to = {to:?} has a star and from has none: the star takes the text of the star in from")));
    }
    let mut rest = to;
    while let Some(at) = rest.find(':') {
        let tail = &rest[at + 1..];
        let len = tail.bytes().take_while(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_').count();
        let name = &tail[..len];
        if len > 0 && !web && !from.param_names().contains(&name) {
            return Err(rd.fail("sdt-toml-value", "to", format!("to = {to:?} has :{name} and from has no segment :{name}")));
        }
        rest = tail;
    }
    Ok(())
}

fn parse_rewrites(root: &Rd<'_>) -> Result<Vec<Rewrite>> {
    let mut out = Vec::new();
    for rd in root.rows("rewrite", &REWRITE_KEYS)? {
        let from = rd.str_req("from", "from = \"/*\"")?;
        let to = rd.str_req("to", "to = \"/index.html\"")?;
        let pattern = pattern_of(&rd, "from", from)?;
        target_ok(&rd, &pattern, to, false)?;
        out.push(Rewrite { from: from.to_string(), to: to.to_string(), only_if_missing: rd.bool_opt("only_if_missing")?.unwrap_or(true) });
    }
    Ok(out)
}

fn parse_headers(root: &Rd<'_>) -> Result<Vec<HeaderRule>> {
    let mut out = Vec::new();
    for rd in root.rows("header", &HEADER_KEYS)? {
        let pattern = rd.str_req("match", "match = \"/*\"")?;
        pattern_of(&rd, "match", pattern)?;
        let Some(Value::Table(set)) = rd.table.get("set") else { return Err(rd.fail("sdt-toml-missing", "match", "set is missing (example: set = { Referrer-Policy = \"same-origin\" })")) };
        let mut pairs: Vec<(String, String)> = Vec::new();
        for entry in &set.entries {
            let Value::Str(value) = &entry.value else { return Err(problem("sdt-toml-type", &rd.label, entry.line, format!("the value of {} is {} and must be text in quotes", entry.key, entry.value.kind()))) };
            let Some(name) = HEADER_ALLOW.iter().find(|name| name.eq_ignore_ascii_case(&entry.key)) else {
                let why = if entry.key.eq_ignore_ascii_case("set-cookie") { "Set-Cookie is set by the app, not by sdt.toml".to_string() } else { format!("{} is computed by the proxy or set by the app, not by sdt.toml", entry.key) };
                return Err(problem("sdt-toml-value", &rd.label, entry.line, format!("{why}: the headers you can set are {}", HEADER_ALLOW.join(", "))));
            };
            if value.len() > 4096 || value.chars().any(|c| c.is_control() || !c.is_ascii()) {
                return Err(problem("sdt-toml-value", &rd.label, entry.line, format!("the value of {name} is ASCII text of at most 4096 bytes without line breaks")));
            }
            if pairs.iter().any(|(have, _)| have == name) {
                return Err(problem("sdt-toml-value", &rd.label, entry.line, format!("{name} is set twice")));
            }
            pairs.push(((*name).to_string(), value.clone()));
        }
        if pairs.is_empty() {
            return Err(rd.fail("sdt-toml-missing", "set", "set holds no header (example: set = { Referrer-Policy = \"same-origin\" })"));
        }
        out.push(HeaderRule { pattern: pattern.to_string(), set: pairs });
    }
    Ok(out)
}

fn parse_caches(root: &Rd<'_>) -> Result<Vec<CacheRule>> {
    let mut out = Vec::new();
    for rd in root.rows("cache", &CACHE_KEYS)? {
        let pattern = rd.str_req("match", "match = \"/assets/*\"")?;
        pattern_of(&rd, "match", pattern)?;
        let time = |key: &str| -> Result<Option<u64>> {
            match rd.str_opt(key)? {
                None => Ok(None),
                Some(text) => duration(text).map(Some).ok_or_else(|| rd.fail("sdt-toml-value", key, format!("{key} = {text:?} is a time of the form 30s, 10m, 1h, 1d or 1y, at most 1y (example: {key} = \"1h\")"))),
            }
        };
        let ttl = time("ttl")?.ok_or_else(|| rd.fail("sdt-toml-missing", "match", "ttl is missing (example: ttl = \"1h\")"))?;
        let immutable = rd.bool_opt("immutable")?.unwrap_or(false);
        let revalidate = rd.bool_opt("revalidate")?.unwrap_or(false);
        if immutable && revalidate {
            return Err(rd.fail("sdt-toml-value", "immutable", "immutable and revalidate are both true: a file that never changes needs no revalidation"));
        }
        out.push(CacheRule { pattern: pattern.to_string(), ttl, immutable, revalidate, stale_while_revalidate: time("stale_while_revalidate")?, stale_if_error: time("stale_if_error")? });
    }
    Ok(out)
}

fn parse_optimize(root: &Rd<'_>) -> Result<Optimize> {
    let Some(rd) = root.table_opt("optimize", &OPTIMIZE_KEYS)? else { return Ok(Optimize { variants: vec![Variant::Br, Variant::Gzip], hashed_names: Hashed::Detect, pictures: true, texts: true }) };
    let mut variants = Vec::new();
    // Each file gets its copies unless the site says otherwise: `variants = []` makes none.
    for word in rd.strs_opt("variants", 3, 8)?.unwrap_or_else(|| vec!["br".to_string(), "gzip".to_string()]) {
        let variant = Variant::from_dir(&word).ok_or_else(|| rd.fail("sdt-toml-value", "variants", format!("the variant {word:?} is br, gzip or zstd")))?;
        if variants.contains(&variant) {
            return Err(rd.fail("sdt-toml-value", "variants", format!("the variant {word} is listed twice")));
        }
        variants.push(variant);
    }
    let hashed_names = match rd.table.get("hashed_names") {
        None => Hashed::Detect,
        Some(Value::Str(word)) if word == "detect" => Hashed::Detect,
        Some(Value::Str(word)) if word == "off" => Hashed::Off,
        Some(Value::Arr(_)) => {
            let patterns = rd.strs_opt("hashed_names", 64, 2048)?.unwrap_or_default();
            for pattern in &patterns {
                pattern_of(&rd, "hashed_names", pattern)?;
            }
            Hashed::Patterns(patterns)
        }
        Some(_) => return Err(rd.fail("sdt-toml-value", "hashed_names", "hashed_names is \"detect\", \"off\" or a list of patterns (example: hashed_names = [\"/static/*\"])")),
    };
    let pictures = rd.bool_opt("pictures")?.unwrap_or(true);
    let texts = rd.bool_opt("texts")?.unwrap_or(true);
    Ok(Optimize { variants, hashed_names, pictures, texts })
}

fn parse_types(root: &Rd<'_>) -> Result<Vec<(String, String)>> {
    let Some(value) = root.table.get("types") else { return Ok(Vec::new()) };
    let Value::Table(table) = value else { return Err(root.fail("sdt-toml-type", "types", format!("types is {} and must be a table ([types])", value.kind()))) };
    if table.entries.len() > 256 {
        return Err(problem("sdt-toml-value", "[types]", table.line, format!("{} types are written and the most is 256", table.entries.len())));
    }
    let mut out: Vec<(String, String)> = Vec::new();
    for entry in &table.entries {
        let extension = entry.key.trim_start_matches('.').to_ascii_lowercase();
        if extension.is_empty() || extension.len() > 32 || !extension.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
            return Err(problem("sdt-toml-value", "[types]", entry.line, format!("the extension {:?} is 1 to 32 letters, digits, - or _ (example: webmanifest = \"application/manifest+json\")", entry.key)));
        }
        let Value::Str(media) = &entry.value else { return Err(problem("sdt-toml-type", "[types]", entry.line, format!("the type of {} is {} and must be text in quotes", entry.key, entry.value.kind()))) };
        if media.len() > 256 || !media.contains('/') || !media.bytes().all(|b| (0x20..0x7f).contains(&b)) || media.contains(['\r', '\n']) {
            return Err(problem("sdt-toml-value", "[types]", entry.line, format!("{media:?} is no media type (example: \"application/manifest+json\")")));
        }
        if out.iter().any(|(have, _)| *have == extension) {
            return Err(problem("sdt-toml-value", "[types]", entry.line, format!("the extension {extension} is written twice")));
        }
        out.push((extension, media.clone()));
    }
    Ok(out)
}

fn parse_deploy(root: &Rd<'_>) -> Result<Deploy> {
    let Some(rd) = root.table_opt("deploy", &DEPLOY_KEYS)? else { return Ok(Deploy { percent: None, preview: false, first: First::Live, go_back: GoBack::default() }) };
    let first = match rd.str_opt("first")? {
        None | Some("live") => First::Live,
        Some("staged") => First::Staged,
        Some(other) => return Err(rd.fail("sdt-toml-value", "first", format!("first = {other:?} is live or staged"))),
    };
    let usual = GoBack::default();
    let go_back = GoBack {
        on: rd.bool_opt("go_back")?.unwrap_or(usual.on),
        requests: rd.int_opt("go_back_requests", 10, 1_000_000)?.unwrap_or(usual.requests),
        percent: rd.int_opt("go_back_percent", 0, 100)?.and_then(|percent| u8::try_from(percent).ok()).unwrap_or(usual.percent),
    };
    Ok(Deploy { percent: rd.int_opt("percent", 0, 100)?.map(|percent| u8::try_from(percent).unwrap_or(100)), preview: rd.bool_opt("preview")?.unwrap_or(false), first, go_back })
}

fn parse_client(root: &Rd<'_>) -> Result<Option<Declared>> {
    let Some(rd) = root.table_opt("client", &CLIENT_KEYS)? else { return Ok(None) };
    let app_rd = rd.table_opt("app", &CLIENT_APP_KEYS)?;
    if let Some(app_rd) = &app_rd {
        app_rd.table_opt("state", &CLIENT_STATE_KEYS)?;
    }
    rd.rows("runtimes", &CLIENT_RUNTIME_KEYS)?;
    let app = match (&app_rd, rd.table.get("app")) {
        (Some(app_rd), Some(value)) => Some(app::parse_app(&to_json(value)).map_err(|why| app_rd.fail("sdt-toml-value", "shell", why))?),
        _ => None,
    };
    let runtimes = match rd.table.get("runtimes") {
        None => Vec::new(),
        Some(value) => app::parse_runtimes(&to_json(value), false).map_err(|why| problem("sdt-toml-value", "[[client.runtimes]]", rd.line("runtimes"), why))?,
    };
    let requires = match rd.table.get("requires") {
        None => Vec::new(),
        Some(value) => app::parse_words(&to_json(value), "requires", &app::REQUIRES).map_err(|why| rd.fail("sdt-toml-value", "requires", why))?,
    };
    let declared = Declared { app, runtimes, requires };
    app::check_words(&declared).map_err(|why| rd.fail("sdt-toml-value", "requires", why))?;
    Ok(Some(declared))
}

fn hex_of(rd: &Rd<'_>, key: &str, text: &str, digits: usize) -> Result<String> {
    if text.len() != digits || !text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return Err(rd.fail("sdt-toml-value", key, format!("{key} is {digits} lower-case hexadecimal digits")));
    }
    Ok(text.to_string())
}

fn parse_generated(root: &Rd<'_>, files: &Table, marker_line: u32) -> Result<Generated> {
    let build = root.table_opt("build", &BUILD_KEYS)?.ok_or_else(|| problem("sdt-toml-missing", "", 0, "the table [build] is missing: a .sdt file has the tables written by azproxy package"))?;
    let sign = root.table_opt("sign", &SIGN_KEYS)?.ok_or_else(|| problem("sdt-toml-missing", "", 0, "the table [sign] is missing: a .sdt file has the tables written by azproxy package"))?;
    for rd in [&build, &sign] {
        if rd.table.line <= marker_line {
            return Err(rd.fail("sdt-toml-table", "version", format!("{} lies above the marker line: the tables below it are written by azproxy package", rd.label)));
        }
    }
    let version = build.int_opt("version", 1, 9_007_199_254_740_991)?.ok_or_else(|| build.fail("sdt-toml-missing", "version", "version is missing"))?;
    let built_at = build.int_opt("built_at", 0, 9_007_199_254_740_991)?.ok_or_else(|| build.fail("sdt-toml-missing", "built_at", "built_at is missing"))?;
    let valid_until = build.int_opt("until", 1, 9_007_199_254_740_991)?;
    if valid_until.is_some_and(|end| end <= built_at) {
        return Err(build.fail("sdt-toml-value", "until", "until is a time after built_at"));
    }
    let generator = build.str_req("generator", "generator = \"azproxy 0.2.0\"")?;
    if generator.len() > 128 || !generator.bytes().all(|b| (0x20..0x7f).contains(&b)) {
        return Err(build.fail("sdt-toml-value", "generator", "generator is ASCII text of at most 128 bytes"));
    }
    let site_id = hex_of(&build, "site_id", build.str_req("site_id", "site_id = \"<32 hex digits>\"")?, 32)?;
    if sign.str_req("file", "file = \"sdt.sig\"")? != crate::zip::SIG_ENTRY {
        return Err(sign.fail("sdt-toml-value", "file", "file is \"sdt.sig\""));
    }
    let suite = u8::try_from(sign.int_opt("suite", 1, 255)?.ok_or_else(|| sign.fail("sdt-toml-missing", "suite", "suite is missing"))?).unwrap_or(0);
    let publisher = hex_of(&sign, "publisher", sign.str_req("publisher", "publisher = \"<64 hex digits>\"")?, 64)?;
    let mut rows = Vec::with_capacity(files.entries.len());
    for entry in &files.entries {
        let Value::Str(digest) = &entry.value else { return Err(problem("sdt-toml-type", "[files]", entry.line, format!("the digest of {} is {} and must be text", entry.key, entry.value.kind()))) };
        let valid = digest.strip_prefix("sha256-").is_some_and(|hex| hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
        if !valid {
            return Err(problem("sdt-toml-value", "[files]", entry.line, format!("the digest of {} is written sha256- and 64 lower-case hexadecimal digits", entry.key)));
        }
        rows.push((entry.key.clone(), digest.clone()));
    }
    Ok(Generated { version, built_at, valid_until, generator: generator.to_string(), site_id, suite, publisher, files: rows })
}

/// A redirect that sends visitors in a circle, or on a way that is too long.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BadChain {
    /// The place of the redirect in the list, from 0.
    pub at: usize,
    pub why: String,
}

/// Chains of redirects: a loop, or more than [`MAX_REDIRECT_CHAIN`] steps, is refused.
fn check_redirect_chains(redirects: &[Redirect]) -> Result<()> {
    follow_redirects(redirects).map_err(|chain| problem("sdt-toml-route", &format!("[[redirect]] {}", chain.at + 1), 0, chain.why))
}

/// Follows each redirect from a path it matches (the star and every `:name` taken as `x`).
///
/// # Errors
///
/// The first redirect from which the way does not end.
pub fn follow_redirects(redirects: &[Redirect]) -> std::result::Result<(), BadChain> {
    let rules: Vec<(Pattern, &Redirect)> = redirects.iter().filter_map(|redirect| Pattern::parse(&redirect.from).ok().map(|pattern| (pattern, redirect))).collect();
    for (at, (pattern, _)) in rules.iter().enumerate() {
        let mut path = probe(pattern);
        let mut seen = vec![path.clone()];
        for step in 0..=MAX_REDIRECT_CHAIN {
            let Some((rule_pattern, rule)) = rules.iter().find(|(candidate, _)| candidate.matches(&path).is_some()) else { break };
            let Some(captures) = rule_pattern.matches(&path) else { break };
            let next = expand(&rule.to, &captures);
            if !next.starts_with('/') {
                break;
            }
            if seen.contains(&next) {
                return Err(BadChain { at, why: format!("{path} and {next} send visitors to each other (a loop of {}): change one target", seen.len()) });
            }
            if step == MAX_REDIRECT_CHAIN {
                return Err(BadChain { at, why: format!("{} redirects follow each other from {}, and the most is {MAX_REDIRECT_CHAIN}: point the first one at the last target", step + 1, seen[0]) });
            }
            seen.push(next.clone());
            path = next;
        }
    }
    Ok(())
}

/// A path that the pattern matches: the star and every `:name` taken as `x`.
fn probe(pattern: &Pattern) -> String {
    let text = pattern.text();
    if let Some(suffix) = text.strip_prefix('*') {
        return format!("/x{suffix}");
    }
    let captures = crate::pattern::Captures { star: Some("x".to_string()), params: pattern.param_names().into_iter().map(|name| (name.to_string(), "x".to_string())).collect() };
    expand(text, &captures)
}

/// Reads the text of an `sdt.toml`.
///
/// # Errors
///
/// `sdt-toml-syntax` for text that is no TOML of the subset, `sdt-too-large` (meta-bytes) for a text over the cap, and `sdt-toml-*` for
/// the first value that is wrong, each with the table, the line and the fix.
pub fn parse(text: &str, options: &Options, limits: &Limits) -> Result<SiteMeta> {
    if text.len() > limits.meta_bytes {
        return Err(SdtError::cap(
            "meta-bytes",
            format!("sdt.toml is {} and the digest list of a site is that large", crate::limits::bytes_text(text.len() as u64)),
            crate::limits::raise_text(limits.meta_bytes as u64, text.len() as u64, Limits::hard().meta_bytes as u64, true),
            "",
        ));
    }
    let table = tomlite::parse(text).map_err(|error| SdtError::input("sdt-toml-syntax", format!("sdt.toml line {}: {}", error.line, error.what)))?;
    let marker_line = u32::try_from(text.lines().position(|line| line == MARKER).map_or(0, |at| at + 1)).unwrap_or(0);
    from_table(&table, marker_line, options)
}

/// Checks the tree of a site file and makes the model of it. The tree comes from an `sdt.toml` or, through [`crate::sitefile`], from an
/// `azproxy.json`. `marker_line` is the line of [`MARKER`], 0 when there is none.
///
/// # Errors
///
/// `sdt-toml-*` for the first value that is wrong.
pub(crate) fn from_table(table: &Table, marker_line: u32, options: &Options) -> Result<SiteMeta> {
    let mut keys: Vec<(&str, &str)> = ROOT_KEYS.to_vec();
    keys.push(FILES_KEY);
    // Before the names of the tables are looked at: a file for a newer program may have one this program does not know, and "update" is
    // the sentence that helps then.
    if let Some(entry) = table.entry("min_azproxy") {
        let wanted = match &entry.value {
            Value::Str(text) => version_of(text).map(|version| (text, version)),
            _ => None,
        };
        if let Some((text, _)) = wanted.filter(|(_, version)| *version > version_of(&options.program_version).unwrap_or((0, 0, 0))) {
            return Err(problem("sdt-toml-version", "", entry.line, format!("min_azproxy = {text:?} asks for a newer azproxy than {}: azproxy update", options.program_version)));
        }
    }
    let root = Rd::new(table, "", &keys)?;
    match options.mode {
        Mode::Author => {
            for key in ["build", "sign", "files"] {
                if let Some(entry) = table.entry(key) {
                    return Err(problem("sdt-toml-table", "", entry.line, format!("[{key}] is written by azproxy package: remove it")));
                }
            }
        }
        Mode::Built => {
            if marker_line == 0 {
                return Err(problem("sdt-toml-table", "", 0, "the marker line that starts the tables of azproxy package is missing"));
            }
        }
    }
    match root.int_opt("format", 0, u64::MAX)? {
        Some(FORMAT) => {}
        Some(other) => return Err(root.fail("sdt-toml-version", "format", format!("format = {other} is not read: this program reads format {FORMAT}"))),
        None => return Err(problem("sdt-toml-missing", "", 0, format!("format is missing (write format = {FORMAT} first)"))),
    }
    let min_azproxy = match root.str_opt("min_azproxy")? {
        None => None,
        Some(wanted) => {
            let want = version_of(wanted).ok_or_else(|| root.fail("sdt-toml-value", "min_azproxy", format!("min_azproxy = {wanted:?} is a version of the form 0.2.0")))?;
            let have = version_of(&options.program_version).unwrap_or((0, 0, 0));
            if want > have {
                return Err(root.fail("sdt-toml-version", "min_azproxy", format!("min_azproxy = {wanted:?} asks for a newer azproxy than {}: azproxy update", options.program_version)));
            }
            Some(wanted.to_string())
        }
    };
    let site = parse_site(&root)?;
    let package = parse_package(&root, options.mode)?;
    let access = root.table_opt("access", &ACCESS_KEYS)?.map(|rd| access::parse(&rd)).transpose()?;
    let routes = parse_routes(&root)?;
    let redirects = parse_redirects(&root)?;
    let rewrites = parse_rewrites(&root)?;
    if redirects.len() + rewrites.len() > MAX_RULES {
        return Err(root.fail("sdt-toml-value", "redirect", format!("{} redirects and rewrites are written and the most is {MAX_RULES}", redirects.len() + rewrites.len())));
    }
    check_redirect_chains(&redirects)?;
    let headers = parse_headers(&root)?;
    let caches = parse_caches(&root)?;
    let mut limit_rules = Vec::new();
    for row in root.rows("limit", &LIMIT_KEYS)? {
        limit_rules.push(run::parse_limit(&row)?);
    }
    if limit_rules.len() > 64 {
        return Err(root.fail("sdt-toml-value", "limit", format!("{} limit rows are written and the most is 64", limit_rules.len())));
    }
    let optimize = parse_optimize(&root)?;
    let types = parse_types(&root)?;
    let run_table = root.table_opt("run", &RUN_KEYS)?;
    let run = run_table.as_ref().map(run::parse_run).transpose()?;
    let health = root.table_opt("health", &HEALTH_KEYS)?.map(|rd| run::parse_health(&rd)).transpose()?;
    let app_cache = root.table_opt("app_cache", &APP_CACHE_KEYS)?.map(|rd| run::parse_app_cache(&rd)).transpose()?;
    run::check_cookies(&root, run.as_ref(), app_cache.as_ref())?;
    let relay = root.table_opt("relay", &RELAY_KEYS)?.map(|rd| run::parse_relay(&rd)).transpose()?;
    let deploy = parse_deploy(&root)?;
    // A proxy of before refuses a key it does not know, so the file has to say which one it is for.
    if options.mode == Mode::Author && min_azproxy.as_deref().and_then(version_of).unwrap_or((0, 0, 0)) < GO_BACK_SINCE {
        let used = table.get("deploy").and_then(|value| if let Value::Table(deploy) = value { deploy.entries.iter().find(|entry| entry.key.starts_with("go_back")) } else { None });
        if let Some(entry) = used {
            return Err(problem("sdt-toml-version", "[deploy]", entry.line, format!("{} needs min_azproxy = \"0.3.0\" at the top of the file, and that version on the servers: azproxy update", entry.key)));
        }
    }
    let client = parse_client(&root)?;
    let generated = match (options.mode, table.get("files")) {
        (Mode::Built, Some(Value::Table(files))) => Some(parse_generated(&root, files, marker_line)?),
        (Mode::Built, _) => return Err(problem("sdt-toml-missing", "", 0, "the table [files] is missing: a .sdt file lists the digest of every entry")),
        (Mode::Author, _) => None,
    };
    let web = web::parse(&root)?;
    let meta = SiteMeta { min_azproxy, site, package, access, routes, redirects, rewrites, headers, caches, limits: limit_rules, optimize, types, run, health, app_cache, relay, deploy, client, web, generated };
    check_kind(&meta, &root)?;
    web::check(&meta, &root)?;
    Ok(meta)
}

/// The tables of the kind are there, and no table of another kind is.
fn check_kind(meta: &SiteMeta, root: &Rd<'_>) -> Result<()> {
    let kind = meta.site.kind;
    let word = kind.word();
    let refuse = |key: &str, because: &str| root.fail("sdt-toml-kind", key, format!("kind = \"{word}\" has no [{key}] table: {because}"));
    match kind {
        Kind::Wasix => {
            if meta.run.is_none() {
                return Err(problem("sdt-toml-kind", "[site]", root.line("site"), "kind = \"wasix\" needs a [run] table with a command (example: template init wordpress)"));
            }
            if meta.client.is_some() {
                return Err(refuse("client", "remove it, or set kind = \"client-run\""));
            }
        }
        Kind::Static | Kind::ClientRun => {
            if meta.run.is_some() {
                return Err(refuse("run", "remove it, or set kind = \"wasix\""));
            }
            if meta.app_cache.is_some() {
                return Err(refuse("app_cache", "the cache of app answers is for kind = \"wasix\""));
            }
            if meta.limits.iter().any(|rule| rule.app_only) {
                return Err(root.fail("sdt-toml-kind", "limit", format!("kind = \"{word}\" has no app: scope = \"app\" is for kind = \"wasix\"")));
            }
            if meta.routes.statics.iter().any(|route| route.from != Source::Tree) {
                return Err(root.fail("sdt-toml-kind", "routes", format!("kind = \"{word}\" has no app beside its files: from = \"folder:NAME\" and from = \"mount:NAME\" are for kind = \"wasix\"; a {word} site names its folder in [package] root")));
            }
            if !meta.routes.deny.is_empty() || !meta.routes.preview_only.is_empty() {
                let key = if meta.routes.deny.is_empty() { "preview_only" } else { "deny" };
                return Err(root.fail("sdt-toml-kind", "routes", format!("{key} is for kind = \"wasix\"; a {word} site lists what to leave out in [package] exclude")));
            }
            if kind == Kind::Static && meta.client.is_some() {
                return Err(refuse("client", "remove it, or set kind = \"client-run\""));
            }
            if kind == Kind::Static && meta.relay.is_some() {
                return Err(refuse("relay", "a static site has no database relay"));
            }
        }
    }
    if kind == Kind::ClientRun && meta.client.as_ref().and_then(|client| client.app.as_ref()).is_none() {
        return Err(problem("sdt-toml-kind", "[site]", root.line("site"), "kind = \"client-run\" needs a [client.app] table with a shell (example: template init az-app)"));
    }
    if let Some(run) = &meta.run {
        for route in &meta.routes.statics {
            if let Source::Mount(name) = &route.from {
                let known = run.mounts.iter().any(|mount| matches!(&mount.source, run::MountSource::Persist { name: have, .. } if have == name));
                if !known {
                    return Err(root.fail("sdt-toml-route", "routes", format!("the static prefix {} reads mount:{name}, and [[run.mount]] has no persist = \"{name}\"", route.prefix)));
                }
            }
        }
        let has_tree = run.mounts.iter().any(|mount| mount.source == run::MountSource::Tree);
        if !has_tree && meta.routes.statics.iter().any(|route| route.from == Source::Tree) {
            return Err(root.fail("sdt-toml-route", "routes", "a static prefix reads the tree and [[run.mount]] has no from = \"tree\""));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "sitemeta_test.rs"]
mod tests;
