//! The rules of `sdt.toml` that decide how a request is answered, read once when a version is loaded: the paths that are denied,
//! the redirects, the rewrites, the cache rules, the header rules, and the headers that every answer of the version carries.
//! The matcher is the one the packager checked the file with (`azlin_sdt::pattern`), so the edge answers with the rules the
//! publisher wrote and signed.
//!
//! The order in which a request meets them: a denied path (403), a redirect, a rewrite that has no condition, a file of the
//! version (or the index of a folder), a rewrite that applies only when no file is there, the page for a missing path (404).
//! The first rule that matches in each list wins. The name of a file that is not there (`/app.js`) gets no page of such a rewrite: it is a 404.

use azlin_sdt::{
    hashed::{is_page, keep, may_hold_hash},
    pattern::{expand, Captures, Pattern},
    sitemeta::{CacheRule, Hashed, SiteMeta},
    sitemeta_run::LimitRule,
    sitemeta_web::is_framework,
};

use crate::{
    http::{decode_path, encode_path},
    visitor::Closing,
};

/// The headers of an app that needs a page isolated from other origins (`requires = ["cross-origin-isolation"]`), which a
/// browser needs for shared memory between threads.
pub static ISOLATION_HEADERS: [(&str, &str); 2] = [("Cross-Origin-Opener-Policy", "same-origin"), ("Cross-Origin-Embedder-Policy", "require-corp")];
/// The word in `requires` that asks for [`ISOLATION_HEADERS`].
pub const ISOLATION_WORD: &str = "cross-origin-isolation";
/// What a file whose name carries its hash is sent with.
pub const IMMUTABLE: &str = "public, max-age=31536000, immutable";
/// What every other file is sent with: the browser asks again each time and the tag answers it with a 304.
pub const REVALIDATE: &str = "no-cache";

/// The headers that go with one file: its `Cache-Control` and the headers of the rules that match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dress {
    pub cache_control: String,
    pub extra: Vec<(String, String)>,
}

/// A rule that answers with a redirect.
#[derive(Clone, Debug)]
struct Redirecting {
    from: Pattern,
    to: String,
    status: u16,
}

/// A rule that answers a path with the bytes of another path.
#[derive(Clone, Debug)]
struct Rewriting {
    from: Pattern,
    to: String,
    only_if_missing: bool,
}

/// So much in so many seconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rate {
    pub most: u64,
    pub per_s: u64,
}

impl Rate {
    #[must_use]
    pub const fn new(most: u64, per_s: u64) -> Rate {
        Rate { most, per_s }
    }
}

/// Where a request is counted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum At {
    /// Every request, before anything is looked for.
    Door,
    /// One that the app is to answer, before it is asked.
    App,
}

/// So often, and the name of the count: the rule and its numbers, for the log too. Another version that has the same rule goes on with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Most {
    pub rate: Rate,
    pub name: String,
}

/// A request as the limits see it.
#[derive(Clone, Copy, Debug)]
pub struct Call<'a> {
    pub method: &'a str,
    /// The method that a header asks the app to take the request for (`X-HTTP-Method-Override`).
    pub instead: Option<&'a str>,
    /// Decoded, as [`crate::http::parse`] reads it.
    pub path: &'a str,
    /// As it was sent: an app without plain addresses reads its path there (`/?q=user/login`).
    pub query: Option<&'a str>,
}

/// The paths that a query may name.
enum InQuery {
    Paths(Vec<String>),
    /// It has more parts than anybody writes, so nobody looks through them.
    Hidden,
}

/// The most parts of a query that are looked at.
const MOST_PARTS: usize = 256;

/// A part of a query as an app reads it; `None` for one that is no text.
fn in_letters(text: &str) -> Option<String> {
    decode_path(&text.replace('+', " ")).ok()
}

/// Every value of `query` as a path, and every name without a value: `q=user/login`, `route=/user/login` and `/user/login` are `/user/login`.
fn paths_in(query: &str) -> InQuery {
    let parts: Vec<&str> = query.split('&').take(MOST_PARTS + 1).collect();
    if parts.len() > MOST_PARTS {
        return InQuery::Hidden;
    }
    let words = parts.into_iter().map(|part| part.split_once('=').map_or(part, |(_, value)| value)).filter(|word| !word.is_empty());
    InQuery::Paths(words.filter_map(in_letters).map(|word| format!("/{}", word.trim_start_matches('/'))).collect())
}

