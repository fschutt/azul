use std::fs;

use azlin_sdt::{
    pattern::Pattern,
    sitefile, sitemeta,
};

use super::*;
use crate::relay::backend::BackendKind;
use crate::package::{prepare, report, serverside, walk::tests::fixture, walk::WalkLimits, Outcome, Request, ScanLimits, SqlMode};

const KEY: &[u8] = b"the statement key of a test site";

fn package(what: &str, files: &[(&str, &str)]) -> (Outcome, sitemeta::SiteMeta, impl Sized) {
    let repo = fixture(what, files);
    let outcome = prepare(&Request {
        repo: repo.path(),
        host: "cms.example.test",
        overlay: None,
        secret_ok: &[],
        sql: SqlMode::Text,
        engine: BackendKind::MySql,
        site_key: KEY,
        walk: WalkLimits::default(),
        scan: ScanLimits::default(),
        history: false,
        private_dir: None,
        filter_repo: false,
        allow: &[],
        lenient: false,
        fix_history: false,
    })
    .unwrap();
    assert_eq!(outcome.refusals, [], "{}", report::text(&outcome));
    let text = fs::read_to_string(outcome.build_dir.join("azproxy.json")).unwrap();
    let meta = sitefile::parse(&text, env!("CARGO_PKG_VERSION")).unwrap_or_else(|error| panic!("{error}\n{text}")).meta;
    (outcome, meta, repo)
}

/// What a repository with these files is refused for; `history`: with its git history, all in one commit.
fn refusals_of(what: &str, files: &[(&str, &str)], history: bool) -> Vec<crate::package::detect::Refusal> {
    let repo = fixture(what, files);
    if history {
        for args in [&["init", "-q"][..], &["add", "-A"], &["commit", "-q", "-m", "one"]] {
            crate::package::history::tests::git(repo.path(), args);
        }
    }
    let request = Request { repo: repo.path(), host: "cms.example.test", overlay: None, secret_ok: &[], sql: SqlMode::Text, engine: BackendKind::MySql, site_key: KEY, walk: WalkLimits::default(), scan: ScanLimits::default(), history, private_dir: None, filter_repo: false, allow: &[], lenient: false, fix_history: false };
    prepare(&request).unwrap().refusals
}

fn built(outcome: &Outcome, path: &str) -> String {
    fs::read_to_string(outcome.build_dir.join("app").join(path)).unwrap_or_else(|error| panic!("{path}: {error}"))
}

fn is_denied(meta: &sitemeta::SiteMeta, path: &str) -> bool {
    meta.routes.deny.iter().any(|pattern| Pattern::parse(pattern).unwrap().matches(path).is_some())
}

fn place_of(outcome: &Outcome) -> (String, &str, &str) {
    let detection = &outcome.detection;
    (detection.framework.name(), detection.app_root.as_str(), detection.docroot.as_str())
}

const FRONT: &str = "RewriteEngine on\nRewriteRule ^ - [E=protossl]\nRewriteRule \"/\\.|^\\.(?!well-known/)\" - [F]\nRewriteCond %{REQUEST_FILENAME} !-f\nRewriteCond %{REQUEST_FILENAME} !-d\nRewriteCond %{REQUEST_URI} !=/favicon.ico\nRewriteRule ^ index.php [L]\n";

