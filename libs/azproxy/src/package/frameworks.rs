//! What azproxy knows about each PHP framework, as data: how it is recognised, the folder that is served, the scripts that answer
//! a path that is no file, the folders it writes to, the file with the database settings, its installer and its admin pages, and
//! what is never served. The detector, the writer of `sdt.toml` and the router read these rows; a new framework is a new row.
//!
//! The app folder is read only in the app runner, and a folder that keeps its files lies outside it (`/data/NAME`). A framework that
//! can be told where to write is told: by a variable, or by lines at the end of the build's copy of its settings file. A folder that
//! no setting moves, or whose files have their address from it (uploads), stays in the app folder ([`Writable::moved`] is false): its
//! files are read, a write to it fails, and the report names it.

use azlin_sdt::{
    setups::{self, Ready},
    templates::{self, Template},
};

use crate::sqlgate::allowlist::toml_string;

use super::{
    detect::{Detection, Framework},
    secrets::{Class, Finding},
    walk::{self, under, Tree},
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
    /// Written into the build when the site has no such file (or an empty one): it reads the environment. `None`: the site is refused
    /// without the file, since its installer has to write it, and the app folder is read only.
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
    /// Whether the ready-made setup calls code of the installer, so that its files stay in the package (its pages are refused all the same).
    pub setup_needs_installer: bool,
    /// Pages that change the database after an update: only for the holder of a preview link.
    pub upkeep: &'static [&'static str],
    /// The pages where people sign in or administer: `[[header]]` rows ask search engines not to list them (the proxy adds a header to its
    /// own answers; one of the app has it only when the app sets it).
    pub admin: &'static [&'static str],
    /// The paths that take a password, by POST: `[[limit]]` rows are written for them ([`crate::rates`]). `/user/login/*` is for `/user/login`
    /// too; it stands where the app opens the same form for a longer path. `/:lang/` is for an app that puts the language in front.
    pub login: &'static [&'static str],
    pub deny: &'static [&'static str],
    pub writable: &'static [Writable],
    pub env: &'static [(&'static str, &'static str)],
    /// A site of it may have no database: it is asked for one only when its code opens one.
    pub database_by_code: bool,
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
    /// Arguments of the stock `.htaccess` that this row covers, by their whole text: a tested text of `RewriteCond` or a pattern of
    /// `RewriteRule`, which is no refusal then, or the regular expression of a `<FilesMatch>` that is for no file a browser needs, so
    /// that the proxy may send the folders without PHP itself.
    pub htaccess_known: &'static [&'static str],
    /// Files and folders of the release with names that the packer takes for keys (`id_map`, `cacert.pem`): they are none.
    pub allow: &'static [&'static str],
    /// Its own files, by exact folders (`modules/user/`), files, or a start and an ending (`language/*.ini`); see [`is_own_file`].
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
    setup_needs_installer: false,
    upkeep: &[],
    admin: &[],
    login: &[],
    deny: &[],
    writable: &[],
    env: &[],
    database_by_code: false,
    database: &DB_ENV,
    server_vars: &[],
    start: "",
    folders: &[],
    patches: &[],
    secrets: &["DB_PASSWORD"],
    exclude: &[],
    htaccess_known: &[],
    allow: &[],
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
    upkeep: &["/update.php", "/update.php/*", "/authorize.php"],
    admin: &["/admin/*", "/user/*", "/user"],
    login: &["/user", "/user/login/*", "/user/password/*", "/:lang/user", "/:lang/user/login/*", "/:lang/user/password/*"],
    deny: &[
        "*.engine", "*.inc", "*.info", "*.install", "*.make", "*.module", "*.profile", "*.test", "*.po", "*.sh", "*.sql", "*.theme", "*.tpl.php", "*.xtmpl", "/web.config", "/scripts/*",
        "/xmlrpc.php", "/sites/default/settings.php", "/sites/default/private/*",
    ],
    writable: &[DRUPAL_FILES, DRUPAL_PRIVATE],
    secrets: &["DB_PASSWORD", "APP_SECRET"],
    htaccess_known: &[
        "\\.(engine|inc|info|install|make|module|profile|test|po|sh|.*sql|theme|tpl(\\.php)?|xtmpl)(~|\\.sw[op]|\\.bak|\\.orig|\\.save)?$|^(\\.(?!well-known).*|Entries.*|Repository|Root|Tag|Template|composer\\.(json|lock)|web\\.config)$|^#.*#$|\\.php(~|\\.sw[op]|\\.bak|\\.orig|\\.save)$",
    ],
    own: &[
        "includes/", "misc/", "scripts/", "modules/aggregator/", "modules/announcements_feed/", "modules/block/", "modules/blog/", "modules/book/", "modules/color/", "modules/comment/",
        "modules/contact/", "modules/contextual/", "modules/dashboard/", "modules/dblog/", "modules/field/", "modules/field_ui/", "modules/file/", "modules/filter/", "modules/forum/",
        "modules/help/", "modules/image/", "modules/locale/", "modules/menu/", "modules/node/", "modules/openid/", "modules/overlay/", "modules/path/", "modules/php/", "modules/poll/",
        "modules/profile/", "modules/rdf/", "modules/search/", "modules/shortcut/", "modules/simpletest/", "modules/statistics/", "modules/syslog/", "modules/system/", "modules/taxonomy/",
        "modules/toolbar/", "modules/tracker/", "modules/translation/", "modules/trigger/", "modules/update/", "modules/user/", "themes/bartik/", "themes/engines/", "themes/garland/",
        "themes/seven/", "themes/stark/", "profiles/minimal/", "profiles/standard/", "profiles/testing/", ".gitlab-ci/", ".gitlab-ci.yml", "sites/default/default.settings.php",
    ],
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
    upkeep: &["/update.php", "/update.php/*", "/core/authorize.php", "/core/rebuild.php"],
    admin: &["/admin/*", "/user/*"],
    login: &["/user/login", "/user/password", "/:lang/user/login", "/:lang/user/password"],
    deny: &[
        "*.engine", "*.inc", "*.install", "*.make", "*.module", "*.profile", "*.po", "*.sh", "*.sql", "*.theme", "*.twig", "*.tpl.php", "*.xtmpl", "*.yml", "/web.config", "/autoload.php",
        "/recipes/*", "/sites/default/private/*",
    ],
    writable: &[DRUPAL_FILES, DRUPAL_PRIVATE],
    secrets: &["DB_PASSWORD", "APP_SECRET"],
    exclude: &["core/tests/*"],
    htaccess_known: &[
        "\\.(engine|inc|install|make|module|profile|po|sh|.*sql|theme|twig|tpl(\\.php)?|xtmpl|yml)(~|\\.sw[op]|\\.bak|\\.orig|\\.save)?$|^(\\.(?!well-known).*|Entries.*|Repository|Root|Tag|Template|composer\\.(json|lock)|web\\.config|yarn\\.lock|package(-lock)?\\.json)$|^#.*#$|\\.php(~|\\.sw[op]|\\.bak|\\.orig|\\.save)$",
        "^(.*)?/(install\\.php)", "^(.*)?/(rebuild\\.php)", "!core", "^core/install\\.php", "^(.+/.*|autoload)\\.php($|/)",
    ],
    allow: &["core/modules/migrate/src/Plugin/migrate/id_map", "core/modules/migrate/tests/src/Kernel/Plugin/id_map"],
    own: &["core/", "sites/default/default.settings.php", "sites/example.settings.local.php", "sites/example.sites.php"],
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
    login: &["/administrator/*"],
    deny: &["/configuration.php", "/cli/*", "/includes/*", "/libraries/*", "/logs/*", "/tmp/*", "/cache/*", "/administrator/cache/*", "/administrator/logs/*", "/administrator/manifests/*", "/htaccess.txt", "/web.config.txt", "/web.config", "/LICENSE.txt", "/README.txt"],
    writable: &[
        Writable { path: "images", in_app: false, name: "images", quota_mb: 4096, moved: false },
        Writable { path: "cache", in_app: false, name: "cache", quota_mb: 512, moved: false },
        Writable { path: "administrator/cache", in_app: false, name: "admin-cache", quota_mb: 512, moved: false },
        Writable { path: "tmp", in_app: false, name: "tmp", quota_mb: 512, moved: false },
        Writable { path: "administrator/logs", in_app: false, name: "logs", quota_mb: 256, moved: false },
    ],
    htaccess_known: &["base64_encode[^(]*\\([^)]*\\)", "(<|%3C)([^s]*s)+cript.*(>|%3E)", "GLOBALS(=|\\[|\\%[0-9A-Z]{0,2})", "_REQUEST(=|\\[|\\%[0-9A-Z]{0,2})"],
    allow: &["media/mod_languages/images/id_id.gif"],
    own: &[
        "administrator/includes/", "administrator/language/*.ini", "language/*.ini", "installation/", "libraries/src/", "libraries/php-encryption/", "libraries/phpass/", "media/com_actionlogs/", "media/com_admin/", "media/com_associations/", "media/com_banners/", "media/com_cache/", "media/com_categories/", "media/com_config/",
        "media/com_contact/", "media/com_content/", "media/com_contenthistory/", "media/com_cpanel/", "media/com_fields/", "media/com_finder/", "media/com_guidedtours/",
        "media/com_installer/", "media/com_joomlaupdate/", "media/com_languages/", "media/com_mails/", "media/com_media/", "media/com_menus/", "media/com_modules/",
        "media/com_scheduler/", "media/com_tags/", "media/com_templates/", "media/com_users/", "media/com_workflow/", "media/com_wrapper/",
        "media/vendor/",
        "media/system/", "layouts/joomla/", "api/components/com_users/", "administrator/components/com_actionlogs/", "administrator/components/com_admin/",
        "administrator/components/com_ajax/", "administrator/components/com_associations/", "administrator/components/com_banners/", "administrator/components/com_cache/",
        "administrator/components/com_categories/", "administrator/components/com_checkin/", "administrator/components/com_config/", "administrator/components/com_contact/",
        "administrator/components/com_content/", "administrator/components/com_contenthistory/", "administrator/components/com_cpanel/", "administrator/components/com_fields/",
        "administrator/components/com_finder/", "administrator/components/com_guidedtours/", "administrator/components/com_installer/", "administrator/components/com_joomlaupdate/",
        "administrator/components/com_languages/", "administrator/components/com_login/", "administrator/components/com_mails/", "administrator/components/com_media/",
        "administrator/components/com_menus/", "administrator/components/com_messages/", "administrator/components/com_modules/", "administrator/components/com_newsfeeds/",
        "administrator/components/com_plugins/", "administrator/components/com_postinstall/", "administrator/components/com_privacy/", "administrator/components/com_redirect/",
        "administrator/components/com_scheduler/", "administrator/components/com_tags/", "administrator/components/com_templates/", "administrator/components/com_users/",
        "administrator/components/com_workflow/", "administrator/components/com_wrapper/", "components/com_ajax/", "components/com_banners/", "components/com_config/",
        "components/com_contact/", "components/com_content/", "components/com_contenthistory/", "components/com_fields/", "components/com_finder/", "components/com_media/",
        "components/com_menus/", "components/com_modules/", "components/com_newsfeeds/", "components/com_privacy/", "components/com_tags/", "components/com_users/",
        "components/com_wrapper/",
    ],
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
        written: None,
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
    own: &[
        "adm/", "assets/", "config/default/", "docs/", "includes/", "install/", "language/en/", "phpbb/", "styles/prosilver/", "styles/all/", "ext/phpbb/viglink/", "posting.php", "ucp.php",
    ],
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
        // The app runner gives these the values of the mail door. An address that ends with .invalid is none to answer to.
        ("MAIL_MAILER", "smtp"),
        ("MAIL_HOST", "127.0.0.1"),
        ("MAIL_PORT", "25"),
        ("MAIL_USERNAME", ""),
        ("MAIL_ENCRYPTION", ""),
        ("MAIL_FROM_ADDRESS", "app@site.invalid"),
        ("APP_SERVICES_CACHE", "/data/cache/services.php"),
        ("APP_PACKAGES_CACHE", "/data/cache/packages.php"),
        ("APP_CONFIG_CACHE", "/data/cache/config.php"),
        ("APP_ROUTES_CACHE", "/data/cache/routes.php"),
        ("APP_EVENTS_CACHE", "/data/cache/events.php"),
    ],
    database: &[("DB_CONNECTION", "mysql"), ("DB_HOST", "127.0.0.1"), ("DB_PORT", "3306"), ("DB_DATABASE", "site"), ("DB_USERNAME", "site")],
    // What `artisan config:cache` writes down holds the ports and the passwords of this start and of this version. So each environment has a file of
    // its own, and the one that a job wrote without these lines is used by nobody after it.
    start: "$azName = getenv();\nunset($azName['APP_CONFIG_CACHE']);\n$azName = sys_get_temp_dir() . '/config-' . hash('sha256', serialize($azName)) . '.php';\nputenv(\"APP_CONFIG_CACHE=$azName\");\n$_ENV['APP_CONFIG_CACHE'] = $_SERVER['APP_CONFIG_CACHE'] = $azName;\nis_file('/data/cache/config.php') && @unlink('/data/cache/config.php');\n",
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
    env: &[("APP_ENV", "prod"), ("APP_DEBUG", "0"), ("APP_SECRET", "${secret:APP_SECRET}"), ("APP_CACHE_DIR", "/data/var/cache"), ("APP_LOG_DIR", "/data/var/log"), ("MAILER_DSN", "smtp://127.0.0.1:25"), ("MAILER_URL", "smtp://127.0.0.1:25")],
    database_by_code: true,
    database: &[("DATABASE_URL", "mysql://site:${secret:DB_PASSWORD}@127.0.0.1:3306/site")],
    server_vars: &["APP_ENV", "APP_DEBUG", "APP_CACHE_DIR", "APP_LOG_DIR"],
    // The file .env is not in the package: its values come from [run.env].
    start: "$_SERVER['APP_RUNTIME_OPTIONS'] = ['disable_dotenv' => true];\n",
    secrets: &["APP_SECRET", "DB_PASSWORD"],
    exclude: &["var/*", "tests/*"],
    htaccess_known: &["^index\\.php(?:/(.*)|$)", "="],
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

