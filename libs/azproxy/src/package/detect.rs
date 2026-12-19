//! What a repository is (DESIGN 2.2): the detector chain, first match wins, and the facts that every PHP site is checked for.
//!
//! The chain: already packaged (`sdt.toml`), WordPress, Laravel, Symfony, another composer app, raw PHP, static files, a JS
//! project. A detector says where the app is (`app_root`), the folder the web server served (`docroot`), and the router of the
//! PHP built-in server when the framework has one (Laravel's `server.php`).
//!
//! The facts of PHP code: short open tags, functions that PHP 8 removed or deprecated, the extensions the code calls (and whether
//! the PHP of the app runner has them), includes of files that are not there, the composer platform, and what only a server can do
//! (mail, uploads, outbound HTTP, payments).

use serde_json::Value as Json;

use super::{
    phpscan::{self, Base},
    walk::{self, Tree},
};

/// The kind of a site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Framework {
    Packaged,
    WordPress,
    Laravel { version: Option<String> },
    Symfony,
    ComposerApp,
    RawPhp,
    Static,
    Js { tool: &'static str },
    Unknown,
}

impl Framework {
    #[must_use]
    pub fn name(&self) -> String {
        match self {
            Framework::Packaged => "a folder with sdt.toml".to_string(),
            Framework::WordPress => "WordPress".to_string(),
            Framework::Laravel { version: Some(version) } => format!("Laravel {version}"),
            Framework::Laravel { version: None } => "Laravel".to_string(),
            Framework::Symfony => "Symfony".to_string(),
            Framework::ComposerApp => "a composer app".to_string(),
            Framework::RawPhp => "PHP files without a framework".to_string(),
            Framework::Static => "static files".to_string(),
            Framework::Js { tool } => format!("a JavaScript project ({tool})"),
            Framework::Unknown => "nothing that azproxy knows".to_string(),
        }
    }

    #[must_use]
    pub fn is_php(&self) -> bool {
        matches!(self, Framework::WordPress | Framework::Laravel { .. } | Framework::Symfony | Framework::ComposerApp | Framework::RawPhp)
    }
}

/// One fact, for the report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fact {
    pub code: &'static str,
    pub text: String,
}

/// One refusal: the code, the sentence, and the way out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub code: &'static str,
    pub text: String,
    pub fix: String,
}

/// What the detector found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Detection {
    pub framework: Framework,
    /// The folder of the app in the repository (`` or `website`), without a slash at the end.
    pub app_root: String,
    /// The folder the web server served, inside the app (`` or `public`).
    pub docroot: String,
    /// The router script of the framework, from the app root (`server.php`).
    pub router: Option<String>,
    /// The PHP files of the app (outside `vendor/`), from the app root.
    pub php_files: Vec<String>,
    /// The short open tags: how many, and the first places.
    pub short_tags: (usize, Vec<String>),
    /// The extensions the code calls.
    pub extensions: Vec<&'static str>,
    pub facts: Vec<Fact>,
    pub refusals: Vec<Refusal>,
    /// A missing include target and the places that include it.
    pub missing_includes: Vec<(String, Vec<String>)>,
}

/// The extensions that the PHP of the app runner (php 8.3.2102 of the tools store) has besides the core ones.
pub static RUNNER_EXTENSIONS: [&str; 11] = ["mysqli", "pdo_mysql", "pdo_sqlite", "pdo_pgsql", "gd", "intl", "mbstring", "zip", "xml", "json", "ctype"];

/// Functions that PHP 8 removed, and what replaces them.
static REMOVED: [(&str, &str); 14] = [
    ("each", "foreach"),
    ("create_function", "a closure: function () { ... }"),
    ("ereg", "preg_match"),
    ("eregi", "preg_match with /i"),
    ("ereg_replace", "preg_replace"),
    ("eregi_replace", "preg_replace with /i"),
    ("split", "explode or preg_split"),
    ("spliti", "preg_split with /i"),
    ("money_format", "NumberFormatter"),
    ("get_magic_quotes_gpc", "nothing (it was always false)"),
    ("get_magic_quotes_runtime", "nothing (it was always false)"),
    ("mysql_connect", "mysqli or PDO"),
    ("mysql_query", "mysqli or PDO"),
    ("mysql_fetch_assoc", "mysqli or PDO"),
];
/// Functions that PHP 8.2 or later deprecated: they still run.
static DEPRECATED: [&str; 4] = ["utf8_encode", "utf8_decode", "strftime", "gmstrftime"];

