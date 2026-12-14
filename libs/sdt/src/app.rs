//! What makes a container an application, and what a site asks of the browser: the members `sdt.app`,
//! `sdt.runtimes` and `sdt.requires` of the manifest (sections 2.8 and 6 of the specification).
//!
//! A container with `sdt.app` is a client-run application: a shell page starts a runtime (a `.wasm` file in
//! the container) in the visitor's browser, and the state of the app stays in that browser. A container
//! without it is a site. `sdt.runtimes` lists the runtime files and when each loads; `sdt.requires` lists
//! the features of the browser the site needs, so that a loader that cannot supply one refuses to start
//! instead of failing half way.
//!
//! The owner declares these members in one file of the folder, [`DECLARATION_FILE`], with the members in the
//! shape they have in the manifest (`app`, `runtimes`, `requires`); [`crate::folder::declaration`] reads it
//! and the writer fills in what only it knows (the size of every runtime). Nothing here reads a file or a
//! clock: the functions take values and return values.
//!
//! Every word is checked on both sides. The writer refuses what the reader would refuse, so a file that was
//! written is a file that reads back as itself.

use crate::{
    json::{Json, MAX_INT},
    manifest::FileRow,
};

/// The file at the top of a folder that declares the app, the runtimes and the requirements. It is not part
/// of the page.
pub const DECLARATION_FILE: &str = ".sdt-app.json";
/// The most bytes of the declaration file.
pub const DECLARATION_BYTES: usize = 64 * 1024;
/// The most runtimes of one container (section 2.8, "Limits").
pub const MAX_RUNTIMES: usize = 64;
/// The most hosts an app may fetch from.
pub const MAX_HOSTS: usize = 32;
/// The most megabytes of state an app may ask for (1 TiB).
pub const MAX_QUOTA_MB: u64 = 1 << 20;
/// The longest id of a runtime.
const MAX_ID_BYTES: usize = 64;
/// The longest path, as in the manifest.
const MAX_PATH_BYTES: usize = 2048;

/// The features of the browser that a site may require (`sdt.requires`).
pub static REQUIRES: [&str; 3] = ["own-service-worker", "cross-origin-isolation", "opfs"];
/// What a runtime may require: WebAssembly, and what the site may require.
pub static RUNTIME_REQUIRES: [&str; 4] = ["wasm", "own-service-worker", "cross-origin-isolation", "opfs"];

/// When a runtime loads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Load {
    /// With the first page.
    Eager,
    /// When the browser is idle.
    Idle,
    /// When the part of the page that needs it scrolls into view.
    Visible,
    /// At the first click, key or touch.
    Interaction,
}

impl Load {
    /// The word in the manifest.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Load::Eager => "eager",
            Load::Idle => "idle",
            Load::Visible => "visible",
            Load::Interaction => "interaction",
        }
    }

    /// The load of a word.
    #[must_use]
    pub fn of_word(word: &str) -> Option<Load> {
        [Load::Eager, Load::Idle, Load::Visible, Load::Interaction].into_iter().find(|load| load.word() == word)
    }
}

/// Where the state of an app stays in the visitor's browser.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Persist {
    /// The file system of the origin.
    Opfs,
    /// IndexedDB.
    Idb,
    /// Nowhere: a visit starts clean.
    None,
}

impl Persist {
    /// The word in the manifest.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Persist::Opfs => "opfs",
            Persist::Idb => "idb",
            Persist::None => "none",
        }
    }

    /// The place of a word.
    #[must_use]
    pub fn of_word(word: &str) -> Option<Persist> {
        [Persist::Opfs, Persist::Idb, Persist::None].into_iter().find(|persist| persist.word() == word)
    }
}

/// What an app may fetch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Network {
    /// Nothing: the build turns it into a `connect-src` of `'none'`.
    None,
    /// These hosts, such as `api.example.org` or `*.example.org`.
    Hosts(Vec<String>),
}

/// `sdt.app`: the one kind of version 1 is `client-run`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    /// The shell page that starts the runtime, a path of the container.
    pub shell: String,
    pub persist: Persist,
    /// The most megabytes of state, 0 for what the browser gives.
    pub quota_mb: u64,
    pub network: Network,
}

/// One entry of `sdt.runtimes`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Runtime {
    pub id: String,
    /// The path of the runtime file in the container.
    pub src: String,
    /// The bytes of the file. The writer sets it; a declaration does not carry it.
    pub size: u64,
    pub load: Load,
    /// What the runtime needs, from [`RUNTIME_REQUIRES`].
    pub requires: Vec<String>,
}

