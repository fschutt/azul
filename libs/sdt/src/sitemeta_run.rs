//! The tables of a `wasix` site in `sdt.toml` (design 2.3 and the WordPress design of 2026-12-17, section 1): `[run]` with its
//! limits, mounts and jobs, `[health]`, `[app_cache]` and the `[[limit]]` rows. The packager checks the text of them today so that a
//! folder can be validated; the app runner that executes them is built later, and `deploy` of such a file is refused until it exists.

use std::collections::HashSet;

use crate::{
    error::Result,
    rd::{problem, Rd},
    sitemeta::{duration, rate},
    sitemeta_web::{parse_reach, Reach, Scheme},
    tomlite::Value,
};

/// What `[run]` starts: a package of the tools store by digest, or a program inside the tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Program {
    Package { tool: String, version: String, sha256: String },
    Module(String),
}

/// What a program needs of the engine besides WASIX.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Needs {
    Nothing,
    /// The N-API of the engine: JavaScript runs in the V8 of the engine, outside of the sandbox of WebAssembly.
    Napi,
}

impl Program {
    /// What the program needs of the engine: of the tools of the store only `node` needs its N-API. `node-quickjs` brings its own JavaScript.
    pub fn needs(&self) -> Needs {
        match self {
            Program::Package { tool, .. } if tool == "node" => Needs::Napi,
            Program::Package { .. } | Program::Module(_) => Needs::Nothing,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Port {
    Auto,
    Fixed(u16),
}

/// What a mount of `[run]` holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MountSource {
    /// The files of the version, read only.
    Tree,
    /// A folder on the proxy that keeps its files across versions. With `everywhere` every server of the network has its files: what the app writes
    /// on one goes to the others.
    Persist { name: String, quota_mb: u64, exclusive: bool, preview: PreviewMode, version_scope: bool, everywhere: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewMode {
    /// The preview works on a copy of the live folder.
    Copy,
    /// The preview has an empty folder of its own, and the static routes show what is in the live one behind it.
    ReadOnly,
    /// The preview has an empty folder.
    Empty,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mount {
    pub guest: String,
    pub source: MountSource,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum When {
    Every(u64),
    AfterStart,
    BeforeSwitch,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub name: String,
    pub command: Vec<String>,
    pub when: When,
    pub timeout_seconds: u64,
}

/// The step that sets a new site up, before its first visitor: tables, the first admin. The app runner asks it before each start of the app
/// whether the site is set up, and starts nothing as long as it is not, so nobody finds an installer. The values and secrets of the owner
/// come once, on the standard input of the command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setup {
    pub command: Vec<String>,
    pub timeout_seconds: u64,
    /// The names of the values that it takes.
    pub values: Vec<String>,
    /// The names of the secrets that it takes. They are none of `[run] secrets`: no server keeps them.
    pub secrets: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunLimits {
    /// The memory of one process of the app.
    pub memory_mb: u64,
    /// The memory of all processes of the app together; without it only the share of the server for all apps counts.
    pub site_memory_mb: Option<u64>,
    pub request_seconds: u64,
    pub body_mb: u64,
    pub concurrency: u64,
    pub queue: u64,
    pub queue_seconds: u64,
    pub start_seconds: u64,
    pub drain_seconds: u64,
}

impl Default for RunLimits {
    fn default() -> RunLimits {
        RunLimits { memory_mb: 512, site_memory_mb: None, request_seconds: 60, body_mb: 64, concurrency: 1, queue: 32, queue_seconds: 10, start_seconds: 60, drain_seconds: 30 }
    }
}

/// How many processes of one version may work at the same moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Processes {
    One,
    /// Two of them write to no file that both have, so nothing is lost: the app keeps its data in its database. The runner still looks whether the
    /// database is behind the proxy and whether each process finds the sessions of the others.
    Several,
}

/// What the cookies of the app say of who sends them. A cookie that is in neither list, and that no counting script sets, may be a sign-in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cookies {
    /// The ones that say who is signed in. A request that has one of them is known by these alone, whatever else changes.
    pub person: Vec<String>,
    /// The ones that may change a page and do not say who somebody is: a cart, a language.
    pub visitor: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub program: Program,
    pub command: Vec<String>,
    pub port: Port,
    pub workdir: String,
    pub overlap: bool,
    /// The proxy asks the database ahead for a person who is signed in.
    pub ask_ahead: bool,
    pub cookies: Cookies,
    pub processes: Processes,
    pub server: bool,
    /// The hosts outside of the sandbox that the app reaches, each at port 443. The proxy connects to them for it, and to no other.
    pub reach: Vec<String>,
    pub secrets: Vec<String>,
    pub env: Vec<(String, String)>,
    pub limits: RunLimits,
    pub mounts: Vec<Mount>,
    pub jobs: Vec<Job>,
    pub setup: Option<Setup>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Health {
    pub path: String,
    pub expect: Vec<u16>,
    pub wait_seconds: u64,
    pub interval_seconds: u64,
    pub fail_after: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppCache {
    pub ttl: u64,
    pub stale_while_revalidate: u64,
    pub stale_if_error: u64,
    pub max_entry_kb: u64,
    pub max_mb: u64,
    pub max_variants_per_path: u64,
    pub ignore_query: Vec<String>,
    pub bypass: Vec<String>,
    pub bypass_query: Vec<String>,
    /// The cookies of which the owner says that they change no page: a visitor who has one gets the kept page, and a page that sets one is kept
    /// without it, so nobody who gets it from memory gets the cookie.
    pub allow_cookies: Vec<String>,
    /// The paths (with their query, if any) that the proxy fetches once, as a visitor without cookies, right after a version goes live
    /// for everybody, so that the first visitor finds the page kept. At most [`MAX_WARM`].
    pub warm: Vec<String>,
}

/// The mode of the site's SQL relay (`[relay] mode`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayMode {
    /// Only approved statement handles (`CALL az_<handle>(...)`).
    Handles,
    /// Raw SQL text checked against the allowlist (or classifier) for unmodified apps.
    Text,
}

impl RelayMode {
    /// The word in `sdt.toml`.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            RelayMode::Handles => "handles",
            RelayMode::Text => "text",
        }
    }
}

/// Optional `[relay]` table declaring a site's SQL relay settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Relay {
    pub alias: String,
    pub mode: RelayMode,
    pub row_cap: u64,
    pub secret_name: String,
    pub max_running: u64,
    pub max_read_queue: u64,
    pub max_write_queue: u64,
    pub cache_ttl_s: u64,
    pub cache_max_mb: u64,
    pub stmts_per_10s: u64,
    pub conns_per_token: u64,
    pub handles_cap: u64,
    pub session_life_s: u64,
    pub allow_write: bool,
}

impl Default for Relay {
    fn default() -> Relay {
        Relay {
            alias: "main".to_string(),
            mode: RelayMode::Handles,
            row_cap: 1000,
            secret_name: "DB_URL".to_string(),
            max_running: 8,
            max_read_queue: 256,
            max_write_queue: 64,
            cache_ttl_s: 10,
            cache_max_mb: 8,
            stmts_per_10s: 200,
            conns_per_token: 4,
            handles_cap: 2000,
            session_life_s: 3600,
            allow_write: true,
        }
    }
}

/// The most paths of `[app_cache] warm`.
pub const MAX_WARM: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rate {
    pub count: u64,
    pub per_seconds: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LimitRule {
    pub pattern: String,
    pub method: Option<String>,
    pub per_address: Option<Rate>,
    pub per_site: Option<Rate>,
    /// True: only requests that reach the app are counted.
    pub app_only: bool,
}

pub(crate) static RUN_KEYS: [(&str, &str); 18] = [
    ("runtime", "runtime = { tool = \"php\", version = \"8.3.38\", sha256 = \"sha256-...\" }"),
    ("module", "module = \"files/app.wasm\""),
    ("command", "command = [\"php\", \"-S\", \"127.0.0.1:${PORT}\", \"-t\", \"/app\"]"),
    ("port", "port = \"auto\""),
    ("workdir", "workdir = \"/app\""),
    ("network", "network = \"loopback\""),
    ("reach", "reach = [\"https://api.stripe.com\"]"),
    ("overlap", "overlap = false"),
    ("server", "server = true"),
    ("ask_ahead", "ask_ahead = false"),
    ("cookies", "cookies = { person = [\"sid\"], visitor = [\"currency\"] }"),
    ("processes", "processes = \"several\""),
    ("secrets", "secrets = [\"WP_SECRET\"]"),
    ("env", "[run.env]"),
    ("limits", "limits = { memory_mb = 512 }"),
    ("mount", "mount = [{ guest = \"/app\", from = \"tree\" }]"),
    ("job", "job = [{ name = \"cron\", command = [\"php\", \"cron.php\"], every = \"5m\" }]"),
    ("setup", "setup = { command = [\"php\", \"/app/setup.php\"], secrets = [\"password\"] }"),
];
static RUNTIME_KEYS: [(&str, &str); 3] = [("tool", "tool = \"php\""), ("version", "version = \"8.3.38\""), ("sha256", "sha256 = \"sha256-<64 hex digits>\"")];
static LIMITS_KEYS: [(&str, &str); 9] = [
    ("memory_mb", "memory_mb = 512"),
    ("site_memory_mb", "site_memory_mb = 2048"),
    ("request_seconds", "request_seconds = 60"),
    ("body_mb", "body_mb = 64"),
    ("concurrency", "concurrency = 1"),
    ("queue", "queue = 32"),
    ("queue_seconds", "queue_seconds = 10"),
    ("start_seconds", "start_seconds = 60"),
    ("drain_seconds", "drain_seconds = 30"),
];
static COOKIES_KEYS: [(&str, &str); 2] = [("person", "person = [\"sid\"]"), ("visitor", "visitor = [\"currency\"]")];
static MOUNT_KEYS: [(&str, &str); 8] = [
    ("guest", "guest = \"/data/db\""),
    ("from", "from = \"tree\""),
    ("persist", "persist = \"db\""),
    ("quota_mb", "quota_mb = 512"),
    ("exclusive", "exclusive = true"),
    ("preview", "preview = \"copy\""),
    ("scope", "scope = \"site\""),
    ("on_every_server", "on_every_server = true"),
];
static JOB_KEYS: [(&str, &str); 5] = [
    ("name", "name = \"wp-cron\""),
    ("command", "command = [\"php\", \"/app/wp-cron.php\"]"),
    ("every", "every = \"5m\""),
    ("when", "when = \"before-switch\""),
    ("timeout_seconds", "timeout_seconds = 60"),
];
static SETUP_KEYS: [(&str, &str); 4] = [
    ("command", "command = [\"php\", \"/app/setup.php\"]"),
    ("timeout_seconds", "timeout_seconds = 300"),
    ("values", "values = [\"title\", \"admin\", \"email\"]"),
    ("secrets", "secrets = [\"password\"]"),
];
pub(crate) static HEALTH_KEYS: [(&str, &str); 5] = [
    ("path", "path = \"/azrun-health.php\""),
    ("expect", "expect = [200]"),
    ("wait_seconds", "wait_seconds = 120"),
    ("interval_seconds", "interval_seconds = 10"),
    ("fail_after", "fail_after = 3"),
];
pub(crate) static APP_CACHE_KEYS: [(&str, &str); 11] = [
    ("ttl", "ttl = \"60s\""),
    ("stale_while_revalidate", "stale_while_revalidate = \"10m\""),
    ("stale_if_error", "stale_if_error = \"1h\""),
    ("max_entry_kb", "max_entry_kb = 512"),
    ("max_mb", "max_mb = 8"),
    ("max_variants_per_path", "max_variants_per_path = 8"),
    ("ignore_query", "ignore_query = [\"utm_*\"]"),
    ("bypass", "bypass = [\"/wp-admin/*\"]"),
    ("bypass_query", "bypass_query = [\"s\"]"),
    ("allow_cookies", "allow_cookies = [\"_ga*\"]"),
    ("warm", "warm = [\"/\"]"),
];
pub(crate) static LIMIT_KEYS: [(&str, &str); 5] = [
    ("match", "match = \"/wp-login.php\""),
    ("method", "method = \"POST\""),
    ("per_address", "per_address = \"5/min\""),
    ("per_site", "per_site = \"60/min\""),
    ("scope", "scope = \"app\""),
];
pub(crate) static RELAY_KEYS: [(&str, &str); 14] = [
    ("alias", "alias = \"main\""),
    ("mode", "mode = \"handles\""),
    ("row_cap", "row_cap = 1000"),
    ("secret_name", "secret_name = \"DB_URL\""),
    ("max_running", "max_running = 8"),
    ("max_read_queue", "max_read_queue = 256"),
    ("max_write_queue", "max_write_queue = 64"),
    ("cache_ttl_s", "cache_ttl_s = 10"),
    ("cache_max_mb", "cache_max_mb = 8"),
    ("stmts_per_10s", "stmts_per_10s = 200"),
    ("conns_per_token", "conns_per_token = 4"),
    ("handles_cap", "handles_cap = 2000"),
    ("session_life_s", "session_life_s = 3600"),
    ("allow_write", "allow_write = true"),
];

/// Names of cookies of a page that is one visitor's own, though they do not say who he is: `allow_cookies` must not match them either.
static OWN_PAGE_COOKIES: [&str; 2] = ["comment_author_0a1b2c", "wp_woocommerce_session_0a1b2c"];

/// Names of cookies that carry a login or a session, which an entry of `allow_cookies` (a page made for one visitor would be shown to the
/// others) or of `cookies.visitor` must not match.
static SESSION_COOKIES: [&str; 10] = [
    "wordpress_logged_in_0a1b2c",
    "wordpress_sec_0a1b2c",
    "wp-postpass_0a1b2c",
    "PHPSESSID",
    "laravel_session",
    "sessionid",
    "session",
    "connect.sid",
    "XSRF-TOKEN",
    "csrftoken",
];

fn name_ok(name: &str, max: usize, upper: bool) -> bool {
    !name.is_empty()
        && name.len() <= max
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.bytes().all(|b| if upper { b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_' } else { b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' })
}

/// The placeholders of a text: `${HOST}`, `${PORT}` and, where `secrets_ok`, `${secret:NAME}`. Returns the secret names it uses.
fn placeholders(text: &str, secrets_ok: bool) -> std::result::Result<Vec<String>, String> {
    let mut used = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("${") {
        let after = &rest[at + 2..];
        let Some(end) = after.find('}') else { return Err("has a ${ without its }".to_string()) };
        let inside = &after[..end];
        match inside {
            "HOST" | "PORT" => {}
            _ => match inside.strip_prefix("secret:") {
                Some(name) if secrets_ok && name_ok(name, 64, true) => used.push(name.to_string()),
                Some(_) if !secrets_ok => return Err(format!("holds ${{{inside}}}: a secret goes into [run.env] only")),
                _ => return Err(format!("holds ${{{inside}}}, and the placeholders are ${{HOST}}, ${{PORT}} and ${{secret:NAME}}")),
            },
        }
        rest = &after[end + 1..];
    }
    Ok(used)
}

fn command_of(rd: &Rd<'_>, key: &str, kind: &str) -> Result<Vec<String>> {
    let command = rd.strs_opt(key, 64, 4096)?.ok_or_else(|| rd.fail("sdt-toml-missing", key, format!("{kind} needs a command (example: command = [\"php\", \"-S\", \"127.0.0.1:${{PORT}}\"])")))?;
    if command.is_empty() {
        return Err(rd.fail("sdt-toml-missing", key, format!("{kind} needs a command with at least the program")));
    }
    for word in &command {
        if word.contains('\0') {
            return Err(rd.fail("sdt-toml-value", key, format!("a word of the command of {kind} holds a NUL")));
        }
        placeholders(word, false).map_err(|why| rd.fail("sdt-toml-value", key, format!("the word {word:?} of the command of {kind} {why}")))?;
    }
    Ok(command)
}

fn guest_ok(guest: &str) -> bool {
    guest.starts_with('/') && guest.len() <= 1024 && !guest.contains(['\\', '\0']) && !guest.split('/').skip(1).any(|part| part == ".." || part == "." || (part.is_empty() && guest != "/"))
}

fn digest_ok(text: &str) -> bool {
    text.strip_prefix("sha256-").is_some_and(|hex| hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}

/// Reads `[run]`.
///
/// # Errors
///
/// `sdt-toml-*` for the first value that is wrong, with the line.
pub(crate) fn parse_run(rd: &Rd<'_>) -> Result<Run> {
    let runtime = rd.table_opt("runtime", &RUNTIME_KEYS)?;
    let module = rd.str_opt("module")?;
    let program = match (runtime, module) {
        (Some(runtime), None) => {
            let tool = runtime.str_req("tool", "tool = \"php\"")?;
            let version = runtime.str_req("version", "version = \"8.3.38\"")?;
            let sha256 = runtime.str_req("sha256", "sha256 = \"sha256-<64 hex digits>\"")?;
            if tool.is_empty() || tool.len() > 32 || !tool.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_')) {
                return Err(runtime.fail("sdt-toml-value", "tool", format!("the tool {tool:?} is 1 to 32 characters a-z, 0-9, - or _")));
            }
            if version.is_empty() || version.len() > 32 || !version.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+')) {
                return Err(runtime.fail("sdt-toml-value", "version", format!("the version {version:?} is 1 to 32 characters 0-9, a-z, . - _ or +")));
            }
            if !digest_ok(sha256) {
                return Err(runtime.fail("sdt-toml-value", "sha256", "the digest is written sha256- and 64 lower-case hexadecimal digits"));
            }
            Program::Package { tool: tool.to_string(), version: version.to_string(), sha256: sha256.to_string() }
        }
        (None, Some(path)) => {
            if !module_path_ok(path) {
                return Err(rd.fail("sdt-toml-value", "module", format!("module {path:?} is a program of the tree, written files/PATH (example: module = \"files/app.wasm\")")));
            }
            Program::Module(path.to_string())
        }
        (Some(_), Some(_)) => return Err(rd.fail("sdt-toml-value", "module", "runtime and module are both written: a [run] starts a package of the tools store (runtime) or a program of the tree (module)")),
        (None, None) => return Err(problem("sdt-toml-missing", &rd.label, rd.table.line, "[run] needs runtime = { tool, version, sha256 } or module = \"files/PROGRAM\"")),
    };
    let command = command_of(rd, "command", "[run]")?;
    let server = rd.bool_opt("server")?.unwrap_or(true);
    let port = match rd.table.get("port") {
        None => Port::Auto,
        Some(Value::Str(word)) if word == "auto" => Port::Auto,
        Some(Value::Int(_)) => Port::Fixed(u16::try_from(rd.int_opt("port", 1, 65535)?.unwrap_or(1)).unwrap_or(1)),
        Some(_) => return Err(rd.fail("sdt-toml-value", "port", "port is \"auto\" or a number from 1 to 65535")),
    };
    if !server && rd.has("port") {
        return Err(rd.fail("sdt-toml-value", "port", "server = false starts a program that listens on no port: remove port"));
    }
    let workdir = rd.str_opt("workdir")?.unwrap_or("/");
    if !guest_ok(workdir) {
        return Err(rd.fail("sdt-toml-value", "workdir", format!("workdir {workdir:?} is an absolute path without .. (example: workdir = \"/app\")")));
    }
    if let Some(network) = rd.str_opt("network")? {
        if network != "loopback" {
            return Err(rd.fail("sdt-toml-value", "network", format!("network = {network:?} is not read: the value of version 1 is \"loopback\" (the app reaches the hosts of reach, through the proxy, and no other)")));
        }
    }
    let reach = parse_hosts(rd)?;
    let overlap = rd.bool_opt("overlap")?.unwrap_or(false);
    let ask_ahead = rd.bool_opt("ask_ahead")?.unwrap_or(true);
    let cookies = parse_cookies(rd)?;
    let processes = match rd.str_opt("processes")? {
        None | Some("one") => Processes::One,
        Some("several") => Processes::Several,
        Some(other) => return Err(rd.fail("sdt-toml-value", "processes", format!("processes = {other:?} is one or several"))),
    };
    let secrets = rd.strs_opt("secrets", 64, 64)?.unwrap_or_default();
    for (at, name) in secrets.iter().enumerate() {
        if !name_ok(name, 64, true) {
            return Err(rd.fail("sdt-toml-value", "secrets", format!("the secret {name:?} is written with A-Z, 0-9 and _, starting with a letter")));
        }
        if secrets[..at].contains(name) {
            return Err(rd.fail("sdt-toml-value", "secrets", format!("the secret {name} is listed twice")));
        }
    }
    let env = parse_env(rd, &secrets)?;
    let limits = parse_limits(rd)?;
    let mounts = parse_mounts(rd)?;
    let jobs = parse_jobs(rd)?;
    let setup = parse_setup(rd)?;
    if setup.is_some() && !server {
        return Err(rd.fail("sdt-toml-value", "setup", "server = false starts a program that has no visitors: it needs no setup"));
    }
    if workdir != "/" && !mounts.iter().any(|mount| workdir == mount.guest || workdir.starts_with(&format!("{}/", mount.guest.trim_end_matches('/')))) {
        return Err(rd.fail("sdt-toml-value", "workdir", format!("workdir {workdir} lies in no mount: it is a folder inside one of the guest paths of [[run.mount]]")));
    }
    Ok(Run { program, command, port, workdir: workdir.to_string(), overlap, ask_ahead, cookies, processes, server, reach, secrets, env, limits, mounts, jobs, setup })
}

/// The hosts of `reach` in `[run]`: HTTPS at port 443, each once.
fn parse_hosts(rd: &Rd<'_>) -> Result<Vec<String>> {
    let mut hosts: Vec<String> = Vec::new();
    for Reach { scheme, host, port } in parse_reach(rd)? {
        if scheme != Scheme::Https || port != 443 {
            return Err(rd.fail("sdt-toml-value", "reach", format!("{host}:{port} in reach: the app of a site reaches hosts by HTTPS at port 443 (example: reach = [\"https://api.stripe.com\"]). Mail goes through the mail server of the site (azproxy mail), a database through the relay")));
        }
        if host.parse::<std::net::IpAddr>().is_ok() {
            return Err(rd.fail("sdt-toml-value", "reach", format!("{host} in reach is an address: write the name of the host (example: reach = [\"https://api.stripe.com\"])")));
        }
        if hosts.contains(&host) {
            return Err(rd.fail("sdt-toml-value", "reach", format!("{host} is listed twice in reach")));
        }
        hosts.push(host);
    }
    Ok(hosts)
}

fn parse_env(rd: &Rd<'_>, secrets: &[String]) -> Result<Vec<(String, String)>> {
    let Variables { env, secrets: used } = parse_variables(rd)?;
    check_secret_use(rd, secrets, &used)?;
    Ok(env)
}

/// The table `env` of `[run]`, or of a server function.
#[derive(Debug, Default)]
pub(crate) struct Variables {
    pub env: Vec<(String, String)>,
    /// The names of the secrets that the values use, once for each use.
    pub secrets: Vec<String>,
}

/// Reads the table `env` of `rd`. A value that looks like a password or a key is refused: the file is signed and given out, a secret is set on the
/// servers.
///
/// # Errors
///
/// `sdt-toml-*` for the first variable that is wrong, with its line.
pub(crate) fn parse_variables(rd: &Rd<'_>) -> Result<Variables> {
    let Some(value) = rd.table.get("env") else { return Ok(Variables::default()) };
    let Value::Table(table) = value else { return Err(rd.fail("sdt-toml-type", "env", format!("env is {} and must be a table of names and values ({})", value.kind(), rd.child("env")))) };
    let label = rd.child("env");
    if table.entries.len() > 128 {
        return Err(problem("sdt-toml-value", &label, table.line, format!("{} variables are written and the most is 128", table.entries.len())));
    }
    let mut env = Vec::new();
    let mut used: Vec<String> = Vec::new();
    for entry in &table.entries {
        if !name_ok(&entry.key, 64, true) {
            return Err(problem("sdt-toml-value", &label, entry.line, format!("the name {} is written with A-Z, 0-9 and _, starting with a letter", entry.key)));
        }
        let Value::Str(text) = &entry.value else { return Err(problem("sdt-toml-type", &label, entry.line, format!("{} is {} and must be text in quotes", entry.key, entry.value.kind()))) };
        if text.len() > 4096 || text.contains('\0') {
            return Err(problem("sdt-toml-value", &label, entry.line, format!("the value of {} is over 4096 bytes or holds a NUL", entry.key)));
        }
        let uses = placeholders(text, true).map_err(|why| problem("sdt-toml-value", &label, entry.line, format!("the value of {} {why}", entry.key)))?;
        let is_secret_name = ["SECRET", "KEY", "TOKEN", "PASSWORD"].iter().any(|word| entry.key.contains(word));
        let looks_like_key = text.len() >= 32 && !text.contains("://") && !text.starts_with('/') && text.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'_' | b'-')) && text.bytes().any(|b| b.is_ascii_digit()) && text.bytes().any(|b| b.is_ascii_alphabetic());
        let only_secret = text.strip_prefix("${secret:").and_then(|rest| rest.strip_suffix('}')).is_some_and(|name| name_ok(name, 64, true));
        if (is_secret_name || looks_like_key) && !only_secret {
            return Err(problem(
                "sdt-toml-secret",
                &label,
                entry.line,
                format!("{}: write \"${{secret:{}}}\" and set the value on the servers: azproxy set --site HOST --secret {} --network NAME", entry.key, entry.key, entry.key),
            ));
        }
        used.extend(uses);
        env.push((entry.key.clone(), text.clone()));
    }
    Ok(Variables { env, secrets: used })
}