/// The methods that `query` asks the app to take the request for (`_method=POST`): some apps do so for a `GET` too.
fn methods_in(query: &str) -> Vec<String> {
    query.split('&').filter_map(|part| part.split_once('=')).filter(|(name, _)| in_letters(name).is_some_and(|name| name == "_method")).filter_map(|(_, value)| in_letters(value)).collect()
}

/// A rule about how often a path may be asked for ([`crate::rates`]).
#[derive(Clone, Debug)]
pub struct Limit {
    /// In small letters, as the paths that it is asked about: more than one app takes `/User/Login` for `/user/login`.
    pattern: Pattern,
    method: Option<String>,
    at: At,
    pub per_address: Option<Most>,
    pub per_site: Option<Most>,
}

impl Limit {
    fn of(rule: &LimitRule) -> Option<Limit> {
        let (at, scope) = if rule.app_only { (At::App, " (the app)") } else { (At::Door, "") };
        let most = |rate: azlin_sdt::sitemeta_run::Rate, whose: &str| {
            let method = rule.method.as_ref().map_or_else(String::new, |method| format!("{method} "));
            Most { rate: Rate::new(rate.count, rate.per_seconds), name: format!("{method}{}{scope}, {} in {} s {whose}", rule.pattern, rate.count, rate.per_seconds) }
        };
        let (per_address, per_site) = (rule.per_address.map(|rate| most(rate, "for one address")), rule.per_site.map(|rate| most(rate, "for all visitors")));
        Some(Limit { pattern: Pattern::parse(&rule.pattern.to_ascii_lowercase()).ok()?, method: rule.method.clone(), at, per_address, per_site })
    }

    /// A `HEAD` counts as a `GET`: the app makes the same page for it.
    fn is_for(&self, at: At, method: &str) -> bool {
        self.at == at && self.method.as_ref().is_none_or(|own| own.eq_ignore_ascii_case(method) || (own == "GET" && method.eq_ignore_ascii_case("HEAD")))
    }

    /// Whether it counts what visitors send (a sign-in, a comment) and not what they look at.
    fn is_of_what_is_sent(&self) -> bool {
        self.method.as_ref().is_some_and(|own| !["GET", "HEAD"].iter().any(|looks| own.eq_ignore_ascii_case(looks)))
    }

    /// Whether it is for `path`, in any of the [`spellings`] that an app takes for the same thing, as a denied path is.
    fn holds(&self, path: &str) -> bool {
        let path = path.to_ascii_lowercase();
        let folder = as_folder(&path);
        let pattern = std::slice::from_ref(&self.pattern);
        spellings(&path, &folder).chain(behind_scripts(&folder)).any(|one| names(pattern, one)) || names_index(pattern, &folder)
    }
}

/// The rules of a site. One that is there twice counts once.
fn limits(rules: &[LimitRule]) -> Vec<Limit> {
    let mut limits: Vec<Limit> = Vec::new();
    for limit in rules.iter().filter_map(Limit::of) {
        if !limits.iter().any(|have| (&have.per_address, &have.per_site) == (&limit.per_address, &limit.per_site)) {
            limits.push(limit);
        }
    }
    limits
}

/// What is behind a script in `folder` ([`as_folder`]): `/index.php/login/` has an app that takes its address apart open `/login`.
fn behind_scripts(folder: &str) -> impl Iterator<Item = &str> {
    let last = folder.len() - 1;
    let ends = folder.match_indices('/').map(|(at, _)| at).filter(move |at| *at < last && folder[..*at].to_ascii_lowercase().ends_with(".php"));
    ends.flat_map(move |at| [&folder[at..], &folder[at..last]])
}

/// What a version says about how it is answered.
#[derive(Clone, Debug, Default)]
pub struct Rules {
    deny: Vec<Pattern>,
    preview_only: Vec<Pattern>,
    redirects: Vec<Redirecting>,
    rewrites: Vec<Rewriting>,
    headers: Vec<(Pattern, Vec<(String, String)>)>,
    caches: Vec<(Pattern, Policy)>,
    limits: Vec<Limit>,
    hashed: Option<Hashed>,
    always: Vec<(String, String)>,
    /// The page of a denied path, without its leading `/`.
    pub error_403: Option<String>,
    /// The paths that need a sign-in.
    pub closing: Option<Closing>,
}

/// What a cache rule of the site says of the files it hits.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Policy {
    /// The value of `Cache-Control`, for whatever is answered there.
    Always(String),
    /// The same for `immutable`: only for a file that is asked for by its own name and is no page.
    OwnName(String),
}

fn clean_value(value: &str) -> bool {
    !value.chars().any(char::is_control)
}