/// The three members together: what an owner declares and what a manifest holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Declared {
    pub app: Option<App>,
    pub runtimes: Vec<Runtime>,
    pub requires: Vec<String>,
}

/// A disagreement between the three members and the files of the container.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// The rule of section 2.14 a reader refuses it by.
    pub rule: u8,
    pub code: &'static str,
    pub detail: String,
}

impl Problem {
    fn new(rule: u8, code: &'static str, detail: String) -> Problem {
        Problem { rule, code, detail }
    }
}

fn s(text: &str) -> Json {
    Json::Str(text.to_string())
}

fn words_json(words: &[String]) -> Json {
    Json::Arr(words.iter().map(|word| s(word)).collect())
}

impl Declared {
    /// Whether nothing is declared: the container is a site.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.app.is_none() && self.runtimes.is_empty() && self.requires.is_empty()
    }

    /// The members of `sdt` that are present, as the names `crit` lists: a reader that does not know one of
    /// them refuses the container.
    #[must_use]
    pub fn critical(&self) -> Vec<&'static str> {
        let mut names = Vec::new();
        if self.app.is_some() {
            names.push("app");
        }
        if !self.requires.is_empty() {
            names.push("requires");
        }
        if !self.runtimes.is_empty() {
            names.push("runtimes");
        }
        names
    }

    /// The members to add to `sdt`, in their fixed order.
    #[must_use]
    pub fn members(&self) -> Vec<(String, Json)> {
        let mut members = Vec::new();
        if let Some(app) = &self.app {
            members.push(("app".to_string(), app_json(app)));
        }
        if !self.requires.is_empty() {
            members.push(("requires".to_string(), words_json(&self.requires)));
        }
        if !self.runtimes.is_empty() {
            members.push(("runtimes".to_string(), Json::Arr(self.runtimes.iter().map(runtime_json).collect())));
        }
        members
    }
}

fn app_json(app: &App) -> Json {
    let network = match &app.network {
        Network::None => s("none"),
        Network::Hosts(hosts) => words_json(hosts),
    };
    Json::Obj(vec![
        ("kind".to_string(), s("client-run")),
        ("shell".to_string(), s(&app.shell)),
        ("state".to_string(), Json::Obj(vec![("persist".to_string(), s(app.persist.word())), ("quota_mb".to_string(), Json::Int(app.quota_mb))])),
        ("network".to_string(), network),
    ])
}

fn runtime_json(runtime: &Runtime) -> Json {
    let mut members = vec![
        ("id".to_string(), s(&runtime.id)),
        ("src".to_string(), s(&runtime.src)),
        ("size".to_string(), Json::Int(runtime.size)),
        ("load".to_string(), s(runtime.load.word())),
    ];
    if !runtime.requires.is_empty() {
        members.push(("requires".to_string(), words_json(&runtime.requires)));
    }
    Json::Obj(members)
}

/// A list of words, each from `allowed`, none twice.
///
/// # Errors
///
/// One sentence that names `what`.
pub fn parse_words(value: &Json, what: &str, allowed: &[&str]) -> Result<Vec<String>, String> {
    let list = value.as_arr().filter(|list| list.len() <= allowed.len()).ok_or_else(|| format!("{what} must be a list of at most {} words", allowed.len()))?;
    let mut words: Vec<String> = Vec::with_capacity(list.len());
    for item in list {
        let word = item.as_str().ok_or_else(|| format!("{what} holds something that is no text"))?;
        if !allowed.contains(&word) {
            return Err(format!("{what} holds {word:?}, which is none of {}", allowed.join(", ")));
        }
        if words.iter().any(|seen| seen == word) {
            return Err(format!("{what} holds {word:?} twice"));
        }
        words.push(word.to_string());
    }
    Ok(words)
}

fn path_of(value: Option<&Json>, what: &str) -> Result<String, String> {
    let path = value.and_then(Json::as_str).ok_or_else(|| format!("{what} must be a path"))?;
    if !path.starts_with('/') || path.len() > MAX_PATH_BYTES {
        return Err(format!("{what} must be a path of the container, from 1 to {MAX_PATH_BYTES} bytes, starting with /"));
    }
    Ok(path.to_string())
}

/// Whether `host` is a plain host name in lower case, with at most one `*.` in front. No scheme, port or path
/// can pass: the build writes the hosts into a content security policy.
#[must_use]
pub fn host_is_plain(host: &str) -> bool {
    let name = host.strip_prefix("*.").unwrap_or(host);
    !name.is_empty()
        && name.len() <= 253
        && name.split('.').all(|label| !label.is_empty() && label.len() <= 63 && !label.starts_with('-') && !label.ends_with('-') && label.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))
}

