//! The side of the proxy: what azproxy does with the runner, in one place that is tested with the runner itself.
//!
//! - [`materialize_tree`] makes `tree/PATH` of a version folder, as hard links of the decoded files `f/NUMBER` (the bytes exist once),
//!   in the order of the `[files]` table of its `sdt.toml`. The files get mode 0640 and the group of the runner, so the runner reads
//!   them and nobody else does.
//! - [`Link`] is the call side of the socket: announce a version, switch, stop, restart, ask for the state and the log.
//! - [`relay`] passes one request of a visitor to the runner and the answer back. It sets the headers the app needs from what the
//!   proxy knows (the address of the visitor, https or http, the host), removes what the visitor must not decide ([`crate::passes`], and the cookies `azp-bucket`,
//!   `azp-clean`, `azp-preview` and `azp-fresh`), streams the body (a chunked body is sent on in chunks, counted against the limit of the site), and shows
//!   the page of the site for an answer that the runner made itself (it carries `X-Azrun-Refusal`).

use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    net::IpAddr,
    os::unix::{
        fs::{chown, DirBuilderExt, MetadataExt, PermissionsExt},
        net::UnixStream,
    },
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use azlin_sdt::{
    limits::Limits as SdtLimits,
    rng::{OsRng, Rng},
    sitemeta::{self, Mode as SdtMode, Options},
};
use serde_json::Value;

use crate::{
    bring::Brings,
    client::{self, Reply},
    forward::{is_own_header, FILE_HEADER, REFUSAL_HEADER, VERSION_HEADER},
    functions::{
        pool::{Call, Done, Failure},
        set::FunctionSet,
        wire,
    },
    http::{self, Framing, ReadError, Request},
    network::{Network, HEADER},
    plan::Announce,
    stands::Stands,
};

/// The most files `tree/` is made of.
const MAX_FILES: usize = 500_000;
/// The marker that says `tree/` is complete: a file next to it with the number of files.
const DONE_FILE: &str = "tree.done";

/// The group id of a group name, read from `/etc/group`.
#[must_use]
pub fn group_id(name: &str) -> Option<u32> {
    let text = fs::read_to_string("/etc/group").ok()?;
    text.lines().filter_map(|line| line.split(':').collect::<Vec<_>>().get(..3).map(<[&str]>::to_vec)).find(|parts| parts[0] == name).and_then(|parts| parts[2].parse().ok())
}

fn plain_components(path: &str) -> Result<Vec<&str>, String> {
    let parts: Vec<&str> = path.strip_prefix('/').ok_or_else(|| format!("the path {path:?} does not start with /"))?.split('/').collect();
    if parts.iter().any(|part| part.is_empty() || *part == "." || *part == ".." || part.contains('\0') || part.contains('\\')) {
        return Err(format!("the path {path:?} has an empty, . or .. part"));
    }
    Ok(parts)
}

/// Gives the files the runner reads (`sdt.toml`, `tree/`, the folder of the version) the group and the modes that [`materialize`] gives
/// them, where they are not so any more: a change of the owner of the whole folder of the proxy, or a copy from a backup, takes the group
/// away while `tree.done` still stands. What is as wanted is left alone. A link is never followed. Returns how many were set.
///
/// # Errors
///
/// A sentence for a file that cannot be read or set.
pub fn heal_shares(version_dir: &Path, group: u32) -> Result<usize, String> {
    let mut healed = 0usize;
    let mut look = |path: &Path, meta: &fs::Metadata| -> Result<(), String> {
        let mode = if meta.is_dir() { 0o750 } else { 0o640 };
        if meta.gid() == group && meta.permissions().mode() & 0o777 == mode {
            return Ok(());
        }
        chown(path, None, Some(group)).map_err(|error| format!("{}: the group cannot be set: {error}", path.display()))?;
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).map_err(|error| format!("{}: {error}", path.display()))?;
        healed += 1;
        Ok(())
    };
    let meta_file = version_dir.join("sdt.toml");
    if let Ok(meta) = fs::symlink_metadata(&meta_file) {
        if meta.is_file() {
            look(&meta_file, &meta)?;
        }
    }
    let tree = version_dir.join("tree");
    let meta = fs::symlink_metadata(&tree).map_err(|error| format!("{}: {error}", tree.display()))?;
    look(&tree, &meta)?;
    let mut pending = vec![tree];
    let mut seen = 0usize;
    while let Some(folder) = pending.pop() {
        for entry in fs::read_dir(&folder).map_err(|error| format!("{}: {error}", folder.display()))? {
            let entry = entry.map_err(|error| format!("{}: {error}", folder.display()))?;
            seen += 1;
            if seen > MAX_FILES * 2 {
                return Err(format!("{} has more than {} entries", version_dir.display(), MAX_FILES * 2));
            }
            // `DirEntry::metadata` does not follow a link.
            let meta = entry.metadata().map_err(|error| format!("{}: {error}", entry.path().display()))?;
            if meta.is_dir() {
                look(&entry.path(), &meta)?;
                pending.push(entry.path());
            } else if meta.is_file() {
                look(&entry.path(), &meta)?;
            }
        }
    }
    let meta = fs::metadata(version_dir).map_err(|error| format!("{}: {error}", version_dir.display()))?;
    look(version_dir, &meta)?;
    Ok(healed)
}

