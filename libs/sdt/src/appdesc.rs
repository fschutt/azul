//! The description of a web-lifted Azul app, and its checks.
//!
//! A program that is started with `AZ_BACKEND=App.sdt` opens no window: it renders each of its routes to a page and hands over what the
//! site of the app is made of (the routes, the pages, the pictures, the fonts, and, with a lifter, the layout modules, the engine and the
//! callbacks) as one [`AppDescription`], plain owned data with no azul type in it. [`crate::appdesc_write::package_app`] turns it into
//! one signed `.sdt` file of the kind `client-run`. A proxy that serves the file runs no code of the app.
//!
//! A description without a lifter has no runtime, and the routes name no layout module. The pages, their styles and the links between them
//! work, and the controls whose code is not in the browser are counted ([`AppDescription::idle_controls`]).
//!
//! No code here knows the layout of today's lifter. A file has a role and, when its name carries the hash of its content, a flag; the
//! checks are about references (a route names a layout module, a runtime row names a file, the shell exists) and about names that claim to
//! be content hashes, never about how many shards there are or what the engine module is called.

use std::collections::{BTreeSet, HashSet};

use azul_crypto::hash::sha256_parts;

use crate::{
    app::{host_is_plain, Load, Persist, MAX_HOSTS, MAX_QUOTA_MB, MAX_RUNTIMES, REQUIRES, RUNTIME_REQUIRES},
    error::{Result, SdtError},
    hashed::is_hashed_name,
    limits::Limits,
    pageroutes::RoutePattern,
    path::{check_path, fold},
    pattern::Pattern,
    proxy::valid_host,
    text::hex,
};

/// The roles a file of an app has.
pub static ROLES: [&str; 11] = ["shell", "loader", "runtime", "layout", "callback", "shard", "image", "font", "icon", "manifest", "data"];
/// The browser permissions that an app may name (`Permissions-Policy` features).
pub static PERMISSIONS: [&str; 11] = ["camera", "microphone", "geolocation", "display-capture", "clipboard-read", "clipboard-write", "fullscreen", "autoplay", "screen-wake-lock", "midi", "web-share"];
/// The most routes of one app.
pub const MAX_ROUTES: usize = 256;
/// The most bytes of one shell page that is read for inline scripts and styles.
pub const MAX_SHELL_BYTES: usize = 8 * 1024 * 1024;
/// The file the packager writes: the route table.
pub const ROUTES_FILE: &str = "/app/routes.json";
/// The one folder of the files that come from Azul and not from the app: two builds with the same library have the same bytes here, and a
/// browser that has them loads them once for all versions of the app. Their names carry the hash of their content.
pub const FRAMEWORK_DIR: &str = "/az/fw/";
/// The most pages of one app that are rendered for the values of a `:name`.
pub const MAX_VALUE_PAGES: usize = 2000;

/// One file of the site. `path` is final: it is the path in the `.sdt` file and the URL of the file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppFile {
    pub path: String,
    pub bytes: Vec<u8>,
    /// One of [`ROLES`].
    pub role: String,
    /// The name carries the hash of the content ([`content_name`]): the edge sends the file as immutable. A name that looks hashed and
    /// is not declared so, and a declared name whose hash is not the one of the bytes, are refused.
    pub hashed: bool,
    /// The file is a part of Azul and lies in [`FRAMEWORK_DIR`].
    pub framework: bool,
}

/// One page of a route with a `:name`: the values are in its address.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppPage {
    /// The address: `/user/42`.
    pub path: String,
    /// The path of a file with the role `shell`: `/user/42/index.html`.
    pub file: String,
}

/// One route of the app, as registered on `AppConfig`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RouteDesc {
    /// A path with `:name` segments (`/user/:id`).
    pub pattern: String,
    /// The `id` of the runtime row that holds the lifted layout module of the route; empty: no module, the page stays as it was rendered.
    pub layout: String,
    /// The path of a pre-rendered page (a file with the role `shell`) that answers the route; `None`: the shell answers it.
    pub first_paint: Option<String>,
    /// The pages of a route with a `:name` that were rendered for the values the author gave.
    pub pages: Vec<AppPage>,
}

