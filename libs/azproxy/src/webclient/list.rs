//! The list of a version for the browser: every file that it may keep, with the SHA-256 of its bytes and its size, what it loads before a version
//! counts as whole, where pages run, and the headers that go with a page. It is made of the signed text of the version and of nothing
//! else, so every proxy of a network makes the same list and names the version the same.
//!
//! ```json
//! { "azl": 1, "kind": "app",
//!   "files": { "/app.js": ["<64 hex digits>", 1234, "text/javascript"], "/az/fw/engine-0a1b.wasm": ["...", 3100000, "application/wasm"] },
//!   "start": ["/az/fw/engine-0a1b.wasm", "/index.html"],
//!   "routes": [["/user/:id", "/index.html"]], "pages": [], "never": [], "headers": [["/*", { "Referrer-Policy": "same-origin" }]] }
//! ```
//!
//! A picture that the version has in other forms has them in `forms`, the smallest first, as the server gives them for the `Accept` of the browser:
//! `"forms": { "/photo.jpg": [["<64 hex digits>", 12345, "image/avif"]] }`.
//!
//! A file is in it only when a visitor gets exactly these bytes at its path: no script of the app, no path that is closed, nothing below a
//! redirect or a rewrite that takes it.

use std::collections::{BTreeMap, HashMap};

use azlin_sdt::{
    app::Load,
    pattern::Pattern,
    sitemeta::SiteMeta,
    sitemeta_web::{is_framework, PagePlans, Runs},
};
use serde_json::{json, Value};

use crate::site::{Route, Site};

/// The most files that a list names. What is not named comes from the server, as without a worker.
pub const MAX_FILES: usize = 4000;
/// A file of the site that is larger is not kept in the browser. The framework is, whatever its size.
pub const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// The files of the PHP runtime that a version needs, by their names below `/_azl/rt/HASH/`, and the archive of the site's code.
struct Php<'a> {
    host: &'a str,
    wasm: &'a str,
    glue: &'a str,
    pak: &'a str,
}

fn php_files<'a>(paths: impl Iterator<Item = &'a str> + Clone) -> Option<Php<'a>> {
    let named = |dir: &str, end: &str| paths.clone().find(|path| path.starts_with(dir) && path.ends_with(end));
    Some(Php { host: named("/_azl/rt/", "/host.js")?, wasm: named("/_azl/rt/", "/php.wasm")?, glue: named("/_azl/rt/", "/php.js")?, pak: named("/_azl/app/", ".pak")? })
}

/// A pattern of the older kind as one that the worker reads: a `:name` becomes a star at its place, so the rule takes more and never less. For
/// rules that send a page to the server that is the safe side.
fn widened(pattern: &str) -> String {
    pattern.find("/:").map_or_else(|| pattern.to_string(), |at| format!("{}/*", &pattern[..at]))
}

