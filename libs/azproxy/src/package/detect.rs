//! What a repository is (DESIGN 2.2): the detector chain, first match wins, and the facts that every PHP site is checked for.
//!
//! The chain: already packaged (`azproxy.json`, or an older `sdt.toml`), WordPress, the frameworks that are known by their files (Drupal, Joomla, phpBB, see
//! `frameworks.rs`), Laravel, Symfony, another composer app, raw PHP, and what `recognise.rs` says of a site without PHP. A detector
//! says where the app is (`app_root`) and the folder the web server served (`docroot`).
//!
//! The facts of PHP code: short open tags, functions that PHP 8 removed or deprecated, the extensions the code calls (and whether
//! the PHP of the app runner has them), includes of files that are not there, the composer platform, and what only a server can do
//! (mail, uploads, outbound HTTP, payments).

use serde_json::Value as Json;

use super::{
    frameworks,
    phpscan::{self, Base},
    recognise::{recognise, Recognised, Why},
    walk::{self, under, Tree},
};

/// The kind of a site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Framework {
    Packaged,
    WordPress,
    Laravel { version: Option<String> },
    Symfony,
    /// `old`: version 5 to 7, whose code is `.inc`, `.module` and `.tpl.php` files.
    Drupal { version: Option<String>, old: bool },
    Joomla { version: Option<String> },
    PhpBb { version: Option<String> },
    ComposerApp,
    RawPhp,
    /// No PHP site: which tool makes its pages, or why that is not known.
    Web(Recognised),
}

impl Framework {
    #[must_use]
    pub fn name(&self) -> String {
        let with = |name: &str, version: &Option<String>| version.as_ref().map_or_else(|| name.to_string(), |version| format!("{name} {version}"));
        match self {
            Framework::Packaged => "a folder with azproxy.json".to_string(),
            Framework::WordPress => "WordPress".to_string(),
            Framework::Laravel { version } => with("Laravel", version),
            Framework::Symfony => "Symfony".to_string(),
            Framework::Drupal { version, .. } => with("Drupal", version),
            Framework::Joomla { version } => with("Joomla", version),
            Framework::PhpBb { version } => with("phpBB", version),
            Framework::ComposerApp => "a composer app".to_string(),
            Framework::RawPhp => "PHP files without a framework".to_string(),
            Framework::Web(found) => found.text(),
        }
    }