/// A control that does nothing in the browser yet: its code was not lifted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IdleControl {
    /// The route it is on.
    pub route: String,
    /// What a person sees: `button "Save"`.
    pub control: String,
    /// The name of its callback.
    pub callback: String,
}

/// One runtime module: a row of `[[client.runtimes]]`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuntimeDesc {
    pub id: String,
    /// The path of a file with the role `runtime` or `layout`.
    pub src: String,
    /// `eager`, `idle`, `visible` or `interaction`.
    pub load: String,
    /// Words of the browser features the module needs (`wasm`, `opfs`, ...).
    pub requires: Vec<String>,
}

/// A web-lifted app.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppDescription {
    /// The display name and the stem of the file: 1 to 64 letters, digits, `-` and `_` (`AzMeet`).
    pub name: String,
    /// Reverse DNS id, may be empty.
    pub app_id: String,
    /// 1 to 8 host names in lower case.
    pub hosts: Vec<String>,
    /// The title and the language of the shell page.
    pub title: String,
    pub lang: String,
    /// The start theme and `light`, `dark` or empty.
    pub theme: String,
    pub mode: String,
    /// `None`: one above the highest build of the site.
    pub version: Option<u64>,
    /// The route a visit to `/` shows.
    pub start: String,
    /// The path of the page that starts the runtime.
    pub shell: String,
    /// The routes in the order they were registered.
    pub routes: Vec<RouteDesc>,
    pub files: Vec<AppFile>,
    pub runtimes: Vec<RuntimeDesc>,
    /// `opfs`, `idb` or `none`.
    pub persist: String,
    pub quota_mb: u64,
    /// The hosts the app may fetch from; empty: none.
    pub network: Vec<String>,
    /// Words of [`PERMISSIONS`].
    pub permissions: Vec<String>,
    /// Words of [`REQUIRES`].
    pub requires: Vec<String>,
    /// The path of a file with the role `icon`.
    pub icon: Option<String>,
    /// The languages the app has texts in (`en`, `de-DE`), the one of the pages first.
    pub languages: Vec<String>,
    /// The controls that do nothing in the browser yet. The build lists them, and the package carries their number.
    pub idle_controls: Vec<IdleControl>,
    /// The text of the `azproxy.json` that the author wrote: its keys win over everything here.
    pub site_file: Option<String>,
}

fn refuse(code: &'static str, app: &str, detail: impl AsRef<str>) -> SdtError {
    let shown = if app.is_empty() { "the app" } else { app };
    SdtError::input(code, format!("{shown}: {}", detail.as_ref()))
}

/// The token of a content hash: the first 16 hexadecimal digits of the SHA-256 of `bytes`, longer (up to 40) when the 16 are digits only or
/// letters only, because the edge takes a name as hashed only when its token holds a digit and a letter ([`is_hashed_name`]).
#[must_use]
pub fn hash_token(bytes: &[u8]) -> String {
    let digest = hex(&sha256_parts(&[bytes]));
    for len in 16..=40 {
        let token = &digest[..len];
        if token.bytes().any(|b| b.is_ascii_digit()) && token.bytes().any(|b| b.is_ascii_lowercase()) {
            return token.to_string();
        }
    }
    digest[..16].to_string()
}

/// The name of a file whose name carries the hash of its content: `stem.<token>.ext` (`/az/layout/home` and `wasm` give
/// `/az/layout/home.3f9c1e2a7b4d6e80.wasm`).
#[must_use]
pub fn content_name(stem: &str, bytes: &[u8], ext: &str) -> String {
    format!("{stem}.{}.{ext}", hash_token(bytes))
}

/// Splits a path at its extension: the path without it and the extension.
fn split_ext(path: &str) -> Option<(&str, &str)> {
    let name_at = path.rfind('/').map_or(0, |at| at + 1);
    let dot = path[name_at..].rfind('.')? + name_at;
    (dot > name_at && dot + 1 < path.len()).then(|| (&path[..dot], &path[dot + 1..]))
}

/// The name that `bytes` would have at the place of `path`: the path with its extension, an earlier hash token (the last part between two
/// dots) taken off, and the token of the content put in.
fn named_for(path: &str, bytes: &[u8]) -> String {
    match split_ext(path) {
        Some((base, ext)) => {
            let name_at = base.rfind('/').map_or(0, |at| at + 1);
            let stem = match base[name_at..].rfind('.') {
                Some(dot) if dot > 0 && is_hashed_name(path) => &base[..name_at + dot],
                _ => base,
            };
            content_name(stem, bytes, ext)
        }
        None => format!("{path}.{}.bin", hash_token(bytes)),
    }
}