/// `sdt.app`.
///
/// # Errors
///
/// One sentence.
pub fn parse_app(value: &Json) -> Result<App, String> {
    if value.as_obj().is_none() {
        return Err("app must be an object".to_string());
    }
    if let Some(kind) = value.get("kind") {
        if kind.as_str() != Some("client-run") {
            return Err("app.kind must be \"client-run\", the only kind of version 1".to_string());
        }
    }
    let shell = path_of(value.get("shell"), "app.shell")?;
    let state = value.get("state").filter(|state| state.as_obj().is_some()).ok_or_else(|| "app.state must be an object with persist and quota_mb".to_string())?;
    let persist = state.get("persist").and_then(Json::as_str).and_then(Persist::of_word).ok_or_else(|| "app.state.persist must be \"opfs\", \"idb\" or \"none\"".to_string())?;
    let quota_mb = match state.get("quota_mb") {
        None => 0,
        Some(number) => number.as_int().filter(|mb| *mb <= MAX_QUOTA_MB).ok_or_else(|| format!("app.state.quota_mb must be a whole number of megabytes, 0 to {MAX_QUOTA_MB}"))?,
    };
    if persist == Persist::None && quota_mb != 0 {
        return Err("app.state.quota_mb is for an app that keeps state; with persist \"none\" there is none".to_string());
    }
    let network = match value.get("network") {
        None => Network::None,
        Some(Json::Str(word)) if word == "none" => Network::None,
        Some(Json::Arr(list)) if !list.is_empty() && list.len() <= MAX_HOSTS => {
            let mut hosts: Vec<String> = Vec::with_capacity(list.len());
            for item in list {
                let host = item.as_str().filter(|host| host_is_plain(host)).ok_or_else(|| "app.network holds a host that is no plain host name in lower case (no scheme, port or path; \"*.example.org\" is allowed)".to_string())?;
                if hosts.iter().any(|seen| seen == host) {
                    return Err(format!("app.network holds {host:?} twice"));
                }
                hosts.push(host.to_string());
            }
            Network::Hosts(hosts)
        }
        Some(_) => return Err(format!("app.network must be \"none\" or a list of 1 to {MAX_HOSTS} hosts")),
    };
    Ok(App { shell, persist, quota_mb, network })
}

/// `sdt.runtimes`. A manifest carries the size of each runtime (`with_size`); a declaration must not.
///
/// # Errors
///
/// One sentence.
pub fn parse_runtimes(value: &Json, with_size: bool) -> Result<Vec<Runtime>, String> {
    let list = value.as_arr().filter(|list| list.len() <= MAX_RUNTIMES).ok_or_else(|| format!("runtimes must be a list of at most {MAX_RUNTIMES}"))?;
    let mut runtimes: Vec<Runtime> = Vec::with_capacity(list.len());
    for item in list {
        if item.as_obj().is_none() {
            return Err("a runtime must be an object".to_string());
        }
        let id = item.get("id").and_then(Json::as_str).filter(|id| !id.is_empty() && id.len() <= MAX_ID_BYTES && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))).ok_or_else(|| format!("a runtime has no id of 1 to {MAX_ID_BYTES} letters, digits, - _ or ."))?;
        if runtimes.iter().any(|seen| seen.id == id) {
            return Err(format!("the runtime id {id:?} is there twice"));
        }
        let src = path_of(item.get("src"), &format!("the src of runtime {id}"))?;
        let size = match (item.get("size"), with_size) {
            (Some(number), true) => number.as_int().filter(|size| *size <= MAX_INT).ok_or_else(|| format!("the size of runtime {id} must be a whole number of bytes"))?,
            (None, true) => return Err(format!("runtime {id} has no size")),
            (Some(_), false) => return Err(format!("runtime {id} has a size: the build counts it, a declaration does not carry it")),
            (None, false) => 0,
        };
        let load = item.get("load").and_then(Json::as_str).and_then(Load::of_word).ok_or_else(|| format!("runtime {id} must say when it loads: \"eager\", \"idle\", \"visible\" or \"interaction\""))?;
        let requires = match item.get("requires") {
            None => Vec::new(),
            Some(words) => parse_words(words, &format!("the requires of runtime {id}"), &RUNTIME_REQUIRES)?,
        };
        runtimes.push(Runtime { id: id.to_string(), src, size, load, requires });
    }
    Ok(runtimes)
}

