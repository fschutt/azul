//! `write_app_folder` and `package_app`: the folder of a web-lifted app and its signed `.sdt` file.
//!
//! [`write_app_folder`] writes the files of an [`AppDescription`], the route table `/app/routes.json` and the `azproxy.json` of the site, so
//! that a build machine that holds no owner key hands the folder to a computer that does: `azproxy package FOLDER FILE.sdt`. [`package_app`]
//! is that folder and the packager of `azproxy package` in one call.
//!
//! The `azproxy.json` is the one of the author ([`AppDescription::site_file`]) with what it does not say filled in. The app adds:
//!
//! - its name, title, icon and languages, and one entry of `pages` for each route;
//! - one rule of `rewrites` for each route, so that a deep link, a reload or a pasted address is answered with the shell (or with the
//!   pre-rendered page of the route) on every edge server; the rules are in the order the client takes a route: the most literal
//!   segments first, the route that was registered first on a tie, and every route but `/` also with a trailing slash (the client drops empty segments);
//! - `client.app`, `client.runtimes` and `client.requires` for the browser;
//! - the headers: `X-Content-Type-Options`, `Referrer-Policy` and `Permissions-Policy` for every path (the edge adds `Cross-Origin-Opener-Policy`
//!   and `Cross-Origin-Embedder-Policy` to every answer of an app that requires `cross-origin-isolation`), and one `Content-Security-Policy`
//!   that names the scripts and styles written inline in the pages of the app by their SHA-256 hashes, so that `'unsafe-inline'` stays out.

use std::{
    fs,
    path::{Path, PathBuf},
};

use azul_crypto::{hash::sha256_parts, rng::Rng};

use crate::{
    appdesc::{literal_segments, validate, AppDescription, RuntimeDesc, ROUTES_FILE},
    error::{Result, SdtError},
    json::{to_text, Json},
    keys::OwnerKeys,
    limits::Limits,
    pack::{self, Ledger, Packaged, AZPROXY_VERSION},
    pattern::Pattern,
    sitefile::FILE,
    sitefill::{fill_from_app, AppFacts, Filled},
    text::{base64_std, hex},
};

/// The most inline scripts, and the most inline styles, that one page of the app may hold: each is a hash in the policy.
pub const MAX_INLINE: usize = 16;
/// The most pages of values that get a rule of their own. The address of a page without one is answered through its folder, with one redirect to
/// the closing `/`.
const MAX_PAGE_RULES: usize = 512;
/// The longest value of a header.
const HEADER_MAX: usize = 4096;
/// The features that a page is denied unless the app names them.
static DENIED: [&str; 8] = ["camera", "microphone", "geolocation", "payment", "usb", "serial", "bluetooth", "hid"];

/// What [`write_app_folder`] wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppFolder {
    /// The files of the site, without `azproxy.json` and the route table.
    pub files: usize,
    pub bytes: u64,
    pub routes: usize,
    /// The rules of `rewrites` that the app added.
    pub rewrites: usize,
    /// What was noticed in the shell pages and went on: one sentence each.
    pub warnings: Vec<String>,
    /// The text of the `azproxy.json` that was written.
    pub site_text: String,
    /// The routes that the author's `azproxy.json` did not name.
    pub added: Vec<String>,
}

/// What [`package_app`] made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackagedApp {
    /// `<out_dir>/<name>.sdt`.
    pub path: PathBuf,
    pub packaged: Packaged,
    pub routes: usize,
    pub rewrites: usize,
    /// The sentences of the shell pages and of the packager.
    pub warnings: Vec<String>,
}

/// Where and when [`package_app`] packages.
#[derive(Clone, Copy, Debug)]
pub struct AppRequest<'a> {
    /// The folder the file goes to; it exists.
    pub out_dir: &'a Path,
    /// The time of the build, in seconds since 1970.
    pub now: u64,
    /// The name of the program, as `[build] generator` writes it.
    pub generator: &'a str,
}

/// The inline scripts and styles of a page, as hashes of a content security policy, and what the policy blocks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Inline {
    pub scripts: Vec<String>,
    pub styles: Vec<String>,
    /// What is in the page and is blocked by the policy: one sentence each.
    pub notes: Vec<String>,
}

struct Tag {
    /// The name of the element in lower case.
    name: String,
    attrs: Vec<(String, String)>,
    /// The index after the `>`.
    end: usize,
}

