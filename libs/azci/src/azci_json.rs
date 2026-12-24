//! `azci.json` at the top of a repository: what its jobs may reach, where its secrets may go, what stands in for an image.
//!
//! The file is optional. Whoever can commit writes it, so it can only ask: a line that opens something counts after the owner of this machine
//! has approved exactly that line (`azci_approve.rs`). What closes something counts at once. It names secrets and never holds a value.
//!
//! It is read strictly: a key that is not known is an error that names the nearest one, and so is a key that is there twice.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::Path,
};

use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

use crate::{docker_image::{self, Row}, own_limits::Limits};

/// The name of the file, at the top of the repository.
pub static NAME: &str = "azci.json";
/// The published schema, as `azci config schema` prints it.
pub static SCHEMA: &str = include_str!("azci_json.schema.json");
const LARGEST: u64 = 1 << 20;
const MOST_ROWS: usize = 1000;

/// Who answers the calls to GitHub.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Answer {
    /// azci, from the runs and the files of this machine.
    #[default]
    Local,
    /// GitHub itself, with the token of the user.
    GitHub,
}

/// The kinds of calls to GitHub that go to one place, reading and writing; `default`: the rest.
static KINDS: [&str; 8] = ["comments", "pull_requests", "issues", "labels", "releases", "runs", "statuses", "default"];
/// What a provider can be.
static PROVIDERS: [&str; 4] = ["gitlab", "forgejo", "gitea", "github"];

/// Where a redirect leads: `https://HOST[:PORT]/PATH`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Target {
    pub host: String,
    pub port: u16,
    /// Without a slash at its end; empty for the top.
    pub path: String,
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let port = if self.port == 443 { String::new() } else { format!(":{}", self.port) };
        write!(f, "https://{}{port}{}", self.host, self.path)
    }
}

/// Where the pages of the repository go. azci signs a deploy itself, outside of the job: the job never holds the key.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Deploy {
    /// The network of the site, for the person who reads it: the key goes to the servers that the name of the site has.
    pub network: Option<String>,
    pub site: String,
    /// The name of the secret that holds the key.
    pub secret: String,
    pub how: How,
}

/// What becomes of the pages at the site.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum How {
    /// A version that a browser with its link sees.
    Preview,
    /// A version that waits for the yes of its owner.
    Ask,
    Live,
}

impl How {
    pub fn word(self) -> &'static str {
        match self {
            How::Preview => "preview",
            How::Ask => "ask",
            How::Live => "live",
        }
    }
}

/// One thing that the file asks for. Its line is what a person reads and approves.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Ask {
    /// Any public host, for the jobs that hold no secret.
    Open,
    Allow { host: String, classical: bool },
    Redirect { from: String, to: Target },
    Github(Answer),
    MayGo { secret: String, host: String },
    From { secret: String, store: String, name: String },
    InJob(String),
    Deploy(Deploy),
    /// More of the machine for a native job than the little that every one gets.
    Native(Limits),
    /// The result of each run beside its commit, on the server of the repository.
    CommitStatus,
    /// A job passes although azci leaves this step of it out.
    Without { step: String, job: Option<String>, file: Option<String> },
}