fn only(object: &Json, allowed: &[&str], what: &str) -> Result<(), String> {
    for (name, _) in object.as_obj().unwrap_or(&[]) {
        if !allowed.contains(&name.as_str()) {
            return Err(format!("{what} has the member {name:?}; it has only {}", allowed.join(", ")));
        }
    }
    Ok(())
}

/// The declaration file of a folder: an object with the members `app`, `runtimes` and `requires` in the
/// shape of the manifest, without the sizes. Its own file, so it is strict: a member it does not know is
/// refused, so that a misspelt name is not a silent default.
///
/// # Errors
///
/// One sentence.
pub fn declared_from_json(json: &Json) -> Result<Declared, String> {
    if json.as_obj().is_none() {
        return Err("the declaration must be an object".to_string());
    }
    only(json, &["app", "runtimes", "requires"], "the declaration")?;
    let mut declared = Declared::default();
    if let Some(app) = json.get("app") {
        only(app, &["kind", "shell", "state", "network"], "app")?;
        if let Some(state) = app.get("state") {
            only(state, &["persist", "quota_mb"], "app.state")?;
        }
        declared.app = Some(parse_app(app)?);
    }
    if let Some(runtimes) = json.get("runtimes") {
        for item in runtimes.as_arr().unwrap_or(&[]) {
            only(item, &["id", "src", "load", "requires", "size"], "a runtime")?;
        }
        declared.runtimes = parse_runtimes(runtimes, false)?;
    }
    if let Some(requires) = json.get("requires") {
        declared.requires = parse_words(requires, "requires", &REQUIRES)?;
    }
    check_words(&declared)?;
    Ok(declared)
}

/// What the three members say among themselves, before any file is looked at: a runtime may require only
/// what the site requires (and WebAssembly), and an app that keeps its state in the file system of the
/// origin needs the site to require `opfs`.
///
/// # Errors
///
/// One sentence.
pub fn check_words(declared: &Declared) -> Result<(), String> {
    for runtime in &declared.runtimes {
        if let Some(feature) = runtime.requires.iter().find(|feature| feature.as_str() != "wasm" && !declared.requires.contains(feature)) {
            return Err(format!("runtime {} requires {feature:?}, and the requires of the site do not list it", runtime.id));
        }
    }
    if let Some(app) = &declared.app {
        if app.persist == Persist::Opfs && !declared.requires.iter().any(|feature| feature == "opfs") {
            return Err("app.state.persist is \"opfs\", so the requires of the site must list \"opfs\"".to_string());
        }
    }
    Ok(())
}

/// The three members against the files of the container: the shell and every runtime are files of it, a
/// runtime file named `*.wasm` has the type `application/wasm`, and the size of a runtime is the size of its
/// file. Then [`check_words`].
///
/// # Errors
///
/// The first disagreement: rule 17 (`sdt-reject-closure`) for a path that is no file, `sdt-reject-runtime`
/// for a type or a size, `sdt-reject-requires` for the words.
pub fn check(declared: &Declared, rows: &[FileRow]) -> Result<(), Problem> {
    let row_of = |path: &str| rows.iter().find(|row| row.path == path);
    if let Some(app) = &declared.app {
        if row_of(&app.shell).is_none() {
            return Err(Problem::new(17, "sdt-reject-closure", format!("app.shell names {}, which is no file of the container", app.shell)));
        }
    }
    for runtime in &declared.runtimes {
        let Some(row) = row_of(&runtime.src) else {
            return Err(Problem::new(17, "sdt-reject-closure", format!("runtime {} names {}, which is no file of the container", runtime.id, runtime.src)));
        };
        if runtime.src.to_ascii_lowercase().ends_with(".wasm") && row.content_type != "application/wasm" {
            return Err(Problem::new(15, "sdt-reject-runtime", format!("runtime {} is {} with the type {}; a .wasm file is served as application/wasm", runtime.id, runtime.src, row.content_type)));
        }
        let length = row.identity().map_or(0, |body| body.length);
        if runtime.size != length {
            return Err(Problem::new(15, "sdt-reject-runtime", format!("runtime {} says {} bytes, and {} is {length} bytes", runtime.id, runtime.size, runtime.src)));
        }
    }
    check_words(declared).map_err(|detail| Problem::new(15, "sdt-reject-requires", detail))
}

#[cfg(test)]
#[path = "app_test.rs"]
mod tests;