/// Reads the tag that starts at `at` (the `<`): its element, its attributes, and where it ends. `None` for a `<` that starts no tag.
fn read_tag(html: &[u8], at: usize) -> Option<Tag> {
    let mut i = at + 1;
    let start = i;
    while i < html.len() && (html[i].is_ascii_alphanumeric() || html[i] == b'-') {
        i += 1;
    }
    if i == start || !html[start].is_ascii_alphabetic() {
        return None;
    }
    let name = String::from_utf8_lossy(&html[start..i]).to_ascii_lowercase();
    let mut attrs = Vec::new();
    loop {
        while i < html.len() && (html[i].is_ascii_whitespace() || html[i] == b'/') {
            i += 1;
        }
        if i >= html.len() {
            return None;
        }
        if html[i] == b'>' {
            return Some(Tag { name, attrs, end: i + 1 });
        }
        let key_start = i;
        while i < html.len() && !html[i].is_ascii_whitespace() && !matches!(html[i], b'=' | b'>' | b'/') {
            i += 1;
        }
        let key = String::from_utf8_lossy(&html[key_start..i]).to_ascii_lowercase();
        while i < html.len() && html[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if i < html.len() && html[i] == b'=' {
            i += 1;
            while i < html.len() && html[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < html.len() && (html[i] == b'"' || html[i] == b'\'') {
                let quote = html[i];
                let from = i + 1;
                let close = html[from..].iter().position(|byte| *byte == quote)? + from;
                value = String::from_utf8_lossy(&html[from..close]).to_string();
                i = close + 1;
            } else {
                let from = i;
                while i < html.len() && !html[i].is_ascii_whitespace() && html[i] != b'>' {
                    i += 1;
                }
                value = String::from_utf8_lossy(&html[from..i]).to_string();
            }
        }
        if key.is_empty() {
            i += 1;
        } else {
            attrs.push((key, value));
        }
    }
}

fn find_from(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() || from > haystack.len() - needle.len() {
        return None;
    }
    haystack[from..].windows(needle.len()).position(|window| window == needle).map(|at| at + from)
}

fn csp_hash(content: &[u8]) -> String {
    format!("'sha256-{}'", base64_std(&sha256_parts(&[content])))
}

/// What the page `shown` holds inline: the hashes of its scripts and styles, and the inline event handlers and style attributes that the
/// policy blocks. A script of a type that is data (`application/json`) is no script and has no hash.
#[must_use]
pub fn scan_inline(html: &[u8], shown: &str) -> Inline {
    let lower = html.to_ascii_lowercase();
    let mut found = Inline::default();
    let mut handlers = 0usize;
    let mut at = 0usize;
    while let Some(lt) = lower[at..].iter().position(|byte| *byte == b'<').map(|found| found + at) {
        at = lt + 1;
        if lower[lt..].starts_with(b"<!--") {
            at = find_from(&lower, b"-->", lt + 4).map_or(lower.len(), |close| close + 3);
            continue;
        }
        let Some(tag) = read_tag(html, lt) else { continue };
        at = tag.end;
        let raw = tag.name == "script" || tag.name == "style";
        for (key, _) in &tag.attrs {
            let is_handler = key.len() > 2 && key.starts_with("on") && key.bytes().all(|byte| byte.is_ascii_lowercase());
            if is_handler || key == "style" {
                handlers += 1;
                if found.notes.len() < 3 {
                    let what = if is_handler { format!("the event handler {key}") } else { "a style attribute".to_string() };
                    found.notes.push(format!("{shown} holds {what} in a <{}> tag, and the content security policy blocks it: move it into a script or a style file", tag.name));
                }
            }
        }
        if !raw {
            continue;
        }
        let close = format!("</{}", tag.name);
        let end = find_from(&lower, close.as_bytes(), tag.end).unwrap_or(lower.len());
        let content = &html[tag.end..end];
        at = find_from(&lower, b">", end).map_or(lower.len(), |gt| gt + 1);
        if content.is_empty() {
            continue;
        }
        let attr = |name: &str| tag.attrs.iter().find(|(key, _)| key == name).map(|(_, value)| value.to_ascii_lowercase());
        let hash = csp_hash(content);
        let list = if tag.name == "style" {
            Some(&mut found.styles)
        } else if attr("src").is_some() {
            None
        } else if matches!(attr("type").as_deref(), None | Some("" | "module" | "text/javascript" | "application/javascript" | "importmap")) {
            Some(&mut found.scripts)
        } else {
            None
        };
        if let Some(list) = list {
            if !list.contains(&hash) {
                list.push(hash);
            }
        }
    }
    if handlers > found.notes.len() {
        found.notes.push(format!("{shown} holds {handlers} inline event handlers and style attributes in all, and the content security policy blocks them"));
    }
    found
}

/// One rule of `rewrites`: where from, where to, and whether it stands back behind a file at the path.
type Rule = (String, String, bool);

/// The rewrites of the routes, in the order the client takes a route.
///
/// Each route is written with its trailing-slash twin, because the client drops empty segments (`/about/` and `/user/42/` are routes of the
/// client). The front page `/` has none. A static route with a pre-rendered page is answered with that page whether or not a file is at its
/// path (`only_if_missing = false`); any other route is answered with the shell only where no file is. The route `/` is the `index.html` of the
/// site and needs no rule when the shell or its page is that file. The pages of values (`/user/42`) come first: each is one address.
fn rewrites(desc: &AppDescription) -> Vec<Rule> {
    let mut order: Vec<usize> = (0..desc.routes.len()).collect();
    order.sort_by_key(|index| std::cmp::Reverse(literal_segments(&desc.routes[*index].pattern)));
    let mut rules: Vec<Rule> = desc.routes.iter().flat_map(|route| &route.pages).take(MAX_PAGE_RULES).map(|page| (page.path.clone(), page.file.clone(), false)).collect();
    for index in order {
        let route = &desc.routes[index];
        let dynamic = route.pattern.split('/').any(|segment| segment.starts_with(':'));
        let page = route.first_paint.clone().unwrap_or_else(|| desc.shell.clone());
        let only_if_missing = dynamic || route.first_paint.is_none();
        if route.pattern == "/" {
            if page != "/index.html" {
                rules.push((route.pattern.clone(), page, only_if_missing));
            }
            continue;
        }
        rules.push((route.pattern.clone(), page.clone(), only_if_missing));
        if !route.pattern.ends_with('/') {
            rules.push((format!("{}/", route.pattern), page, only_if_missing));
        }
    }
    rules
}

fn permissions_policy(desc: &AppDescription) -> String {
    let mut parts: Vec<String> = DENIED.iter().map(|feature| if desc.permissions.iter().any(|word| word == feature) { format!("{feature}=(self)") } else { format!("{feature}=()") }).collect();
    parts.extend(desc.permissions.iter().filter(|word| !DENIED.contains(&word.as_str())).map(|word| format!("{word}=(self)")));
    parts.join(", ")
}

fn policy_for(desc: &AppDescription, inline: &Inline) -> String {
    let mut scripts = String::from("'self' 'wasm-unsafe-eval'");
    for hash in &inline.scripts {
        scripts.push(' ');
        scripts.push_str(hash);
    }
    let mut styles = String::from("'self'");
    for hash in &inline.styles {
        styles.push(' ');
        styles.push_str(hash);
    }
    let mut connect = String::from("'self'");
    for host in &desc.network {
        connect.push_str(&format!(" https://{host} wss://{host}"));
    }
    format!(
        "default-src 'none'; script-src {scripts}; style-src {styles}; connect-src {connect}; img-src 'self' data: blob:; font-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
    )
}

/// What the packer adds to the `azproxy.json` of the app: the rules of the routes, the headers, and the tables for the browser.
fn packed_part(desc: &AppDescription, pages: &[Inline], rules: &[Rule]) -> Result<String> {
    let app = desc.name.as_str();
    let s = |text: &str| Json::Str(text.to_string());
    let list = |words: &[String]| Json::Arr(words.iter().map(|word| s(word)).collect());
    let object = |members: Vec<(&str, Json)>| Json::Obj(members.into_iter().map(|(key, value)| (key.to_string(), value)).collect());
    let rewrites = rules.iter().map(|(from, to, only_if_missing)| object(vec![("from", s(from)), ("to", s(to)), ("only_if_missing", Json::Bool(*only_if_missing))])).collect();
    // The header rules match the path of the request, and a deep link such as /user/42 is answered with the shell: one policy for every
    // path holds the hashes of the inline scripts and styles of all pages of the app. (The two headers of cross-origin isolation are not
    // written here: the edge sends them on every answer of a site whose `client.requires` names `cross-origin-isolation`.)
    let mut inline = Inline::default();
    for page in pages {
        for (from, to) in [(&page.scripts, &mut inline.scripts), (&page.styles, &mut inline.styles)] {
            for hash in from {
                if !to.contains(hash) {
                    to.push(hash.clone());
                }
            }
        }
    }
    let policy = policy_for(desc, &inline);
    if policy.len() > HEADER_MAX {
        return Err(SdtError::input("sdt-app-network", format!("{app}: the content security policy of the app is {} bytes and a header is at most {HEADER_MAX}: name fewer hosts to fetch from, or put inline scripts and styles into files", policy.len())));
    }
    let set = object(vec![("X-Content-Type-Options", s("nosniff")), ("Referrer-Policy", s("same-origin")), ("Permissions-Policy", s(&permissions_policy(desc))), ("Content-Security-Policy", s(&policy))]);
    let network = if desc.network.is_empty() { s("none") } else { list(&desc.network) };
    let state = object(vec![("persist", s(&desc.persist)), ("quota_mb", Json::Int(desc.quota_mb))]);
    let mut client = Vec::new();
    if !desc.requires.is_empty() {
        client.push(("requires", list(&desc.requires)));
    }
    client.push(("app", object(vec![("shell", s(&desc.shell)), ("state", state), ("network", network)])));
    if !desc.runtimes.is_empty() {
        let row = |runtime: &RuntimeDesc| {
            let mut row = vec![("id", s(&runtime.id)), ("src", s(&runtime.src)), ("load", s(&runtime.load))];
            if !runtime.requires.is_empty() {
                row.push(("requires", list(&runtime.requires)));
            }
            object(row)
        };
        client.push(("runtimes", Json::Arr(desc.runtimes.iter().map(row).collect())));
    }
    let optimize = object(vec![("variants", list(&["br".to_string(), "gzip".to_string()])), ("hashed_names", s("detect"))]);
    Ok(to_text(&object(vec![
        ("format", Json::Int(3)),
        ("rewrites", Json::Arr(rewrites)),
        ("headers", Json::Arr(vec![object(vec![("match", s("/*")), ("set", set)])])),
        ("client", object(client)),
        ("optimize", optimize),
    ])))
}

/// The `azproxy.json` of the app: the one of the author with everything that it does not say filled in.
fn site_file(desc: &AppDescription, pages: &[Inline], rules: &[Rule]) -> Result<Filled> {
    let more = packed_part(desc, pages, rules)?;
    let routes: Vec<String> = desc.routes.iter().map(|route| route.pattern.clone()).collect();
    let facts = AppFacts {
        name: &desc.name,
        title: Some(desc.title.as_str()).filter(|title| !title.is_empty()),
        hosts: &desc.hosts,
        icon: desc.icon.as_deref(),
        languages: &desc.languages,
        routes: &routes,
        idle_controls: desc.idle_controls.len() as u64,
    };
    fill_from_app(desc.site_file.as_deref(), &facts, Some(&more), AZPROXY_VERSION)
}

fn routes_json(desc: &AppDescription) -> String {
    let s = |text: &str| Json::Str(text.to_string());
    let routes: Vec<Json> = desc
        .routes
        .iter()
        .map(|route| {
            let params: Vec<Json> = Pattern::parse(&route.pattern).map(|pattern| pattern.param_names().iter().map(|name| s(name)).collect()).unwrap_or_default();
            let layout_url = desc.runtimes.iter().find(|runtime| runtime.id == route.layout).map_or_else(String::new, |runtime| runtime.src.clone());
            let mut row = vec![
                ("pattern".to_string(), s(&route.pattern)),
                ("params".to_string(), Json::Arr(params)),
                ("layout".to_string(), s(&route.layout)),
                ("layout_url".to_string(), s(&layout_url)),
                ("first_paint".to_string(), route.first_paint.as_deref().map_or(Json::Null, s)),
            ];
            if !route.pages.is_empty() {
                row.push(("pages".to_string(), Json::Arr(route.pages.iter().map(|page| s(&page.path)).collect())));
            }
            Json::Obj(row)
        })
        .collect();
    let app = Json::Obj(vec![
        ("name".to_string(), s(&desc.name)),
        ("id".to_string(), s(&desc.app_id)),
        ("title".to_string(), s(&desc.title)),
        ("lang".to_string(), s(&desc.lang)),
        ("theme".to_string(), s(&desc.theme)),
        ("mode".to_string(), s(&desc.mode)),
    ]);
    let table = Json::Obj(vec![
        ("version".to_string(), Json::Int(1)),
        ("app".to_string(), app),
        ("shell".to_string(), s(&desc.shell)),
        ("start".to_string(), s(&desc.start)),
        ("routes".to_string(), Json::Arr(routes)),
    ]);
    format!("{}\n", to_text(&table))
}

fn put(dir: &Path, path: &str, bytes: &[u8]) -> Result<()> {
    let target = dir.join(path.trim_start_matches('/'));
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|error| SdtError::io(format!("{} cannot be made: {error}", parent.display())))?;
    }
    fs::write(&target, bytes).map_err(|error| SdtError::io(format!("{} cannot be written: {error}", target.display())))
}