/// The names of the secrets that the values of `env` use, each once.
pub(crate) fn secrets_of(env: &[(String, String)]) -> Vec<String> {
    let mut names: Vec<String> = env.iter().filter_map(|(_, value)| placeholders(value, true).ok()).flatten().collect();
    names.sort();
    names.dedup();
    names
}

/// Whether `path` names a program among the files of the site: `files/app.wasm`.
pub(crate) fn module_path_ok(path: &str) -> bool {
    path.starts_with("files/") && path.len() <= 2048 && !path.split('/').any(|part| part.is_empty() || part == "." || part == "..") && !path.contains(['\\', '\0'])
}

fn check_secret_use(rd: &Rd<'_>, secrets: &[String], used: &[String]) -> Result<()> {
    for name in used {
        if !secrets.contains(name) {
            return Err(rd.fail("sdt-toml-secret", "secrets", format!("{name} is used as ${{secret:{name}}} in [run.env] and is not listed: add it to secrets in [run]")));
        }
    }
    for name in secrets {
        if !used.contains(name) {
            return Err(rd.fail("sdt-toml-secret", "secrets", format!("{name} is listed and no variable of [run.env] uses it")));
        }
    }
    Ok(())
}

fn parse_limits(rd: &Rd<'_>) -> Result<RunLimits> {
    let mut limits = RunLimits::default();
    let Some(table) = rd.table_opt("limits", &LIMITS_KEYS)? else { return Ok(limits) };
    let ranges: [(&str, u64, u64, &mut u64); 8] = [
        ("memory_mb", 16, 65_536, &mut limits.memory_mb),
        ("request_seconds", 1, 3600, &mut limits.request_seconds),
        ("body_mb", 1, 4096, &mut limits.body_mb),
        ("concurrency", 1, 256, &mut limits.concurrency),
        ("queue", 0, 1024, &mut limits.queue),
        ("queue_seconds", 1, 120, &mut limits.queue_seconds),
        ("start_seconds", 1, 600, &mut limits.start_seconds),
        ("drain_seconds", 0, 600, &mut limits.drain_seconds),
    ];
    for (key, least, most, slot) in ranges {
        if let Some(number) = table.int_opt(key, least, most)? {
            *slot = number;
        }
    }
    limits.site_memory_mb = table.int_opt("site_memory_mb", 16, 1_048_576)?;
    if let Some(all) = limits.site_memory_mb.filter(|all| *all < limits.memory_mb) {
        return Err(table.fail("sdt-toml-value", "site_memory_mb", format!("site_memory_mb = {all} is less than memory_mb = {}: it is the memory of all processes of the app together, and the first one needs its own", limits.memory_mb)));
    }
    Ok(limits)
}