/// The setup step that is ready made for the app: the site is closed until it has run, and its installer is never reached.
#[must_use]
pub fn setup_of(detection: &Detection) -> Option<&'static Ready> {
    match detection.framework {
        Framework::WordPress => Some(&setups::WORDPRESS),
        // One without migrations makes its tables in a way of its own, or has none: the step could not run, and the site would never open.
        Framework::Laravel { .. } if detection.php_files.iter().any(|file| file.starts_with("database/migrations/")) => Some(&setups::LARAVEL),
        _ => None,
    }
}

/// What only this app needs of the app runner and of the proxy. The template has it as data, and the package of a repository gets the same.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OfTemplate {
    /// The file that PHP reads before each script: its name in the app folder, and its text.
    pub first: Option<(&'static str, &'static str)>,
    /// The lines of `[run]`: its cookies, and whether several of its processes may work at once.
    pub run: String,
}

/// The template that is made for this framework, with the files of its app.
fn template_of(framework: &Framework) -> Option<&'static Template> {
    match framework {
        Framework::WordPress => templates::find("wordpress"),
        Framework::Laravel { .. } => templates::find("laravel"),
        Framework::Symfony | Framework::Drupal { .. } | Framework::Joomla { .. } | Framework::PhpBb { .. } | Framework::ComposerApp | Framework::RawPhp => None,
        Framework::Packaged | Framework::Web(_) => None,
    }
}