/// The `Cache-Control` value of a rule: `public, max-age=N` and what the rule adds; `no-cache` when the time is 0.
#[must_use]
pub fn render_cache(rule: &CacheRule) -> String {
    let mut parts: Vec<String> = Vec::new();
    if rule.ttl == 0 {
        parts.push("no-cache".to_string());
    } else {
        parts.push("public".to_string());
        parts.push(format!("max-age={}", rule.ttl));
    }
    if rule.immutable {
        parts.push("immutable".to_string());
    }
    if rule.revalidate {
        parts.push("must-revalidate".to_string());
    }
    if let Some(seconds) = rule.stale_while_revalidate {
        parts.push(format!("stale-while-revalidate={seconds}"));
    }
    if let Some(seconds) = rule.stale_if_error {
        parts.push(format!("stale-if-error={seconds}"));
    }
    parts.join(", ")
}

/// `path` (decoded, starting with `/`) as a folder without `//`, `/./` and `/x/../`: `/a/b/`, or `/`.
pub(crate) fn as_folder(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    let mut folder = String::with_capacity(path.len() + 1);
    for part in parts {
        folder.push('/');
        folder.push_str(part);
    }
    folder.push('/');
    folder
}

/// The spellings of `path` that a rule of what is refused is asked about; `folder` is [`as_folder`] of it. An app behind the proxy takes
/// several for one file: `/a//b`, `/a/./b` and `/x/../a/b` are `/a/b`, a folder is found with and without its slash, and for `/a.php/rest`
/// or `/a.sql/rest` the PHP server takes the beginning that is a file. So every beginning whose last part has a dot is one of them.
fn spellings<'a>(path: &'a str, folder: &'a str) -> impl Iterator<Item = &'a str> {
    let last = folder.len() - 1;
    let beginnings = folder.match_indices('/').map(|(at, _)| at).filter(move |at| *at > 0).map(|at| &folder[..at]);
    [path, folder].into_iter().chain(beginnings.filter(move |one| one.len() == last || one.rsplit('/').next().is_some_and(|part| part.contains('.'))))
}

/// The names of the page of a folder: a rule for `/admin/index.php` is a rule for `/admin/` and `/admin`.
static INDEX_NAMES: [&str; 3] = ["index.php", "index.html", "index.htm"];

/// Whether one of `patterns` is for `one`.
fn names(patterns: &[Pattern], one: &str) -> bool {
    patterns.iter().any(|pattern| pattern.matches(one).is_some())
}

/// Whether one of `patterns` is the page of `folder` (`/admin/`), the top folder left out: `/` is the site.
fn names_index(patterns: &[Pattern], folder: &str) -> bool {
    folder != "/" && patterns.iter().any(|pattern| pattern.text().strip_prefix(folder).is_some_and(|name| INDEX_NAMES.contains(&name)))
}

impl Rules {
    /// The rules of `meta`. A pattern that cannot be read is left out: the packager refused such a file, so there is none.
    #[must_use]
    pub fn of(meta: &SiteMeta) -> Rules {
        let page = |path: &str| path.strip_prefix('/').unwrap_or(path).to_string();
        let mut always: Vec<(String, String)> = Vec::new();
        if meta.client.as_ref().is_some_and(|declared| declared.requires.iter().any(|word| word == ISOLATION_WORD)) {
            always.extend(ISOLATION_HEADERS.iter().map(|(name, value)| ((*name).to_string(), (*value).to_string())));
        }
        Rules {
            // A path of preview_only is denied as well; a visitor with a preview link passes it on to the app ([`Rules::preview_only`]).
            deny: meta.routes.deny.iter().chain(&meta.routes.preview_only).filter_map(|text| Pattern::parse(text).ok()).collect(),
            preview_only: meta.routes.preview_only.iter().filter_map(|text| Pattern::parse(text).ok()).collect(),
            redirects: meta.redirects.iter().filter_map(|rule| Some(Redirecting { from: Pattern::parse(&rule.from).ok()?, to: rule.to.clone(), status: rule.status })).filter(|rule| clean_value(&rule.to)).collect(),
            rewrites: meta.rewrites.iter().filter_map(|rule| Some(Rewriting { from: Pattern::parse(&rule.from).ok()?, to: rule.to.clone(), only_if_missing: rule.only_if_missing })).collect(),
            headers: meta
                .headers
                .iter()
                .filter_map(|rule| Some((Pattern::parse(&rule.pattern).ok()?, rule.set.iter().filter(|(name, value)| clean_value(name) && clean_value(value)).cloned().collect())))
                .collect(),
            caches: meta.caches.iter().filter_map(|rule| Some((Pattern::parse(&rule.pattern).ok()?, if rule.immutable { Policy::OwnName(render_cache(rule)) } else { Policy::Always(render_cache(rule)) }))).collect(),
            limits: limits(&meta.limits),
            hashed: Some(meta.optimize.hashed_names.clone()),
            always,
            error_403: meta.routes.error_403.as_deref().map(page),
            closing: meta.access.as_ref().map(Closing::of),
        }
    }