fn parse_cookies(rd: &Rd<'_>) -> Result<Cookies> {
    let Some(table) = rd.table_opt("cookies", &COOKIES_KEYS)? else { return Ok(Cookies::default()) };
    let list = |key: &str| -> Result<Vec<String>> {
        let list = table.strs_opt(key, 64, 256)?.unwrap_or_default();
        glob_ok(&table, key, &list)?;
        if let Some(all) = list.iter().find(|name| matches!(name.as_str(), "" | "*")) {
            return Err(table.fail("sdt-toml-value", key, format!("{all:?} in {key} is no name of a cookie")));
        }
        Ok(list)
    };
    let cookies = Cookies { person: list("person")?, visitor: list("visitor")? };
    for name in &cookies.visitor {
        if let Some(known) = SESSION_COOKIES.iter().find(|known| glob_matches(name, known)) {
            return Err(table.fail("sdt-toml-value", "visitor", format!("{name} would match the cookie {known} of a login or a session: remove it")));
        }
    }
    Ok(cookies)
}

/// A cookie of `cookies.person` is none of `allow_cookies`: who has it would get the pages of a visitor.
pub(crate) fn check_cookies(root: &Rd<'_>, run: Option<&Run>, cache: Option<&AppCache>) -> Result<()> {
    let (Some(run), Some(cache)) = (run, cache) else { return Ok(()) };
    let is_same = |allowed: &str, person: &str| glob_matches(allowed, person.trim_matches('*')) || glob_matches(person, allowed.trim_matches('*'));
    for person in &run.cookies.person {
        if let Some(allowed) = cache.allow_cookies.iter().find(|allowed| is_same(allowed, person)) {
            return Err(root.fail("sdt-toml-value", "app_cache", format!("{allowed} in allow_cookies would match the cookie {person} of cookies.person and show a person the page of the visitors: remove one of the two")));
        }
    }
    Ok(())
}