/// A function or class name (or a prefix of names, when the third field is set), and the extension it needs.
static EXTENSION_OF: [(&str, &str, bool); 23] = [
    ("mysqli_", "mysqli", true),
    ("mysqli", "mysqli", false),
    ("pdo", "pdo", false),
    ("imagecreate", "gd", true),
    ("imagepng", "gd", false),
    ("imagejpeg", "gd", false),
    ("getimagesize", "gd", false),
    ("mb_", "mbstring", true),
    ("intldateformatter", "intl", false),
    ("numberformatter", "intl", false),
    ("collator", "intl", false),
    ("curl_", "curl", true),
    ("simplexml_", "xml", true),
    ("domdocument", "xml", false),
    ("ziparchive", "zip", false),
    ("openssl_", "openssl", true),
    ("sodium_", "sodium", true),
    ("bcadd", "bcmath", false),
    ("bcmul", "bcmath", false),
    ("gmp_", "gmp", true),
    ("iconv", "iconv", false),
    ("imap_", "imap", true),
    ("soapclient", "soap", false),
];

fn json_of(tree: &Tree, path: &str) -> Option<Json> {
    serde_json::from_slice(&tree.read(path)?).ok()
}

fn requires(composer: &Json, package: &str) -> bool {
    ["require", "require-dev"].iter().any(|key| composer.get(key).and_then(|table| table.get(package)).is_some())
}

/// The folder (from the root) of the shallowest file named `name`, outside `vendor/` and `node_modules/`, at most two folders deep.
fn shallowest(tree: &Tree, name: &str) -> Option<String> {
    tree.files
        .iter()
        .filter(|file| file.path.rsplit('/').next() == Some(name) && file.path.matches('/').count() <= 2 && !file.path.contains("vendor/") && !file.path.contains("node_modules/"))
        .map(|file| walk::parent(&file.path).to_string())
        .min_by_key(|dir| (dir.matches('/').count(), dir.len()))
}

fn under(dir: &str, path: &str) -> String {
    if dir.is_empty() {
        path.to_string()
    } else {
        format!("{dir}/{path}")
    }
}

/// A version `8.3.0` as numbers.
fn version_of(text: &str) -> Option<(u64, u64, u64)> {
    let text = text.trim().trim_start_matches('v');
    let text = text.split(['-', '@']).next()?;
    let mut parts = text.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().map_or(Some(0), |part| if part == "*" || part == "x" { Some(0) } else { part.parse().ok() })?;
    let patch = parts.next().map_or(Some(0), |part| if part == "*" || part == "x" { Some(0) } else { part.parse().ok() })?;
    Some((major, minor, patch))
}

/// Whether a composer constraint (`^5.6|^7.0`, `>=5.5.9`, `~7.1.0`, `7.2.*`) allows `version`. `None` when it is not understood.
#[must_use]
pub fn constraint_allows(constraint: &str, version: (u64, u64, u64)) -> Option<bool> {
    let mut any = false;
    for alternative in constraint.split("||").flat_map(|part| part.split('|')) {
        let alternative = alternative.trim();
        if alternative.is_empty() {
            continue;
        }
        let mut all = true;
        for term in alternative.split([',', ' ']).map(str::trim).filter(|term| !term.is_empty()) {
            all &= term_allows(term, version)?;
        }
        any |= all;
    }
    Some(any)
}