#[test]
fn drupal_7_with_its_code_in_other_endings() {
    let htaccess = format!("<FilesMatch \"{}\">\n  Require all denied\n</FilesMatch>\n{FRONT}RewriteCond %{{REQUEST_FILENAME}}\\.gz -s\nRewriteRule ^(.*)\\.css $1\\.css\\.gz [QSA]\nRequestHeader unset Proxy\n", DRUPAL_7.htaccess_known[0]);
    let (outcome, meta, _repo) = package(
        "pkg-drupal7",
        &[
            ("index.php", "<?php\nrequire_once './includes/bootstrap.inc';\n"),
            ("includes/bootstrap.inc", "<?php\ndefine('VERSION', '7.103');\n"),
            ("includes/database/database.inc", "<?php\n"),
            ("modules/system/system.module", "<?php\nfunction system_cron() {}\n"),
            ("sites/default/settings.php", "<?php\n$databases['default']['default'] = array('password' => getenv('DB_PASSWORD'));\n?>\n"),
            ("sites/default/files/a.png", "png"),
            ("misc/drupal.js", "1"),
            ("install.php", "<?php\n"),
            ("update.php", "<?php\n"),
            (".htaccess", &htaccess),
        ],
    );
    assert_eq!(place_of(&outcome), ("Drupal 7.103".into(), "", ""));
    assert_eq!(outcome.detection.php_files.len(), 7, "{:?}", outcome.detection.php_files);
    assert!(is_denied(&meta, "/includes/bootstrap.inc") && is_denied(&meta, "/sites/default/settings.php"));
    assert!(is_denied(&meta, "/install.php"), "a site with settings has its installer closed");
    assert_eq!(meta.routes.preview_only, ["/update.php", "/update.php/*", "/authorize.php"]);
    assert_eq!(meta.routes.statics.iter().map(|route| route.prefix.as_str()).collect::<Vec<_>>(), ["/misc/"], "a folder with .inc files is no static folder");
    let settings = built(&outcome, "sites/default/settings.php");
    assert!(settings.contains("?>\n<?php\n// Added by azproxy package") && settings.contains("$conf['file_private_path'] = '/data/private';"), "{settings}");
    let router = built(&outcome, "azrun-router.php");
    assert!(router.contains("['/', '/index.php', null],"), "{router}");
    assert!(outcome.warnings.iter().any(|warning| warning.contains("the files in sites/default/files are served")));
}

#[test]
fn drupal_6_reads_its_database_from_one_address() {
    let (outcome, meta, _repo) = package(
        "pkg-drupal6",
        &[("index.php", "<?php\n"), ("includes/bootstrap.inc", "<?php\n"), ("includes/database.inc", "<?php\n"), ("modules/system/system.module", "<?php\ndefine('VERSION', '6.38');\nfunction f($s) { return $s{0}; }\n")],
    );
    assert_eq!(place_of(&outcome), ("Drupal 6.38".into(), "", ""));
    let settings = built(&outcome, "sites/default/settings.php");
    assert!(settings.contains("$db_url = 'mysqli://'") && settings.contains("rawurlencode(getenv('DB_PASSWORD'))") && !settings.contains("$databases"), "{settings}");
    assert!(built(&outcome, "modules/system/system.module").contains("return $s[0];"), "the code of Drupal 6 is changed too");
    assert!(is_denied(&meta, "/modules/system/system.module") && meta.routes.preview_only.contains(&"/install.php".to_string()));
}