impl fmt::Display for Ask {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Ask::Open => write!(f, "any public host, for jobs without a secret"),
            Ask::Allow { host, classical: false } => write!(f, "reach {host}"),
            Ask::Allow { host, classical: true } => write!(f, "reach {host}, also without a post-quantum key exchange"),
            Ask::Redirect { from, to } => write!(f, "send {from} to {to}"),
            Ask::Github(Answer::Local) => write!(f, "azci answers for GitHub"),
            Ask::Github(Answer::GitHub) => write!(f, "GitHub itself answers, with your token"),
            Ask::MayGo { secret, host } => write!(f, "send the secret {secret} to {host}"),
            Ask::From { secret, store, name } => write!(f, "take the secret {secret} from the store {store}, where it is {name}"),
            Ask::InJob(secret) => write!(f, "give the job the value of the secret {secret}; its steps have no network"),
            Ask::Deploy(to) => {
                let on = to.network.as_ref().map(|network| format!(" on {network}")).unwrap_or_default();
                let how = match to.how {
                    How::Preview => "as a preview",
                    How::Ask => "where a version waits for a yes",
                    How::Live => "live at once",
                };
                write!(f, "publish the pages to {}{on}, signed with {}, {how}", to.site, to.secret)
            }
            Ask::Native(limits) => write!(f, "give a native job {} processors, {} MB of memory, {} MB of disk and {} minutes", limits.cpus, limits.memory, limits.disk, limits.minutes),
            Ask::CommitStatus => write!(f, "write the result of each run beside its commit, on the server of the repository"),
            Ask::Without { step, job, file } => {
                let job = job.as_ref().map_or_else(|| "of any job".to_string(), |job| format!("of the job {job}"));
                let file = file.as_ref().map(|file| format!(" in {file}")).unwrap_or_default();
                write!(f, "pass although the step {step:?} {job}{file} is left out here, when it only sends something away")
            }
        }
    }
}

/// The file, read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct File {
    pub asks: BTreeSet<Ask>,
    /// The secrets that the file says something about in `may_go_to`, also with no host: the job gets a stand-in for them.
    pub stand_ins: BTreeSet<String>,
    /// The rows of the images, the first that fits decides.
    pub images: Vec<Row>,
    /// `hooks`: the scripts of the repository for the end of a job, by the event (`finish`), as paths below its top. One runs once its owner trusts it.
    pub hooks: BTreeMap<String, String>,
    /// `pages.artifact`: the pages become one signed file (`sdt`) or stay a folder.
    pub pages_folder: bool,
}

/// A JSON value whose objects have no key twice.
struct Strict(Value);

impl<'de> de::Deserialize<'de> for Strict {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Strict, D::Error> {
        struct Reads;
        impl<'de> Visitor<'de> for Reads {
            type Value = Strict;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON value")
            }
            fn visit_bool<E>(self, value: bool) -> Result<Strict, E> {
                Ok(Strict(Value::Bool(value)))
            }
            fn visit_i64<E>(self, value: i64) -> Result<Strict, E> {
                Ok(Strict(value.into()))
            }
            fn visit_u64<E>(self, value: u64) -> Result<Strict, E> {
                Ok(Strict(value.into()))
            }
            fn visit_f64<E>(self, value: f64) -> Result<Strict, E> {
                Ok(Strict(value.into()))
            }
            fn visit_str<E>(self, value: &str) -> Result<Strict, E> {
                Ok(Strict(Value::String(value.to_string())))
            }
            fn visit_unit<E>(self) -> Result<Strict, E> {
                Ok(Strict(Value::Null))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut from: A) -> Result<Strict, A::Error> {
                let mut out = Vec::new();
                while let Some(Strict(value)) = from.next_element()? {
                    out.push(value);
                }
                Ok(Strict(Value::Array(out)))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut from: A) -> Result<Strict, A::Error> {
                let mut out = Map::new();
                while let Some((key, Strict(value))) = from.next_entry::<String, Strict>()? {
                    if out.contains_key(&key) {
                        return Err(de::Error::custom(format!("{key:?} is there twice")));
                    }
                    out.insert(key, value);
                }
                Ok(Strict(Value::Object(out)))
            }
        }
        from.deserialize_any(Reads)
    }
}

/// How many letters have to be changed, put in or left out to make one word of the other.
pub fn distance(one: &str, other: &str) -> usize {
    let other: Vec<char> = other.chars().take(256).collect();
    let mut row: Vec<usize> = (0..=other.len()).collect();
    for (at, a) in one.chars().take(256).enumerate() {
        let mut before = row[0];
        row[0] = at + 1;
        for (k, b) in other.iter().enumerate() {
            let up = row[k + 1];
            row[k + 1] = (before + usize::from(a != *b)).min(up + 1).min(row[k] + 1);
            before = up;
        }
    }
    row[other.len()]
}