fn term_allows(term: &str, version: (u64, u64, u64)) -> Option<bool> {
    if term == "*" {
        return Some(true);
    }
    for op in [">=", "<=", "!=", "==", ">", "<", "="] {
        if let Some(rest) = term.strip_prefix(op) {
            let bound = version_of(rest)?;
            return Some(match op {
                ">=" => version >= bound,
                "<=" => version <= bound,
                ">" => version > bound,
                "<" => version < bound,
                "!=" => version != bound,
                _ => version == bound,
            });
        }
    }
    let dots = term.trim_start_matches(['^', '~']).matches('.').count();
    if let Some(rest) = term.strip_prefix('^') {
        let low = version_of(rest)?;
        let high = if low.0 > 0 { (low.0 + 1, 0, 0) } else { (0, low.1 + 1, 0) };
        return Some(version >= low && version < high);
    }
    if let Some(rest) = term.strip_prefix('~') {
        let low = version_of(rest)?;
        let high = if dots >= 2 { (low.0, low.1 + 1, 0) } else { (low.0 + 1, 0, 0) };
        return Some(version >= low && version < high);
    }
    if term.ends_with(".*") || term.ends_with(".x") {
        let low = version_of(term)?;
        let high = if dots >= 2 { (low.0, low.1 + 1, 0) } else { (low.0 + 1, 0, 0) };
        return Some(version >= low && version < high);
    }
    Some(version == version_of(term)?)
}

/// The PHP version of the app runner, for the platform check.
pub const RUNNER_PHP: (u64, u64, u64) = (8, 3, 0);

/// Runs the detector chain on the files of a repository; `overlay` lists the files that `--overlay` lays over it (from the root).
#[must_use]
pub fn detect(tree: &Tree, overlay: &[String]) -> Detection {
    let mut found = Detection {
        framework: Framework::Unknown,
        app_root: String::new(),
        docroot: String::new(),
        router: None,
        php_files: Vec::new(),
        short_tags: (0, Vec::new()),
        extensions: Vec::new(),
        facts: Vec::new(),
        refusals: Vec::new(),
        missing_includes: Vec::new(),
    };
    if tree.has("sdt.toml") {
        found.framework = Framework::Packaged;
        return found;
    }
    if let Some(dir) = shallowest(tree, "wp-config-sample.php").filter(|dir| tree.has(&under(dir, "wp-includes/version.php"))) {
        found.framework = Framework::WordPress;
        found.app_root = dir;
    } else if let Some(dir) = shallowest(tree, "artisan").filter(|dir| json_of(tree, &under(dir, "composer.json")).is_some_and(|composer| requires(&composer, "laravel/framework"))) {
        let version = json_of(tree, &under(&dir, "composer.lock")).and_then(|lock| package_version(&lock, "laravel/framework"));
        found.framework = Framework::Laravel { version };
        found.docroot = "public".to_string();
        found.router = tree.has(&under(&dir, "server.php")).then(|| "server.php".to_string());
        found.app_root = dir;
    } else if let Some(dir) = shallowest(tree, "console").filter(|dir| dir.ends_with("bin")).map(|dir| walk::parent(&dir).to_string()).filter(|dir| json_of(tree, &under(dir, "composer.json")).is_some_and(|composer| requires(&composer, "symfony/framework-bundle"))) {
        found.framework = Framework::Symfony;
        found.docroot = "public".to_string();
        found.app_root = dir;
    } else if let Some(dir) = shallowest(tree, "composer.json").filter(|dir| tree.has(&under(dir, "public/index.php")) || tree.has(&under(dir, "index.php"))) {
        found.docroot = if tree.has(&under(&dir, "public/index.php")) { "public".to_string() } else { String::new() };
        found.framework = Framework::ComposerApp;
        found.app_root = dir;
    } else if tree.ending(".php", &["vendor/"]).next().is_some() {
        found.framework = Framework::RawPhp;
        found.app_root = shallowest(tree, "index.php").unwrap_or_default();
    } else if let Some(dir) = shallowest(tree, "package.json") {
        let tool = json_of(tree, &under(&dir, "package.json")).map_or("npm", |package| {
            ["astro", "next", "@sveltejs/kit", "gatsby", "@remix-run/react", "@angular/core", "vite"]
                .into_iter()
                .find(|name| ["dependencies", "devDependencies"].iter().any(|key| package.get(key).and_then(|table| table.get(name)).is_some()))
                .unwrap_or("npm")
        });
        found.framework = Framework::Js { tool };
        found.app_root = dir;
    } else if tree.files.iter().any(|file| file.path.ends_with(".html")) {
        found.framework = Framework::Static;
        found.app_root = shallowest(tree, "index.html").unwrap_or_default();
    }
    if found.framework.is_php() {
        php_facts(tree, overlay, &mut found);
        composer_facts(tree, &mut found);
    }
    found
}