fn parse_mounts(rd: &Rd<'_>) -> Result<Vec<Mount>> {
    let mut mounts: Vec<Mount> = Vec::new();
    let mut names: HashSet<String> = HashSet::new();
    for row in rd.rows("mount", &MOUNT_KEYS)? {
        let guest = row.str_req("guest", "guest = \"/data/db\"")?;
        if !guest_ok(guest) || guest == "/" {
            return Err(row.fail("sdt-toml-value", "guest", format!("guest {guest:?} is an absolute path inside the app, without .. (example: guest = \"/data/db\")")));
        }
        if mounts.iter().any(|mount| mount.guest == guest) {
            return Err(row.fail("sdt-toml-value", "guest", format!("the guest path {guest} is mounted twice")));
        }
        let source = match (row.str_opt("from")?, row.str_opt("persist")?) {
            (Some("tree"), None) => {
                for key in ["quota_mb", "exclusive", "preview", "scope", "on_every_server"] {
                    if row.has(key) {
                        return Err(row.fail("sdt-toml-value", key, format!("{key} is for a persistent folder (persist = NAME); the tree is the files of the version, read only")));
                    }
                }
                if mounts.iter().any(|mount| mount.source == MountSource::Tree) {
                    return Err(row.fail("sdt-toml-value", "from", "the tree is mounted twice: one mount has from = \"tree\""));
                }
                MountSource::Tree
            }
            (Some(other), None) => return Err(row.fail("sdt-toml-value", "from", format!("from = {other:?} is not read: the value is \"tree\"; a folder that keeps its files is persist = NAME"))),
            (None, Some(name)) => {
                if !name_ok(name, 32, false) {
                    return Err(row.fail("sdt-toml-value", "persist", format!("the name {name:?} is 1 to 32 characters a-z, 0-9 or -, starting with a letter")));
                }
                if !names.insert(name.to_string()) {
                    return Err(row.fail("sdt-toml-value", "persist", format!("the persistent folder {name} is named twice")));
                }
                let quota_mb = row.int_opt("quota_mb", 1, 1_048_576)?.ok_or_else(|| row.fail("sdt-toml-missing", "persist", format!("the folder {name} needs a size limit (example: quota_mb = 512)")))?;
                let preview = match row.str_opt("preview")? {
                    None | Some("copy") => PreviewMode::Copy,
                    Some("ro") => PreviewMode::ReadOnly,
                    Some("empty") => PreviewMode::Empty,
                    Some(other) => return Err(row.fail("sdt-toml-value", "preview", format!("preview = {other:?} is copy, ro or empty"))),
                };
                let version_scope = match row.str_opt("scope")? {
                    None | Some("site") => false,
                    Some("version") => true,
                    Some(other) => return Err(row.fail("sdt-toml-value", "scope", format!("scope = {other:?} is site or version"))),
                };
                let exclusive = row.bool_opt("exclusive")?.unwrap_or(false);
                let everywhere = row.bool_opt("on_every_server")?.unwrap_or(false);
                if everywhere && (exclusive || version_scope) {
                    return Err(row.fail("sdt-toml-value", "on_every_server", "on_every_server is for files that are added, such as uploads: a folder that is exclusive (a database) or has scope = \"version\" stays on its server"));
                }
                MountSource::Persist { name: name.to_string(), quota_mb, exclusive, preview, version_scope, everywhere }
            }
            (Some(_), Some(_)) => return Err(row.fail("sdt-toml-value", "persist", "from and persist are both written: a mount is the tree (from = \"tree\") or a persistent folder (persist = NAME)")),
            (None, None) => return Err(problem("sdt-toml-missing", &row.label, row.table.line, "a mount needs from = \"tree\" or persist = NAME")),
        };
        mounts.push(Mount { guest: guest.to_string(), source });
    }
    if let Some(tree) = mounts.iter().find(|mount| mount.source == MountSource::Tree) {
        let inside = format!("{}/", tree.guest.trim_end_matches('/'));
        if let Some(mount) = mounts.iter().find(|mount| mount.source != MountSource::Tree && (mount.guest.starts_with(&inside) || mount.guest == tree.guest)) {
            return Err(problem(
                "sdt-toml-value",
                &rd.child("mount"),
                rd.line("mount"),
                format!("guest {} lies inside the tree mount {} (write an absolute path outside the app, such as /data/NAME)", mount.guest, tree.guest),
            ));
        }
    }
    Ok(mounts)
}