/// The keys of an object, each one of `known`.
fn object<'a>(value: &'a Value, place: &str, known: &[&str]) -> Result<&'a Map<String, Value>, String> {
    let found = value.as_object().ok_or_else(|| format!("{place} is an object, {{ ... }}"))?;
    for key in found.keys() {
        if !known.contains(&key.as_str()) {
            let near = known.iter().filter(|word| !word.starts_with('$')).min_by_key(|word| distance(key, word)).copied().unwrap_or("");
            let shown = crate::textfmt::cut(&key.replace(char::is_control, "?"), 60);
            let help = if distance(key, near) <= 1 + near.len() / 3 { format!("is it {near:?}?") } else { format!("known are {}", known.join(", ")) };
            return Err(format!("{place} has no {shown:?}: {help}"));
        }
    }
    Ok(found)
}

fn text<'a>(value: &'a Value, place: &str) -> Result<&'a str, String> {
    value.as_str().filter(|text| !text.is_empty() && text.len() <= 1000 && !text.contains(char::is_control)).ok_or_else(|| format!("{place} is one line of text"))
}

fn needed<'a>(map: &'a Map<String, Value>, key: &str, place: &str) -> Result<&'a str, String> {
    text(map.get(key).ok_or_else(|| format!("{place} needs {key:?}"))?, &format!("{place}.{key}"))
}

/// One word out of a list of words.
fn one_of<'a>(value: &str, place: &str, words: &[&'a str]) -> Result<&'a str, String> {
    words.iter().find(|word| **word == value).copied().ok_or_else(|| format!("{place} is {}", words.iter().map(|word| format!("{word:?}")).collect::<Vec<_>>().join(" or ")))
}

/// Whether a text is the name of a public host: at least two parts, and its last part no number.
pub fn is_host(name: &str) -> bool {
    let part = |text: &str| !text.is_empty() && text.len() <= 63 && !text.starts_with('-') && !text.ends_with('-') && text.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
    name.len() <= 253 && name.contains('.') && name.split('.').all(part) && name.rsplit('.').next().is_some_and(|last| last.bytes().any(|b| b.is_ascii_lowercase()))
}

/// A host as the file names it: a name, or `*.` and a name of two parts at least for every name under it.
fn host(value: &Value, place: &str) -> Result<String, String> {
    let name = text(value, place)?.to_ascii_lowercase();
    let shown = crate::textfmt::cut(&name, 80);
    if !is_host(name.strip_prefix("*.").unwrap_or(&name)) {
        return Err(format!("{place}: {shown:?} is not the name of a host, like registry.npmjs.org"));
    }
    Ok(name)
}

/// Whether a host of the file means this one. `*.example.com` means every name under example.com and not example.com itself.
pub fn fits(pattern: &str, host: &str) -> bool {
    match pattern.strip_prefix("*.") {
        Some(end) => host.strip_suffix(end).is_some_and(|front| front.len() > 1 && front.ends_with('.')),
        None => pattern == host,
    }
}

fn target(value: &Value, place: &str) -> Result<Target, String> {
    let url = text(value, place)?;
    let bad = || format!("{place} is an address like https://worker.example.com/path");
    let rest = url.strip_prefix("https://").ok_or_else(bad)?;
    let (front, path) = rest.split_once('/').map_or((rest, String::new()), |(front, path)| (front, format!("/{path}")));
    let (name, port) = match front.split_once(':') {
        Some((name, port)) => (name, port.parse::<u16>().ok().filter(|port| *port > 0).ok_or_else(bad)?),
        None => (front, 443),
    };
    let name = name.to_ascii_lowercase();
    let path = path.trim_end_matches('/').to_string();
    let plain = path.bytes().all(|b| b.is_ascii_alphanumeric() || b"/-._~".contains(&b)) && !path.split('/').any(|part| part == ".." || part == ".");
    if !is_host(&name) || !plain {
        return Err(bad());
    }
    Ok(Target { host: name, port, path })
}

/// The name of a secret, as a variable.
fn secret(name: &str, place: &str) -> Result<String, String> {
    crate::export::env_name(name).map_err(|_| format!("{place}: {:?} is not the name of a secret", crate::textfmt::cut(&name.replace(char::is_control, "?"), 60)))?;
    Ok(name.to_string())
}