/// The version of a package in `composer.lock`.
fn package_version(lock: &Json, name: &str) -> Option<String> {
    lock.get("packages")?.as_array()?.iter().find(|package| package.get("name").and_then(Json::as_str) == Some(name))?.get("version")?.as_str().map(|version| version.trim_start_matches('v').to_string())
}

fn composer_facts(tree: &Tree, found: &mut Detection) {
    let app = found.app_root.clone();
    let Some(composer) = json_of(tree, &under(&app, "composer.json")) else { return };
    if !tree.has_dir(&under(&app, "vendor")) {
        found.refusals.push(Refusal {
            code: "pkg-no-vendor",
            text: format!("{} has no vendor folder: the packages of composer.json are not installed", if app.is_empty() { "the repository".to_string() } else { app.clone() }),
            fix: "run composer install --no-dev in the folder before you package (P2 runs it in the WASM engine: azproxy package --build)".to_string(),
        });
    }
    let mut blocked: Vec<String> = Vec::new();
    if let Some(constraint) = composer.get("require").and_then(|table| table.get("php")).and_then(Json::as_str) {
        if constraint_allows(constraint, RUNNER_PHP) == Some(false) {
            blocked.push(format!("composer.json (php {constraint})"));
        }
    }
    if let Some(packages) = json_of(tree, &under(&app, "composer.lock")).and_then(|lock| lock.get("packages").and_then(Json::as_array).cloned()) {
        for package in &packages {
            let Some(constraint) = package.get("require").and_then(|table| table.get("php")).and_then(Json::as_str) else { continue };
            if constraint_allows(constraint, RUNNER_PHP) == Some(false) {
                let name = package.get("name").and_then(Json::as_str).unwrap_or("?");
                let version = package.get("version").and_then(Json::as_str).unwrap_or("?");
                blocked.push(format!("{name} {version} (php {constraint})"));
            }
        }
    }
    if !blocked.is_empty() {
        found.refusals.push(Refusal {
            code: "pkg-composer-platform",
            text: format!("{} of the locked packages do not allow PHP 8.3: {}", blocked.len(), blocked.join(", ")),
            fix: "update the packages (composer update with PHP 8.3), or package with --ignore-platform (P2: the packages run as they are, at your risk)".to_string(),
        });
    }
}