fn parse_setup(rd: &Rd<'_>) -> Result<Option<Setup>> {
    let Some(row) = rd.table_opt("setup", &SETUP_KEYS)? else { return Ok(None) };
    let command = command_of(&row, "command", "the setup")?;
    let timeout_seconds = row.int_opt("timeout_seconds", 10, 1800)?.unwrap_or(300);
    let mut names: Vec<String> = Vec::new();
    let mut read = |key: &str| -> Result<Vec<String>> {
        let list = row.strs_opt(key, 32, 32)?.unwrap_or_default();
        for name in &list {
            let plain = name.starts_with(|c: char| c.is_ascii_lowercase()) && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
            if !plain {
                return Err(row.fail("sdt-toml-value", key, format!("the name {name:?} is written with a-z, 0-9 and _, starting with a letter")));
            }
            if names.contains(name) {
                return Err(row.fail("sdt-toml-value", key, format!("{name} is listed twice")));
            }
            names.push(name.clone());
        }
        Ok(list)
    };
    let (values, secrets) = (read("values")?, read("secrets")?);
    Ok(Some(Setup { command, timeout_seconds, values, secrets }))
}

fn parse_jobs(rd: &Rd<'_>) -> Result<Vec<Job>> {
    let mut jobs: Vec<Job> = Vec::new();
    for row in rd.rows("job", &JOB_KEYS)? {
        let name = row.str_req("name", "name = \"wp-cron\"")?;
        if !name_ok(name, 32, false) {
            return Err(row.fail("sdt-toml-value", "name", format!("the name {name:?} is 1 to 32 characters a-z, 0-9 or -, starting with a letter")));
        }
        if jobs.iter().any(|job| job.name == name) {
            return Err(row.fail("sdt-toml-value", "name", format!("the job {name} is written twice")));
        }
        let command = command_of(&row, "command", &format!("the job {name}"))?;
        let when = match (row.str_opt("every")?, row.str_opt("when")?) {
            (Some(every), None) => {
                let seconds = duration(every).filter(|s| (30..=7 * 86_400).contains(s)).ok_or_else(|| row.fail("sdt-toml-value", "every", format!("every = {every:?} is a time from 30s to 7d (example: every = \"5m\")")))?;
                When::Every(seconds)
            }
            (None, Some("after-start")) => When::AfterStart,
            (None, Some("before-switch")) => When::BeforeSwitch,
            (None, Some(other)) => return Err(row.fail("sdt-toml-value", "when", format!("when = {other:?} is after-start or before-switch"))),
            (Some(_), Some(_)) => return Err(row.fail("sdt-toml-value", "when", format!("the job {name} has every and when: a job runs on a clock (every) or at an event (when), not both"))),
            (None, None) => return Err(problem("sdt-toml-missing", &row.label, row.table.line, format!("the job {name} needs every = \"5m\" or when = \"before-switch\""))),
        };
        let timeout_seconds = row.int_opt("timeout_seconds", 1, 3600)?.unwrap_or(60);
        jobs.push(Job { name: name.to_string(), command, when, timeout_seconds });
    }
    Ok(jobs)
}