/// Writes the folder of the app: its files, `/app/routes.json` and `azproxy.json`.
///
/// # Errors
///
/// The refusals of [`validate`]; `sdt-app-folder` when `dir` is a file or a folder that holds something; `sdt-app-network` for a policy that
/// is over the size of a header; what the reader of `azproxy.json` says about the author's file; `sdt-io` for the disk.
pub fn write_app_folder(desc: &AppDescription, dir: &Path, limits: &Limits) -> Result<AppFolder> {
    validate(desc, limits)?;
    match fs::read_dir(dir) {
        Ok(mut entries) => {
            if entries.next().is_some() {
                return Err(SdtError::input("sdt-app-folder", format!("{} holds files: write the folder of the app into a new folder, or empty this one first", dir.display())));
            }
        }
        Err(_) if dir.exists() => return Err(SdtError::input("sdt-app-folder", format!("{} is a file: name a folder to write", dir.display()))),
        Err(_) => {}
    }
    let mut warnings = Vec::new();
    let mut pages: Vec<Inline> = Vec::new();
    for file in desc.files.iter().filter(|file| file.role == "shell") {
        let inline = scan_inline(&file.bytes, &file.path);
        if inline.scripts.len() > MAX_INLINE || inline.styles.len() > MAX_INLINE {
            return Err(SdtError::input("sdt-app-shell", format!("{}: the page {} holds {} inline scripts and {} inline styles, and the most is {MAX_INLINE} of each: put them into files", desc.name, file.path, inline.scripts.len(), inline.styles.len())));
        }
        warnings.extend(inline.notes.iter().cloned());
        pages.push(inline);
    }
    let rules = rewrites(desc);
    let site = site_file(desc, &pages, &rules)?;
    fs::create_dir_all(dir).map_err(|error| SdtError::io(format!("{} cannot be made: {error}", dir.display())))?;
    let mut bytes = 0u64;
    for file in &desc.files {
        put(dir, &file.path, &file.bytes)?;
        bytes += file.bytes.len() as u64;
    }
    put(dir, ROUTES_FILE, routes_json(desc).as_bytes())?;
    put(dir, FILE, site.text.as_bytes())?;
    Ok(AppFolder { files: desc.files.len(), bytes, routes: desc.routes.len(), rewrites: rules.len(), warnings, site_text: site.text, added: site.added })
}