    /// Whether the path is one that only a visitor with a preview link reaches: each of its [`spellings`] that is refused is refused by
    /// `preview_only`.
    #[must_use]
    pub fn preview_only(&self, path: &str) -> bool {
        if self.preview_only.is_empty() {
            return false;
        }
        let folder = as_folder(path);
        let mut refused = names_index(&self.deny, &folder);
        if refused && !names_index(&self.preview_only, &folder) {
            return false;
        }
        for one in spellings(path, &folder).filter(|one| names(&self.deny, one)) {
            // `/private/step.php/` is `/private/step.php`: the slash alone makes no other page of it.
            if !names(&self.preview_only, one) && !names(&self.preview_only, one.trim_end_matches('/')) {
                return false;
            }
            refused = true;
        }
        refused
    }

    /// Whether the path is one that the version refuses to give, in any of its [`spellings`].
    #[must_use]
    pub fn denies(&self, path: &str) -> bool {
        if self.deny.is_empty() {
            return false;
        }
        let folder = as_folder(path);
        spellings(path, &folder).any(|one| names(&self.deny, one)) || names_index(&self.deny, &folder)
    }

    /// The address and the status of the first redirect that matches, with the star and the `:name`s filled in.
    #[must_use]
    pub fn redirect(&self, path: &str, query: Option<&str>) -> Option<(String, u16)> {
        self.redirects.iter().find_map(|rule| {
            let captures = rule.from.matches(path)?;
            let mut to = target(&rule.to, &captures);
            if let (Some(query), false) = (query, to.contains('?')) {
                to.push('?');
                to.push_str(query);
            }
            Some((to, rule.status))
        })
    }

    /// The paths that a request for `path` may be answered with, in the order of the rules: the rules that apply at once when
    /// `missing` is false, the rules that apply only when no file is there when it is true.
    pub fn rewrites<'a>(&'a self, path: &'a str, missing: bool) -> impl Iterator<Item = String> + 'a {
        self.rewrites.iter().filter(move |rule| rule.only_if_missing == missing).filter_map(move |rule| {
            let captures = rule.from.matches(path)?;
            Some(expand(&rule.to, &captures))
        })
    }

    /// Whether any rule applies before a file is looked for: a request that has none goes straight to the table of files.
    #[must_use]
    pub fn has_first_rules(&self) -> bool {
        !self.deny.is_empty() || !self.redirects.is_empty() || self.rewrites.iter().any(|rule| !rule.only_if_missing)
    }

    /// The limits that count a request for `path` (decoded), all of them and not only the first.
    #[must_use]
    pub fn limits(&self, at: At, method: &str, path: &str) -> Vec<&Limit> {
        self.limits.iter().filter(|limit| limit.is_for(at, method) && limit.holds(path)).collect()
    }

    /// The limits that count `call`. The app may read its path and the method in the query, so a limit about what is sent holds for a path there too: else
    /// passwords would be tried at `/?q=user/login` as often as somebody likes. A value that only looks like the path is counted as well, which costs nobody
    /// anything.
    #[must_use]
    pub fn limits_of(&self, at: At, call: &Call<'_>) -> Vec<&Limit> {
        let mut found: Vec<&Limit> = self.limits.iter().filter(|limit| limit.at == at).collect();
        if found.is_empty() {
            return found;
        }
        let query = call.query.unwrap_or("");
        let said = methods_in(query);
        let methods: Vec<&str> = [call.method].into_iter().chain(call.instead).chain(said.iter().map(String::as_str)).collect();
        found.retain(|limit| methods.iter().any(|method| limit.is_for(at, method)));
        let inside = if found.iter().any(|limit| limit.is_of_what_is_sent()) { paths_in(query) } else { InQuery::Paths(Vec::new()) };
        let is_inside = |limit: &Limit| match &inside {
            InQuery::Paths(paths) => paths.iter().any(|path| limit.holds(path)),
            InQuery::Hidden => true,
        };
        found.retain(|limit| limit.holds(call.path) || (limit.is_of_what_is_sent() && is_inside(limit)));
        found
    }

