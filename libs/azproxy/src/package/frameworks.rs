//! What azproxy knows about each PHP framework, as data: how it is recognised, the folder that is served, the scripts that answer
//! a path that is no file, the folders it writes to, the file with the database settings, its installer and its admin pages, and
//! what is never served. The detector, the writer of `sdt.toml` and the router read these rows; a new framework is a new row.
//!
//! The app folder is read only in the app runner, and a folder that keeps its files lies outside it (`/data/NAME`). A framework that
//! can be told where to write is told: by a variable, or by lines at the end of the build's copy of its settings file. A folder that
//! no setting moves, or whose files have their address from it (uploads), stays in the app folder ([`Writable::moved`] is false): its
//! files are read, a write to it fails, and the report names it.

use super::{
    detect::{Detection, Framework},
    secrets::{Class, Finding},
    walk::{self, Tree},
};

/// A folder that the framework writes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Writable {
    /// From the served folder, or from the app folder when `in_app` is set.
    pub path: &'static str,
    pub in_app: bool,
    /// The name of the folder on the proxy; it is `/data/NAME` in the app.
    pub name: &'static str,
    pub quota_mb: u32,
    /// Whether a variable or the settings file moves it out of the app folder.
    pub moved: bool,
}

/// The file with the database settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    /// From the served folder, or from the app folder when `in_app` is set.
    pub path: &'static str,
    pub in_app: bool,
    /// Written into the build when the site has no such file (or an empty one): it reads the environment.
    pub written: Option<&'static str>,
    /// PHP lines for the end of the build's copy of the file: where the writable folders are.
    pub tail: Option<&'static str>,
}

/// Lines that go into the build's copy of a file, before its first line that starts with `before`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Patch {
    /// From the app folder.
    pub path: &'static str,
    pub before: &'static str,
    pub lines: &'static str,
}

/// One framework.
#[derive(Debug)]
pub struct Platform {
    pub id: &'static str,
    /// Files that are all there, from the served folder.
    pub marks: &'static [&'static str],
    /// The file of the version (from the served folder), and the text before each number of it.
    pub version: Option<(&'static str, &'static [&'static str])>,
    /// The folders that may be the served one, inside the app folder; the first that has a script of `fronts` is taken.
    pub docroots: &'static [&'static str],
    /// The folder of a path and the script that answers the paths under it that are no file.
    pub fronts: &'static [(&'static str, &'static str)],
    /// The only scripts a visitor may run (patterns); empty: every script that is not denied.
    pub scripts: &'static [&'static str],
    pub settings: &'static [Settings],
    /// The pages of the installer: refused once the site has its settings, else only for the holder of a preview link.
    pub install: &'static [&'static str],
    /// Files of the installer, left out of the package once the site has its settings.
    pub install_files: &'static [&'static str],
    /// Pages that change the database after an update: only for the holder of a preview link.
    pub upkeep: &'static [&'static str],
    /// The pages where people sign in or administer: no search engine lists them.
    pub admin: &'static [&'static str],
    /// The paths that take a password, by POST: a visitor has few tries a minute.
    pub login: &'static [&'static str],
    pub deny: &'static [&'static str],
    pub writable: &'static [Writable],
    pub env: &'static [(&'static str, &'static str)],
    /// The variables of the database besides the password, which is the secret `DB_PASSWORD`.
    pub database: &'static [(&'static str, &'static str)],
    /// Variables that the framework reads from `$_SERVER`, which the PHP server does not fill from the environment.
    pub server_vars: &'static [&'static str],
    /// PHP lines for the start of each script.
    pub start: &'static str,
    /// Folders that have to be there before the first request.
    pub folders: &'static [&'static str],
    pub patches: &'static [Patch],
    pub secrets: &'static [&'static str],
    pub exclude: &'static [&'static str],
    /// The start of a stock `.htaccess` argument (a pattern of `<FilesMatch>`, a tested text of `RewriteCond`, a pattern of
    /// `RewriteRule`) that this row covers, so it is no refusal.
    pub htaccess_known: &'static [&'static str],
    /// The start of the paths of its own files (see [`own_files`]).
    pub own: &'static [&'static str],
    pub memory_mb: u32,
    pub request_seconds: u32,
}