fn list<'a>(value: &'a Value, place: &str) -> Result<&'a Vec<Value>, String> {
    value.as_array().filter(|list| list.len() <= MOST_ROWS).ok_or_else(|| format!("{place} is a list, [ ... ], of at most {MOST_ROWS}"))
}

fn network(value: &Value, file: &mut File) -> Result<(), String> {
    let map = object(value, "network", &["default", "allow", "redirects", "github", "providers"])?;
    if let Some(value) = map.get("default") {
        if one_of(text(value, "network.default")?, "network.default", &["deny", "allow"])? == "allow" {
            file.asks.insert(Ask::Open);
        }
    }
    for entry in map.get("allow").map(|value| list(value, "network.allow")).transpose()?.into_iter().flatten() {
        let ask = if entry.is_object() {
            let one = object(entry, "network.allow", &["host", "tls"])?;
            let name = host(one.get("host").unwrap_or(&Value::Null), "network.allow.host")?;
            let classical = one.get("tls").map(|tls| one_of(text(tls, "network.allow.tls")?, "network.allow.tls", &["hybrid", "classical"])).transpose()? == Some("classical");
            if classical && name.starts_with("*.") {
                return Err(format!("network.allow: {name}: classical TLS is allowed for one host by its name"));
            }
            Ask::Allow { host: name, classical }
        } else {
            Ask::Allow { host: host(entry, "network.allow")?, classical: false }
        };
        file.asks.insert(ask);
    }
    if let Some(value) = map.get("redirects") {
        let pairs = value.as_object().filter(|pairs| pairs.len() <= MOST_ROWS).ok_or("network.redirects is an object: { \"host\": \"https://...\" }")?;
        for (from, to) in pairs {
            let from = host(&Value::String(from.clone()), "network.redirects")?;
            let to = target(to, &format!("network.redirects.{from}"))?;
            if from.starts_with("*.") {
                return Err(format!("network.redirects: {from}: a redirect is for one host"));
            }
            file.asks.insert(Ask::Redirect { from, to });
        }
    }
    let names = map.get("providers").map(providers).transpose()?.unwrap_or_default();
    map.get("github").map_or(Ok(()), |value| github(value, &names, file))
}

/// The names under `network.providers`: the address of a repository on another forge, and the secret that opens it.
fn providers(value: &Value) -> Result<BTreeSet<&str>, String> {
    let pairs = value.as_object().filter(|pairs| pairs.len() <= MOST_ROWS).ok_or("network.providers is an object: { \"gitlab\": { \"url\": \"https://...\", \"secret\": \"NAME\" } }")?;
    for (name, value) in pairs {
        let shown = crate::textfmt::cut(&name.replace(char::is_control, "?"), 60);
        let place = format!("network.providers.{shown}");
        if name.is_empty() || name.len() > 60 || !name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') || ["local", "github"].contains(&name.as_str()) {
            return Err(format!("{place}: a provider has a name of small letters, digits and -, other than local and github"));
        }
        let map = object(value, &place, &["url", "secret", "kind"])?;
        target(map.get("url").ok_or_else(|| format!("{place} needs \"url\""))?, &format!("{place}.url"))?;
        secret(needed(map, "secret", &place)?, &place)?;
        map.get("kind").map(|kind| one_of(text(kind, &format!("{place}.kind"))?, &format!("{place}.kind"), &PROVIDERS)).transpose()?;
    }
    Ok(pairs.keys().map(String::as_str).collect())
}