/// Reads `[health]`.
///
/// # Errors
///
/// `sdt-toml-*` for the first value that is wrong.
pub(crate) fn parse_health(rd: &Rd<'_>) -> Result<Health> {
    let path = rd.str_req("path", "path = \"/\"")?;
    if !path.starts_with('/') || path.len() > 2048 || path.chars().any(|c| c.is_control() || c == ' ') {
        return Err(rd.fail("sdt-toml-value", "path", format!("path {path:?} starts with / (example: path = \"/healthz\")")));
    }
    let expect = match rd.table.get("expect") {
        None => vec![200],
        Some(Value::Arr(items)) if !items.is_empty() && items.len() <= 16 => {
            let mut out = Vec::new();
            for item in items {
                match item {
                    Value::Int(status) if (100..=599).contains(status) => out.push(u16::try_from(*status).unwrap_or(200)),
                    _ => return Err(rd.fail("sdt-toml-value", "expect", "expect is a list of 1 to 16 statuses from 100 to 599 (example: expect = [200])")),
                }
            }
            out
        }
        Some(_) => return Err(rd.fail("sdt-toml-value", "expect", "expect is a list of 1 to 16 statuses from 100 to 599 (example: expect = [200])")),
    };
    Ok(Health {
        path: path.to_string(),
        expect,
        wait_seconds: rd.int_opt("wait_seconds", 1, 600)?.unwrap_or(60),
        interval_seconds: rd.int_opt("interval_seconds", 5, 3600)?.unwrap_or(10),
        fail_after: rd.int_opt("fail_after", 1, 20)?.unwrap_or(3),
    })
}