#[test]
fn drupal_11_as_a_composer_project_and_as_an_archive() {
    let core = ("core/lib/Drupal.php", "<?php\nclass Drupal {\n  const VERSION = '11.5.1';\n}\n");
    let (outcome, meta, _repo) = package(
        "pkg-drupal11",
        &[
            ("composer.json", r#"{"require": {"drupal/core-recommended": "^11", "php": ">=8.3"}}"#),
            ("vendor/autoload.php", "<?php\n"),
            ("config/sync/system.site.yml", "a: b\n"),
            ("web/index.php", "<?php\n"),
            ("web/core/lib/Drupal.php", core.1),
            ("web/core/install.php", "<?php\n"),
        ],
    );
    assert_eq!(place_of(&outcome), ("Drupal 11.5.1".into(), "", "web"));
    assert_eq!(meta.routes.preview_only, ["/update.php", "/update.php/*", "/core/authorize.php", "/core/rebuild.php", "/core/install.php"], "a site without settings can be installed by its owner");
    let settings = built(&outcome, "web/sites/default/settings.php");
    assert!(settings.contains("'password' => getenv('DB_PASSWORD')") && settings.contains("$settings['hash_salt'] = getenv('APP_SECRET');") && settings.contains("'/data/private/php'"), "{settings}");
    let router = built(&outcome, "web/azrun-router.php");
    assert!(router.contains("    'scripts' => ['/index.php', '/update.php',"), "{router}");
    let (outcome, _, _repo) = package("pkg-drupal11-archive", &[("site/index.php", "<?php\n"), ("site/core/lib/Drupal.php", core.1), ("site/composer.json", "{}"), ("site/vendor/autoload.php", "<?php\n")]);
    assert_eq!(place_of(&outcome), ("Drupal 11.5.1".into(), "site", ""));
}

#[test]
fn a_drupal_project_without_its_core_asks_for_composer_install() {
    let repo = fixture("pkg-drupal-project", &[("composer.json", r#"{"require": {"drupal/core-recommended": "^11"}, "extra": {"drupal-scaffold": {"locations": {"web-root": "docroot/"}}}}"#)]);
    let tree = walk::walk(repo.path(), WalkLimits::default()).unwrap();
    let found = crate::package::detect::detect(&tree, &[]);
    assert_eq!((found.framework, found.docroot.as_str()), (Framework::Drupal { version: None, old: false }, "docroot"));
    assert_eq!(found.refusals.iter().map(|refusal| refusal.code).collect::<Vec<_>>(), ["pkg-no-vendor"]);
}

#[test]
fn joomla_5_with_its_three_front_controllers() {
    let htaccess = "IndexIgnore *\nRewriteEngine On\nRewriteCond %{QUERY_STRING} GLOBALS(=|\\[|\\%[0-9A-Z]{0,2}) [OR]\nRewriteCond %{QUERY_STRING} _REQUEST(=|\\[|\\%[0-9A-Z]{0,2})\nRewriteRule .* index.php [F]\nRewriteCond %{REQUEST_URI} ^/api/\nRewriteCond %{REQUEST_URI} !^/api/index\\.php\nRewriteCond %{REQUEST_FILENAME} !-f\nRewriteCond %{REQUEST_FILENAME} !-d\nRewriteRule .* api/index.php [L]\nRewriteCond %{REQUEST_URI} !^/index\\.php\nRewriteCond %{REQUEST_FILENAME} !-f\nRewriteCond %{REQUEST_FILENAME} !-d\nRewriteRule .* index.php [L]\n<IfModule !mod_rewrite.c>\nRedirectMatch 302 ^/$ /index.php/\n</IfModule>\n";
    let (outcome, meta, _repo) = package(
        "pkg-joomla5",
        &[
            ("index.php", "<?php\n"),
            ("administrator/index.php", "<?php\n"),
            ("api/index.php", "<?php\n"),
            ("installation/index.php", "<?php\n"),
            ("libraries/src/Version.php", "<?php\nfinal class Version {\n    public const MAJOR_VERSION = 5;\n    public const MINOR_VERSION = 4;\n    public const PATCH_VERSION = 12;\n}\n"),
            ("configuration.php", "<?php\nclass JConfig {\n    public $dbtype = 'mysqli';\n}\n"),
            ("media/site.css", "a{}"),
            (".htaccess", htaccess),
        ],
    );
    assert_eq!(place_of(&outcome), ("Joomla 5.4.12".into(), "", ""));
    assert_eq!(outcome.rules.fronts.iter().map(|front| (front.dir.as_str(), front.script.as_str())).collect::<Vec<_>>(), [("/api/", "/api/index.php"), ("/", "/index.php"), ("/administrator/", "/administrator/index.php"), ("/installation/", "/installation/index.php")]);
    assert!(is_denied(&meta, "/configuration.php") && is_denied(&meta, "/installation/index.php") && is_denied(&meta, "/libraries/src/Version.php"));
    assert!(meta.package.exclude.contains(&"installation/*".to_string()), "the installer is left out: Joomla would open it");
    assert!(meta.limits.iter().any(|rule| rule.pattern == "/administrator/*"));
    assert!(meta.routes.preview_only.is_empty());
}

#[test]
fn phpbb_3_3_with_and_without_its_settings() {
    let mut files = [
        ("phpBB3/index.php", "<?php\n"),
        ("phpBB3/app.php", "<?php\n"),
        ("phpBB3/viewtopic.php", "<?php\n"),
        ("phpBB3/install/app.php", "<?php\n"),
        ("phpBB3/includes/constants.php", "<?php\n@define('PHPBB_VERSION', '3.3.16');\n"),
        ("phpBB3/styles/prosilver/style.cfg", "x\n"),
        ("phpBB3/cache/.htaccess", "<IfModule mod_authz_core.c>\nRequire all denied\n</IfModule>\n"),
        ("phpBB3/config.php", ""),
    ];
    let refused = refusals_of("pkg-phpbb", &files, false);
    assert_eq!(refused.iter().map(|refusal| refusal.code).collect::<Vec<_>>(), ["pkg-no-settings"], "its installer cannot write the empty file of the release");
    files[7].1 = "<?php\n$dbms = 'phpbb\\\\db\\\\driver\\\\mysqli';\n$dbpasswd = getenv('DB_PASSWORD');\n";
    let (outcome, meta, _repo) = package("pkg-phpbb-set-up", &files);
    assert_eq!(place_of(&outcome), ("phpBB 3.3.16".into(), "phpBB3", ""));
    assert!(outcome.rules.fronts.iter().any(|front| front.dir == "/" && front.script == "/app.php"));
    assert_eq!(meta.routes.deny.iter().filter(|pattern| *pattern == "/cache/*").count(), 1);
    assert!(is_denied(&meta, "/install/app.php") && meta.package.exclude.contains(&"install/*".to_string()), "phpBB closes the board while install/ is there");
    assert_eq!(built(&outcome, "config.php"), files[7].1);
}

#[test]
fn laravel_and_symfony_write_outside_the_app_folder() {
    let (outcome, meta, _repo) = package(
        "pkg-laravel11",
        &[
            ("artisan", "#!/usr/bin/env php"),
            ("composer.json", r#"{"require": {"php": "^8.2", "laravel/framework": "^11.0"}}"#),
            ("vendor/autoload.php", "<?php\n"),
            ("bootstrap/app.php", "<?php\n$app = new Illuminate\\Foundation\\Application(dirname(__DIR__));\nreturn $app;\n"),
            ("public/index.php", "<?php\n"),
            (".env.example", "APP_KEY=\nSTRIPE_KEY=\nMAIL_HOST=127.0.0.1\nMAIL_PASSWORD=null\n"),
        ],
    );
    assert_eq!(place_of(&outcome), ("Laravel".into(), "", "public"));
    let run = meta.run.as_ref().unwrap();
    assert_eq!(run.mounts.iter().map(|mount| mount.guest.as_str()).collect::<Vec<_>>(), ["/app", "/data/storage", "/data/cache"]);
    assert!(run.env.contains(&("DB_DATABASE".to_string(), "site".to_string())));
    // The app runner gives the usual names of the mail their values, where the version has them. An app that promises nothing has one process.
    for name in ["MAIL_MAILER", "MAIL_HOST", "MAIL_PORT", "MAIL_USERNAME", "MAIL_ENCRYPTION"] {
        assert!(run.env.iter().any(|(have, _)| have == name), "{name}");
    }
    assert_eq!(run.processes, azlin_sdt::sitemeta_run::Processes::One);
    assert!(built(&outcome, "bootstrap/app.php").contains("    $app->useStoragePath(getenv('LARAVEL_STORAGE_PATH'));\n}\nreturn $app;"));
    let start = built(&outcome, "azrun-start.php");
    assert!(start.contains("'/data/storage/framework/views'"));
    // Settings that were written down at an earlier start have the port and the password of the database of that start.
    let (_, own) = start.split_once("hash('sha256', serialize(").unwrap_or_else(|| panic!("{start}"));
    assert!(own.contains("putenv(\"APP_CONFIG_CACHE=$azName\")") && own.contains("@unlink('/data/cache/config.php')") && own.trim_end().ends_with("unset($azName);"), "{start}");
    assert!(outcome.warnings.iter().any(|warning| warning.contains("azproxy mail set")));
    assert!(outcome.warnings.iter().any(|warning| warning.ends_with("does not have yet: STRIPE_KEY")), "{:?}", outcome.warnings);
    assert!(built(&outcome, "public/azrun-router.php").contains("    'scripts' => ['/index.php'],"));

    let (outcome, meta, _repo) = package(
        "pkg-symfony3",
        &[
            ("bin/console", "#!/usr/bin/env php"),
            ("composer.json", r#"{"require": {"symfony/framework-bundle": "3.4.*"}}"#),
            ("vendor/autoload.php", "<?php\n"),
            ("web/app.php", "<?php\n"),
            ("web/app_dev.php", "<?php\n"),
        ],
    );
    assert_eq!(place_of(&outcome), ("Symfony".into(), "", "web"));
    assert_eq!(outcome.rules.fronts[0].script, "/app.php");
    assert!(is_denied(&meta, "/app_dev.php"));
    assert!(meta.run.as_ref().unwrap().env.iter().any(|(name, value)| name == "APP_CACHE_DIR" && value == "/data/var/cache"));
    assert!(meta.run.as_ref().unwrap().env.iter().any(|(name, _)| name == "MAILER_DSN") && meta.run.as_ref().unwrap().env.iter().any(|(name, _)| name == "MAILER_URL"));
    assert!(built(&outcome, "azrun-start.php").contains("['disable_dotenv' => true]"));
}

/// The server had the rewrite to it in its own settings: the closed script answers every address all the same.
#[test]
fn a_password_on_the_front_controller_closes_every_address_that_it_answers() {
    let files = [
        ("bin/console", "#!/usr/bin/env php"),
        ("composer.json", r#"{"require": {"symfony/framework-bundle": "3.4.*"}}"#),
        ("vendor/autoload.php", "<?php\n"),
        ("web/app.php", "<?php\n"),
        ("web/.htaccess", "<Files app.php>\nAuthType Basic\nAuthUserFile /home/anna/.htpasswd\nRequire valid-user\n</Files>\n"),
    ];
    let (outcome, meta, _repo) = package("pkg-symfony3-password", &files);
    assert_eq!(outcome.rules.fronts[0].script, "/app.php");
    assert_eq!(meta.access.unwrap().require, ["/*"]);
}

/// What only WordPress needs is a file and two settings of its template, and a repository of a WordPress gets the same, also one below another site.
#[test]
fn a_repository_of_wordpress_gets_what_its_template_has() {
    let template = azlin_sdt::templates::find("wordpress").unwrap();
    let text = template.files.iter().find(|file| file.path == "app/azrun-wordpress.php").unwrap().text;
    let (outcome, meta, _repo) = package("pkg-wp-template", &[("wp-load.php", "<?php\n"), ("index.php", "<?php\n"), ("wp-includes/version.php", "<?php\n"), ("wp-config.php", "<?php\ndefine('DB_NAME', 'shop');\n")]);
    assert_eq!(built(&outcome, "azrun-wordpress.php"), text);
    assert!(built(&outcome, "azrun-start.php").contains("require __DIR__ . '/azrun-wordpress.php';") && built(&outcome, "azrun.ini").ends_with("auto_prepend_file = /app/azrun-prepend.php\n"));
    let filled = azlin_sdt::templates::fill(template.files.iter().find(|file| file.path == "azproxy.json").unwrap().text, "x", "x");
    let of_template = sitefile::parse(&filled, env!("CARGO_PKG_VERSION")).unwrap().meta.run.unwrap();
    let run = meta.run.unwrap();
    assert_eq!((run.processes, &run.cookies), (azlin_sdt::sitemeta_run::Processes::Several, &of_template.cookies));
    let (outcome, meta, _repo) = package("pkg-wp-below", &[("index.php", "<?php\n"), ("about.php", "<?php\n"), ("blog/wp-load.php", "<?php\n"), ("blog/index.php", "<?php\n"), ("blog/wp-includes/version.php", "<?php\n")]);
    assert_eq!((built(&outcome, "azrun-wordpress.php").as_str(), meta.run.unwrap().processes), (text, azlin_sdt::sitemeta_run::Processes::One));
}

#[test]
fn a_rule_of_the_owner_in_the_stock_htaccess_is_still_refused() {
    let repo = fixture("pkg-joomla-own", &[("index.php", "<?php\n"), ("configuration.php", "<?php\nclass JConfig {}\n"), ("administrator/index.php", "<?php\n"), ("libraries/src/Version.php", "<?php\n"), (".htaccess", "RewriteEngine On\nRewriteCond %{QUERY_STRING} ^id=7$\nRewriteRule ^old$ /new [R=301,L]\n")]);
    let request = Request { repo: repo.path(), host: "cms.example.test", overlay: None, secret_ok: &[], sql: SqlMode::Text, engine: BackendKind::MySql, site_key: KEY, walk: WalkLimits::default(), scan: ScanLimits::default(), history: false, private_dir: None, filter_repo: false, allow: &[], lenient: false, fix_history: false };
    let outcome = prepare(&request).unwrap();
    assert_eq!(outcome.refusals.iter().map(|refusal| refusal.code).collect::<Vec<_>>(), ["pkg-htaccess"]);
}

#[test]
fn every_row_is_written_in_patterns_that_the_proxy_reads() {
    for platform in BY_MARKS.into_iter().chain([&LARAVEL, &SYMFONY]) {
        for pattern in platform.deny.iter().chain(platform.install).chain(platform.upkeep).chain(platform.admin).chain(platform.login) {
            assert!(Pattern::parse(pattern).is_ok(), "{}: {pattern}", platform.id);
        }
        assert!(!platform.settings.is_empty() && !platform.writable.is_empty() && !platform.fronts.is_empty(), "{}", platform.id);
    }
    let frameworks = [Framework::Drupal { version: None, old: true }, Framework::Drupal { version: None, old: false }, Framework::Joomla { version: None }, Framework::PhpBb { version: None }, Framework::Laravel { version: None }, Framework::Symfony];
    for framework in frameworks {
        let set = serverside::rule_set(&framework).unwrap();
        for name in set.functions.iter().chain(set.client_calls) {
            assert_eq!(*name, name.to_ascii_lowercase(), "the scan gives names in lower case");
            assert!(!(set.functions.contains(name) && set.client_calls.contains(name)), "{}: {name} is on both sides", set.framework);
        }
        assert!(framework.platform().is_some() && !set.routes.is_empty());
    }
}

#[test]
fn a_hook_of_drupal_stays_on_the_server_by_its_name() {
    let code = "<?php\nfunction shop_cron() { return 1; }\nfunction shop_title($n) { return check_plain($n->title); }\nfunction shop_order() { node_save($n); }\n";
    let drupal = Framework::Drupal { version: None, old: true };
    let decisions = serverside::decide(&drupal, &serverside::functions_of("shop.module", code.as_bytes(), serverside::Limits::default()), &[]);
    let rule = |name: &str| decisions.iter().find(|decision| decision.function == name).map(|decision| (decision.place, decision.rule.clone())).unwrap();
    assert_eq!(rule("shop_cron"), (serverside::Place::Server, "drupal 7: a function named *_cron".into()));
    assert_eq!(rule("shop_order"), (serverside::Place::Server, "drupal 7: node_save".into()));
    assert_eq!(rule("shop_title").0, serverside::Place::Client);
    assert_eq!(serverside::server_route(&drupal, "/admin/people"), Some("/admin/*"));
}

#[test]
fn only_exact_files_of_a_release_are_its_own() {
    let value = ["Zq81", "Lm2pXr"].concat();
    let word = ["qwmzkf", "jxtrplvbna"].concat();
    let line = |value: &str| format!("<?php\n$password = '{value}';\n");
    let base = [("wp-load.php", "<?php\n"), ("index.php", "<?php\n"), ("wp-includes/version.php", "<?php\n"), (".gitignore", "/.env\n")];
    let with = |path: &str, text: &str| {
        let mut files = base.to_vec();
        files.push((path, text));
        refusals_of("pkg-wp-own", &files, false).into_iter().filter(|refusal| refusal.code == "pkg-secret").count()
    };
    for path in ["wp-includes/pass.php", "wp-admin/js/x.js", "wp-content/themes/twentytwentyone/functions.php", ".env"] {
        assert_eq!(with(path, &line(&value)), 0, "{path}");
    }
    for path in ["wp-content/themes/twentytwentyone-child/functions.php", "wp-content/plugins/mine/a.php", "wp-includes/config.php", "wp-includes/pass.php.bak", "conf/.env", ".env.local", "contact.php"] {
        assert_eq!(with(path, &line(&value)), 1, "{path}");
    }
    assert_eq!(with("contact.php", &format!("<?php\n$mail->Password = '{word}';\n")), 1, "sixteen letters are a password of an app");
    let joomla = Framework::Joomla { version: None };
    assert!(is_own_file(&joomla, "components/com_users/src/x.php") && !is_own_file(&joomla, "components/com_shop/shop.config.php") && !is_own_file(&joomla, "components/com_users/config.php"));
    assert!(is_own_file(&joomla, "language/en-GB/com_shop.ini") && !is_own_file(&joomla, "language/en-GB/com_shop.php"));
}

#[test]
fn a_release_in_git_is_packaged_and_a_leaked_env_file_is_not_forgotten() {
    let value = ["Zq81", "Lm2pXr"].concat();
    let own = format!("<?php\n$password = '{value}';\n");
    let codes = |files: &[(&str, &str)]| refusals_of("pkg-in-git", files, true).into_iter().map(|refusal| refusal.code).collect::<Vec<_>>();
    let wordpress = [("wp-load.php", "<?php\n"), ("index.php", "<?php\n"), ("wp-includes/version.php", "<?php\n"), ("wp-includes/pass.php", own.as_str()), ("wp-content/plugins/x/vendor/a/key.php", own.as_str()), ("wp-content/plugins/x/vendor/autoload.php", "<?php\n")];
    assert_eq!(codes(&wordpress), Vec::<&str>::new(), "the code of the release is in the history as well");
    let symfony = |env: &'static str| [("bin/console", "x"), ("composer.json", r#"{"require": {"symfony/framework-bundle": "7.*"}}"#), ("vendor/autoload.php", "<?php\n"), ("public/index.php", "<?php\n"), (".env", env)];
    assert_eq!(codes(&symfony("APP_ENV=dev\nDATABASE_URL=\"sqlite:///%kernel.project_dir%/data.db\"\n")), Vec::<&str>::new());
    let mut leaked = symfony("").to_vec();
    let env = format!("DB_PASSWORD={value}\n");
    leaked[4].1 = &env;
    assert_eq!(codes(&leaked), ["pkg-secret"]);
    // Git ignores it now, and the commit from before has it: it is out in the world.
    leaked.push((".gitignore", "/.env\n"));
    assert_eq!(refusals_of("pkg-ignored-now", &leaked, false).len(), 0, "only here");
    assert_eq!(codes(&leaked), Vec::<&str>::new(), "git never had it");
    leaked.pop();
    let repo = fixture("pkg-leaked", &leaked);
    let git = crate::package::history::tests::git;
    for args in [&["init", "-q"][..], &["add", "-A"], &["commit", "-q", "-m", "one"], &["rm", "-q", "--cached", ".env"]] {
        git(repo.path(), args);
    }
    fs::write(repo.path().join(".gitignore"), "/.env\n").unwrap();
    git(repo.path(), &["add", ".gitignore"]);
    git(repo.path(), &["commit", "-q", "-m", "two"]);
    let request = Request { repo: repo.path(), host: "cms.example.test", overlay: None, secret_ok: &[], sql: SqlMode::Text, engine: BackendKind::MySql, site_key: KEY, walk: WalkLimits::default(), scan: ScanLimits::default(), history: true, private_dir: None, filter_repo: false, allow: &[], lenient: false, fix_history: false };
    let outcome = prepare(&request).unwrap();
    assert_eq!(outcome.refusals.iter().map(|refusal| refusal.code).collect::<Vec<_>>(), ["pkg-secret"], "the commit from before has it");
}

#[test]
fn the_owners_password_on_the_admin_pages_is_not_dropped() {
    let htaccess = "AuthType Basic\nAuthName \"x\"\nAuthUserFile /srv/x\nRequire valid-user\n";
    for (admin, base) in [("wp-admin", [("wp-load.php", "<?php\n"), ("wp-includes/version.php", "<?php\n"), ("index.php", "<?php\n")]), ("administrator", [("libraries/src/Version.php", "<?php\n"), ("configuration.php", "<?php\nclass JConfig {}\n"), ("index.php", "<?php\n")])] {
        let (path, page) = (format!("{admin}/.htaccess"), format!("{admin}/index.php"));
        let mut files = base.to_vec();
        files.extend([(path.as_str(), htaccess), (page.as_str(), "<?php\n")]);
        let repo = fixture("pkg-admin-password", &files);
        let outcome = prepare(&Request { repo: repo.path(), host: "cms.example.test", overlay: None, secret_ok: &[], sql: SqlMode::Text, engine: BackendKind::MySql, site_key: KEY, walk: WalkLimits::default(), scan: ScanLimits::default(), history: false, private_dir: None, filter_repo: false, allow: &[], lenient: false, fix_history: false }).unwrap();
        assert_eq!((outcome.refusals.as_slice(), outcome.rules.require.as_slice()), (&[][..], &[format!("/{admin}/*")][..]), "{admin}");
    }
}

#[test]
fn only_certificates_and_programs_without_a_key_are_let_through_by_name() {
    let marks = ["<?php\n$a = '-----BEGIN ", "RSA PRIVATE KEY-----';\n"].concat();
    let keys = "vendor/phpseclib/phpseclib/phpseclib/Crypt/RSA/Formats/Keys/PKCS1.php";
    let files = [("index.php", "<?php\n"), (keys, marks.as_str()), ("vendor/other/keys/PKCS1.php", marks.as_str()), ("vendor/composer/ca-bundle/res/cacert.pem", "x"), ("myvendor/composer/ca-bundle/res/cacert.pem", "x"), ("vendor/composer/ca-bundle/res/mine.pem", "x")];
    let repo = fixture("pkg-allow", &files);
    let tree = walk::walk(repo.path(), WalkLimits::default()).unwrap();
    let found = crate::package::detect::detect(&tree, &[]);
    assert_eq!(allowed_names(&tree, &found, &[keys.to_string()]), ["/vendor/composer/ca-bundle/res/cacert.pem".to_string(), format!("/{keys}")]);
}

#[test]
fn copies_and_dumps_stay_here_and_templates_go() {
    for path in ["a/.env.local", "prod.env", "a/b.bak", "x/index.php~", "wp-config.php.old", "db.php_backup", "index.php-2019-01-02", "class.phpmailer.php.1", "sql/dump.SQL", "a/.svn/entries", "a/.htpasswd", "x.php.save", "Kopie/conf.php.kopie", "a.sql.gz", "shop.mysql.txt"] {
        assert!(stays_here(path), "{path}");
    }
    for path in ["index.php", "class.phpmailer.php", "page.php.twig", "mode.php.js", "environment.php", "img/old.png", "bakery.html", "a.sqlite", ".htaccess", ".well-known/x", "git/readme.txt", "x.phtml", "golden.txt", "lib/class.mysql.php", "lib/db.mysql.inc", "lib/class.sql.php"] {
        assert!(!stays_here(path), "{path}");
    }
}

#[test]
fn names_of_an_env_file_without_values() {
    assert_eq!(env_names(b"# c\nA=1\nexport B_2=x=y\nbad name=1\nA=2\n=3\nnoequals\n"), ["A", "B_2"]);
}