/// Makes `tree/` of a version folder from the decoded files `f/N`: `names` are the entries of `[files]` that start with `files`, in
/// the order of the table, so the N-th name is the file `f/N`. A folder that has its tree already keeps it, and with `group` its files are
/// looked at ([`heal_shares`]). With `group` the
/// folders get mode 0750 and the files 0640 in that group. Returns the number of files.
///
/// # Errors
///
/// A sentence for a name that is no plain path, a file `f/N` that is missing, or a folder that cannot be written.
pub fn materialize(version_dir: &Path, names: &[String], group: Option<u32>) -> Result<usize, String> {
    let tree = version_dir.join("tree");
    let done = version_dir.join(DONE_FILE);
    if tree.is_dir() && done.is_file() {
        if let Some(group) = group {
            heal_shares(version_dir, group)?;
        }
        return Ok(names.len());
    }
    if names.len() > MAX_FILES {
        return Err(format!("the version has {} files and tree/ is made of at most {MAX_FILES}", names.len()));
    }
    let partial = version_dir.join("tree.partial");
    if partial.exists() {
        fs::remove_dir_all(&partial).map_err(|error| format!("{}: {error}", partial.display()))?;
    }
    if tree.exists() {
        fs::remove_dir_all(&tree).map_err(|error| format!("{}: {error}", tree.display()))?;
    }
    let share = |path: &Path, mode: u32| -> Result<(), String> {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).map_err(|error| format!("{}: {error}", path.display()))?;
        if let Some(gid) = group {
            chown(path, None, Some(gid)).map_err(|error| format!("{}: the group cannot be set: {error}", path.display()))?;
        }
        Ok(())
    };
    fs::DirBuilder::new().recursive(true).mode(0o750).create(&partial).map_err(|error| format!("{}: {error}", partial.display()))?;
    share(&partial, 0o750)?;
    let mut made: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    for (number, name) in names.iter().enumerate() {
        let path = name.strip_prefix("files").ok_or_else(|| format!("the entry {name:?} of [files] is no file of the site"))?;
        let parts = plain_components(path)?;
        let source = version_dir.join("f").join(number.to_string());
        if !source.is_file() {
            return Err(format!("{} is missing: the version was not decoded to the end", source.display()));
        }
        let mut folder = partial.clone();
        for part in &parts[..parts.len() - 1] {
            folder.push(part);
            if made.insert(folder.clone()) {
                fs::DirBuilder::new().mode(0o750).create(&folder).map_err(|error| format!("{}: {error}", folder.display()))?;
                share(&folder, 0o750)?;
            }
        }
        let target = folder.join(parts[parts.len() - 1]);
        if fs::hard_link(&source, &target).is_err() {
            fs::copy(&source, &target).map_err(|error| format!("{}: {error}", target.display()))?;
        }
        share(&target, 0o640)?;
    }
    fs::rename(&partial, &tree).map_err(|error| format!("{}: {error}", tree.display()))?;
    let meta = version_dir.join("sdt.toml");
    if meta.is_file() {
        share(&meta, 0o640)?;
    }
    share(version_dir, 0o750)?;
    fs::write(&done, format!("{}\n", names.len())).map_err(|error| format!("{}: {error}", done.display()))?;
    Ok(names.len())
}