const NOTHING: Platform = Platform {
    id: "",
    marks: &[],
    version: None,
    docroots: &[""],
    fronts: &[("/", "/index.php")],
    scripts: &[],
    settings: &[],
    install: &[],
    install_files: &[],
    upkeep: &[],
    admin: &[],
    login: &[],
    deny: &[],
    writable: &[],
    env: &[],
    database: &DB_ENV,
    server_vars: &[],
    start: "",
    folders: &[],
    patches: &[],
    secrets: &["DB_PASSWORD"],
    exclude: &[],
    htaccess_known: &[],
    own: &[],
    memory_mb: 768,
    request_seconds: 60,
};

/// The variables of the database that the written settings files read.
static DB_ENV: [(&str, &str); 4] = [("DB_HOST", "127.0.0.1"), ("DB_PORT", "3306"), ("DB_NAME", "site"), ("DB_USER", "site")];

const DRUPAL_FILES: Writable = Writable { path: "sites/default/files", in_app: false, name: "files", quota_mb: 4096, moved: false };
const DRUPAL_PRIVATE: Writable = Writable { path: "sites/default/private", in_app: false, name: "private", quota_mb: 1024, moved: true };

/// Drupal 7: `includes/`, `modules/` and `themes/` hold `.inc`, `.module` and `.tpl.php` files that are PHP.
pub static DRUPAL_7: Platform = DRUPAL_7_ROW;

const DRUPAL_7_ROW: Platform = Platform {
    id: "drupal7",
    marks: &["includes/bootstrap.inc", "modules/system/system.module", "includes/database/database.inc", "index.php"],
    version: Some(("includes/bootstrap.inc", &["define('VERSION', '"])),
    docroots: &["", "docroot", "web"],
    settings: &[Settings {
        path: "sites/default/settings.php",
        in_app: false,
        written: Some(
            "<?php\n// Written by azproxy package: the database of the site, from the environment.\n$databases['default']['default'] = array(\n  'driver' => 'mysql',\n  'host' => getenv('DB_HOST'),\n  'port' => getenv('DB_PORT'),\n  'database' => getenv('DB_NAME'),\n  'username' => getenv('DB_USER'),\n  'password' => getenv('DB_PASSWORD'),\n  'prefix' => '',\n);\n$drupal_hash_salt = getenv('APP_SECRET');\n$update_free_access = FALSE;\n",
        ),
        tail: Some("// Added by azproxy package: the folders that keep their files lie outside the app.\n$conf['file_private_path'] = '/data/private';\n$conf['file_temporary_path'] = '/tmp';\n"),
    }],
    install: &["/install.php"],
    install_files: &["install.php"],
    upkeep: &["/update.php", "/authorize.php"],
    admin: &["/admin/*", "/user/*", "/user"],
    login: &["/user", "/user/login", "/user/password"],
    deny: &[
        "*.engine", "*.inc", "*.info", "*.install", "*.make", "*.module", "*.profile", "*.test", "*.po", "*.sh", "*.sql", "*.theme", "*.tpl.php", "*.xtmpl", "/web.config", "/scripts/*",
        "/xmlrpc.php", "/sites/default/settings.php", "/sites/default/private/*",
    ],
    writable: &[DRUPAL_FILES, DRUPAL_PRIVATE],
    secrets: &["DB_PASSWORD", "APP_SECRET"],
    htaccess_known: &["\\.(engine|inc|"],
    own: &["includes/", "modules/", "misc/", "profiles/minimal/", "profiles/standard/", "profiles/testing/", "scripts/", "themes/", ".gitlab-ci", "sites/default/default.settings.php"],
    ..NOTHING
};

/// Drupal 5 and 6: the files of version 7, with the version and the database settings in other places.
pub static DRUPAL_6: Platform = Platform {
    id: "drupal6",
    marks: &["includes/bootstrap.inc", "modules/system/system.module", "includes/database.inc", "index.php"],
    version: Some(("modules/system/system.module", &["define('VERSION', '"])),
    settings: &[Settings {
        path: "sites/default/settings.php",
        in_app: false,
        written: Some(
            "<?php\n// Written by azproxy package: the database of the site, from the environment.\n$db_url = 'mysqli://' . rawurlencode(getenv('DB_USER')) . ':' . rawurlencode(getenv('DB_PASSWORD')) . '@' . getenv('DB_HOST') . ':' . getenv('DB_PORT') . '/' . rawurlencode(getenv('DB_NAME'));\n$db_prefix = '';\n$update_free_access = FALSE;\n",
        ),
        tail: Some("// Added by azproxy package: the app folder is read only.\n$conf['file_directory_temp'] = '/tmp';\n"),
    }],
    writable: &[DRUPAL_FILES],
    secrets: &["DB_PASSWORD"],
    ..DRUPAL_7_ROW
};