/// `"github": "local"`, as without a line, or a place for each kind of call. What is not built yet is said by its name.
fn github(value: &Value, providers: &BTreeSet<&str>, file: &mut File) -> Result<(), String> {
    let place_of = |value: &Value, place: &str| -> Result<String, String> {
        let name = text(value, place)?;
        if name.starts_with("https://") {
            return target(value, place).map(|to| to.to_string());
        }
        let known: Vec<&str> = ["local", "github", "gitlab"].into_iter().chain(providers.iter().copied()).collect();
        if known.contains(&name) {
            return Ok(name.to_string());
        }
        let near = known.iter().min_by_key(|word| distance(name, word)).copied().unwrap_or("");
        let help = if distance(name, near) <= 1 + near.len() / 3 { format!("is it {near:?}?") } else { "known are \"local\", \"github\", a name of \"providers\" and an address".to_string() };
        Err(format!("{place}: {:?} is no place for these calls: {help}", crate::textfmt::cut(name, 60)))
    };
    if value.is_string() {
        return match place_of(value, "network.github")?.as_str() {
            "local" => Ok(()),
            "github" => {
                file.asks.insert(Ask::Github(Answer::GitHub));
                Ok(())
            }
            other => Err(format!("network.github: {other:?} is not built yet: \"local\" is, where azci answers")),
        };
    }
    for (kind, value) in object(value, "network.github", &KINDS)? {
        let place = format!("network.github.{kind}");
        let to = place_of(value, &place)?;
        if to != "local" {
            return Err(format!("{place}: {to:?} is not built yet: \"local\" is, where azci answers"));
        }
    }
    Ok(())
}

fn pages(value: &Value, file: &mut File) -> Result<(), String> {
    let map = object(value, "pages", &["artifact", "deploy"])?;
    if let Some(value) = map.get("artifact") {
        file.pages_folder = one_of(text(value, "pages.artifact")?, "pages.artifact", &["sdt", "folder"])? == "folder";
    }
    if let Some(value) = map.get("deploy") {
        let place = "pages.deploy";
        let map = object(value, place, &["network", "site", "auth", "as"])?;
        let auth = object(map.get("auth").ok_or("pages.deploy needs \"auth\"")?, "pages.deploy.auth", &["secret"])?;
        let how = match map.get("as").map(|value| one_of(text(value, "pages.deploy.as")?, "pages.deploy.as", &["preview", "ask", "live"])).transpose()? {
            Some("live") => How::Live,
            Some("ask") => How::Ask,
            _ => How::Preview,
        };
        let network = map.get("network").map(|value| text(value, "pages.deploy.network").map(str::to_string)).transpose()?;
        let site = host(map.get("site").unwrap_or(&Value::Null), "pages.deploy.site")?;
        if site.starts_with("*.") {
            return Err("pages.deploy.site is one site".to_string());
        }
        file.asks.insert(Ask::Deploy(Deploy { network, site, secret: secret(needed(auth, "secret", "pages.deploy.auth")?, "pages.deploy.auth")?, how }));
    }
    Ok(())
}

fn secrets(value: &Value, file: &mut File) -> Result<(), String> {
    let map = object(value, "secrets", &["from", "may_go_to", "in_job"])?;
    let pairs = |key: &str| -> Result<Vec<(String, &Value)>, String> {
        let place = format!("secrets.{key}");
        let Some(value) = map.get(key) else { return Ok(Vec::new()) };
        let found = value.as_object().filter(|pairs| pairs.len() <= MOST_ROWS).ok_or_else(|| format!("{place} is an object with the names of secrets"))?;
        found.iter().map(|(name, value)| Ok((secret(name, &place)?, value))).collect()
    };
    for (name, value) in pairs("from")? {
        let place = format!("secrets.from.{name}");
        let map = object(value, &place, &["vault", "path"])?;
        let path = secret(needed(map, "path", &place)?, &format!("{place}.path"))?;
        file.asks.insert(Ask::From { secret: name, store: needed(map, "vault", &place)?.to_string(), name: path });
    }
    for (name, value) in pairs("may_go_to")? {
        let place = format!("secrets.may_go_to.{name}");
        file.stand_ins.insert(name.clone());
        for entry in list(value, &place)? {
            file.asks.insert(Ask::MayGo { secret: name.clone(), host: host(entry, &place)? });
        }
    }
    for entry in map.get("in_job").map(|value| list(value, "secrets.in_job")).transpose()?.into_iter().flatten() {
        let name = secret(text(entry, "secrets.in_job")?, "secrets.in_job")?;
        if file.stand_ins.contains(&name) {
            return Err(format!("secrets: {name} is in may_go_to and in in_job: a secret that the job holds goes to no host"));
        }
        file.asks.insert(Ask::InJob(name));
    }
    Ok(())
}