    #[must_use]
    pub fn is_php(&self) -> bool {
        !matches!(self, Framework::Packaged | Framework::Web(_))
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
    /// The PHP files of the app (outside `vendor/`), from the app root.
    pub php_files: Vec<String>,
    /// The short open tags: how many, and the first places.
    pub short_tags: (usize, Vec<String>),
    /// The extensions the code calls.
    pub extensions: Vec<&'static str>,
    pub facts: Vec<Fact>,
    pub refusals: Vec<Refusal>,
    /// A CMS in a folder of a larger site: the folder and the framework. The site around it is what is packaged.
    pub inner: Option<(String, Framework)>,
    /// A missing include target and the places that include it.
    pub missing_includes: Vec<(String, Vec<String>)>,
}

/// The extensions that the PHP of the app runner (php 8.3.38 of the tools store) has besides the core ones, as it lists them.
pub static RUNNER_EXTENSIONS: [&str; 25] = [
    "mysqli", "pdo", "pdo_mysql", "pdo_sqlite", "pdo_pgsql", "pgsql", "sqlite3", "gd", "imagick", "exif", "intl", "mbstring", "iconv", "zip", "zlib", "xml", "json", "ctype", "curl", "ftp", "openssl", "sodium", "bcmath",
    "fileinfo",
    "soap",
];

/// Whether the PHP in `bytes` opens a database: it calls `mysqli`, `PDO`, `mysql_*` or `pg_*`, or names the password that the site gets for it.
#[must_use]
pub fn opens_a_database(bytes: &[u8], lexed: &phpscan::Lexed) -> bool {
    let (functions, classes) = phpscan::called(lexed);
    let is_one = |name: &str| ["mysqli", "mysql_", "pdo", "pg_"].iter().any(|start| name.to_ascii_lowercase().starts_with(start));
    functions.iter().chain(&classes).any(|(name, _)| is_one(name)) || bytes.windows(PASSWORD_NAME.len()).any(|part| part == PASSWORD_NAME.as_bytes())
}

/// The secret with the password of the database.
pub const PASSWORD_NAME: &str = "DB_PASSWORD";

/// Whether `composer.json` of the app asks for a package or an extension that opens a database: its own code may say nothing of it.
#[must_use]
pub fn requires_a_database(tree: &Tree, app_root: &str) -> bool {
    static PARTS: [&str; 10] = ["database", "dbal", "/orm", "doctrine-", "pdo", "mysql", "medoo", "redbean", "idiorm", "propel"];
    let Some(composer) = json_of(tree, &under(app_root, "composer.json")) else { return false };
    composer.get("require").and_then(Json::as_object).is_some_and(|table| table.keys().any(|name| PARTS.iter().any(|part| name.to_ascii_lowercase().contains(part))))
}

/// Whether a file is PHP by its name: `.php` and the endings that old sites and Drupal give to included code.
#[must_use]
pub fn is_php_path(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').is_some_and(|(_, ending)| PHP_ENDINGS.iter().any(|known| ending.eq_ignore_ascii_case(known)))
}

/// Whether a file is code to read and to change: not an archive (`.phar`, signed as it is) and not one that shows its source (`.phps`).
#[must_use]
pub fn is_php_code(path: &str) -> bool {
    is_php_path(path) && !path.rsplit_once('.').is_some_and(|(_, ending)| ["phar", "phps"].iter().any(|known| ending.eq_ignore_ascii_case(known)))
}

static PHP_ENDINGS: [&str; 17] = ["php", "php3", "php4", "php5", "php6", "php7", "php8", "phtml", "pht", "phar", "phps", "inc", "module", "install", "theme", "profile", "engine"];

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

/// Whether the site asks for PHP 8 or later, by its framework or its `composer.json`: such code has nothing of PHP 4 to 7 in it.
#[must_use]
pub fn is_for_php_8(tree: &Tree, found: &Detection) -> bool {
    let from = |version: &Option<String>, major: u64| version.as_deref().and_then(version_of).is_some_and(|version| version.0 >= major);
    match &found.framework {
        Framework::Drupal { version, old: false } if from(version, 10) => return true,
        Framework::Joomla { version } if from(version, 5) => return true,
        _ => {}
    }
    json_of(tree, &under(&found.app_root, "composer.json"))
        .and_then(|composer| composer.get("require")?.get("php")?.as_str().and_then(|constraint| constraint_allows(constraint, (7, 4, 99))))
        .is_some_and(|allows| !allows)
}

/// The PHP version of the app runner, for the platform check.
pub const RUNNER_PHP: (u64, u64, u64) = (8, 3, 0);

/// Runs the detector chain on the files of a repository and reads its PHP code for the facts; `overlay` lists the files that `--overlay` lays
/// over it (from the root).
#[must_use]
pub fn detect(tree: &Tree, overlay: &[String]) -> Detection {
    let mut found = kind(tree);
    if found.framework.is_php() {
        php_facts(tree, overlay, &mut found);
        composer_facts(tree, &mut found);
    }
    found
}

/// Runs the detector chain alone: what the site is and where it lies. No PHP file is read.
#[must_use]
pub fn kind(tree: &Tree) -> Detection {
    let mut found = Detection {
        framework: Framework::Web(Recognised::None(Why::NoSign)),
        app_root: String::new(),
        docroot: String::new(),
        php_files: Vec::new(),
        short_tags: (0, Vec::new()),
        extensions: Vec::new(),
        facts: Vec::new(),
        refusals: Vec::new(),
        inner: None,
        missing_includes: Vec::new(),
    };
    if tree.has(azlin_sdt::sitefile::FILE) || tree.has(azlin_sdt::sitefile::OLD_FILE) {
        found.framework = Framework::Packaged;
        return found;
    }
    let wordpress = || shallowest(tree, "wp-config-sample.php").or_else(|| shallowest(tree, "wp-load.php")).filter(|dir| tree.has(&under(dir, "wp-includes/version.php"))).map(|dir| (Framework::WordPress, dir, String::new()));
    // A framework in `blog/` below the pages of a site is a part of that site, not the site.
    let mut cms = wordpress().or_else(|| frameworks::by_marks(tree));
    let mut above: Option<String> = None;
    if let Some((framework, dir, docroot)) = cms.take_if(|(_, dir, docroot)| {
        above = site_above(tree, &under(dir, docroot));
        above.is_some()
    }) {
        let dir = under(&dir, &docroot).trim_end_matches('/').to_string();
        found.facts.push(Fact { code: "php-inner-framework", text: format!("{} is in {dir}/, below the pages of another site: the whole site is packaged, as PHP files", framework.name()) });
        found.inner = Some((dir, framework));
    }
    if let Some((framework, app_root, docroot)) = cms {
        found.framework = framework;
        found.app_root = app_root;
        found.docroot = docroot;
    } else if let Some((dir, web)) = drupal_project(tree) {
        found.framework = Framework::Drupal { version: None, old: false };
        found.app_root = dir;
        found.docroot = web;
    } else if let Some(dir) = shallowest(tree, "artisan").filter(|dir| json_of(tree, &under(dir, "composer.json")).is_some_and(|composer| requires(&composer, "laravel/framework"))) {
        let version = json_of(tree, &under(&dir, "composer.lock")).and_then(|lock| package_version(&lock, "laravel/framework"));
        found.framework = Framework::Laravel { version };
        found.docroot = "public".to_string();
        found.app_root = dir;
    } else if let Some(dir) = shallowest(tree, "console").filter(|dir| dir.ends_with("bin")).map(|dir| walk::parent(&dir).to_string()).filter(|dir| json_of(tree, &under(dir, "composer.json")).is_some_and(|composer| requires(&composer, "symfony/framework-bundle"))) {
        found.framework = Framework::Symfony;
        found.docroot = frameworks::docroot_in(tree, &dir, &frameworks::SYMFONY);
        found.app_root = dir;
    } else if let Some(dir) = shallowest(tree, "composer.json").filter(|dir| tree.has(&under(dir, "public/index.php")) || tree.has(&under(dir, "index.php"))) {
        found.docroot = if tree.has(&under(&dir, "public/index.php")) { "public".to_string() } else { String::new() };
        found.framework = Framework::ComposerApp;
        found.app_root = dir;
    } else {
        let web = recognise(tree);
        // A PHP file among the sources of another tool (a form in the `static/` of a Hugo site) does not make it a PHP site; a PHP start page does.
        let of_a_tool = matches!(&web, Recognised::Known(project) if project.framework != azlin_sdt::framework::Framework::StaticHtml);
        let scripts = tree.ending(".php", &["vendor/"]).any(|file| !file.path.contains("node_modules/"));
        if scripts && (!of_a_tool || shallowest(tree, "index.php").is_some()) {
            found.framework = Framework::RawPhp;
            // Rules in the top folder: that is what the old server served, whatever its start page is called (`DirectoryIndex start.php`).
            let ruled = || (tree.has(".htaccess") && is_page_folder(tree, "")).then(String::new);
            let started = || ["index.php", "index.html", "index.htm"].iter().filter_map(|page| shallowest(tree, page)).min_by_key(|dir| (dir.matches('/').count(), dir.len()));
            found.app_root = above.or_else(ruled).or_else(started).unwrap_or_default();
            let served = under(&found.app_root, "");
            let mut outside = tree.files.iter().filter(|file| !file.path.starts_with(&served) && is_page(&file.path) && !file.path.contains("vendor/") && !file.path.contains("node_modules/")).map(|file| file.path.as_str());
            if let Some(first) = outside.next() {
                let text = format!("{} pages lie outside {served} and are not in the build: {first}", outside.count() + 1);
                found.facts.push(Fact { code: "php-pages-outside", text });
            }
        } else {
            if let Recognised::Known(project) = &web {
                found.app_root.clone_from(&project.folder);
            }
            found.framework = Framework::Web(web);
        }
    }
    found
}

/// Whether a file is one that a visitor opens as a page.
fn is_page(path: &str) -> bool {
    [".php", ".html", ".htm"].iter().any(|end| path.ends_with(end))
}

/// Whether a page lies in the folder itself.
fn is_page_folder(tree: &Tree, dir: &str) -> bool {
    tree.files.iter().any(|file| walk::parent(&file.path) == dir && is_page(&file.path))
}

/// The topmost folder above `dir` that has a start page of its own.
fn site_above(tree: &Tree, dir: &str) -> Option<String> {
    let mut found = None;
    let mut above = dir.trim_end_matches('/');
    while !above.is_empty() {
        above = walk::parent(above);
        if ["index.php", "index.html", "index.htm"].iter().any(|page| tree.has(&under(above, page))) {
            found = Some(above.to_string());
        }
    }
    found
}

/// A composer project of Drupal whose core is not installed: its folder, and the folder it serves.
fn drupal_project(tree: &Tree) -> Option<(String, String)> {
    let dir = shallowest(tree, "composer.json")?;
    let composer = json_of(tree, &under(&dir, "composer.json"))?;
    if !["drupal/core", "drupal/core-recommended"].iter().any(|package| requires(&composer, package)) {
        return None;
    }
    let web = composer.pointer("/extra/drupal-scaffold/locations/web-root").and_then(Json::as_str).unwrap_or("web");
    let web = walk::join("", web)?;
    Some((dir, web))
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
            fix: "run composer install --no-dev in the folder before you package".to_string(),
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
    // A release that comes with its packages was tested with them, whatever each package says of itself.
    let released = matches!(found.framework, Framework::Drupal { .. } | Framework::Joomla { .. } | Framework::PhpBb { .. }) && tree.has_dir(&under(&app, "vendor"));
    if !blocked.is_empty() && released {
        found.facts.push(Fact { code: "php-composer-platform", text: format!("the release comes with {} packages that do not name PHP 8.3 as tested: {}", blocked.len(), blocked.join(", ")) });
    } else if !blocked.is_empty() {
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
    // An archive of PHP (`composer.phar`) has its own files in it, and none of the site: what it includes is not looked for.
    for file in tree.files.iter().filter(|file| file.path.starts_with(&prefix) && is_php_code(&file.path) && !file.path.starts_with(&vendor)) {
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
            } else if name.starts_with("mysql_") && super::facts::SHIMS.contains(&name.as_str()) {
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
        found.facts.push(Fact { code: "php-removed", text: format!("{what}: removed in PHP 8; the build brings it along (instead: {instead})") });
    }
    if !deprecated.is_empty() {
        let shown: Vec<&str> = deprecated.iter().take(5).map(|(what, _)| what.as_str()).collect();
        found.facts.push(Fact { code: "php-deprecated", text: format!("{} calls of functions deprecated in PHP 8.2 (they still run): {}", deprecated.len(), shown.join(", ")) });
    }
    for extension in &extensions {
        let known = RUNNER_EXTENSIONS.contains(extension);
        found.facts.push(Fact { code: "php-extension", text: format!("uses {extension}{}", if known { "" } else { ": not in the PHP of the app runner; check it on the test mesh" }) });
    }
    for (need, place) in &server {
        found.facts.push(Fact { code: "php-server-need", text: format!("{need} (first at {place}): in the browser mode this is a trusted function on the server") });
    }
    // A framework names files of modules that are not installed and of tools for its developers: only a fact there.
    let optional = found.framework == Framework::WordPress || found.framework.platform().is_some();
    for (target, places) in &missing {
        let shown: Vec<&str> = places.iter().take(3).map(String::as_str).collect();
        if optional {
            found.facts.push(Fact { code: "php-missing-include", text: format!("{target} is not in the repository; it is included at {}", shown.join(", ")) });
            continue;
        }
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