    /// Whether a request that the memory could answer has to be counted first. `sent` is the path as it came; one that cannot be read is left to
    /// the slow way.
    #[must_use]
    pub fn is_counted(&self, method: &str, sent: &str) -> bool {
        self.has_door_limits() && self.limits.iter().any(|limit| limit.is_for(At::Door, method)) && decode_path(sent).map_or(true, |path| !self.limits(At::Door, method, &path).is_empty())
    }

    #[must_use]
    pub fn has_limits(&self) -> bool {
        !self.limits.is_empty()
    }

    /// Whether any limit counts more than what goes to the app.
    #[must_use]
    pub fn has_door_limits(&self) -> bool {
        self.limits.iter().any(|limit| limit.at == At::Door)
    }

    /// The headers of the answer for `file` (its path in the version, without `/`) when the request was for `request_path`:
    /// the cache rule that matches first, else the immutable policy for a name that carries its hash, else `no-cache`; then the
    /// header rules that match, in order, a later one replacing an earlier one of the same name; then the headers of the
    /// version. A header rule that names `Cache-Control` replaces the cache rule.
    ///
    /// `immutable` is for a file that is asked for by its own name. A page is never sent with it, and neither is what a rewrite puts in the place
    /// of a missing file: the page of an app at the address of a script would stay there for a year. Only a header rule can say so.
    ///
    /// The framework and the runtime have their hash in their address: they are kept for good, whatever the site says about its own files. The
    /// Content-Security-Policy of the site is one for its pages; on the script of a worker it would be the policy of the worker, and forbid WebAssembly.
    #[must_use]
    pub fn dress(&self, request_path: &str, file: &str) -> Dress {
        let own_name = request_path.strip_prefix('/') == Some(file) && !is_page(file);
        let mut cache_control = self.caches.iter().find(|(pattern, _)| pattern.matches(request_path).is_some()).map(|(_, policy)| match policy {
            Policy::Always(text) => text.clone(),
            Policy::OwnName(text) if own_name => text.clone(),
            Policy::OwnName(_) => REVALIDATE.to_string(),
        });
        let mut extra: Vec<(String, String)> = Vec::new();
        let own = crate::webclient::is_file(request_path);
        for (pattern, set) in &self.headers {
            if pattern.matches(request_path).is_none() {
                continue;
            }
            for (name, value) in set {
                if name.eq_ignore_ascii_case("cache-control") {
                    cache_control = Some(value.clone());
                } else if own_name && own && name.to_ascii_lowercase().starts_with("content-security-policy") {
                    continue;
                } else if let Some(at) = extra.iter().position(|(known, _)| known.eq_ignore_ascii_case(name)) {
                    extra[at] = (name.clone(), value.clone());
                } else {
                    extra.push((name.clone(), value.clone()));
                }
            }
        }
        for (name, value) in &self.always {
            if !extra.iter().any(|(known, _)| known.eq_ignore_ascii_case(name)) {
                extra.push((name.clone(), value.clone()));
            }
        }
        if own_name && (own || is_framework(request_path)) {
            return Dress { cache_control: IMMUTABLE.to_string(), extra };
        }
        let cache_control = cache_control.unwrap_or_else(|| if own_name && self.hashed.as_ref().is_some_and(|rule| keep(&format!("/{file}"), rule).for_a_year()) { IMMUTABLE.to_string() } else { REVALIDATE.to_string() });
        Dress { cache_control, extra }
    }

    /// Whether the name at `path` may hold a hash, by the list of the site or by its look ([`may_hold_hash`]).
    #[must_use]
    pub fn names_content(&self, path: &str) -> bool {
        may_hold_hash(path, self.hashed.as_ref().unwrap_or(&Hashed::Detect))
    }

    /// The headers that every answer of the version carries, also an answer that is no file (a redirect, a missing page).
    #[must_use]
    pub fn always(&self) -> &[(String, String)] {
        &self.always
    }
}

/// The address a redirect goes to. The text that came from the request is written as `%XX` where it must be, and a start of
/// `//` or `/\` (which a browser takes for another host) is made one `/`.
fn target(to: &str, captures: &Captures) -> String {
    let safe = Captures { star: captures.star.as_deref().map(encode_path), params: captures.params.iter().map(|(name, value)| (name.clone(), encode_path(value))).collect() };
    let text = expand(to, &safe);
    if let Some(rest) = text.strip_prefix('/') {
        let rest = rest.trim_start_matches(['/', '\\']);
        return format!("/{rest}");
    }
    text
}

#[cfg(test)]
#[path = "edge_test.rs"]
mod tests;