fn php_facts(tree: &Tree, overlay: &[String], found: &mut Detection) {
    let app = found.app_root.clone();
    let prefix = if app.is_empty() { String::new() } else { format!("{app}/") };
    let vendor = format!("{prefix}vendor/");
    let mut extensions: Vec<&'static str> = Vec::new();
    let mut removed: Vec<(String, String)> = Vec::new();
    let mut deprecated: Vec<(String, String)> = Vec::new();
    let mut server: Vec<(&'static str, String)> = Vec::new();
    let mut missing: Vec<(String, Vec<String>)> = Vec::new();
    let exists = |path: &str| tree.has(path) || overlay.iter().any(|laid| laid == path);
    for file in tree.files.iter().filter(|file| file.path.starts_with(&prefix) && file.path.ends_with(".php") && !file.path.starts_with(&vendor)) {
        let Some(bytes) = tree.read(&file.path) else { continue };
        let relative = file.path[prefix.len()..].to_string();
        found.php_files.push(relative);
        let lexed = phpscan::lex(&bytes, true);
        found.short_tags.0 += lexed.short_tags.len();
        for line in &lexed.short_tags {
            if found.short_tags.1.len() < 5 {
                found.short_tags.1.push(format!("{}:{line}", file.path));
            }
        }
        let (functions, classes) = phpscan::called(&lexed);
        let place = |line: usize| format!("{}:{line}", file.path);
        let names = functions.iter().map(|(name, line)| (name.to_ascii_lowercase(), *line)).chain(classes.iter().map(|(name, line)| (name.to_ascii_lowercase(), *line)));
        for (name, line) in names {
            if let Some((_, instead)) = REMOVED.iter().find(|(gone, _)| *gone == name) {
                removed.push((format!("{name}() at {}", place(line)), (*instead).to_string()));
            } else if name.starts_with("mysql_") {
                removed.push((format!("{name}() at {}", place(line)), "mysqli or PDO".to_string()));
            }
            if DEPRECATED.contains(&name.as_str()) {
                deprecated.push((format!("{name}() at {}", place(line)), String::new()));
            }
            if let Some((_, extension, _)) = EXTENSION_OF.iter().find(|(key, _, prefix)| if *prefix { name.starts_with(key) } else { name == *key }) {
                if !extensions.contains(extension) {
                    extensions.push(*extension);
                }
            }
            let need = match name.as_str() {
                "mail" | "mb_send_mail" => Some("sends mail"),
                "move_uploaded_file" => Some("takes uploads"),
                _ if name.starts_with("curl_") || name == "fsockopen" || name == "stream_socket_client" => Some("calls other servers"),
                _ if name.starts_with("stripe") => Some("takes payments"),
                _ => None,
            };
            if let Some(need) = need {
                if !server.iter().any(|(known, _)| *known == need) {
                    server.push((need, place(line)));
                }
            }
        }
        for include in phpscan::includes(&bytes, &lexed) {
            let target = include.target.trim_start_matches("./");
            let file_dir = walk::parent(&file.path);
            let candidates: Vec<Option<String>> = match include.base {
                Base::File => vec![walk::join(file_dir, target.trim_start_matches('/'))],
                Base::Root => vec![walk::join(&under(&app, &found.docroot), target.trim_start_matches('/'))],
                Base::Search => vec![walk::join(file_dir, target), walk::join(&app, target), walk::join(&under(&app, &found.docroot), target)],
            };
            if target.starts_with('/') && include.base == Base::Search || candidates.iter().flatten().any(|path| exists(path.as_str())) {
                continue;
            }
            let shown = candidates.into_iter().flatten().next().unwrap_or_else(|| target.to_string());
            let at = format!("{}:{}", file.path, include.line);
            match missing.iter_mut().find(|(known, _)| *known == shown) {
                Some((_, places)) => places.push(at),
                None => missing.push((shown, vec![at])),
            }
        }
    }
    if found.short_tags.0 > 0 {
        found.facts.push(Fact { code: "php-short-tags", text: format!("{} short open tags (<? without php), first at {}: the settings file turns short_open_tag on", found.short_tags.0, found.short_tags.1.join(", ")) });
    }
    for (what, instead) in &removed {
        found.facts.push(Fact { code: "php-removed", text: format!("{what}: removed in PHP 8; use {instead}") });
    }
    if !deprecated.is_empty() {
        let shown: Vec<&str> = deprecated.iter().take(5).map(|(what, _)| what.as_str()).collect();
        found.facts.push(Fact { code: "php-deprecated", text: format!("{} calls of functions deprecated in PHP 8.2 (they still run): {}", deprecated.len(), shown.join(", ")) });
    }
    for extension in &extensions {
        let known = RUNNER_EXTENSIONS.contains(extension) || *extension == "pdo";
        found.facts.push(Fact { code: "php-extension", text: format!("uses {extension}{}", if known { "" } else { ": not in the PHP of the app runner; check it on the test mesh" }) });
    }
    for (need, place) in &server {
        found.facts.push(Fact { code: "php-server-need", text: format!("{need} (first at {place}): in the browser mode this is a trusted function on the server") });
    }
    for (target, places) in &missing {
        let shown: Vec<&str> = places.iter().take(3).map(String::as_str).collect();
        found.refusals.push(Refusal {
            code: "pkg-missing-include",
            text: format!("{target} is included by {} files ({}{}) and is not in the repository", places.len(), shown.join(", "), if places.len() > 3 { ", ..." } else { "" }),
            fix: format!("give it with --overlay DIR (DIR/{target}); a file with passwords reads them with getenv() from the secret store"),
        });
    }
    found.extensions = extensions;
    found.missing_includes = missing;
}

#[cfg(test)]
#[path = "detect_test.rs"]
mod tests;