/// [`materialize`] for a version folder that has its `sdt.toml` (a file made by `azproxy package`): the names come from its `[files]`.
///
/// # Errors
///
/// A sentence when the `sdt.toml` cannot be read, is not the built form, or [`materialize`] fails.
pub fn materialize_tree(version_dir: &Path, program_version: &str, group: Option<u32>) -> Result<usize, String> {
    let file = version_dir.join("sdt.toml");
    let text = fs::read_to_string(&file).map_err(|error| format!("{}: {error}", file.display()))?;
    let meta = sitemeta::parse(&text, &Options { mode: SdtMode::Built, program_version: program_version.to_string() }, &SdtLimits::default()).map_err(|error| error.to_string())?;
    let generated = meta.generated.ok_or("sdt.toml has no tables of azproxy package")?;
    let names: Vec<String> = generated.files.iter().filter(|(name, _)| name.starts_with("files")).map(|(name, _)| name.clone()).collect();
    materialize(version_dir, &names, group)
}

/// The runner did not answer a call of a server function.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoAnswer {
    /// The call was sent: nobody knows whether the function ran, so it is not sent again.
    pub sent: bool,
    pub why: String,
}

/// The calls to a runner, about the sites of one network.
#[derive(Clone, Debug)]
pub struct Link {
    socket: PathBuf,
    network: Network,
}

fn checked(reply: &Reply) -> Result<Value, String> {
    if reply.status == 200 {
        return reply.json();
    }
    let sentence = reply.json().ok().and_then(|value| value.get("error").and_then(Value::as_str).map(str::to_string)).unwrap_or_else(|| reply.text().trim().to_string());
    Err(format!("the runner answered {}: {sentence}", reply.status))
}

/// What became of an order that was handed to the runner; the sentences hold no value of it.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Handed {
    /// The runner has it: its state says how it goes on. An order that comes twice is one.
    Taken,
    /// It is no order for this version, and will never be.
    Refused(String),
    /// The runner has no version that takes it now.
    NotNow(String),
    /// The call did not come through, or its answer did not: the order is given again.
    NoAnswer(String),
}

impl Link {
    #[must_use]
    pub fn new(socket: impl Into<PathBuf>, network: Network) -> Link {
        Link { socket: socket.into(), network }
    }

    /// The same runner about the sites of another network of this server.
    #[must_use]
    pub fn about(&self, network: Network) -> Link {
        Link { socket: self.socket.clone(), network }
    }

    /// The header with the name of the network, for a request that is written by hand.
    #[must_use]
    pub fn header(&self) -> (&'static str, &str) {
        (HEADER, self.network.as_str())
    }

    /// The network whose sites it calls about.
    #[must_use]
    pub fn network(&self) -> &Network {
        &self.network
    }

    fn get(&self, target: &str) -> Result<Reply, String> {
        client::get(&self.socket, &self.network, target)
    }

    fn post(&self, target: &str, body: &str) -> Result<Reply, String> {
        client::post_json(&self.socket, &self.network, target, body)
    }

    #[must_use]
    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// Whether the runner takes calls.
    #[must_use]
    pub fn alive(&self) -> bool {
        client::get_of_all(&self.socket, "/v1/health").is_ok_and(|reply| reply.status == 200)
    }

    /// Announces a version.
    ///
    /// # Errors
    ///
    /// The sentence of the runner or of the socket.
    pub fn announce(&self, call: &Announce) -> Result<Value, String> {
        checked(&self.post("/v1/version", &call.to_json())?)
    }

    /// Hands over an order of the owner: the setup of a site, or a new password.
    pub fn set_up(&self, order: &crate::setup::Order) -> Handed {
        let reply = match self.post("/v1/setup", &order.to_json()) {
            Ok(reply) => reply,
            Err(why) => return Handed::NoAnswer(why),
        };
        match (reply.status, checked(&reply)) {
            (_, Ok(_)) => Handed::Taken,
            (400, Err(why)) => Handed::Refused(why),
            (_, Err(why)) => Handed::NotNow(why),
        }
    }

    /// Announces the server functions of a version.
    ///
    /// # Errors
    ///
    /// The sentence of the runner or of the socket.
    pub fn announce_functions(&self, set: &FunctionSet) -> Result<Value, String> {
        checked(&self.post("/v1/functions", &set.to_json())?)
    }

    /// Ends the sandboxes that stand by for a version.
    ///
    /// # Errors
    ///
    /// The sentence of the runner or of the socket.
    pub fn stop_functions(&self, site: &str, version: u64) -> Result<Value, String> {
        self.target("functions/stop", site, version)
    }