/// Drupal 8 and later (11 is the current one of this row's test).
pub static DRUPAL: Platform = Platform {
    id: "drupal",
    marks: &["core/lib/Drupal.php", "index.php"],
    version: Some(("core/lib/Drupal.php", &["const VERSION = '"])),
    docroots: &["web", "docroot", ""],
    scripts: &["/index.php", "/update.php", "/core/authorize.php", "/core/install.php", "/core/rebuild.php", "/core/modules/statistics/statistics.php"],
    settings: &[Settings {
        path: "sites/default/settings.php",
        in_app: false,
        written: Some(
            "<?php\n// Written by azproxy package: the database of the site, from the environment.\n$databases['default']['default'] = [\n  'driver' => 'mysql',\n  'host' => getenv('DB_HOST'),\n  'port' => getenv('DB_PORT'),\n  'database' => getenv('DB_NAME'),\n  'username' => getenv('DB_USER'),\n  'password' => getenv('DB_PASSWORD'),\n  'prefix' => '',\n  'collation' => 'utf8mb4_general_ci',\n];\n$settings['hash_salt'] = getenv('APP_SECRET');\n$settings['update_free_access'] = FALSE;\n$settings['config_sync_directory'] = '../config/sync';\n$settings['container_yamls'][] = $app_root . '/' . $site_path . '/services.yml';\n",
        ),
        tail: Some(
            "// Added by azproxy package: the folders that keep their files lie outside the app.\n$settings['file_private_path'] = '/data/private';\n$settings['file_temp_path'] = '/tmp';\n$settings['php_storage']['default']['directory'] = '/data/private/php';\n",
        ),
    }],
    install: &["/core/install.php"],
    install_files: &["core/install.php"],
    upkeep: &["/update.php", "/core/authorize.php", "/core/rebuild.php"],
    admin: &["/admin/*", "/user/*"],
    login: &["/user/login", "/user/password"],
    deny: &[
        "*.engine", "*.inc", "*.install", "*.make", "*.module", "*.profile", "*.po", "*.sh", "*.sql", "*.theme", "*.twig", "*.tpl.php", "*.xtmpl", "*.yml", "/web.config", "/autoload.php",
        "/recipes/*", "/sites/default/private/*",
    ],
    writable: &[DRUPAL_FILES, DRUPAL_PRIVATE],
    secrets: &["DB_PASSWORD", "APP_SECRET"],
    exclude: &["core/tests/*"],
    htaccess_known: &["\\.(engine|inc|", "^(.*)?/(install\\.php)", "^(.*)?/(rebuild\\.php)", "^core/install\\.php", "^(.+/.*|autoload)\\.php($|/)"],
    own: &["core/", "sites/default/default.settings.php", "sites/example."],
    memory_mb: 1024,
    ..NOTHING
};