/// What the template of the framework says of it. The `[run]` of a site is the one of the app at its top, and a file is read for one below it too.
#[must_use]
pub fn of_template(detection: &Detection) -> OfTemplate {
    let text = |template: &'static Template, path: &str| template.files.iter().find(|file| file.path == path).map(|file| file.text);
    let first_of = |framework: &Framework| -> Option<(&'static str, &'static str)> {
        let template = template_of(framework)?;
        let name = text(template, "app/azrun.ini")?.lines().find_map(|line| line.strip_prefix("auto_prepend_file = /app/"))?;
        Some((name, text(template, &format!("app/{name}"))?))
    };
    let run = || -> Option<serde_json::Value> { serde_json::from_str::<serde_json::Value>(text(template_of(&detection.framework)?, azlin_sdt::sitefile::FILE)?).ok()?.get("run").cloned() };
    let run = run().unwrap_or_default();
    let mut lines = String::new();
    if let Some(processes) = run["processes"].as_str() {
        lines.push_str(&format!("processes = {}\n", toml_string(processes)));
    }
    if let Some(cookies) = run["cookies"].as_object() {
        let list = |names: &serde_json::Value| names.as_array().into_iter().flatten().filter_map(serde_json::Value::as_str).map(toml_string).collect::<Vec<_>>().join(", ");
        lines.push_str(&format!("cookies = {{ {} }}\n", cookies.iter().map(|(kind, names)| format!("{kind} = [{}]", list(names))).collect::<Vec<_>>().join(", ")));
    }
    OfTemplate { first: first_of(&detection.framework).or_else(|| detection.inner.as_ref().and_then(|(_, framework)| first_of(framework))), run: lines }
}