fn name_ok(name: &str) -> bool {
    (1..=64).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') && name.starts_with(|c: char| c.is_ascii_alphanumeric())
}

fn text_ok(text: &str, max: usize) -> bool {
    text.len() <= max && text.chars().all(|c| !c.is_control())
}

fn word_ok(text: &str, max: usize) -> bool {
    text.len() <= max && text.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// A route pattern: a path of letters, digits and `-_.~:/`, with `:name` segments and no star.
fn route_pattern(text: &str) -> std::result::Result<Pattern, String> {
    if !text.starts_with('/') || text.len() > 512 || !text.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b':' | b'/')) {
        return Err(format!("the route {text:?} is a path of letters, digits and - _ . ~ with :name segments, starting with / (example: /user/:id)"));
    }
    if text.contains("//") {
        return Err(format!("the route {text:?} has an empty segment"));
    }
    RoutePattern::parse(text)?;
    Pattern::parse(&rule_pattern(text))
}

/// The pattern as a rule of the site takes it. The rules know names of small letters, digits and `_` only, and Azul's routes know more
/// (`:userId`): what a rule calls the segment makes no difference, so such a name becomes `:p1`.
#[must_use]
pub fn rule_pattern(text: &str) -> String {
    if Pattern::parse(text).is_ok() {
        return text.to_string();
    }
    text.split('/').enumerate().map(|(at, part)| if part.starts_with(':') { format!(":p{at}") } else { part.to_string() }).collect::<Vec<_>>().join("/")
}

/// The shape of a pattern with the names of its parameters left out: two routes of one shape take the same paths.
fn shape_of(pattern: &str) -> String {
    pattern.split('/').map(|segment| if segment.starts_with(':') { ":" } else { segment }).collect::<Vec<_>>().join("/")
}

/// The number of segments of a pattern that are no parameter: the client takes the route that has the most.
#[must_use]
pub fn literal_segments(pattern: &str) -> usize {
    pattern.split('/').filter(|segment| !segment.is_empty() && !segment.starts_with(':')).count()
}

fn path_refusal(app: &str, path: &str, limits: &Limits) -> Option<SdtError> {
    if let Err(error) = check_path(path, limits.path_bytes) {
        return Some(refuse("sdt-app-path", app, format!("the path {path:?} cannot be in a page: {}", error.detail)));
    }
    if path.contains([' ', '"', '\'']) {
        return Some(refuse("sdt-app-path", app, format!("the path {path:?} holds a space or a quote: use letters, digits and - _ . ~ in the names of files")));
    }
    if path.ends_with('/') {
        return Some(refuse("sdt-app-path", app, format!("the path {path:?} ends with /: a file has a name")));
    }
    if matches!(path, "/azproxy.json" | "/azproxy.schema.json" | "/sdt.toml" | "/sdt.sig") || path == ROUTES_FILE {
        return Some(refuse("sdt-app-path", app, format!("the path {path} is written by the packager: give the file another path")));
    }
    None
}

/// The checks of a description (everything that can be seen without writing a file).
///
/// # Errors
///
/// One sentence that starts with the name of the app, with a stable code: `sdt-app-name`, `-host`, `-text`, `-path`, `-role`,
/// `-hash`, `-shell`, `-runtime`, `-route`, `-persist`, `-network`, `-permission`, `-requires`, `-icon`.
pub fn validate(desc: &AppDescription, limits: &Limits) -> Result<()> {
    let app = desc.name.as_str();
    if !name_ok(app) {
        return Err(SdtError::input("sdt-app-name", format!("the name {app:?} is 1 to 64 letters, digits, - and _, starting with a letter or a digit (it is the name of the file: AzMeet.sdt)")));
    }
    check_identity(desc, app)?;
    check_files(desc, app, limits)?;
    check_runtimes(desc, app)?;
    check_routes(desc, app)?;
    check_browser(desc, app)
}