/// Joomla 4 and later (5 is the one of this row's test).
pub static JOOMLA: Platform = Platform {
    id: "joomla",
    marks: &["libraries/src/Version.php", "administrator/index.php", "index.php"],
    version: Some(("libraries/src/Version.php", &["MAJOR_VERSION = ", "MINOR_VERSION = ", "PATCH_VERSION = "])),
    fronts: &[("/api/", "/api/index.php"), ("/administrator/", "/administrator/index.php"), ("/installation/", "/installation/index.php"), ("/", "/index.php")],
    scripts: &["/index.php", "/administrator/index.php", "/api/index.php", "/installation/index.php"],
    settings: &[Settings { path: "configuration.php", in_app: false, written: None, tail: None }],
    database: &[],
    install: &["/installation/*"],
    install_files: &["installation/*"],
    admin: &["/administrator/*"],
    login: &["/administrator/index.php"],
    deny: &["/configuration.php", "/cli/*", "/includes/*", "/libraries/*", "/logs/*", "/tmp/*", "/cache/*", "/administrator/cache/*", "/administrator/logs/*", "/administrator/manifests/*", "/htaccess.txt", "/web.config.txt", "/web.config", "/LICENSE.txt", "/README.txt"],
    writable: &[
        Writable { path: "images", in_app: false, name: "images", quota_mb: 4096, moved: false },
        Writable { path: "cache", in_app: false, name: "cache", quota_mb: 512, moved: false },
        Writable { path: "administrator/cache", in_app: false, name: "admin-cache", quota_mb: 512, moved: false },
        Writable { path: "tmp", in_app: false, name: "tmp", quota_mb: 512, moved: false },
        Writable { path: "administrator/logs", in_app: false, name: "logs", quota_mb: 256, moved: false },
    ],
    htaccess_known: &["base64_encode[", "(<|%3C)", "GLOBALS(", "_REQUEST("],
    own: &["administrator/", "api/", "components/com_", "installation/", "language/", "layouts/", "libraries/", "media/", "modules/mod_", "plugins/", "templates/cassiopeia", "templates/system"],
    memory_mb: 1024,
    ..NOTHING
};

/// phpBB 3.1 and later (3.3 is the one of this row's test).
pub static PHPBB: Platform = Platform {
    id: "phpbb",
    marks: &["includes/constants.php", "viewtopic.php", "styles/prosilver/style.cfg", "index.php"],
    version: Some(("includes/constants.php", &["define('PHPBB_VERSION', '"])),
    fronts: &[("/install/", "/install/app.php"), ("/", "/app.php")],
    settings: &[Settings {
        path: "config.php",
        in_app: false,
        written: Some(
            "<?php\n// Written by azproxy package: the database of the board, from the environment.\n$dbms = 'phpbb\\\\db\\\\driver\\\\mysqli';\n$dbhost = getenv('DB_HOST');\n$dbport = getenv('DB_PORT');\n$dbname = getenv('DB_NAME');\n$dbuser = getenv('DB_USER');\n$dbpasswd = getenv('DB_PASSWORD');\n$table_prefix = 'phpbb_';\n$phpbb_adm_relative_path = 'adm/';\n$acm_type = 'phpbb\\\\cache\\\\driver\\\\file';\n@define('PHPBB_INSTALLED', true);\n@define('PHPBB_ENVIRONMENT', 'production');\n",
        ),
        tail: None,
    }],
    install: &["/install/*"],
    install_files: &["install/*"],
    admin: &["/adm/*", "/ucp.php", "/mcp.php"],
    login: &["/ucp.php", "/adm/index.php"],
    deny: &["/config.php", "/common.php", "/config/*", "/includes/*", "/phpbb/*", "/store/*", "/cache/*", "/files/*", "/docs/*", "/bin/*", "/web.config", "*.yml", "*.sql", "*.inc"],
    writable: &[
        Writable { path: "files", in_app: false, name: "files", quota_mb: 4096, moved: false },
        Writable { path: "store", in_app: false, name: "store", quota_mb: 1024, moved: false },
        Writable { path: "cache", in_app: false, name: "cache", quota_mb: 512, moved: false },
        Writable { path: "images/avatars/upload", in_app: false, name: "avatars", quota_mb: 512, moved: false },
    ],
    exclude: &["docs/*"],
    own: &["adm/", "assets/", "config/", "docs/", "includes/", "install/", "language/", "phpbb/", "styles/prosilver/", "posting.php"],
    ..NOTHING
};