fn glob_ok(rd: &Rd<'_>, key: &str, list: &[String]) -> Result<()> {
    for item in list {
        if item.len() > 256 || item.matches('*').count() > 1 || (item.contains('*') && !item.ends_with('*') && !item.starts_with('*')) {
            return Err(rd.fail("sdt-toml-value", key, format!("{item:?} in {key} is a name, a prefix (name*) or a suffix (*name)")));
        }
    }
    Ok(())
}

/// Whether a name of `ignore_query`, `bypass_query`, `allow_cookies` or `cookies` (a name, a prefix `name*` or a suffix `*name`) takes `text`.
#[must_use]
pub fn glob_matches(pattern: &str, text: &str) -> bool {
    match (pattern.strip_suffix('*'), pattern.strip_prefix('*')) {
        (Some(prefix), _) => text.starts_with(prefix),
        (None, Some(suffix)) => text.ends_with(suffix),
        _ => pattern == text,
    }
}

/// Reads `[app_cache]`.
///
/// # Errors
///
/// `sdt-toml-*` for the first value that is wrong; `allow_cookies` with a login or session cookie is refused.
pub(crate) fn parse_app_cache(rd: &Rd<'_>) -> Result<AppCache> {
    let time = |key: &str, most: u64, default: u64| -> Result<u64> {
        match rd.str_opt(key)? {
            None => Ok(default),
            Some(text) => duration(text).filter(|seconds| *seconds <= most).ok_or_else(|| rd.fail("sdt-toml-value", key, format!("{key} = {text:?} is a time up to {} (example: {key} = \"60s\")", if most == 3600 { "1h" } else if most == 86_400 { "1d" } else { "7d" }))),
        }
    };
    let list = |key: &str, max: usize| -> Result<Vec<String>> { Ok(rd.strs_opt(key, max, 256)?.unwrap_or_default()) };
    let ignore_query = list("ignore_query", 64)?;
    let bypass_query = list("bypass_query", 64)?;
    let allow_cookies = list("allow_cookies", 64)?;
    let bypass = list("bypass", 256)?;
    let warm = list("warm", MAX_WARM)?;
    for path in &warm {
        if !path.starts_with('/') || path.contains(['#', ' ', '\\']) || !path.is_ascii() {
            return Err(rd.fail("sdt-toml-value", "warm", format!("{path:?} is a path that starts with / (with a query if the page needs one), in ASCII, without spaces and without #")));
        }
    }
    glob_ok(rd, "ignore_query", &ignore_query)?;
    glob_ok(rd, "bypass_query", &bypass_query)?;
    glob_ok(rd, "allow_cookies", &allow_cookies)?;
    for pattern in &bypass {
        crate::pattern::Pattern::parse(pattern).map_err(|why| rd.fail("sdt-toml-value", "bypass", why))?;
    }
    for allowed in &allow_cookies {
        if let Some(name) = SESSION_COOKIES.iter().chain(&OWN_PAGE_COOKIES).find(|name| glob_matches(allowed, name)) {
            return Err(rd.fail("sdt-toml-value", "allow_cookies", format!("{allowed} would match the cookie {name} of a login or a session and show one visitor's page to others: remove it")));
        }
    }
    Ok(AppCache {
        ttl: time("ttl", 3600, 60)?,
        stale_while_revalidate: time("stale_while_revalidate", 86_400, 600)?,
        stale_if_error: time("stale_if_error", 7 * 86_400, 3600)?,
        max_entry_kb: rd.int_opt("max_entry_kb", 1, 8192)?.unwrap_or(512),
        max_mb: rd.int_opt("max_mb", 1, 1024)?.unwrap_or(8),
        max_variants_per_path: rd.int_opt("max_variants_per_path", 1, 64)?.unwrap_or(8),
        ignore_query,
        bypass,
        bypass_query,
        allow_cookies,
        warm,
    })
}