    /// Runs one call of a server function and waits for its end.
    ///
    /// # Errors
    ///
    /// The outer one is [`NoAnswer`]: it says whether the function may have run.
    pub fn call_function(&self, call: &Call<'_>) -> Result<Result<Done, Failure>, NoAnswer> {
        let stream = client::connect(&self.socket).map_err(|why| NoAnswer { sent: false, why })?;
        let lost = |why: String| NoAnswer { sent: true, why };
        // The runner itself keeps the time; this is for one that hangs.
        let wait = call.until.saturating_duration_since(std::time::Instant::now()) + Duration::from_secs(5);
        let reply = client::call_on(stream, &self.socket, "POST", "/v1/call", &[("Content-Type", "application/octet-stream"), (HEADER, self.network.as_str())], &wire::write_call(call), wait).map_err(lost)?;
        if reply.status == 503 {
            // The call never ran.
            return Ok(Err(Failure::Busy { retry_after_s: reply.header("Retry-After").and_then(|text| text.parse().ok()).unwrap_or(2) }));
        }
        if reply.status != 200 {
            return checked(&reply).and(Err("the runner gave no answer".to_string())).map_err(lost);
        }
        wire::read_result(&reply.body).map_err(lost)
    }

    fn target(&self, verb: &str, site: &str, version: u64) -> Result<Value, String> {
        let body = serde_json::json!({ "site": site, "version": version }).to_string();
        checked(&self.post(&format!("/v1/{verb}"), &body)?)
    }

    /// Makes a ready version the live one.
    ///
    /// # Errors
    ///
    /// The sentence of the runner or of the socket.
    pub fn switch(&self, site: &str, version: u64) -> Result<Value, String> {
        self.target("switch", site, version)
    }

    /// Stops a version.
    ///
    /// # Errors
    ///
    /// The sentence of the runner or of the socket.
    pub fn stop(&self, site: &str, version: u64) -> Result<Value, String> {
        self.target("stop", site, version)
    }

    /// Stops a version, by a call to a runner that answers within `wait`.
    ///
    /// # Errors
    ///
    /// The sentence of the runner or of the socket.
    pub fn stop_within(&self, site: &str, version: u64, wait: Duration) -> Result<(), String> {
        self.post_within("/v1/stop", &serde_json::json!({ "site": site, "version": version }), wait).map(drop)
    }

    /// Ends the process of a version and starts it again.
    ///
    /// # Errors
    ///
    /// The sentence of the runner or of the socket.
    pub fn restart(&self, site: &str, version: u64) -> Result<Value, String> {
        self.target("restart", site, version)
    }

    /// The state of the runner, or of one site.
    ///
    /// # Errors
    ///
    /// The sentence of the runner or of the socket.
    pub fn state(&self, site: Option<&str>) -> Result<Value, String> {
        checked(&self.get(&site.map_or_else(|| "/v1/state".to_string(), |site| format!("/v1/state?site={site}")))?)
    }

    fn get_within(&self, target: &str, wait: Duration) -> Result<Value, String> {
        checked(&client::call(&self.socket, "GET", target, &[(HEADER, self.network.as_str())], &[], wait)?)
    }

    fn post_within(&self, target: &str, body: &Value, wait: Duration) -> Result<Value, String> {
        checked(&client::call(&self.socket, "POST", target, &[("Content-Type", "application/json"), (HEADER, self.network.as_str())], body.to_string().as_bytes(), wait)?)
    }

    /// Has the files of a site come over from `from`, an earlier network of this server, and says how that stands
    /// ([`crate::networks::Networks::bring`]).
    ///
    /// # Errors
    ///
    /// The sentence of the runner or of the socket: then nobody knows.
    pub fn bring(&self, site: &str, from: &Network, wait: Duration) -> Result<Brings, String> {
        let said = self.post_within("/v1/bring", &serde_json::json!({ "site": site, "from": from.as_str() }), wait)?;
        Brings::from_json(&said).ok_or_else(|| "the runner does not say how the files come over".to_string())
    }

    /// The state of the runner, from one that answers within `wait`.
    ///
    /// # Errors
    ///
    /// The sentence of the runner or of the socket.
    pub fn state_within(&self, wait: Duration) -> Result<Value, String> {
        self.get_within("/v1/state", wait)
    }

    /// Whether the persistent folder `folder` of a site holds a file.
    ///
    /// # Errors
    ///
    /// The sentence of the runner or of the socket: then nobody knows.
    pub fn has_files(&self, site: &str, folder: &str, wait: Duration) -> Result<bool, String> {
        self.get_within(&format!("/v1/has-files?site={site}&folder={folder}"), wait)?["files"].as_bool().ok_or_else(|| "the runner does not say whether the folder holds files".to_string())
    }