pub static LARAVEL: Platform = Platform {
    id: "laravel",
    docroots: &["public"],
    scripts: &["/index.php"],
    settings: &[Settings { path: ".env", in_app: true, written: None, tail: None }],
    admin: &["/admin/*", "/login"],
    login: &["/login", "/password/*"],
    writable: &[
        Writable { path: "storage", in_app: true, name: "storage", quota_mb: 1024, moved: true },
        Writable { path: "bootstrap/cache", in_app: true, name: "cache", quota_mb: 64, moved: true },
    ],
    env: &[
        ("APP_ENV", "production"),
        ("APP_DEBUG", "false"),
        ("APP_URL", "https://${HOST}"),
        ("APP_KEY", "${secret:APP_KEY}"),
        ("LOG_CHANNEL", "stderr"),
        ("APP_LOG", "errorlog"),
        ("CACHE_DRIVER", "file"),
        ("SESSION_DRIVER", "file"),
        ("LARAVEL_STORAGE_PATH", "/data/storage"),
        ("APP_SERVICES_CACHE", "/data/cache/services.php"),
        ("APP_PACKAGES_CACHE", "/data/cache/packages.php"),
        ("APP_CONFIG_CACHE", "/data/cache/config.php"),
        ("APP_ROUTES_CACHE", "/data/cache/routes.php"),
        ("APP_EVENTS_CACHE", "/data/cache/events.php"),
    ],
    database: &[("DB_CONNECTION", "mysql"), ("DB_HOST", "127.0.0.1"), ("DB_PORT", "3306"), ("DB_DATABASE", "site"), ("DB_USERNAME", "site")],
    folders: &["/data/storage/app/public", "/data/storage/framework/cache/data", "/data/storage/framework/sessions", "/data/storage/framework/views", "/data/storage/logs"],
    // Version 11 reads LARAVEL_STORAGE_PATH itself; the older ones are told by this call, which they all have.
    patches: &[Patch {
        path: "bootstrap/app.php",
        before: "return $app;",
        lines: "// Added by azproxy package: the folder that keeps its files lies outside the app.\nif (getenv('LARAVEL_STORAGE_PATH')) {\n    $app->useStoragePath(getenv('LARAVEL_STORAGE_PATH'));\n}\n",
    }],
    secrets: &["APP_KEY", "DB_PASSWORD"],
    exclude: &["storage/*", "tests/*"],
    own: &["tests/", "database/factories/"],
    memory_mb: 1024,
    ..NOTHING
};

/// Symfony 3 and later: `public/index.php`, or `web/app.php` of version 3.
pub static SYMFONY: Platform = Platform {
    id: "symfony",
    docroots: &["public", "web"],
    fronts: &[("/", "/index.php"), ("/", "/app.php")],
    scripts: &["/index.php", "/app.php"],
    settings: &[Settings { path: ".env", in_app: true, written: None, tail: None }],
    admin: &["/admin/*", "/login"],
    login: &["/login"],
    deny: &["/app_dev.php", "/config.php"],
    writable: &[Writable { path: "var", in_app: true, name: "var", quota_mb: 1024, moved: true }],
    env: &[("APP_ENV", "prod"), ("APP_DEBUG", "0"), ("APP_SECRET", "${secret:APP_SECRET}"), ("APP_CACHE_DIR", "/data/var/cache"), ("APP_LOG_DIR", "/data/var/log")],
    database: &[("DATABASE_URL", "mysql://site:${secret:DB_PASSWORD}@127.0.0.1:3306/site")],
    server_vars: &["APP_ENV", "APP_DEBUG", "APP_CACHE_DIR", "APP_LOG_DIR"],
    // The file .env is not in the package: its values come from [run.env].
    start: "$_SERVER['APP_RUNTIME_OPTIONS'] = ['disable_dotenv' => true];\n",
    secrets: &["APP_SECRET", "DB_PASSWORD"],
    exclude: &["var/*", "tests/*"],
    htaccess_known: &["^index\\.php(?:/(.*)|$)"],
    own: &["tests/"],
    memory_mb: 1024,
    ..NOTHING
};

/// The rows that are recognised by their files; Laravel and Symfony are recognised by `composer.json`.
pub static BY_MARKS: [&Platform; 5] = [&DRUPAL_7, &DRUPAL_6, &DRUPAL, &JOOMLA, &PHPBB];

impl Framework {
    /// The row of the framework. WordPress has its own template and wiring.
    #[must_use]
    pub fn platform(&self) -> Option<&'static Platform> {
        match self {
            Framework::Drupal { old: true, version } => Some(if version.as_deref().is_some_and(|version| version.starts_with(['5', '6'])) { &DRUPAL_6 } else { &DRUPAL_7 }),
            Framework::Drupal { old: false, .. } => Some(&DRUPAL),
            Framework::Joomla { .. } => Some(&JOOMLA),
            Framework::PhpBb { .. } => Some(&PHPBB),
            Framework::Laravel { .. } => Some(&LARAVEL),
            Framework::Symfony => Some(&SYMFONY),
            _ => None,
        }
    }
}