fn check_identity(desc: &AppDescription, app: &str) -> Result<()> {
    if desc.hosts.is_empty() || desc.hosts.len() > 8 {
        return Err(refuse("sdt-app-host", app, format!("{} hosts are named and an app has 1 to 8 (example: meet.example.org)", desc.hosts.len())));
    }
    for (at, host) in desc.hosts.iter().enumerate() {
        if !valid_host(host) || host.len() > 253 {
            return Err(refuse("sdt-app-host", app, format!("{host:?} is no host name: lower case letters, digits, - and . (example: meet.example.org)")));
        }
        if desc.hosts[..at].contains(host) {
            return Err(refuse("sdt-app-host", app, format!("the host {host} is named twice")));
        }
    }
    if !text_ok(&desc.title, 256) || !desc.lang.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') || desc.lang.len() > 35 || !word_ok(&desc.theme, 64) || !matches!(desc.mode.as_str(), "" | "light" | "dark") || !word_ok(&desc.app_id, 255) {
        return Err(refuse("sdt-app-text", app, "title is text of at most 256 characters, lang is letters, digits and - (en, pt-BR), theme is one word, mode is light, dark or empty, and the id is letters, digits, - _ and . of at most 255 bytes"));
    }
    Ok(())
}

fn check_files(desc: &AppDescription, app: &str, limits: &Limits) -> Result<()> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut folders: BTreeSet<&str> = BTreeSet::new();
    for file in &desc.files {
        if let Some(error) = path_refusal(app, &file.path, limits) {
            return Err(error);
        }
        if !seen.insert(fold(&file.path)) {
            return Err(refuse("sdt-app-path", app, format!("the path {} is given twice (paths that differ in case only are one name on a disk that folds case)", file.path)));
        }
        let mut at = 0;
        while let Some(next) = file.path[at + 1..].find('/') {
            at += 1 + next;
            folders.insert(&file.path[..at]);
        }
        if !ROLES.contains(&file.role.as_str()) {
            return Err(refuse("sdt-app-role", app, format!("the file {} has the role {:?}, and the roles are {}", file.path, file.role, role_list())));
        }
        check_hash(app, file)?;
        if file.framework != file.path.starts_with(FRAMEWORK_DIR) || (file.framework && !file.hashed) {
            return Err(refuse("sdt-app-hash", app, format!("the file {}: a file of the framework lies below {FRAMEWORK_DIR} and carries the hash of its content in its name, and no other file lies there", file.path)));
        }
    }
    if let Some(icon) = &desc.icon {
        if !desc.files.iter().any(|file| file.path == *icon && file.role == "icon") {
            return Err(refuse("sdt-app-icon", app, format!("the icon {icon} is not one of the files with the role \"icon\"")));
        }
    }
    if let Some(file) = desc.files.iter().find(|file| folders.contains(file.path.as_str())) {
        return Err(refuse("sdt-app-path", app, format!("{} is a file and a folder: another path of the site lies below it", file.path)));
    }
    let shell = desc.files.iter().find(|file| file.path == desc.shell);
    match shell {
        None => Err(refuse("sdt-app-shell", app, format!("the shell {:?} is not one of the files: give the page that starts the runtime (example: /index.html)", desc.shell))),
        Some(file) if file.role != "shell" => Err(refuse("sdt-app-shell", app, format!("the shell {} has the role {:?} and the page that starts the runtime has the role \"shell\"", file.path, file.role))),
        Some(file) if file.bytes.len() > MAX_SHELL_BYTES => Err(refuse("sdt-app-shell", app, format!("the shell {} is {} bytes and the most that is read for its inline scripts is {MAX_SHELL_BYTES}", file.path, file.bytes.len()))),
        Some(_) => Ok(()),
    }
}

/// `shell, loader, runtime, ... and data`.
fn role_list() -> String {
    let (last, first) = ROLES.split_last().map_or(("", &[][..]), |(last, first)| (*last, first));
    format!("{} and {last}", first.join(", "))
}