/// The installer of WordPress, its pages and their files, in whatever folder of a site it lies: whoever reaches it first owns the site.
pub static WORDPRESS_INSTALL: [&str; 2] = ["*/wp-admin/install.php", "*/wp-admin/setup-config.php"];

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

/// Files of composer packages that the packer takes for keys: the public certificates of the authorities. The folder of the package, and the
/// end of the name.
static PACKAGE_FILES: [(&str, &str); 1] = [("vendor/composer/ca-bundle/res/", "cacert.pem")];

/// The paths for `[package] allow`: what the release has under a name that looks like a key, the public certificates that composer
/// packages bring, and `marks_only`, the source code that reads and writes keys, so it has the first line of one in a text and no key
/// ([`super::secrets::has_marks_only`]).
#[must_use]
pub fn allowed_names(tree: &Tree, detection: &Detection, marks_only: &[String]) -> Vec<String> {
    let app = under(&detection.app_root, "");
    let platform = detection.framework.platform().map_or(&[][..], |platform| platform.allow);
    let mut out: Vec<String> = platform.iter().map(|path| place(detection, path, false)).filter(|path| tree.has(path) || tree.has_dir(path)).collect();
    out.extend(tree.files.iter().filter(|file| file.path.starts_with(&app) && PACKAGE_FILES.iter().any(|(folder, end)| file.path.rsplit_once(folder).is_some_and(|(before, name)| (before.is_empty() || before.ends_with('/')) && name.ends_with(end)))).map(|file| file.path.clone()));
    out.extend(marks_only.iter().filter(|path| path.starts_with(&app)).cloned());
    out.iter().map(|path| format!("/{}", path.strip_prefix(&app).unwrap_or(path))).collect()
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

/// The path of the folder `dir` of the tree from the served folder; none when it lies outside.
#[must_use]
pub fn served_folder<'a>(detection: &Detection, dir: &'a str) -> Option<&'a str> {
    dir.strip_prefix(&place(detection, "", false))
}