/// The text of the list; `None` for a site of which a browser keeps nothing: a site of files, a PHP site whose pages all run on the server, and one
/// whose package has no runtime.
#[must_use]
pub fn of(site: &Site) -> Option<String> {
    let meta = site.meta.as_deref()?;
    let web = &meta.web;
    let plans = PagePlans::new(web);
    let runs = web.php.as_ref().map(|php| php.runs);
    if !web.app && !web.php_in_browser() {
        return None;
    }
    let digests: HashMap<&str, &str> = meta.generated.as_ref()?.files.iter().filter_map(|(name, digest)| Some((name.strip_prefix("files")?, digest.strip_prefix("sha256-")?))).collect();
    let mut files: BTreeMap<String, Value> = BTreeMap::new();
    let mut forms: BTreeMap<String, Value> = BTreeMap::new();
    for file in site.files() {
        let path = format!("/{}", file.path);
        let framework = is_framework(&path);
        // The scripts that a page may ask for later lie under the name of the archive, which covers their bytes: a browser keeps them by that name.
        if path.starts_with("/_azl/app/") && !path.ends_with(".pak") {
            continue;
        }
        // The list of the statements is for the proxy.
        if crate::relay::route::is_own(&path) {
            continue;
        }
        if (file.size > MAX_FILE_BYTES && !framework && !crate::webclient::is_file(&path)) || (files.len() >= MAX_FILES && !framework) {
            continue;
        }
        let given = matches!(site.route(&path, None), Route::File { file: have, status: 200 } if have.path == file.path && site.gives(&path, have));
        if let Some(digest) = digests.get(path.as_str()).filter(|_| given) {
            let others: Vec<Value> = site.forms_of(file).filter_map(|form| Some(json!([digests.get(format!("/{}", form.path).as_str())?, form.size, form.content_type]))).collect();
            if !others.is_empty() {
                forms.insert(path.clone(), json!(others));
            }
            files.insert(path, json!([digest, file.size, file.content_type]));
        }
    }
    let php = if web.app { None } else { Some(php_files(files.keys().map(String::as_str))?) };
    let start = php.as_ref().map_or_else(|| start_of(meta, site, &files), |php| vec![php.wasm.to_string(), php.glue.to_string(), php.host.to_string(), php.pak.to_string()]);
    let pages: Vec<Value> = web.pages.iter().enumerate().map(|(at, page)| json!([page.pattern, plans.runs_of(at).word()])).collect();
    let mut routes: Vec<Value> = if web.app { meta.rewrites.iter().filter(|rule| files.contains_key(&rule.to) && !rule.from.starts_with('*')).map(|rule| json!([rule.from, rule.to])).collect() } else { Vec::new() };
    // The front page has no rewrite: it is the index of the folder.
    if let (true, Route::File { file, status: 200 }) = (web.app && !meta.rewrites.iter().any(|rule| rule.from == "/"), site.route("/", None)) {
        let index = format!("/{}", file.path);
        if files.contains_key(&index) {
            routes.insert(0, json!(["/", index]));
        }
    }
    // What only the server can judge: closed paths, redirects, and rewrites that the routes above do not carry.
    let mut never: Vec<String> = meta.routes.deny.iter().chain(&meta.routes.preview_only).map(|pattern| widened(pattern)).collect();
    never.extend(meta.redirects.iter().map(|rule| widened(&rule.from)));
    never.extend(meta.rewrites.iter().filter(|rule| !web.app || !files.contains_key(&rule.to) || rule.from.starts_with('*')).map(|rule| widened(&rule.from)));
    let mut headers: Vec<Value> = Vec::new();
    for rule in &meta.headers {
        if Pattern::parse(&rule.pattern).is_ok_and(|pattern| pattern.param_names().is_empty()) {
            let set: serde_json::Map<String, Value> = rule.set.iter().map(|(name, value)| (name.clone(), json!(value))).collect();
            headers.push(json!([rule.pattern, set]));
        } else {
            never.push(widened(&rule.pattern));
        }
    }
    never.sort();
    never.dedup();
    let mut list = json!({ "azl": 1, "kind": if web.app { "app" } else { "php" }, "files": files, "start": start, "pages": pages, "routes": routes, "never": never, "headers": headers });
    if !forms.is_empty() {
        list["forms"] = json!(forms);
    }
    if let Some(php) = php {
        list["php"] = json!({ "runs": runs.unwrap_or(Runs::Server).word(), "host": php.host, "wasm": php.wasm, "glue": php.glue, "pak": php.pak });
    }
    Some(list.to_string())
}

/// What a packed app needs before it is whole: its framework, the page that starts it, the pages of its routes, and the runtimes it loads at once.
fn start_of(meta: &SiteMeta, site: &Site, files: &BTreeMap<String, Value>) -> Vec<String> {
    let client = meta.client.as_ref();
    let wanted = |path: &str| {
        is_framework(path)
            || client.and_then(|client| client.app.as_ref()).is_some_and(|app| app.shell == path)
            || meta.rewrites.iter().any(|rule| rule.to == path)
            || client.is_some_and(|client| client.runtimes.iter().any(|runtime| runtime.src == path && runtime.load == Load::Eager))
            || matches!(site.route("/", None), Route::File { file, .. } if format!("/{}", file.path) == path)
    };
    files.keys().filter(|path| wanted(path)).cloned().collect()
}

#[cfg(test)]
#[path = "list_test.rs"]
mod tests;