/// The events that a script can be for, as the file writes them.
static HOOKS: [&str; 6] = ["on_finish", "on_fail", "on_cancel", "on_timeout", "on_lost", "on_check"];

fn hooks(value: &Value, file: &mut File) -> Result<(), String> {
    for (key, value) in object(value, "hooks", &HOOKS)? {
        let place = format!("hooks.{key}");
        let path = text(value, &place)?;
        if !crate::job_run::plain_relative(path) {
            return Err(format!("{place} is a path of the repository, like scripts/after-ci.sh"));
        }
        file.hooks.insert(key.trim_start_matches("on_").to_string(), path.to_string());
    }
    Ok(())
}

/// Reads the text of the file. The error is one sentence that names the place.
pub fn read(text_of_file: &str) -> Result<File, String> {
    let Strict(value) = serde_json::from_str(text_of_file).map_err(|why| format!("{NAME}: {}", crate::textfmt::cut(&why.to_string().replace(char::is_control, "?"), 200)))?;
    read_value(&value).map_err(|why| format!("{NAME}: {why}"))
}

/// `"native": {"cpus": 6, "memory": 7, "disk": 25, "minutes": 240}`: the memory and the disk in GB. The number of processes and files grows with them.
fn native(value: &Value) -> Result<Limits, String> {
    let map = object(value, "native", &["cpus", "memory", "disk", "minutes"])?;
    let small = Limits::small();
    let number = |name: &str, small: u64, most: u64| match map.get(name) {
        None => Ok(small),
        Some(value) => value.as_u64().filter(|number| (1..=most).contains(number)).ok_or_else(|| format!("native.{name} is a whole number from 1 to {most}")),
    };
    let (cpus, minutes) = (number("cpus", small.cpus, 1024)?, number("minutes", small.minutes, 24 * 60)?);
    let (memory, disk) = (number("memory", small.memory / 1024, 4096)? * 1024, number("disk", small.disk / 1024, 65_536)? * 1024);
    let times = |own: u64, little: u64| own.div_ceil(little).max(1);
    Ok(Limits { cpus, minutes, memory, disk, processes: small.processes * times(cpus, small.cpus), files: small.files * times(disk, small.disk), log: small.log * times(minutes, small.minutes), open: if cpus > small.cpus { 65_536 } else { small.open } })
}

/// `"pass_without": [{"file": "release.yml", "job": "publish", "step": "Publish"}]`
fn pass_without(value: &Value, file: &mut File) -> Result<(), String> {
    let place = "pass_without";
    for entry in list(value, place)? {
        let map = object(entry, place, &["step", "job", "file"])?;
        let one = |key: &str| map.get(key).map(|value| text(value, &format!("{place}.{key}")).map(str::to_string)).transpose();
        let name = one("file")?;
        if name.as_ref().is_some_and(|name| name.contains(['/', '\\']) || !(name.ends_with(".yml") || name.ends_with(".yaml"))) {
            return Err(format!("{place}.file is the name of a workflow file, like release.yml"));
        }
        file.asks.insert(Ask::Without { step: needed(map, "step", place)?.to_string(), job: one("job")?, file: name });
    }
    Ok(())
}