/// The front controllers of a site whose `.htaccess` is not there (it ran on another server, or the file was never committed): every address
/// of WordPress goes to its `index.php`, and so it is for a composer app with a `public/` folder, and for a CMS in a folder of a site.
#[must_use]
pub fn fronts_without_rules(tree: &Tree, detection: &Detection) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let has = |script: &str| tree.has(&place(detection, script.trim_start_matches('/'), false));
    let by_custom = detection.framework == Framework::WordPress || (detection.framework == Framework::ComposerApp && detection.docroot == "public");
    if by_custom && has("/index.php") {
        out.push(("/".to_string(), "/index.php".to_string()));
    }
    if let Some((dir, framework)) = &detection.inner {
        if let Some(folder) = served_folder(detection, dir) {
            let scripts = framework.platform().map_or(&[("/", "/index.php")][..], |platform| platform.fronts);
            for (under, script) in scripts.iter().filter(|(_, script)| has(&format!("/{folder}{script}"))) {
                out.push((format!("/{folder}{under}"), format!("/{folder}{script}")));
            }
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

/// The files of a WordPress release; the themes by their names, so a child theme (`twentytwentyone-child`) is the owner's. And the folders of
/// two usual plugins with keys that are in every copy of them on wordpress.org.
static WORDPRESS_OWN: [&str; 29] = [
    "wp-content/plugins/wordpress-seo/src/", "wp-content/plugins/updraftplus/central/",
    "wp-admin/", "wp-includes/", "wp-config-sample.php", "wp-login.php", "wp-signup.php", "wp-activate.php", "wp-settings.php", "wp-mail.php", "xmlrpc.php", "wp-content/plugins/akismet/",
    "wp-content/plugins/hello.php", "wp-content/themes/twentyten/", "wp-content/themes/twentyeleven/", "wp-content/themes/twentytwelve/", "wp-content/themes/twentythirteen/",
    "wp-content/themes/twentyfourteen/", "wp-content/themes/twentyfifteen/", "wp-content/themes/twentysixteen/", "wp-content/themes/twentyseventeen/", "wp-content/themes/twentynineteen/",
    "wp-content/themes/twentytwenty/", "wp-content/themes/twentytwentyone/", "wp-content/themes/twentytwentytwo/", "wp-content/themes/twentytwentythree/",
    "wp-content/themes/twentytwentyfour/", "wp-content/themes/twentytwentyfive/", "wp-content/themes/ipsum/",
];

/// Whether a file (its path from the served folder) is one that the release of the framework has: by the exact names of its folders and
/// files, never a file whose name says that it holds settings. An extension, a child theme or a file beside them is the owner's.
#[must_use]
pub fn is_own_file(framework: &Framework, inside: &str) -> bool {
    if stays_here(inside) && !inside.ends_with(".sql") {
        return false;
    }
    let own: &[&str] = if *framework == Framework::WordPress { &WORDPRESS_OWN } else { framework.platform().map_or(&[], |platform| platform.own) };
    own.iter().any(|entry| match entry.split_once('*') {
        Some((start, end)) => inside.starts_with(start) && inside.ends_with(end),
        None if entry.ends_with('/') => inside.starts_with(entry) && !holds_settings(inside),
        None => inside == *entry,
    })
}

/// Whether the first part of a file's name is one that settings have (`config.inc.php`, `db.php`, `local.settings.php`).
fn holds_settings(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let stem = name.split('.').next().unwrap_or(name);
    ["config", "configuration", "settings", "database", "db", "connect", "connection", "credentials", "secrets", "secret", "local", "env", "parameters", "wp-config", "my"].contains(&stem) || name.contains(".local.")
}

/// Whether a file is a `.env` file by its name: `.env`, `.env.local`, `.env.example`, `prod.env`.
#[must_use]
pub fn is_env_file(path: &str) -> bool {
    path.rsplit('/').next().is_some_and(|name| name == ".env" || name.starts_with(".env.") || name.ends_with(".env"))
}

/// Endings of copies and dumps.
static COPY_ENDINGS: [&str; 18] = ["~", ".bak", ".orig", ".save", ".swp", ".swo", ".old", ".sql", ".dump", ".mysql", ".pgdump", "-db.gz", "-db.zip", ".htpasswd", ".wpress", ".jpa", ".jps", "_archive.zip"];
/// Files of a person and of tools: they hold how to sign in somewhere.
static PRIVATE_FILES: [&str; 34] = [
    ".bash_profile", ".bashrc", ".profile", ".zshrc", ".mylogin.cnf", ".boto", ".ftppass", ".ftpconfig", ".vault_pass", ".remote-sync.json", "sftp-config.json", "sftp.json", "ws_ftp.ini", "winscp.ini", "terraform.tfstate", "terraform.tfstate.backup",
    ".php_cs.cache", ".npmrc", ".yarnrc", ".yarnrc.yml", ".netrc", "_netrc", ".pgpass", ".my.cnf", ".git-credentials", ".dockercfg", ".s3cfg", "auth.json", "sitemanager.xml", "recentservers.xml", "filezilla.xml", ".ds_store", "error_log", "php_errorlog",
];
/// Folders of version control, of keys, of the programs that a person writes with, and of backups that WordPress plugins make.
static PRIVATE_FOLDERS: [&str; 19] = [".git", ".svn", ".hg", ".bzr", "cvs", ".ssh", ".aws", ".gnupg", ".docker", ".kube", ".config", ".composer", ".idea", ".vscode", ".azure", "updraft", "ai1wm-backups", "backups-dup-lite", "wp-snapshots"];

/// Whether a file is packed, so that nothing in it is looked at.
#[must_use]
pub fn is_archive(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    if let Some(inside) = [".gz", ".bz2", ".xz"].iter().find_map(|end| lower.strip_suffix(end)) {
        // `style.css.gz` is a copy of a file that is sent.
        return ![".css", ".js", ".svg", ".html", ".json", ".xml", ".txt", ".ttf", ".otf", ".map"].iter().any(|end| inside.ends_with(end));
    }
    [".tgz", ".zip", ".7z", ".rar", ".tar"].iter().any(|end| lower.ends_with(end))
}

/// Whether a file never goes into the build, in no folder: a `.env` file, a copy of an editor or by hand (`wp-config.php.old`, `db.php~`), a
/// dump of a database, what a version control keeps, how a person signs in elsewhere. No page needs one, and the proxy or the PHP server would send it with everything in
/// it. A secret in one refuses the package as in any other file.
#[must_use]
pub fn stays_here(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    // `wp-config.php.old`, `db.php_backup`, `index.php-2019`; a template like `page.php.twig` is none.
    let copied_script = name.rfind(".php").map(|at| &name[at + 4..]).filter(|rest| rest.starts_with(['.', '_', '-'])).is_some_and(|rest| {
        rest.bytes().all(|byte| byte.is_ascii_digit() || b"._-".contains(&byte)) || ["old", "bak", "back", "copy", "kopie", "orig", "sav", "tmp", "temp", "alt", "off", "disabled"].iter().any(|word| rest.contains(word))
    });
    // `dump.sql.tgz`, `export.sql.txt`; and archives that say they are a copy, by their name or by a folder: `backup-2026.zip`,
    // `site_backup.tar.gz`, `uploads/backwpup-1a2b-backups/a.tar.gz`.
    // `lib/class.mysql.php` and `lib/db.mysql.inc` are the database class of an old site.
    let dump = ((name.contains(".sql.") || name.contains(".mysql.")) && !super::detect::is_php_path(name)) || (is_archive(&lower) && ["backup", "dump", "sicherung"].iter().any(|word| lower.contains(word)));
    let history = name.starts_with('.') && name.ends_with("_history");
    // `core.1234`: the memory of a program that broke down, with every password in it.
    let core = name.strip_prefix("core.").is_some_and(|number| !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()));
    is_env_file(&lower)
        || copied_script
        || dump
        || history
        || core
        || name.starts_with(".htpasswd")
        || PRIVATE_FILES.contains(&name)
        || COPY_ENDINGS.iter().any(|end| name.ends_with(end))
        || lower.split('/').any(|part| PRIVATE_FOLDERS.contains(&part))
}

/// What is let through of a `.env` file that no build has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeptOut {
    /// Git ignores it: every finding in the file on this computer, and none in the history.
    Here,
    /// It is in the repository by custom and holds no secret: only the finding about its name, in the history too.
    Name,
}

