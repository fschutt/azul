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
    sitemeta_web::is_framework,
};

use crate::http::encode_path;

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

/// What a version says about how it is answered.
#[derive(Clone, Debug, Default)]
pub struct Rules {
    deny: Vec<Pattern>,
    preview_only: Vec<Pattern>,
    redirects: Vec<Redirecting>,
    rewrites: Vec<Rewriting>,
    headers: Vec<(Pattern, Vec<(String, String)>)>,
    caches: Vec<(Pattern, Policy)>,
    hashed: Option<Hashed>,
    always: Vec<(String, String)>,
    /// The page of a denied path, without its leading `/`.
    pub error_403: Option<String>,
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
            hashed: Some(meta.optimize.hashed_names.clone()),
            always,
            error_403: meta.routes.error_403.as_deref().map(page),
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