fn read_value(value: &Value) -> Result<File, String> {
    let map = object(value, "the file", &["$schema", "version", "network", "pages", "secrets", "images", "hooks", "native", "pass_without", "commit_status"])?;
    match map.get("version") {
        Some(version) if version.as_u64() == Some(1) => {}
        Some(_) => return Err("this azci reads version 1".to_string()),
        None => return Err("it needs \"version\": 1".to_string()),
    }
    let mut file = File::default();
    for (key, read) in [("network", network as fn(&Value, &mut File) -> Result<(), String>), ("pages", pages), ("secrets", secrets), ("hooks", hooks), ("pass_without", pass_without)] {
        if let Some(value) = map.get(key) {
            read(value, &mut file)?;
        }
    }
    if let Some(value) = map.get("native") {
        file.asks.insert(Ask::Native(native(value)?));
    }
    if let Some(value) = map.get("commit_status") {
        if value.as_bool().ok_or("commit_status is true or false")? {
            file.asks.insert(Ask::CommitStatus);
        }
    }
    if let Some(value) = map.get("images") {
        let pairs = value.as_object().filter(|pairs| pairs.len() <= MOST_ROWS).ok_or("images is an object: { \"node:20\": [\"node\"] }")?;
        // the row that says the most comes first: a tag before a name, a name before a pattern
        file.images = pairs.iter().map(|(name, value)| docker_image::row_of_json(name, value).map_err(|why| format!("images.{name}: {why}"))).collect::<Result<_, _>>()?;
        file.images.sort_by_key(|row| {
            let name = row.names.first().map_or("", String::as_str);
            (row.tag.is_empty(), name.contains('*'), std::cmp::Reverse(name.len()))
        });
    }
    Ok(file)
}

/// The file of a checkout; `None` when it has none.
pub fn of(root: &Path) -> Result<Option<File>, String> {
    let file = root.join(NAME);
    match std::fs::symlink_metadata(&file) {
        Err(_) => Ok(None),
        Ok(meta) if !meta.is_file() => Err(format!("{NAME} is not a file")),
        Ok(_) => read(&crate::fsio::read_text_capped_as(&file, NAME, LARGEST)?).map(Some),
    }
}

/// The file as a commit of the repository has it; `None` when the commit has none.
pub fn at_commit(root: &Path, commit: &str) -> Result<Option<File>, String> {
    blob_at(root, commit, NAME, LARGEST)?.map(|text| read(&text)).transpose()
}

/// The text of the file `name` (from the top of the repository) as a commit has it, at most `most` bytes; `None` when the commit has none. A commit
/// that git cannot read is an error, and so is a link, a folder or a submodule of that name.
pub fn blob_at(root: &Path, commit: &str, name: &str, most: u64) -> Result<Option<String>, String> {
    let repository = crate::git::Repository::at(root)?;
    // of a commit that is there: one that is not says nothing about its files
    repository.out(&["cat-file", "-e", &format!("{commit}^{{commit}}")])?;
    // `100644 blob <id> <size>TAB<name>`, by its whole way, also from a folder below the top; an empty list is the answer for a commit without it
    let row = repository.out(&["ls-tree", "-l", "-z", "--full-tree", commit, "--", name])?;
    let row = String::from_utf8_lossy(&row);
    let Some((facts, _)) = row.split_once('\t') else { return Ok(None) };
    let facts: Vec<&str> = facts.split_whitespace().collect();
    let [mode, "blob", id, size] = facts.as_slice() else { return Err(format!("{name} of {commit} is not a file")) };
    if !mode.starts_with("100") {
        return Err(format!("{name} of {commit} is not a file"));
    }
    if size.parse::<u64>().map_or(true, |size| size > most) {
        return Err(format!("{name} is larger than {most} bytes"));
    }
    String::from_utf8(repository.out(&["cat-file", "blob", id])?).map(Some).map_err(|_| format!("{name} is not text"))
}

/// What counts: the file with the lines that were approved.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rules {
    pub asks: BTreeSet<Ask>,
    /// The secrets that no job gets the value of, with the hosts that each may go to.
    pub stand_ins: BTreeMap<String, Vec<String>>,
    /// The lines of the file that nobody has approved: they do nothing.
    pub waiting: Vec<Ask>,
    /// The secrets that have a stand-in although the file does not close them: their line waits, or a line that was approved once is gone.
    pub unspoken: BTreeSet<String>,
    /// The secrets that hold a key of `pages.deploy`, in this file or in a line that was approved once: azci signs with them, and no job gets one.
    pub keys: BTreeSet<String>,
    /// Without an azci.json: the hosts that the workflows of the run name (`azci_derive.rs`). No secret goes to one of them.
    pub derived: BTreeSet<String>,
}