/// Reads one `[[limit]]` row.
///
/// # Errors
///
/// `sdt-toml-*` for the first value that is wrong.
pub(crate) fn parse_limit(rd: &Rd<'_>) -> Result<LimitRule> {
    let pattern = rd.str_req("match", "match = \"/wp-login.php\"")?;
    crate::pattern::Pattern::parse(pattern).map_err(|why| rd.fail("sdt-toml-value", "match", why))?;
    let method = match rd.str_opt("method")? {
        None => None,
        Some(method) if ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"].contains(&method) => Some(method.to_string()),
        Some(other) => return Err(rd.fail("sdt-toml-value", "method", format!("method = {other:?} is GET, POST, PUT, PATCH, DELETE, HEAD or OPTIONS (capital letters)"))),
    };
    let one = |key: &str| -> Result<Option<Rate>> {
        match rd.str_opt(key)? {
            None => Ok(None),
            Some(text) => rate(text).map(Some).ok_or_else(|| rd.fail("sdt-toml-value", key, format!("{key} = {text:?} is a rate N/s, N/min or N/h with N from 1 to 100000 (example: {key} = \"5/min\")"))),
        }
    };
    let (per_address, per_site) = (one("per_address")?, one("per_site")?);
    if per_address.is_none() && per_site.is_none() {
        return Err(rd.fail("sdt-toml-missing", "match", "a limit needs per_address or per_site (example: per_address = \"5/min\")"));
    }
    let app_only = match rd.str_opt("scope")? {
        None | Some("site") => false,
        Some("app") => true,
        Some(other) => return Err(rd.fail("sdt-toml-value", "scope", format!("scope = {other:?} is site (every request) or app (the requests that reach the app)"))),
    };
    Ok(LimitRule { pattern: pattern.to_string(), method, per_address, per_site, app_only })
}

/// Reads `[relay]`.
///
/// # Errors
///
/// `sdt-toml-*` for the first value that is wrong.
pub(crate) fn parse_relay(rd: &Rd<'_>) -> Result<Relay> {
    let mut relay = Relay::default();
    if let Some(alias) = rd.str_opt("alias")? {
        if !name_ok(alias, 32, false) {
            return Err(rd.fail("sdt-toml-value", "alias", format!("alias {alias:?} is 1 to 32 characters a-z, 0-9 or -, starting with a letter")));
        }
        relay.alias = alias.to_string();
    }
    if let Some(mode) = rd.str_opt("mode")? {
        relay.mode = match mode {
            "handles" => RelayMode::Handles,
            "text" => RelayMode::Text,
            other => return Err(rd.fail("sdt-toml-value", "mode", format!("mode = {other:?} is \"handles\" or \"text\""))),
        };
    }
    if let Some(secret_name) = rd.str_opt("secret_name")? {
        if !name_ok(secret_name, 64, true) {
            return Err(rd.fail("sdt-toml-value", "secret_name", format!("secret_name {secret_name:?} is written with A-Z, 0-9 and _, starting with a letter")));
        }
        relay.secret_name = secret_name.to_string();
    }
    let ranges: [(&str, u64, u64, &mut u64); 10] = [
        ("row_cap", 1, 100_000, &mut relay.row_cap),
        ("max_running", 1, 256, &mut relay.max_running),
        ("max_read_queue", 0, 16_384, &mut relay.max_read_queue),
        ("max_write_queue", 0, 4_096, &mut relay.max_write_queue),
        ("cache_ttl_s", 0, 3_600, &mut relay.cache_ttl_s),
        ("cache_max_mb", 0, 256, &mut relay.cache_max_mb),
        ("stmts_per_10s", 1, 100_000, &mut relay.stmts_per_10s),
        ("conns_per_token", 1, 128, &mut relay.conns_per_token),
        ("handles_cap", 1, 20_000, &mut relay.handles_cap),
        ("session_life_s", 1, 86_400, &mut relay.session_life_s),
    ];
    for (key, least, most, slot) in ranges {
        if let Some(number) = rd.int_opt(key, least, most)? {
            *slot = number;
        }
    }
    if let Some(allow_write) = rd.bool_opt("allow_write")? {
        relay.allow_write = allow_write;
    }
    Ok(relay)
}