/// The folder of the app written next to the file, packaged, and removed: `<out_dir>/<name>.sdt`.
///
/// # Errors
///
/// The refusals of [`write_app_folder`] and of [`pack::pack`] (the file is not written when any of them stops the run); `sdt-io` when
/// `out_dir` is no folder (it is not made).
pub fn package_app(desc: &AppDescription, request: &AppRequest<'_>, ledger: &mut dyn Ledger, owner: &OwnerKeys, limits: &Limits, rng: &mut dyn Rng) -> Result<PackagedApp> {
    validate(desc, limits)?;
    if !request.out_dir.is_dir() {
        return Err(SdtError::io(format!("{} is not a folder: make it first, the .sdt file is written into it", request.out_dir.display())));
    }
    let mut tag = [0u8; 6];
    rng.fill(&mut tag).map_err(|_| SdtError::input("sdt-rng", "the random source failed"))?;
    let work = request.out_dir.join(format!(".{}.build-{}", desc.name, hex(&tag)));
    let folder = match write_app_folder(desc, &work, limits) {
        Ok(folder) => folder,
        Err(error) => {
            let _ = fs::remove_dir_all(&work);
            return Err(error);
        }
    };
    let out = request.out_dir.join(format!("{}.sdt", desc.name));
    let asked = pack::Request { folder: &work, out: &out, version: desc.version, allow: &[], now: request.now, until: None, generator: request.generator, program_version: AZPROXY_VERSION };
    let made = pack::pack(&asked, ledger, owner, limits, rng);
    let _ = fs::remove_dir_all(&work);
    let packaged = made?;
    let mut warnings = folder.warnings;
    warnings.extend(packaged.warnings.iter().cloned());
    Ok(PackagedApp { path: out, packaged, routes: folder.routes, rewrites: folder.rewrites, warnings })
}

#[cfg(test)]
#[path = "appdesc_write_test.rs"]
mod tests;