impl KeptOut {
    #[must_use]
    pub fn lets_through(self, finding: &Finding) -> bool {
        match self {
            KeptOut::Here => finding.commit.is_none(),
            KeptOut::Name => finding.line == 0,
        }
    }
}

/// The `.env` files of the app folder itself (from the root) that refuse nothing, since no build has them, and whether any finding in them
/// is let through. Git ignores the file: it is on this computer only, as it should be, and only the file here is meant, not one of the
/// history. Or the framework has it in the repository by custom (Symfony) and no value in it, now or before, looks like a secret: then only
/// the finding about its name is let through. A `.env` in another folder is no file that a framework reads: a secret in it is refused.
#[must_use]
pub fn env_files_kept_out(tree: &Tree, app_dir: &str, framework: &Framework, findings: &[Finding]) -> Vec<(String, KeptOut)> {
    let ignored: Vec<String> = [String::new(), app_dir.to_string()]
        .iter()
        .filter_map(|dir| tree.read(&format!("{dir}.gitignore")))
        .flat_map(|text| String::from_utf8_lossy(&text).lines().map(|line| line.trim().trim_start_matches('/').to_string()).collect::<Vec<_>>())
        .collect();
    let mut out: Vec<(String, KeptOut)> = Vec::new();
    for finding in findings.iter().filter(|finding| is_env_file(&finding.path)) {
        let Some(name) = finding.path.strip_prefix(app_dir).filter(|name| !name.contains('/')) else { continue };
        if out.iter().any(|(path, _)| *path == finding.path) {
            continue;
        }
        let git_ignores = ignored.iter().any(|line| line == name || line == ".env*" || (line == ".env.*" && name != ".env"));
        let has_values = findings.iter().any(|other| other.path == finding.path && other.line > 0 && other.class == Class::Live);
        if git_ignores {
            out.push((finding.path.clone(), KeptOut::Here));
        } else if *framework == Framework::Symfony && !has_values {
            out.push((finding.path.clone(), KeptOut::Name));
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