impl Rules {
    /// `approved` are the lines that the owner of this machine has approved for the repository, now and before. A secret that a line was approved for
    /// stays out of the job when a later commit no longer speaks of it.
    pub fn of(file: Option<&File>, approved: &BTreeSet<String>) -> Rules {
        let nothing = File::default();
        let file = file.unwrap_or(&nothing);
        let (asks, waiting): (BTreeSet<Ask>, BTreeSet<Ask>) = file.asks.iter().cloned().partition(|ask| approved.contains(&ask.to_string()));
        let waiting: Vec<Ask> = waiting.into_iter().collect();
        let mut stand_ins: BTreeMap<String, Vec<String>> = file.stand_ins.iter().map(|name| (name.clone(), Vec::new())).collect();
        for line in approved {
            let sent = line.strip_prefix("send the secret ").and_then(|rest| rest.split_once(" to "));
            let given = line.strip_prefix("give the job the value of the secret ").and_then(|rest| rest.split_once("; "));
            if let Some((name, _)) = sent.or(given) {
                stand_ins.entry(name.to_string()).or_default();
            }
        }
        let signed = approved.iter().filter_map(|line| line.strip_prefix("publish the pages to ")?.split_once(", signed with ")?.1.split(',').next());
        let named = file.asks.iter().filter_map(|ask| if let Ask::Deploy(to) = ask { Some(to.secret.as_str()) } else { None });
        let keys: BTreeSet<String> = signed.chain(named).map(str::to_string).collect();
        for ask in &waiting {
            if let Ask::InJob(name) = ask {
                stand_ins.entry(name.clone()).or_default();
            }
        }
        for ask in &asks {
            match ask {
                Ask::MayGo { secret, host } => stand_ins.entry(secret.clone()).or_default().push(host.clone()),
                Ask::InJob(name) => {
                    stand_ins.remove(name);
                }
                _ => {}
            }
        }
        let unspoken = stand_ins.iter().filter(|(name, hosts)| hosts.is_empty() && (!file.stand_ins.contains(*name) || waiting.iter().any(|ask| matches!(ask, Ask::MayGo { secret, .. } if secret == *name)))).map(|(name, _)| name.clone()).collect();
        Rules { asks, stand_ins, waiting, unspoken, keys, derived: BTreeSet::new() }
    }

    /// Whether a job that holds no secret reaches this host.
    pub fn opens(&self, host: &str) -> bool {
        self.derived.contains(host)
            || self.asks.iter().any(|ask| match ask {
                Ask::Allow { host: pattern, .. } => fits(pattern, host),
                Ask::Open => true,
                _ => false,
            })
    }

    /// Who answers for GitHub.
    pub fn github(&self) -> Answer {
        self.asks.iter().find_map(|ask| if let Ask::Github(answer) = ask { Some(*answer) } else { None }).unwrap_or_default()
    }

    /// Where the pages go, when the owner of this machine approved it.
    pub fn deploy(&self) -> Option<&Deploy> {
        self.asks.iter().find_map(|ask| if let Ask::Deploy(to) = ask { Some(to) } else { None })
    }

    /// Whether the results of the runs go beside the commits, when the owner of this machine approved it.
    pub fn tells_commits(&self) -> bool {
        self.asks.contains(&Ask::CommitStatus)
    }

    /// The names of the steps that a job passes without. `file` is the workflow, `job` the name of the job in it.
    pub fn passes_without(&self, file: &str, job: &str) -> Vec<String> {
        let name = Path::new(file).file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let named = |ask: &Ask| match ask {
            Ask::Without { step, job: of, file } if of.as_deref().is_none_or(|of| of == job) && file.as_ref().is_none_or(|file| *file == name) => Some(step.clone()),
            _ => None,
        };
        self.asks.iter().filter_map(named).collect()
    }

    /// The secrets that come from a store that the file names: the name, the store, the name there.
    pub fn from_stores(&self) -> Vec<(String, String, String)> {
        self.asks.iter().filter_map(|ask| if let Ask::From { secret, store, name } = ask { Some((secret.clone(), store.clone(), name.clone())) } else { None }).collect()
    }
}

#[cfg(test)]
#[path = "azci_json_test.rs"]
mod tests;