    /// Pauses every job of a site for `seconds`, also of a version that starts later; 0 ends it.
    ///
    /// # Errors
    ///
    /// The sentence of the runner or of the socket.
    pub fn pause_jobs(&self, site: &str, seconds: u64, wait: Duration) -> Result<(), String> {
        self.post_within("/v1/pause-jobs", &serde_json::json!({ "site": site, "seconds": seconds }), wait).map(drop)
    }

    /// Leaves the jobs on a clock of a site to another server for `seconds`; 0 takes them back.
    ///
    /// # Errors
    ///
    /// The sentence of the runner or of the socket.
    pub fn hold_jobs(&self, site: &str, seconds: u64, wait: Duration) -> Result<(), String> {
        self.post_within("/v1/hold-jobs", &serde_json::json!({ "site": site, "seconds": seconds }), wait).map(drop)
    }

    /// The last lines of the log of a site.
    ///
    /// # Errors
    ///
    /// The sentence of the runner or of the socket.
    pub fn logs(&self, site: &str, lines: usize) -> Result<String, String> {
        let reply = self.get(&format!("/v1/logs?site={site}&lines={lines}"))?;
        if reply.status == 200 {
            Ok(reply.text())
        } else {
            checked(&reply).map(|_| String::new())
        }
    }
}

/// The address in place of a visitor's for a request that the proxy makes itself, for a page that everybody gets: one that is reserved for examples
/// and belongs to nobody. Nothing of any visitor is in such a request.
pub const RENDERER: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(192, 0, 2, 1));
/// The address that the app sees for a visitor whose own one is not known: `X-Forwarded-For: 0.0.0.0`. With `127.0.0.1` many an app would take a
/// stranger for the person at this computer, and show him its debug page or let him in without a password.
pub const UNKNOWN: IpAddr = IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED);
/// The header that says so to the app ([`crate::phpwire`]). A visitor who sends it does not get through with it.
pub static EVERYBODY: &str = "X-Azproxy-Everybody";

/// The header with the name of a request: 20 letters and digits that are drawn by lot and good until it ends. The relay knows from it whose answers the
/// app gets ([`crate::phpwire`]).
pub static AHEAD: &str = "X-Azproxy-Ahead";
/// Says that the request may wait for an app that starts ([`Visit::patient`]).
pub static PATIENT: &str = "X-Azrun-Patient";
/// The seconds of [`Visit::pause`], for a request with a body.
pub static PAUSE: &str = "X-Azrun-Pause";

/// The time that the proxy gives the body of `request`, as the runner reads it from the head. `None` when the head does not say it in whole seconds.
#[must_use]
pub fn pause_of(request: &Request) -> Option<Duration> {
    request.header(PAUSE)?.parse().ok().map(Duration::from_secs)
}

/// What the proxy knows about one request of a visitor.
#[derive(Clone, Copy)]
pub struct Visit<'a> {
    pub site: &'a str,
    /// The version to ask for (a preview), or the live one.
    pub version: Option<u64>,
    pub peer: IpAddr,
    pub https: bool,
    /// The most bytes of the request body (`body_mb` of the site).
    pub body_cap: u64,
    /// How long the proxy waits for the runner to answer (`request_seconds` of the site and a margin).
    pub wait: Duration,
    /// The longest pause in the body of the request (`read-seconds` of the proxy). It goes to the runner with the request, so that both end a body at
    /// the same moment: at 60, an upload that stops for 45 seconds and then goes on arrives whole.
    pub pause: Duration,
    /// Headers of the site that are added to the answer (`[[header]]`).
    pub add_headers: &'a [(String, String)],
    /// The page the site shows when the runner cannot serve (its `error_503`).
    pub error_page: Option<&'a [u8]>,
    /// The name of the request at the relay of the database, when something is asked ahead for it.
    pub ahead: Option<&'a str>,
    /// No other server can take the request: while the app starts, the runner lets it wait a moment instead of turning it away.
    pub patient: bool,
}

/// Where the content of an answer is from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Content {
    /// The app made it, or nobody knows better: a refusal, an answer of another server.
    Made,
    /// The runner took a file from a folder that the app writes to, and did not ask the app.
    Folder,
}