fn check_hash(app: &str, file: &AppFile) -> Result<()> {
    let claims = is_hashed_name(&file.path);
    if file.hashed {
        let expected = named_for(&file.path, &file.bytes);
        if expected != file.path {
            return Err(refuse("sdt-app-hash", app, format!("the file {} is declared hashed and its name is not the one of its content: name it {expected} (content_name)", file.path)));
        }
    } else if claims {
        let expected = named_for(&file.path, &file.bytes);
        let how = if expected == file.path { "declare it hashed".to_string() } else { format!("name it {expected} (content_name) and declare it hashed, or give it a name without a hash") };
        return Err(refuse("sdt-app-hash", app, format!("the name of {} looks like a name with a content hash, and the edge would send the file as immutable: {how}", file.path)));
    }
    Ok(())
}

fn check_runtimes(desc: &AppDescription, app: &str) -> Result<()> {
    if desc.runtimes.len() > MAX_RUNTIMES {
        return Err(refuse("sdt-app-runtime", app, format!("{} runtime rows are given and an app has at most {MAX_RUNTIMES}: the layout modules are runtime rows, the callbacks and shards are files of the site", desc.runtimes.len())));
    }
    for (at, runtime) in desc.runtimes.iter().enumerate() {
        if runtime.id.is_empty() || !word_ok(&runtime.id, 64) {
            return Err(refuse("sdt-app-runtime", app, format!("the runtime id {:?} is 1 to 64 letters, digits, - _ or .", runtime.id)));
        }
        if desc.runtimes[..at].iter().any(|seen| seen.id == runtime.id) {
            return Err(refuse("sdt-app-runtime", app, format!("the runtime id {} is given twice", runtime.id)));
        }
        if Load::of_word(&runtime.load).is_none() {
            return Err(refuse("sdt-app-runtime", app, format!("the runtime {} loads {:?}, and the words are eager, idle, visible and interaction", runtime.id, runtime.load)));
        }
        if let Some(word) = runtime.requires.iter().find(|word| !RUNTIME_REQUIRES.contains(&word.as_str())) {
            return Err(refuse("sdt-app-runtime", app, format!("the runtime {} requires {word:?}, and the words are {}", runtime.id, RUNTIME_REQUIRES.join(", "))));
        }
        match desc.files.iter().find(|file| file.path == runtime.src) {
            None => return Err(refuse("sdt-app-runtime", app, format!("the runtime {} names the file {}, which is not one of the files", runtime.id, runtime.src))),
            Some(file) if file.role != "runtime" && file.role != "layout" => {
                return Err(refuse("sdt-app-runtime", app, format!("the runtime {} names {}, which has the role {:?}: a runtime row names a file with the role \"runtime\" or \"layout\"", runtime.id, file.path, file.role)));
            }
            Some(_) => {}
        }
    }
    Ok(())
}

fn check_routes(desc: &AppDescription, app: &str) -> Result<()> {
    if desc.routes.is_empty() || desc.routes.len() > MAX_ROUTES {
        return Err(refuse("sdt-app-route", app, format!("{} routes are given and an app has 1 to {MAX_ROUTES} (an app with one window and no registered route has the route \"/\")", desc.routes.len())));
    }
    if desc.languages.len() > 64 || desc.languages.iter().any(|tag| tag.is_empty() || tag.len() > 35 || !tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')) {
        return Err(refuse("sdt-app-text", app, "the languages are at most 64 tags of letters, digits and - (en, pt-BR)"));
    }
    let mut shown: HashSet<&str> = HashSet::new();
    let mut shapes: Vec<String> = Vec::new();
    let mut patterns: Vec<Pattern> = Vec::new();
    for route in &desc.routes {
        let pattern = route_pattern(&route.pattern).map_err(|why| refuse("sdt-app-route", app, why))?;
        if pattern.has_star() {
            return Err(refuse("sdt-app-route", app, format!("the route {:?} has a star: a route is a path with :name segments", route.pattern)));
        }
        let shape = shape_of(&route.pattern);
        if shapes.contains(&shape) {
            return Err(refuse("sdt-app-route", app, format!("the route {} takes the same paths as an earlier route (names of parameters do not make routes differ)", route.pattern)));
        }
        shapes.push(shape);
        if !route.layout.is_empty() && !desc.runtimes.iter().any(|runtime| runtime.id == route.layout) {
            return Err(refuse("sdt-app-route", app, format!("the route {} names the layout {:?}, which is no runtime id", route.pattern, route.layout)));
        }
        if let Some(page) = &route.first_paint {
            match desc.files.iter().find(|file| file.path == *page) {
                None => return Err(refuse("sdt-app-route", app, format!("the route {} names the page {page}, which is not one of the files", route.pattern))),
                Some(file) if file.role != "shell" => return Err(refuse("sdt-app-route", app, format!("the route {} names the page {page}, which has the role {:?} and a pre-rendered page has the role \"shell\"", route.pattern, file.role))),
                Some(_) => {}
            }
        }
        for page in &route.pages {
            let detail = if pattern.matches(&page.path).is_none() || page.path.contains([':', '*']) {
                format!("the page {} is no address of the route {}", page.path, route.pattern)
            } else if !shown.insert(page.path.as_str()) {
                format!("the page {} is given twice", page.path)
            } else if !desc.files.iter().any(|file| file.path == page.file && file.role == "shell") {
                format!("the page {} names the file {}, which is no file with the role \"shell\"", page.path, page.file)
            } else {
                continue;
            };
            return Err(refuse("sdt-app-route", app, detail));
        }
        patterns.push(pattern);
    }
    if shown.len() > MAX_VALUE_PAGES {
        return Err(refuse("sdt-app-route", app, format!("{} pages are given for the values of routes and the most is {MAX_VALUE_PAGES}", shown.len())));
    }
    if !desc.start.starts_with('/') || !patterns.iter().any(|pattern| pattern.matches(&desc.start).is_some()) {
        return Err(refuse("sdt-app-route", app, format!("the start route {:?} is the path of one of the routes (example: /)", desc.start)));
    }
    Ok(())
}