/// `dir/path`, or `path` when `dir` is the top.
#[must_use]
pub fn under(dir: &str, path: &str) -> String {
    if dir.is_empty() {
        path.to_string()
    } else {
        format!("{dir}/{path}")
    }
}

/// The folder that holds all the marks of `platform`: the shallowest, at most two folders deep, outside `vendor/`.
fn folder_of(tree: &Tree, platform: &Platform) -> Option<String> {
    let first = platform.marks.first()?;
    tree.files
        .iter()
        .filter_map(|file| file.path.strip_suffix(first))
        .filter(|prefix| (prefix.is_empty() || prefix.ends_with('/')) && prefix.matches('/').count() <= 2 && !prefix.contains("vendor/") && !prefix.contains("node_modules/"))
        .map(|prefix| prefix.trim_end_matches('/').to_string())
        .filter(|dir| platform.marks.iter().all(|mark| tree.has(&under(dir, mark))))
        .min_by_key(|dir| (dir.matches('/').count(), dir.len(), dir.clone()))
}

/// The version written in the source: the characters `0-9.` after each text, joined with dots.
fn version_in(tree: &Tree, dir: &str, platform: &Platform) -> Option<String> {
    let (path, befores) = platform.version?;
    let bytes = tree.read(&under(dir, path))?;
    let text = String::from_utf8_lossy(&bytes);
    let mut parts = Vec::new();
    for before in befores {
        let at = text.find(before)? + before.len();
        let number: String = text[at..].chars().take(16).take_while(|c| c.is_ascii_digit() || *c == '.').collect();
        if number.is_empty() {
            return None;
        }
        parts.push(number);
    }
    Some(parts.join("."))
}

/// A framework recognised by its files: the framework, its app folder and its served folder.
#[must_use]
pub fn by_marks(tree: &Tree) -> Option<(Framework, String, String)> {
    BY_MARKS.iter().find_map(|platform| {
        let served = folder_of(tree, platform)?;
        let version = version_in(tree, &served, platform);
        let framework = match platform.id {
            "drupal7" | "drupal6" => Framework::Drupal { version, old: true },
            "drupal" => Framework::Drupal { version, old: false },
            "joomla" => Framework::Joomla { version },
            _ => Framework::PhpBb { version },
        };
        // A composer project keeps the served folder (`web`) inside the app folder, next to `vendor/` and `config/`.
        let last = served.rsplit('/').next().unwrap_or("");
        let above = walk::parent(&served);
        if !last.is_empty() && platform.docroots.contains(&last) && tree.has(&under(above, "composer.json")) {
            return Some((framework, above.to_string(), last.to_string()));
        }
        Some((framework, served, String::new()))
    })
}

/// The served folder of a framework that `composer.json` names: the first of its folders with one of its scripts.
#[must_use]
pub fn docroot_in(tree: &Tree, app_root: &str, platform: &Platform) -> String {
    let has = |docroot: &&&str| platform.fronts.iter().any(|(_, script)| tree.has(&under(&under(app_root, docroot), script.trim_start_matches('/'))));
    platform.docroots.iter().find(has).or(platform.docroots.first()).map_or_else(String::new, |docroot| (*docroot).to_string())
}

/// The path of a file of the row from the root of the repository.
#[must_use]
pub fn place(detection: &Detection, path: &str, in_app: bool) -> String {
    let dir = if in_app { detection.app_root.clone() } else { under(&detection.app_root, &detection.docroot).trim_end_matches('/').to_string() };
    under(&dir, path)
}

/// Whether the site has its settings: a settings file that says something (phpBB ships an empty one).
#[must_use]
pub fn is_set_up(tree: &Tree, overlay: Option<&Tree>, detection: &Detection) -> bool {
    detection.framework.platform().is_some_and(|platform| {
        platform.settings.iter().any(|settings| {
            let path = place(detection, settings.path, settings.in_app);
            std::iter::once(tree).chain(overlay).any(|source| source.files.iter().any(|file| file.path == path && file.size > 10))
        })
    })
}