/// How a relayed request ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Relayed {
    pub status: u16,
    /// The bytes of the answer body that went to the visitor.
    pub bytes: u64,
    /// The answer was made by the runner (a refusal), not by the app.
    pub refused: bool,
    pub content: Content,
    /// The body of the request was read to its end.
    pub body_read: bool,
    /// The version that answered. `None` for a refusal and from a runner of an earlier version.
    pub version: Option<u64>,
    /// The answer came to its end. One that did not may be kept for nobody else, and the visitor's connection is broken off, not closed.
    pub whole: bool,
}

/// The Cookie header without the cookies of the proxy; `None` when none is left.
fn clean_cookies(request: &Request) -> Option<String> {
    let kept: Vec<&str> = request
        .headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("cookie"))
        .flat_map(|(_, value)| value.split(';'))
        .map(str::trim)
        .filter(|cookie| !cookie.is_empty() && !["azp-bucket", "azp-clean", "azp-preview", "azp-fresh"].contains(&cookie.split('=').next().unwrap_or("").trim()))
        .collect();
    if kept.is_empty() {
        None
    } else {
        Some(kept.join("; "))
    }
}

fn new_request_id() -> String {
    let mut bytes = [0u8; 16];
    let mut random = OsRng;
    if random.fill(&mut bytes).is_err() {
        bytes[..8].copy_from_slice(&crate::logs::now().to_le_bytes());
        bytes[8..12].copy_from_slice(&std::process::id().to_le_bytes());
    }
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The head of the request that goes to the runner. `body` is the framing of the body that follows.
fn runner_head(request: &Request, network: &Network, visit: &Visit<'_>, body: &Framing) -> String {
    let host = request.header("Host").unwrap_or("").to_string();
    let mut head = format!("{} {} HTTP/1.1\r\n", request.method, request.target);
    head.push_str(&format!("Host: {host}\r\n"));
    for (name, value) in &request.headers {
        if crate::passes::passes(name, request) && !value.contains(['\r', '\n', '\0']) {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
    }
    if let Some(cookies) = clean_cookies(request) {
        head.push_str(&format!("Cookie: {cookies}\r\n"));
    }
    let accepts_gzip = request.headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case("accept-encoding")).any(|(_, value)| value.split(',').any(|item| item.trim().split(';').next().is_some_and(|coding| coding.trim().eq_ignore_ascii_case("gzip"))));
    if accepts_gzip {
        head.push_str("Accept-Encoding: gzip\r\n");
    }
    head.push_str(&format!("X-Forwarded-Proto: {}\r\nX-Forwarded-For: {}\r\nX-Forwarded-Host: {host}\r\n", if visit.https { "https" } else { "http" }, visit.peer));
    head.push_str(&format!("X-Request-Id: {}\r\n{HEADER}: {network}\r\nX-Azrun-Site: {}\r\n", new_request_id(), visit.site));
    if let Some(version) = visit.version {
        head.push_str(&format!("X-Azrun-Version: {version}\r\n"));
    }
    if let Some(name) = visit.ahead {
        head.push_str(&format!("{AHEAD}: {name}\r\n"));
    }
    if visit.patient {
        head.push_str(&format!("{PATIENT}: 1\r\n"));
    }
    if visit.peer == RENDERER {
        head.push_str(&format!("{EVERYBODY}: 1\r\n"));
    }
    if *body != Framing::None {
        head.push_str(&format!("{PAUSE}: {}\r\n", visit.pause.as_secs()));
    }
    match body {
        Framing::None => {}
        Framing::Fixed(length) => head.push_str(&format!("Content-Length: {length}\r\n")),
        Framing::Chunked => head.push_str("Transfer-Encoding: chunked\r\n"),
    }
    head.push_str("Connection: close\r\n\r\n");
    head
}

/// The body of the visitor, which is waited for as long as `visit` says.
fn body_of<'a, R: BufRead, C: Fn() -> Instant>(reader: &'a mut R, visit: &Visit<'_>, now: C) -> http::Paced<'a, R, C> {
    http::Paced::new(reader, visit.pause, now)
}

fn refuse(writer: &mut dyn Write, status: u16, text: &str, retry_after: Option<u64>, visit: &Visit<'_>) -> Relayed {
    match visit.error_page {
        Some(page) if matches!(status, 502..=504) => {
            let mut headers = vec![("Content-Type", "text/html; charset=utf-8".to_string()), ("Cache-Control", "no-store".to_string())];
            if let Some(seconds) = retry_after {
                headers.push(("Retry-After", seconds.to_string()));
            }
            let _ = http::write_answer(writer, status, &headers, page);
        }
        _ => {
            let _ = http::write_text(writer, status, text, retry_after);
        }
    }
    Relayed { status, bytes: 0, refused: true, content: Content::Made, body_read: false, whole: true, version: None }
}

/// Passes one request of a visitor to the runner and writes the answer to `writer`. `reader` holds the body of the request.
pub fn relay<R: BufRead>(link: &Link, request: &Request, reader: &mut R, writer: &mut dyn Write, visit: &Visit<'_>) -> Relayed {
    relay_as(false, link, request, reader, writer, visit)
}

/// [`relay`] for a caller that can ask another server when this one refuses: an answer that the runner (or this function) made itself is
/// plain text with the header `X-Azrun-Refusal`, never the page of the site, so the caller knows it by its head.
pub fn relay_marked<R: BufRead>(link: &Link, request: &Request, reader: &mut R, writer: &mut dyn Write, visit: &Visit<'_>) -> Relayed {
    relay_as(true, link, request, reader, writer, visit)
}

/// The answer for a visitor whose request no server could run: the page of the site for a 502, 503 or 504, else the text.
pub fn refuse_visitor(writer: &mut dyn Write, status: u16, text: &str, retry_after: Option<u64>, visit: &Visit<'_>) -> Relayed {
    refuse(writer, status, text, retry_after, visit)
}

#[allow(clippy::too_many_arguments)]
fn refuse_as(marked: bool, writer: &mut dyn Write, status: u16, text: &str, retry_after: Option<u64>, visit: &Visit<'_>, app: Stands) -> Relayed {
    if !marked {
        return refuse(writer, status, text, retry_after, visit);
    }
    let mut headers = vec![("Content-Type", "text/plain; charset=utf-8".to_string()), (REFUSAL_HEADER, app.word().to_string())];
    if let Some(seconds) = retry_after {
        headers.push(("Retry-After", seconds.to_string()));
    }
    let _ = http::write_answer(writer, status, &headers, text.as_bytes());
    Relayed { status, bytes: 0, refused: true, content: Content::Made, body_read: false, whole: true, version: None }
}

fn relay_as<R: BufRead>(marked: bool, link: &Link, request: &Request, reader: &mut R, writer: &mut dyn Write, visit: &Visit<'_>) -> Relayed {
    if !crate::plan::host_ok(visit.site) || request.target.bytes().any(|byte| byte <= b' ' || byte == 0x7f) || request.method.is_empty() || !request.method.bytes().all(|byte| byte.is_ascii_uppercase()) {
        return refuse_as(marked, writer, 400, "the request has a method, a target or a site that cannot be passed on", None, visit, Stands::NotKnown);
    }
    let framing = match http::framing(&request.headers) {
        Ok(framing) => framing,
        Err(why) => return refuse_as(marked, writer, 400, why, None, visit, Stands::NotKnown),
    };
    if matches!(framing, Framing::Fixed(length) if length > visit.body_cap) {
        return refuse_as(marked, writer, 413, &format!("the body is over {} MiB, the limit of this site", visit.body_cap / (1024 * 1024)), None, visit, Stands::NotKnown);
    }
    let Ok(stream) = UnixStream::connect(link.socket()) else {
        return refuse_as(marked, writer, 503, "the app runner does not answer: try again in a moment", Some(5), visit, Stands::NotKnown);
    };
    let _ = stream.set_read_timeout(Some(visit.wait));
    let _ = stream.set_write_timeout(Some(visit.wait));
    let Ok(mut out) = stream.try_clone() else { return refuse_as(marked, writer, 503, "the app runner does not answer: try again in a moment", Some(5), visit, Stands::NotKnown) };
    if framing != Framing::None && request.header("Expect").is_some_and(|value| value.eq_ignore_ascii_case("100-continue")) {
        let _ = writer.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
        let _ = writer.flush();
    }
    if out.write_all(runner_head(request, &link.network, visit, &framing).as_bytes()).is_err() {
        return refuse_as(marked, writer, 503, "the app runner closed the connection: try again in a moment", Some(5), visit, Stands::NotKnown);
    }
    let mut body = body_of(reader, visit, Instant::now);
    let sent = match framing {
        Framing::None => Ok(()),
        Framing::Fixed(length) => http::copy_fixed(&mut body, length, &mut out),
        Framing::Chunked => {
            let mut chunks = http::Chunks::new(&mut out);
            http::read_chunked(&mut body, visit.body_cap, &mut chunks).and_then(|_| chunks.end().map_err(ReadError::Io))
        }
    };
    match sent {
        Ok(()) => {}
        Err(ReadError::BodyTooLarge) => return refuse_as(marked, writer, 413, &format!("the body is over {} MiB, the limit of this site", visit.body_cap / (1024 * 1024)), None, visit, Stands::NotKnown),
        Err(ReadError::Bad(why)) => return refuse_as(marked, writer, 400, why, None, visit, Stands::NotKnown),
        Err(error) if error.is_timeout() => return refuse_as(marked, writer, 408, "the body of the request did not arrive in time", None, visit, Stands::NotKnown),
        Err(_) => return refuse_as(marked, writer, 503, "the app runner closed the connection: try again in a moment", Some(5), visit, Stands::NotKnown),
    }
    let mut answers = BufReader::new(stream);
    let answer = match http::read_answer(&mut answers, 64 * 1024) {
        Ok(answer) => answer,
        Err(error) if error.is_timeout() => return refuse_as(marked, writer, 504, "the app did not answer in time", Some(30), visit, Stands::NotKnown),
        Err(_) => return refuse_as(marked, writer, 502, "the app runner gave no answer", Some(5), visit, Stands::NotKnown),
    };
    let refused = answer.header(REFUSAL_HEADER).map(Stands::of_word);
    let version = answer.header(VERSION_HEADER).and_then(|value| value.parse().ok());
    let content = if answer.header(FILE_HEADER).is_some() { Content::Folder } else { Content::Made };
    if let Some(app) = refused.filter(|_| marked || (visit.error_page.is_some() && matches!(answer.status, 502..=504))) {
        let retry = answer.header("Retry-After").and_then(|value| value.parse().ok());
        let mut text = String::new();
        let _ = answers.take(4096).read_to_string(&mut text);
        let mut relayed = refuse_as(marked, writer, answer.status, text.trim(), retry, visit, app);
        relayed.body_read = true;
        return relayed;
    }
    let mut head = format!("HTTP/1.1 {} {}\r\nConnection: close\r\n", answer.status, if answer.reason.is_empty() { http::reason(answer.status) } else { &answer.reason });
    // The proxy says who may keep the answer when it is for one visitor: what the app says for shared caches does not go beside it.
    let kept_by_proxy = visit.add_headers.iter().any(|(name, _)| name.eq_ignore_ascii_case("cache-control"));
    for (name, value) in &answer.headers {
        if ["connection", "keep-alive", "transfer-encoding"].iter().any(|own| name.eq_ignore_ascii_case(own)) || is_own_header(name) {
            continue;
        }
        if kept_by_proxy && (name.to_ascii_lowercase().ends_with("cache-control") || name.eq_ignore_ascii_case("surrogate-control") || name.eq_ignore_ascii_case("expires")) && !value.to_ascii_lowercase().contains("no-store") {
            continue;
        }
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    for (name, value) in visit.add_headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    if writer.write_all(head.as_bytes()).is_err() {
        return Relayed { status: answer.status, bytes: 0, refused: refused.is_some(), content, body_read: true, whole: false, version };
    }
    let mut sink = Counted { inner: writer, count: 0 };
    let copied = if request.method == "HEAD" || matches!(answer.status, 204 | 304) {
        Ok(())
    } else {
        match http::framing(&answer.headers) {
            Ok(Framing::Fixed(length)) => http::copy_fixed(&mut answers, length, &mut sink),
            Ok(Framing::Chunked) => http::read_chunked(&mut answers, u64::MAX, &mut sink).map(|_| ()),
            // An older runner ends such an answer with the connection, whole or not.
            Ok(Framing::None) => io::copy(&mut answers, &mut sink).map(|_| ()).map_err(ReadError::Io),
            Err(why) => Err(ReadError::Bad(why)),
        }
    };
    let whole = copied.is_ok() && sink.flush().is_ok();
    Relayed { status: answer.status, bytes: sink.count, refused: refused.is_some(), content, body_read: true, whole, version }
}

/// A writer that counts the bytes it passes on.
struct Counted<'a> {
    inner: &'a mut dyn Write,
    count: u64,
}

impl Write for Counted<'_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let written = self.inner.write(buffer)?;
        self.count += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(test)]
#[path = "bridge_test.rs"]
mod tests;