fn check_browser(desc: &AppDescription, app: &str) -> Result<()> {
    if Persist::of_word(&desc.persist).is_none() {
        return Err(refuse("sdt-app-persist", app, format!("persist is {:?}, and the words are opfs, idb and none", desc.persist)));
    }
    if desc.quota_mb > MAX_QUOTA_MB || (desc.persist == "none" && desc.quota_mb != 0) {
        return Err(refuse("sdt-app-persist", app, format!("quota_mb is {}: whole megabytes up to {MAX_QUOTA_MB}, and 0 for an app that keeps no state", desc.quota_mb)));
    }
    if desc.network.len() > MAX_HOSTS {
        return Err(refuse("sdt-app-network", app, format!("{} hosts may be fetched from and the most is {MAX_HOSTS}", desc.network.len())));
    }
    for (at, host) in desc.network.iter().enumerate() {
        if !host_is_plain(host) {
            return Err(refuse("sdt-app-network", app, format!("{host:?} is no plain host name in lower case (no scheme, port or path; \"*.example.org\" is allowed)")));
        }
        if desc.network[..at].contains(host) {
            return Err(refuse("sdt-app-network", app, format!("the host {host} is named twice")));
        }
    }
    for (at, word) in desc.permissions.iter().enumerate() {
        if !PERMISSIONS.contains(&word.as_str()) {
            return Err(refuse("sdt-app-permission", app, format!("the permission {word:?} is none of {}", PERMISSIONS.join(", "))));
        }
        if desc.permissions[..at].contains(word) {
            return Err(refuse("sdt-app-permission", app, format!("the permission {word} is named twice")));
        }
    }
    for (at, word) in desc.requires.iter().enumerate() {
        if !REQUIRES.contains(&word.as_str()) {
            return Err(refuse("sdt-app-requires", app, format!("the requirement {word:?} is none of {}", REQUIRES.join(", "))));
        }
        if desc.requires[..at].contains(word) {
            return Err(refuse("sdt-app-requires", app, format!("the requirement {word} is named twice")));
        }
    }
    if desc.persist == "opfs" && !desc.requires.iter().any(|word| word == "opfs") {
        return Err(refuse("sdt-app-requires", app, "persist is \"opfs\", so the requirements list \"opfs\""));
    }
    for runtime in &desc.runtimes {
        if let Some(word) = runtime.requires.iter().find(|word| word.as_str() != "wasm" && !desc.requires.contains(word)) {
            return Err(refuse("sdt-app-requires", app, format!("the runtime {} requires {word:?}, so the requirements of the app list it", runtime.id)));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "appdesc_test.rs"]
pub(crate) mod tests;