/// The scripts of the row that are in the tree, by folder; one for each folder.
#[must_use]
pub fn fronts_in(tree: &Tree, detection: &Detection) -> Vec<(String, String)> {
    let Some(platform) = detection.framework.platform() else { return Vec::new() };
    let mut out: Vec<(String, String)> = Vec::new();
    for (dir, script) in platform.fronts {
        if !out.iter().any(|(known, _)| known == dir) && tree.has(&place(detection, script.trim_start_matches('/'), false)) {
            out.push(((*dir).to_string(), (*script).to_string()));
        }
    }
    out
}

/// The text of a settings file with the lines of the row at its end.
#[must_use]
pub fn with_tail(text: &[u8], tail: &str) -> Vec<u8> {
    let mut out = text.to_vec();
    // A file that closes PHP at its end has to open it again.
    let trimmed = text.trim_ascii_end();
    if trimmed.ends_with(b"?>") {
        out.truncate(trimmed.len());
        out.extend_from_slice(b"\n<?php");
    }
    out.push(b'\n');
    out.extend_from_slice(tail.as_bytes());
    out
}

/// The start of the paths (from the served folder) of the framework's own files, which nobody writes a password into.
#[must_use]
pub fn own_files(framework: &Framework) -> &'static [&'static str] {
    match framework {
        Framework::WordPress => &["wp-admin/", "wp-includes/", "wp-content/plugins/akismet/", "wp-content/themes/twenty", "wp-login.php", "wp-signup.php", "wp-activate.php", "wp-settings.php"],
        _ => framework.platform().map_or(&[], |platform| platform.own),
    }
}

/// The `.env` files (from the root) that a finding does not refuse: git ignores them, so they are on this computer only, or the
/// framework has them in the repository by custom (Symfony) and no value in them looks like a secret. None is ever packaged.
#[must_use]
pub fn env_files_kept_out(tree: &Tree, app_dir: &str, framework: &Framework, findings: &[Finding]) -> Vec<String> {
    let ignored: Vec<String> = [String::new(), app_dir.to_string()]
        .iter()
        .filter_map(|dir| tree.read(&format!("{dir}.gitignore")))
        .flat_map(|text| String::from_utf8_lossy(&text).lines().map(|line| line.trim().trim_start_matches('/').to_string()).collect::<Vec<_>>())
        .collect();
    let is_env = |path: &str| path.rsplit('/').next().is_some_and(|name| name == ".env" || name.starts_with(".env."));
    let mut out: Vec<String> = Vec::new();
    for finding in findings.iter().filter(|finding| finding.commit.is_none() && is_env(&finding.path)) {
        let name = finding.path.rsplit('/').next().unwrap_or("");
        let git_ignores = ignored.iter().any(|line| line == name || (line == ".env*" || line == ".env.*" && name != ".env"));
        let custom = *framework == Framework::Symfony && !findings.iter().any(|other| other.path == finding.path && other.commit.is_none() && other.line > 0 && other.class == Class::Live);
        if (git_ignores || custom) && !out.contains(&finding.path) {
            out.push(finding.path.clone());
        }
    }
    out
}

/// The names that a `.env` file sets, without their values: at most 200, once each.
#[must_use]
pub fn env_names(text: &[u8]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for line in String::from_utf8_lossy(text).lines() {
        let line = line.trim_start();
        let Some((name, _)) = line.strip_prefix("export ").unwrap_or(line).split_once('=') else { continue };
        let good = !name.is_empty() && name.len() <= 64 && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
        if good && names.len() < 200 && !names.iter().any(|known| known == name) {
            names.push(name.to_string());
        }
    }
    names
}

/// The text of a file with the lines of the patch in it; `None` when no line starts with the text the patch looks for.
#[must_use]
pub fn patched(text: &[u8], patch: &Patch) -> Option<Vec<u8>> {
    let mut at = 0;
    for line in text.split_inclusive(|&byte| byte == b'\n') {
        if line.starts_with(patch.before.as_bytes()) {
            return Some([&text[..at], patch.lines.as_bytes(), &text[at..]].concat());
        }
        at += line.len();
    }
    None
}

#[cfg(test)]
#[path = "frameworks_test.rs"]
mod tests;
